//! DSD natif encapsulé dans du PCM (DoP) — portage de `audio/decode/ad_dsd.c`
//! de mpv. Chaque échantillon 32 bits porte un octet marqueur (0x05 / 0xFA en
//! alternance) et 16 bits DSD par canal. Le DAC USB doit reconnaître le DoP et
//! la sortie doit être bit-perfect (mode USB bit-perfect d'Android 14+).

use super::{AudioDecoder, DecodeStatus, DecodedFrame, DecoderKind};
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::demux::{CodecPar, StreamInfo};
use crate::error::{CoreError, Result};
use crate::ff::Packet;

const MAX_CH: usize = 8;

const DSD_CODECS: &[(&str, bool, bool)] = &[
    // (nom, LSB en premier, planaire)
    ("dsd_lsbf", true, false),
    ("dsd_lsbf_planar", true, true),
    ("dsd_msbf", false, false),
    ("dsd_msbf_planar", false, true),
];

pub fn supports(codec: &str) -> bool {
    DSD_CODECS.iter().any(|(n, _, _)| *n == codec)
}

pub struct DopDecoder {
    planar: bool,
    channels: usize,
    rate: u32,
    bits: [u8; 256],
    marker: bool,
    hold: Option<[u8; MAX_CH]>,
    warned_align: bool,
    config: OutputConfig,
    pending: Option<DecodedFrame>,
    eof: bool,
}

impl DopDecoder {
    pub fn new(_par: &CodecPar, info: &StreamInfo) -> Result<Self> {
        let Some(&(_, lsbf, planar)) = DSD_CODECS.iter().find(|(n, _, _)| *n == info.codec) else {
            return Err(CoreError::Unsupported(format!("DoP impossible pour « {} »", info.codec)));
        };
        // FFmpeg expose le débit en octets DSD par seconde divisé par 8 côté
        // `sample_rate` décodé ; le débit d'octets brut vaut sample_rate×8/8.
        let byte_rate = info.dsd_byte_rate;
        let channels = info.channels.num();
        if byte_rate < 352_800 || byte_rate % 2 != 0 || channels == 0 || channels > MAX_CH {
            return Err(CoreError::Unsupported("paramètres DSD incompatibles avec le DoP".into()));
        }
        let rate = byte_rate / 2;
        let mut bits = [0u8; 256];
        for (n, b) in bits.iter_mut().enumerate() {
            *b = if lsbf { (n as u8).reverse_bits() } else { n as u8 };
        }
        let chmap = crate::audio::chmap::ChMap::from_channels(channels).aaudio_order();
        Ok(DopDecoder {
            planar,
            channels,
            rate,
            bits,
            marker: false,
            hold: None,
            warned_align: false,
            config: OutputConfig {
                format: OutFormat::I32,
                rate,
                chmap,
                content: ContentKind::Dop,
                spatialize: false,
            },
            pending: None,
            eof: false,
        })
    }

    #[inline]
    fn in_byte(&self, data: &[u8], per_ch: usize, c: usize, i: usize) -> u8 {
        let mut i = i;
        if let Some(h) = &self.hold {
            if i == 0 {
                return h[c];
            }
            i -= 1;
        }
        let idx = if self.planar {
            c * per_ch + i
        } else {
            i * self.channels + c
        };
        self.bits[data[idx] as usize]
    }

    fn emit(&mut self, data: &[u8], pts: Option<i64>) {
        let nch = self.channels;
        let per_ch = data.len() / nch;
        if data.len() % nch != 0 && !self.warned_align {
            log::warn!("paquet DSD non aligné sur le nombre de canaux");
            self.warned_align = true;
        }
        let total = per_ch + usize::from(self.hold.is_some());
        let frames = total / 2;
        if frames == 0 {
            if per_ch > 0 {
                let mut h = [0u8; MAX_CH];
                for (c, hc) in h.iter_mut().enumerate().take(nch) {
                    *hc = self.in_byte(data, per_ch, c, total - 1);
                }
                self.hold = Some(h);
            }
            return;
        }
        let mut out = Vec::with_capacity(frames * nch * 4);
        for f in 0..frames {
            let marker: u32 = if self.marker { 0xfa } else { 0x05 };
            self.marker = !self.marker;
            for c in 0..nch {
                let b0 = self.in_byte(data, per_ch, c, f * 2) as u32;
                let b1 = self.in_byte(data, per_ch, c, f * 2 + 1) as u32;
                let v = (marker << 24) | (b0 << 16) | (b1 << 8);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        if total % 2 == 1 {
            let mut h = [0u8; MAX_CH];
            for (c, hc) in h.iter_mut().enumerate().take(nch) {
                *hc = self.in_byte(data, per_ch, c, total - 1);
            }
            self.hold = Some(h);
        } else {
            self.hold = None;
        }
        self.pending = Some(DecodedFrame::Raw {
            data: out,
            frames,
            pts,
        });
    }
}

impl AudioDecoder for DopDecoder {
    fn kind(&self) -> DecoderKind {
        DecoderKind::Dop
    }

    fn description(&self) -> String {
        format!("DSD → DoP ({} Hz porteuse)", self.rate)
    }

    fn fixed_output(&self) -> Option<OutputConfig> {
        Some(self.config.clone())
    }

    fn send_packet(&mut self, pkt: Option<&Packet>) -> Result<()> {
        match pkt {
            None => {
                // Un octet en attente n'est qu'une demi-trame DoP.
                self.hold = None;
                self.eof = true;
            }
            Some(p) => {
                let data = p.data().to_vec();
                self.emit(&data, p.pts());
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<DecodeStatus> {
        if let Some(f) = self.pending.take() {
            return Ok(DecodeStatus::Frame(f));
        }
        Ok(if self.eof {
            DecodeStatus::Eof
        } else {
            DecodeStatus::NeedInput
        })
    }

    fn flush(&mut self) {
        self.hold = None;
        self.marker = false;
        self.pending = None;
        self.eof = false;
    }
}
