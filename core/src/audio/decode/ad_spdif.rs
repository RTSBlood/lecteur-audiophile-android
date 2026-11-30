//! Passthrough IEC 61937 — portage de `audio/decode/ad_spdif.c` de mpv.
//!
//! Les paquets compressés (AC-3, E-AC-3 dont Atmos, DTS, DTS-HD, TrueHD dont
//! Atmos) sont encapsulés par le multiplexeur « spdif » de libavformat et
//! envoyés tels quels à l'ampli/barre de son via HDMI ou USB.

use std::ffi::c_void;

use ffsys as sys;

use super::{AudioDecoder, DecodeStatus, DecodedFrame, DecoderKind};
use crate::audio::chmap::ChMap;
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::demux::{CodecPar, StreamInfo};
use crate::error::{CoreError, Result};
use crate::ff::{self, check, Packet};

const OUTBUF_SIZE: usize = 65536;
const PROFILE_DTS_HD_HRA: i32 = 50;
const PROFILE_DTS_HD_MA: i32 = 60;
const PROFILE_DTS_HD_MA_X: i32 = 61;
const PROFILE_DTS_HD_MA_X_IMAX: i32 = 62;
const PROFILE_UNKNOWN: i32 = -99;

/// Tampon de sortie du multiplexeur, partagé avec le rappel AVIO.
struct OutBuf {
    data: Vec<u8>,
}

unsafe extern "C" fn write_packet(opaque: *mut c_void, buf: *const u8, size: i32) -> i32 {
    // SAFETY: `opaque` pointe vers l'OutBuf possédé par le décodeur, vivant
    // tant que le contexte AVIO existe.
    let out = &mut *(opaque as *mut OutBuf);
    if size <= 0 || buf.is_null() {
        return 0;
    }
    let left = OUTBUF_SIZE.saturating_sub(out.data.len());
    let n = (size as usize).min(left);
    if n < size as usize {
        log::error!("paquet S/PDIF trop grand");
    }
    out.data.extend_from_slice(std::slice::from_raw_parts(buf, n));
    n as i32
}

pub struct SpdifDecoder {
    codec: String,
    codec_id: sys::AVCodecID,
    profile: i32,
    codec_rate: i32,
    use_dts_hd: bool,
    lavf: *mut sys::AVFormatContext,
    out: Box<OutBuf>,
    config: OutputConfig,
    pending: Option<DecodedFrame>,
    eof: bool,
    dropped_startup: u32,
}

// SAFETY: contexte libavformat utilisé par un seul thread.
unsafe impl Send for SpdifDecoder {}

fn dts_profile_maybe_hd(p: i32) -> bool {
    matches!(
        p,
        PROFILE_DTS_HD_HRA | PROFILE_DTS_HD_MA | PROFILE_DTS_HD_MA_X | PROFILE_DTS_HD_MA_X_IMAX | PROFILE_UNKNOWN
    )
}

fn truehd_has_major_sync(data: &[u8]) -> bool {
    data.len() >= 8 && u32::from_be_bytes([data[4], data[5], data[6], data[7]]) == 0xf872_6fba
}

impl SpdifDecoder {
    pub fn new(par: &CodecPar, info: &StreamInfo, dts_hd: bool) -> Result<Self> {
        let codec = info.codec.clone();
        let (samplerate, channels) = match codec.as_str() {
            "ac3" => (if info.sample_rate > 0 { info.sample_rate } else { 48000 }, 2),
            "eac3" => (192000, 2),
            "truehd" => (192000, 8),
            "dts" => {
                let profile = info.profile_id;
                if dts_hd && dts_profile_maybe_hd(profile) {
                    (192000, if profile == PROFILE_DTS_HD_HRA { 2 } else { 8 })
                } else {
                    (if info.sample_rate > 44100 { 48000 } else { 44100 }, 2)
                }
            }
            other => {
                return Err(CoreError::Unsupported(crate::i18n::tf("passthrough_impossible", &[&other])))
            }
        };
        let config = OutputConfig {
            format: OutFormat::Iec61937,
            rate: samplerate,
            chmap: ChMap::from_channels(channels).aaudio_order(),
            content: ContentKind::Passthrough,
            spatialize: false,
        };
        Ok(SpdifDecoder {
            codec,
            // SAFETY: lecture d'un champ d'une structure valide.
            codec_id: unsafe { (*par.as_ptr()).codec_id },
            profile: info.profile_id,
            codec_rate: info.sample_rate as i32,
            use_dts_hd: dts_hd,
            lavf: std::ptr::null_mut(),
            out: Box::new(OutBuf {
                data: Vec::with_capacity(OUTBUF_SIZE),
            }),
            config,
            pending: None,
            eof: false,
            dropped_startup: 0,
        })
    }

    fn init_muxer(&mut self) -> Result<()> {
        // SAFETY: séquence de `init_filter` de mpv ; toutes les ressources
        // sont rattachées à `self.lavf` et libérées par `close_muxer`.
        unsafe {
            let mut ctx: *mut sys::AVFormatContext = std::ptr::null_mut();
            check(
                sys::avformat_alloc_output_context2(
                    &mut ctx,
                    std::ptr::null(),
                    c"spdif".as_ptr(),
                    std::ptr::null(),
                ),
                "avformat_alloc_output_context2(spdif)",
            )?;
            self.lavf = ctx;

            let buffer = sys::av_mallocz(OUTBUF_SIZE) as *mut u8;
            if buffer.is_null() {
                self.close_muxer(false);
                return Err(CoreError::Output(format!("{} (S/PDIF)", crate::i18n::t("out_of_memory"))));
            }
            let pb = sys::avio_alloc_context(
                buffer,
                OUTBUF_SIZE as i32,
                1,
                &mut *self.out as *mut OutBuf as *mut c_void,
                None,
                Some(write_packet),
                None,
            );
            if pb.is_null() {
                sys::av_free(buffer as *mut c_void);
                self.close_muxer(false);
                return Err(CoreError::Output(crate::i18n::tf("call_failed", &[&"avio_alloc_context"])));
            }
            (*pb).direct = 1;
            (*ctx).pb = pb;

            let stream = sys::avformat_new_stream(ctx, std::ptr::null());
            if stream.is_null() {
                self.close_muxer(false);
                return Err(CoreError::Output(crate::i18n::tf("call_failed", &[&"avformat_new_stream"])));
            }
            (*(*stream).codecpar).codec_type = sys::AVMediaType::AVMEDIA_TYPE_AUDIO;
            (*(*stream).codecpar).codec_id = self.codec_id;
            (*(*stream).codecpar).sample_rate = if self.codec == "ac3" || self.codec == "dts" {
                if self.codec_rate > 0 {
                    self.codec_rate
                } else {
                    48000
                }
            } else {
                self.config.rate as i32
            };

            let mut opts: *mut sys::AVDictionary = std::ptr::null_mut();
            if self.codec == "dts" && self.use_dts_hd && dts_profile_maybe_hd(self.profile) {
                let n: i64 = if self.profile == PROFILE_DTS_HD_HRA { 2 } else { 8 };
                sys::av_dict_set_int(&mut opts, c"dtshd_rate".as_ptr(), n * 96000, 0);
            }
            let r = sys::avformat_write_header(ctx, &mut opts);
            sys::av_dict_free(&mut opts);
            if r < 0 {
                self.close_muxer(false);
                return Err(ff::ff_error("initialisation S/PDIF", r));
            }
        }
        Ok(())
    }

    fn close_muxer(&mut self, write_trailer: bool) {
        if self.lavf.is_null() {
            return;
        }
        // SAFETY: libère le contexte et son AVIO comme `close_lavf_context`.
        unsafe {
            if write_trailer {
                sys::av_write_trailer(self.lavf);
            }
            let pb = (*self.lavf).pb;
            if !pb.is_null() {
                sys::av_freep(&mut (*pb).buffer as *mut *mut u8 as *mut c_void);
                let mut pb = pb;
                sys::avio_context_free(&mut pb);
                (*self.lavf).pb = std::ptr::null_mut();
            }
            sys::avformat_free_context(self.lavf);
        }
        self.lavf = std::ptr::null_mut();
    }
}

impl AudioDecoder for SpdifDecoder {
    fn kind(&self) -> DecoderKind {
        DecoderKind::Passthrough
    }

    fn description(&self) -> String {
        format!(
            "IEC 61937 ({}{})",
            self.codec.to_uppercase(),
            if self.use_dts_hd { "-HD" } else { "" }
        )
    }

    fn fixed_output(&self) -> Option<OutputConfig> {
        Some(self.config.clone())
    }

    fn send_packet(&mut self, pkt: Option<&Packet>) -> Result<()> {
        let Some(pkt) = pkt else {
            self.eof = true;
            return Ok(());
        };
        if self.lavf.is_null() {
            if self.codec == "truehd" && !truehd_has_major_sync(pkt.data()) {
                self.dropped_startup += 1;
                return Ok(());
            }
            self.init_muxer()?;
            if self.dropped_startup > 0 {
                log::debug!("{} paquets TrueHD ignorés avant la synchro majeure", self.dropped_startup);
                self.dropped_startup = 0;
            }
        }
        let pts = pkt.pts();
        let mut p = pkt.try_clone()?;
        p.set_timestamps(0);
        self.out.data.clear();
        // SAFETY: contexte initialisé, paquet valide.
        unsafe {
            let r = sys::av_write_frame(self.lavf, p.as_mut_ptr());
            sys::avio_flush((*self.lavf).pb);
            if r < 0 {
                log::error!("erreur du multiplexeur S/PDIF : {}", ff::err_string(r));
                return Ok(());
            }
        }
        let sstride = self.config.frame_bytes();
        let frames = self.out.data.len() / sstride;
        if frames > 0 {
            let mut data = std::mem::take(&mut self.out.data);
            data.truncate(frames * sstride);
            self.out.data = Vec::with_capacity(OUTBUF_SIZE);
            self.pending = Some(DecodedFrame::Raw { data, frames, pts });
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
        self.close_muxer(false);
        self.pending = None;
        self.eof = false;
        self.dropped_startup = 0;
    }
}

impl Drop for SpdifDecoder {
    fn drop(&mut self) {
        self.close_muxer(true);
    }
}
