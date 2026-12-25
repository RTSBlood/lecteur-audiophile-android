//! Sortie silencieuse cadencée en temps réel (équivalent de `ao_null` de mpv).
//! Sert aux tests sur la machine hôte et à la validation du moteur : le même
//! rendu et la même horloge que la sortie AAudio y sont exercés, avec un
//! horodatage parfait (latence nulle).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use super::{AoDriver, AoShared, CallbackState, OpenMode, OutputInfo};
use crate::audio::format::OutputConfig;
use crate::error::{CoreError, Result};
use crate::util::monotonic_ns;

pub struct NullDriver {
    config: Option<OutputConfig>,
    mode: OpenMode,
    shared: Option<Arc<AoShared>>,
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<(CallbackState, i64)>>,
    state: Option<CallbackState>,
    written: i64,
}

impl NullDriver {
    pub fn new() -> Self {
        NullDriver {
            config: None,
            mode: OpenMode::Shared,
            shared: None,
            running: Arc::new(AtomicBool::new(false)),
            thread: None,
            state: None,
            written: 0,
        }
    }

    fn stop_thread(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(t) = self.thread.take() {
            if let Ok((state, written)) = t.join() {
                self.state = Some(state);
                self.written = written;
            }
        }
    }
}

impl Default for NullDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl AoDriver for NullDriver {
    fn name(&self) -> &'static str {
        crate::i18n::t("null_output")
    }

    fn open(&mut self, request: &OutputConfig, mode: OpenMode) -> Result<OutputConfig> {
        self.close();
        self.mode = mode;
        self.config = Some(request.clone());
        self.written = 0;
        Ok(request.clone())
    }

    fn info(&self) -> OutputInfo {
        let rate = self.config.as_ref().map(|c| c.rate).unwrap_or(0);
        OutputInfo {
            api: crate::i18n::t("null_output").into(),
            exclusive: true,
            low_latency: false,
            power_saving: self.mode == OpenMode::PowerSaving,
            hw_rate: rate,
            hw_format: self.config.as_ref().map(|c| c.format),
            hw_channels: self.config.as_ref().map(|c| c.channels() as u32).unwrap_or(0),
            burst_frames: (rate / 100).max(1),
            buffer_frames: (rate / 100).max(1),
            capacity_frames: (rate / 100).max(1),
        }
    }

    fn attach(&mut self, shared: Arc<AoShared>) -> Result<()> {
        self.state = Some(CallbackState::new(&shared));
        shared.set_info(self.info());
        self.shared = Some(shared);
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        let shared = self
            .shared
            .clone()
            .ok_or_else(|| CoreError::Output(crate::i18n::t("output_not_initialized").into()))?;
        if self.thread.is_some() {
            return Ok(());
        }
        let mut state = self
            .state
            .take()
            .ok_or_else(|| CoreError::Output(crate::i18n::t("output_not_initialized").into()))?;
        self.running.store(true, Ordering::Release);
        let running = self.running.clone();
        let start_written = self.written;
        self.thread = Some(
            std::thread::Builder::new()
                .name("ao-null".into())
                .spawn(move || {
                    let period = 0.01;
                    let frames = (shared.rate() * period).max(1.0) as usize;
                    let mut buf = vec![0u8; frames * shared.device_frame_bytes];
                    let mut written = start_written;
                    while running.load(Ordering::Acquire) {
                        // Périphérique idéal : la trame écrite est présentée aussitôt.
                        let now = monotonic_ns();
                        state.run(&shared, &mut buf, frames, written, Some((written, now)), Some(written), frames as u32);
                        written += frames as i64;
                        std::thread::sleep(Duration::from_secs_f64(period));
                    }
                    (state, written)
                })
                .map_err(CoreError::Io)?,
        );
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        self.stop_thread();
        Ok(())
    }

    fn device_latency(&self) -> f64 {
        0.0
    }

    fn close(&mut self) {
        self.stop_thread();
        self.shared = None;
        self.state = None;
    }
}

impl Drop for NullDriver {
    fn drop(&mut self) {
        self.close();
    }
}
