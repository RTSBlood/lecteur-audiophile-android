//! Chaîne de lecture d'un morceau : démultiplexeur → décodeur → conversion →
//! virtualisation éventuelle (le gain ReplayGain est appliqué par le rendu
//! temps réel, après le tampon). Équivalent de l'assemblage
//! `f_demux_in` + `f_decoder_wrapper` + `f_output_chain` de mpv pour une piste.

use crate::audio::chmap::ChMap;
use crate::audio::decode::{self, AudioDecoder, DecodeStatus, DecodedFrame, DecoderChoice, DecoderKind};
use crate::audio::filter::binaural::Binaural;
use crate::audio::filter::resample::Resampler;
use crate::audio::filter::PcmBlock;
use crate::audio::format::OutputConfig;
use crate::demux::{Demuxer, StreamInfo};
use crate::error::{CoreError, Result};
use crate::platform::{AudioSettings, DeviceCaps};

use super::queue::QueueEntry;

/// Format PCM attendu en sortie de chaîne.
#[derive(Clone, Debug, PartialEq)]
pub struct PcmTarget {
    pub rate: u32,
    /// Disposition de sortie en ordre natif FFmpeg.
    pub layout: ChMap,
    /// Rendre le multicanal en binaural (casque sans Spatializer).
    pub binaural: bool,
}

pub enum PipeOut {
    Pcm(PcmBlock),
    /// Données déjà au format du périphérique (passthrough, DoP).
    Raw { data: Vec<u8>, frames: usize },
}

pub struct TrackPipeline {
    pub entry: QueueEntry,
    demux: Demuxer,
    decoder: Box<dyn AudioDecoder>,
    choices: Vec<DecoderChoice>,
    choice_idx: usize,
    resampler: Option<Resampler>,
    resampler_key: (u64, u32),
    binaural: Option<Binaural>,
    target: Option<PcmTarget>,
    gain: f32,
    pub info: StreamInfo,
    /// Bornes de la piste dans le fichier (secondes).
    start: f64,
    end: Option<f64>,
    drop_until: Option<f64>,
    /// Position (secondes, relative au fichier) de la fin du dernier bloc.
    pos: f64,
    eof: bool,
    decoder_sent_eof: bool,
    decode_errors: u32,
    pub decoder_changed: bool,
    pub last_frame_layout: Option<ChMap>,
    pub last_frame_rate: u32,
}

impl TrackPipeline {
    pub fn open(entry: QueueEntry, settings: &AudioSettings, caps: &DeviceCaps) -> Result<Self> {
        let demux = Demuxer::open(&entry.item.path)?;
        let info = demux.info.clone();
        let choices = decode::candidates(&info, settings, caps);
        if choices.is_empty() {
            return Err(CoreError::Unsupported(format!(
                "aucun décodeur disponible pour {} ({})",
                info.codec_label(),
                info.codec
            )));
        }
        let (decoder, choice_idx) = decode::open_first(&choices, &demux.par, &info)?;
        let start = entry.item.start_ms.max(0) as f64 / 1000.0;
        let end = entry.item.end_ms.map(|e| e as f64 / 1000.0);
        let mut p = TrackPipeline {
            entry,
            demux,
            decoder,
            choices,
            choice_idx,
            resampler: None,
            resampler_key: (0, 0),
            binaural: None,
            target: None,
            gain: 1.0,
            info,
            start,
            end,
            drop_until: None,
            pos: start,
            eof: false,
            decoder_sent_eof: false,
            decode_errors: 0,
            decoder_changed: false,
            last_frame_layout: None,
            last_frame_rate: 0,
        };
        if start > 0.0 {
            p.seek(0.0)?;
        }
        Ok(p)
    }

    pub fn decoder_kind(&self) -> DecoderKind {
        self.decoder.kind()
    }

    pub fn decoder_description(&self) -> String {
        self.decoder.description()
    }

    /// Configuration imposée par le décodeur (passthrough / DoP).
    pub fn fixed_output(&self) -> Option<OutputConfig> {
        self.decoder.fixed_output()
    }

    pub fn set_target(&mut self, target: PcmTarget) {
        if self.target.as_ref() != Some(&target) {
            self.target = Some(target);
            self.resampler = None;
            self.binaural = None;
        }
    }

    pub fn target(&self) -> Option<&PcmTarget> {
        self.target.as_ref()
    }

    /// Gain ReplayGain du morceau. Il n'est pas appliqué ici mais par le
    /// rendu temps réel (segment de gain), afin qu'un changement de réglage
    /// soit entendu immédiatement ; la valeur sert au fondu enchaîné et à
    /// l'inspecteur.
    pub fn set_gain(&mut self, g: f32) {
        self.gain = g;
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Durée de la piste en secondes (0 si inconnue).
    pub fn duration(&self) -> f64 {
        match self.end {
            Some(e) => (e - self.start).max(0.0),
            None => {
                if self.entry.item.duration_ms > 0 && self.info.duration <= 0.0 {
                    self.entry.item.duration_ms as f64 / 1000.0
                } else {
                    (self.info.duration - self.start).max(0.0)
                }
            }
        }
    }

    /// Position décodée, relative au début de la piste.
    pub fn position(&self) -> f64 {
        (self.pos - self.start).max(0.0)
    }

    pub fn remaining(&self) -> Option<f64> {
        let d = self.duration();
        (d > 0.0).then(|| (d - self.position()).max(0.0))
    }

    pub fn is_eof(&self) -> bool {
        self.eof
    }

    /// Recherche précise à `t` secondes depuis le début de la piste.
    pub fn seek(&mut self, t: f64) -> Result<()> {
        let target = self.start + t.max(0.0);
        self.demux.seek(target)?;
        self.decoder.flush();
        if let Some(r) = self.resampler.as_mut() {
            r.reset();
        }
        self.binaural = None;
        self.drop_until = Some(target);
        self.pos = target;
        self.eof = false;
        self.decoder_sent_eof = false;
        Ok(())
    }

    /// Bascule sur le décodeur suivant de la liste après une erreur (repli
    /// MediaCodec → libavcodec), en reprenant à la position courante.
    fn fallback(&mut self, err: CoreError) -> Result<()> {
        let resume = self.position();
        for i in (self.choice_idx + 1)..self.choices.len() {
            match decode::open(&self.choices[i], &self.demux.par, &self.info) {
                Ok(d) => {
                    log::warn!(
                        "{} défaillant ({err}), repli sur {:?}",
                        self.decoder.description(),
                        self.choices[i]
                    );
                    self.decoder = d;
                    self.choice_idx = i;
                    self.decoder_changed = true;
                    return self.seek(resume);
                }
                Err(e) => log::warn!("repli {:?} impossible : {e}", self.choices[i]),
            }
        }
        Err(err)
    }

    fn feed(&mut self) -> Result<()> {
        if self.decoder_sent_eof {
            return Ok(());
        }
        match self.demux.read_packet()? {
            Some(pkt) => {
                if let (Some(end), Some(pts)) = (self.end, pkt.pts()) {
                    if self.demux.pts_to_secs(pts) >= end + 0.5 {
                        self.decoder.send_packet(None)?;
                        self.decoder_sent_eof = true;
                        return Ok(());
                    }
                }
                self.decoder.send_packet(Some(&pkt))
            }
            None => {
                self.decoder_sent_eof = true;
                self.decoder.send_packet(None)
            }
        }
    }

    /// Produit le prochain bloc, ou `None` en fin de piste.
    pub fn read(&mut self) -> Result<Option<PipeOut>> {
        loop {
            if self.eof {
                return Ok(None);
            }
            let status = match self.decoder.receive() {
                Ok(s) => s,
                Err(e) => {
                    self.decode_errors += 1;
                    if self.choice_idx + 1 < self.choices.len() {
                        self.fallback(e)?;
                        continue;
                    }
                    if self.decode_errors > 50 {
                        return Err(e);
                    }
                    log::warn!("erreur de décodage ignorée : {e}");
                    continue;
                }
            };
            match status {
                DecodeStatus::Frame(frame) => {
                    if let Some(out) = self.process(frame)? {
                        return Ok(Some(out));
                    }
                }
                DecodeStatus::NeedInput => {
                    if let Err(e) = self.feed() {
                        if self.choice_idx + 1 < self.choices.len() {
                            self.fallback(e)?;
                        } else {
                            return Err(e);
                        }
                    }
                }
                DecodeStatus::Eof => {
                    self.eof = true;
                    if let Some(r) = self.resampler.as_mut() {
                        if let Some(mut b) = r.drain()? {
                            if let Some(bin) = self.binaural.as_mut() {
                                b = bin.process(&b);
                            }
                            return Ok(Some(PipeOut::Pcm(b)));
                        }
                    }
                    return Ok(None);
                }
            }
        }
    }

    fn process(&mut self, frame: DecodedFrame) -> Result<Option<PipeOut>> {
        match frame {
            DecodedFrame::Raw { data, frames, pts } => {
                let rate = self.decoder.fixed_output().map(|c| c.rate).unwrap_or(48000) as f64;
                let t0 = pts.map(|p| self.demux.pts_to_secs(p)).unwrap_or(self.pos);
                let dur = frames as f64 / rate;
                self.pos = t0 + dur;
                if let Some(d) = self.drop_until {
                    if t0 + dur <= d {
                        return Ok(None);
                    }
                    self.drop_until = None;
                }
                if let Some(end) = self.end {
                    if t0 >= end {
                        self.eof = true;
                        return Ok(None);
                    }
                }
                Ok(Some(PipeOut::Raw { data, frames }))
            }
            DecodedFrame::Pcm(frame) => {
                let Some(target) = self.target.clone() else {
                    return Err(CoreError::Invalid("format de sortie non défini".into()));
                };
                let in_rate = frame.sample_rate().max(1) as f64;
                let t0 = frame.pts().map(|p| self.demux.pts_to_secs(p)).unwrap_or(self.pos);
                let dur = frame.nb_samples() as f64 / in_rate;

                let src_layout = frame.layout()?.normalized();
                let mut src_map = ChMap::from_av_mask(src_layout.mask());
                if src_map.num() != src_layout.nb_channels() as usize {
                    src_map = ChMap::from_channels(src_layout.nb_channels().max(1) as usize).native_order();
                }
                self.last_frame_layout = Some(src_map.clone());
                self.last_frame_rate = frame.sample_rate().max(0) as u32;

                let use_binaural = target.binaural && src_map.num() > 2;
                let out_map = if use_binaural { src_map.clone() } else { target.layout.clone() };
                let key = (out_map.to_av_mask(), target.rate);
                if self.resampler.is_none() || self.resampler_key != key {
                    self.resampler = Some(Resampler::new(key.0, key.1)?);
                    self.resampler_key = key;
                }
                let mut block = self
                    .resampler
                    .as_mut()
                    .expect("rééchantillonneur initialisé")
                    .process(&frame)?;

                if use_binaural {
                    let rebuild = match &self.binaural {
                        Some(b) => b.layout() != &src_map || b.rate() != target.rate,
                        None => true,
                    };
                    if rebuild {
                        self.binaural = Some(Binaural::new(src_map.clone(), target.rate));
                    }
                    block = self.binaural.as_mut().expect("binaural initialisé").process(&block);
                } else {
                    self.binaural = None;
                }

                self.pos = t0 + dur;

                // Découpe précise après une recherche (hr-seek de mpv).
                if let Some(d) = self.drop_until {
                    if t0 + dur <= d {
                        return Ok(None);
                    }
                    if d > t0 {
                        let skip = ((d - t0) * target.rate as f64).round() as usize;
                        block.skip_frames(skip);
                    }
                    self.drop_until = None;
                }
                // Fin de piste CUE.
                if let Some(end) = self.end {
                    if t0 >= end {
                        self.eof = true;
                        return Ok(None);
                    }
                    if t0 + dur > end {
                        let keep = ((end - t0) * target.rate as f64).round().max(0.0) as usize;
                        block.truncate_frames(keep);
                        self.eof = true;
                    }
                }
                if block.frames() == 0 {
                    return Ok(None);
                }
                Ok(Some(PipeOut::Pcm(block)))
            }
        }
    }
}
