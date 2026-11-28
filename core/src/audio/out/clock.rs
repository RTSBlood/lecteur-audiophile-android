//! Horloge de lecture : position réellement audible, en trames du tampon
//! logiciel, déduite des horodatages du périphérique.
//!
//! Le rappel temps réel publie des « ancres » (trame du tampon présentée à un
//! instant donné) calculées à partir de `AAudioStream_getTimestamp`, en tenant
//! compte du silence inséré lors des sous-alimentations et des sauts du tampon
//! (recherche). Les lecteurs (interface, moteur, Media3) en déduisent une
//! position :
//! - figée tant qu'aucun horodatage valide n'existe après un démarrage, une
//!   reprise ou une recherche (le son n'est pas encore audible) ;
//! - estimée (trames lues par le périphérique moins la latence matérielle
//!   mesurée) si les horodatages restent indisponibles plus de 400 ms ;
//! - monotone et lissée : les écarts sont rattrapés en modulant la vitesse de
//!   ±20 % au plus, jamais par un saut en arrière ; tant que la trame
//!   audible est antérieure à la position déjà affichée (fin du tampon du
//!   périphérique jouée à la reprise ou après une recherche), l'horloge
//!   attend au lieu d'avancer.
//!
//! Les positions des horodatages doivent rester dans le domaine des trames
//! écrites (`getFramesWritten`) : le flux n'est donc jamais vidé par
//! `AAudioStream_requestFlush`, qui, sur le chemin AudioTrack d'Android,
//! décale ce domaine (voir `Engine::discard_output`).
//!
//! Le module ne dépend ni de FFmpeg ni d'Android : il est testé sur l'hôte.

use std::sync::atomic::{fence, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};

use parking_lot::Mutex;

/// Écart au-delà duquel l'horloge saute en avant (ou se fige si elle est en
/// avance) au lieu de converger progressivement.
const JUMP_SECONDS: f64 = 0.15;
/// Variation de vitesse maximale pendant la convergence.
const SLEW_MAX: f64 = 0.20;
/// Au-delà de cet intervalle entre deux lectures, la prédiction n'a plus de
/// sens : on reprend la position mesurée.
const READ_GAP_SECONDS: f64 = 0.25;
/// Délai sans horodatage valide avant de recourir à l'estimation.
pub const FALLBACK_NS: i64 = 400_000_000;
/// Âge maximal d'une ancre issue d'un horodatage.
const MAX_ANCHOR_AGE_NS: i64 = 2_000_000_000;
/// Horodatage refusé s'il prétend dater du futur au-delà de cette marge.
const FUTURE_TOLERANCE_NS: i64 = 50_000_000;

/// Origine de la position publiée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockSource {
    /// Aucune ancre valide : horloge figée.
    Aucune,
    /// Horodatage matériel (`getTimestamp`).
    Horodatage,
    /// Estimation à partir des trames lues par le périphérique.
    Estimation,
}

impl ClockSource {
    fn code(self) -> u8 {
        match self {
            ClockSource::Aucune => 0,
            ClockSource::Horodatage => 1,
            ClockSource::Estimation => 2,
        }
    }

    fn from_code(c: u8) -> Self {
        match c {
            1 => ClockSource::Horodatage,
            2 => ClockSource::Estimation,
            _ => ClockSource::Aucune,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ClockSource::Aucune => "En attente du premier horodatage",
            ClockSource::Horodatage => "Horodatage matériel du périphérique",
            ClockSource::Estimation => "Estimation (horodatage indisponible)",
        }
    }
}

/// Ancre publiée par le rappel : la trame `ring` du tampon est présentée à
/// l'instant `time_ns` (CLOCK_MONOTONIC).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub epoch: u64,
    pub ring: f64,
    pub time_ns: i64,
    /// Fin du contenu remis au périphérique (trames du tampon) : la position
    /// ne peut pas la dépasser.
    pub cap: u64,
    pub source: ClockSource,
}

/// Ancre partagée, protégée par un verrou séquentiel (écrivain unique : le
/// rappel temps réel ; les lecteurs ne bloquent jamais l'écrivain).
struct Published {
    seq: AtomicU64,
    epoch: AtomicU64,
    ring: AtomicU64,
    time: AtomicI64,
    cap: AtomicU64,
    source: AtomicU8,
}

struct Smooth {
    running: bool,
    epoch: u64,
    out: f64,
    out_ns: i64,
    /// L'horloge attendait (figée ou en retard de la mesure) : la prochaine
    /// mesure en avance est rejointe directement, sans prédiction.
    holding: bool,
}

pub struct PlaybackClock {
    rate: f64,
    published: Published,
    epoch: AtomicU64,
    epoch_start_ns: AtomicI64,
    smooth: Mutex<Smooth>,
    latency_ms: AtomicU32,
    ts_valid: AtomicU64,
    ts_invalid: AtomicU64,
}

impl PlaybackClock {
    /// Horloge figée à la trame `start` du tampon.
    pub fn new(rate: f64, start: u64) -> Self {
        PlaybackClock {
            rate: rate.max(1.0),
            published: Published {
                seq: AtomicU64::new(0),
                epoch: AtomicU64::new(u64::MAX),
                ring: AtomicU64::new(0f64.to_bits()),
                time: AtomicI64::new(0),
                cap: AtomicU64::new(0),
                source: AtomicU8::new(0),
            },
            epoch: AtomicU64::new(0),
            epoch_start_ns: AtomicI64::new(0),
            smooth: Mutex::new(Smooth {
                running: false,
                epoch: 0,
                out: start as f64,
                out_ns: 0,
                holding: true,
            }),
            latency_ms: AtomicU32::new(f32::NAN.to_bits()),
            ts_valid: AtomicU64::new(0),
            ts_invalid: AtomicU64::new(0),
        }
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    // ------------------------------------------------------------------
    // Commandes du moteur
    // ------------------------------------------------------------------

    /// Fige l'horloge (pause) à la position actuellement audible.
    pub fn freeze(&self, now: i64) {
        self.position(now);
        self.smooth.lock().running = false;
    }

    /// Relance l'horloge : une nouvelle période commence, la position reste
    /// figée jusqu'au premier horodatage valide postérieur à `now`.
    pub fn resume(&self, now: i64) {
        let mut s = self.smooth.lock();
        let e = self.epoch.load(Ordering::Acquire).wrapping_add(1);
        self.epoch_start_ns.store(now, Ordering::Release);
        self.epoch.store(e, Ordering::Release);
        s.epoch = e;
        s.running = true;
        s.out_ns = now;
        s.holding = true;
    }

    /// Recherche / changement de morceau : l'horloge repart, figée, de la
    /// trame `ring`.
    pub fn reset(&self, ring: u64) {
        let mut s = self.smooth.lock();
        let e = self.epoch.load(Ordering::Acquire).wrapping_add(1);
        self.epoch.store(e, Ordering::Release);
        s.epoch = e;
        s.running = false;
        s.out = ring as f64;
        s.holding = true;
    }

    // ------------------------------------------------------------------
    // Côté rappel temps réel
    // ------------------------------------------------------------------

    /// Période en cours et instant de son début.
    pub fn current_epoch(&self) -> (u64, i64) {
        let e = self.epoch.load(Ordering::Acquire);
        (e, self.epoch_start_ns.load(Ordering::Acquire))
    }

    pub fn publish(&self, a: &Anchor) {
        let p = &self.published;
        let s = p.seq.load(Ordering::Relaxed);
        p.seq.store(s.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        p.epoch.store(a.epoch, Ordering::Relaxed);
        p.ring.store(a.ring.to_bits(), Ordering::Relaxed);
        p.time.store(a.time_ns, Ordering::Relaxed);
        p.cap.store(a.cap, Ordering::Relaxed);
        p.source.store(a.source.code(), Ordering::Relaxed);
        p.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    pub fn set_latency_ms(&self, ms: f32) {
        self.latency_ms.store(ms.to_bits(), Ordering::Relaxed);
    }

    pub fn count_timestamp(&self, valid: bool) {
        if valid {
            self.ts_valid.fetch_add(1, Ordering::Relaxed);
        } else {
            self.ts_invalid.fetch_add(1, Ordering::Relaxed);
        }
    }

    // ------------------------------------------------------------------
    // Lecteurs
    // ------------------------------------------------------------------

    fn read_anchor(&self) -> Option<Anchor> {
        let p = &self.published;
        for _ in 0..16 {
            let s1 = p.seq.load(Ordering::Acquire);
            if s1 & 1 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let epoch = p.epoch.load(Ordering::Relaxed);
            let ring = f64::from_bits(p.ring.load(Ordering::Relaxed));
            let time_ns = p.time.load(Ordering::Relaxed);
            let cap = p.cap.load(Ordering::Relaxed);
            let source = ClockSource::from_code(p.source.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if p.seq.load(Ordering::Relaxed) == s1 {
                return Some(Anchor {
                    epoch,
                    ring,
                    time_ns,
                    cap,
                    source,
                });
            }
        }
        None
    }

    /// Ancre de la période en cours, si elle existe.
    pub fn anchor(&self) -> Option<Anchor> {
        let e = self.epoch.load(Ordering::Acquire);
        self.read_anchor()
            .filter(|a| a.epoch == e && a.source != ClockSource::Aucune)
    }

    /// Position brute (non lissée) en trames du tampon, si une ancre existe.
    pub fn raw_position(&self, now: i64) -> Option<f64> {
        let a = self.anchor()?;
        Some((a.ring + (now - a.time_ns) as f64 * self.rate / 1e9).min(a.cap as f64))
    }

    /// Position audible lissée et monotone, en trames du tampon.
    pub fn position(&self, now: i64) -> f64 {
        let mut s = self.smooth.lock();
        if !s.running {
            return s.out;
        }
        let a = self.read_anchor().filter(|a| a.epoch == s.epoch && a.source != ClockSource::Aucune);
        let Some(a) = a else {
            s.out_ns = now;
            s.holding = true;
            return s.out;
        };
        let dt = (now - s.out_ns).max(0) as f64 / 1e9;
        let raw = (a.ring + (now - a.time_ns) as f64 * self.rate / 1e9).min(a.cap as f64);
        let predicted = s.out + dt * self.rate;
        let err = raw - predicted;
        let jump = JUMP_SECONDS * self.rate;
        let out = if raw <= s.out {
            // La trame audible est antérieure à la position déjà affichée
            // (fin du tampon du périphérique jouée à la reprise ou après une
            // recherche, sous-alimentation) : on attend sans reculer.
            s.holding = true;
            s.out
        } else if s.holding || dt > READ_GAP_SECONDS || err > jump {
            // Le son repart, lecture après une longue pause des lecteurs, ou
            // grand retard : on rejoint directement la position mesurée.
            s.holding = false;
            raw
        } else {
            let corr = SLEW_MAX * dt * self.rate;
            predicted + err.clamp(-corr, corr)
        };
        let out = out.min(a.cap as f64).max(s.out);
        s.out = out;
        s.out_ns = now;
        out
    }

    /// Source de la dernière ancre de la période en cours.
    pub fn source(&self) -> ClockSource {
        self.anchor().map(|a| a.source).unwrap_or(ClockSource::Aucune)
    }

    /// Latence de sortie mesurée (ms), si connue.
    pub fn latency_ms(&self) -> Option<f32> {
        let v = f32::from_bits(self.latency_ms.load(Ordering::Relaxed));
        v.is_finite().then_some(v)
    }

    /// Nombre d'horodatages acceptés et refusés depuis l'ouverture.
    pub fn timestamp_counts(&self) -> (u64, u64) {
        (
            self.ts_valid.load(Ordering::Relaxed),
            self.ts_invalid.load(Ordering::Relaxed),
        )
    }
}

/// Correspondance trames du périphérique → trames du tampon logiciel : chaque
/// rappel remplit `[dev, dev + len)` avec `content` trames du tampon à partir
/// de `ring`, suivies de silence. Les rappels contigus sont fusionnés.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    dev: i64,
    ring: u64,
    content: u64,
    len: u64,
}

const SPANS: usize = 32;

#[derive(Clone, Debug)]
pub struct DeviceMap {
    spans: [Span; SPANS],
    count: usize,
    next: usize,
}

impl Default for DeviceMap {
    fn default() -> Self {
        DeviceMap {
            spans: [Span::default(); SPANS],
            count: 0,
            next: 0,
        }
    }
}

impl DeviceMap {
    pub fn reset(&mut self) {
        self.count = 0;
        self.next = 0;
    }

    fn newest_index(&self) -> Option<usize> {
        (self.count > 0).then(|| (self.next + SPANS - 1) % SPANS)
    }

    pub fn record(&mut self, dev: i64, ring: u64, content: u64, len: u64) {
        if len == 0 {
            return;
        }
        if let Some(i) = self.newest_index() {
            let last = &mut self.spans[i];
            // Fusion si contigu : contenu après contenu, ou silence après
            // n'importe quel segment (la forme « contenu puis silence » reste).
            let contiguous = last.dev + last.len as i64 == dev && last.ring + last.content == ring;
            if contiguous && (last.content == last.len || content == 0) {
                last.len += len;
                last.content += content;
                return;
            }
        }
        self.spans[self.next] = Span {
            dev,
            ring,
            content: content.min(len),
            len,
        };
        self.next = (self.next + 1) % SPANS;
        self.count = (self.count + 1).min(SPANS);
    }

    /// Trame du tampon présentée à la trame `p` du périphérique.
    pub fn ring_at(&self, p: f64) -> Option<f64> {
        let mut oldest = None;
        for k in 0..self.count {
            let i = (self.next + SPANS - 1 - k) % SPANS;
            let s = &self.spans[i];
            if p >= s.dev as f64 {
                let off = p - s.dev as f64;
                return Some(s.ring as f64 + off.min(s.content as f64));
            }
            oldest = Some(*s);
        }
        let o = oldest?;
        Some(o.ring as f64 - (o.dev as f64 - p))
    }
}

/// Alimentation de l'horloge depuis le rappel temps réel : validation des
/// horodatages, mesure de la latence, estimation de repli.
#[derive(Clone, Debug, Default)]
pub struct ClockFeeder {
    map: DeviceMap,
    epoch: Option<u64>,
    epoch_start: i64,
    first_ts_pos: Option<i64>,
    last_ts_pos: i64,
    last_anchor: Option<Anchor>,
    hw_extra: Option<f64>,
    latency: Option<f64>,
    cap: u64,
}

/// Mesures d'un rappel.
#[derive(Clone, Copy, Debug)]
pub struct CallbackFrame {
    /// Trames écrites vers le périphérique avant ce rappel.
    pub dev_before: i64,
    /// Position de lecture du tampon avant ce rappel (trames).
    pub ring_before: u64,
    /// Trames de contenu remises (le reste du rappel est du silence).
    pub content: u64,
    /// Taille du rappel (trames).
    pub frames: u64,
    /// Horodatage `(trame, instant)` du périphérique, si disponible.
    pub timestamp: Option<(i64, i64)>,
    /// Trames lues par le périphérique, si disponible.
    pub frames_read: Option<i64>,
    /// Taille du tampon du périphérique (trames).
    pub buffer_frames: u32,
    pub now: i64,
}

impl ClockFeeder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, clock: &PlaybackClock, f: &CallbackFrame) {
        let rate = clock.rate();
        let (epoch, start) = clock.current_epoch();
        if self.epoch != Some(epoch) {
            self.epoch = Some(epoch);
            self.epoch_start = start;
            self.first_ts_pos = None;
            self.last_anchor = None;
            self.cap = 0;
        }
        self.map.record(f.dev_before, f.ring_before, f.content, f.frames);
        self.cap = self.cap.max(f.ring_before + f.content);
        let written_after = f.dev_before + f.frames as i64;

        let mut anchor = None;
        if let Some((pos, t)) = f.timestamp {
            let sane = pos >= 0
                && t > 0
                && t <= f.now + FUTURE_TOLERANCE_NS
                && pos <= written_after
                && t >= self.epoch_start
                && pos >= self.last_ts_pos;
            let mut valid = false;
            if sane {
                self.last_ts_pos = pos;
                match self.first_ts_pos {
                    None => self.first_ts_pos = Some(pos),
                    // La position doit avoir avancé depuis le démarrage : un
                    // horodatage figé n'indique pas encore de son audible.
                    Some(first) if pos > first => valid = true,
                    Some(_) => {}
                }
            }
            clock.count_timestamp(valid);
            if valid {
                if let Some(ring) = self.map.ring_at(pos as f64) {
                    anchor = Some(Anchor {
                        epoch,
                        ring,
                        time_ns: t,
                        cap: self.cap,
                        source: ClockSource::Horodatage,
                    });
                    let elapsed = (f.now - t).max(0) as f64 / 1e9 * rate;
                    let pending = (written_after - pos) as f64 - elapsed;
                    let ms = (pending.max(0.0) / rate * 1000.0).min(5000.0);
                    let lat = match self.latency {
                        Some(l) => l + (ms - l) * 0.1,
                        None => ms,
                    };
                    self.latency = Some(lat);
                    clock.set_latency_ms(lat as f32);
                    if let Some(read) = f.frames_read {
                        let extra = (read as f64 - (pos as f64 + elapsed)).max(0.0);
                        self.hw_extra = Some(match self.hw_extra {
                            Some(e) => e + (extra - e) * 0.1,
                            None => extra,
                        });
                    }
                }
            }
        }

        if anchor.is_none() {
            let recent = self
                .last_anchor
                .filter(|a| a.source == ClockSource::Horodatage && f.now - a.time_ns < MAX_ANCHOR_AGE_NS);
            if let Some(mut a) = recent {
                // On continue d'extrapoler depuis le dernier horodatage ; seule
                // la limite de contenu progresse.
                a.cap = self.cap;
                anchor = Some(a);
            } else if f.now - self.epoch_start > FALLBACK_NS {
                let extra = self.hw_extra.unwrap_or(0.0);
                let presented = match f.frames_read {
                    Some(read) => read as f64 - extra,
                    None => (written_after - f.buffer_frames as i64) as f64,
                };
                let presented = presented.min(written_after as f64);
                if let Some(ring) = self.map.ring_at(presented) {
                    anchor = Some(Anchor {
                        epoch,
                        ring,
                        time_ns: f.now,
                        cap: self.cap,
                        source: ClockSource::Estimation,
                    });
                    if self.latency.is_none() {
                        let ms = ((written_after as f64 - presented) / rate * 1000.0).max(0.0);
                        clock.set_latency_ms(ms as f32);
                    }
                }
            }
        }
        if let Some(a) = anchor {
            self.last_anchor = Some(a);
            clock.publish(&a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    const MS: i64 = 1_000_000;

    /// Simule un périphérique : rappels de 10 ms, latence de `latency` trames
    /// entre l'écriture et la présentation, horodatages disponibles à partir
    /// de `ts_from_ns`.
    struct Sim {
        clock: PlaybackClock,
        feeder: ClockFeeder,
        dev: i64,
        ring: u64,
        latency: i64,
        audible_from_ns: i64,
        ts_from_ns: i64,
    }

    impl Sim {
        fn new(latency_ms: i64) -> Sim {
            Sim {
                clock: PlaybackClock::new(RATE, 0),
                feeder: ClockFeeder::new(),
                dev: 0,
                ring: 0,
                latency: latency_ms * 48,
                audible_from_ns: 0,
                ts_from_ns: 0,
            }
        }

        fn start(&mut self, now: i64, ts_delay_ms: i64) {
            self.clock.resume(now);
            self.audible_from_ns = now + self.latency * 1_000_000_000 / RATE as i64;
            self.ts_from_ns = now + ts_delay_ms * MS;
        }

        /// Rappel de 10 ms à l'instant `now` ; `content` trames de contenu.
        fn callback(&mut self, now: i64, content: u64) {
            let frames = 480u64;
            // Trame présentée maintenant : écrite il y a `latency` trames.
            let presented = (self.dev - self.latency).max(0);
            let ts = (now >= self.ts_from_ns && presented > 0).then_some((presented, now));
            let f = CallbackFrame {
                dev_before: self.dev,
                ring_before: self.ring,
                content,
                frames,
                timestamp: ts,
                frames_read: Some(self.dev),
                buffer_frames: 960,
                now,
            };
            self.feeder.feed(&self.clock, &f);
            self.dev += frames as i64;
            self.ring += content;
        }
    }

    #[test]
    fn figee_jusqua_l_horodatage_puis_juste() {
        let mut sim = Sim::new(100);
        sim.start(0, 150);
        let mut t = 0;
        let mut last = 0.0;
        for _ in 0..100 {
            sim.callback(t, 480);
            let p = sim.clock.position(t + 5 * MS);
            assert!(p >= last, "monotone : {p} < {last}");
            last = p;
            if t < 150 * MS {
                // Avant le premier horodatage valide : rien n'est audible.
                assert_eq!(p, 0.0);
            }
            t += 10 * MS;
        }
        // Après 1 s : on entend la trame (t - latence).
        let expected = (t + 5 * MS - 100 * MS) as f64 / 1e9 * RATE;
        let p = sim.clock.position(t + 5 * MS);
        assert!((p - expected).abs() < 0.01 * RATE, "position {p} attendue {expected}");
    }

    #[test]
    fn pas_de_derive_sur_dix_minutes() {
        let mut sim = Sim::new(80);
        sim.start(0, 30);
        let mut t = 0;
        for _ in 0..60_000 {
            sim.callback(t, 480);
            t += 10 * MS;
        }
        let now = t;
        let expected = (now - 80 * MS) as f64 / 1e9 * RATE;
        let p = sim.clock.position(now);
        assert!((p - expected).abs() < 0.005 * RATE, "dérive : {p} vs {expected}");
    }

    #[test]
    fn repli_sur_estimation_sans_horodatage() {
        let mut sim = Sim::new(60);
        sim.start(0, 1_000_000_000);
        let mut t = 0;
        for _ in 0..100 {
            sim.callback(t, 480);
            t += 10 * MS;
        }
        assert_eq!(sim.clock.source(), ClockSource::Estimation);
        let p = sim.clock.position(t);
        assert!(p > 0.0);
        // Estimation à partir des trames lues : jamais en avance sur l'écrit.
        assert!(p <= sim.ring as f64);
    }

    #[test]
    fn pause_reprise_sans_retour_en_arriere() {
        let mut sim = Sim::new(100);
        sim.start(0, 20);
        let mut t = 0;
        for _ in 0..200 {
            sim.callback(t, 480);
            t += 10 * MS;
        }
        let avant = sim.clock.position(t);
        sim.clock.freeze(t);
        let fige = sim.clock.position(t + 500 * MS);
        assert!(fige >= avant);
        assert_eq!(sim.clock.position(t + 900 * MS), fige);
        // Reprise une seconde plus tard ; le périphérique reprend où il était.
        t += 1000 * MS;
        sim.clock.resume(t);
        sim.ts_from_ns = t + 40 * MS;
        let mut last = fige;
        let mut dernier_rappel = t;
        let mut presentee = 0;
        for _ in 0..100 {
            presentee = sim.dev - sim.latency;
            dernier_rappel = t;
            sim.callback(t, 480);
            let p = sim.clock.position(t + 3 * MS);
            assert!(p >= last, "retour en arrière après reprise");
            last = p;
            t += 10 * MS;
        }
        // Sans vidage, la fin du tampon du périphérique est la suite du
        // morceau : la position redevient exacte, sans décalage.
        let attendu = presentee as f64 + 0.003 * RATE;
        let p = sim.clock.position(dernier_rappel + 3 * MS);
        assert!((p - attendu).abs() < 0.005 * RATE, "décalage après reprise : {p} vs {attendu}");
    }

    #[test]
    fn recherche_sans_avance_puis_exacte() {
        // Lecture, pause, recherche : le tampon logiciel saute à la trame `r`
        // tandis que le périphérique (non vidé) joue encore la fin de son
        // tampon, issue de l'ancienne position, pendant 100 ms.
        let mut sim = Sim::new(100);
        sim.start(0, 20);
        let mut t = 0;
        for _ in 0..100 {
            sim.callback(t, 480);
            t += 10 * MS;
        }
        sim.clock.freeze(t);
        let r = sim.ring + 96_000;
        sim.ring = r;
        sim.clock.reset(r);
        assert_eq!(sim.clock.position(t + 50 * MS), r as f64);
        t += 200 * MS;
        let reprise = t;
        sim.clock.resume(t);
        sim.ts_from_ns = t;
        let mut last = r as f64;
        let mut dernier_rappel = t;
        for _ in 0..100 {
            dernier_rappel = t;
            sim.callback(t, 480);
            let p = sim.clock.position(t + 5 * MS);
            assert!(p >= last, "retour en arrière après la recherche");
            if t + 5 * MS < reprise + 90 * MS {
                // Ancienne fin de tampon : l'horloge attend au point visé.
                assert_eq!(p, r as f64, "l'horloge avance avant le son ({} ms)", (t - reprise) / MS);
            }
            last = p;
            t += 10 * MS;
        }
        // Ensuite : r + (temps écoulé depuis la reprise − latence), sans retard.
        let attendu = r as f64 + (dernier_rappel + 5 * MS - reprise - 100 * MS) as f64 / 1e9 * RATE;
        let p = sim.clock.position(dernier_rappel + 5 * MS);
        assert!((p - attendu).abs() < 0.005 * RATE, "position {p} attendue {attendu}");
    }

    #[test]
    fn sous_alimentation_plafonnee() {
        let mut sim = Sim::new(50);
        sim.start(0, 20);
        let mut t = 0;
        for _ in 0..50 {
            sim.callback(t, 480);
            t += 10 * MS;
        }
        let total = sim.ring;
        // Plus de données : silence.
        for _ in 0..50 {
            sim.callback(t, 0);
            t += 10 * MS;
        }
        let p = sim.clock.position(t);
        assert!(p <= total as f64 + 0.5);
        assert!(p >= total as f64 - 0.06 * RATE);
    }

    #[test]
    fn correspondance_avec_silence() {
        let mut m = DeviceMap::default();
        m.record(0, 0, 480, 480);
        m.record(480, 480, 100, 480);
        m.record(960, 580, 480, 480);
        assert_eq!(m.ring_at(240.0), Some(240.0));
        assert_eq!(m.ring_at(500.0), Some(500.0));
        // Dans le silence : le contenu n'avance plus.
        assert_eq!(m.ring_at(700.0), Some(580.0));
        assert_eq!(m.ring_at(1000.0), Some(620.0));
    }
}
