//! Sortie AAudio — portage de `audio/out/ao_aaudio.c` de mpv.
//!
//! Comme mpv, les fonctions sont résolues dynamiquement (`dlopen`) afin
//! d'utiliser les API récentes (masques de canaux API 32, formats 24/32 bits
//! API 31, IEC 61937 et fréquence matérielle API 34) sans relever la version
//! minimale d'Android.
//!
//! Le flux est ouvert en mode de performance « aucun » (mixeur normal) avec
//! un tampon court (≈ 40 ms), agrandi automatiquement en cas de
//! sous-alimentation ; en mode exclusif (MMAP), en basse latence. Le rappel
//! applique les traitements globaux puis alimente l'horloge de lecture à
//! partir de `AAudioStream_getTimestamp`.

use std::cell::UnsafeCell;
use std::ffi::{c_void, CStr};
use std::os::raw::c_char;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use super::{AoDriver, AoShared, CallbackState, OpenMode, OutputInfo};
use crate::audio::chmap::ChMap;
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::error::{CoreError, Result};

type Builder = c_void;
type Stream = c_void;
type DataCb = unsafe extern "C" fn(*mut Stream, *mut c_void, *mut c_void, i32) -> i32;
type ErrCb = unsafe extern "C" fn(*mut Stream, *mut c_void, i32);

const AAUDIO_OK: i32 = 0;
const AAUDIO_UNSPECIFIED: i32 = 0;
const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
const AAUDIO_SHARING_MODE_EXCLUSIVE: i32 = 0;
const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
const AAUDIO_PERFORMANCE_MODE_NONE: i32 = 10;
const AAUDIO_PERFORMANCE_MODE_POWER_SAVING: i32 = 11;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;
const AAUDIO_USAGE_MEDIA: i32 = 1;
const AAUDIO_CONTENT_TYPE_MUSIC: i32 = 2;
const AAUDIO_CALLBACK_RESULT_CONTINUE: i32 = 0;
const AAUDIO_STREAM_STATE_PAUSED: i32 = 6;
const AAUDIO_STREAM_STATE_STARTING: i32 = 3;
const AAUDIO_STREAM_STATE_PAUSING: i32 = 5;
const AAUDIO_STREAM_STATE_FLUSHING: i32 = 7;
const AAUDIO_STREAM_STATE_STOPPING: i32 = 9;
const AAUDIO_SPATIALIZATION_BEHAVIOR_AUTO: i32 = 1;
const AAUDIO_SPATIALIZATION_BEHAVIOR_NEVER: i32 = 2;
const CLOCK_MONOTONIC: i32 = 1;
const WAIT_NS: i64 = 500_000_000;

/// Tampon visé en mode partagé : de quoi absorber les traitements du rappel
/// sans ajouter de latence perceptible aux réglages.
const SHARED_BUFFER_SECONDS: f64 = 0.040;
const EXCLUSIVE_BUFFER_SECONDS: f64 = 0.012;
/// Mode économe : tampon visé, et capacité demandée (le système la réduit
/// souvent).
const POWER_SAVING_BUFFER_SECONDS: f64 = 0.5;
const POWER_SAVING_CAPACITY_SECONDS: f64 = 1.0;
/// Plafond de l'agrandissement automatique.
const MAX_BUFFER_SECONDS: f64 = 0.250;

macro_rules! api_struct {
    (
        required { $($rname:ident : $rsym:literal : fn($($rarg:ty),*) $(-> $rret:ty)?;)* }
        optional { $($oname:ident : $osym:literal : fn($($oarg:ty),*) $(-> $oret:ty)?;)* }
    ) => {
        struct Api {
            $($rname: unsafe extern "C" fn($($rarg),*) $(-> $rret)?,)*
            $($oname: Option<unsafe extern "C" fn($($oarg),*) $(-> $oret)?>,)*
        }

        impl Api {
            fn load() -> Option<Api> {
                // SAFETY: dlopen/dlsym renvoient nul en cas d'échec ; les
                // signatures correspondent à <aaudio/AAudio.h>.
                unsafe {
                    let lib = libc::dlopen(c"libaaudio.so".as_ptr(), libc::RTLD_NOW);
                    if lib.is_null() {
                        return None;
                    }
                    Some(Api {
                        $($rname: {
                            let p = libc::dlsym(lib, concat!($rsym, "\0").as_ptr() as *const c_char);
                            if p.is_null() {
                                log::error!("AAudio : symbole manquant {}", $rsym);
                                return None;
                            }
                            std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($rarg),*) $(-> $rret)?>(p)
                        },)*
                        $($oname: {
                            let p = libc::dlsym(lib, concat!($osym, "\0").as_ptr() as *const c_char);
                            if p.is_null() {
                                None
                            } else {
                                Some(std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($oarg),*) $(-> $oret)?>(p))
                            }
                        },)*
                    })
                }
            }
        }
    };
}

api_struct! {
    required {
        create_builder: "AAudio_createStreamBuilder": fn(*mut *mut Builder) -> i32;
        convert_result: "AAudio_convertResultToText": fn(i32) -> *const c_char;
        b_set_device_id: "AAudioStreamBuilder_setDeviceId": fn(*mut Builder, i32);
        b_set_sample_rate: "AAudioStreamBuilder_setSampleRate": fn(*mut Builder, i32);
        b_set_channel_count: "AAudioStreamBuilder_setChannelCount": fn(*mut Builder, i32);
        b_set_format: "AAudioStreamBuilder_setFormat": fn(*mut Builder, i32);
        b_set_sharing_mode: "AAudioStreamBuilder_setSharingMode": fn(*mut Builder, i32);
        b_set_direction: "AAudioStreamBuilder_setDirection": fn(*mut Builder, i32);
        b_set_performance_mode: "AAudioStreamBuilder_setPerformanceMode": fn(*mut Builder, i32);
        b_set_capacity: "AAudioStreamBuilder_setBufferCapacityInFrames": fn(*mut Builder, i32);
        b_set_data_callback: "AAudioStreamBuilder_setDataCallback": fn(*mut Builder, Option<DataCb>, *mut c_void);
        b_set_error_callback: "AAudioStreamBuilder_setErrorCallback": fn(*mut Builder, Option<ErrCb>, *mut c_void);
        b_open: "AAudioStreamBuilder_openStream": fn(*mut Builder, *mut *mut Stream) -> i32;
        b_delete: "AAudioStreamBuilder_delete": fn(*mut Builder) -> i32;
        s_close: "AAudioStream_close": fn(*mut Stream) -> i32;
        s_request_start: "AAudioStream_requestStart": fn(*mut Stream) -> i32;
        s_request_pause: "AAudioStream_requestPause": fn(*mut Stream) -> i32;
        s_request_stop: "AAudioStream_requestStop": fn(*mut Stream) -> i32;
        s_get_state: "AAudioStream_getState": fn(*mut Stream) -> i32;
        s_wait_state: "AAudioStream_waitForStateChange": fn(*mut Stream, i32, *mut i32, i64) -> i32;
        s_get_sample_rate: "AAudioStream_getSampleRate": fn(*mut Stream) -> i32;
        s_get_channel_count: "AAudioStream_getChannelCount": fn(*mut Stream) -> i32;
        s_get_format: "AAudioStream_getFormat": fn(*mut Stream) -> i32;
        s_get_sharing_mode: "AAudioStream_getSharingMode": fn(*mut Stream) -> i32;
        s_get_performance_mode: "AAudioStream_getPerformanceMode": fn(*mut Stream) -> i32;
        s_get_buffer_capacity: "AAudioStream_getBufferCapacityInFrames": fn(*mut Stream) -> i32;
        s_get_frames_per_burst: "AAudioStream_getFramesPerBurst": fn(*mut Stream) -> i32;
        s_set_buffer_size: "AAudioStream_setBufferSizeInFrames": fn(*mut Stream, i32) -> i32;
        s_get_buffer_size: "AAudioStream_getBufferSizeInFrames": fn(*mut Stream) -> i32;
        s_get_frames_written: "AAudioStream_getFramesWritten": fn(*mut Stream) -> i64;
        s_get_frames_read: "AAudioStream_getFramesRead": fn(*mut Stream) -> i64;
        s_get_timestamp: "AAudioStream_getTimestamp": fn(*mut Stream, i32, *mut i64, *mut i64) -> i32;
    }
    optional {
        b_set_usage: "AAudioStreamBuilder_setUsage": fn(*mut Builder, i32);
        b_set_content_type: "AAudioStreamBuilder_setContentType": fn(*mut Builder, i32);
        b_set_channel_mask: "AAudioStreamBuilder_setChannelMask": fn(*mut Builder, u32);
        b_set_spatialization: "AAudioStreamBuilder_setSpatializationBehavior": fn(*mut Builder, i32);
        b_set_content_spatialized: "AAudioStreamBuilder_setIsContentSpatialized": fn(*mut Builder, bool);
        s_get_channel_mask: "AAudioStream_getChannelMask": fn(*mut Stream) -> u32;
        s_get_hw_rate: "AAudioStream_getHardwareSampleRate": fn(*mut Stream) -> i32;
        s_get_hw_channels: "AAudioStream_getHardwareChannelCount": fn(*mut Stream) -> i32;
        s_get_hw_format: "AAudioStream_getHardwareFormat": fn(*mut Stream) -> i32;
    }
}

// SAFETY: la table ne contient que des pointeurs de fonctions immuables.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(Api::load).as_ref()
}

fn result_text(api: &Api, r: i32) -> String {
    // SAFETY: AAudio renvoie une chaîne statique.
    unsafe {
        let p = (api.convert_result)(r);
        if p.is_null() {
            format!("code {r}")
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// Contexte des rappels. Possédé par le pilote (Box) et libéré après
/// fermeture du flux. Les champs lus par le rappel d'erreur (`api`,
/// `shared`) sont immuables une fois le flux démarré ; l'état mutable n'est
/// touché que par le rappel de données (jamais deux à la fois).
struct CallbackCtx {
    api: &'static Api,
    shared: OnceLock<Arc<AoShared>>,
    state: UnsafeCell<Option<CallbackState>>,
    buffer_frames: AtomicU32,
}

// SAFETY: voir la description de `CallbackCtx`.
unsafe impl Sync for CallbackCtx {}

unsafe extern "C" fn data_callback(
    stream: *mut Stream,
    user: *mut c_void,
    audio: *mut c_void,
    nframes: i32,
) -> i32 {
    // SAFETY: `user` est le CallbackCtx installé à l'ouverture, valide
    // jusqu'à la fermeture du flux.
    let ctx = &*(user as *const CallbackCtx);
    let frames = nframes.max(0) as usize;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(shared) = ctx.shared.get() else { return false };
        // SAFETY: AAudio n'exécute qu'un rappel de données à la fois ; l'état
        // n'est modifié par personne d'autre pendant que le flux tourne.
        let Some(state) = (*ctx.state.get()).as_mut() else { return false };
        let out = std::slice::from_raw_parts_mut(audio as *mut u8, frames * shared.device_frame_bytes);
        let api = ctx.api;
        let dev_before = (api.s_get_frames_written)(stream);
        let frames_read = Some((api.s_get_frames_read)(stream));
        let mut pos: i64 = 0;
        let mut time: i64 = 0;
        let timestamp = ((api.s_get_timestamp)(stream, CLOCK_MONOTONIC, &mut pos, &mut time) == AAUDIO_OK)
            .then_some((pos, time));
        state.run(
            shared,
            out,
            frames,
            dev_before,
            timestamp,
            frames_read,
            ctx.buffer_frames.load(Ordering::Relaxed),
        );
        true
    }));
    if !matches!(result, Ok(true)) {
        if let Some(shared) = ctx.shared.get() {
            std::slice::from_raw_parts_mut(audio as *mut u8, frames * shared.device_frame_bytes).fill(0);
        }
    }
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

unsafe extern "C" fn error_callback(_stream: *mut Stream, user: *mut c_void, error: i32) {
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: voir data_callback. On ne ferme jamais le flux ici (interdit
        // par AAudio) : le moteur rouvre la sortie (`ao_request_reload`).
        let ctx = &*(user as *const CallbackCtx);
        log::warn!("AAudio : flux interrompu ({})", result_text(ctx.api, error));
        if let Some(shared) = ctx.shared.get() {
            shared.disconnect();
        }
    });
}

pub struct AaudioDriver {
    stream: *mut Stream,
    ctx: *mut CallbackCtx,
    latency: f64,
    info: OutputInfo,
}

// SAFETY: le flux et le contexte ne sont manipulés que par le thread du moteur
// (les rappels accèdent au contexte selon le protocole AAudio).
unsafe impl Send for AaudioDriver {}

impl AaudioDriver {
    pub fn new() -> Self {
        AaudioDriver {
            stream: std::ptr::null_mut(),
            ctx: std::ptr::null_mut(),
            latency: 0.0,
            info: OutputInfo::default(),
        }
    }

    fn api(&self) -> Result<&'static Api> {
        api().ok_or_else(|| CoreError::Output(crate::i18n::t("aaudio_unavailable").into()))
    }

    fn wait_state(&self, api: &Api, from: i32) -> i32 {
        let mut next = from;
        // SAFETY: flux ouvert.
        unsafe { (api.s_wait_state)(self.stream, from, &mut next, WAIT_NS) };
        next
    }

    fn settle(&self, api: &Api) -> i32 {
        // SAFETY: flux ouvert.
        let mut state = unsafe { (api.s_get_state)(self.stream) };
        for _ in 0..4 {
            match state {
                AAUDIO_STREAM_STATE_STARTING
                | AAUDIO_STREAM_STATE_PAUSING
                | AAUDIO_STREAM_STATE_FLUSHING
                | AAUDIO_STREAM_STATE_STOPPING => state = self.wait_state(api, state),
                _ => break,
            }
        }
        state
    }

    fn set_buffer(&mut self, api: &Api, frames: i32) {
        if self.stream.is_null() {
            return;
        }
        // SAFETY: flux ouvert.
        unsafe {
            let r = (api.s_set_buffer_size)(self.stream, frames.max(1));
            let size = if r > 0 { r } else { (api.s_get_buffer_size)(self.stream) }.max(0);
            self.info.buffer_frames = size as u32;
            let rate = (api.s_get_sample_rate)(self.stream).max(1);
            self.latency = size as f64 / rate as f64;
            if !self.ctx.is_null() {
                (*self.ctx).buffer_frames.store(size as u32, Ordering::Relaxed);
            }
        }
    }
}

impl Default for AaudioDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl AoDriver for AaudioDriver {
    fn name(&self) -> &'static str {
        "AAudio"
    }

    fn open(&mut self, request: &OutputConfig, mode: OpenMode) -> Result<OutputConfig> {
        self.close();
        let api = self.api()?;
        let mut builder: *mut Builder = std::ptr::null_mut();
        // SAFETY: appels conformes à l'API AAudio ; le constructeur est
        // toujours libéré avant de quitter la fonction.
        unsafe {
            let r = (api.create_builder)(&mut builder);
            if r != AAUDIO_OK || builder.is_null() {
                return Err(CoreError::Output(format!(
                    "AAudio_createStreamBuilder : {}",
                    result_text(api, r)
                )));
            }

            let ctx = Box::into_raw(Box::new(CallbackCtx {
                api,
                shared: OnceLock::new(),
                state: UnsafeCell::new(None),
                buffer_frames: AtomicU32::new(0),
            }));

            (api.b_set_device_id)(builder, AAUDIO_UNSPECIFIED);
            (api.b_set_direction)(builder, AAUDIO_DIRECTION_OUTPUT);
            (api.b_set_sharing_mode)(
                builder,
                if mode == OpenMode::Exclusive {
                    AAUDIO_SHARING_MODE_EXCLUSIVE
                } else {
                    AAUDIO_SHARING_MODE_SHARED
                },
            );
            // Le mode « économie d'énergie » route vers le tampon profond
            // (latence de plusieurs centaines de ms, horodatages grossiers) et
            // retarde chaque réglage : seulement écran éteint, sur demande.
            (api.b_set_performance_mode)(
                builder,
                match mode {
                    OpenMode::Exclusive => AAUDIO_PERFORMANCE_MODE_LOW_LATENCY,
                    OpenMode::Shared => AAUDIO_PERFORMANCE_MODE_NONE,
                    OpenMode::PowerSaving => AAUDIO_PERFORMANCE_MODE_POWER_SAVING,
                },
            );
            if mode == OpenMode::PowerSaving {
                (api.b_set_capacity)(builder, (request.rate as f64 * POWER_SAVING_CAPACITY_SECONDS) as i32);
            }
            (api.b_set_format)(builder, request.format.aaudio_code());
            (api.b_set_sample_rate)(builder, request.rate as i32);

            let use_mask = request.content == ContentKind::Pcm && api.b_set_channel_mask.is_some();
            if let (true, Some(set_mask)) = (use_mask, api.b_set_channel_mask) {
                set_mask(builder, request.chmap.to_aaudio_mask());
            } else {
                (api.b_set_channel_count)(builder, request.channels() as i32);
            }
            if let Some(f) = api.b_set_usage {
                f(builder, AAUDIO_USAGE_MEDIA);
            }
            if let Some(f) = api.b_set_content_type {
                f(builder, AAUDIO_CONTENT_TYPE_MUSIC);
            }
            if let Some(f) = api.b_set_spatialization {
                f(
                    builder,
                    if request.spatialize {
                        AAUDIO_SPATIALIZATION_BEHAVIOR_AUTO
                    } else {
                        AAUDIO_SPATIALIZATION_BEHAVIOR_NEVER
                    },
                );
            }
            if let Some(f) = api.b_set_content_spatialized {
                f(builder, false);
            }
            (api.b_set_data_callback)(builder, Some(data_callback), ctx as *mut c_void);
            (api.b_set_error_callback)(builder, Some(error_callback), ctx as *mut c_void);

            let mut stream: *mut Stream = std::ptr::null_mut();
            let r = (api.b_open)(builder, &mut stream);
            (api.b_delete)(builder);
            if r != AAUDIO_OK || stream.is_null() {
                drop(Box::from_raw(ctx));
                return Err(CoreError::Output(crate::i18n::tf(
                    "aaudio_open_failed",
                    &[&request.rate, &request.chmap.describe(), &request.format.label(), &result_text(api, r)],
                )));
            }
            self.stream = stream;
            self.ctx = ctx;

            let rate = (api.s_get_sample_rate)(stream).max(1) as u32;
            let got_exclusive = (api.s_get_sharing_mode)(stream) == AAUDIO_SHARING_MODE_EXCLUSIVE;
            let performance = (api.s_get_performance_mode)(stream);
            let power_saving = performance == AAUDIO_PERFORMANCE_MODE_POWER_SAVING;
            let burst = (api.s_get_frames_per_burst)(stream).max(1);
            let cap = (api.s_get_buffer_capacity)(stream).max(burst);
            self.info = OutputInfo {
                api: "AAudio".into(),
                exclusive: got_exclusive,
                low_latency: performance == AAUDIO_PERFORMANCE_MODE_LOW_LATENCY,
                power_saving,
                hw_rate: api.s_get_hw_rate.map(|f| f(stream).max(0) as u32).unwrap_or(0),
                hw_format: api.s_get_hw_format.and_then(|f| OutFormat::from_aaudio_code(f(stream))),
                hw_channels: api.s_get_hw_channels.map(|f| f(stream).max(0) as u32).unwrap_or(0),
                burst_frames: burst as u32,
                buffer_frames: 0,
                capacity_frames: cap as u32,
            };
            let seconds = if got_exclusive {
                EXCLUSIVE_BUFFER_SECONDS
            } else if power_saving {
                POWER_SAVING_BUFFER_SECONDS
            } else {
                SHARED_BUFFER_SECONDS
            };
            let min_bursts = if got_exclusive { 4 } else { 2 };
            let wanted = ((rate as f64 * seconds) as i32).max(burst * min_bursts);
            let target = (wanted + burst - 1) / burst * burst;
            self.set_buffer(api, target.min(cap));

            let format = OutFormat::from_aaudio_code((api.s_get_format)(stream)).unwrap_or(request.format);
            let count = (api.s_get_channel_count)(stream).max(1) as usize;
            let chmap = match (api.s_get_channel_mask, request.content) {
                (Some(get_mask), ContentKind::Pcm) => {
                    let mask = get_mask(stream);
                    let m = aaudio_mask_to_chmap(mask);
                    if m.num() == count {
                        m
                    } else {
                        ChMap::from_channels(count).aaudio_order()
                    }
                }
                _ if count == request.channels() => request.chmap.clone(),
                _ => ChMap::from_channels(count).aaudio_order(),
            };
            log::info!(
                "AAudio : {} Hz {} {} ({}), matériel {} Hz, rafale {} trames, tampon {} / {}",
                rate,
                chmap.describe(),
                format.label(),
                if got_exclusive {
                    "exclusif"
                } else if power_saving {
                    "économe"
                } else {
                    "partagé"
                },
                self.info.hw_rate,
                burst,
                self.info.buffer_frames,
                cap
            );
            Ok(OutputConfig {
                format,
                rate,
                chmap,
                content: request.content,
                spatialize: request.spatialize,
            })
        }
    }

    fn info(&self) -> OutputInfo {
        self.info.clone()
    }

    fn attach(&mut self, shared: Arc<AoShared>) -> Result<()> {
        if self.ctx.is_null() {
            return Err(CoreError::Output(crate::i18n::t("output_not_initialized").into()));
        }
        // SAFETY: le flux n'est pas démarré : aucun rappel de données n'est
        // en cours, l'état peut être écrit.
        unsafe {
            let ctx = &*self.ctx;
            *ctx.state.get() = Some(CallbackState::new(&shared));
            let _ = ctx.shared.set(shared.clone());
        }
        shared.set_info(self.info.clone());
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        let api = self.api()?;
        if self.stream.is_null() {
            return Err(CoreError::Output(crate::i18n::t("output_not_initialized").into()));
        }
        // SAFETY: flux ouvert.
        let r = unsafe { (api.s_request_start)(self.stream) };
        if r != AAUDIO_OK {
            return Err(CoreError::Output(crate::i18n::tf("aaudio_start_failed", &[&result_text(api, r)])));
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        let api = self.api()?;
        if self.stream.is_null() {
            return Ok(());
        }
        let state = self.settle(api);
        if state != AAUDIO_STREAM_STATE_PAUSED {
            // SAFETY: flux ouvert.
            let r = unsafe { (api.s_request_pause)(self.stream) };
            if r != AAUDIO_OK {
                return Err(CoreError::Output(crate::i18n::tf("aaudio_pause_failed", &[&result_text(api, r)])));
            }
            let next = self.wait_state(api, AAUDIO_STREAM_STATE_PAUSING);
            if next != AAUDIO_STREAM_STATE_PAUSED {
                return Err(CoreError::Output(crate::i18n::tf("aaudio_pause_incomplete", &[&next])));
            }
        }
        Ok(())
    }

    fn grow_buffer(&mut self) -> bool {
        let Ok(api) = self.api() else { return false };
        let burst = self.info.burst_frames.max(1) as i32;
        let cap = self.info.capacity_frames as i32;
        // SAFETY: lecture d'une propriété d'un flux ouvert.
        let rate = if self.stream.is_null() {
            return false;
        } else {
            unsafe { (api.s_get_sample_rate)(self.stream).max(1) }
        };
        let max = ((rate as f64 * MAX_BUFFER_SECONDS) as i32).min(cap);
        let current = self.info.buffer_frames as i32;
        if current + burst > max {
            return false;
        }
        self.set_buffer(api, current + burst);
        log::info!("AAudio : tampon agrandi à {} trames", self.info.buffer_frames);
        true
    }

    fn device_latency(&self) -> f64 {
        self.latency
    }

    fn close(&mut self) {
        if let Some(api) = api() {
            if !self.stream.is_null() {
                // SAFETY: flux ouvert ; après close plus aucun rappel n'a lieu.
                unsafe {
                    (api.s_request_stop)(self.stream);
                    (api.s_close)(self.stream);
                }
                self.stream = std::ptr::null_mut();
            }
        }
        if !self.ctx.is_null() {
            // SAFETY: le flux est fermé, le contexte n'est plus référencé.
            unsafe { drop(Box::from_raw(self.ctx)) };
            self.ctx = std::ptr::null_mut();
        }
    }
}

impl Drop for AaudioDriver {
    fn drop(&mut self) {
        self.close();
    }
}

fn aaudio_mask_to_chmap(mask: u32) -> ChMap {
    use crate::audio::chmap::ALL_SPEAKERS;
    let mut v: Vec<_> = ALL_SPEAKERS
        .iter()
        .copied()
        .filter(|s| mask & (1u32 << s.aaudio_bit()) != 0)
        .collect();
    v.sort_by_key(|s| s.aaudio_bit());
    ChMap(v)
}
