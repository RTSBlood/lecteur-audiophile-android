//! Décodeur matériel Android (NDK `AMediaCodec`) pour Dolby Atmos (E-AC-3 JOC),
//! AC-4, Dolby Digital (Plus), TrueHD et DTS lorsque le constructeur fournit
//! un décodeur. Le démultiplexage reste assuré par libavformat ; ce module
//! remplace `ad_lavc` dans la chaîne (« hwdec » audio, absent de mpv).

use std::ffi::{c_char, c_void, CString};
use std::time::{Duration, Instant};

use ffsys as sys;

use super::{AudioDecoder, DecodeStatus, DecodedFrame, DecoderKind};
use crate::audio::chmap::{ChMap, ALL_SPEAKERS};
use crate::demux::{CodecPar, StreamInfo};
use crate::error::{CoreError, Result};
use crate::ff::{ChLayout, Frame, Packet};

type AMediaCodec = c_void;
type AMediaFormat = c_void;

#[repr(C)]
#[derive(Default)]
struct BufferInfo {
    offset: i32,
    size: i32,
    presentation_time_us: i64,
    flags: u32,
}

const FLAG_END_OF_STREAM: u32 = 4;
const INFO_TRY_AGAIN_LATER: isize = -1;
const INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
const INFO_OUTPUT_BUFFERS_CHANGED: isize = -3;
const AMEDIA_OK: i32 = 0;

const ENCODING_PCM_16BIT: i32 = 2;
const ENCODING_PCM_FLOAT: i32 = 4;
const ENCODING_PCM_24BIT_PACKED: i32 = 21;
const ENCODING_PCM_32BIT: i32 = 22;

/// Valeur de `MediaFormat.KEY_MAX_OUTPUT_CHANNEL_COUNT` (« max-output-channel-count »,
/// Android 12L+) : aucune limite, comme ExoPlayer (Media3). Sans cette
/// clé, le décodeur Dolby du téléphone mélange lui-même le
/// Dolby Atmos en stéréo, et le spatialiseur d'Android ne reçoit plus que ces
/// deux voies au lieu du 5.1 / 7.1.4 d'origine.
const MAX_OUTPUT_CHANNELS_ALL: i32 = 99;

#[link(name = "mediandk")]
extern "C" {
    fn AMediaCodec_createCodecByName(name: *const c_char) -> *mut AMediaCodec;
    fn AMediaCodec_createDecoderByType(mime: *const c_char) -> *mut AMediaCodec;
    fn AMediaCodec_configure(
        codec: *mut AMediaCodec,
        format: *const AMediaFormat,
        surface: *mut c_void,
        crypto: *mut c_void,
        flags: u32,
    ) -> i32;
    fn AMediaCodec_start(codec: *mut AMediaCodec) -> i32;
    fn AMediaCodec_stop(codec: *mut AMediaCodec) -> i32;
    fn AMediaCodec_flush(codec: *mut AMediaCodec) -> i32;
    fn AMediaCodec_delete(codec: *mut AMediaCodec) -> i32;
    fn AMediaCodec_dequeueInputBuffer(codec: *mut AMediaCodec, timeout_us: i64) -> isize;
    fn AMediaCodec_getInputBuffer(codec: *mut AMediaCodec, idx: usize, out_size: *mut usize) -> *mut u8;
    fn AMediaCodec_queueInputBuffer(
        codec: *mut AMediaCodec,
        idx: usize,
        offset: libc::off_t,
        size: usize,
        time: u64,
        flags: u32,
    ) -> i32;
    fn AMediaCodec_dequeueOutputBuffer(codec: *mut AMediaCodec, info: *mut BufferInfo, timeout_us: i64) -> isize;
    fn AMediaCodec_getOutputBuffer(codec: *mut AMediaCodec, idx: usize, out_size: *mut usize) -> *mut u8;
    fn AMediaCodec_getOutputFormat(codec: *mut AMediaCodec) -> *mut AMediaFormat;
    fn AMediaCodec_releaseOutputBuffer(codec: *mut AMediaCodec, idx: usize, render: bool) -> i32;
    fn AMediaFormat_new() -> *mut AMediaFormat;
    fn AMediaFormat_delete(format: *mut AMediaFormat) -> i32;
    fn AMediaFormat_setString(format: *mut AMediaFormat, name: *const c_char, value: *const c_char);
    fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
    fn AMediaFormat_getInt32(format: *mut AMediaFormat, name: *const c_char, out: *mut i32) -> bool;
}

struct PendingInput {
    data: Vec<u8>,
    pts_us: i64,
    eos: bool,
}

pub struct MediaCodecDecoder {
    codec: *mut AMediaCodec,
    name: String,
    mime: String,
    time_base: sys::AVRational,
    is_ac4: bool,
    pending: Option<PendingInput>,
    eos_sent: bool,
    eof: bool,
    out_rate: i32,
    out_channels: i32,
    out_encoding: i32,
    out_order: ChMap,
}

// SAFETY: AMediaCodec est utilisé en mode synchrone par un seul thread.
unsafe impl Send for MediaCodecDecoder {}

/// Les échantillons AC-4 d'un conteneur MP4 doivent être transformés en
/// trames de synchro (en-tête 0xAC40), comme le fait MPEG4Extractor d'Android.
fn ac4_sync_frame(data: &[u8]) -> Vec<u8> {
    if data.len() >= 2 && data[0] == 0xAC && (data[1] == 0x40 || data[1] == 0x41) {
        return data.to_vec();
    }
    let n = data.len();
    let mut out = Vec::with_capacity(n + 7);
    out.extend_from_slice(&[0xAC, 0x40]);
    if n < 0xFFFF {
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.extend_from_slice(&[0xFF, 0xFF, (n >> 16) as u8, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(data);
    out
}

/// Masque de canaux Java (`AudioFormat.CHANNEL_OUT_*`) → carte dans l'ordre
/// des données. Le masque Java vaut le masque AAudio décalé de 2 bits.
fn java_mask_to_chmap(mask: i32) -> Option<ChMap> {
    if mask <= 0 {
        return None;
    }
    let aaudio = (mask as u32) >> 2;
    let mut v: Vec<_> = ALL_SPEAKERS
        .iter()
        .copied()
        .filter(|s| aaudio & (1u32 << s.aaudio_bit()) != 0)
        .collect();
    v.sort_by_key(|s| s.aaudio_bit());
    (!v.is_empty()).then_some(ChMap(v))
}

impl MediaCodecDecoder {
    pub fn new(par: &CodecPar, info: &StreamInfo, mime: &str, name: &str) -> Result<Self> {
        let cmime = CString::new(mime).map_err(|_| CoreError::Invalid(mime.into()))?;
        // SAFETY: appels NDK documentés ; chaque objet créé est libéré sur
        // tous les chemins d'erreur.
        unsafe {
            let mut codec = std::ptr::null_mut();
            if !name.is_empty() {
                if let Ok(cname) = CString::new(name) {
                    codec = AMediaCodec_createCodecByName(cname.as_ptr());
                }
            }
            if codec.is_null() {
                codec = AMediaCodec_createDecoderByType(cmime.as_ptr());
            }
            if codec.is_null() {
                return Err(CoreError::MediaCodec(crate::i18n::tf("mc_no_decoder", &[&mime])));
            }

            // Tous les canaux sont demandés : la disposition réellement produite
            // (5.1, 7.1, 5.1.2, 7.1.4…) est lue dans le format de sortie et
            // transmise telle quelle à Android, qui la spatialise ou la mélange.
            let configure = |with_float: bool, all_channels: bool| -> i32 {
                let fmt = AMediaFormat_new();
                AMediaFormat_setString(fmt, c"mime".as_ptr(), cmime.as_ptr());
                AMediaFormat_setInt32(fmt, c"sample-rate".as_ptr(), info.sample_rate.max(8000) as i32);
                AMediaFormat_setInt32(
                    fmt,
                    c"channel-count".as_ptr(),
                    info.channels.num().max(1) as i32,
                );
                AMediaFormat_setInt32(fmt, c"max-input-size".as_ptr(), 1 << 17);
                if with_float {
                    AMediaFormat_setInt32(fmt, c"pcm-encoding".as_ptr(), ENCODING_PCM_FLOAT);
                }
                if all_channels {
                    AMediaFormat_setInt32(fmt, c"max-output-channel-count".as_ptr(), MAX_OUTPUT_CHANNELS_ALL);
                }
                let r = AMediaCodec_configure(codec, fmt, std::ptr::null_mut(), std::ptr::null_mut(), 0);
                AMediaFormat_delete(fmt);
                r
            };
            // Un décodeur qui refuserait une clé retombe sur la configuration
            // la plus simple (celle des versions précédentes).
            let mut r = configure(true, true);
            for (with_float, all_channels) in [(false, true), (true, false), (false, false)] {
                if r == AMEDIA_OK {
                    break;
                }
                r = configure(with_float, all_channels);
            }
            if r != AMEDIA_OK {
                AMediaCodec_delete(codec);
                return Err(CoreError::MediaCodec(crate::i18n::tf("mc_config_refused", &[&mime, &r])));
            }
            if AMediaCodec_start(codec) != AMEDIA_OK {
                AMediaCodec_delete(codec);
                return Err(CoreError::MediaCodec(crate::i18n::tf("mc_start_failed", &[&mime])));
            }

            Ok(MediaCodecDecoder {
                codec,
                name: if name.is_empty() { mime.to_string() } else { name.to_string() },
                mime: mime.to_string(),
                time_base: par.time_base(),
                is_ac4: info.codec == "ac4",
                pending: None,
                eos_sent: false,
                eof: false,
                out_rate: info.sample_rate as i32,
                out_channels: info.channels.num() as i32,
                out_encoding: ENCODING_PCM_16BIT,
                out_order: ChMap::from_channels(info.channels.num()),
            })
        }
    }

    fn pts_to_us(&self, pts: Option<i64>) -> i64 {
        let tb = self.time_base;
        match pts {
            Some(p) if tb.den != 0 => (p as i128 * tb.num as i128 * 1_000_000 / tb.den as i128) as i64,
            _ => 0,
        }
    }

    fn us_to_pts(&self, us: i64) -> i64 {
        let tb = self.time_base;
        if tb.num == 0 {
            return us;
        }
        (us as i128 * tb.den as i128 / (tb.num as i128 * 1_000_000)) as i64
    }

    /// Tente de remettre le paquet en attente au codec (sans bloquer).
    fn try_queue_input(&mut self) -> Result<()> {
        let Some(p) = self.pending.as_ref() else {
            return Ok(());
        };
        // SAFETY: codec démarré ; l'indice provient de dequeueInputBuffer.
        unsafe {
            let idx = AMediaCodec_dequeueInputBuffer(self.codec, 0);
            if idx < 0 {
                return Ok(());
            }
            let mut cap: usize = 0;
            let buf = AMediaCodec_getInputBuffer(self.codec, idx as usize, &mut cap);
            if buf.is_null() {
                return Err(CoreError::MediaCodec(crate::i18n::t("mc_no_input_buffer").into()));
            }
            let n = p.data.len().min(cap);
            if n < p.data.len() {
                log::warn!("paquet tronqué pour {} ({} > {})", self.mime, p.data.len(), cap);
            }
            std::ptr::copy_nonoverlapping(p.data.as_ptr(), buf, n);
            let flags = if p.eos { FLAG_END_OF_STREAM } else { 0 };
            let r = AMediaCodec_queueInputBuffer(self.codec, idx as usize, 0, n, p.pts_us.max(0) as u64, flags);
            if r != AMEDIA_OK {
                return Err(CoreError::MediaCodec(format!("queueInputBuffer ({r})")));
            }
            if p.eos {
                self.eos_sent = true;
            }
        }
        self.pending = None;
        Ok(())
    }

    fn read_output_format(&mut self) {
        // SAFETY: format renvoyé par le codec, libéré après lecture.
        unsafe {
            let fmt = AMediaCodec_getOutputFormat(self.codec);
            if fmt.is_null() {
                return;
            }
            let mut v = 0i32;
            if AMediaFormat_getInt32(fmt, c"sample-rate".as_ptr(), &mut v) {
                self.out_rate = v;
            }
            if AMediaFormat_getInt32(fmt, c"channel-count".as_ptr(), &mut v) {
                self.out_channels = v;
            }
            self.out_encoding = if AMediaFormat_getInt32(fmt, c"pcm-encoding".as_ptr(), &mut v) {
                v
            } else {
                ENCODING_PCM_16BIT
            };
            let mut mask = 0i32;
            let order = if AMediaFormat_getInt32(fmt, c"channel-mask".as_ptr(), &mut mask) {
                java_mask_to_chmap(mask)
            } else {
                None
            };
            self.out_order = match order {
                Some(m) if m.num() == self.out_channels as usize => m,
                _ => ChMap::from_channels(self.out_channels.max(1) as usize).aaudio_order(),
            };
            AMediaFormat_delete(fmt);
            log::info!(
                "{} : sortie {} Hz, {} canaux, encodage {}",
                self.name,
                self.out_rate,
                self.out_channels,
                self.out_encoding
            );
        }
    }

    /// Copie un tampon PCM entrelacé du codec dans une AVFrame en ordre natif.
    fn make_frame(&self, data: &[u8], pts_us: i64) -> Result<Frame> {
        let ch = self.out_channels.max(1) as usize;
        let (fmt, in_bytes) = match self.out_encoding {
            ENCODING_PCM_FLOAT => (sys::AVSampleFormat::AV_SAMPLE_FMT_FLT, 4),
            ENCODING_PCM_32BIT => (sys::AVSampleFormat::AV_SAMPLE_FMT_S32, 4),
            ENCODING_PCM_24BIT_PACKED => (sys::AVSampleFormat::AV_SAMPLE_FMT_S32, 3),
            _ => (sys::AVSampleFormat::AV_SAMPLE_FMT_S16, 2),
        };
        let out_bytes = if in_bytes == 3 { 4 } else { in_bytes };
        let frames = data.len() / (ch * in_bytes);
        let native = self.out_order.native_order();
        let layout = ChLayout::from_mask(native.to_av_mask()).unwrap_or_else(|_| ChLayout::default_for(ch as i32));
        let mut frame = Frame::alloc_audio(fmt, &layout, self.out_rate.max(1), frames as i32)?;
        // Position dans les données source de chaque canal natif.
        let perm: Vec<usize> = native
            .0
            .iter()
            .map(|s| self.out_order.0.iter().position(|x| x == s).unwrap_or(0))
            .collect();
        let dst = frame.data_mut(0);
        // SAFETY: la trame a été allouée pour `frames × ch × out_bytes` octets.
        unsafe {
            let dst = std::slice::from_raw_parts_mut(dst, frames * ch * out_bytes);
            for f in 0..frames {
                for (c, src_c) in perm.iter().enumerate() {
                    let s = (f * ch + src_c) * in_bytes;
                    let d = (f * ch + c) * out_bytes;
                    if in_bytes == 3 {
                        dst[d] = 0;
                        dst[d + 1] = data[s];
                        dst[d + 2] = data[s + 1];
                        dst[d + 3] = data[s + 2];
                    } else {
                        dst[d..d + out_bytes].copy_from_slice(&data[s..s + in_bytes]);
                    }
                }
            }
        }
        frame.set_pts(Some(self.us_to_pts(pts_us)));
        Ok(frame)
    }
}

impl AudioDecoder for MediaCodecDecoder {
    fn kind(&self) -> DecoderKind {
        DecoderKind::Materiel
    }

    fn description(&self) -> String {
        format!("{} ({})", self.name, self.mime)
    }

    fn send_packet(&mut self, pkt: Option<&Packet>) -> Result<()> {
        if self.eos_sent || self.pending.is_some() {
            return Ok(());
        }
        self.pending = Some(match pkt {
            None => PendingInput {
                data: Vec::new(),
                pts_us: 0,
                eos: true,
            },
            Some(p) => PendingInput {
                data: if self.is_ac4 {
                    ac4_sync_frame(p.data())
                } else {
                    p.data().to_vec()
                },
                pts_us: self.pts_to_us(p.pts()),
                eos: false,
            },
        });
        self.try_queue_input()
    }

    fn receive(&mut self) -> Result<DecodeStatus> {
        if self.eof {
            return Ok(DecodeStatus::Eof);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            self.try_queue_input()?;
            let waiting = self.pending.is_some() || self.eos_sent;
            let mut info = BufferInfo::default();
            // SAFETY: codec démarré.
            let idx = unsafe {
                AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, if waiting { 10_000 } else { 0 })
            };
            if idx >= 0 {
                let mut result = None;
                if info.size > 0 {
                    let mut size = 0usize;
                    // SAFETY: indice valide renvoyé par dequeueOutputBuffer.
                    let buf = unsafe { AMediaCodec_getOutputBuffer(self.codec, idx as usize, &mut size) };
                    if !buf.is_null() {
                        let start = info.offset.max(0) as usize;
                        let len = (info.size as usize).min(size.saturating_sub(start));
                        // SAFETY: la plage [start, start+len) est dans le tampon.
                        let data = unsafe { std::slice::from_raw_parts(buf.add(start), len) };
                        result = Some(self.make_frame(data, info.presentation_time_us));
                    }
                }
                // SAFETY: rend le tampon au codec.
                unsafe { AMediaCodec_releaseOutputBuffer(self.codec, idx as usize, false) };
                if info.flags & FLAG_END_OF_STREAM != 0 {
                    self.eof = true;
                }
                match result {
                    Some(Ok(f)) if f.nb_samples() > 0 => return Ok(DecodeStatus::Frame(DecodedFrame::Pcm(f))),
                    Some(Err(e)) => return Err(e),
                    _ => {
                        if self.eof {
                            return Ok(DecodeStatus::Eof);
                        }
                        continue;
                    }
                }
            } else if idx == INFO_OUTPUT_FORMAT_CHANGED {
                self.read_output_format();
            } else if idx == INFO_OUTPUT_BUFFERS_CHANGED {
                continue;
            } else if idx == INFO_TRY_AGAIN_LATER {
                if !waiting {
                    return Ok(DecodeStatus::NeedInput);
                }
                if self.pending.is_none() && !self.eos_sent {
                    return Ok(DecodeStatus::NeedInput);
                }
                if Instant::now() > deadline {
                    return Err(CoreError::MediaCodec(crate::i18n::tf("mc_not_responding", &[&self.name])));
                }
            } else {
                return Err(CoreError::MediaCodec(format!("dequeueOutputBuffer ({idx})")));
            }
        }
    }

    fn flush(&mut self) {
        // SAFETY: codec démarré.
        unsafe { AMediaCodec_flush(self.codec) };
        self.pending = None;
        self.eos_sent = false;
        self.eof = false;
    }
}

impl Drop for MediaCodecDecoder {
    fn drop(&mut self) {
        // SAFETY: arrêt et libération du codec possédé.
        unsafe {
            AMediaCodec_stop(self.codec);
            AMediaCodec_delete(self.codec);
        }
    }
}
