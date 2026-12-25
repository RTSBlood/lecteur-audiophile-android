//! Doublure des décodeurs : amplitude constante, ou mots DoP vides.

use crate::audio::chmap::ChMap;
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::demux::{CodecPar, StreamInfo};
use crate::error::Result;
use crate::ff;
use crate::platform::{AudioSettings, DeviceCaps, DsdMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DecoderKind {
    Logiciel,
    Materiel,
    Passthrough,
    Dop,
}

impl DecoderKind {
    pub fn label(self) -> &'static str {
        "faux"
    }
}

pub enum DecodedFrame {
    Pcm(ff::Frame),
    Raw { data: Vec<u8>, frames: usize, pts: Option<i64> },
}

pub enum DecodeStatus {
    Frame(DecodedFrame),
    NeedInput,
    Eof,
}

pub trait AudioDecoder: Send {
    fn kind(&self) -> DecoderKind;
    fn description(&self) -> String;
    fn send_packet(&mut self, pkt: Option<&ff::Packet>) -> Result<()>;
    fn receive(&mut self) -> Result<DecodeStatus>;
    fn flush(&mut self);
    fn fixed_output(&self) -> Option<OutputConfig> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DecoderChoice {
    Dop,
    Lavc,
}

/// Même règle que `core/src/audio/decode/mod.rs` pour le DoP.
pub fn candidates(info: &StreamInfo, settings: &AudioSettings, caps: &DeviceCaps) -> Vec<DecoderChoice> {
    let mut l = Vec::new();
    if info.is_dsd && settings.dsd_mode == DsdMode::Dop && caps.usb_dac {
        l.push(DecoderChoice::Dop);
    }
    if info.codec != "dsd_dop_seul" {
        l.push(DecoderChoice::Lavc);
    }
    l
}

pub fn open(choice: &DecoderChoice, _par: &CodecPar, info: &StreamInfo) -> Result<Box<dyn AudioDecoder>> {
    Ok(Box::new(Faux { hw: info.codec == "eac3", dop: *choice == DecoderChoice::Dop, rate: info.sample_rate, pending: None, eof: false }))
}

pub fn open_first(list: &[DecoderChoice], par: &CodecPar, info: &StreamInfo) -> Result<(Box<dyn AudioDecoder>, usize)> {
    Ok((open(&list[0], par, info)?, 0))
}

struct Faux {
    hw: bool,
    dop: bool,
    rate: u32,
    pending: Option<DecodedFrame>,
    eof: bool,
}

impl AudioDecoder for Faux {
    fn kind(&self) -> DecoderKind {
        if self.dop { DecoderKind::Dop } else if self.hw { DecoderKind::Materiel } else { DecoderKind::Logiciel }
    }
    fn description(&self) -> String {
        "faux".into()
    }
    fn fixed_output(&self) -> Option<OutputConfig> {
        self.dop.then(|| OutputConfig {
            format: OutFormat::I32,
            rate: self.rate / 2,
            chmap: ChMap::stereo(),
            content: ContentKind::Dop,
            spatialize: false,
        })
    }
    fn send_packet(&mut self, pkt: Option<&ff::Packet>) -> Result<()> {
        match pkt {
            None => self.eof = true,
            Some(p) if self.dop => {
                let frames = p.n / 2;
                self.pending = Some(DecodedFrame::Raw { data: vec![0; frames * 8], frames, pts: Some(p.pts) })
            }
            Some(p) => {
                self.pending = Some(DecodedFrame::Pcm(ff::Frame {
                    data: vec![p.amp; p.n * 2],
                    ch: 2,
                    rate: self.rate as i32,
                    pts: p.pts,
                }))
            }
        }
        Ok(())
    }
    fn receive(&mut self) -> Result<DecodeStatus> {
        if let Some(f) = self.pending.take() {
            return Ok(DecodeStatus::Frame(f));
        }
        Ok(if self.eof { DecodeStatus::Eof } else { DecodeStatus::NeedInput })
    }
    fn flush(&mut self) {
        self.pending = None;
        self.eof = false;
    }
}
