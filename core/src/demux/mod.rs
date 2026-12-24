//! Démultiplexage — portage de la partie audio de `demux/demux_lavf.c` de mpv.
//!
//! Ouvre un fichier avec libavformat, choisit la meilleure piste audio, expose
//! les paramètres du codec, les métadonnées, la pochette intégrée, le
//! ReplayGain des données annexes et assure la recherche (seek).

pub mod cue;
mod fd;

use std::ffi::CStr;

use ffsys as sys;

use crate::audio::chmap::ChMap;
use crate::error::{CoreError, Result};
use crate::ff::{self, check, cstring, ChLayout, Packet};

/// Copie possédée de `AVCodecParameters` avec la base de temps du flux.
pub struct CodecPar {
    ptr: *mut sys::AVCodecParameters,
    tb: sys::AVRational,
}

// SAFETY: copie indépendante du contexte de démultiplexage.
unsafe impl Send for CodecPar {}

impl CodecPar {
    fn copy_from(src: *const sys::AVCodecParameters, tb: sys::AVRational) -> Result<Self> {
        // SAFETY: allocation puis copie profonde.
        unsafe {
            let mut p = sys::avcodec_parameters_alloc();
            if p.is_null() {
                return Err(CoreError::Ffmpeg {
                    context: "avcodec_parameters_alloc".into(),
                    message: crate::i18n::t("out_of_memory").into(),
                });
            }
            if let Err(e) = check(sys::avcodec_parameters_copy(p, src), "avcodec_parameters_copy") {
                sys::avcodec_parameters_free(&mut p);
                return Err(e);
            }
            Ok(CodecPar { ptr: p, tb })
        }
    }

    pub fn as_ptr(&self) -> *const sys::AVCodecParameters {
        self.ptr
    }

    pub fn time_base(&self) -> sys::AVRational {
        self.tb
    }

    pub fn codec_name(&self) -> String {
        ff::codec_name(unsafe { (*self.ptr).codec_id })
    }
}

impl Drop for CodecPar {
    fn drop(&mut self) {
        unsafe { sys::avcodec_parameters_free(&mut self.ptr) }
    }
}

const PROFILE_EAC3_DDP_ATMOS: i32 = 30;
const PROFILE_TRUEHD_ATMOS: i32 = 30;
const PROFILE_DTS_ES: i32 = 30;
const PROFILE_DTS_96_24: i32 = 40;
const PROFILE_DTS_HD_HRA: i32 = 50;
const PROFILE_DTS_HD_MA: i32 = 60;
const PROFILE_DTS_HD_MA_X: i32 = 61;
const PROFILE_DTS_HD_MA_X_IMAX: i32 = 62;
const PROFILE_DTS_EXPRESS: i32 = 70;

const LOSSLESS_CODECS: &[&str] = &[
    "flac", "alac", "wavpack", "ape", "tta", "tak", "mlp", "truehd", "shorten", "wmalossless",
    "dst", "mp4als", "ralf", "osq",
];

/// Description technique d'une piste audio.
#[derive(Clone, Debug, Default)]
pub struct StreamInfo {
    pub codec: String,
    pub codec_long: String,
    pub codec_id_has_decoder: bool,
    pub profile_id: i32,
    pub profile: Option<String>,
    /// Fréquence d'échantillonnage PCM (pour le DSD : octets/s par canal).
    pub sample_rate: u32,
    /// Débit d'octets DSD par canal (DSD64 = 352 800).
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
    pub fn is_atmos(&self) -> bool {
        (self.codec == "eac3" && self.profile_id == PROFILE_EAC3_DDP_ATMOS)
            || (self.codec == "truehd" && self.profile_id == PROFILE_TRUEHD_ATMOS)
            || self.codec == "ac4"
    }

    pub fn is_dts_hd(&self) -> bool {
        self.codec == "dts"
            && matches!(
                self.profile_id,
                PROFILE_DTS_HD_HRA | PROFILE_DTS_HD_MA | PROFILE_DTS_HD_MA_X | PROFILE_DTS_HD_MA_X_IMAX
            )
    }

    pub fn is_dts_x(&self) -> bool {
        self.codec == "dts" && matches!(self.profile_id, PROFILE_DTS_HD_MA_X | PROFILE_DTS_HD_MA_X_IMAX)
    }

    pub fn is_dolby(&self) -> bool {
        matches!(self.codec.as_str(), "ac3" | "eac3" | "truehd" | "ac4" | "mlp")
    }

    /// « Hi-Res Lossless » : règle commune (`audio::quality`), d'après la
    /// résolution réelle de la source (`bits_per_raw_sample` ou conteneur).
    pub fn is_hires(&self) -> bool {
        crate::audio::quality::is_hires_lossless(self.lossless, self.bits, self.sample_rate, self.is_dsd)
    }

    /// Libellé du format Dolby/DTS, s'il y a lieu.
    pub fn immersive_label(&self) -> Option<&'static str> {
        match self.codec.as_str() {
            "eac3" if self.is_atmos() => Some("Dolby Atmos"),
            "truehd" if self.is_atmos() => Some("Dolby Atmos (TrueHD)"),
            "ac4" => Some("Dolby AC-4"),
            "eac3" => Some("Dolby Digital Plus"),
            "ac3" => Some("Dolby Digital"),
            "truehd" | "mlp" => Some("Dolby TrueHD"),
            "dts" if self.is_dts_x() => Some("DTS:X"),
            "dts" if self.profile_id == PROFILE_DTS_HD_MA => Some("DTS-HD Master Audio"),
            "dts" if self.profile_id == PROFILE_DTS_HD_HRA => Some("DTS-HD High Resolution"),
            "dts" if self.profile_id == PROFILE_DTS_EXPRESS => Some("DTS Express"),
            "dts" if self.profile_id == PROFILE_DTS_ES => Some("DTS-ES"),
            "dts" if self.profile_id == PROFILE_DTS_96_24 => Some("DTS 96/24"),
            "dts" => Some("DTS"),
            _ => None,
        }
    }

    /// Nom commercial court du codec.
    pub fn codec_label(&self) -> String {
        if let Some(l) = self.immersive_label() {
            return l.to_string();
        }
        match self.codec.as_str() {
            "flac" => "FLAC".into(),
            "alac" => "ALAC".into(),
            "aac" => match self.profile.as_deref() {
                Some(p) if p.contains("HE") => format!("AAC ({p})"),
                _ => "AAC".into(),
            },
            "mp3" | "mp3float" => "MP3".into(),
            "opus" => "Opus".into(),
            "vorbis" => "Vorbis".into(),
            "wavpack" => "WavPack".into(),
            "ape" => "Monkey's Audio".into(),
            "musepack7" | "musepack8" => "Musepack".into(),
            "tta" => "TTA".into(),
            "tak" => "TAK".into(),
            "wmav1" | "wmav2" => "WMA".into(),
            "wmapro" => "WMA Pro".into(),
            "wmalossless" => "WMA Lossless".into(),
            c if c.starts_with("pcm_") => {
                if self.container == "aiff" {
                    "AIFF".into()
                } else if self.container == "wav" || self.container == "w64" {
                    "WAV".into()
                } else {
                    "PCM".into()
                }
            }
            c if c.starts_with("dsd_") => format!("DSD{}", self.dsd_multiple()),
            "dst" => format!("DST (DSD{})", self.dsd_multiple()),
            other => other.to_uppercase(),
        }
    }

    /// Multiple DSD (64, 128, 256…).
    pub fn dsd_multiple(&self) -> u32 {
        if self.dsd_byte_rate == 0 {
            return 0;
        }
        (self.dsd_byte_rate as f64 * 8.0 / 44100.0).round() as u32
    }
}

/// Valeurs ReplayGain (dB et crête linéaire).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReplayGainInfo {
    pub track_gain: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain: Option<f32>,
    pub album_peak: Option<f32>,
}

/// Chapitre (utile pour les fichiers d'album uniques).
#[derive(Clone, Debug)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: Option<String>,
}

pub struct Demuxer {
    ctx: *mut sys::AVFormatContext,
    /// Entrée par descripteur (« Ouvrir avec »), libérée après `ctx`.
    _input: Option<fd::FdInput>,
    stream_index: i32,
    pub par: CodecPar,
    pub info: StreamInfo,
    time_base: sys::AVRational,
    start_time: f64,
    eof: bool,
}

// SAFETY: le contexte n'est manipulé que par le thread propriétaire.
unsafe impl Send for Demuxer {}

/// Résolution réelle de la source : `bits_per_raw_sample` (renseigné d'après
/// l'en-tête du fichier : STREAMINFO FLAC, cookie ALAC…), sinon la taille
/// codée des formats PCM. Jamais le format de sortie du décodeur : un FLAC
/// 16 bits décodé en S32 reste un fichier 16 bits.
fn bits_for(par: *const sys::AVCodecParameters, codec: &str) -> u32 {
    // SAFETY: lecture de champs d'une structure valide.
    unsafe {
        if codec.starts_with("dsd_") || codec == "dst" {
            return 1;
        }
        let raw = (*par).bits_per_raw_sample;
        if raw > 0 {
            return raw as u32;
        }
        if codec.starts_with("pcm_") {
            let coded = (*par).bits_per_coded_sample;
            if coded > 0 {
                return coded as u32;
            }
        }
        0
    }
}

impl Demuxer {
    pub fn open(path: &str) -> Result<Self> {
        ff::init();
        let cpath = cstring(path)?;
        let mut ctx: *mut sys::AVFormatContext = std::ptr::null_mut();
        let input = fd::descriptor(path).map(fd::FdInput::open).transpose()?;
        // SAFETY: ouverture libavformat standard ; le contexte est fermé sur
        // tous les chemins d'erreur (`avformat_open_input` le libère lui-même
        // s'il échoue), avant l'entrée par descripteur.
        unsafe {
            if let Some(i) = &input {
                ctx = sys::avformat_alloc_context();
                if ctx.is_null() {
                    return Err(CoreError::Ffmpeg {
                        context: "avformat_alloc_context".into(),
                        message: crate::i18n::t("out_of_memory").into(),
                    });
                }
                (*ctx).pb = i.as_ptr();
            }
            let r = sys::avformat_open_input(&mut ctx, cpath.as_ptr(), std::ptr::null(), std::ptr::null_mut());
            if r < 0 {
                return Err(if r == sys::averror(libc::ENOENT) {
                    CoreError::NotFound(path.to_string())
                } else {
                    ff::ff_error(&crate::i18n::tf("opening", &[&path]), r)
                });
            }
            let close = |ctx: &mut *mut sys::AVFormatContext| sys::avformat_close_input(ctx);
            if let Err(e) = check(
                sys::avformat_find_stream_info(ctx, std::ptr::null_mut()),
                "avformat_find_stream_info",
            ) {
                close(&mut ctx);
                return Err(e);
            }
            let idx = sys::av_find_best_stream(
                ctx,
                sys::AVMediaType::AVMEDIA_TYPE_AUDIO,
                -1,
                -1,
                std::ptr::null_mut(),
                0,
            );
            if idx < 0 {
                close(&mut ctx);
                return Err(CoreError::Unsupported(crate::i18n::tf("no_audio_stream", &[&path])));
            }
            for i in 0..(*ctx).nb_streams {
                if i as i32 != idx {
                    (**(*ctx).streams.add(i as usize)).discard = sys::AVDiscard::AVDISCARD_ALL;
                }
            }
            let st = *(*ctx).streams.add(idx as usize);
            let tb = (*st).time_base;
            let par = match CodecPar::copy_from((*st).codecpar, tb) {
                Ok(p) => p,
                Err(e) => {
                    close(&mut ctx);
                    return Err(e);
                }
            };

            let cp = (*st).codecpar;
            let codec_id = (*cp).codec_id;
            let mut codec = ff::codec_name(codec_id);
            if codec == "none" && (*cp).codec_tag == u32::from_le_bytes(*b"ac-4") {
                codec = "ac4".into();
            }
            let profile_id = (*cp).profile;
            let layout = ChLayout::copy_from(&(*cp).ch_layout)
                .map(|l| l.normalized())
                .unwrap_or_else(|_| ChLayout::default_for(2));
            let mut channels = ChMap::from_av_mask(layout.mask());
            if channels.num() != layout.nb_channels() as usize {
                channels = ChMap::from_channels(layout.nb_channels().max(1) as usize).native_order();
            }
            let is_dsd = codec.starts_with("dsd_") || codec == "dst";
            let rate = (*cp).sample_rate.max(0) as u32;
            let duration = if (*st).duration != sys::AV_NOPTS_VALUE && (*st).duration > 0 {
                ff::ts_to_secs((*st).duration, tb)
            } else if (*ctx).duration != sys::AV_NOPTS_VALUE && (*ctx).duration > 0 {
                (*ctx).duration as f64 / sys::AV_TIME_BASE_I64 as f64
            } else {
                0.0
            };
            let start_time = if (*st).start_time != sys::AV_NOPTS_VALUE {
                ff::ts_to_secs((*st).start_time, tb)
            } else {
                0.0
            };
            let mut bitrate = (*cp).bit_rate.max(0) as u64;
            if bitrate == 0 && (*ctx).bit_rate > 0 {
                bitrate = (*ctx).bit_rate as u64;
            }
            let container = if (*ctx).iformat.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*(*ctx).iformat).name)
                    .to_string_lossy()
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .to_string()
            };
            let lossless = LOSSLESS_CODECS.contains(&codec.as_str())
                || codec.starts_with("pcm_")
                || is_dsd
                || (codec == "dts" && (profile_id == PROFILE_DTS_HD_MA || profile_id == PROFILE_DTS_HD_MA_X || profile_id == PROFILE_DTS_HD_MA_X_IMAX));

            let info = StreamInfo {
                codec_long: ff::codec_long_name(codec_id).unwrap_or_else(|| codec.clone()),
                codec_id_has_decoder: ff::has_decoder(codec_id),
                profile_id,
                profile: ff::profile_name(codec_id, profile_id),
                sample_rate: rate,
                dsd_byte_rate: if is_dsd { rate } else { 0 },
                bits: bits_for(cp, &codec),
                channels,
                bitrate,
                duration,
                lossless,
                is_dsd,
                container,
                codec,
            };

            Ok(Demuxer {
                ctx,
                _input: input,
                stream_index: idx,
                par,
                info,
                time_base: tb,
                start_time,
                eof: false,
            })
        }
    }

    pub fn time_base(&self) -> sys::AVRational {
        self.time_base
    }

    pub fn start_time(&self) -> f64 {
        self.start_time
    }

    pub fn is_eof(&self) -> bool {
        self.eof
    }

    /// Lit le prochain paquet de la piste audio ; `None` en fin de fichier.
    pub fn read_packet(&mut self) -> Result<Option<Packet>> {
        if self.eof {
            return Ok(None);
        }
        let mut pkt = Packet::new()?;
        loop {
            // SAFETY: contexte ouvert, paquet alloué.
            let r = unsafe { sys::av_read_frame(self.ctx, pkt.as_mut_ptr()) };
            if r == sys::AVERROR_EOF {
                self.eof = true;
                return Ok(None);
            }
            if r == sys::AVERROR_EAGAIN {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            if r < 0 {
                // Comme mpv : une erreur de lecture en fin de fichier tronqué
                // est traitée comme la fin du flux.
                log::warn!("lecture interrompue : {}", ff::err_string(r));
                self.eof = true;
                return Ok(None);
            }
            if pkt.stream_index() == self.stream_index {
                return Ok(Some(pkt));
            }
            pkt.unref();
        }
    }

    /// Positionne le flux juste avant `secs` (le décalage fin est fait par la
    /// chaîne de lecture, comme le « hr-seek » de mpv).
    pub fn seek(&mut self, secs: f64) -> Result<()> {
        let ts = ff::secs_to_ts(secs.max(0.0) + self.start_time, self.time_base);
        // SAFETY: contexte ouvert.
        let r = unsafe {
            sys::avformat_seek_file(self.ctx, self.stream_index, i64::MIN, ts, ts, 0)
        };
        if r < 0 {
            let r2 = unsafe {
                sys::av_seek_frame(self.ctx, self.stream_index, ts, sys::AVSEEK_FLAG_BACKWARD as i32)
            };
            check(r2, crate::i18n::t("seeking_in_file"))?;
        }
        self.eof = false;
        Ok(())
    }

    /// Métadonnées du conteneur puis de la piste.
    pub fn tags(&self) -> Vec<(String, String)> {
        // SAFETY: dictionnaires possédés par le contexte ouvert.
        unsafe {
            let mut v = ff::dict_entries((*self.ctx).metadata);
            let st = *(*self.ctx).streams.add(self.stream_index as usize);
            v.extend(ff::dict_entries((*st).metadata));
            v
        }
    }

    pub fn tag(&self, key: &str) -> Option<String> {
        self.tags()
            .into_iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Pochette intégrée (piste « attached_pic »).
    pub fn attached_picture(&self) -> Option<Vec<u8>> {
        // SAFETY: lecture des flux du contexte ouvert.
        unsafe {
            for i in 0..(*self.ctx).nb_streams {
                let st = *(*self.ctx).streams.add(i as usize);
                if (*st).disposition & sys::AV_DISPOSITION_ATTACHED_PIC as i32 != 0 {
                    let p = &(*st).attached_pic;
                    if !p.data.is_null() && p.size > 0 {
                        return Some(std::slice::from_raw_parts(p.data, p.size as usize).to_vec());
                    }
                }
            }
        }
        None
    }

    /// ReplayGain issu des données annexes du flux (`AV_PKT_DATA_REPLAYGAIN`).
    pub fn replaygain(&self) -> Option<ReplayGainInfo> {
        // SAFETY: tableau `coded_side_data` de `nb_coded_side_data` éléments.
        unsafe {
            let st = *(*self.ctx).streams.add(self.stream_index as usize);
            let cp = (*st).codecpar;
            for i in 0..(*cp).nb_coded_side_data.max(0) as usize {
                let sd = &*(*cp).coded_side_data.add(i);
                if sd.type_ == sys::AVPacketSideDataType::AV_PKT_DATA_REPLAYGAIN
                    && sd.size >= std::mem::size_of::<sys::AVReplayGain>()
                {
                    let rg = &*(sd.data as *const sys::AVReplayGain);
                    let gain = |g: i32| (g != i32::MIN).then(|| g as f32 / 100_000.0);
                    let peak = |p: u32| (p != 0).then(|| p as f32 / 100_000.0);
                    return Some(ReplayGainInfo {
                        track_gain: gain(rg.track_gain),
                        track_peak: peak(rg.track_peak),
                        album_gain: gain(rg.album_gain),
                        album_peak: peak(rg.album_peak),
                    });
                }
            }
        }
        None
    }

    pub fn chapters(&self) -> Vec<Chapter> {
        let mut out = Vec::new();
        // SAFETY: tableau de chapitres du contexte ouvert.
        unsafe {
            for i in 0..(*self.ctx).nb_chapters as usize {
                let c = &**(*self.ctx).chapters.add(i);
                let title = ff::dict_entries(c.metadata)
                    .into_iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("title"))
                    .map(|(_, v)| v);
                out.push(Chapter {
                    start: ff::ts_to_secs(c.start, c.time_base),
                    end: ff::ts_to_secs(c.end, c.time_base),
                    title,
                });
            }
        }
        out
    }

    /// Convertit un horodatage de paquet/trame en secondes depuis le début.
    pub fn pts_to_secs(&self, pts: i64) -> f64 {
        ff::ts_to_secs(pts, self.time_base) - self.start_time
    }
}

impl Drop for Demuxer {
    fn drop(&mut self) {
        // SAFETY: contexte ouvert par avformat_open_input.
        unsafe { sys::avformat_close_input(&mut self.ctx) }
    }
}
