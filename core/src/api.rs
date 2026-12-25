//! Frontière FFI (uniffi) : l'objet `MusicEngine` regroupe la bibliothèque,
//! le lecteur, les paroles et les réglages. Toutes les méthodes sont
//! thread-safe ; Kotlin les appelle depuis des coroutines `Dispatchers.IO`
//! (jamais depuis le thread principal pour les opérations lourdes).
//!
//! Les événements du moteur sont regroupés par un thread dédié qui construit
//! lui-même l'instantané de lecture et l'état de la file : Kotlin reçoit des
//! données prêtes à afficher, sans rappeler Rust pour chaque événement, et la
//! file (qui peut compter des milliers de morceaux) n'est jamais copiée en
//! entier — l'interface en lit des tranches (`queue_slice`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;

use crate::audio::filter::eq;
use crate::demux::Demuxer;
use crate::error::{CoreError, EngineError};
use crate::library::artwork::ExternalArt;
use crate::library::models::*;
use crate::library::scan_gate::{ScanGate, ScanKind};
use crate::library::{badges, format_summary, scanner, Library};
use crate::lyrics::{self, LyricCursor, LyricsData};
use crate::platform::{AudioSettings, DeviceCaps, DisplaySettings, EqBand, PlatformBridge, TapAction};
use crate::player::{
    Command, OutputDiagnostics, PlayItem, PlaybackStatus, Player, PlayerEvent, PlayerShared, RepeatMode,
    SignalPath,
};
use crate::util::hash_hex;

type R<T> = std::result::Result<T, EngineError>;

#[derive(Clone, Debug, uniffi::Record)]
pub struct EngineConfig {
    pub data_dir: String,
    pub cache_dir: String,
    pub caps: DeviceCaps,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct QueueItem {
    pub uid: u64,
    pub track: TrackInfo,
}

/// État résumé de la file (sans son contenu).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct QueueState {
    /// Incrémenté à chaque modification : invalide les tranches en cache.
    pub version: u64,
    pub length: u32,
    pub current_index: Option<u32>,
    pub shuffle: bool,
}

/// Tranche de la file `[start, start + items.len())`.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct QueueSlice {
    pub version: u64,
    pub start: u32,
    pub items: Vec<QueueItem>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PlayerSnapshot {
    pub status: PlaybackStatus,
    pub current: Option<TrackInfo>,
    pub current_uid: Option<u64>,
    pub queue_index: Option<u32>,
    pub queue_length: u32,
    /// Durée du morceau courant et des suivants.
    pub queue_remaining_ms: i64,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub volume: f32,
    pub signal: Option<SignalPath>,
    pub sleep_timer_end_ms: Option<i64>,
    pub sleep_end_of_track: bool,
}

/// Partie de la bibliothèque modifiée : l'interface ne recharge que les
/// listes concernées.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, uniffi::Enum)]
pub enum LibraryDomain {
    /// Morceaux ajoutés, supprimés ou modifiés (analyse).
    Morceaux,
    Favoris,
    Playlists,
    /// Compteurs d'écoute, écoutés récemment.
    Historique,
}

/// Contexte d'un toucher sur un morceau.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListContext {
    /// Album, playlist, dossier, genre, artiste : on lit la liste à partir du
    /// morceau touché.
    Collection,
    /// Titres, favoris, recherche, accueil : selon le réglage « En touchant
    /// un morceau ».
    Bibliotheque,
}

/// Ensemble de morceaux visé par un menu d'appui long (album, artiste,
/// genre, dossier, playlist) : lu, ajouté à la file ou à une playlist en un
/// seul appel, sans faire transiter la liste des morceaux par Kotlin.
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum TrackSet {
    Album { key: String },
    Artiste { name: String },
    Genre { name: String },
    /// Dossier et tous ses sous-dossiers.
    Dossier { path: String },
    Playlist { id: i64 },
    Intelligente { kind: SmartPlaylist },
}

#[derive(Clone, Debug, uniffi::Enum)]
pub enum EngineEvent {
    /// Nouvel état de lecture (morceau, statut, minuterie…).
    EtatLecture { snapshot: PlayerSnapshot },
    FileModifiee { state: QueueState },
    TrajetSignal { path: SignalPath },
    AnalyseProgression { done: u32, total: u32, current: String },
    AnalyseTerminee { summary: ScanSummary },
    /// L'analyse s'est arrêtée sur une erreur : plus aucune progression.
    /// Message vide : vérification au lancement, rien à annoncer.
    AnalyseEchouee { message: String },
    /// `growing` : des morceaux s'ajoutent pendant une analyse ; ceux déjà
    /// affichés n'ont pas changé.
    BibliothequeModifiee { domains: Vec<LibraryDomain>, growing: bool },
    Erreur { message: String },
}

/// Écouteur d'événements implémenté en Kotlin.
#[uniffi::export(with_foreign)]
pub trait EngineListener: Send + Sync {
    fn on_event(&self, event: EngineEvent);
}

/// Morceau ouvert hors bibliothèque (« Ouvrir avec ») : le dernier seulement,
/// puisqu'il remplace la file.
#[derive(Default)]
struct External {
    track: Option<TrackInfo>,
    art: Option<Arc<ExternalArt>>,
    /// Nombre d'ouvertures : Android réutilise les adresses `/proc/self/fd/N`,
    /// chaque ouverture a donc sa propre clé de pochette.
    count: u64,
}

impl External {
    fn art_for(&self, key: &str) -> Option<Arc<ExternalArt>> {
        self.track.as_ref().filter(|t| t.art_key == key).and(self.art.clone())
    }

    fn track_for(&self, path: &str) -> Option<TrackInfo> {
        self.track.as_ref().filter(|t| t.path == path).cloned()
    }
}

/// Messages vers le thread des événements.
enum DispatchMsg {
    Player(PlayerEvent),
    Library(Vec<LibraryDomain>),
    /// Morceaux enregistrés au fil de l'analyse.
    Growing,
    Scan(EngineEvent),
}

#[derive(uniffi::Object)]
pub struct MusicEngine {
    library: Arc<Library>,
    player: Player,
    dispatch: Sender<DispatchMsg>,
    settings: Mutex<AudioSettings>,
    scan_gate: Arc<ScanGate>,
    lyrics: Mutex<Option<(String, LyricsData)>>,
    lyrics_dir: Mutex<Option<String>>,
    external: Arc<Mutex<External>>,
    saved_queue_version: AtomicU64,
}

fn init_logging() {
    #[cfg(target_os = "android")]
    {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("LecteurCore"),
        );
    }
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!("panique dans le cœur Rust : {info}");
            prev(info);
        }));
    });
}

/// `name` : nom du document, quand `path` n'est que l'adresse d'un
/// descripteur.
fn external_track(path: &str, name: Option<&str>, count: u64) -> Result<(TrackInfo, PlayItem, ExternalArt), CoreError> {
    let demux = Demuxer::open(path)?;
    let info = demux.info.clone();
    let tag = |k: &str| demux.tag(k).unwrap_or_default();
    let title = Some(tag("title")).filter(|s| !s.is_empty()).unwrap_or_else(|| {
        Some(name.unwrap_or(path))
            .filter(|n| !n.starts_with("/proc/"))
            .and_then(|n| Path::new(n).file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| crate::i18n::t("audio_file").into())
    });
    let artist = tag("artist");
    let album = tag("album");
    let art_key = hash_hex(&["externe", path, &count.to_string()]);
    let duration_ms = (info.duration * 1000.0) as i64;
    let channels = info.channels.num() as u32;
    let rate = if info.is_dsd { info.dsd_byte_rate * 8 } else { info.sample_rate };
    let immersive = info.immersive_label().unwrap_or("");
    let t = TrackInfo {
        id: -1,
        path: path.to_string(),
        title: title.clone(),
        artist: artist.clone(),
        album: album.clone(),
        album_artist: tag("album_artist"),
        genre: tag("genre"),
        composer: tag("composer"),
        year: crate::library::metadata::parse_year(&tag("date")).unwrap_or(0),
        track_no: 0,
        disc_no: 0,
        duration_ms,
        codec: info.codec_label(),
        container: info.container.clone(),
        sample_rate: rate,
        bits: info.bits,
        bitrate_kbps: (info.bitrate / 1000) as u32,
        channels,
        channel_layout: info.channels.describe(),
        badges: badges(info.lossless, info.is_hires(), info.is_dsd, immersive, channels),
        format_summary: format_summary(
            &info.codec_label(),
            info.bits,
            rate,
            (info.bitrate / 1000) as u32,
            info.lossless,
            info.is_dsd,
        ),
        favorite: false,
        play_count: 0,
        last_played: None,
        date_added: 0,
        album_key: String::new(),
        art_key,
        has_lyrics: lyrics::has_external_lyrics(Path::new(path)),
        folder: Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_cue: false,
        letter: String::new(),
    };
    let item = PlayItem {
        track_id: -1,
        path: path.to_string(),
        title,
        artist,
        album,
        duration_ms,
        replaygain: demux.replaygain().unwrap_or_default(),
        ..Default::default()
    };
    let art = ExternalArt::new(path, demux.attached_picture());
    Ok((t, item, art))
}

/// Fiche minimale d'un morceau de la file absent de la base (supprimé
/// depuis) : la file garde ainsi un index par entrée.
fn track_from_item(item: &PlayItem) -> TrackInfo {
    TrackInfo {
        id: item.track_id,
        path: item.path.clone(),
        title: item.title.clone(),
        artist: item.artist.clone(),
        album: item.album.clone(),
        album_artist: item.album_artist.clone(),
        genre: String::new(),
        composer: String::new(),
        year: 0,
        track_no: item.track_no,
        disc_no: item.disc_no,
        duration_ms: item.duration_ms,
        codec: String::new(),
        container: String::new(),
        sample_rate: 0,
        bits: 0,
        bitrate_kbps: 0,
        channels: 2,
        channel_layout: String::new(),
        badges: Vec::new(),
        format_summary: String::new(),
        favorite: false,
        play_count: 0,
        last_played: None,
        date_added: 0,
        album_key: item.album_key.clone(),
        art_key: String::new(),
        has_lyrics: false,
        folder: String::new(),
        is_cue: false,
        letter: String::new(),
    }
}

/// Informations d'un morceau de la file pour l'interface.
fn track_for_item(library: &Library, ext: &Mutex<External>, item: &PlayItem) -> TrackInfo {
    let found = if item.track_id >= 0 {
        library.track(item.track_id).ok().flatten()
    } else {
        ext.lock().track_for(&item.path)
    };
    found.unwrap_or_else(|| track_from_item(item))
}

fn queue_state(shared: &PlayerShared) -> QueueState {
    let (entries, version, idx, shuffle) = {
        let s = shared.state.read();
        (s.entries.clone(), s.queue_version, s.current_index, s.shuffle)
    };
    QueueState {
        version,
        length: entries.len() as u32,
        current_index: idx.map(|i| i as u32),
        shuffle,
    }
}

/// Construit l'instantané de lecture ; la fiche du morceau courant est mise
/// en cache tant que le morceau ne change pas.
fn build_snapshot(
    shared: &PlayerShared,
    library: &Library,
    external: &Mutex<External>,
    cache: &mut Option<(u64, TrackInfo)>,
) -> PlayerSnapshot {
    let (status, item, uid, idx, len, remaining, dur, shuffle, repeat, volume, signal, sleep_end, sleep_eot) = {
        let s = shared.state.read();
        let idx = s.current_index;
        let entry = idx.and_then(|i| s.entries.get(i));
        (
            s.status,
            entry.map(|e| e.item.clone()),
            entry.map(|e| e.uid),
            idx,
            s.entries.len(),
            idx.map(|i| s.entries.iter().skip(i).map(|e| e.item.duration_ms.max(0)).sum::<i64>()).unwrap_or(0),
            s.duration,
            s.shuffle,
            s.repeat,
            s.volume,
            s.signal.clone(),
            s.sleep_deadline_ms,
            s.sleep_end_of_track,
        )
    };
    let current = match (uid, item) {
        (Some(u), Some(i)) => match cache {
            Some((cu, t)) if *cu == u => Some(t.clone()),
            _ => {
                let t = track_for_item(library, external, &i);
                *cache = Some((u, t.clone()));
                Some(t)
            }
        },
        _ => None,
    };
    let duration_ms = if dur > 0.0 {
        (dur * 1000.0) as i64
    } else {
        current.as_ref().map(|t| t.duration_ms).unwrap_or(0)
    };
    PlayerSnapshot {
        status,
        current,
        current_uid: uid,
        queue_index: idx.map(|i| i as u32),
        queue_length: len as u32,
        queue_remaining_ms: remaining,
        position_ms: (shared.position() * 1000.0) as i64,
        duration_ms,
        shuffle,
        repeat,
        volume,
        signal,
        sleep_timer_end_ms: sleep_end,
        sleep_end_of_track: sleep_eot,
    }
}

/// Appelle Kotlin sans laisser une exception étrangère tuer le thread.
fn deliver(listener: &Arc<dyn EngineListener>, e: EngineEvent) {
    let l = listener.clone();
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || l.on_event(e))).is_err() {
        log::error!("l'écouteur Kotlin a échoué sur un événement");
    }
}

fn spawn_dispatcher(
    rx: Receiver<DispatchMsg>,
    library: Arc<Library>,
    listener: Arc<dyn EngineListener>,
    shared: Arc<PlayerShared>,
    external: Arc<Mutex<External>>,
) {
    let _ = std::thread::Builder::new()
        .name("lecteur-evenements".into())
        .spawn(move || {
            let mut cache: Option<(u64, TrackInfo)> = None;
            while let Ok(first) = rx.recv() {
                // Regroupe les événements arrivés en rafale (changement de
                // morceau, de file et de statut simultanés).
                let mut batch = vec![first];
                while let Ok(m) = rx.try_recv() {
                    batch.push(m);
                }
                let mut state = false;
                let mut queue = false;
                let mut domains = BTreeSet::new();
                let mut growing = false;
                for m in batch {
                    match m {
                        DispatchMsg::Player(ev) => match ev {
                            PlayerEvent::Status(_) | PlayerEvent::TrackChanged { .. } | PlayerEvent::SleepTimer { .. } => {
                                state = true
                            }
                            PlayerEvent::TrackListened { track_id } => {
                                if track_id >= 0 {
                                    match library.record_play(track_id) {
                                        Ok(()) => {
                                            domains.insert(LibraryDomain::Historique);
                                        }
                                        Err(e) => log::warn!("historique : {e}"),
                                    }
                                }
                            }
                            PlayerEvent::QueueChanged => {
                                queue = true;
                                state = true;
                            }
                            PlayerEvent::SignalPath(p) => deliver(&listener, EngineEvent::TrajetSignal { path: p }),
                            PlayerEvent::Error(m) => deliver(&listener, EngineEvent::Erreur { message: m }),
                        },
                        DispatchMsg::Library(d) => {
                            if d.iter().any(|x| matches!(x, LibraryDomain::Favoris | LibraryDomain::Morceaux)) {
                                cache = None;
                                state = true;
                            }
                            domains.extend(d);
                        }
                        DispatchMsg::Growing => growing = true,
                        DispatchMsg::Scan(e) => deliver(&listener, e),
                    }
                }
                if growing && !domains.contains(&LibraryDomain::Morceaux) {
                    let domains = vec![LibraryDomain::Morceaux];
                    deliver(&listener, EngineEvent::BibliothequeModifiee { domains, growing });
                }
                if !domains.is_empty() {
                    let domains = domains.into_iter().collect();
                    deliver(&listener, EngineEvent::BibliothequeModifiee { domains, growing: false });
                }
                if queue {
                    deliver(&listener, EngineEvent::FileModifiee { state: queue_state(&shared) });
                }
                if state {
                    let snapshot = build_snapshot(&shared, &library, &external, &mut cache);
                    deliver(&listener, EngineEvent::EtatLecture { snapshot });
                }
            }
        });
}

const ALL_DOMAINS: [LibraryDomain; 4] = [
    LibraryDomain::Morceaux,
    LibraryDomain::Favoris,
    LibraryDomain::Playlists,
    LibraryDomain::Historique,
];

/// Rythme d'affichage des morceaux trouvés pendant une analyse : vite au début,
/// puis de moins en moins souvent, car relire une grande bibliothèque coûte.
struct GrowthPace {
    due: Instant,
    wait: Duration,
}

impl GrowthPace {
    const FIRST: Duration = Duration::from_secs(1);
    const MAX: Duration = Duration::from_secs(30);

    fn new(now: Instant) -> Self {
        GrowthPace { due: now + Self::FIRST, wait: Self::FIRST }
    }

    fn is_due(&mut self, now: Instant) -> bool {
        if now < self.due {
            return false;
        }
        self.wait = (self.wait * 2).min(Self::MAX);
        self.due = now + self.wait;
        true
    }
}

/// Une passe d'analyse, avec la liste de dossiers du moment. Renvoie aussi si
/// l'écran est à recharger.
fn scan_once(
    library: &Library,
    gate: &ScanGate,
    kind: ScanKind,
    tx: &Sender<DispatchMsg>,
    player: &Sender<Command>,
) -> (Result<ScanSummary, CoreError>, bool) {
    let last = Mutex::new(Instant::now() - Duration::from_secs(1));
    let progress = |done: u32, total: u32, name: &str| {
        let mut l = last.lock();
        if done == total || l.elapsed() >= Duration::from_millis(120) {
            *l = Instant::now();
            let _ = tx.send(DispatchMsg::Scan(EngineEvent::AnalyseProgression {
                done,
                total,
                current: name.to_string(),
            }));
        }
    };
    let pace = std::cell::RefCell::new(GrowthPace::new(Instant::now()));
    let saved = || {
        if pace.borrow_mut().is_due(Instant::now()) {
            let _ = tx.send(DispatchMsg::Growing);
        }
    };
    let (roots, unhidden) = match library.roots().and_then(|r| Ok((r, library.unhidden_roots()?))) {
        Ok(v) => v,
        Err(e) => return (Err(e), false),
    };
    let req = scanner::Request {
        roots: &roots,
        unhidden: &unhidden,
        full: kind == ScanKind::Full,
        cancel: gate.cancel_flag(),
        progress: &progress,
        saved: &saved,
    };
    let out = library.scan(&req, kind == ScanKind::Quiet);
    // La file en cours suit les fichiers déplacés.
    if !out.moved.is_empty() {
        let ids: Vec<i64> = out.moved.iter().map(|(_, now)| *now).collect();
        match library.play_items(&ids) {
            Ok(items) => {
                let items: HashMap<i64, Arc<PlayItem>> = items.into_iter().map(|i| (i.track_id, i)).collect();
                let updates = out.moved.iter().filter_map(|(old, now)| Some((*old, items.get(now)?.clone()))).collect();
                let _ = player.send(Command::UpdateItems(updates));
            }
            Err(e) => log::warn!("file en cours : {e}"),
        }
    }
    (out.summary, out.changed)
}

/// Thread d'analyse : la passe demandée, puis celles demandées entre-temps
/// (dossier ajouté pendant l'analyse). Quoi qu'il arrive, la place est
/// libérée et un événement de fin est envoyé.
fn run_scans(library: &Library, gate: &ScanGate, kind: ScanKind, tx: &Sender<DispatchMsg>, player: &Sender<Command>) {
    let mut kind = kind;
    let mut done: Option<ScanSummary> = None;
    loop {
        let quiet = kind == ScanKind::Quiet;
        if !quiet {
            // Annoncée dès le parcours des dossiers, avant le premier fichier lu.
            let _ = tx.send(DispatchMsg::Scan(EngineEvent::AnalyseProgression {
                done: 0,
                total: 0,
                current: String::new(),
            }));
        }
        let (pass, changed) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scan_once(library, gate, kind, tx, player)))
                .unwrap_or_else(|_| (Err(CoreError::Metadata(crate::i18n::t("unknown").into())), true));
        let next = gate.next();
        if changed || !quiet {
            let _ = tx.send(DispatchMsg::Library(ALL_DOMAINS.to_vec()));
        }
        let end = match pass {
            Ok(s) => {
                let summary = match done.take() {
                    Some(d) => d.followed_by(s),
                    None => s,
                };
                done = Some(summary.clone());
                EngineEvent::AnalyseTerminee { summary }
            }
            Err(e) => {
                log::warn!("analyse : {e}");
                EngineEvent::AnalyseEchouee {
                    // Une vérification que personne n'a demandée échoue sans bruit.
                    message: if quiet { String::new() } else { crate::i18n::tf("scan_failed", &[&e]) },
                }
            }
        };
        match next {
            Some(k) => {
                kind = k;
                // Seule la dernière passe annonce la fin ; une erreur, elle,
                // est toujours signalée.
                if let EngineEvent::AnalyseEchouee { message } = end {
                    if message.is_empty() {
                        continue;
                    }
                    let _ = tx.send(DispatchMsg::Scan(EngineEvent::Erreur { message }));
                }
            }
            None => {
                let _ = tx.send(DispatchMsg::Scan(end));
                return;
            }
        }
    }
}

#[uniffi::export]
impl MusicEngine {
    #[uniffi::constructor]
    pub fn new(
        config: EngineConfig,
        platform: Arc<dyn PlatformBridge>,
        listener: Arc<dyn EngineListener>,
    ) -> R<Arc<Self>> {
        init_logging();
        crate::ff::init();
        let library = Arc::new(Library::open(Path::new(&config.data_dir), Path::new(&config.cache_dir))?);
        let kv = library.db.kv();
        let settings = AudioSettings::load(&kv);
        let lyrics_dir = kv.get("lyrics.dir").ok().flatten();
        let (tx, rx) = crossbeam_channel::unbounded::<DispatchMsg>();
        let player_tx = tx.clone();
        let emitter: crate::player::Emitter = Arc::new(move |e| {
            let _ = player_tx.send(DispatchMsg::Player(e));
        });
        let player = Player::new(settings.clone(), config.caps, platform, emitter)?;
        let external = Arc::new(Mutex::new(External::default()));
        spawn_dispatcher(rx, library.clone(), listener, player.shared.clone(), external.clone());
        Ok(Arc::new(MusicEngine {
            library,
            player,
            dispatch: tx,
            settings: Mutex::new(settings),
            scan_gate: Arc::new(ScanGate::default()),
            lyrics: Mutex::new(None),
            lyrics_dir: Mutex::new(lyrics_dir),
            external,
            saved_queue_version: AtomicU64::new(u64::MAX),
        }))
    }

    // ------------------------------------------------------------------
    // Bibliothèque
    // ------------------------------------------------------------------

    pub fn library_folders(&self) -> R<Vec<String>> {
        Ok(self.library.roots()?)
    }

    pub fn set_library_folders(&self, folders: Vec<String>) -> R<()> {
        Ok(self.library.set_roots(&folders)?)
    }

    pub fn is_scanning(&self) -> bool {
        self.scan_gate.is_running()
    }

    pub fn cancel_scan(&self) {
        self.scan_gate.cancel();
    }

    /// Lance l'analyse en arrière-plan ; la progression arrive par événements.
    /// Si une analyse est en cours, la demande est traitée juste après elle.
    pub fn start_scan(&self, full: bool) -> R<()> {
        self.request_scan(if full { ScanKind::Full } else { ScanKind::Changes })
    }

    /// Vérification au lancement : cherche les nouveaux morceaux sans rien
    /// annoncer s'il n'y en a pas. Sans dossier choisi, ne fait rien.
    pub fn scan_quietly(&self) -> R<()> {
        if self.library.roots()?.is_empty() {
            return Ok(());
        }
        self.request_scan(ScanKind::Quiet)
    }

    /// Lit désormais le dossier choisi `path` malgré son fichier `.nomedia`.
    pub fn include_hidden_folder(&self, path: String) -> R<()> {
        self.library.unhide_root(&path)?;
        self.start_scan(false)
    }

    pub fn stats(&self) -> R<LibraryStats> {
        Ok(self.library.stats()?)
    }

    pub fn track(&self, id: i64) -> R<Option<TrackInfo>> {
        Ok(self.library.track(id)?)
    }

    pub fn tracks(&self, sort: TrackSort) -> R<Vec<TrackInfo>> {
        Ok(self.library.all_tracks(sort)?)
    }

    pub fn albums(&self, sort: AlbumSort) -> R<Vec<AlbumInfo>> {
        Ok(self.library.albums(sort)?)
    }

    pub fn album(&self, key: String) -> R<Option<AlbumInfo>> {
        Ok(self.library.album(&key)?)
    }

    pub fn album_tracks(&self, key: String) -> R<Vec<TrackInfo>> {
        Ok(self.library.album_tracks(&key)?)
    }

    pub fn recent_albums(&self, limit: u32) -> R<Vec<AlbumInfo>> {
        Ok(self.library.recent_albums(limit)?)
    }

    pub fn artists(&self) -> R<Vec<ArtistInfo>> {
        Ok(self.library.artists()?)
    }

    pub fn artist_detail(&self, name: String) -> R<ArtistDetail> {
        Ok(self.library.artist_detail(&name)?)
    }

    pub fn genres(&self) -> R<Vec<GenreInfo>> {
        Ok(self.library.genres()?)
    }

    pub fn genre_tracks(&self, name: String) -> R<Vec<TrackInfo>> {
        Ok(self.library.genre_tracks(&name)?)
    }

    pub fn folder(&self, path: Option<String>) -> R<FolderListing> {
        Ok(self.library.folder_listing(path)?)
    }

    pub fn folder_tracks(&self, path: String) -> R<Vec<TrackInfo>> {
        Ok(self.library.folder_tracks_recursive(&path)?)
    }

    pub fn favorites(&self) -> R<Vec<TrackInfo>> {
        Ok(self.library.favorites()?)
    }

    /// Identifiants des favoris, pour afficher les cœurs sans recharger les
    /// listes.
    pub fn favorite_ids(&self) -> R<Vec<i64>> {
        Ok(self.library.favorite_ids()?)
    }

    pub fn set_favorite(&self, track_id: i64, favorite: bool) -> R<()> {
        self.library.set_favorite(track_id, favorite)?;
        self.notify(&[LibraryDomain::Favoris]);
        Ok(())
    }

    /// Bascule le favori et renvoie le nouvel état.
    pub fn toggle_favorite(&self, track_id: i64) -> R<bool> {
        let now = !self.library.track(track_id)?.map(|t| t.favorite).unwrap_or(false);
        self.set_favorite(track_id, now)?;
        Ok(now)
    }

    pub fn recently_played(&self, limit: u32) -> R<Vec<TrackInfo>> {
        Ok(self.library.recently_played(limit)?)
    }

    pub fn recently_added(&self, limit: u32) -> R<Vec<TrackInfo>> {
        Ok(self.library.recently_added(limit)?)
    }

    pub fn smart_playlist(&self, kind: SmartPlaylist) -> R<Vec<TrackInfo>> {
        Ok(self.library.smart_playlist(kind)?)
    }

    pub fn smart_playlist_title(&self, kind: SmartPlaylist) -> String {
        kind.title().to_string()
    }

    pub fn search(&self, query: String, limit: u32) -> R<SearchResults> {
        Ok(self.library.search(&query, limit)?)
    }

    // ------------------------------------------------------------------
    // Listes de lecture
    // ------------------------------------------------------------------

    pub fn playlists(&self) -> R<Vec<PlaylistInfo>> {
        Ok(self.library.playlists()?)
    }

    pub fn create_playlist(&self, name: String) -> R<i64> {
        let id = self.library.create_playlist(&name)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(id)
    }

    pub fn rename_playlist(&self, id: i64, name: String) -> R<()> {
        self.library.rename_playlist(id, &name)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> R<()> {
        self.library.delete_playlist(id)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(())
    }

    pub fn playlist_tracks(&self, id: i64) -> R<Vec<TrackInfo>> {
        Ok(self.library.playlist_tracks(id)?)
    }

    pub fn add_to_playlist(&self, id: i64, track_ids: Vec<i64>) -> R<()> {
        self.library.add_to_playlist(id, &track_ids)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(())
    }

    pub fn remove_from_playlist(&self, id: i64, position: u32, track_id: i64) -> R<()> {
        self.library.remove_from_playlist(id, position, track_id)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(())
    }

    pub fn move_in_playlist(&self, id: i64, from: u32, to: u32) -> R<()> {
        self.library.move_in_playlist(id, from, to)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(())
    }

    pub fn import_playlist(&self, path: String, name: Option<String>) -> R<PlaylistImport> {
        let import = self.library.import_m3u(&path, name)?;
        self.notify(&[LibraryDomain::Playlists]);
        Ok(import)
    }

    pub fn export_playlist(&self, id: i64, path: String) -> R<()> {
        Ok(self.library.export_m3u(id, &path)?)
    }

    // ------------------------------------------------------------------
    // Pochettes
    // ------------------------------------------------------------------

    pub fn artwork(&self, art_key: String, size: ArtSize) -> R<Option<Vec<u8>>> {
        let external = self.external.lock().art_for(&art_key);
        if let Some(art) = external {
            return Ok(art.get(size));
        }
        Ok(self.library.artwork(&art_key, size)?)
    }

    pub fn palette(&self, art_key: String) -> R<Option<ArtPalette>> {
        let external = self.external.lock().art_for(&art_key);
        if let Some(art) = external {
            return Ok(art.palette());
        }
        Ok(self.library.palette(&art_key)?)
    }

    pub fn clear_artwork_cache(&self) -> R<()> {
        Ok(self.library.art.clear()?)
    }

    pub fn artwork_cache_bytes(&self) -> u64 {
        self.library.art.disk_usage()
    }

    // ------------------------------------------------------------------
    // Paroles
    // ------------------------------------------------------------------

    pub fn set_lyrics_folder(&self, path: Option<String>) -> R<()> {
        let kv = self.library.db.kv();
        match &path {
            Some(p) => kv.set("lyrics.dir", p)?,
            None => kv.remove("lyrics.dir")?,
        }
        *self.lyrics_dir.lock() = path;
        *self.lyrics.lock() = None;
        Ok(())
    }

    pub fn lyrics_folder(&self) -> Option<String> {
        self.lyrics_dir.lock().clone()
    }

    /// Charge (et met en cache) les paroles d'un morceau.
    pub fn lyrics(&self, track: TrackInfo) -> Option<LyricsData> {
        let key = format!("{}#{}#{}", track.path, track.id, track.art_key);
        if let Some((k, d)) = self.lyrics.lock().as_ref() {
            if *k == key {
                return Some(d.clone());
            }
        }
        let start_ms = if track.is_cue && track.id >= 0 {
            self.library
                .play_items(&[track.id])
                .ok()
                .and_then(|v| v.first().map(|p| p.start_ms))
                .unwrap_or(0)
        } else {
            0
        };
        let dir = self.lyrics_dir.lock().clone().map(PathBuf::from);
        let data = lyrics::load(Path::new(&track.path), dir.as_deref(), &track.artist, &track.title, start_ms)?;
        *self.lyrics.lock() = Some((key, data.clone()));
        Some(data)
    }

    /// Ligne et mot actifs pour les dernières paroles chargées, à la
    /// position `position_ms` (la même que celle de la barre de progression).
    pub fn lyrics_cursor(&self, position_ms: i64) -> LyricCursor {
        match self.lyrics.lock().as_ref() {
            Some((_, d)) => lyrics::cursor(d, position_ms),
            None => LyricCursor {
                line: -1,
                word: -1,
                word_progress: 0.0,
                line_progress: 0.0,
            },
        }
    }

    // ------------------------------------------------------------------
    // Lecture
    // ------------------------------------------------------------------

    pub fn play_tracks(&self, track_ids: Vec<i64>, start_index: u32, shuffle: bool) -> R<()> {
        let items = self.library.play_items(&track_ids)?;
        if items.is_empty() {
            return Err(CoreError::Invalid(crate::i18n::t("no_track_to_play").into()).into());
        }
        Ok(self.player.send(Command::Load {
            items,
            start: start_index as usize,
            position: 0.0,
            shuffle,
            play: true,
        })?)
    }

    /// Lecture après un toucher sur le morceau `index` d'une liste. Dans un
    /// album, une playlist, un dossier, un genre ou chez un artiste, la liste
    /// est lue à partir de ce morceau ; ailleurs (titres, favoris, recherche,
    /// accueil), selon le réglage « En touchant un morceau » : ce morceau
    /// seul, ou ce morceau puis la suite de la liste.
    pub fn play_from_list(&self, track_ids: Vec<i64>, index: u32, context: ListContext) -> R<()> {
        if track_ids.is_empty() {
            return Err(CoreError::Invalid(crate::i18n::t("no_track_to_play").into()).into());
        }
        let i = (index as usize).min(track_ids.len() - 1);
        let tap = self.settings.lock().tap_action;
        let (ids, start) = match (context, tap) {
            (ListContext::Collection, _) => (track_ids, i),
            (ListContext::Bibliotheque, TapAction::MorceauSeul) => (vec![track_ids[i]], 0),
            (ListContext::Bibliotheque, TapAction::SuiteDeLaListe) => (track_ids[i..].to_vec(), 0),
        };
        self.play_tracks(ids, start as u32, false)
    }

    /// Lit un fichier hors bibliothèque (« Ouvrir avec… »). `name` : nom du
    /// document, si `path` ne le donne pas.
    pub fn play_file(&self, path: String, name: Option<String>) -> R<()> {
        let count = {
            let mut ext = self.external.lock();
            ext.count += 1;
            ext.count
        };
        let (track, item, art) = external_track(&path, name.as_deref(), count)?;
        {
            let mut ext = self.external.lock();
            ext.track = Some(track);
            ext.art = Some(Arc::new(art));
        }
        Ok(self.player.send(Command::Load {
            items: vec![Arc::new(item)],
            start: 0,
            position: 0.0,
            shuffle: false,
            play: true,
        })?)
    }

    pub fn enqueue(&self, track_ids: Vec<i64>, play_next: bool) -> R<()> {
        let items = self.library.play_items(&track_ids)?;
        Ok(self.player.send(Command::Insert { items, next: play_next })?)
    }

    /// Lit toute une collection, depuis le début ou en aléatoire (menu
    /// d'appui long « Lire » / « Lecture aléatoire »).
    pub fn play_collection(&self, collection: TrackSet, shuffle: bool) -> R<()> {
        let ids = self.collection_ids(&collection)?;
        self.play_all(ids, shuffle)
    }

    /// Demande faite à l'assistant vocal ou depuis la voiture ; vide :
    /// n'importe quoi.
    pub fn play_request(&self, query: String) -> R<()> {
        let (ids, shuffle) = self.library.tracks_for_request(&query)?;
        self.play_all(ids, shuffle)
    }

    /// « Lire ensuite » ou « Ajouter à la file d'attente » pour toute une
    /// collection, dans son ordre.
    pub fn enqueue_collection(&self, collection: TrackSet, play_next: bool) -> R<()> {
        let ids = self.collection_ids(&collection)?;
        self.enqueue(ids, play_next)
    }

    /// Morceaux d'une collection (« Ajouter à une playlist… »).
    pub fn collection_track_ids(&self, collection: TrackSet) -> R<Vec<i64>> {
        self.collection_ids(&collection)
    }

    pub fn play(&self) -> R<()> {
        Ok(self.player.send(Command::Play)?)
    }

    pub fn pause(&self) -> R<()> {
        Ok(self.player.send(Command::Pause)?)
    }

    pub fn toggle(&self) -> R<()> {
        Ok(self.player.send(Command::Toggle)?)
    }

    pub fn stop(&self) -> R<()> {
        Ok(self.player.send(Command::Stop)?)
    }

    pub fn next(&self) -> R<()> {
        Ok(self.player.send(Command::Next)?)
    }

    pub fn previous(&self) -> R<()> {
        Ok(self.player.send(Command::Previous)?)
    }

    pub fn seek(&self, position_ms: i64) -> R<()> {
        Ok(self.player.send(Command::Seek(position_ms.max(0) as f64 / 1000.0))?)
    }

    /// Passe à l'entrée `uid` de la file. `keep_paused` : sans relancer la
    /// lecture si elle est en pause.
    pub fn jump_to(&self, uid: u64, keep_paused: bool) -> R<()> {
        Ok(self.player.send(Command::JumpTo { uid, keep_paused })?)
    }

    pub fn remove_from_queue(&self, uid: u64) -> R<()> {
        Ok(self.player.send(Command::Remove(uid))?)
    }

    /// Déplace l'entrée `uid` au rang `to`.
    pub fn move_in_queue(&self, uid: u64, to: u32) -> R<()> {
        Ok(self.player.send(Command::Move { uid, to: to as usize })?)
    }

    pub fn clear_queue(&self) -> R<()> {
        Ok(self.player.send(Command::Clear)?)
    }

    pub fn set_shuffle(&self, on: bool) -> R<()> {
        Ok(self.player.send(Command::SetShuffle(on))?)
    }

    pub fn set_repeat(&self, mode: RepeatMode) -> R<()> {
        Ok(self.player.send(Command::SetRepeat(mode))?)
    }

    pub fn set_volume(&self, volume: f32) -> R<()> {
        Ok(self.player.send(Command::SetVolume(volume))?)
    }

    /// Écran allumé ou éteint : le moteur se réveille moins souvent, et passe
    /// si on le lui a demandé en sortie économe.
    pub fn set_screen_on(&self, on: bool) -> R<()> {
        Ok(self.player.send(Command::Screen(on))?)
    }

    /// Atténuation temporaire (perte transitoire du focus audio).
    pub fn set_ducking(&self, duck: bool) -> R<()> {
        Ok(self.player.send(Command::SetDuck(duck))?)
    }

    pub fn set_sleep_timer(&self, minutes: u32, end_of_track: bool) -> R<()> {
        Ok(self.player.send(Command::SleepTimer { minutes, end_of_track })?)
    }

    pub fn cancel_sleep_timer(&self) -> R<()> {
        Ok(self.player.send(Command::CancelSleepTimer)?)
    }

    /// Position audible du morceau courant (ms). Horloge unique : barre de
    /// progression, paroles et Media3.
    pub fn position_ms(&self) -> i64 {
        (self.player.shared.position() * 1000.0) as i64
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        let mut cache = None;
        build_snapshot(&self.player.shared, &self.library, &self.external, &mut cache)
    }

    pub fn queue_state(&self) -> QueueState {
        queue_state(&self.player.shared)
    }

    /// Tranche `[start, start + count)` de la file.
    pub fn queue_slice(&self, start: u32, count: u32) -> QueueSlice {
        let (entries, version) = {
            let s = self.player.shared.state.read();
            (s.entries.clone(), s.queue_version)
        };
        let from = (start as usize).min(entries.len());
        let to = from.saturating_add(count as usize).min(entries.len());
        let slice = &entries[from..to];
        let ids: Vec<i64> = slice.iter().filter(|e| e.item.track_id >= 0).map(|e| e.item.track_id).collect();
        let infos: HashMap<i64, TrackInfo> = self
            .library
            .tracks_by_ids(&ids)
            .unwrap_or_default()
            .into_iter()
            .map(|t| (t.id, t))
            .collect();
        let ext = self.external.lock();
        let items = slice
            .iter()
            .map(|e| {
                let t = if e.item.track_id >= 0 {
                    infos.get(&e.item.track_id).cloned()
                } else {
                    ext.track_for(&e.item.path)
                };
                QueueItem {
                    uid: e.uid,
                    track: t.unwrap_or_else(|| track_from_item(&e.item)),
                }
            })
            .collect();
        QueueSlice {
            version,
            start: from as u32,
            items,
        }
    }

    /// Mesures en direct de la sortie (latence, horloge, tampons).
    pub fn output_diagnostics(&self) -> OutputDiagnostics {
        self.player.shared.diagnostics()
    }

    // ------------------------------------------------------------------
    // Réglages
    // ------------------------------------------------------------------

    pub fn audio_settings(&self) -> AudioSettings {
        self.settings.lock().clone()
    }

    /// Applique et enregistre les réglages.
    pub fn set_audio_settings(&self, settings: AudioSettings) -> R<()> {
        settings.save(&self.library.db.kv())?;
        *self.settings.lock() = settings.clone();
        Ok(self.player.send(Command::Settings(settings))?)
    }

    /// Applique les réglages sans les enregistrer (réglage en direct de
    /// l'égaliseur pendant le glissement d'un curseur).
    pub fn preview_audio_settings(&self, settings: AudioSettings) -> R<()> {
        *self.settings.lock() = settings.clone();
        Ok(self.player.send(Command::Settings(settings))?)
    }

    pub fn eq_presets(&self) -> Vec<String> {
        eq::PRESETS.iter().map(|p| p.name.to_string()).collect()
    }

    pub fn eq_preset_bands(&self, name: String) -> Option<Vec<EqBand>> {
        eq::preset_bands(&name)
    }

    /// Courbe de réponse de l'égaliseur (dB) aux fréquences demandées.
    pub fn eq_response(&self, bands: Vec<EqBand>, preamp_db: f32, frequencies: Vec<f32>) -> Vec<f32> {
        frequencies
            .iter()
            .map(|f| eq::response_db(&bands, preamp_db, *f))
            .collect()
    }

    pub fn update_device_caps(&self, caps: DeviceCaps) -> R<()> {
        Ok(self.player.send(Command::Caps(caps))?)
    }

    /// Réglages d'affichage : plein écran et mode OLED.
    pub fn display_settings(&self) -> DisplaySettings {
        DisplaySettings::load(&self.library.db.kv())
    }

    pub fn set_display_settings(&self, settings: DisplaySettings) -> R<()> {
        Ok(settings.save(&self.library.db.kv())?)
    }

    pub fn get_setting(&self, key: String) -> Option<String> {
        self.library.db.kv().get(&format!("ui.{key}")).ok().flatten()
    }

    pub fn put_setting(&self, key: String, value: String) -> R<()> {
        Ok(self.library.db.kv().set(&format!("ui.{key}"), &value)?)
    }

    // ------------------------------------------------------------------
    // Session (reprise rapide)
    // ------------------------------------------------------------------

    /// Mémorise la file (seulement si elle a changé), l'ordre d'origine d'une
    /// file mélangée, le morceau et la position.
    pub fn save_session(&self) -> R<()> {
        let (entries, original, version, index, shuffle, repeat) = {
            let s = self.player.shared.state.read();
            (
                s.entries.clone(),
                s.original.clone(),
                s.queue_version,
                s.current_index,
                s.shuffle,
                s.repeat,
            )
        };
        // Seuls les morceaux de la bibliothèque sont enregistrés.
        let kept: Vec<&crate::player::QueueEntry> = entries.iter().filter(|e| e.item.track_id >= 0).collect();
        let index = index
            .and_then(|i| entries.get(i))
            .and_then(|cur| kept.iter().position(|e| e.uid == cur.uid))
            .unwrap_or(0);
        let mut pairs: Vec<(&str, String)> = vec![
            ("session.index", index.to_string()),
            ("session.position_ms", self.position_ms().to_string()),
            ("session.shuffle", shuffle.to_string()),
            ("session.repeat", format!("{repeat:?}")),
        ];
        if self.saved_queue_version.load(Ordering::Acquire) != version {
            let ids = kept.iter().map(|e| e.item.track_id.to_string()).collect::<Vec<_>>().join(",");
            let order = original
                .map(|o| {
                    o.iter()
                        .filter_map(|uid| kept.iter().position(|e| e.uid == *uid))
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            pairs.push(("session.queue", ids));
            pairs.push(("session.original", order));
        }
        self.library.db.kv().set_many(&pairs)?;
        self.saved_queue_version.store(version, Ordering::Release);
        Ok(())
    }

    /// Restaure la dernière session (sans lancer la lecture si `play` est
    /// faux), y compris l'aléatoire et l'ordre d'origine de la file.
    pub fn restore_session(&self, play: bool) -> R<bool> {
        let kv = self.library.db.kv();
        let Some(q) = kv.get("session.queue")?.filter(|s| !s.is_empty()) else {
            return Ok(false);
        };
        let ids: Vec<i64> = q.split(',').filter_map(|s| s.parse().ok()).collect();
        let items = self.library.play_items(&ids)?;
        if items.is_empty() {
            return Ok(false);
        }
        // Des morceaux ont pu disparaître depuis : l'ordre d'origine n'est
        // alors plus fiable.
        let complete = items.len() == ids.len();
        let index: usize = kv.get("session.index")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let pos: i64 = kv.get("session.position_ms")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let shuffle = kv.get("session.shuffle")?.map(|v| v == "true").unwrap_or(false);
        let original: Option<Vec<usize>> = kv
            .get("session.original")?
            .filter(|s| !s.is_empty() && complete)
            .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect());
        let repeat = match kv.get("session.repeat")?.as_deref() {
            Some("Tout") => RepeatMode::Tout,
            Some("Un") => RepeatMode::Un,
            _ => RepeatMode::Desactive,
        };
        self.player.send(Command::SetRepeat(repeat))?;
        let start = if complete { index.min(items.len() - 1) } else { 0 };
        self.player.send(Command::Restore {
            items,
            original,
            start,
            position: if complete { pos as f64 / 1000.0 } else { 0.0 },
            shuffle,
            play,
        })?;
        Ok(true)
    }

    pub fn shutdown(&self) {
        let _ = self.save_session();
        self.scan_gate.cancel();
        self.player.shutdown();
    }
}

impl MusicEngine {
    fn notify(&self, domains: &[LibraryDomain]) {
        let _ = self.dispatch.send(DispatchMsg::Library(domains.to_vec()));
    }

    fn request_scan(&self, kind: ScanKind) -> R<()> {
        if !self.scan_gate.request(kind) {
            return Ok(());
        }
        let library = self.library.clone();
        let tx = self.dispatch.clone();
        let gate = self.scan_gate.clone();
        let player = self.player.sender();
        let spawned = std::thread::Builder::new()
            .name("lecteur-analyse".into())
            .spawn(move || run_scans(&library, &gate, kind, &tx, &player));
        if let Err(e) = spawned {
            self.scan_gate.release();
            return Err(CoreError::Io(e).into());
        }
        Ok(())
    }

    /// Identifiants des morceaux d'une collection, dans l'ordre de lecture
    /// (numéros de disque et de piste pour un album, ordre de la playlist…).
    /// Lit toute une liste, depuis le début ou en aléatoire.
    fn play_all(&self, ids: Vec<i64>, shuffle: bool) -> R<()> {
        let start = if shuffle && !ids.is_empty() {
            rand::Rng::gen_range(&mut rand::thread_rng(), 0..ids.len())
        } else {
            0
        };
        self.play_tracks(ids, start as u32, shuffle)
    }

    fn collection_ids(&self, collection: &TrackSet) -> R<Vec<i64>> {
        let tracks = match collection {
            TrackSet::Album { key } => self.library.album_tracks(key)?,
            TrackSet::Artiste { name } => self.library.artist_detail(name)?.tracks,
            TrackSet::Genre { name } => self.library.genre_tracks(name)?,
            TrackSet::Dossier { path } => self.library.folder_tracks_recursive(path)?,
            TrackSet::Playlist { id } => self.library.playlist_tracks(*id)?,
            TrackSet::Intelligente { kind } => self.library.smart_playlist(*kind)?,
        };
        if tracks.is_empty() {
            return Err(CoreError::Invalid(crate::i18n::t("no_track_in_selection").into()).into());
        }
        Ok(tracks.into_iter().map(|t| t.id).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{OutputRequest, PreparedOutput};

    struct Android;

    impl PlatformBridge for Android {
        fn prepare_output(&self, _: OutputRequest) -> PreparedOutput {
            PreparedOutput::neutral()
        }
    }

    #[derive(Default)]
    struct Journal(Mutex<Vec<EngineEvent>>);

    impl EngineListener for Journal {
        fn on_event(&self, event: EngineEvent) {
            self.0.lock().push(event);
        }
    }

    impl Journal {
        /// Attend la fin d'une analyse et renvoie tout ce qui a été annoncé.
        fn wait_scan(&self) -> (Vec<EngineEvent>, ScanSummary) {
            let start = Instant::now();
            loop {
                let mut v = self.0.lock();
                if let Some(EngineEvent::AnalyseTerminee { summary }) =
                    v.iter().find(|e| matches!(e, EngineEvent::AnalyseTerminee { .. })).cloned()
                {
                    return (std::mem::take(&mut *v), summary);
                }
                drop(v);
                assert!(start.elapsed() < Duration::from_secs(10), "analyse sans fin");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn reloads(events: &[EngineEvent]) -> usize {
        events.iter().filter(|e| matches!(e, EngineEvent::BibliothequeModifiee { .. })).count()
    }

    #[test]
    fn verification_au_lancement_discrete() {
        let tmp = tempfile::tempdir().unwrap();
        let music = tmp.path().join("musique");
        std::fs::create_dir_all(&music).unwrap();
        std::fs::write(music.join("a.opus"), b"x").unwrap();
        let journal = Arc::new(Journal::default());
        let config = EngineConfig {
            data_dir: tmp.path().join("d").to_string_lossy().into_owned(),
            cache_dir: tmp.path().join("c").to_string_lossy().into_owned(),
            caps: Default::default(),
        };
        let e = MusicEngine::new(config, Arc::new(Android), journal.clone()).unwrap();
        // Aucun dossier choisi : rien à faire.
        e.scan_quietly().unwrap();
        assert!(!e.is_scanning());
        e.set_library_folders(vec![music.to_string_lossy().into_owned()]).unwrap();
        e.scan_quietly().unwrap();
        let (events, s) = journal.wait_scan();
        assert_eq!((s.added, s.quiet), (1, true));
        assert_eq!(reloads(&events), 1);
        // Rien de nouveau : l'écran n'est pas rechargé, aucune progression.
        e.scan_quietly().unwrap();
        let (events, s) = journal.wait_scan();
        assert_eq!((s.added, s.total, s.quiet), (0, 1, true));
        assert_eq!(reloads(&events), 0);
        assert!(!events.iter().any(|e| matches!(e, EngineEvent::AnalyseProgression { .. })));
        // Demandée par l'utilisateur, l'analyse est toujours annoncée.
        e.start_scan(false).unwrap();
        let (events, s) = journal.wait_scan();
        assert!(!s.quiet);
        assert_eq!(reloads(&events), 1);
        assert!(events.iter().any(|e| matches!(e, EngineEvent::AnalyseProgression { .. })));
        e.shutdown();
    }

    #[test]
    fn rythme_des_ajouts_pendant_l_analyse() {
        let t0 = Instant::now();
        let mut p = GrowthPace::new(t0);
        let shown: Vec<u64> = (0..200).filter(|s| p.is_due(t0 + Duration::from_secs(*s))).collect();
        assert_eq!(shown, vec![1, 3, 7, 15, 31, 61, 91, 121, 151, 181]);
    }
}
