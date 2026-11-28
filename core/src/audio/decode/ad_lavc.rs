//! Décodeur libavcodec — portage de `audio/decode/ad_lavc.c` de mpv.

use std::ffi::c_void;

use ffsys as sys;

use super::{AudioDecoder, DecodeStatus, DecodedFrame, DecoderKind};
use crate::demux::CodecPar;
use crate::error::{CoreError, Result};
use crate::ff::{self, check, Frame, Packet};

pub struct LavcDecoder {
    ctx: *mut sys::AVCodecContext,
    name: String,
    draining: bool,
}

// SAFETY: le contexte n'est utilisé que par le thread propriétaire.
unsafe impl Send for LavcDecoder {}

impl LavcDecoder {
    pub fn new(par: &CodecPar) -> Result<Self> {
        // SAFETY: séquence d'initialisation standard de libavcodec ; le
        // contexte est libéré en cas d'échec.
        unsafe {
            let codec = sys::avcodec_find_decoder((*par.as_ptr()).codec_id);
            if codec.is_null() {
                return Err(CoreError::Unsupported(format!(
                    "pas de décodeur FFmpeg pour « {} »",
                    par.codec_name()
                )));
            }
            let mut ctx = sys::avcodec_alloc_context3(codec);
            if ctx.is_null() {
                return Err(CoreError::Ffmpeg {
                    context: "avcodec_alloc_context3".into(),
                    message: "mémoire insuffisante".into(),
                });
            }
            let fail = |ctx: &mut *mut sys::AVCodecContext, e: CoreError| {
                sys::avcodec_free_context(ctx);
                Err(e)
            };
            if let Err(e) = check(
                sys::avcodec_parameters_to_context(ctx, par.as_ptr()),
                "avcodec_parameters_to_context",
            ) {
                return fail(&mut ctx, e);
            }
            (*ctx).pkt_timebase = par.time_base();
            (*ctx).thread_count = 1;

            // Comme mpv (--ad-lavc-ac3drc=0) : pas de compression de dynamique
            // pour AC-3 / E-AC-3, restitution fidèle.
            sys::av_opt_set_double(
                ctx as *mut c_void,
                c"drc_scale".as_ptr(),
                0.0,
                sys::AV_OPT_SEARCH_CHILDREN as i32,
            );

            if let Err(e) = check(
                sys::avcodec_open2(ctx, codec, std::ptr::null_mut()),
                "avcodec_open2",
            ) {
                return fail(&mut ctx, e);
            }
            let name = std::ffi::CStr::from_ptr((*codec).name)
                .to_string_lossy()
                .into_owned();
            Ok(LavcDecoder {
                ctx,
                name,
                draining: false,
            })
        }
    }
}

impl AudioDecoder for LavcDecoder {
    fn kind(&self) -> DecoderKind {
        DecoderKind::Logiciel
    }

    fn description(&self) -> String {
        format!("libavcodec « {} »", self.name)
    }

    fn send_packet(&mut self, pkt: Option<&Packet>) -> Result<()> {
        if self.draining {
            return Ok(());
        }
        let p = pkt.map(|p| p.as_ptr()).unwrap_or(std::ptr::null());
        if pkt.is_none() {
            self.draining = true;
        }
        // SAFETY: contexte ouvert ; paquet valide ou nul (vidange).
        let r = unsafe { sys::avcodec_send_packet(self.ctx, p) };
        if r == sys::AVERROR_INVALIDDATA {
            log::warn!("paquet audio corrompu ignoré");
            return Ok(());
        }
        if r < 0 && r != sys::AVERROR_EAGAIN && r != sys::AVERROR_EOF {
            return Err(ff::ff_error("avcodec_send_packet", r));
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<DecodeStatus> {
        let mut frame = Frame::new()?;
        // SAFETY: contexte ouvert, trame allouée.
        let r = unsafe { sys::avcodec_receive_frame(self.ctx, frame.as_mut_ptr()) };
        if r == 0 {
            if frame.nb_samples() <= 0 {
                return Ok(DecodeStatus::NeedInput);
            }
            return Ok(DecodeStatus::Frame(DecodedFrame::Pcm(frame)));
        }
        if r == sys::AVERROR_EAGAIN {
            return Ok(if self.draining {
                DecodeStatus::Eof
            } else {
                DecodeStatus::NeedInput
            });
        }
        if r == sys::AVERROR_EOF {
            return Ok(DecodeStatus::Eof);
        }
        if r == sys::AVERROR_INVALIDDATA {
            log::warn!("trame audio invalide ignorée");
            return Ok(DecodeStatus::NeedInput);
        }
        Err(ff::ff_error("avcodec_receive_frame", r))
    }

    fn flush(&mut self) {
        // SAFETY: contexte ouvert.
        unsafe { sys::avcodec_flush_buffers(self.ctx) };
        self.draining = false;
    }
}

impl Drop for LavcDecoder {
    fn drop(&mut self) {
        // SAFETY: contexte alloué par avcodec_alloc_context3.
        unsafe { sys::avcodec_free_context(&mut self.ctx) };
    }
}
