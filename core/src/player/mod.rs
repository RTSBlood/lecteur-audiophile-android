//! Lecteur — équivalent de `player/` de mpv (MPContext, boucle de lecture,
//! `player/audio.c`). Un thread « moteur » possède tout l'état de lecture et
//! reçoit des commandes ; l'interface lit un instantané partagé.

pub mod engine;
pub mod listen;
pub mod output;
pub mod pipeline;
pub mod queue;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{unbounded, Sender};
use parking_lot::{Mutex, RwLock};

use crate::audio::decode::DecoderKind;
use crate::audio::out::AoShared;
use crate::error::{CoreError, Result};
use crate::platform::{AudioSettings, DeviceCaps, PlatformBridge};

pub use queue::{PlayItem, QueueEntry, RepeatMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PlaybackStatus {
    Arret,
    Chargement,
    Lecture,
    Pause,
    Termine,
}

/// Qualité globale du trajet du signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SignalQuality {
    /// Échantillons transmis tels quels jusqu'au convertisseur : source sans
    /// perte, aucun traitement, aucun rééchantillonnage, sortie directe
    /// (mixeur USB bit-perfect ou mode exclusif vérifié).
    BitPerfect,
    /// Aucun traitement par l'application, mais le système peut encore
    /// mélanger ou rééchantillonner (mixeur Android).
    Transparent,
    /// Traitement actif (égaliseur, gain, rééchantillonnage, virtualisation…).
    Traite,
    /// Flux compressé transmis à l'amplificateur.
    Bitstream,
}

/// Description du trajet du signal pour l'inspecteur audio.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SignalPath {
    pub source_format: String,
    pub source_details: String,
    /// « Hi-Res Lossless », « Lossless » ou « Compression avec perte ».
    pub source_quality: String,
    pub container: String,
    pub decoder_kind: DecoderKind,
    pub decoder_label: String,
    pub decoder_name: String,
    pub processing: Vec<String>,
    /// Où a lieu le rééchantillonnage (ou « Aucun rééchantillonnage »).
    pub resampling: String,
    pub output_api: String,
    /// Mode de sortie : partagé, exclusif, bit-perfect USB, bitstream.
    pub output_mode: String,
    pub output_format: String,
    pub output_rate: u32,
    /// Fréquence du matériel (0 si inconnue, Android < 14) : celle du flux
    /// qu'Android remet au matériel (en Bluetooth, au codec, qui peut encore
    /// la convertir).
    pub hardware_rate: u32,
    pub hardware_format: String,
    /// Voies du flux matériel (« Stéréo »… ; vide si inconnu, Android < 14).
    pub hardware_channels: String,
    pub output_channels: String,
    pub output_device: String,
    /// Type de sortie (Bluetooth : le codec convertit encore après Android).
    pub output_kind: crate::platform::OutputKind,
    pub spatialized: bool,
    pub quality: SignalQuality,
    pub underruns: u64,
}

/// Mesures en direct de la sortie (latence, horloge), lues par l'inspecteur.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OutputDiagnostics {
    pub active: bool,
    /// Position affichée (barre de progression, paroles, Media3), en ms.
    pub position_ms: i64,
    /// Position mesurée à l'instant même d'après le dernier horodatage du
    /// périphérique, sans lissage (ms), −1 si aucune mesure.
    pub measured_position_ms: i64,
    /// Compensation de latence réglée par l'utilisateur (ms).
    pub compensation_ms: i32,
    /// Latence de sortie mesurée (ms), −1 si inconnue.
    pub latency_ms: f32,
    pub clock_source: String,
    pub timestamps_valid: u64,
    pub timestamps_rejected: u64,
    pub device_buffer_ms: f32,
    pub software_buffer_ms: f32,
    pub burst_frames: u32,
    pub underruns: u64,
}

/// Événements émis par le moteur.
#[derive(Clone, Debug)]
pub enum PlayerEvent {
    Status(PlaybackStatus),
    /// Le morceau audible a changé.
    TrackChanged { uid: Option<u64> },
    /// Un morceau a été assez entendu pour compter une écoute (`listen`).
    TrackListened { track_id: i64 },
    QueueChanged,
    SignalPath(SignalPath),
    Error(String),
    SleepTimer { remaining_ms: Option<i64> },
}

pub type Emitter = Arc<dyn Fn(PlayerEvent) + Send + Sync>;

pub enum Command {
    Load {
        items: Vec<Arc<PlayItem>>,
        start: usize,
        position: f64,
        shuffle: bool,
        play: bool,
    },
    Insert {
        items: Vec<Arc<PlayItem>>,
        next: bool,
    },
    /// Reprise d'une session : ordre de lecture enregistré, ordre d'origine
    /// (positions dans `items`) si la lecture aléatoire était active.
    Restore {
        items: Vec<Arc<PlayItem>>,
        original: Option<Vec<usize>>,
        start: usize,
        position: f64,
        shuffle: bool,
        play: bool,
    },
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    Seek(f64),
    /// Les entrées de la file sont désignées par leur identifiant, pas par
    /// leur rang : un rang lu à l'écran peut être périmé à l'exécution.
    /// `keep_paused` : en pause, change de morceau sans relancer la lecture.
    JumpTo {
        uid: u64,
        keep_paused: bool,
    },
    Remove(u64),
    Move {
        uid: u64,
        to: usize,
    },
    Clear,
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    SetVolume(f32),
    SetDuck(bool),
    Settings(AudioSettings),
    Caps(DeviceCaps),
    SleepTimer {
        minutes: u32,
        end_of_track: bool,
    },
    CancelSleepTimer,
    /// Morceaux dont le fichier a changé de place : ancien identifiant →
    /// fiche à jour.
    UpdateItems(HashMap<i64, Arc<PlayItem>>),
    /// Écran allumé ou éteint.
    Screen(bool),
    /// Rien à faire, sinon regarder tout de suite l'état de la sortie.
    Wake,
    Shutdown,
}

/// Segment de la chronologie du tampon : à partir de la trame `start_frame`
/// (domaine du tampon de sortie), on entend l'entrée `uid` à la position
/// `pts` (secondes depuis le début du morceau).
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub start_frame: u64,
    pub uid: u64,
    pub pts: f64,
    /// Passage du morceau (compteur d'écoutes) : conservé par une recherche,
    /// nouveau à chaque enchaînement, « répéter un » compris.
    pub passage: u64,
}

/// État lisible depuis n'importe quel thread.
pub struct SharedState {
    pub status: PlaybackStatus,
    pub entries: Arc<Vec<QueueEntry>>,
    /// Ordre d'origine (identifiants de file) quand l'aléatoire est actif.
    pub original: Option<Arc<Vec<u64>>>,
    /// Incrémenté à chaque modification de la file.
    pub queue_version: u64,
    pub current_index: Option<usize>,
    pub current_uid: Option<u64>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub volume: f32,
    pub duration: f64,
    pub signal: Option<SignalPath>,
    /// Position à afficher quand aucune sortie n'est active.
    pub idle_position: f64,
    pub sleep_deadline_ms: Option<i64>,
    pub sleep_end_of_track: bool,
    /// Retard supplémentaire de la sortie non mesuré par le système
    /// (secondes, réglage « Compensation de latence ») : retranché de la
    /// position audible pour la barre, les paroles et Media3.
    pub latency_compensation: f64,
}

pub struct PlayerShared {
    pub state: RwLock<SharedState>,
    pub ao: RwLock<Option<Arc<AoShared>>>,
    pub timeline: Mutex<VecDeque<Segment>>,
    /// Réveils du moteur depuis le démarrage.
    #[cfg(test)]
    pub ticks: std::sync::atomic::AtomicU64,
}

impl PlayerShared {
    fn new() -> Self {
        PlayerShared {
            state: RwLock::new(SharedState {
                status: PlaybackStatus::Arret,
                entries: Arc::new(Vec::new()),
                original: None,
                queue_version: 0,
                current_index: None,
                current_uid: None,
                shuffle: false,
                repeat: RepeatMode::Desactive,
                volume: 1.0,
                duration: 0.0,
                signal: None,
                idle_position: 0.0,
                sleep_deadline_ms: None,
                sleep_end_of_track: false,
                latency_compensation: 0.0,
            }),
            ao: RwLock::new(None),
            timeline: Mutex::new(VecDeque::new()),
            #[cfg(test)]
            ticks: Default::default(),
        }
    }

    /// Trame du tampon à considérer comme audible : horloge de la sortie
    /// moins la compensation de latence réglée par l'utilisateur.
    fn compensated(&self, ao: &AoShared, frames: f64) -> f64 {
        let comp = self.state.read().latency_compensation;
        (frames - comp * ao.rate()).clamp(0.0, ao.written_frames() as f64)
    }

    /// Position audible compensée, en trames du tampon de sortie.
    pub fn played_frames(&self) -> Option<f64> {
        let ao = self.ao.read().clone()?;
        Some(self.compensated(&ao, ao.played_frames()))
    }

    /// Entrée et position (secondes) correspondant à la trame `played`.
    fn locate(&self, ao: &AoShared, played: f64) -> Option<(u64, f64)> {
        let tl = self.timeline.lock();
        let seg = tl.iter().rev().find(|s| (s.start_frame as f64) <= played).or_else(|| tl.front())?;
        let pos = seg.pts + ((played - seg.start_frame as f64).max(0.0) / ao.rate());
        Some((seg.uid, pos))
    }

    /// Entrée audible et position (secondes) d'après l'horloge de la sortie.
    pub fn audible(&self) -> Option<(u64, f64)> {
        let ao = self.ao.read().clone()?;
        let played = self.compensated(&ao, ao.played_frames());
        self.locate(&ao, played)
    }

    /// Position (secondes) où le rendu du morceau audible s'est arrêté : la
    /// fin du tampon du périphérique, déjà remise, la précède. Reprendre ici
    /// après une pause n'omet et ne répète rien.
    pub fn rendered_position(&self) -> Option<f64> {
        let ao = self.ao.read().clone()?;
        let played = self.compensated(&ao, ao.played_frames());
        let tl = self.timeline.lock();
        let i = tl.iter().rposition(|s| (s.start_frame as f64) <= played).unwrap_or(0);
        let seg = tl.get(i)?;
        let end = tl.get(i + 1).map(|n| n.start_frame).unwrap_or(u64::MAX);
        let frames = ao.read_frames().min(end).saturating_sub(seg.start_frame);
        Some(seg.pts + frames as f64 / ao.rate().max(1.0))
    }

    /// Position du morceau courant en secondes. La barre de progression, les
    /// paroles et Media3 lisent tous cette même horloge.
    pub fn position(&self) -> f64 {
        let (cur, idle, dur) = {
            let s = self.state.read();
            (s.current_uid, s.idle_position, s.duration)
        };
        let clamp = |p: f64| if dur > 0.0 { p.min(dur) } else { p };
        match (self.audible(), cur) {
            (Some((uid, pos)), Some(c)) if uid == c => clamp(pos),
            // Le morceau suivant vient de devenir audible et l'état n'est pas
            // encore mis à jour (moins de 10 ms) : l'ancien est terminé.
            (Some(_), Some(_)) if dur > 0.0 => dur,
            _ => idle,
        }
    }

    /// Mesures en direct de la sortie.
    pub fn diagnostics(&self) -> OutputDiagnostics {
        let compensation_ms = (self.state.read().latency_compensation * 1000.0).round() as i32;
        let position_ms = (self.position() * 1000.0) as i64;
        match self.ao.read().clone() {
            Some(ao) => {
                let d = ao.diagnostics();
                let current = self.state.read().current_uid;
                let measured_position_ms = ao
                    .clock
                    .raw_position(crate::util::monotonic_ns())
                    .and_then(|raw| self.locate(&ao, self.compensated(&ao, raw)))
                    .filter(|(uid, _)| Some(*uid) == current)
                    .map(|(_, pos)| (pos * 1000.0) as i64)
                    .unwrap_or(-1);
                OutputDiagnostics {
                    active: true,
                    position_ms,
                    measured_position_ms,
                    compensation_ms,
                    latency_ms: d.latency_ms.unwrap_or(-1.0),
                    clock_source: d.clock_source.label().to_string(),
                    timestamps_valid: d.timestamps_valid,
                    timestamps_rejected: d.timestamps_rejected,
                    device_buffer_ms: d.device_buffer_ms as f32,
                    software_buffer_ms: d.ring_ms as f32,
                    burst_frames: d.burst_frames,
                    underruns: d.underruns,
                }
            }
            None => OutputDiagnostics {
                active: false,
                position_ms,
                measured_position_ms: -1,
                compensation_ms,
                latency_ms: -1.0,
                clock_source: crate::i18n::t("output_closed").into(),
                timestamps_valid: 0,
                timestamps_rejected: 0,
                device_buffer_ms: 0.0,
                software_buffer_ms: 0.0,
                burst_frames: 0,
                underruns: 0,
            },
        }
    }
}

pub struct Player {
    tx: Sender<Command>,
    pub shared: Arc<PlayerShared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Player {
    pub fn new(
        settings: AudioSettings,
        caps: DeviceCaps,
        platform: Arc<dyn PlatformBridge>,
        emit: Emitter,
    ) -> Result<Self> {
        let (tx, rx) = unbounded();
        let shared = Arc::new(PlayerShared::new());
        let sh = shared.clone();
        let wake = tx.clone();
        let thread = std::thread::Builder::new()
            .name("lecteur-moteur".into())
            .spawn(move || {
                let mut engine = engine::Engine::new(rx, wake, sh, emit, platform, settings, caps);
                engine.run();
            })
            .map_err(CoreError::Io)?;
        Ok(Player {
            tx,
            shared,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Accès aux commandes depuis un autre thread (fin d'analyse).
    pub fn sender(&self) -> Sender<Command> {
        self.tx.clone()
    }

    pub fn send(&self, cmd: Command) -> Result<()> {
        self.tx.send(cmd).map_err(|_| CoreError::EngineStopped)
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(t) = self.thread.lock().take() {
            let _ = t.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests;
