//! Rendu temps réel, exécuté dans le rappel du périphérique : lecture du
//! tampon, traitements globaux puis conversion vers le format de sortie.
//!
//! Les traitements globaux (gain ReplayGain par segment, égaliseur,
//! crossfeed, volume, atténuation, minuterie, limiteur, fondu de pause) sont
//! appliqués **après** le tampon logiciel : une modification est entendue
//! après la seule latence du périphérique (quelques dizaines de ms) et non
//! après la vidange de 1,5 s de tampon. Les paramètres sont transmis sans
//! verrou bloquant (copie sous `try_lock` lorsque la version change) ; les
//! changements de filtres sont fondus sur 20 ms pour éviter tout clic.
//!
//! Aucune allocation n'a lieu dans le rappel : tout est préalloué.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use parking_lot::Mutex;

use crate::audio::filter::biquad::{Coeffs, State};
use crate::audio::filter::crossfeed::Crossfeed;
use crate::audio::filter::dynamics::Limiter;
use crate::audio::format::{ContentKind, OutFormat};
use crate::audio::ring::ByteRing;
use crate::platform::{CrossfeedLevel, EqBand, EqBandType};
use crate::util::db_to_gain;

pub const MAX_CHANNELS: usize = 16;
pub const MAX_BANDS: usize = 16;
pub const MAX_SEGMENTS: usize = 32;
const BLOCK: usize = 256;
const TRANSITION_SECONDS: f32 = 0.02;
const SEGMENT_RAMP_SECONDS: f32 = 0.02;
const MASTER_RAMP_SECONDS: f32 = 0.03;
const PAUSE_RAMP_SECONDS: f32 = 0.012;

/// Égaliseur prêt à l'emploi (coefficients calculés hors du rappel).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqParams {
    pub enabled: bool,
    pub preamp: f32,
    pub count: usize,
    pub coeffs: [Coeffs; MAX_BANDS],
}

impl EqParams {
    pub const BYPASS: EqParams = EqParams {
        enabled: false,
        preamp: 1.0,
        count: 0,
        coeffs: [Coeffs::IDENTITY; MAX_BANDS],
    };

    /// Calcule les coefficients pour la fréquence de sortie `rate`.
    pub fn design(enabled: bool, bands: &[EqBand], preamp_db: f32, rate: u32) -> EqParams {
        if !enabled || rate == 0 {
            return EqParams::BYPASS;
        }
        let neutral = |b: &EqBand| {
            b.gain_db.abs() < 0.01 && matches!(b.kind, EqBandType::Crete | EqBandType::PlateauGrave | EqBandType::PlateauAigu)
        };
        // Égaliseur plat : aucun calcul (le signal reste bit-exact).
        if preamp_db.abs() < 0.01 && bands.iter().all(neutral) {
            return EqParams::BYPASS;
        }
        let mut p = EqParams {
            enabled: true,
            preamp: db_to_gain(preamp_db),
            count: 0,
            coeffs: [Coeffs::IDENTITY; MAX_BANDS],
        };
        // Toutes les bandes sont conservées (identité pour les bandes
        // neutres) : la structure ne change pas pendant un réglage et l'état
        // des filtres est repris sans transitoire.
        for b in bands.iter().take(MAX_BANDS) {
            p.coeffs[p.count] = if neutral(b) {
                Coeffs::IDENTITY
            } else {
                Coeffs::design(b.kind, b.frequency as f64, b.gain_db as f64, b.q as f64, rate as f64)
            };
            p.count += 1;
        }
        p
    }

    fn is_identity(&self) -> bool {
        !self.enabled || (self.count == 0 && (self.preamp - 1.0).abs() < 1e-6)
    }
}

/// Paramètres de la chaîne globale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DspParams {
    pub eq: EqParams,
    pub crossfeed: CrossfeedLevel,
    /// Limiteur actif (seulement si un gain peut faire dépasser 0 dBFS).
    pub limiter: bool,
}

impl Default for DspParams {
    fn default() -> Self {
        DspParams {
            eq: EqParams::BYPASS,
            crossfeed: CrossfeedLevel::Desactive,
            limiter: false,
        }
    }
}

/// À partir de la trame `start` du tampon, appliquer le gain `gain`
/// (ReplayGain du morceau correspondant).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GainSegment {
    pub start: u64,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct RenderControl {
    pub dsp: DspParams,
    pub segments: [GainSegment; MAX_SEGMENTS],
    pub segment_count: usize,
    /// Incrémenté pour remettre les filtres à zéro (recherche, vidage).
    pub reset: u64,
}

impl Default for RenderControl {
    fn default() -> Self {
        RenderControl {
            dsp: DspParams::default(),
            segments: [GainSegment { start: 0, gain: 1.0 }; MAX_SEGMENTS],
            segment_count: 0,
            reset: 0,
        }
    }
}

impl RenderControl {
    /// Remplace les segments (triés par trame de départ ; les plus anciens
    /// sont abandonnés au-delà de la capacité).
    pub fn set_segments(&mut self, segs: &[GainSegment]) {
        let skip = segs.len().saturating_sub(MAX_SEGMENTS);
        self.segment_count = 0;
        for s in &segs[skip..] {
            self.segments[self.segment_count] = *s;
            self.segment_count += 1;
        }
    }
}

/// Paramètres partagés entre le moteur et le rappel.
pub struct RenderShared {
    control: Mutex<RenderControl>,
    version: AtomicU64,
    master: AtomicU32,
    pause_target: AtomicU32,
    pause_current: AtomicU32,
    /// Incrémenté par `set_pause_immediate` : le rendu adopte alors la
    /// valeur sans rampe.
    pause_epoch: AtomicU64,
}

impl Default for RenderShared {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderShared {
    pub fn new() -> Self {
        RenderShared {
            control: Mutex::new(RenderControl::default()),
            version: AtomicU64::new(1),
            master: AtomicU32::new(1f32.to_bits()),
            pause_target: AtomicU32::new(1f32.to_bits()),
            pause_current: AtomicU32::new(1f32.to_bits()),
            pause_epoch: AtomicU64::new(0),
        }
    }

    /// Modifie les paramètres (côté moteur).
    pub fn update(&self, f: impl FnOnce(&mut RenderControl)) {
        let mut c = self.control.lock();
        f(&mut c);
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    pub fn snapshot(&self) -> RenderControl {
        *self.control.lock()
    }

    fn try_copy(&self, seen: u64) -> Option<(u64, RenderControl)> {
        let v = self.version.load(Ordering::Acquire);
        if v == seen {
            return None;
        }
        self.control.try_lock().map(|c| (v, *c))
    }

    /// Gain global (volume × atténuation × minuterie), appliqué avec une rampe.
    pub fn set_master_gain(&self, g: f32) {
        self.master.store(g.max(0.0).to_bits(), Ordering::Release);
    }

    pub fn master_gain(&self) -> f32 {
        f32::from_bits(self.master.load(Ordering::Acquire))
    }

    /// Fondu de pause : cible atteinte en 12 ms.
    pub fn set_pause_target(&self, g: f32) {
        self.pause_target.store(g.to_bits(), Ordering::Release);
    }

    pub fn set_pause_immediate(&self, g: f32) {
        self.pause_target.store(g.to_bits(), Ordering::Release);
        self.pause_current.store(g.to_bits(), Ordering::Release);
        self.pause_epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub fn pause_current(&self) -> f32 {
        f32::from_bits(self.pause_current.load(Ordering::Acquire))
    }

    pub fn pause_target(&self) -> f32 {
        f32::from_bits(self.pause_target.load(Ordering::Acquire))
    }
}

/// Chaîne égaliseur + crossfeed (copiable : sert aux fondus de transition).
#[derive(Clone, Copy)]
struct Chain {
    eq: EqParams,
    states: [[State; MAX_CHANNELS]; MAX_BANDS],
    crossfeed: Crossfeed,
}

impl Chain {
    fn new(dsp: &DspParams) -> Chain {
        let mut crossfeed = Crossfeed::new();
        crossfeed.set_level(dsp.crossfeed);
        Chain {
            eq: dsp.eq,
            states: [[State::default(); MAX_CHANNELS]; MAX_BANDS],
            crossfeed,
        }
    }

    fn is_identity(&self) -> bool {
        self.eq.is_identity() && !self.crossfeed.is_active()
    }

    fn reset(&mut self) {
        self.states = [[State::default(); MAX_CHANNELS]; MAX_BANDS];
        self.crossfeed.reset();
    }

    /// Nouvelle chaîne aux paramètres `dsp`, reprenant l'état des filtres de
    /// `self` lorsque la structure est identique.
    fn retuned(&self, dsp: &DspParams) -> Chain {
        let mut c = Chain::new(dsp);
        if c.eq.count == self.eq.count {
            c.states = self.states;
        }
        if dsp.crossfeed == self.crossfeed.level() {
            c.crossfeed = self.crossfeed;
        }
        c
    }

    fn process(&mut self, data: &mut [f32], channels: usize, rate: u32) {
        if !self.eq.is_identity() {
            let pre = self.eq.preamp;
            let n = self.eq.count;
            let usable = channels.min(MAX_CHANNELS);
            for frame in data.chunks_exact_mut(channels) {
                for (c, s) in frame.iter_mut().take(usable).enumerate() {
                    let mut x = (*s * pre) as f64;
                    for b in 0..n {
                        x = self.states[b][c].process(&self.eq.coeffs[b], x);
                    }
                    *s = x as f32;
                }
            }
        }
        if self.crossfeed.is_active() && channels == 2 {
            self.crossfeed.process_slice(data, channels, rate);
        }
    }
}

/// État privé du rendu (possédé par le rappel).
pub struct Renderer {
    channels: usize,
    rate: u32,
    format: OutFormat,
    content: ContentKind,
    version: u64,
    control: RenderControl,
    chain: Chain,
    old: Chain,
    transition_left: usize,
    transition_len: usize,
    pending: Option<DspParams>,
    reset_seen: u64,
    seg_start: Option<u64>,
    seg_gain: f32,
    master: f32,
    pause: f32,
    pause_epoch: u64,
    limiter: Limiter,
    rng: u32,
    buf: Vec<f32>,
    alt: Vec<f32>,
    dop_marker: u8,
}

fn as_bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: f32 n'a pas de motif binaire invalide ; la taille est exacte.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl Renderer {
    pub fn new(channels: usize, rate: u32, format: OutFormat, content: ContentKind, shared: &RenderShared) -> Self {
        let control = shared.snapshot();
        let version = shared.version.load(Ordering::Acquire);
        let ch = channels.max(1);
        Renderer {
            channels: ch,
            rate: rate.max(1),
            format,
            content,
            version,
            chain: Chain::new(&control.dsp),
            old: Chain::new(&DspParams::default()),
            control,
            transition_left: 0,
            transition_len: ((rate as f32 * TRANSITION_SECONDS) as usize).max(1),
            pending: None,
            reset_seen: control.reset,
            seg_start: None,
            seg_gain: 1.0,
            master: shared.master_gain(),
            pause: shared.pause_current(),
            pause_epoch: shared.pause_epoch.load(Ordering::Acquire),
            limiter: Limiter::new(),
            rng: 0x1234_5678,
            buf: vec![0.0; BLOCK * ch],
            alt: vec![0.0; BLOCK * ch],
            dop_marker: 0xFA,
        }
    }

    /// Remplit `out` (`frames` trames au format du périphérique). Renvoie la
    /// trame du tampon par laquelle le rappel a commencé et le nombre de
    /// trames de contenu lues (le reste est du silence, toujours placé après
    /// le contenu).
    pub fn render(&mut self, ring: &ByteRing, shared: &RenderShared, out: &mut [u8], frames: usize) -> (u64, usize) {
        self.sync(shared);
        let start = ring.apply_discard() / ring.frame_bytes() as u64;
        let content = match self.content {
            ContentKind::Pcm => self.render_pcm(ring, shared, out, frames, start),
            _ => self.render_raw(ring, out, frames),
        };
        (start, content)
    }

    fn sync(&mut self, shared: &RenderShared) {
        let Some((v, c)) = shared.try_copy(self.version) else { return };
        self.version = v;
        if c.reset != self.reset_seen {
            self.reset_seen = c.reset;
            self.chain.reset();
            self.transition_left = 0;
            self.pending = None;
            self.limiter.reset();
            self.seg_start = None;
        }
        let dsp_changed = c.dsp != self.control.dsp;
        self.control = c;
        if dsp_changed {
            if self.transition_left > 0 {
                self.pending = Some(c.dsp);
            } else {
                self.start_transition(c.dsp);
            }
        }
    }

    fn start_transition(&mut self, dsp: DspParams) {
        let next = self.chain.retuned(&dsp);
        if self.chain.is_identity() && next.is_identity() {
            self.chain = next;
            return;
        }
        self.old = self.chain;
        self.chain = next;
        self.transition_left = self.transition_len;
    }

    #[inline]
    fn tpdf(&mut self) -> f32 {
        let mut r = || {
            let mut x = self.rng;
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            self.rng = x;
            (x as f32 / u32::MAX as f32) - 0.5
        };
        r() + r()
    }

    fn render_pcm(&mut self, ring: &ByteRing, shared: &RenderShared, out: &mut [u8], frames: usize, ring_start: u64) -> usize {
        let ch = self.channels;
        let dev_fb = self.format.bytes_per_sample() * ch;
        let ring_fb = 4 * ch;
        let mut buf = std::mem::take(&mut self.buf);
        let mut done = 0;
        let mut content = 0;
        let mut starving = false;
        while done < frames {
            let n = (frames - done).min(BLOCK);
            let samples = n * ch;
            let got = if starving {
                0
            } else {
                ring.read(as_bytes_mut(&mut buf[..samples])) / ring_fb
            };
            if got < n {
                starving = true;
                buf[got * ch..samples].fill(0.0);
            }
            if got > 0 {
                self.process(&mut buf[..got * ch], ring_start + content as u64, shared);
            }
            let dst = &mut out[done * dev_fb..(done + n) * dev_fb];
            self.convert(&buf[..samples], dst);
            done += n;
            content += got;
        }
        self.buf = buf;
        content
    }

    fn process(&mut self, data: &mut [f32], first_frame: u64, shared: &RenderShared) {
        let ch = self.channels;
        let frames = data.len() / ch;
        let rate = self.rate;

        // 1. ReplayGain par segment (saut net aux frontières de morceaux,
        //    rampe lorsque le gain d'un même morceau change).
        let step = 1.0 / (rate as f32 * SEGMENT_RAMP_SECONDS);
        let mut f = 0;
        while f < frames {
            let pos = first_frame + f as u64;
            let (seg, next_start) = self.segment_at(pos);
            let (start, target) = match seg {
                Some(s) => (Some(s.start), s.gain),
                None => (None, 1.0),
            };
            if start != self.seg_start {
                self.seg_start = start;
                self.seg_gain = target;
            }
            let len = match next_start {
                Some(n) => ((n - pos) as usize).min(frames - f),
                None => frames - f,
            };
            let span = &mut data[f * ch..(f + len) * ch];
            if self.seg_gain == target {
                if target != 1.0 {
                    span.iter_mut().for_each(|s| *s *= target);
                }
            } else {
                for frame in span.chunks_exact_mut(ch) {
                    if self.seg_gain < target {
                        self.seg_gain = (self.seg_gain + step).min(target);
                    } else {
                        self.seg_gain = (self.seg_gain - step).max(target);
                    }
                    let g = self.seg_gain;
                    frame.iter_mut().for_each(|s| *s *= g);
                }
            }
            f += len.max(1);
        }

        // 2. Égaliseur et crossfeed, fondus lors d'un changement de réglage.
        if self.transition_left > 0 {
            let alt = &mut self.alt[..data.len()];
            alt.copy_from_slice(data);
            self.old.process(alt, ch, rate);
            self.chain.process(data, ch, rate);
            let total = self.transition_len as f32;
            for (k, (frame, old)) in data.chunks_exact_mut(ch).zip(alt.chunks_exact(ch)).enumerate() {
                let left = self.transition_left.saturating_sub(k);
                if left == 0 {
                    break;
                }
                let t = 1.0 - left as f32 / total;
                for (s, o) in frame.iter_mut().zip(old.iter()) {
                    *s = *o + (*s - *o) * t;
                }
            }
            self.transition_left = self.transition_left.saturating_sub(frames);
            if self.transition_left == 0 {
                if let Some(p) = self.pending.take() {
                    self.start_transition(p);
                }
            }
        } else if !self.chain.is_identity() {
            self.chain.process(data, ch, rate);
        }

        // 3. Volume global (volume, atténuation, minuterie).
        let target = shared.master_gain();
        if self.master == target {
            if target != 1.0 {
                data.iter_mut().for_each(|s| *s *= target);
            }
        } else {
            let step = 1.0 / (rate as f32 * MASTER_RAMP_SECONDS);
            for frame in data.chunks_exact_mut(ch) {
                if self.master < target {
                    self.master = (self.master + step).min(target);
                } else {
                    self.master = (self.master - step).max(target);
                }
                let g = self.master;
                frame.iter_mut().for_each(|s| *s *= g);
            }
        }

        // 4. Limiteur (uniquement si un gain peut dépasser 0 dBFS).
        if self.control.dsp.limiter {
            self.limiter.process_slice(data, ch, rate);
        }

        // 5. Fondu de pause et de reprise.
        let epoch = shared.pause_epoch.load(Ordering::Acquire);
        if epoch != self.pause_epoch {
            self.pause_epoch = epoch;
            self.pause = shared.pause_current();
        }
        let target = shared.pause_target();
        if self.pause != target || self.pause != 1.0 {
            let step = 1.0 / (rate as f32 * PAUSE_RAMP_SECONDS);
            for frame in data.chunks_exact_mut(ch) {
                if self.pause < target {
                    self.pause = (self.pause + step).min(target);
                } else if self.pause > target {
                    self.pause = (self.pause - step).max(target);
                }
                let g = self.pause;
                if g != 1.0 {
                    frame.iter_mut().for_each(|s| *s *= g);
                }
            }
            shared.pause_current.store(self.pause.to_bits(), Ordering::Release);
        }
    }

    fn segment_at(&self, pos: u64) -> (Option<GainSegment>, Option<u64>) {
        let segs = &self.control.segments[..self.control.segment_count];
        let mut found = None;
        let mut next = None;
        for (i, s) in segs.iter().enumerate() {
            if s.start <= pos {
                found = Some(*s);
                next = segs.get(i + 1).map(|n| n.start).filter(|n| *n > pos);
            } else {
                if found.is_none() {
                    next = Some(s.start);
                }
                break;
            }
        }
        (found, next)
    }

    fn convert(&mut self, src: &[f32], dst: &mut [u8]) {
        match self.format {
            OutFormat::F32 => {
                for (s, d) in src.iter().zip(dst.chunks_exact_mut(4)) {
                    d.copy_from_slice(&s.to_le_bytes());
                }
            }
            OutFormat::I32 => {
                for (s, d) in src.iter().zip(dst.chunks_exact_mut(4)) {
                    let v = (*s as f64 * 2_147_483_648.0).round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                    d.copy_from_slice(&v.to_le_bytes());
                }
            }
            OutFormat::I24 => {
                for (s, d) in src.iter().zip(dst.chunks_exact_mut(3)) {
                    let v = (*s as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                    let b = v.to_le_bytes();
                    d.copy_from_slice(&b[..3]);
                }
            }
            OutFormat::I16 | OutFormat::Iec61937 => {
                for (s, d) in src.iter().zip(dst.chunks_exact_mut(2)) {
                    let x = *s * 32_768.0;
                    // Un échantillon déjà exact sur 16 bits reste intact
                    // (bit-perfect) ; seul un signal traité reçoit un dither TPDF.
                    let x = if x == x.trunc() { x } else { x + self.tpdf() };
                    let v = x.round().clamp(-32_768.0, 32_767.0) as i16;
                    d.copy_from_slice(&v.to_le_bytes());
                }
            }
        }
    }

    fn render_raw(&mut self, ring: &ByteRing, out: &mut [u8], frames: usize) -> usize {
        let fb = self.format.bytes_per_sample() * self.channels;
        let want = (frames * fb).min(out.len());
        let got = ring.read(&mut out[..want]) / fb;
        let bps = self.format.bytes_per_sample();
        if self.content == ContentKind::Dop {
            if got > 0 {
                // Octet de poids fort du premier canal de la dernière trame.
                self.dop_marker = out[(got - 1) * fb + bps - 1];
            }
            // Silence DSD (0x69) avec marqueurs DoP alternés : le DAC reste
            // verrouillé en mode DSD pendant une sous-alimentation.
            for f in got..frames {
                let marker = if self.dop_marker == 0x05 { 0xFA } else { 0x05 };
                self.dop_marker = marker;
                for c in 0..self.channels {
                    let o = f * fb + c * bps;
                    let sample = &mut out[o..o + bps];
                    sample.fill(0);
                    sample[bps - 1] = marker;
                    sample[bps - 2] = 0x69;
                    sample[bps - 3] = 0x69;
                }
            }
        } else {
            out[got * fb..want].fill(0);
        }
        got
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::default_eq_bands;

    fn ring_with(frames: &[f32], ch: usize) -> ByteRing {
        let r = ByteRing::new(1 << 18, 4 * ch);
        let bytes: Vec<u8> = frames.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(r.write(&bytes), bytes.len());
        r
    }

    fn decode_i16(out: &[u8]) -> Vec<i16> {
        out.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn seize_bits_restent_exacts() {
        let shared = RenderShared::new();
        let src: Vec<f32> = (0..2000).map(|i| ((i * 37 % 2000) as i32 - 1000) as f32 / 32768.0).collect();
        let ring = ring_with(&src, 2);
        let mut r = Renderer::new(2, 44_100, OutFormat::I16, ContentKind::Pcm, &shared);
        let mut out = vec![0u8; 1000 * 2 * 2];
        assert_eq!(r.render(&ring, &shared, &mut out, 1000), (0, 1000));
        let got = decode_i16(&out);
        for (g, s) in got.iter().zip(src.iter()) {
            assert_eq!(*g as f32, s * 32768.0);
        }
    }

    #[test]
    fn egaliseur_applique_immediatement() {
        let shared = RenderShared::new();
        let src = vec![0.25f32; 48_000 * 2];
        let ring = ring_with(&src[..20_000], 2);
        let mut r = Renderer::new(2, 48_000, OutFormat::F32, ContentKind::Pcm, &shared);
        let mut out = vec![0u8; 512 * 8];
        r.render(&ring, &shared, &mut out, 512);
        // Préamplification de −6 dB : effective dès le rappel suivant (après le
        // fondu de 20 ms).
        let mut bands = default_eq_bands();
        bands.iter_mut().for_each(|b| b.gain_db = 0.0);
        shared.update(|c| c.dsp.eq = EqParams::design(true, &bands, -6.0, 48_000));
        for _ in 0..4 {
            r.render(&ring, &shared, &mut out, 512);
        }
        let last = f32::from_le_bytes([out[out.len() - 4], out[out.len() - 3], out[out.len() - 2], out[out.len() - 1]]);
        assert!((last - 0.25 * db_to_gain(-6.0)).abs() < 1e-3, "{last}");
    }

    #[test]
    fn gain_par_segment_et_volume() {
        let shared = RenderShared::new();
        let src = vec![0.5f32; 4000];
        let ring = ring_with(&src, 1);
        shared.update(|c| {
            c.set_segments(&[GainSegment { start: 0, gain: 1.0 }, GainSegment { start: 1000, gain: 0.5 }])
        });
        let mut r = Renderer::new(1, 48_000, OutFormat::F32, ContentKind::Pcm, &shared);
        let mut out = vec![0u8; 2000 * 4];
        r.render(&ring, &shared, &mut out, 2000);
        let v = |o: &[u8], i: usize| f32::from_le_bytes([o[i * 4], o[i * 4 + 1], o[i * 4 + 2], o[i * 4 + 3]]);
        assert_eq!(v(&out, 999), 0.5);
        // Frontière de morceau : saut net, sans rampe.
        assert_eq!(v(&out, 1000), 0.25);
        shared.set_master_gain(0.0);
        r.render(&ring, &shared, &mut out, 2000);
        assert_eq!(v(&out, 1999), 0.0);
    }

    #[test]
    fn fondu_de_reprise() {
        let shared = RenderShared::new();
        let ring = ring_with(&vec![0.5f32; 4000], 1);
        let mut r = Renderer::new(1, 48_000, OutFormat::F32, ContentKind::Pcm, &shared);
        let mut out = vec![0u8; 100 * 4];
        r.render(&ring, &shared, &mut out, 100);
        // Reprise : gain immédiatement nul, puis rampe vers 1.
        shared.set_pause_immediate(0.0);
        shared.set_pause_target(1.0);
        r.render(&ring, &shared, &mut out, 100);
        let premier = f32::from_le_bytes([out[0], out[1], out[2], out[3]]);
        assert!(premier < 0.01, "{premier}");
        let mut long = vec![0u8; 1000 * 4];
        r.render(&ring, &shared, &mut long, 1000);
        let dernier = f32::from_le_bytes([long[3996], long[3997], long[3998], long[3999]]);
        assert_eq!(dernier, 0.5);
    }

    #[test]
    fn dop_silence_garde_les_marqueurs() {
        let shared = RenderShared::new();
        let ring = ByteRing::new(4096, 8);
        // Une trame DoP stéréo avec le marqueur 0x05.
        let frame: Vec<u8> = [0x00u8, 0x11, 0x22, 0x05, 0x00, 0x33, 0x44, 0x05].to_vec();
        ring.write(&frame);
        let mut r = Renderer::new(2, 176_400, OutFormat::I32, ContentKind::Dop, &shared);
        let mut out = vec![0u8; 3 * 8];
        assert_eq!(r.render(&ring, &shared, &mut out, 3), (0, 1));
        assert_eq!(out[8 + 3], 0xFA);
        assert_eq!(out[8 + 2], 0x69);
        assert_eq!(out[16 + 3], 0x05);
    }
}
