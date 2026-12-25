//! Analyse incrémentale des dossiers de musique, multi-thread.
//!
//! Rien n'est jamais effacé de la base. Un fichier disparu est marqué absent
//! (masqué) et revient avec ses favoris, compteurs et playlists ; un fichier
//! déplacé garde sa ligne. Sous un dossier illisible (carte SD retirée), ou
//! vide alors que la base y connaît des morceaux, rien n'est touché : le
//! dossier est seulement signalé.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::params;
use walkdir::WalkDir;

use super::artwork::is_image_path;
use super::compilations;
use super::db::{merge_tracks, Db};
use super::metadata::{scan_cue, scan_file, scan_split, ScanContext, ScannedTrack};
use super::models::ScanSummary;
use crate::demux::cue::{self, CueSheet};
use crate::error::{CoreError, Result};
use crate::util::now_ms;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "m4a", "mp4", "m4b", "alac", "aac", "adts", "mp3", "mp2", "mpga", "ogg", "oga", "opus",
    "spx", "wav", "wave", "w64", "bwf", "rf64", "aif", "aiff", "aifc", "caf", "wv", "ape", "dsf",
    "dff", "mpc", "mp+", "mpp", "wma", "asf", "ac3", "ec3", "eac3", "ac4", "thd", "mlp", "truehd",
    "dts", "dtshd", "dtsma", "mka", "mkv", "webm", "tta", "tak", "amr", "awb", "3gp", "au", "snd",
    "shn", "ofr", "ofs", "ra", "voc",
];

pub fn is_audio_path(p: &Path) -> bool {
    p.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_lowercase();
            AUDIO_EXTENSIONS.contains(&e.as_str())
        })
        .unwrap_or(false)
}

/// Stockage amovible (carte SD) : `/storage/XXXX-XXXX/…` hors mémoire
/// interne émulée.
fn is_removable(root: &str) -> bool {
    root.starts_with("/storage/") && !root.starts_with("/storage/emulated") && !root.starts_with("/storage/self")
}

fn is_cue(p: &Path) -> bool {
    p.extension()
        .map(|e| e.to_string_lossy().eq_ignore_ascii_case("cue"))
        .unwrap_or(false)
}

fn file_stamp(md: &std::fs::Metadata) -> (i64, i64) {
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (mtime, md.len() as i64)
}

/// Dernier changement d'une image (ms) : date de modification ou, si elle
/// est plus récente, date de copie (une image copiée garde souvent son
/// ancienne date de modification).
fn change_stamp(md: &std::fs::Metadata) -> i64 {
    let ms = |t: std::io::Result<SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    };
    #[cfg(unix)]
    let copied = {
        use std::os::unix::fs::MetadataExt;
        md.ctime() * 1000 + md.ctime_nsec() / 1_000_000
    };
    #[cfg(not(unix))]
    let copied = ms(md.created());
    ms(md.modified()).max(copied)
}

enum Job {
    File { path: PathBuf, mtime: i64, size: i64 },
    /// Feuille CUE. `split` : chaque piste a déjà son fichier.
    Cue { sheet: CueSheet, split: bool, path: PathBuf, mtime: i64, size: i64 },
}

impl Job {
    fn path(&self) -> &Path {
        match self {
            Job::File { path, .. } | Job::Cue { path, .. } => path,
        }
    }

    fn run(&self, ctx: &ScanContext) -> Result<Vec<ScannedTrack>> {
        match self {
            Job::File { path, mtime, size } => scan_file(path, *mtime, *size, ctx).map(|t| vec![t]),
            Job::Cue { sheet, split: true, path, mtime, size } => {
                scan_split(sheet, path, *mtime, *size, ctx).map(|t| vec![t])
            }
            Job::Cue { sheet, path, mtime, size, .. } => scan_cue(sheet, path, *mtime, *size, ctx),
        }
    }
}

/// Ce qu'il faut analyser, et comment en suivre le déroulement.
pub struct Request<'a> {
    pub roots: &'a [String],
    /// Dossiers choisis à lire malgré leur fichier `.nomedia`.
    pub unhidden: &'a [String],
    /// Relire tous les fichiers.
    pub full: bool,
    pub cancel: &'a AtomicBool,
    /// Fichiers lus, total, nom du dernier.
    pub progress: &'a (dyn Fn(u32, u32, &str) + Sync),
    /// Des morceaux viennent d'être enregistrés : ils peuvent être affichés
    /// sans attendre la fin.
    pub saved: &'a dyn Fn(),
}

/// Conséquences d'une analyse hors de la base, même si elle échoue.
#[derive(Default)]
pub struct Changes {
    /// Clés de pochette des morceaux ajoutés ou relus.
    pub art_keys: HashSet<String>,
    /// Dernier changement (ms) des images de chaque dossier.
    pub images: HashMap<String, i64>,
    /// Morceaux dont le fichier a changé de place : ancien identifiant,
    /// identifiant actuel (souvent le même).
    pub moved: Vec<(i64, i64)>,
}

/// Ensemble des fichiers trouvés sur le disque.
#[derive(Default)]
struct Found {
    files: Vec<(PathBuf, i64, i64)>,
    cues: Vec<(PathBuf, i64)>,
    images: Vec<PathBuf>,
    /// Dossiers illisibles, et dossiers racines sans aucun fichier audio :
    /// rien ne prouve que les morceaux connus y ont été supprimés.
    doubtful: Vec<PathBuf>,
    /// Dossiers racines écartés à cause de leur fichier `.nomedia`.
    hidden: Vec<String>,
}

fn collect(req: &Request) -> Found {
    let (roots, cancel) = (req.roots, req.cancel);
    let mut found = Found::default();
    // Un dossier choisi peut en contenir un autre : chaque fichier une fois.
    let mut known: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        let mut audio_files = 0usize;
        let unhidden = req.unhidden.contains(root);
        if !unhidden && Path::new(root).join(".nomedia").exists() {
            found.hidden.push(root.clone());
        }
        let walker = WalkDir::new(root).follow_links(true).into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.depth() > 0 && name.starts_with('.') {
                return false;
            }
            let chosen = unhidden && e.depth() == 0;
            if !chosen && e.file_type().is_dir() && e.path().join(".nomedia").exists() {
                return false;
            }
            true
        });
        for entry in walker {
            if cancel.load(Ordering::Relaxed) {
                return found;
            }
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    log::warn!("lecture impossible pendant l'analyse : {e}");
                    found.doubtful.push(e.path().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(root)));
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let audio = is_audio_path(p);
            audio_files += audio as usize;
            if !(audio || is_cue(p) || is_image_path(p)) || !known.insert(p.to_path_buf()) {
                continue;
            }
            if audio {
                match entry.metadata() {
                    Ok(md) => {
                        let (m, s) = file_stamp(&md);
                        found.files.push((p.to_path_buf(), m, s));
                    }
                    Err(_) => found.doubtful.push(p.to_path_buf()),
                }
            } else if is_cue(p) {
                if let Ok(md) = entry.metadata() {
                    found.cues.push((p.to_path_buf(), file_stamp(&md).0));
                }
            } else {
                found.images.push(p.to_path_buf());
            }
        }
        if audio_files == 0 {
            found.doubtful.push(PathBuf::from(root));
        }
    }
    found
}

impl Found {
    /// Dernier changement des images de chaque dossier de musique. Les
    /// autres images (photos) ne sont pas consultées.
    fn image_stamps(&self) -> HashMap<String, i64> {
        let music: HashSet<&Path> = self.files.iter().filter_map(|(p, _, _)| p.parent()).collect();
        let mut stamps = HashMap::new();
        for p in &self.images {
            let Some(dir) = p.parent().filter(|d| music.contains(d)) else { continue };
            if let Ok(md) = std::fs::metadata(p) {
                let stamp = stamps.entry(dir.to_string_lossy().into_owned()).or_insert(0);
                *stamp = change_stamp(&md).max(*stamp);
            }
        }
        stamps
    }
}

/// Identité d'un morceau : chemin et numéro de piste CUE (0 : fichier entier).
type Key = (String, i64);

/// Morceau déjà connu de la base.
struct Known {
    id: i64,
    mtime: i64,
    size: i64,
    absent: bool,
}

/// Morceau de la base dont le fichier n'est plus là : peut-être l'ancien
/// emplacement d'un fichier « nouveau ».
struct Missing {
    id: i64,
    mtime: i64,
    title: String,
    artist: String,
    album: String,
    filename: String,
}

/// Lignes de la base à reprendre au lieu d'en créer de nouvelles : favoris,
/// compteurs, playlists et file enregistrée suivent le fichier.
#[derive(Default)]
struct Relinks {
    /// Nouvelle identité → ligne d'un morceau dont la feuille CUE a changé
    /// de sens.
    renumbered: HashMap<Key, i64>,
    /// Fichiers disparus, par (taille, durée, numéro CUE).
    missing: HashMap<(i64, i64, i64), Vec<Missing>>,
    done: HashSet<i64>,
}

impl Relinks {
    fn load_missing(&mut self, db: &Db, ids: &HashSet<i64>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let c = db.read.lock();
        let mut st = c.prepare(
            "SELECT id, size, duration_ms, cue_index, mtime, title, artist, album, filename FROM tracks
             WHERE size > 0 ORDER BY favorite DESC, play_count DESC, id",
        )?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if ids.contains(&id) {
                self.missing.entry((r.get(1)?, r.get(2)?, r.get(3)?)).or_default().push(Missing {
                    id,
                    mtime: r.get(4)?,
                    title: r.get(5)?,
                    artist: r.get(6)?,
                    album: r.get(7)?,
                    filename: r.get(8)?,
                });
            }
        }
        Ok(())
    }

    /// Ligne à reprendre pour le morceau `t`, inconnu de la base. Un fichier
    /// déplacé garde sa taille, sa durée et ses étiquettes. Sans étiquettes,
    /// son titre change avec son nom : sa date le désigne alors, si un seul
    /// fichier disparu correspond.
    fn take(&mut self, t: &ScannedTrack) -> Option<i64> {
        let id = self.renumbered.remove(&(t.path.clone(), t.cue_index as i64)).or_else(|| {
            let list = self.missing.get_mut(&(t.size, t.duration_ms, t.cue_index as i64))?;
            let same = |m: &Missing| m.title == t.title && m.artist == t.artist && m.album == t.album;
            let dated = |m: &Missing| {
                t.untagged && t.mtime > 0 && m.mtime == t.mtime && m.artist.is_empty() && m.album.is_empty()
            };
            let i = list
                .iter()
                .position(|m| same(m) && m.filename == t.filename)
                .or_else(|| list.iter().position(same))
                .or_else(|| {
                    let mut hits = list.iter().enumerate().filter(|(_, m)| dated(m)).map(|(i, _)| i);
                    hits.next().filter(|_| hits.next().is_none())
                })?;
            Some(list.remove(i).id)
        })?;
        self.done.insert(id);
        Some(id)
    }
}

const UPSERT: &str = "INSERT INTO tracks (
    path, cue_index, folder, filename, title, artist, album, album_artist, genre, composer,
    year, track_no, disc_no, duration_ms, start_ms, end_ms, codec, codec_label, container,
    sample_rate, bits, bitrate, channels, channel_layout, lossless, hires, immersive, dsd,
    rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, has_art, art_key, has_lyrics,
    album_key, sort_title, sort_artist, sort_album, mtime, size, date_added)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19,
    ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36, ?37,
    ?38, ?39, ?40, ?41, ?42)
ON CONFLICT(path, cue_index) DO UPDATE SET
    folder = excluded.folder, filename = excluded.filename, title = excluded.title,
    artist = excluded.artist, album = excluded.album, album_artist = excluded.album_artist,
    genre = excluded.genre, composer = excluded.composer, year = excluded.year,
    track_no = excluded.track_no, disc_no = excluded.disc_no, duration_ms = excluded.duration_ms,
    start_ms = excluded.start_ms, end_ms = excluded.end_ms, codec = excluded.codec,
    codec_label = excluded.codec_label, container = excluded.container,
    sample_rate = excluded.sample_rate, bits = excluded.bits, bitrate = excluded.bitrate,
    channels = excluded.channels, channel_layout = excluded.channel_layout,
    lossless = excluded.lossless, hires = excluded.hires, immersive = excluded.immersive,
    dsd = excluded.dsd, rg_track_gain = excluded.rg_track_gain,
    rg_track_peak = excluded.rg_track_peak, rg_album_gain = excluded.rg_album_gain,
    rg_album_peak = excluded.rg_album_peak, has_art = excluded.has_art,
    art_key = excluded.art_key, has_lyrics = excluded.has_lyrics, album_key = excluded.album_key,
    sort_title = excluded.sort_title, sort_artist = excluded.sort_artist,
    sort_album = excluded.sort_album, mtime = excluded.mtime, size = excluded.size,
    absent = 0";

/// Morceaux lus, en attente d'écriture. `relink` : ligne existante à
/// reprendre sous la nouvelle identité.
type Batch = Vec<(ScannedTrack, Option<i64>)>;

fn write_batch(db: &Db, batch: &Batch, now: i64) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let mut c = db.write.lock();
    let tx = c.transaction()?;
    {
        let mut st = tx.prepare_cached(UPSERT)?;
        for (t, relink) in batch {
            if let Some(id) = relink {
                tx.execute(
                    "UPDATE tracks SET path = ?1, cue_index = ?2 WHERE id = ?3",
                    params![t.path, t.cue_index as i64, id],
                )?;
            }
            let f = |v: Option<f32>| v.map(|x| x as f64);
            st.execute(params![
                t.path,
                t.cue_index as i64,
                t.folder,
                t.filename,
                t.title,
                t.artist,
                t.album,
                t.album_artist,
                t.genre,
                t.composer,
                t.year as i64,
                t.track_no as i64,
                t.disc_no as i64,
                t.duration_ms,
                t.start_ms,
                t.end_ms,
                t.codec,
                t.codec_label,
                t.container,
                t.sample_rate as i64,
                t.bits as i64,
                t.bitrate as i64,
                t.channels as i64,
                t.channel_layout,
                t.lossless as i64,
                t.hires as i64,
                t.immersive,
                t.dsd as i64,
                f(t.rg.track_gain),
                f(t.rg.track_peak),
                f(t.rg.album_gain),
                f(t.rg.album_peak),
                t.has_art as i64,
                t.art_key,
                t.has_lyrics as i64,
                t.album_key,
                t.sort_title,
                t.sort_artist,
                t.sort_album,
                t.mtime,
                t.size,
                now,
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Reporte les favoris, écoutes et playlists d'un morceau absent sur une
/// copie identique restée présente (taille, durée et étiquettes égales) :
/// musique copiée ailleurs avant le retrait de son ancien dossier.
fn adopt_copies(conn: &rusqlite::Connection) -> Result<Vec<(i64, i64)>> {
    let pairs: Vec<(i64, i64)> = conn
        .prepare(
            "SELECT a.id, MIN(p.id) FROM tracks a JOIN present_tracks p
                 ON p.size = a.size AND p.duration_ms = a.duration_ms AND p.cue_index = a.cue_index
                 AND p.title = a.title AND p.artist = a.artist AND p.album = a.album
             WHERE a.absent = 1 AND a.size > 0 AND (a.favorite = 1 OR a.play_count > 0
                 OR EXISTS (SELECT 1 FROM playlist_items i WHERE i.track_id = a.id))
             GROUP BY a.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (from, to) in &pairs {
        merge_tracks(conn, *from, *to)?;
    }
    Ok(pairs)
}

/// Morceaux enregistrés ensemble, au plus : une base occupée moins souvent.
const BATCH: usize = 200;
/// Attente maximale avant d'enregistrer un lot incomplet (carte SD lente).
const BATCH_DELAY: Duration = Duration::from_millis(1500);

/// Lance l'analyse.
pub fn scan(db: &Db, req: &Request, changes: &mut Changes) -> Result<ScanSummary> {
    let Request { roots, full, cancel, progress, saved, .. } = *req;
    let started = Instant::now();
    let found = collect(req);
    changes.images = found.image_stamps();

    // Feuilles CUE : fichier audio → feuille.
    let audio_set: HashSet<PathBuf> = found.files.iter().map(|(p, _, _)| p.clone()).collect();
    let mut cue_for: HashMap<PathBuf, (CueSheet, i64)> = HashMap::new();
    let mut split_sheets: Vec<CueSheet> = Vec::new();
    for (cue_path, cue_mtime) in &found.cues {
        let Ok(bytes) = std::fs::read(cue_path) else { continue };
        let text = cue::decode_text(&bytes);
        let dir = cue_path.parent().unwrap_or(Path::new("/"));
        if let Some(sheet) = cue::parse(&text, dir) {
            let files: HashSet<PathBuf> = sheet.tracks.iter().map(|t| t.file.clone()).collect();
            for f in files {
                if audio_set.contains(&f) {
                    cue_for.insert(f, (sheet.clone(), *cue_mtime));
                }
            }
            if cue::is_split(&sheet) {
                split_sheets.push(sheet);
            }
        }
    }

    // État actuel de la base.
    let mut existing: HashMap<Key, Known> = HashMap::new();
    {
        let c = db.read.lock();
        let mut st = c.prepare("SELECT path, cue_index, id, mtime, size, absent FROM tracks")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let known = Known {
                id: r.get(2)?,
                mtime: r.get(3)?,
                size: r.get(4)?,
                absent: r.get::<_, i64>(5)? != 0,
            };
            existing.insert((r.get(0)?, r.get(1)?), known);
        }
    }

    let mut seen: HashSet<Key> = HashSet::new();
    let mut jobs = Vec::new();
    for (path, mtime, size) in &found.files {
        let key_path = path.to_string_lossy().into_owned();
        let fresh = |i: i64, stamp: i64| {
            matches!(existing.get(&(key_path.clone(), i)), Some(k) if k.mtime == stamp && k.size == *size)
        };
        if let Some((sheet, cue_mtime)) = cue_for.get(path) {
            let stamp = (*mtime).max(*cue_mtime);
            let split = cue::is_split(sheet);
            let numbers: Vec<i64> = if split {
                vec![0]
            } else {
                cue::tracks_of(sheet, path).into_iter().map(|(_, n)| n as i64).collect()
            };
            let up_to_date = !full && numbers.iter().all(|n| fresh(*n, stamp));
            seen.extend(numbers.into_iter().map(|n| (key_path.clone(), n)));
            if !up_to_date {
                jobs.push(Job::Cue {
                    sheet: sheet.clone(),
                    split,
                    path: path.clone(),
                    mtime: stamp,
                    size: *size,
                });
            }
        } else {
            let fresh = fresh(0, *mtime);
            seen.insert((key_path, 0));
            if full || !fresh {
                jobs.push(Job::File {
                    path: path.clone(),
                    mtime: *mtime,
                    size: *size,
                });
            }
        }
    }

    // Morceaux connus dont le fichier n'est plus là, sauf sous un dossier
    // douteux.
    let mut unavailable: BTreeSet<String> = BTreeSet::new();
    let mut gone: HashSet<i64> = HashSet::new();
    let mut missing: HashSet<i64> = HashSet::new();
    for (key, k) in existing.iter().filter(|(key, _)| !seen.contains(*key)) {
        let path = Path::new(&key.0);
        if k.absent {
            missing.insert(k.id);
        } else if let Some(d) = found.doubtful.iter().find(|d| path.starts_with(d)) {
            unavailable.insert(d.to_string_lossy().into_owned());
        } else {
            gone.insert(k.id);
            missing.insert(k.id);
        }
    }

    // Albums déjà découpés : une version antérieure rattachait ces morceaux à
    // la feuille (numéro de piste, parfois dans le fichier précédent) ; ils
    // redeviennent des fichiers entiers.
    let mut relinks = Relinks::default();
    let mut merges: Vec<(i64, i64)> = Vec::new();
    for sheet in &split_sheets {
        for t in &sheet.tracks {
            let target = (t.file.to_string_lossy().into_owned(), 0);
            if !seen.contains(&target) {
                continue;
            }
            for f in &sheet.tracks {
                let old = existing.get(&(f.file.to_string_lossy().into_owned(), t.number as i64));
                let Some(old) = old.filter(|k| missing.contains(&k.id)) else { continue };
                missing.remove(&old.id);
                if let Some(id) = existing.get(&target).map(|k| k.id).or(relinks.renumbered.get(&target).copied()) {
                    merges.push((old.id, id));
                } else {
                    relinks.renumbered.insert(target.clone(), old.id);
                }
            }
        }
    }
    relinks.load_missing(db, &missing)?;

    let total = jobs.len() as u32;
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let errors = AtomicUsize::new(0);
    let ctx = ScanContext::new();
    let (tx, rx) = crossbeam_channel::bounded::<Vec<ScannedTrack>>(256);
    // Les cartes SD supportent mal les accès aléatoires simultanés : deux
    // lectures parallèles suffisent ; quatre sur la mémoire interne.
    let removable = roots.iter().any(|r| is_removable(r));
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, if removable { 2 } else { 4 });
    let now = now_ms();
    let mut added = 0u32;
    let mut updated = 0u32;

    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..workers {
            let tx = tx.clone();
            let jobs = &jobs;
            let next = &next;
            let done = &done;
            let errors = &errors;
            let ctx = &ctx;
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(i) else { break };
                let name = job.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                // Un fichier qui fait paniquer un lecteur d'étiquettes compte
                // comme une erreur : il n'arrête pas l'analyse.
                let res = std::panic::catch_unwind(AssertUnwindSafe(|| job.run(ctx)))
                    .unwrap_or_else(|_| Err(CoreError::Metadata(name.clone())));
                let d = done.fetch_add(1, Ordering::Relaxed) as u32 + 1;
                progress(d, total, &name);
                match res {
                    Ok(v) => {
                        if tx.send(v).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                        log::warn!("analyse impossible de {name} : {e}");
                    }
                }
            });
        }
        drop(tx);
        // Possédé ici : si l'écriture échoue (stockage plein), il est libéré
        // en sortant et les lecteurs, au lieu d'attendre une place, s'arrêtent.
        let rx = rx;
        let mut batch: Batch = Vec::with_capacity(BATCH);
        let mut written = Instant::now();
        let mut created: HashSet<Key> = HashSet::new();
        for v in rx.iter() {
            for t in v {
                let key = (t.path.clone(), t.cue_index as i64);
                let relink = match existing.get(&key) {
                    // Les morceaux revenus sont comptés plus bas.
                    Some(k) => {
                        updated += !k.absent as u32;
                        None
                    }
                    None if !created.insert(key) => None,
                    None => {
                        let old = relinks.take(&t);
                        if old.is_some() {
                            updated += 1;
                        } else {
                            added += 1;
                        }
                        old
                    }
                };
                changes.art_keys.insert(t.art_key.clone());
                batch.push((t, relink));
            }
            if batch.len() >= BATCH || (!batch.is_empty() && written.elapsed() >= BATCH_DELAY) {
                write_batch(db, &batch, now)?;
                batch.clear();
                written = Instant::now();
                saved();
            }
        }
        write_batch(db, &batch, now)?;
        Ok(())
    })?;

    // Fichiers revenus, fichiers disparus (sauf si l'analyse a été annulée).
    let mut removed = 0u32;
    if !cancel.load(Ordering::Relaxed) {
        let merged: HashSet<i64> = merges.iter().map(|(from, _)| *from).collect();
        let mut c = db.write.lock();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("UPDATE tracks SET absent = ?1 WHERE id = ?2")?;
            for k in existing.iter().filter(|(key, k)| k.absent && seen.contains(*key)).map(|(_, k)| k) {
                added += st.execute(params![0, k.id])? as u32;
            }
            for id in gone.iter().filter(|id| !relinks.done.contains(id)) {
                st.execute(params![1, id])?;
                removed += !merged.contains(id) as u32;
            }
        }
        for (from, to) in &merges {
            merge_tracks(&tx, *from, *to)?;
        }
        let adopted = adopt_copies(&tx)?;
        changes.art_keys.extend(compilations::regroup(&tx)?);
        tx.commit()?;
        changes.moved = merges.into_iter().chain(adopted).collect();
    }

    changes.moved.extend(relinks.done.iter().map(|id| (*id, *id)));

    let total_rows: i64 = db
        .read
        .lock()
        .query_row("SELECT COUNT(*) FROM present_tracks", [], |r| r.get(0))?;
    Ok(ScanSummary {
        added,
        updated,
        removed,
        total: total_rows as u32,
        errors: errors.load(Ordering::Relaxed) as u32,
        duration_ms: started.elapsed().as_millis() as i64,
        // Un dossier masqué n'est pas illisible : il a son propre message.
        unavailable: unavailable.into_iter().filter(|d| !found.hidden.contains(d)).collect(),
        hidden: found.hidden,
        quiet: false,
    })
}
