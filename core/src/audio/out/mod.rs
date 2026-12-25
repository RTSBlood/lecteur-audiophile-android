//! Sorties audio — portage du modèle « pull » de `audio/out/ao.c` et
//! `audio/out/buffer.c` de mpv : le moteur remplit un tampon circulaire, le
//! rappel temps réel du périphérique le vide, applique les traitements
//! globaux (`render`) et alimente l'horloge de lecture (`clock`).

#[cfg(target_os = "android")]
pub mod aaudio;
pub mod clock;
pub mod null;
pub mod render;

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;

use super::format::{ContentKind, OutFormat, OutputConfig};
use super::ring::ByteRing;
use crate::error::Result;
use crate::util::monotonic_ns;

use clock::{ClockFeeder, ClockSource, PlaybackClock};
use render::{RenderShared, Renderer};

/// Durée de tampon visée côté moteur (le périphérique ajoute sa latence).
/// Les traitements étant appliqués après ce tampon, sa taille n'influe plus
/// sur la réactivité des réglages, seulement sur la robustesse.
pub const BUFFER_SECONDS: f64 = 1.5;

/// Manière d'ouvrir le périphérique.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenMode {
    /// Mixeur d'Android, tampon court : les réglages s'entendent aussitôt.
    #[default]
    Shared,
    /// Accès direct au matériel (MMAP) si le pilote l'accepte.
    Exclusive,
    /// Mixeur basse consommation et grand tampon : le processeur est réveillé
    /// deux ou trois fois par seconde au lieu de cinquante.
    PowerSaving,
}

/// Ce que le pilote a réellement obtenu du système.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputInfo {
    pub api: String,
    /// Mode exclusif effectivement accordé (MMAP).
    pub exclusive: bool,
    pub low_latency: bool,
    /// Mode économe effectivement accordé.
    pub power_saving: bool,
    /// Fréquence du matériel (0 = inconnue, Android < 14).
    pub hw_rate: u32,
    pub hw_format: Option<OutFormat>,
    pub hw_channels: u32,
    pub burst_frames: u32,
    pub buffer_frames: u32,
    pub capacity_frames: u32,
}

/// État partagé entre le moteur et le rappel temps réel.
pub struct AoShared {
    pub ring: ByteRing,
    pub config: OutputConfig,
    /// Octets d'une trame dans le tampon (flottant 32 bits × canaux pour le
    /// PCM, format du périphérique pour le passthrough et le DoP).
    pub frame_bytes: usize,
    /// Octets d'une trame côté périphérique.
    pub device_frame_bytes: usize,
    pub clock: PlaybackClock,
    pub render: RenderShared,
    pub disconnected: AtomicBool,
    pub underruns: AtomicU64,
    pub playing: AtomicBool,
    /// Dernier instant où du contenu a été remis au périphérique.
    pub last_content_ns: AtomicI64,
    info: Mutex<OutputInfo>,
    /// Réveille le moteur, qui ne regarde sinon la sortie que de temps en temps.
    waker: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl AoShared {
    pub fn new(config: OutputConfig) -> Arc<Self> {
        let device_frame_bytes = config.frame_bytes().max(1);
        let frame_bytes = match config.content {
            ContentKind::Pcm => 4 * config.channels().max(1),
            _ => device_frame_bytes,
        };
        let bytes = (config.rate as f64 * BUFFER_SECONDS) as usize * frame_bytes;
        Arc::new(AoShared {
            ring: ByteRing::new(bytes, frame_bytes),
            frame_bytes,
            device_frame_bytes,
            clock: PlaybackClock::new(config.rate as f64, 0),
            render: RenderShared::new(),
            config,
            disconnected: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            last_content_ns: AtomicI64::new(0),
            info: Mutex::new(OutputInfo::default()),
            waker: OnceLock::new(),
        })
    }

    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.waker.set(Box::new(wake));
    }

    /// Flux interrompu (casque débranché, autre sortie) : le moteur le rouvre
    /// sans attendre. Jamais appelé depuis le rappel temps réel.
    pub fn disconnect(&self) {
        self.disconnected.store(true, Ordering::Release);
        if let Some(wake) = self.waker.get() {
            wake();
        }
    }

    pub fn rate(&self) -> f64 {
        self.config.rate as f64
    }

    pub fn set_info(&self, info: OutputInfo) {
        *self.info.lock() = info;
    }

    pub fn info(&self) -> OutputInfo {
        self.info.lock().clone()
    }

    /// Trames écrites depuis l'ouverture.
    pub fn written_frames(&self) -> u64 {
        self.ring.write_pos() / self.frame_bytes as u64
    }

    pub fn read_frames(&self) -> u64 {
        self.ring.read_pos() / self.frame_bytes as u64
    }

    pub fn buffered_seconds(&self) -> f64 {
        (self.ring.available_read() / self.frame_bytes) as f64 / self.rate()
    }

    /// Position audible (en trames du tampon), lissée et monotone.
    pub fn played_frames(&self) -> f64 {
        self.clock.position(monotonic_ns())
    }

    /// Fige l'horloge (pause) à la position audible.
    pub fn clock_freeze(&self) {
        self.clock.freeze(monotonic_ns());
    }

    /// Relance l'horloge ; elle reste figée jusqu'au premier horodatage.
    pub fn clock_resume(&self) {
        self.clock.resume(monotonic_ns());
    }

    /// Après un vidage du tampon, l'horloge repart de la position de lecture.
    pub fn clock_reset_to_read_pos(&self) {
        self.clock.reset(self.read_frames());
    }

    /// Tout ce qui a été écrit a-t-il été entendu ?
    pub fn drained(&self) -> bool {
        if self.ring.available_read() > 0 {
            return false;
        }
        let written = self.written_frames() as f64;
        let margin = self.rate() * 0.01;
        if self.played_frames() + margin >= written {
            return true;
        }
        let now = monotonic_ns();
        if let Some(raw) = self.clock.raw_position(now) {
            if raw + margin >= written {
                return true;
            }
        }
        // Sécurité : sans horloge exploitable, on attend la latence mesurée
        // (ou 300 ms) après la remise du dernier contenu.
        let last = self.last_content_ns.load(Ordering::Acquire);
        let latency = self.clock.latency_ms().unwrap_or(300.0).clamp(20.0, 2000.0) as i64 * 1_000_000;
        last > 0 && now - last > latency + 300_000_000
    }

    // Fondu de pause (PCM uniquement).
    pub fn set_target_gain(&self, g: f32) {
        self.render.set_pause_target(g);
    }

    pub fn set_gain_immediate(&self, g: f32) {
        self.render.set_pause_immediate(g);
    }

    pub fn current_gain(&self) -> f32 {
        self.render.pause_current()
    }

    pub fn target_gain(&self) -> f32 {
        self.render.pause_target()
    }

    /// Diagnostic de la sortie pour l'inspecteur.
    pub fn diagnostics(&self) -> OutputDiagnostics {
        let info = self.info();
        let (ok, ko) = self.clock.timestamp_counts();
        let rate = self.rate().max(1.0);
        OutputDiagnostics {
            latency_ms: self.clock.latency_ms(),
            clock_source: self.clock.source(),
            timestamps_valid: ok,
            timestamps_rejected: ko,
            device_buffer_ms: info.buffer_frames as f64 / rate * 1000.0,
            ring_ms: self.buffered_seconds() * 1000.0,
            burst_frames: info.burst_frames,
            underruns: self.underruns.load(Ordering::Relaxed),
        }
    }
}

/// Mesures de la sortie (inspecteur du trajet du signal).
#[derive(Clone, Debug)]
pub struct OutputDiagnostics {
    pub latency_ms: Option<f32>,
    pub clock_source: ClockSource,
    pub timestamps_valid: u64,
    pub timestamps_rejected: u64,
    pub device_buffer_ms: f64,
    pub ring_ms: f64,
    pub burst_frames: u32,
    pub underruns: u64,
}

/// État privé du rappel temps réel : rendu et alimentation de l'horloge.
pub struct CallbackState {
    pub renderer: Renderer,
    pub feeder: ClockFeeder,
}

impl CallbackState {
    pub fn new(shared: &AoShared) -> Self {
        let c = &shared.config;
        CallbackState {
            renderer: Renderer::new(c.channels(), c.rate, c.format, c.content, &shared.render),
            feeder: ClockFeeder::new(),
        }
    }

    /// Un rappel complet : rendu de `frames` trames dans `out` puis mise à
    /// jour de l'horloge. `dev_before` : trames déjà écrites vers le
    /// périphérique ; `timestamp` et `frames_read` : mesures du périphérique.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        shared: &AoShared,
        out: &mut [u8],
        frames: usize,
        dev_before: i64,
        timestamp: Option<(i64, i64)>,
        frames_read: Option<i64>,
        buffer_frames: u32,
    ) {
        let (ring_before, content) = self.renderer.render(&shared.ring, &shared.render, out, frames);
        let now = monotonic_ns();
        if content > 0 {
            shared.last_content_ns.store(now, Ordering::Release);
        }
        if content < frames && shared.playing.load(Ordering::Relaxed) {
            shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        self.feeder.feed(
            &shared.clock,
            &clock::CallbackFrame {
                dev_before,
                ring_before,
                content: content as u64,
                frames: frames as u64,
                timestamp,
                frames_read,
                buffer_frames,
                now,
            },
        );
    }
}

/// Pilote de sortie (équivalent de `struct ao_driver`).
pub trait AoDriver: Send {
    fn name(&self) -> &'static str;
    /// Ouvre le périphérique ; renvoie la configuration effectivement obtenue
    /// (le système peut imposer une autre fréquence ou disposition).
    fn open(&mut self, request: &OutputConfig, mode: OpenMode) -> Result<OutputConfig>;
    /// Ce que le système a réellement accordé (mode, fréquence matérielle…).
    fn info(&self) -> OutputInfo;
    /// Attache l'état partagé (créé d'après la configuration obtenue) et
    /// installe le rappel. Appelé une fois après `open`.
    fn attach(&mut self, shared: Arc<AoShared>) -> Result<()>;
    fn start(&mut self) -> Result<()>;
    /// Met en pause et attend l'arrêt effectif du rappel. Le contenu déjà
    /// remis au périphérique est conservé et joué à la reprise : il n'existe
    /// volontairement pas de vidage (`AAudioStream_requestFlush` décale les
    /// positions des horodatages sur le chemin AudioTrack) ; pour jeter ce
    /// contenu, le moteur rouvre le flux.
    fn pause(&mut self) -> Result<()>;
    /// Agrandit le tampon du périphérique après des sous-alimentations.
    fn grow_buffer(&mut self) -> bool {
        false
    }
    /// Latence matérielle estimée, en secondes.
    fn device_latency(&self) -> f64;
    fn close(&mut self);
}

/// Crée le pilote de sortie de la plateforme.
pub fn create_driver() -> Box<dyn AoDriver> {
    #[cfg(target_os = "android")]
    {
        Box::new(aaudio::AaudioDriver::new())
    }
    #[cfg(not(target_os = "android"))]
    {
        Box::new(null::NullDriver::new())
    }
}
