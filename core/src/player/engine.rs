//! Thread du moteur : boucle de lecture (`player/playloop.c`), remplissage
//! de la sortie et enchaînements (`player/audio.c` : lecture sans blanc,
//! ReplayGain), fondu enchaîné, minuterie de mise en veille.
//!
//! Les traitements globaux (égaliseur, crossfeed, volume, atténuation,
//! ReplayGain, limiteur) ne sont plus appliqués ici mais transmis au rendu
//! temps réel de la sortie (`audio::out::render`), après le tampon : un
//! réglage est entendu en quelques dizaines de millisecondes.

use std::collections::{HashSet, VecDeque};
use std::f32::consts::FRAC_PI_2;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use crate::audio::chmap::ChMap;
use crate::audio::decode::DecoderKind;
use crate::audio::filter::dynamics::volume_curve;
use crate::audio::filter::PcmBlock;
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::audio::out::render::{DspParams, EqParams, GainSegment};
use crate::audio::out::{create_driver, AoDriver, AoShared, OpenMode, OutputInfo};
use crate::audio::quality;
use crate::demux::StreamInfo;
use crate::error::{CoreError, Result};
use crate::platform::{
    AudioSettings, CrossfeedLevel, DeviceCaps, DsdMode, OutputContent, OutputKind, OutputRequest,
    PlatformBridge, PreferredFormat, PreparedOutput, ReplayGainMode,
};
use crate::util::{gain_to_db, monotonic_ns, now_ms};

use super::listen::{self, ListenCounter};
use super::output::{self, DeviceWriter};
use super::pipeline::{PcmTarget, PipeOut, TrackPipeline};
use super::queue::{Queue, QueueEntry};
use super::{
    Command, Emitter, PlaybackStatus, PlayerEvent, PlayerShared, Segment, SignalPath, SignalQuality,
};

const PREBUFFER_SECONDS: f64 = 0.25;
const PREFETCH_SECONDS: f64 = 10.0;
const XFADE_CHUNK: usize = 2048;
/// Fondu enchaîné minimal : en deçà, enchaînement sans blanc.
const XFADE_MIN_SECONDS: f64 = 0.3;
const SLEEP_FADE_SECONDS: f64 = 20.0;
const DUCK_GAIN: f32 = 0.25;
/// Échecs d'ouverture de la sortie d'affilée avant d'arrêter la lecture.
const MAX_OUTPUT_FAILURES: u32 = 3;
/// Morceaux illisibles d'affilée avant d'arrêter la lecture : au-delà, c'est
/// le support qui manque (carte SD retirée), pas quelques fichiers.
const MAX_UNREADABLE: usize = 20;
/// Attente entre deux passages du moteur quand un événement est proche :
/// démarrage du son, changement de morceau, fin de la file.
const WAIT_SHORT: f64 = 0.010;
/// En régime établi, avec plusieurs secondes d'avance dans le tampon. Les
/// commandes et la coupure du flux réveillent le moteur sans attendre.
const WAIT_STEADY: f64 = 0.2;
const WAIT_SCREEN_OFF: f64 = 1.0;
/// En pause ou à l'arrêt.
const WAIT_IDLE: f64 = 1.0;
/// Pas du fondu de la minuterie de veille.
const WAIT_SLEEP_FADE: f64 = 0.04;
/// Bits significatifs que transporte la chaîne de lecture (flottant 32 bits).
const CHAIN_BITS: u32 = 24;

struct Crossfade {
    incoming: TrackPipeline,
    total: usize,
    done: usize,
    channels: usize,
    rate: u32,
    /// Gain relatif du morceau sortant : le segment du fondu porte le gain
    /// ReplayGain du morceau entrant.
    rel_a: f32,
    a: VecDeque<f32>,
    b: VecDeque<f32>,
    a_eof: bool,
    b_eof: bool,
}

struct Sleep {
    deadline_ns: Option<i64>,
    end_of_track: bool,
}

/// Fondu appliqué avant de mettre la sortie en pause.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PauseFade {
    /// Pause immédiate (tampon déjà vidé, arrêt).
    Off,
    /// Selon le réglage « Fondu à la pause et à la reprise ».
    IfEnabled,
    /// Toujours (recherche, changement de morceau) : la fin du tampon du
    /// périphérique, jouée à la reprise, n'est alors que du silence.
    Always,
}

enum Produced {
    Bytes(Vec<u8>),
    Nothing,
    Stop,
}

/// Segment de gain : à partir de la trame `start`, le gain ReplayGain du
/// morceau `uid`.
#[derive(Clone, Copy)]
struct GainEntry {
    start: u64,
    uid: u64,
    gain: f32,
}

/// Ce que l'inspecteur dit d'un morceau d'après son décodage.
#[derive(Clone)]
struct Decoded {
    uid: u64,
    info: StreamInfo,
    layout: ChMap,
    rate: u32,
    kind: DecoderKind,
    decoder: String,
    gain: f32,
    binaural: bool,
}

impl Decoded {
    fn of(p: &TrackPipeline) -> Self {
        let info = p.info.clone();
        Decoded {
            uid: p.entry.uid,
            layout: p.last_frame_layout.clone().unwrap_or_else(|| info.channels.clone()),
            rate: if p.last_frame_rate > 0 { p.last_frame_rate } else { info.sample_rate },
            kind: p.decoder_kind(),
            decoder: p.decoder_description(),
            gain: p.gain(),
            binaural: p.target().is_some_and(|t| t.binaural),
            info,
        }
    }
}

pub struct Engine {
    rx: Receiver<Command>,
    /// Pour que la sortie puisse réveiller le moteur.
    wake: Sender<Command>,
    shared: Arc<PlayerShared>,
    emit: Emitter,
    platform: Arc<dyn PlatformBridge>,
    settings: AudioSettings,
    caps: DeviceCaps,
    screen_on: bool,
    queue: Queue,
    driver: Box<dyn AoDriver>,
    ao: Option<Arc<AoShared>>,
    ao_request: Option<OutputConfig>,
    /// Configuration demandée au pilote après la préparation par Android.
    ao_wanted: Option<OutputConfig>,
    ao_cfg: Option<OutputConfig>,
    /// Mode demandé au pilote pour la sortie en cours.
    ao_mode: OpenMode,
    out_info: OutputInfo,
    prepared: PreparedOutput,
    /// Résolution de la source annoncée lors de la dernière préparation.
    prepared_bits: u32,
    /// Échecs d'ouverture de la sortie depuis le dernier morceau chargé.
    output_failures: u32,
    /// Le DoP sort en entiers 24 bits : les mots 32 bits du décodeur sont
    /// repliés sur 3 octets.
    repack_i24: bool,
    ao_started: bool,
    /// Le rappel du périphérique est arrêté (pause réussie ou flux jamais
    /// démarré) : le tampon peut être vidé directement.
    callbacks_stopped: bool,
    /// Le tampon du périphérique (en pause) contient encore du son audible :
    /// il serait joué à la reprise. Faux après un fondu complet, une
    /// vidange ou une réouverture.
    device_dirty: bool,
    fade_in_next_start: bool,
    writer: Option<DeviceWriter>,
    status: PlaybackStatus,
    current: Option<TrackPipeline>,
    next: Option<TrackPipeline>,
    next_failed: Option<u64>,
    /// Entrées sautées parce qu'illisibles : le morceau engagé n'est alors
    /// pas celui qui suit dans la file.
    unreadable: HashSet<u64>,
    xfade: Option<Crossfade>,
    xfade_blocked: Option<u64>,
    pending_reopen: Option<(TrackPipeline, OutputConfig, PcmTarget)>,
    carry: Option<PcmBlock>,
    ending: bool,
    leftover: Vec<u8>,
    gains: VecDeque<GainEntry>,
    volume_level: f32,
    duck: bool,
    sleep: Option<Sleep>,
    sleep_fade: f32,
    audible_uid: Option<u64>,
    /// Morceaux entièrement décodés dont la fin est encore dans le tampon :
    /// l'inspecteur les décrit jusqu'à ce que le suivant s'entende.
    decoded: Vec<Decoded>,
    listen: ListenCounter,
    last_passage: u64,
    binaural_wanted: bool,
    reconnect_at: Option<Instant>,
    last_signal: Option<SignalPath>,
    last_underruns: u64,
    queue_version: u64,
}

/// Morceaux illisibles rencontrés à la recherche du prochain morceau lisible :
/// un seul message pour tous.
#[derive(Default)]
struct Unreadable {
    count: usize,
    first: String,
}

impl Unreadable {
    fn add(&mut self, e: &CoreError) {
        log::error!("{e}");
        if self.count == 0 {
            self.first = e.to_string();
        }
        self.count += 1;
    }

    /// `stopped` : la lecture s'arrête faute de morceau lisible.
    fn message(self, stopped: bool) -> Option<String> {
        match self.count {
            0 => None,
            1 => Some(self.first),
            n => {
                let key = if stopped { "tracks_unreadable_stopped" } else { "tracks_unreadable_skipped" };
                Some(crate::i18n::tf(key, &[&n, &self.first]))
            }
        }
    }
}

fn rg_db(gain: f32) -> String {
    crate::i18n::dec(format!("{:+.1} dB", gain))
}

fn khz(rate: u32) -> String {
    let k = rate as f64 / 1000.0;
    if (k - k.round()).abs() < 1e-6 {
        format!("{} kHz", k.round() as u64)
    } else {
        crate::i18n::dec(format!("{:.1} kHz", k))
    }
}

impl Engine {
    pub fn new(
        rx: Receiver<Command>,
        wake: Sender<Command>,
        shared: Arc<PlayerShared>,
        emit: Emitter,
        platform: Arc<dyn PlatformBridge>,
        settings: AudioSettings,
        caps: DeviceCaps,
    ) -> Self {
        shared.state.write().latency_compensation = settings.latency_compensation_seconds();
        Engine {
            rx,
            wake,
            shared,
            emit,
            platform,
            settings,
            caps,
            screen_on: true,
            queue: Queue::new(),
            driver: create_driver(),
            ao: None,
            ao_request: None,
            ao_wanted: None,
            ao_cfg: None,
            ao_mode: OpenMode::Shared,
            out_info: OutputInfo::default(),
            prepared: PreparedOutput::neutral(),
            prepared_bits: 0,
            output_failures: 0,
            repack_i24: false,
            ao_started: false,
            callbacks_stopped: true,
            device_dirty: false,
            fade_in_next_start: false,
            writer: None,
            status: PlaybackStatus::Arret,
            current: None,
            next: None,
            next_failed: None,
            unreadable: HashSet::new(),
            xfade: None,
            xfade_blocked: None,
            pending_reopen: None,
            carry: None,
            ending: false,
            leftover: Vec::new(),
            gains: VecDeque::new(),
            volume_level: 1.0,
            duck: false,
            sleep: None,
            sleep_fade: 1.0,
            audible_uid: None,
            decoded: Vec::new(),
            listen: ListenCounter::default(),
            last_passage: 0,
            binaural_wanted: false,
            reconnect_at: None,
            last_signal: None,
            last_underruns: 0,
            queue_version: 0,
        }
    }

    // ------------------------------------------------------------------
    // Boucle principale
    // ------------------------------------------------------------------

    pub fn run(&mut self) {
        loop {
            #[cfg(test)]
            self.shared.ticks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match self.rx.recv_timeout(self.next_wait()) {
                Ok(Command::Shutdown) => break,
                Ok(cmd) => {
                    self.guarded(|e| e.handle(cmd));
                    let mut stop = false;
                    while let Ok(c) = self.rx.try_recv() {
                        if matches!(c, Command::Shutdown) {
                            stop = true;
                            break;
                        }
                        self.guarded(|e| e.handle(c));
                    }
                    if stop {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.guarded(|e| e.tick());
        }
        self.pause_output(PauseFade::Off);
        self.close_output();
    }

    /// Temps pendant lequel rien n'est à faire, sauf commande reçue ou flux
    /// coupé. Le tampon garde plusieurs secondes d'avance : le moteur dort
    /// jusqu'à la prochaine échéance au lieu de vérifier cent fois par seconde.
    fn next_wait(&self) -> Duration {
        let seconds = match self.status {
            PlaybackStatus::Lecture => self.playing_wait(),
            PlaybackStatus::Chargement => WAIT_SHORT,
            _ => WAIT_IDLE,
        };
        Duration::from_secs_f64(seconds.max(WAIT_SHORT))
    }

    fn playing_wait(&self) -> f64 {
        let Some(ao) = self.ao.as_ref() else { return WAIT_SHORT };
        if ao.disconnected.load(std::sync::atomic::Ordering::Acquire) {
            // Aucune sortie disponible : prochaine tentative prévue.
            return self
                .reconnect_at
                .map(|t| t.saturating_duration_since(Instant::now()).as_secs_f64())
                .unwrap_or(WAIT_SHORT);
        }
        if !self.ao_started {
            return WAIT_SHORT;
        }
        // Jamais plus de la moitié de l'avance : le tampon ne se vide pas, et
        // la fin de la file ou d'un morceau à enchaîner est approchée à temps.
        let steady = if self.screen_on { WAIT_STEADY } else { WAIT_SCREEN_OFF };
        let mut wait = steady.min(ao.buffered_seconds() * 0.5);
        // Le morceau suivant devient audible : titre et pochette changent alors.
        if let Some(played) = self.shared.played_frames() {
            if let Some(next) = self.shared.timeline.lock().get(1) {
                wait = wait.min((next.start_frame as f64 - played) / ao.rate() + 0.002);
            }
        }
        if let Some(deadline) = self.sleep.as_ref().and_then(|s| s.deadline_ns) {
            let left = (deadline - monotonic_ns()) as f64 / 1e9 - SLEEP_FADE_SECONDS;
            wait = wait.min(if left > 0.0 { left } else { WAIT_SLEEP_FADE });
        }
        wait
    }

    /// Exécute une étape en interceptant toute panique : le thread du moteur
    /// ne doit jamais mourir (toutes les commandes échoueraient ensuite).
    fn guarded(&mut self, f: impl FnOnce(&mut Engine)) {
        if std::panic::catch_unwind(AssertUnwindSafe(|| f(self))).is_err() {
            log::error!("panique dans le moteur de lecture : arrêt de la lecture");
            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| self.stop_all()));
            (self.emit)(PlayerEvent::Error(
                crate::i18n::t("engine_internal_error").into(),
            ));
        }
    }

    fn handle(&mut self, cmd: Command) {
        if let Err(e) = self.handle_inner(cmd) {
            self.report(&e);
        }
    }

    fn report(&self, e: &CoreError) {
        log::error!("{e}");
        (self.emit)(PlayerEvent::Error(e.to_string()));
    }

    fn report_unreadable(&self, u: Unreadable, stopped: bool) {
        if let Some(m) = u.message(stopped) {
            (self.emit)(PlayerEvent::Error(m));
        }
    }

    fn handle_inner(&mut self, cmd: Command) -> Result<()> {
        // Les commandes de file partent du morceau réellement audible.
        self.update_audible();
        match cmd {
            Command::Load {
                items,
                start,
                position,
                shuffle,
                play,
            } => {
                self.queue.replace(items, start, shuffle);
                self.publish_queue();
                if let Some(e) = self.queue.current().cloned() {
                    self.load_entry(e, position, play)?;
                } else {
                    self.stop_all();
                }
            }
            Command::Restore {
                items,
                original,
                start,
                position,
                shuffle,
                play,
            } => {
                self.queue.restore(items, original, start, shuffle);
                self.publish_queue();
                if let Some(e) = self.queue.current().cloned() {
                    let duration = e.item.duration_ms as f64 / 1000.0;
                    let uid = e.uid;
                    self.load_entry(e, position, play)?;
                    // Session reprise au-delà du seuil : l'écoute a été
                    // comptée avant la fermeture de l'application.
                    if position >= listen::threshold(duration) && self.current_uid() == Some(uid) {
                        self.listen.mark_counted();
                    }
                }
            }
            Command::Insert { items, next } => {
                let was_empty = self.queue.is_empty();
                self.queue.insert(items, next);
                self.publish_queue();
                if was_empty {
                    if let Some(e) = self.queue.current().cloned() {
                        self.load_entry(e, 0.0, true)?;
                    }
                } else {
                    self.recheck_engaged()?;
                }
            }
            Command::Play => self.play()?,
            Command::Pause => self.pause(),
            Command::Toggle => {
                if self.status == PlaybackStatus::Lecture {
                    self.pause();
                } else {
                    self.play()?;
                }
            }
            Command::Stop => self.stop_all(),
            Command::Next => {
                let uid = self.current_uid();
                if let Some(e) = uid.and_then(|u| self.queue.manual_next(u)) {
                    let play = self.status != PlaybackStatus::Pause;
                    self.load_entry(e, 0.0, play)?;
                }
            }
            Command::Previous => {
                if self.shared.position() > 3.0 {
                    self.seek(0.0)?;
                } else if let Some(e) = self.current_uid().and_then(|u| self.queue.manual_previous(u)) {
                    let play = self.status != PlaybackStatus::Pause;
                    self.load_entry(e, 0.0, play)?;
                }
            }
            Command::Seek(t) => self.seek(t)?,
            Command::JumpTo { uid, keep_paused } => {
                if let Some(e) = self.queue.get(uid).cloned() {
                    let play = !(keep_paused && self.status == PlaybackStatus::Pause);
                    self.load_entry(e, 0.0, play)?;
                }
            }
            Command::Remove(uid) => {
                let cur = self.current_uid();
                if let Some(removed) = self.queue.index_of(uid).and_then(|i| self.queue.remove(i)) {
                    self.publish_queue();
                    if Some(removed.uid) == cur {
                        match self.queue.current().cloned() {
                            Some(e) => {
                                let play = self.status == PlaybackStatus::Lecture;
                                self.load_entry(e, 0.0, play)?;
                            }
                            None => self.stop_all(),
                        }
                    } else {
                        self.recheck_engaged()?;
                    }
                }
            }
            Command::Move { uid, to } => {
                if let Some(from) = self.queue.index_of(uid) {
                    self.queue.move_item(from, to);
                    self.publish_queue();
                    self.recheck_engaged()?;
                }
            }
            Command::Clear => {
                self.queue.clear();
                self.stop_all();
                self.publish_queue();
            }
            Command::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.publish_queue();
                self.recheck_engaged()?;
            }
            Command::SetRepeat(r) => {
                self.queue.repeat = r;
                self.publish_queue();
                self.recheck_engaged()?;
            }
            Command::SetVolume(v) => {
                self.volume_level = v.clamp(0.0, 1.0);
                self.shared.state.write().volume = self.volume_level;
                self.push_master_gain();
                self.publish_signal();
            }
            Command::SetDuck(d) => {
                self.duck = d;
                self.push_master_gain();
                self.publish_signal();
            }
            Command::Settings(s) => self.apply_settings(s)?,
            Command::Caps(c) => {
                if c != self.caps {
                    // Autre périphérique : le mixeur bit-perfect et le mode
                    // exclusif sont à redemander à Android.
                    let device_changed = c.output_kind != self.caps.output_kind
                        || c.output_name != self.caps.output_name
                        || c.usb_dac != self.caps.usb_dac;
                    self.caps = c;
                    self.reload_current(device_changed)?;
                }
            }
            Command::SleepTimer { minutes, end_of_track } => {
                self.sleep = Some(Sleep {
                    deadline_ns: (!end_of_track).then(|| monotonic_ns() + minutes as i64 * 60_000_000_000),
                    end_of_track,
                });
                {
                    let mut st = self.shared.state.write();
                    st.sleep_end_of_track = end_of_track;
                    st.sleep_deadline_ms = (!end_of_track).then(|| now_ms() + minutes as i64 * 60_000);
                }
                (self.emit)(PlayerEvent::SleepTimer {
                    remaining_ms: (!end_of_track).then_some(minutes as i64 * 60_000),
                });
                self.recheck_engaged()?;
            }
            Command::CancelSleepTimer => {
                self.cancel_sleep();
                self.recheck_engaged()?;
            }
            Command::UpdateItems(items) => {
                let updated = self.queue.replace_items(&items);
                if !updated.is_empty() {
                    self.publish_queue();
                    // Un morceau sauté faute de fichier est peut-être lisible.
                    for uid in &updated {
                        self.unreadable.remove(uid);
                    }
                    self.next_failed = None;
                    self.recheck_engaged()?;
                }
            }
            // La sortie change de mode au prochain morceau, sans couper celui-ci.
            Command::Screen(on) => self.screen_on = on,
            Command::Wake | Command::Shutdown => {}
        }
        Ok(())
    }

    fn tick(&mut self) {
        self.check_output_health();
        if self.status == PlaybackStatus::Lecture {
            if let Err(e) = self.fill() {
                self.report(&e);
                self.skip_after_error();
            }
            self.maybe_start_output();
        }
        self.update_audible();
        if let Err(e) = self.check_transitions() {
            self.report(&e);
        }
        if let Err(e) = self.check_loaded() {
            self.report(&e);
        }
        self.check_sleep();
        self.check_underruns();
    }

    // ------------------------------------------------------------------
    // Sortie audio
    // ------------------------------------------------------------------

    /// Interroge la plateforme (mixeur USB bit-perfect) ; une panique ou une
    /// exception côté Kotlin ne doit pas tuer le moteur.
    fn prepare_platform(&self, request: OutputRequest) -> PreparedOutput {
        let platform = self.platform.clone();
        std::panic::catch_unwind(AssertUnwindSafe(move || platform.prepare_output(request)))
            .unwrap_or_else(|_| {
                log::warn!("préparation de la sortie par Android impossible");
                PreparedOutput::neutral()
            })
    }

    /// Demande à Android de préparer la sortie `req` pour une source de
    /// `bits` bits.
    fn prepare_for(&self, req: &OutputConfig, bits: u32) -> PreparedOutput {
        self.prepare_platform(OutputRequest {
            sample_rate: req.rate,
            channels: req.channels() as u32,
            bits,
            content: match req.content {
                ContentKind::Pcm => OutputContent::Pcm,
                ContentKind::Passthrough => OutputContent::Passthrough,
                ContentKind::Dop => OutputContent::Dop,
            },
            bit_perfect_usb: self.settings.bit_perfect_usb,
        })
    }

    /// Configuration à demander au pilote : `req`, au format retenu par
    /// Android.
    fn wanted_config(req: &OutputConfig, prepared: &PreparedOutput) -> Result<OutputConfig> {
        let mut wanted = req.clone();
        match req.content {
            ContentKind::Pcm => {
                wanted.format = match prepared.format {
                    PreferredFormat::Pcm16 => OutFormat::I16,
                    PreferredFormat::Pcm24 => OutFormat::I24,
                    PreferredFormat::Pcm32 => OutFormat::I32,
                    PreferredFormat::Flottant | PreferredFormat::Auto => OutFormat::F32,
                };
            }
            ContentKind::Dop => {
                // Le DoP traversant le mixeur serait détruit (volume,
                // rééchantillonnage) : il exige le mixeur bit-perfect.
                if !prepared.bit_perfect {
                    return Err(CoreError::Output(
                        crate::i18n::t("dop_requires_bitperfect").into(),
                    ));
                }
                wanted.format = match prepared.format {
                    PreferredFormat::Pcm24 => OutFormat::I24,
                    _ => OutFormat::I32,
                };
            }
            ContentKind::Passthrough => {}
        }
        Ok(wanted)
    }

    /// Mode à demander au pilote. Le mode économe ne vaut que pour la stéréo
    /// passant par le mixeur ordinaire : un son spatialisé suit la tête et ne
    /// supporte pas un grand retard, un DAC bit-perfect n'y passe pas.
    fn mode_for(&self, cfg: &OutputConfig, prepared: &PreparedOutput) -> OpenMode {
        if cfg.content != ContentKind::Pcm || prepared.bit_perfect {
            return OpenMode::Shared;
        }
        if self.settings.exclusive_mode {
            return OpenMode::Exclusive;
        }
        let spatialized = cfg.spatialize
            && self.caps.spatializer_available
            && self.caps.spatializer_enabled
            && self.caps.spatializer_stereo;
        if self.settings.power_saving && !self.screen_on && cfg.channels() == 2 && !spatialized {
            OpenMode::PowerSaving
        } else {
            OpenMode::Shared
        }
    }

    /// La sortie en cours convient-elle à `req`, sauf pour son mode (écran
    /// éteint ou rallumé depuis) ?
    fn mode_outdated(&self, req: &OutputConfig) -> bool {
        self.ao.is_some() && self.mode_for(req, &self.prepared) != self.ao_mode
    }

    fn open_output(&mut self, req: &OutputConfig) -> Result<OutputConfig> {
        self.close_output();
        let bits = match req.content {
            ContentKind::Pcm => self.current_info_bits().unwrap_or(0),
            _ => req.format.bits(),
        };
        let prepared = self.prepare_for(req, bits);
        let wanted = Self::wanted_config(req, &prepared)?;
        let mode = self.mode_for(req, &prepared);
        let actual = match self.driver.open(&wanted, mode) {
            Ok(a) => a,
            Err(e) if req.content == ContentKind::Pcm => {
                log::warn!("{e} ; nouvelle tentative");
                self.open_fallback(req)?
            }
            Err(e) => return Err(e),
        };
        let shared = AoShared::new(actual.clone());
        let wake = self.wake.clone();
        shared.set_waker(move || {
            let _ = wake.send(Command::Wake);
        });
        self.driver.attach(shared.clone())?;
        self.ao_mode = mode;
        self.out_info = self.driver.info();
        self.prepared = prepared;
        self.prepared_bits = bits;
        self.repack_i24 = req.content == ContentKind::Dop && actual.format == OutFormat::I24;
        *self.shared.ao.write() = Some(shared.clone());
        self.shared.timeline.lock().clear();
        self.gains.clear();
        self.ao = Some(shared);
        self.ao_request = Some(req.clone());
        self.ao_wanted = Some(wanted);
        self.ao_cfg = Some(actual.clone());
        self.ao_started = false;
        self.callbacks_stopped = true;
        self.device_dirty = false;
        self.writer = Some(DeviceWriter::new(&actual));
        self.leftover.clear();
        self.push_dsp();
        self.push_master_gain();
        Ok(actual)
    }

    /// Replis successifs : flottant à la même fréquence, stéréo, puis
    /// fréquences plus basses (rapport entier) et enfin 48 kHz. Seul ce cas
    /// entraîne un rééchantillonnage par l'application.
    fn open_fallback(&mut self, req: &OutputConfig) -> Result<OutputConfig> {
        let mut attempts = vec![
            OutputConfig {
                format: OutFormat::F32,
                ..req.clone()
            },
            OutputConfig {
                format: OutFormat::F32,
                chmap: ChMap::stereo(),
                ..req.clone()
            },
        ];
        for rate in output::fallback_rates(req.rate) {
            attempts.push(OutputConfig {
                format: OutFormat::F32,
                rate,
                chmap: ChMap::stereo(),
                ..req.clone()
            });
        }
        let mut last = None;
        for a in attempts {
            match self.driver.open(&a, OpenMode::Shared) {
                Ok(cfg) => return Ok(cfg),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| CoreError::Output(crate::i18n::t("no_audio_output").into())))
    }

    fn close_output(&mut self) {
        self.driver.close();
        *self.shared.ao.write() = None;
        self.ao = None;
        self.ao_request = None;
        self.ao_wanted = None;
        self.ao_cfg = None;
        self.ao_started = false;
        self.callbacks_stopped = true;
        self.device_dirty = false;
        self.leftover.clear();
        self.gains.clear();
        self.shared.timeline.lock().clear();
    }

    /// Paramètres de la chaîne temps réel (égaliseur, crossfeed, limiteur).
    fn push_dsp(&mut self) {
        let Some(ao) = self.ao.clone() else { return };
        if ao.config.content != ContentKind::Pcm {
            return;
        }
        let s = &self.settings;
        let dsp = DspParams {
            eq: EqParams::design(s.eq_enabled, &s.eq_bands, s.eq_preamp_db, ao.config.rate),
            crossfeed: if ao.config.channels() == 2 {
                s.crossfeed
            } else {
                CrossfeedLevel::Desactive
            },
            limiter: s.limiter && self.clip_possible(),
        };
        ao.render.update(|c| c.dsp = dsp);
    }

    /// Volume × atténuation × minuterie, appliqué par le rendu temps réel.
    fn push_master_gain(&self) {
        let Some(ao) = self.ao.as_ref() else { return };
        let duck = if self.duck { DUCK_GAIN } else { 1.0 };
        ao.render
            .set_master_gain(volume_curve(self.volume_level) * duck * self.sleep_fade);
    }

    /// Transmet les segments de gain ReplayGain au rendu temps réel.
    fn push_gains(&mut self) {
        let Some(ao) = self.ao.clone() else { return };
        let played = ao.read_frames();
        // On ne garde que le segment en cours de lecture et les suivants.
        while self.gains.len() > 1 && self.gains[1].start <= played {
            self.gains.pop_front();
        }
        let segs: Vec<GainSegment> = self
            .gains
            .iter()
            .map(|g| GainSegment {
                start: g.start,
                gain: g.gain,
            })
            .collect();
        ao.render.update(|c| c.set_segments(&segs));
    }

    fn add_gain_segment(&mut self, start: u64, uid: u64, gain: f32) {
        while self.gains.back().map(|g| g.start >= start).unwrap_or(false) {
            self.gains.pop_back();
        }
        self.gains.push_back(GainEntry { start, uid, gain });
        self.push_gains();
        // Un gain positif peut rendre le limiteur nécessaire.
        self.push_dsp();
    }

    fn pause_output(&mut self, fade: PauseFade) {
        let Some(ao) = self.ao.clone() else { return };
        if !self.ao_started {
            return;
        }
        let pcm = ao.config.content == ContentKind::Pcm;
        let wanted = match fade {
            PauseFade::Off => false,
            PauseFade::IfEnabled => self.settings.fade_on_pause,
            PauseFade::Always => true,
        };
        let mut faded = false;
        // Mode économe : le rappel suivant peut être loin, le fondu ne serait
        // pas rendu à temps. Android adoucit lui-même la coupure.
        if wanted && pcm && !self.out_info.power_saving {
            ao.set_target_gain(0.0);
            let deadline = Instant::now() + Duration::from_millis(80);
            while ao.current_gain() > 0.0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(3));
            }
            faded = ao.current_gain() <= 0.0;
        }
        match self.driver.pause() {
            Ok(()) => self.callbacks_stopped = true,
            Err(e) => {
                log::warn!("{e}");
                self.callbacks_stopped = false;
            }
        }
        // La fin du tampon du périphérique est-elle silencieuse ? Oui après
        // un fondu complet, ou si plus aucun contenu n'a été remis depuis
        // la durée de ce tampon (vidange, sous-alimentation).
        let buffer_ns = (self.out_info.buffer_frames as f64 / ao.rate().max(1.0) * 1e9) as i64;
        let last = ao.last_content_ns.load(std::sync::atomic::Ordering::Acquire);
        let drained = ao.ring.available_read() == 0 && monotonic_ns() - last > buffer_ns + 20_000_000;
        self.device_dirty = !(faded || drained);
        ao.clock_freeze();
        ao.playing.store(false, std::sync::atomic::Ordering::Release);
        ao.set_gain_immediate(1.0);
        self.ao_started = false;
        self.fade_in_next_start = true;
    }

    /// Jette le contenu en attente (recherche, changement de morceau).
    ///
    /// Le flux n'est jamais vidé par `AAudioStream_requestFlush` : sur le
    /// chemin AudioTrack d'Android (mode partagé), le vidage remet à zéro le
    /// compteur interne des horodatages sans le recaler sur les trames
    /// écrites. Toutes les positions mesurées ensuite retardaient alors de
    /// la latence de sortie : barre de progression et paroles décalées d'une
    /// valeur constante, cumulée à chaque recherche. Le flux est donc
    /// simplement mis en pause après un fondu de 12 ms : la fin de son
    /// tampon, jouée à la reprise, n'est que du silence, et l'horloge attend
    /// la première trame du nouveau contenu. Si la fin du tampon n'est pas
    /// silencieuse (pause sans fondu, passthrough, DoP), le flux est rouvert,
    /// avec des compteurs neufs.
    fn discard_output(&mut self) {
        if self.ao.is_none() {
            return;
        }
        if self.ao_started {
            self.pause_output(PauseFade::Always);
        } else if !self.callbacks_stopped {
            self.callbacks_stopped = self.driver.pause().is_ok();
        }
        if self.device_dirty && !self.reopen_stream() {
            // Sortie fermée : elle sera rouverte au chargement suivant.
            return;
        }
        let Some(ao) = self.ao.clone() else { return };
        self.ao_started = false;
        ao.playing.store(false, std::sync::atomic::Ordering::Release);
        if self.callbacks_stopped {
            ao.ring.clear();
        } else {
            // Le rappel tourne peut-être encore : il jettera lui-même le contenu.
            ao.ring.request_discard();
        }
        ao.clock.reset(ao.written_frames());
        ao.set_gain_immediate(1.0);
        ao.render.update(|c| {
            c.reset = c.reset.wrapping_add(1);
            c.set_segments(&[]);
        });
        self.gains.clear();
        self.leftover.clear();
        self.shared.timeline.lock().clear();
    }

    /// Rouvre le flux du périphérique avec la même configuration et le même
    /// état partagé (tampon, horloge, rendu) : le contenu en attente dans le
    /// périphérique est jeté et ses compteurs repartent de zéro. En cas
    /// d'échec, la sortie est fermée et renvoie `false`.
    fn reopen_stream(&mut self) -> bool {
        let (Some(ao), Some(cfg)) = (self.ao.clone(), self.ao_cfg.clone()) else {
            return false;
        };
        self.driver.close();
        self.ao_started = false;
        self.callbacks_stopped = true;
        let mode = self.mode_for(&cfg, &self.prepared);
        let reopened = match self.driver.open(&cfg, mode) {
            Ok(actual) if actual == cfg => match self.driver.attach(ao) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("{e}");
                    false
                }
            },
            Ok(_) => false,
            Err(e) => {
                log::warn!("{e}");
                false
            }
        };
        if reopened {
            self.ao_mode = mode;
            self.out_info = self.driver.info();
            self.device_dirty = false;
        } else {
            self.close_output();
        }
        reopened
    }

    fn maybe_start_output(&mut self) {
        let Some(ao) = self.ao.clone() else { return };
        if self.ao_started || self.status != PlaybackStatus::Lecture {
            return;
        }
        let draining = self.ending || self.pending_reopen.is_some() || self.current.is_none();
        let enough = ao.buffered_seconds() >= PREBUFFER_SECONDS || ao.ring.available_write() < ao.frame_bytes * 64;
        if !(enough || (draining && ao.ring.available_read() > 0)) {
            return;
        }
        // Le tampon du périphérique contient-il encore la suite du morceau ? Le
        // fondu tomberait après elle, au milieu de la musique.
        let fade = self.fade_in_next_start
            && self.settings.fade_on_pause
            && ao.config.content == ContentKind::Pcm
            && !self.device_dirty;
        if fade {
            ao.set_gain_immediate(0.0);
        }
        ao.playing.store(!draining, std::sync::atomic::Ordering::Release);
        match self.driver.start() {
            Ok(()) => {
                self.callbacks_stopped = false;
                // L'horloge reste figée jusqu'au premier horodatage valide :
                // le son n'est audible qu'après la latence de démarrage.
                ao.clock_resume();
                if fade {
                    ao.set_target_gain(1.0);
                }
                self.ao_started = true;
                self.fade_in_next_start = false;
            }
            Err(e) => {
                ao.set_gain_immediate(1.0);
                self.report(&e);
                ao.disconnected.store(true, std::sync::atomic::Ordering::Release);
            }
        }
    }

    /// Reprise après déconnexion du flux (changement de périphérique, casque
    /// débranché…), équivalent d'`ao_request_reload`. La préparation Android
    /// est refaite : le mixeur bit-perfect dépend du périphérique. Si elle
    /// donne le même résultat, la lecture reprend avec le tampon en cours ;
    /// sinon le morceau est rechargé vers la nouvelle sortie.
    fn check_output_health(&mut self) {
        let Some(ao) = self.ao.clone() else { return };
        if !ao.disconnected.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        if let Some(t) = self.reconnect_at {
            if Instant::now() < t {
                return;
            }
        }
        let (Some(cfg), Some(req)) = (self.ao_cfg.clone(), self.ao_request.clone()) else { return };
        if self.ao_started {
            ao.clock_freeze();
        }
        self.driver.close();
        self.ao_started = false;
        self.callbacks_stopped = true;
        let prepared = self.prepare_for(&req, self.prepared_bits);
        let wanted = Self::wanted_config(&req, &prepared).ok();
        if prepared != self.prepared || wanted != self.ao_wanted {
            self.reconnect_elsewhere(&req, wanted, &prepared);
            return;
        }
        let mode = self.mode_for(&cfg, &prepared);
        match self.driver.open(&cfg, mode) {
            Ok(actual) if actual == cfg => {
                if self.driver.attach(ao.clone()).is_ok() {
                    self.ao_mode = mode;
                    self.out_info = self.driver.info();
                    self.device_dirty = false;
                    ao.disconnected.store(false, std::sync::atomic::Ordering::Release);
                    self.reconnect_at = None;
                    self.fade_in_next_start = true;
                    self.publish_signal();
                    if self.status == PlaybackStatus::Lecture {
                        self.maybe_start_output();
                    }
                }
            }
            Ok(_) => {
                // Configuration différente : reprise complète à la position courante.
                self.reconnect_at = None;
                if let Err(e) = self.reload_current(true) {
                    self.report(&e);
                }
            }
            Err(e) => {
                log::warn!("sortie indisponible : {e}");
                self.reconnect_at = Some(Instant::now() + Duration::from_secs(1));
            }
        }
    }

    /// Le nouveau périphérique demande une autre préparation (DAC branché ou
    /// débranché en mode bit-perfect) : le morceau est rechargé vers lui, dès
    /// qu'une sortie y répond.
    fn reconnect_elsewhere(&mut self, req: &OutputConfig, wanted: Option<OutputConfig>, prepared: &PreparedOutput) {
        let available = match wanted {
            Some(w) if req.content == ContentKind::Pcm => {
                let mode = self.mode_for(req, prepared);
                self.driver.open(&w, mode).or_else(|_| self.open_fallback(req)).map(|_| ())
            }
            // Passthrough ou DoP refusé : le chargement repasse en PCM.
            _ => Ok(()),
        };
        self.driver.close();
        match available {
            Ok(()) => {
                self.reconnect_at = None;
                if let Err(e) = self.reload_current(true) {
                    self.report(&e);
                }
            }
            Err(e) => {
                log::warn!("sortie indisponible : {e}");
                self.reconnect_at = Some(Instant::now() + Duration::from_secs(1));
            }
        }
    }

    // ------------------------------------------------------------------
    // Gestion des morceaux
    // ------------------------------------------------------------------

    fn current_uid(&self) -> Option<u64> {
        self.audible_uid.or_else(|| self.queue.current().map(|e| e.uid))
    }

    fn current_info_bits(&self) -> Option<u32> {
        self.current.as_ref().map(|p| p.info.bits)
    }

    fn set_status(&mut self, s: PlaybackStatus) {
        if self.status != s {
            self.status = s;
            self.shared.state.write().status = s;
            (self.emit)(PlayerEvent::Status(s));
        }
    }

    fn publish_queue(&mut self) {
        self.queue_version = self.queue_version.wrapping_add(1);
        let entries = Arc::new(self.queue.entries().to_vec());
        let original = self.queue.original_order().map(|o| Arc::new(o.to_vec()));
        {
            let mut st = self.shared.state.write();
            st.entries = entries;
            st.original = original;
            st.queue_version = self.queue_version;
            st.current_index = self.queue.current_index();
            st.current_uid = self.queue.current().map(|e| e.uid);
            st.shuffle = self.queue.shuffle();
            st.repeat = self.queue.repeat;
        }
        (self.emit)(PlayerEvent::QueueChanged);
    }

    /// Calcul du gain ReplayGain (portage de `compute_replaygain` de mpv).
    fn rg_gain_for(&self, entry: &QueueEntry) -> f32 {
        let mode = match self.settings.replaygain_mode {
            ReplayGainMode::Desactive => return 1.0,
            ReplayGainMode::Auto => {
                if self.queue.album_context(entry.uid) {
                    ReplayGainMode::Album
                } else {
                    ReplayGainMode::Piste
                }
            }
            m => m,
        };
        let rg = entry.item.replaygain;
        let (gain, peak) = match mode {
            ReplayGainMode::Album => (rg.album_gain.or(rg.track_gain), rg.album_peak.or(rg.track_peak)),
            _ => (rg.track_gain, rg.track_peak),
        };
        let Some(gain) = gain else {
            return crate::util::db_to_gain(self.settings.replaygain_fallback_db);
        };
        let mut g = crate::util::db_to_gain(gain + self.settings.replaygain_preamp_db);
        if self.settings.replaygain_clip_protection {
            if let Some(pk) = peak.filter(|p| *p > 0.0) {
                g = g.min(1.0 / pk);
            }
        }
        g
    }

    fn rg_gain(&self, p: &TrackPipeline) -> f32 {
        self.rg_gain_for(&p.entry)
    }

    /// Détermine la sortie voulue pour un pipeline. Pour un décodeur matériel,
    /// décode une trame d'essai afin de connaître la disposition réellement
    /// produite : tous les canaux sont demandés au décodeur Dolby, mais
    /// c'est lui qui choisit (5.1, 7.1.4… ou stéréo s'il ignore la demande).
    fn decide_for(&self, p: &mut TrackPipeline, position: f64) -> Result<(OutputConfig, PcmTarget)> {
        if let Some(fixed) = p.fixed_output() {
            let target = PcmTarget {
                rate: fixed.rate,
                layout: fixed.chmap.native_order(),
                binaural: false,
            };
            return Ok((fixed, target));
        }
        if p.decoder_kind() == DecoderKind::Materiel && p.last_frame_layout.is_none() {
            p.set_target(PcmTarget {
                rate: p.info.sample_rate.max(8_000),
                layout: p.info.channels.native_order(),
                binaural: false,
            });
            let _ = p.read();
            p.seek(position)?;
        }
        let (cfg, target) = output::decide(
            &p.info,
            p.last_frame_layout.as_ref(),
            p.last_frame_rate,
            &self.settings,
            &self.caps,
        );
        Ok((cfg, target))
    }

    fn open_pipeline(&self, entry: &QueueEntry) -> Result<TrackPipeline> {
        match TrackPipeline::open(entry.clone(), &self.settings, &self.caps) {
            Ok(p) => Ok(p),
            Err(e) => Err(CoreError::Unsupported(format!("\"{}\": {e}", entry.item.title))),
        }
    }

    fn new_passage(&mut self) -> u64 {
        self.last_passage += 1;
        self.last_passage
    }

    /// Ouvre une entrée et lance (ou prépare) sa lecture : un nouveau passage
    /// pour le compteur d'écoutes.
    fn load_entry(&mut self, entry: QueueEntry, position: f64, play: bool) -> Result<()> {
        let passage = self.new_passage();
        self.load_passage(entry, position, play, passage)
    }

    /// Ouvre une entrée à la position voulue ; si la recherche échoue, la
    /// lecture part du début plutôt que d'abandonner un morceau lisible.
    fn open_at(&self, entry: &QueueEntry, position: f64) -> Result<(TrackPipeline, f64)> {
        let mut p = self.open_pipeline(entry)?;
        if position > 0.0 {
            if let Err(e) = p.seek(position) {
                self.report(&e);
                return Ok((self.open_pipeline(entry)?, 0.0));
            }
        }
        Ok((p, position))
    }

    /// Le morceau `uid` n'a pas pu être chargé : la lecture s'arrête sur lui,
    /// prête à reprendre à `position`.
    fn stop_unloaded(&mut self, uid: u64, position: f64) {
        self.current = None;
        self.audible_uid = None;
        self.queue.set_current_uid(uid);
        self.shared.state.write().idle_position = position;
        self.publish_queue();
        self.set_status(PlaybackStatus::Arret);
    }

    /// Chargement complet d'une entrée. `passage` : celui en cours s'il
    /// s'agit de recharger le même morceau.
    fn load_passage(&mut self, entry: QueueEntry, position: f64, play: bool, passage: u64) -> Result<()> {
        self.discard_output();
        self.current = None;
        self.next = None;
        self.next_failed = None;
        self.unreadable.clear();
        self.output_failures = 0;
        self.xfade = None;
        self.xfade_blocked = None;
        self.pending_reopen = None;
        self.carry = None;
        self.ending = false;
        self.fade_in_next_start = false;
        // Une file préparée en pause ne « charge » pas : le service Android
        // prendrait le son à une autre application.
        if play {
            self.set_status(PlaybackStatus::Chargement);
        }

        let asked = (entry.uid, position);
        let mut entry = entry;
        let mut position = position;
        let mut passage = passage;
        let mut unreadable = Unreadable::default();
        loop {
            match self.open_at(&entry, position) {
                Ok((p, at)) => {
                    self.report_unreadable(unreadable, false);
                    let r = self.start_pipeline(p, at, play, passage);
                    if r.is_err() {
                        // Sortie impossible à ouvrir : pas d'attente infinie.
                        self.stop_unloaded(entry.uid, at);
                    }
                    return r;
                }
                Err(e) => {
                    unreadable.add(&e);
                    let next = (unreadable.count < MAX_UNREADABLE)
                        .then(|| self.queue.manual_next(entry.uid))
                        .flatten()
                        .filter(|n| n.uid != asked.0 && n.uid != entry.uid);
                    let Some(n) = next else {
                        // La file reste sur le morceau demandé, prête à
                        // reprendre quand le support reviendra.
                        self.report_unreadable(unreadable, true);
                        self.stop_unloaded(asked.0, asked.1);
                        return Ok(());
                    };
                    entry = n;
                    // La position demandée était celle d'un autre morceau.
                    position = 0.0;
                    passage = self.new_passage();
                }
            }
        }
    }

    /// Lance (ou prépare) un pipeline déjà placé à `position`, en rouvrant la
    /// sortie si nécessaire.
    fn start_pipeline(&mut self, mut p: TrackPipeline, position: f64, play: bool, passage: u64) -> Result<()> {
        let gain = self.rg_gain(&p);
        p.set_gain(gain);
        let (req, target) = self.decide_for(&mut p, position)?;
        // La musique est déjà interrompue : c'est le moment de changer de mode.
        let reopen = self.ao_request.as_ref() != Some(&req) || self.mode_outdated(&req);
        let (p, target) = if self.ao.is_none() || reopen {
            self.open_for(p, &req, target, position)?
        } else {
            (p, target)
        };
        self.attach_pipeline(p, target, position, play, passage)
    }

    /// Ouvre la sortie demandée par `p`. Si elle refuse un flux transmis tel
    /// quel (passthrough, DoP), le morceau est repris en décodage PCM : le
    /// pipeline renvoyé est alors un autre.
    fn open_for(
        &mut self,
        p: TrackPipeline,
        req: &OutputConfig,
        target: PcmTarget,
        position: f64,
    ) -> Result<(TrackPipeline, PcmTarget)> {
        let (p, opened) = self.open_output_with(p, req);
        let Err(e) = opened else { return Ok((p, target)) };
        if !matches!(p.decoder_kind(), DecoderKind::Passthrough | DecoderKind::Dop) {
            return Err(e);
        }
        log::warn!("{e} ; repli sur le décodage PCM");
        let mut s = self.settings.clone();
        s.passthrough = false;
        s.dsd_mode = DsdMode::Pcm;
        let mut p2 = TrackPipeline::open(p.entry.clone(), &s, &self.caps)?;
        if position > 0.0 {
            p2.seek(position)?;
        }
        p2.set_gain(p.gain());
        let (req2, target2) = self.decide_for(&mut p2, position)?;
        let (p2, reopened) = self.open_output_with(p2, &req2);
        reopened?;
        Ok((p2, target2))
    }

    /// Le pipeline courant fournit la résolution de la source à la plateforme
    /// (choix du format bit-perfect).
    fn open_output_with(&mut self, p: TrackPipeline, req: &OutputConfig) -> (TrackPipeline, Result<OutputConfig>) {
        self.current = Some(p);
        let opened = self.open_output(req);
        (self.current.take().expect("pipeline courant"), opened)
    }

    fn attach_pipeline(
        &mut self,
        mut p: TrackPipeline,
        target: PcmTarget,
        position: f64,
        play: bool,
        passage: u64,
    ) -> Result<()> {
        let cfg = self
            .ao_cfg
            .clone()
            .ok_or_else(|| CoreError::Output(crate::i18n::t("no_output_open").into()))?;
        self.binaural_wanted = target.binaural;
        if p.fixed_output().is_none() {
            p.set_target(output::target_for_output(&cfg, target.binaural));
        }
        let uid = p.entry.uid;
        let gain = p.gain();
        let start_frame = self.ao.as_ref().map(|a| a.written_frames()).unwrap_or(0);
        self.shared.timeline.lock().push_back(Segment {
            start_frame,
            uid,
            pts: position,
            passage,
        });
        self.listen.attach(passage);
        self.output_failures = 0;
        self.add_gain_segment(start_frame, uid, gain);
        self.queue.set_current_uid(uid);
        {
            let mut st = self.shared.state.write();
            st.current_uid = Some(uid);
            st.current_index = self.queue.current_index();
            st.duration = p.duration();
            st.idle_position = position;
        }
        self.audible_uid = None;
        self.current = Some(p);
        self.push_dsp();
        if play {
            self.set_status(PlaybackStatus::Lecture);
        } else {
            self.set_status(PlaybackStatus::Pause);
            // Rendre la position et le morceau visibles immédiatement.
            self.update_audible();
        }
        self.publish_signal();
        Ok(())
    }

    fn play(&mut self) -> Result<()> {
        match self.status {
            PlaybackStatus::Lecture | PlaybackStatus::Chargement => Ok(()),
            PlaybackStatus::Pause if self.current.is_some() || self.pending_reopen.is_some() || self.ao.is_some() => {
                self.set_status(PlaybackStatus::Lecture);
                Ok(())
            }
            _ => {
                let pos = if self.status == PlaybackStatus::Termine {
                    0.0
                } else {
                    self.shared.state.read().idle_position
                };
                match self.queue.current().cloned() {
                    Some(e) => self.load_entry(e, pos, true),
                    None => Ok(()),
                }
            }
        }
    }

    fn pause(&mut self) {
        if self.status == PlaybackStatus::Lecture || self.status == PlaybackStatus::Chargement {
            self.pause_output(PauseFade::IfEnabled);
            self.shared.state.write().idle_position = self.shared.position();
            self.set_status(PlaybackStatus::Pause);
        }
    }

    fn stop_all(&mut self) {
        self.pause_output(PauseFade::Off);
        self.close_output();
        self.current = None;
        self.next = None;
        self.xfade = None;
        self.pending_reopen = None;
        self.carry = None;
        self.ending = false;
        self.audible_uid = None;
        {
            let mut st = self.shared.state.write();
            st.idle_position = 0.0;
            st.signal = None;
        }
        self.last_signal = None;
        self.set_status(PlaybackStatus::Arret);
    }

    fn seek(&mut self, t: f64) -> Result<()> {
        let Some(uid) = self.current_uid() else { return Ok(()) };
        let Some(entry) = self.queue.get(uid).cloned() else { return Ok(()) };
        let play = matches!(self.status, PlaybackStatus::Lecture | PlaybackStatus::Chargement);
        if self.status == PlaybackStatus::Termine || self.status == PlaybackStatus::Arret {
            return self.load_entry(entry, t, false);
        }
        let passage = self.listen.passage();
        // Réutilise le pipeline si c'est bien le morceau audible.
        let reuse = match self.current.take() {
            Some(p) if p.entry.uid == uid => Some(p),
            other => {
                drop(other);
                match self.xfade.take() {
                    Some(x) if x.incoming.entry.uid == uid => Some(x.incoming),
                    _ => None,
                }
            }
        };
        let Some(mut p) = reuse else {
            return self.load_passage(entry, t, play, passage);
        };
        let fade_back = self.ao_started;
        self.discard_output();
        self.next = None;
        self.xfade = None;
        self.pending_reopen = None;
        self.carry = None;
        self.ending = false;
        if let Err(e) = p.seek(t) {
            // Le décodeur est dans un état inconnu : le fichier est rouvert et
            // relu depuis le début (ou sauté s'il ne s'ouvre plus).
            self.report(&e);
            return self.load_passage(entry, 0.0, play, passage);
        }
        if let Err(e) = self.start_pipeline(p, t, play, passage) {
            self.stop_unloaded(uid, t);
            return Err(e);
        }
        self.fade_in_next_start = fade_back;
        Ok(())
    }

    /// Recharge le morceau courant à la position courante (changement de
    /// réglages ou de périphérique de sortie). `reopen` : ferme d'abord la
    /// sortie, pour qu'Android la prépare de nouveau (mixeur bit-perfect,
    /// mode exclusif) même si la fréquence et les canaux ne changent pas.
    fn reload_current(&mut self, reopen: bool) -> Result<()> {
        if reopen {
            self.pause_output(PauseFade::Always);
        }
        let pos = self.shared.position();
        if reopen {
            self.close_output();
        }
        let Some(uid) = self.current_uid() else { return Ok(()) };
        let Some(entry) = self.queue.get(uid).cloned() else { return Ok(()) };
        if matches!(self.status, PlaybackStatus::Arret | PlaybackStatus::Termine) {
            return Ok(());
        }
        let play = self.status == PlaybackStatus::Lecture;
        let passage = self.listen.passage();
        self.load_passage(entry, pos, play, passage)?;
        self.fade_in_next_start = true;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Morceaux engagés
    // ------------------------------------------------------------------

    /// Morceau que la file donne après `uid`, sans les entrées déjà sautées
    /// parce qu'illisibles.
    fn expected_next(&self, uid: u64) -> Option<u64> {
        if self.sleep.as_ref().map(|s| s.end_of_track).unwrap_or(false) {
            return None;
        }
        let mut next = self.queue.auto_next(uid)?;
        for _ in 0..self.queue.len() {
            if !self.unreadable.contains(&next.uid) {
                return Some(next.uid);
            }
            next = self.queue.manual_next(next.uid).filter(|n| n.uid != uid)?;
        }
        None
    }

    /// À appeler après toute modification de ce qui suit le morceau audible
    /// (file, aléatoire, répétition, minuterie). Le moteur a quelques
    /// secondes d'avance : la suite peut être déjà décodée dans le tampon, en
    /// fondu, ou en attente de réouverture. Si elle n'est plus la bonne, elle
    /// est jetée.
    fn recheck_engaged(&mut self) -> Result<()> {
        // Le morceau préchargé n'est peut-être plus le suivant.
        self.next = None;
        if !matches!(self.status, PlaybackStatus::Lecture | PlaybackStatus::Pause) {
            return Ok(());
        }
        let Some(mut last) = self.audible_uid else { return Ok(()) };
        // La chronologie commence par le morceau audible (`update_audible`).
        let buffered: Vec<u64> = self.shared.timeline.lock().iter().skip(1).map(|s| s.uid).collect();
        for uid in buffered {
            if self.expected_next(last) != Some(uid) {
                return self.replay_audible();
            }
            last = uid;
        }
        // Le reste n'est pas encore dans le tampon : il change sans coupure.
        let expected = self.expected_next(last);
        if let Some((p, _, _)) = self.pending_reopen.as_ref() {
            if expected != Some(p.entry.uid) {
                self.pending_reopen = None;
                return self.advance_after(last);
            }
        } else if self.ending && expected.is_some() {
            self.ending = false;
            return self.advance_after(last);
        }
        Ok(())
    }

    /// Jette ce qui suit le morceau audible dans le tampon et reprend ce
    /// morceau là où son rendu s'est arrêté : un creux de quelques
    /// centièmes de seconde, le temps du fondu et de la réouverture du fichier.
    fn replay_audible(&mut self) -> Result<()> {
        let play = self.status == PlaybackStatus::Lecture;
        self.pause_output(PauseFade::Always);
        let rendered = (!self.device_dirty).then(|| self.shared.rendered_position()).flatten();
        let pos = rendered.unwrap_or_else(|| self.shared.position());
        self.seek(pos)?;
        self.fade_in_next_start = play;
        Ok(())
    }

    fn apply_settings(&mut self, s: AudioSettings) -> Result<()> {
        let old = std::mem::replace(&mut self.settings, s);
        self.shared.state.write().latency_compensation = self.settings.latency_compensation_seconds();
        let n = &self.settings;
        let output_changed = old.spatial_audio != n.spatial_audio
            || old.headphone_virtualizer != n.headphone_virtualizer
            || old.prefer_hw_dolby != n.prefer_hw_dolby
            || old.passthrough != n.passthrough
            || old.dsd_mode != n.dsd_mode
            || old.max_sample_rate != n.max_sample_rate
            || old.fixed_sample_rate != n.fixed_sample_rate
            || old.exclusive_mode != n.exclusive_mode
            || old.bit_perfect_usb != n.bit_perfect_usb;
        let rg_changed = old.replaygain_mode != n.replaygain_mode
            || old.replaygain_preamp_db != n.replaygain_preamp_db
            || old.replaygain_clip_protection != n.replaygain_clip_protection
            || old.replaygain_fallback_db != n.replaygain_fallback_db;
        if output_changed {
            // Ces deux réglages ne changent ni la fréquence ni les canaux :
            // la sortie serait conservée telle quelle.
            let reopen = old.exclusive_mode != n.exclusive_mode || old.bit_perfect_usb != n.bit_perfect_usb;
            self.reload_current(reopen)?;
        } else {
            if rg_changed {
                self.refresh_gains();
            }
            // Écran rallumé et réglage du son en cours : le grand tampon du mode
            // économe le ferait entendre en retard.
            if self.ao_mode == OpenMode::PowerSaving && self.screen_on {
                self.reload_current(true)?;
            }
            // Égaliseur, crossfeed, limiteur : transmis au rendu temps réel,
            // entendus après la seule latence du périphérique.
            self.push_dsp();
        }
        if old.crossfade_ms != self.settings.crossfade_ms {
            self.xfade_blocked = None;
        }
        self.publish_signal();
        Ok(())
    }

    /// Recalcule le ReplayGain de tous les segments présents dans le tampon.
    fn refresh_gains(&mut self) {
        let mut gains = std::mem::take(&mut self.gains);
        for g in gains.iter_mut() {
            if let Some(e) = self.queue.get(g.uid).cloned() {
                g.gain = self.rg_gain_for(&e);
            }
        }
        self.gains = gains;
        let updates: Vec<(u64, f32)> = self.gains.iter().map(|g| (g.uid, g.gain)).collect();
        for (uid, gain) in updates {
            for p in [self.current.as_mut(), self.xfade.as_mut().map(|x| &mut x.incoming), self.next.as_mut()]
                .into_iter()
                .flatten()
            {
                if p.entry.uid == uid {
                    p.set_gain(gain);
                }
            }
        }
        self.push_gains();
        self.push_dsp();
    }

    fn skip_after_error(&mut self) {
        let finished = self.current.take();
        self.xfade = None;
        self.carry = None;
        if let Some(p) = finished {
            self.remember_decoded(&p);
            if let Err(e) = self.advance_after(p.entry.uid) {
                self.report(&e);
            }
        }
    }

    // ------------------------------------------------------------------
    // Production et enchaînements
    // ------------------------------------------------------------------

    fn fill(&mut self) -> Result<()> {
        let Some(ao) = self.ao.clone() else { return Ok(()) };
        let fb = ao.frame_bytes;
        let min_free = ((ao.rate() * 0.05) as usize).max(256) * fb;
        for _ in 0..48 {
            if !self.leftover.is_empty() {
                let n = ao.ring.write(&self.leftover);
                self.leftover.drain(..n);
                if !self.leftover.is_empty() {
                    break;
                }
            }
            if ao.ring.available_write() < min_free || self.pending_reopen.is_some() || self.ending {
                break;
            }
            match self.produce()? {
                Produced::Bytes(bytes) => {
                    let n = ao.ring.write(&bytes);
                    if n < bytes.len() {
                        self.leftover.extend_from_slice(&bytes[n..]);
                    }
                }
                Produced::Nothing => {}
                Produced::Stop => break,
            }
        }
        // La vidange de fin de file ou avant réouverture n'est pas une
        // sous-alimentation (elle peut être annulée par un ajout à la file).
        let draining = self.ending || self.pending_reopen.is_some();
        if draining || self.ao_started {
            ao.playing.store(!draining, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }

    fn produce(&mut self) -> Result<Produced> {
        if let Some(block) = self.carry.take() {
            return Ok(Produced::Bytes(self.post_process(block)));
        }
        if self.xfade.is_some() {
            return self.produce_crossfade();
        }
        if self.current.is_none() {
            return Ok(Produced::Stop);
        }
        if self.crossfade_due() && self.begin_crossfade()? {
            return Ok(Produced::Nothing);
        }
        self.maybe_prefetch();
        let out = match self.current.as_mut() {
            Some(cur) => cur.read(),
            None => return Ok(Produced::Stop),
        };
        if let Some(cur) = self.current.as_mut() {
            if cur.decoder_changed {
                cur.decoder_changed = false;
                self.publish_signal();
            }
        }
        match out {
            Ok(Some(PipeOut::Pcm(block))) => Ok(Produced::Bytes(self.post_process(block))),
            Ok(Some(PipeOut::Raw { data, .. })) => Ok(Produced::Bytes(self.adapt_raw(data))),
            Ok(None) => {
                let finished = self.current.take().expect("pipeline courant");
                self.remember_decoded(&finished);
                self.advance_after(finished.entry.uid)?;
                Ok(Produced::Nothing)
            }
            Err(e) => Err(e),
        }
    }

    /// Mise en forme pour le tampon (flottant, ordre des canaux de la
    /// sortie) ; les traitements sont faits par le rendu temps réel.
    fn post_process(&mut self, block: PcmBlock) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(w) = self.writer.as_mut() {
            w.convert(&block, &mut out);
        }
        out
    }

    /// Données déjà au format du périphérique (passthrough, DoP).
    fn adapt_raw(&self, data: Vec<u8>) -> Vec<u8> {
        if !self.repack_i24 {
            return data;
        }
        // Mots DoP 32 bits (octet de poids faible nul) → 24 bits.
        let mut out = Vec::with_capacity(data.len() / 4 * 3);
        for w in data.chunks_exact(4) {
            out.extend_from_slice(&w[1..4]);
        }
        out
    }

    fn clip_possible(&self) -> bool {
        let eq_boost = self.settings.eq_enabled
            && (self.settings.eq_preamp_db > 0.0 || self.settings.eq_bands.iter().any(|b| b.gain_db > 0.0));
        eq_boost
            || self.binaural_wanted
            || self.xfade.is_some()
            || self.gains.iter().any(|g| g.gain > 1.0)
    }

    fn maybe_prefetch(&mut self) {
        if self.next.is_some() {
            return;
        }
        if self.sleep.as_ref().map(|s| s.end_of_track).unwrap_or(false) {
            return;
        }
        let Some(cur) = self.current.as_ref() else { return };
        let near_end = cur.remaining().map(|r| r <= PREFETCH_SECONDS).unwrap_or(false);
        if !near_end {
            return;
        }
        let Some(entry) = self.queue.auto_next(cur.entry.uid) else { return };
        if entry.uid == cur.entry.uid || self.next_failed == Some(entry.uid) {
            return;
        }
        match self.open_pipeline(&entry) {
            Ok(p) => self.next = Some(p),
            Err(e) => {
                log::warn!("préchargement impossible : {e}");
                self.next_failed = Some(entry.uid);
            }
        }
    }

    /// Passe au morceau suivant après la fin (ou l'échec) de `uid`.
    fn advance_after(&mut self, uid: u64) -> Result<()> {
        if self.sleep.as_ref().map(|s| s.end_of_track).unwrap_or(false) {
            self.ending = true;
            return Ok(());
        }
        let mut candidate = self.queue.auto_next(uid);
        let mut unreadable = Unreadable::default();
        loop {
            let Some(entry) = candidate.clone() else {
                self.report_unreadable(unreadable, false);
                self.ending = true;
                return Ok(());
            };
            let pre = self.next.take();
            let opened = match pre {
                Some(p) if p.entry.uid == entry.uid && entry.uid != uid => Ok(p),
                _ => self.open_pipeline(&entry),
            };
            let chained = match opened {
                Ok(p) => self.chain(p),
                Err(e) => Err(e),
            };
            match chained {
                Ok(()) => {
                    self.report_unreadable(unreadable, false);
                    self.unreadable.remove(&entry.uid);
                    return Ok(());
                }
                Err(e) => {
                    unreadable.add(&e);
                    self.unreadable.insert(entry.uid);
                    if unreadable.count >= MAX_UNREADABLE.min(self.queue.len()) {
                        self.report_unreadable(unreadable, true);
                        self.ending = true;
                        return Ok(());
                    }
                    candidate = self.queue.manual_next(entry.uid).filter(|n| n.uid != uid);
                }
            }
        }
    }

    /// Enchaîne `p` après le morceau courant : sans blanc si la sortie peut
    /// être conservée, sinon après vidange puis réouverture (changement de
    /// fréquence ou de format : la fréquence native de chaque morceau prime
    /// sur la continuité).
    fn chain(&mut self, mut p: TrackPipeline) -> Result<()> {
        let gain = self.rg_gain(&p);
        p.set_gain(gain);
        let (req, target) = self.decide_for(&mut p, 0.0)?;
        let same = self.ao.is_some() && self.ao_request.as_ref() == Some(&req) && req.content == ContentKind::Pcm;
        // Écran éteint ou rallumé depuis : la sortie change de mode entre deux
        // morceaux, mais jamais au milieu d'un album enchaîné.
        let previous = self.shared.timeline.lock().back().map(|s| s.uid);
        let in_album = previous
            .and_then(|u| self.queue.get(u))
            .is_some_and(|e| Queue::consecutive_album(&e.item, &p.entry.item));
        if same && (in_album || !self.mode_outdated(&req)) {
            let cfg = self.ao_cfg.clone().expect("sortie ouverte");
            p.set_target(output::target_for_output(&cfg, target.binaural));
            self.binaural_wanted = target.binaural;
            let ao = self.ao.clone().expect("sortie ouverte");
            if !self.settings.gapless {
                let silence = (cfg.rate as f64 * 0.5) as usize * ao.frame_bytes;
                self.leftover.extend(std::iter::repeat(0u8).take(silence));
            }
            let start_frame = ao.written_frames() + (self.leftover.len() / ao.frame_bytes) as u64;
            let passage = self.new_passage();
            self.shared.timeline.lock().push_back(Segment {
                start_frame,
                uid: p.entry.uid,
                pts: 0.0,
                passage,
            });
            self.add_gain_segment(start_frame, p.entry.uid, gain);
            self.current = Some(p);
        } else {
            self.pending_reopen = Some((p, req, target));
        }
        Ok(())
    }

    /// Durée du fondu pour l'enchaînement `cur` → `next` : au plus la moitié
    /// de chacun des deux morceaux (morceaux très courts).
    fn crossfade_length(&self, cur: &TrackPipeline, next: &QueueEntry) -> f64 {
        let xf = self.settings.crossfade_ms as f64 / 1000.0;
        let cur_d = cur.duration();
        let next_d = next.item.duration_ms as f64 / 1000.0;
        let mut l = xf;
        if cur_d > 0.0 {
            l = l.min(cur_d * 0.5);
        }
        if next_d > 0.0 {
            l = l.min(next_d * 0.5);
        }
        l
    }

    fn crossfade_due(&self) -> bool {
        if self.settings.crossfade_ms == 0 || self.xfade.is_some() {
            return false;
        }
        if self.sleep.as_ref().map(|s| s.end_of_track).unwrap_or(false) {
            return false;
        }
        let Some(cur) = self.current.as_ref() else { return false };
        if cur.fixed_output().is_some() || self.xfade_blocked == Some(cur.entry.uid) {
            return false;
        }
        let Some(rem) = cur.remaining() else { return false };
        let Some(next) = self.queue.auto_next(cur.entry.uid) else { return false };
        if next.uid == cur.entry.uid || self.next_failed == Some(next.uid) {
            // Répéter un morceau : enchaînement sans blanc, pas de fondu.
            // Suivant illisible : rien à fondre, il sera sauté.
            return false;
        }
        let xf = self.crossfade_length(cur, &next);
        if xf < XFADE_MIN_SECONDS || rem > xf || rem <= 0.05 {
            return false;
        }
        !(self.settings.crossfade_skip_albums && Queue::consecutive_album(&cur.entry.item, &next.item))
    }

    /// Démarre un fondu enchaîné ; renvoie `false` s'il est impossible.
    fn begin_crossfade(&mut self) -> Result<bool> {
        let (cur_uid, rem, rg_a) = match self.current.as_ref() {
            Some(c) => (c.entry.uid, c.remaining().unwrap_or(0.0), c.gain()),
            None => return Ok(false),
        };
        let Some(entry) = self.queue.auto_next(cur_uid) else { return Ok(false) };
        let pre = self.next.take();
        let mut p = match pre {
            Some(p) if p.entry.uid == entry.uid => p,
            _ => match self.open_pipeline(&entry) {
                Ok(p) => p,
                Err(e) => {
                    log::warn!("fondu impossible : {e}");
                    self.xfade_blocked = Some(cur_uid);
                    return Ok(false);
                }
            },
        };
        if p.fixed_output().is_some() {
            self.next = Some(p);
            self.xfade_blocked = Some(cur_uid);
            return Ok(false);
        }
        let (Some(cfg), Some(ao)) = (self.ao_cfg.clone(), self.ao.clone()) else {
            self.next = Some(p);
            return Ok(false);
        };
        let gain = self.rg_gain(&p);
        p.set_gain(gain);
        // Le morceau entrant est converti vers la sortie en cours (le fondu
        // mélange les deux signaux) ; l'inspecteur le signale.
        p.set_target(output::target_for_output(&cfg, self.binaural_wanted));
        let start_frame = ao.written_frames() + (self.leftover.len() / ao.frame_bytes) as u64;
        let passage = self.new_passage();
        self.shared.timeline.lock().push_back(Segment {
            start_frame,
            uid: p.entry.uid,
            pts: 0.0,
            passage,
        });
        let length = self
            .current
            .as_ref()
            .map(|c| self.crossfade_length(c, &entry))
            .unwrap_or(rem)
            .min(rem);
        let total = ((length * cfg.rate as f64) as usize).max(1);
        self.xfade = Some(Crossfade {
            incoming: p,
            total,
            done: 0,
            channels: cfg.channels(),
            rate: cfg.rate,
            rel_a: if gain > 1e-6 { rg_a / gain } else { 1.0 },
            a: VecDeque::new(),
            b: VecDeque::new(),
            a_eof: false,
            b_eof: false,
        });
        self.add_gain_segment(start_frame, entry.uid, gain);
        self.push_dsp();
        Ok(true)
    }

    fn produce_crossfade(&mut self) -> Result<Produced> {
        let want = XFADE_CHUNK;
        let (block, finished) = {
            let Some(xf) = self.xfade.as_mut() else { return Ok(Produced::Nothing) };
            let ch = xf.channels.max(1);
            while !xf.a_eof && xf.a.len() < want * ch {
                match self.current.as_mut().map(|c| c.read()) {
                    Some(Ok(Some(PipeOut::Pcm(b)))) if b.channels == ch => xf.a.extend(b.data),
                    Some(Ok(Some(_))) => {}
                    _ => xf.a_eof = true,
                }
            }
            while !xf.b_eof && xf.b.len() < want * ch {
                match xf.incoming.read() {
                    Ok(Some(PipeOut::Pcm(b))) if b.channels == ch => xf.b.extend(b.data),
                    Ok(Some(_)) => {}
                    Ok(None) => xf.b_eof = true,
                    Err(e) => {
                        log::warn!("fondu : {e}");
                        xf.b_eof = true;
                    }
                }
            }
            let a_frames = (xf.a.len() / ch).min(want);
            let b_frames = (xf.b.len() / ch).min(want);
            // Un morceau terminé est complété par du silence : l'autre
            // continue jusqu'au bout du fondu.
            let n = match (xf.a_eof, xf.b_eof) {
                (false, false) => a_frames.min(b_frames),
                _ => a_frames.max(b_frames),
            };
            let mut block = PcmBlock {
                data: Vec::with_capacity(n * ch),
                channels: ch,
                rate: xf.rate,
            };
            for i in 0..n {
                let t = ((xf.done + i) as f32 / xf.total as f32).clamp(0.0, 1.0);
                let ga = (t * FRAC_PI_2).cos() * xf.rel_a;
                let gb = (t * FRAC_PI_2).sin();
                for _ in 0..ch {
                    let a = xf.a.pop_front().unwrap_or(0.0);
                    let b = xf.b.pop_front().unwrap_or(0.0);
                    block.data.push(a * ga + b * gb);
                }
            }
            xf.done += n;
            let finished = xf.done >= xf.total || (xf.a_eof && xf.a.is_empty()) || n == 0;
            (block, finished)
        };
        if finished {
            if let Some(xf) = self.xfade.take() {
                let mut incoming = xf.incoming;
                if let Some(outgoing) = self.current.take() {
                    self.remember_decoded(&outgoing);
                }
                if !xf.b.is_empty() {
                    self.carry = Some(PcmBlock {
                        data: xf.b.into_iter().collect(),
                        channels: xf.channels,
                        rate: xf.rate,
                    });
                }
                if xf.b_eof && self.carry.is_none() && incoming.is_eof() {
                    // Morceau entrant plus court que le fondu.
                    let uid = incoming.entry.uid;
                    self.remember_decoded(&incoming);
                    self.advance_after(uid)?;
                } else {
                    incoming.decoder_changed = false;
                    self.current = Some(incoming);
                }
            }
            self.push_dsp();
        }
        if block.frames() == 0 {
            return Ok(Produced::Nothing);
        }
        Ok(Produced::Bytes(self.post_process(block)))
    }

    /// Réouverture différée (format différent) et fin de file.
    fn check_transitions(&mut self) -> Result<()> {
        let drained = match self.ao.as_ref() {
            Some(ao) => self.leftover.is_empty() && ao.drained(),
            None => true,
        };
        if !drained {
            return Ok(());
        }
        if let Some((p, req, target)) = self.pending_reopen.take() {
            let play = self.status == PlaybackStatus::Lecture;
            let uid = p.entry.uid;
            self.pause_output(PauseFade::Off);
            let passage = self.new_passage();
            let started = self.open_for(p, &req, target, 0.0).and_then(|(p, target)| {
                self.fade_in_next_start = false;
                self.attach_pipeline(p, target, 0.0, play, passage)
            });
            let Err(e) = started else { return Ok(()) };
            // Pas de sortie pour ce morceau : le suivant convient peut-être,
            // mais une sortie absente ne doit pas faire défiler la file.
            self.output_failures += 1;
            if self.output_failures < MAX_OUTPUT_FAILURES {
                self.report(&e);
                return self.advance_after(uid);
            }
            self.stop_unloaded(uid, 0.0);
            return Err(e);
        }
        if self.ending && self.status == PlaybackStatus::Lecture {
            self.ending = false;
            self.pause_output(PauseFade::Off);
            let sleep_eot = self.sleep.as_ref().map(|s| s.end_of_track).unwrap_or(false);
            let dur = self.shared.state.read().duration;
            self.shared.state.write().idle_position = dur;
            if sleep_eot {
                self.cancel_sleep();
                let next = self.current_uid().and_then(|u| self.queue.auto_next(u));
                match next {
                    Some(e) => self.load_entry(e, 0.0, false)?,
                    None => self.set_status(PlaybackStatus::Pause),
                }
            } else {
                self.set_status(PlaybackStatus::Termine);
            }
        }
        Ok(())
    }

    /// Sécurité : « en lecture » sans morceau chargé ni fin en cours, la
    /// lecture resterait muette. On passe au suivant, ou on s'arrête.
    fn check_loaded(&mut self) -> Result<()> {
        let loaded = self.current.is_some() || self.xfade.is_some() || self.pending_reopen.is_some() || self.ending;
        if self.status != PlaybackStatus::Lecture || loaded {
            return Ok(());
        }
        let last = self.shared.timeline.lock().back().map(|s| s.uid);
        match last.or_else(|| self.current_uid()) {
            Some(uid) => {
                log::warn!("en lecture sans morceau chargé : passage au suivant");
                self.advance_after(uid)
            }
            None => {
                self.stop_all();
                Ok(())
            }
        }
    }

    fn update_audible(&mut self) {
        let (Some(ao), Some(played)) = (self.ao.clone(), self.shared.played_frames()) else { return };
        let known = self.shared.state.read().duration;
        let (queue, audible) = (&self.queue, self.audible_uid);
        let duration_of = |uid: u64| match queue.get(uid) {
            Some(e) if e.item.duration_ms > 0 => e.item.duration_ms as f64 / 1000.0,
            _ if audible == Some(uid) => known,
            _ => 0.0,
        };
        let (uid, listened) = {
            let mut tl = self.shared.timeline.lock();
            let listened = self.listen.advance(&tl, played, ao.rate(), duration_of);
            // Élague la chronologie (y compris en « répéter un », où le même
            // morceau s'enchaîne avec lui-même).
            while tl.len() > 1 && (tl[1].start_frame as f64) <= played {
                tl.pop_front();
            }
            let Some(front) = tl.front() else { return };
            (front.uid, listened)
        };
        for e in listened.iter().filter_map(|u| self.queue.get(*u)) {
            (self.emit)(PlayerEvent::TrackListened {
                track_id: e.item.track_id,
            });
        }
        if Some(uid) == self.audible_uid {
            return;
        }
        self.audible_uid = Some(uid);
        self.queue.set_current_uid(uid);
        let duration = [self.current.as_ref(), self.xfade.as_ref().map(|x| &x.incoming)]
            .into_iter()
            .flatten()
            .find(|p| p.entry.uid == uid)
            .map(|p| p.duration())
            .or_else(|| {
                self.queue
                    .get(uid)
                    .map(|e| e.item.duration_ms as f64 / 1000.0)
            })
            .unwrap_or(0.0);
        {
            let mut st = self.shared.state.write();
            st.current_uid = Some(uid);
            st.current_index = self.queue.current_index();
            st.duration = duration;
        }
        (self.emit)(PlayerEvent::TrackChanged { uid: Some(uid) });
        self.push_gains();
        self.publish_signal();
    }

    // ------------------------------------------------------------------
    // Minuterie de veille
    // ------------------------------------------------------------------

    fn cancel_sleep(&mut self) {
        self.sleep = None;
        self.sleep_fade = 1.0;
        self.push_master_gain();
        {
            let mut st = self.shared.state.write();
            st.sleep_deadline_ms = None;
            st.sleep_end_of_track = false;
        }
        (self.emit)(PlayerEvent::SleepTimer { remaining_ms: None });
    }

    fn check_sleep(&mut self) {
        let Some(deadline) = self.sleep.as_ref().and_then(|s| s.deadline_ns) else {
            return;
        };
        let remaining = (deadline - monotonic_ns()) as f64 / 1e9;
        if remaining <= 0.0 {
            self.pause();
            self.cancel_sleep();
        } else if remaining < SLEEP_FADE_SECONDS {
            let f = (remaining / SLEEP_FADE_SECONDS) as f32;
            if (f - self.sleep_fade).abs() > 0.002 {
                self.sleep_fade = f;
                self.push_master_gain();
            }
        }
    }

    // ------------------------------------------------------------------
    // Trajet du signal
    // ------------------------------------------------------------------

    fn check_underruns(&mut self) {
        if let Some(ao) = self.ao.as_ref() {
            let u = ao.underruns.load(std::sync::atomic::Ordering::Relaxed);
            if u != self.last_underruns && self.status == PlaybackStatus::Lecture {
                self.last_underruns = u;
                // Le périphérique a manqué de données : tampon un peu plus grand.
                if self.driver.grow_buffer() {
                    self.out_info = self.driver.info();
                    if let Some(ao) = self.ao.as_ref() {
                        ao.set_info(self.out_info.clone());
                    }
                }
                self.publish_signal();
            }
        }
    }

    fn publish_signal(&mut self) {
        let sp = self.build_signal();
        if sp != self.last_signal {
            self.shared.state.write().signal = sp.clone();
            self.last_signal = sp.clone();
            if let Some(s) = sp {
                (self.emit)(PlayerEvent::SignalPath(s));
            }
        }
    }

    /// Retient un morceau dont le décodage se termine, et oublie ceux qui ne
    /// sont plus dans le tampon.
    fn remember_decoded(&mut self, p: &TrackPipeline) {
        let d = Decoded::of(p);
        let tl = self.shared.timeline.lock();
        self.decoded.retain(|x| x.uid != d.uid && tl.iter().any(|s| s.uid == x.uid));
        drop(tl);
        self.decoded.push(d);
    }

    /// Le morceau entendu : encore en décodage, ou terminé mais pas encore
    /// joué jusqu'au bout. À défaut (rien d'audible encore), celui qui commence.
    fn audible_source(&self) -> Option<Decoded> {
        let live = [self.current.as_ref(), self.xfade.as_ref().map(|x| &x.incoming)];
        if let Some(uid) = self.audible_uid {
            if let Some(p) = live.into_iter().flatten().find(|p| p.entry.uid == uid) {
                return Some(Decoded::of(p));
            }
            if let Some(d) = self.decoded.iter().find(|d| d.uid == uid) {
                // Le ReplayGain a pu changer depuis : son gain est celui du rendu.
                let gain = self.gains.iter().find(|g| g.uid == uid).map_or(d.gain, |g| g.gain);
                return Some(Decoded { gain, ..d.clone() });
            }
        }
        self.current.as_ref().map(Decoded::of)
    }

    fn build_signal(&self) -> Option<SignalPath> {
        let cfg = self.ao_cfg.as_ref()?;
        let p = self.audible_source()?;
        let info = &p.info;
        let tier = quality::tier(info.lossless, info.bits, info.sample_rate, info.is_dsd);

        let mut details = Vec::new();
        if info.is_dsd {
            details.push(format!("{} MHz", crate::i18n::dec(format!("{:.4}", info.dsd_byte_rate as f64 * 8.0 / 1e6))));
        } else {
            if info.bits > 0 {
                details.push(crate::i18n::tf("bits", &[&info.bits]));
            }
            if info.sample_rate > 0 {
                details.push(khz(info.sample_rate));
            }
        }
        details.push(info.channels.describe());
        if info.bitrate > 0 {
            details.push(format!("{} kb/s", info.bitrate / 1000));
        }

        let src_layout = &p.layout;
        let src_rate = p.rate;
        let kind = p.kind;
        let pcm = cfg.content == ContentKind::Pcm && kind != DecoderKind::Dop;
        let info_out = &self.out_info;

        // Où le signal traverse-t-il un mixeur ou un convertisseur ?
        let direct = self.prepared.bit_perfect || info_out.exclusive || cfg.content == ContentKind::Passthrough;
        let hw_rate = info_out.hw_rate;
        let app_resampled = pcm && src_rate > 0 && src_rate != cfg.rate;
        let android_resamples = cfg.content != ContentKind::Passthrough && hw_rate > 0 && hw_rate != cfg.rate;
        let hw_format_exact = match info_out.hw_format {
            Some(f) => f == cfg.format || (f.is_integer() && cfg.format.is_integer() && f.bits() >= cfg.format.bits()),
            None => self.prepared.bit_perfect,
        };

        // Chaque fait n'apparaît qu'une fois, dans le bloc où il se situe :
        // « Traitement » ne liste que ce qui modifie les échantillons ; le
        // rééchantillonnage a son propre bloc ; le mixeur partagé d'Android
        // figure dans le mode de sortie.
        let mut processing = Vec::new();
        let mut altering = false;
        if info.is_dsd && kind != DecoderKind::Dop {
            let mut step = crate::i18n::tf("sp_dsd_to_pcm", &[&khz(src_rate)]);
            if self.settings.dsd_mode == DsdMode::Dop {
                step.push_str(&format!(" ({})", crate::i18n::t("sp_dsd_native_unavailable")));
            }
            processing.push(step);
            altering = true;
        }
        if pcm {
            let g = p.gain;
            if (g - 1.0).abs() > 1e-4 {
                processing.push(format!("ReplayGain {}", rg_db(gain_to_db(g))));
                altering = true;
            }
            if app_resampled {
                // Détaillé dans le bloc « Rééchantillonnage ».
                altering = true;
            }
            let binaural = p.binaural && src_layout.num() > 2;
            if binaural {
                processing.push(crate::i18n::tf("sp_binaural", &[&src_layout.describe()]));
                altering = true;
            } else if src_layout.num() > cfg.channels() {
                processing.push(crate::i18n::tf("sp_downmix", &[&src_layout.describe(), &cfg.chmap.describe()]));
                altering = true;
            } else if src_layout.num() < cfg.channels() && src_layout.num() > 1 {
                processing.push(crate::i18n::tf("sp_upmix", &[&src_layout.describe(), &cfg.chmap.describe()]));
                altering = true;
            }
            // Une source mono copiée sur deux voies n'est pas modifiée : la
            // source et la sortie indiquent déjà les dispositions.
            let eq_effectif = self.settings.eq_enabled
                && (self.settings.eq_preamp_db.abs() >= 0.01 || self.settings.eq_bands.iter().any(|b| b.gain_db.abs() >= 0.01));
            if eq_effectif {
                processing.push(crate::i18n::tf("sp_eq", &[&crate::audio::filter::eq::preset_label(&self.settings.eq_preset)]));
                altering = true;
            }
            if self.settings.crossfeed != CrossfeedLevel::Desactive && cfg.channels() == 2 {
                let lvl = match self.settings.crossfeed {
                    CrossfeedLevel::Leger => crate::i18n::t("crossfeed_light"),
                    CrossfeedLevel::Moyen => crate::i18n::t("crossfeed_medium"),
                    _ => crate::i18n::t("crossfeed_strong"),
                };
                processing.push(crate::i18n::tf("sp_crossfeed", &[&lvl]));
                altering = true;
            }
            if self.volume_level < 0.999 {
                processing.push(crate::i18n::tf("sp_volume", &[&((self.volume_level * 100.0).round() as i32)]));
                altering = true;
            }
            if self.duck {
                processing.push(crate::i18n::t("sp_ducking").into());
                altering = true;
            }
            if self.settings.limiter && self.clip_possible() {
                processing.push(crate::i18n::t("sp_limiter").into());
            }
            if self.settings.crossfade_ms > 0 {
                processing.push(crate::i18n::tf(
                    "sp_crossfade",
                    &[&crate::i18n::dec(format!("{:.1}", self.settings.crossfade_ms as f64 / 1000.0))],
                ));
            }
            // La chaîne travaille en flottant 32 bits : une source flottante y
            // passe telle quelle, des entiers de 32 bits perdent les 8 derniers,
            // même vers une sortie 32 bits.
            let float_source = info.codec.starts_with("pcm_f32") && matches!(cfg.format, OutFormat::F32 | OutFormat::I32);
            let carried = cfg.format.exact_bits().min(CHAIN_BITS);
            if info.lossless && info.bits > carried && !float_source {
                processing.push(crate::i18n::tf(
                    "sp_reduced_precision",
                    &[&info.bits, &carried, &cfg.format.label()],
                ));
                altering = true;
            }
        }
        // Audio spatial d'Android : le spatialiseur du système transforme le
        // signal (virtualisation), seulement si la sortie actuelle l'accepte
        // pour cette disposition de canaux.
        let spatialized = cfg.spatialize
            && cfg.content == ContentKind::Pcm
            && self.caps.spatializer_available
            && self.caps.spatializer_enabled
            && if cfg.channels() > 2 {
                self.caps.spatializer_multichannel
            } else {
                self.caps.spatializer_stereo
            };
        if spatialized {
            processing.push(crate::i18n::tf("sp_spatial", &[&cfg.chmap.describe()]));
            altering = true;
        }
        // Multicanal confié à Android sans spatialisation : son mixeur le
        // mélange au nombre de voies du périphérique (lu sur le flux à partir
        // d'Android 14, sinon déduit de la sortie).
        let device_channels = if info_out.hw_channels > 0 {
            info_out.hw_channels as usize
        } else {
            self.caps.max_channels.max(2) as usize
        };
        if pcm && !spatialized && cfg.channels() > device_channels {
            processing.push(crate::i18n::tf(
                "sp_android_downmix",
                &[&cfg.chmap.describe(), &ChMap::from_channels(device_channels).describe()],
            ));
            altering = true;
        }

        // En Bluetooth, le codec (LDAC, aptX, AAC…) convertit encore le
        // signal après Android, à une fréquence qu'Android ne communique pas
        // aux applications : « de bout en bout » serait inexact.
        let bluetooth = self.caps.output_kind == OutputKind::Bluetooth;
        let resampling = if app_resampled && android_resamples {
            crate::i18n::tf(
                "rs_app_then_android",
                &[&khz(src_rate), &khz(cfg.rate), &khz(cfg.rate), &khz(hw_rate)],
            )
        } else if app_resampled {
            crate::i18n::tf("rs_app", &[&khz(src_rate), &khz(cfg.rate)])
        } else if android_resamples {
            crate::i18n::tf("rs_android", &[&khz(cfg.rate), &khz(hw_rate)])
        } else if cfg.content == ContentKind::Passthrough {
            crate::i18n::t("rs_passthrough").into()
        } else if hw_rate == 0 && !direct {
            crate::i18n::t("rs_maybe_android").into()
        } else if bluetooth {
            crate::i18n::tf("rs_none_bluetooth", &[&khz(cfg.rate)])
        } else {
            crate::i18n::tf("rs_none", &[&khz(cfg.rate)])
        };

        // Le DSD converti en PCM est déjà compté comme traitement (`altering`).
        let lossless_source = info.lossless || info.is_dsd;
        let quality = match kind {
            DecoderKind::Passthrough => SignalQuality::Bitstream,
            DecoderKind::Dop if self.prepared.bit_perfect && !android_resamples => SignalQuality::BitPerfect,
            DecoderKind::Dop => SignalQuality::Transparent,
            _ if altering => SignalQuality::Traite,
            _ if lossless_source && direct && !android_resamples && hw_format_exact && hw_rate > 0 => {
                SignalQuality::BitPerfect
            }
            _ if lossless_source && self.prepared.bit_perfect && !android_resamples => SignalQuality::BitPerfect,
            _ => SignalQuality::Transparent,
        };

        let output_mode = if cfg.content == ContentKind::Passthrough {
            crate::i18n::t("om_bitstream").to_string()
        } else if self.prepared.bit_perfect {
            crate::i18n::t("om_usb_bitperfect").to_string()
        } else if info_out.power_saving {
            crate::i18n::t("om_power_saving").to_string()
        } else if info_out.exclusive {
            crate::i18n::t("om_exclusive").to_string()
        } else {
            crate::i18n::t("om_shared").to_string()
        };
        Some(SignalPath {
            source_format: info.codec_label(),
            source_details: details.join(" · "),
            source_quality: tier.label().to_string(),
            container: info.container.to_uppercase(),
            decoder_kind: kind,
            decoder_label: kind.label().to_string(),
            decoder_name: p.decoder,
            processing,
            resampling,
            output_api: if info_out.api.is_empty() {
                "AAudio".into()
            } else {
                info_out.api.clone()
            },
            output_mode,
            output_format: cfg.format.label().to_string(),
            output_rate: cfg.rate,
            hardware_rate: hw_rate,
            hardware_format: info_out
                .hw_format
                .map(|f| f.label().to_string())
                .unwrap_or_else(|| crate::i18n::t("unknown").into()),
            hardware_channels: if info_out.hw_channels > 0 {
                ChMap::from_channels(info_out.hw_channels as usize).describe()
            } else {
                String::new()
            },
            output_channels: if cfg.content == ContentKind::Passthrough {
                crate::i18n::tf("iec_channels", &[&cfg.channels()])
            } else {
                cfg.chmap.describe()
            },
            output_device: self.caps.output_name.clone(),
            output_kind: self.caps.output_kind,
            spatialized,
            quality,
            underruns: self.ao.as_ref().map(|a| a.underruns.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0),
        })
    }
}
