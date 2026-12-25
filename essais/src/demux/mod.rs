//! Doublure du démultiplexeur.
//!
//! Le « chemin » d'un morceau simulé décrit le fichier par des champs séparés
//! par « ; » (voir `core/src/player/tests.rs`) : `rate=44100;bits=16;dur=5`.
//! Pour un vrai chemin, seuls les `.opus` et `.mp3` s'ouvrent : c'est le
//! secours de la bibliothèque quand la lecture des étiquettes échoue.

#[path = "../../../core/src/demux/cue.rs"]
pub mod cue;

use crate::audio::chmap::ChMap;
use crate::error::{CoreError, Result};
use crate::ff::Packet;

#[derive(Clone, Debug, Default)]
pub struct StreamInfo {
    pub codec: String,
    pub codec_long: String,
    pub codec_id_has_decoder: bool,
    pub profile_id: i32,
    pub profile: Option<String>,
    pub sample_rate: u32,
    pub dsd_byte_rate: u32,
    pub channels: ChMap,
    pub bits: u32,
    pub bitrate: u64,
    pub duration: f64,
    pub lossless: bool,
    pub is_dsd: bool,
    pub container: String,
}

impl StreamInfo {
    pub fn codec_label(&self) -> String {
        self.codec.to_uppercase()
    }

    pub fn immersive_label(&self) -> Option<&'static str> {
        None
    }

    pub fn is_hires(&self) -> bool {
        crate::audio::quality::is_hires_lossless(self.lossless, self.bits, self.sample_rate, self.is_dsd)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReplayGainInfo {
    pub track_gain: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain: Option<f32>,
    pub album_peak: Option<f32>,
}

pub struct CodecPar;

pub struct Demuxer {
    pub par: CodecPar,
    pub info: StreamInfo,
    pos: i64,
    seek_fails: bool,
    amp: f32,
}

/// Échantillons par paquet.
const PACKET: usize = 1024;

fn simulated(path: &str) -> Result<Demuxer> {
    let get = |k: &str| path.split(';').find_map(|p| p.strip_prefix(&format!("{k}=")).map(|v| v.to_string()));
    if get("absent").is_some() {
        return Err(CoreError::NotFound(path.into()));
    }
    let num = |k: &str, d: f64| get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
    let dop_only = get("dopseul").is_some();
    let dsd = get("dsd").is_some() || dop_only;
    let codec = if dop_only {
        "dsd_dop_seul"
    } else if dsd {
        "dsd_lsbf_planar"
    } else if get("hw").is_some() {
        "eac3"
    } else if get("float").is_some() {
        "pcm_f32le"
    } else {
        "flac"
    };
    let rate = if dsd { 352_800 } else { num("rate", 44_100.0) as u32 };
    Ok(Demuxer {
        par: CodecPar,
        info: StreamInfo {
            codec: codec.into(),
            codec_id_has_decoder: true,
            sample_rate: rate,
            dsd_byte_rate: if dsd { rate } else { 0 },
            channels: ChMap::stereo(),
            bits: if dsd { 1 } else { num("bits", 16.0) as u32 },
            duration: num("dur", 5.0),
            lossless: true,
            is_dsd: dsd,
            container: "flac".into(),
            ..Default::default()
        },
        pos: 0,
        seek_fails: get("seekko").is_some(),
        amp: num("amp", 0.1) as f32,
    })
}

impl Demuxer {
    pub fn open(path: &str) -> Result<Self> {
        if !path.contains(['/', '\\']) {
            return simulated(path);
        }
        let ext = path.rsplit('.').next().unwrap_or("");
        if ext != "opus" && ext != "mp3" {
            return Err(CoreError::Unsupported(path.to_string()));
        }
        Ok(Demuxer {
            par: CodecPar,
            info: StreamInfo {
                codec: ext.into(),
                sample_rate: 48_000,
                channels: ChMap::from_channels(if ext == "opus" { 12 } else { 2 }),
                duration: 10.0,
                ..Default::default()
            },
            pos: 0,
            seek_fails: false,
            amp: 0.1,
        })
    }

    pub fn read_packet(&mut self) -> Result<Option<Packet>> {
        let total = (self.info.duration * self.info.sample_rate as f64) as i64;
        if self.pos >= total {
            return Ok(None);
        }
        let n = (total - self.pos).min(PACKET as i64);
        let p = Packet { pts: self.pos, n: n as usize, amp: self.amp };
        self.pos += n;
        Ok(Some(p))
    }

    pub fn seek(&mut self, secs: f64) -> Result<()> {
        if self.seek_fails {
            return Err(CoreError::Ffmpeg { context: "seek".into(), message: "Input/output error".into() });
        }
        self.pos = (secs * self.info.sample_rate as f64) as i64 / PACKET as i64 * PACKET as i64;
        Ok(())
    }

    pub fn pts_to_secs(&self, pts: i64) -> f64 {
        pts as f64 / self.info.sample_rate as f64
    }

    pub fn tags(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    pub fn tag(&self, _key: &str) -> Option<String> {
        None
    }

    pub fn replaygain(&self) -> Option<ReplayGainInfo> {
        None
    }

    pub fn attached_picture(&self) -> Option<Vec<u8>> {
        None
    }
}
