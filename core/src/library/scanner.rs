//! Analyse incrémentale des dossiers de musique, multi-thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use rusqlite::params;
use walkdir::WalkDir;

use super::db::Db;
use super::metadata::{scan_cue, scan_file, ScanContext, ScannedTrack};
use super::models::ScanSummary;
use crate::demux::cue::{self, CueSheet};
use crate::error::Result;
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

enum Job {
    File { path: PathBuf, mtime: i64, size: i64 },
    Cue { sheet: CueSheet, path: PathBuf, mtime: i64, size: i64 },
}

/// Ensemble des fichiers trouvés sur le disque.
struct Found {
    files: Vec<(PathBuf, i64, i64)>,
    cues: Vec<(PathBuf, i64)>,
}

fn collect(roots: &[String], cancel: &AtomicBool) -> Found {
    let mut found = Found {
        files: Vec::new(),
        cues: Vec::new(),
    };
    for root in roots {
        let walker = WalkDir::new(root).follow_links(true).into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.depth() > 0 && name.starts_with('.') {
                return false;
            }
            if e.file_type().is_dir() && e.path().join(".nomedia").exists() {
                return false;
            }
            true
        });
        for entry in walker.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return found;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if is_audio_path(p) {
                if let Ok(md) = entry.metadata() {
                    let (m, s) = file_stamp(&md);
                    found.files.push((p.to_path_buf(), m, s));
                }
            } else if is_cue(p) {
                if let Ok(md) = entry.metadata() {
                    found.cues.push((p.to_path_buf(), file_stamp(&md).0));
                }
            }
        }
    }
    found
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
    sort_album = excluded.sort_album, mtime = excluded.mtime, size = excluded.size";

fn write_batch(db: &Db, batch: &[ScannedTrack], now: i64) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let mut c = db.write.lock();
    let tx = c.transaction()?;
    {
        let mut st = tx.prepare_cached(UPSERT)?;
        for t in batch {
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

/// Lance l'analyse. `full` force la relecture de tous les fichiers.
pub fn scan(
    db: &Db,
    roots: &[String],
    full: bool,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u32, u32, &str) + Sync),
) -> Result<ScanSummary> {
    let started = Instant::now();
    let found = collect(roots, cancel);

    // Feuilles CUE : fichier audio → feuille.
    let audio_set: HashSet<PathBuf> = found.files.iter().map(|(p, _, _)| p.clone()).collect();
    let mut cue_for: HashMap<PathBuf, (CueSheet, i64)> = HashMap::new();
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
        }
    }

    // État actuel de la base.
    let mut existing: HashMap<(String, i64), (i64, i64)> = HashMap::new();
    {
        let c = db.read.lock();
        let mut st = c.prepare("SELECT path, cue_index, mtime, size FROM tracks")?;
        let rows = st.query_map([], |r| {
            Ok(((r.get::<_, String>(0)?, r.get::<_, i64>(1)?), (r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))
        })?;
        for row in rows.flatten() {
            existing.insert(row.0, row.1);
        }
    }

    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let mut jobs = Vec::new();
    for (path, mtime, size) in &found.files {
        let key_path = path.to_string_lossy().into_owned();
        if let Some((sheet, cue_mtime)) = cue_for.get(path) {
            let stamp = (*mtime).max(*cue_mtime);
            let count = sheet.tracks.iter().filter(|t| &t.file == path).count() as i64;
            let mut up_to_date = !full && count > 0;
            for i in 1..=count {
                seen.insert((key_path.clone(), i));
                match existing.get(&(key_path.clone(), i)) {
                    Some((m, s)) if *m == stamp && s == size => {}
                    _ => up_to_date = false,
                }
            }
            // Les numéros CUE peuvent ne pas être contigus : on les recense tous.
            for t in sheet.tracks.iter().filter(|t| &t.file == path) {
                seen.insert((key_path.clone(), t.number as i64));
            }
            if !up_to_date {
                jobs.push(Job::Cue {
                    sheet: sheet.clone(),
                    path: path.clone(),
                    mtime: stamp,
                    size: *size,
                });
            }
        } else {
            seen.insert((key_path.clone(), 0));
            let fresh = matches!(existing.get(&(key_path, 0)), Some((m, s)) if m == mtime && s == size);
            if full || !fresh {
                jobs.push(Job::File {
                    path: path.clone(),
                    mtime: *mtime,
                    size: *size,
                });
            }
        }
    }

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
                let (res, name) = match job {
                    Job::File { path, mtime, size } => (
                        scan_file(path, *mtime, *size, ctx).map(|t| vec![t]),
                        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    ),
                    Job::Cue { sheet, path, mtime, size } => (
                        scan_cue(sheet, path, *mtime, *size, ctx),
                        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    ),
                };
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
        let mut batch = Vec::with_capacity(200);
        for v in rx.iter() {
            for t in v {
                if existing.contains_key(&(t.path.clone(), t.cue_index as i64)) {
                    updated += 1;
                } else {
                    added += 1;
                }
                batch.push(t);
            }
            if batch.len() >= 200 {
                write_batch(db, &batch, now)?;
                batch.clear();
            }
        }
        write_batch(db, &batch, now)?;
        Ok(())
    })?;

    // Suppression des entrées disparues (sauf si l'analyse a été annulée).
    let mut removed = 0u32;
    if !cancel.load(Ordering::Relaxed) {
        let gone: Vec<(String, i64)> = existing.keys().filter(|k| !seen.contains(*k)).cloned().collect();
        if !gone.is_empty() {
            let mut c = db.write.lock();
            let tx = c.transaction()?;
            {
                let mut st = tx.prepare("DELETE FROM tracks WHERE path = ?1 AND cue_index = ?2")?;
                for (p, i) in &gone {
                    removed += st.execute(params![p, i])? as u32;
                }
            }
            tx.commit()?;
        }
    }

    let total_rows: i64 = db
        .read
        .lock()
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))?;
    Ok(ScanSummary {
        added,
        updated,
        removed,
        total: total_rows as u32,
        errors: errors.load(Ordering::Relaxed) as u32,
        duration_ms: started.elapsed().as_millis() as i64,
    })
}
