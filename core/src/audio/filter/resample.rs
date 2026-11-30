//! Conversion de format, de fréquence et de disposition — portage de
//! `filters/f_swresample.c` de mpv (libswresample).
//!
//! Sortie toujours en flottant 32 bits entrelacé, dans l'ordre natif FFmpeg
//! de la disposition cible. Paramètres de haute qualité : filtre de 64 points,
//! coupure à 0,97, interpolation linéaire des phases, LFE replié à −6 dB lors
//! d'un mélange descendant, matrice normalisée pour éviter l'écrêtage.

use std::ffi::c_void;

use ffsys as sys;

use super::PcmBlock;
use crate::error::{CoreError, Result};
use crate::ff::{self, check, ChLayout, Frame};

struct InParams {
    fmt: i32,
    rate: i32,
    layout: ChLayout,
}

pub struct Resampler {
    swr: *mut sys::SwrContext,
    input: Option<InParams>,
    out_layout: ChLayout,
    out_rate: i32,
    out_channels: usize,
}

// SAFETY: contexte utilisé par un seul thread.
unsafe impl Send for Resampler {}

impl Resampler {
    /// `out_mask` : masque `AV_CH_*` de la disposition de sortie.
    pub fn new(out_mask: u64, out_rate: u32) -> Result<Self> {
        let out_layout = ChLayout::from_mask(out_mask)?;
        let out_channels = out_layout.nb_channels() as usize;
        Ok(Resampler {
            swr: std::ptr::null_mut(),
            input: None,
            out_layout,
            out_rate: out_rate as i32,
            out_channels,
        })
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate as u32
    }

    pub fn out_channels(&self) -> usize {
        self.out_channels
    }

    fn free(&mut self) {
        if !self.swr.is_null() {
            // SAFETY: contexte alloué par swr_alloc_set_opts2.
            unsafe { sys::swr_free(&mut self.swr) };
        }
        self.input = None;
    }

    fn configure(&mut self, frame: &Frame) -> Result<()> {
        self.free();
        let layout = frame.layout()?.normalized();
        let fmt = frame.format();
        let rate = frame.sample_rate();
        // SAFETY: création et réglage du contexte libswresample.
        unsafe {
            let mut swr: *mut sys::SwrContext = std::ptr::null_mut();
            check(
                sys::swr_alloc_set_opts2(
                    &mut swr,
                    self.out_layout.as_ptr(),
                    sys::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                    self.out_rate,
                    layout.as_ptr(),
                    fmt,
                    rate,
                    0,
                    std::ptr::null_mut(),
                ),
                "swr_alloc_set_opts2",
            )?;
            let o = swr as *mut c_void;
            sys::av_opt_set_int(o, c"filter_size".as_ptr(), 64, 0);
            sys::av_opt_set_int(o, c"phase_shift".as_ptr(), 10, 0);
            sys::av_opt_set_int(o, c"linear_interp".as_ptr(), 1, 0);
            sys::av_opt_set_double(o, c"cutoff".as_ptr(), 0.97, 0);
            sys::av_opt_set_double(o, c"lfe_mix_level".as_ptr(), 0.5, 0);
            sys::av_opt_set_double(o, c"rematrix_maxval".as_ptr(), 1.0, 0);
            let r = sys::swr_init(swr);
            if r < 0 {
                sys::swr_free(&mut swr);
                return Err(ff::ff_error("swr_init", r));
            }
            self.swr = swr;
        }
        self.input = Some(InParams {
            fmt: fmt.0 as i32,
            rate,
            layout,
        });
        Ok(())
    }

    fn needs_reconfig(&self, frame: &Frame) -> bool {
        match &self.input {
            None => true,
            Some(p) => {
                p.fmt != frame.format().0 as i32
                    || p.rate != frame.sample_rate()
                    || frame
                        .layout()
                        .map(|l| !l.normalized().equals(&p.layout))
                        .unwrap_or(true)
            }
        }
    }

    fn convert(&mut self, planes: *const *const u8, in_samples: i32) -> Result<PcmBlock> {
        if self.swr.is_null() {
            return Err(CoreError::Invalid(crate::i18n::t("resampler_not_configured").into()));
        }
        // SAFETY: tampon de sortie dimensionné par swr_get_out_samples.
        unsafe {
            let cap = sys::swr_get_out_samples(self.swr, in_samples).max(0) + 64;
            let mut out = vec![0f32; cap as usize * self.out_channels];
            let ptrs = [out.as_mut_ptr() as *mut u8];
            let n = sys::swr_convert(self.swr, ptrs.as_ptr(), cap, planes, in_samples);
            if n < 0 {
                return Err(ff::ff_error("swr_convert", n));
            }
            out.truncate(n as usize * self.out_channels);
            Ok(PcmBlock {
                data: out,
                channels: self.out_channels,
                rate: self.out_rate as u32,
            })
        }
    }

    pub fn process(&mut self, frame: &Frame) -> Result<PcmBlock> {
        if self.needs_reconfig(frame) {
            self.configure(frame)?;
        }
        self.convert(frame.planes(), frame.nb_samples())
    }

    /// Vide les échantillons retenus par le filtre (fin de flux).
    pub fn drain(&mut self) -> Result<Option<PcmBlock>> {
        if self.swr.is_null() {
            return Ok(None);
        }
        let b = self.convert(std::ptr::null(), 0)?;
        Ok((b.frames() > 0).then_some(b))
    }

    /// Réinitialise l'état interne (après une recherche).
    pub fn reset(&mut self) {
        self.free();
    }

    /// Retard introduit par le filtre, en secondes.
    pub fn delay(&self) -> f64 {
        if self.swr.is_null() {
            return 0.0;
        }
        // SAFETY: contexte initialisé.
        let d = unsafe { sys::swr_get_delay(self.swr, self.out_rate as i64) };
        d.max(0) as f64 / self.out_rate.max(1) as f64
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        self.free();
    }
}
