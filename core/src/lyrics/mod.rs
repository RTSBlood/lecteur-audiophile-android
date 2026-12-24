//! Paroles synchronisées : fichiers `.lrc` (y compris LRC enrichi mot à mot),
//! paroles intégrées (SYLT, USLT, ©lyr, LYRICS) et synchronisation.

pub mod id3;
pub mod lrc;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub use lrc::parse_lrc;

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricWord {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricsData {
    pub synced: bool,
    /// Synchronisation mot à mot disponible (karaoké).
    pub word_synced: bool,
    pub lines: Vec<LyricLine>,
    pub source: String,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// Position dans les paroles pour un instant donné.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricCursor {
    /// Ligne active (−1 avant la première).
    pub line: i32,
    /// Mot actif dans la ligne (−1 si aucun).
    pub word: i32,
    /// Progression dans le mot actif (0 à 1).
    pub word_progress: f32,
    /// Progression dans la ligne active (0 à 1).
    pub line_progress: f32,
}

/// Calcule la ligne et le mot actifs (recherche dichotomique).
pub fn cursor(data: &LyricsData, position_ms: i64) -> LyricCursor {
    let none = LyricCursor {
        line: -1,
        word: -1,
        word_progress: 0.0,
        line_progress: 0.0,
    };
    if !data.synced || data.lines.is_empty() {
        return none;
    }
    let idx = data.lines.partition_point(|l| l.start_ms <= position_ms);
    if idx == 0 {
        return none;
    }
    let li = idx - 1;
    let line = &data.lines[li];
    let span = (line.end_ms - line.start_ms).max(1);
    let line_progress = ((position_ms - line.start_ms) as f32 / span as f32).clamp(0.0, 1.0);
    let mut word = -1;
    let mut word_progress = 0.0;
    if !line.words.is_empty() {
        let wi = line.words.partition_point(|w| w.start_ms <= position_ms);
        if wi > 0 {
            let w = &line.words[wi - 1];
            word = (wi - 1) as i32;
            let ws = (w.end_ms - w.start_ms).max(1);
            word_progress = ((position_ms - w.start_ms) as f32 / ws as f32).clamp(0.0, 1.0);
        }
    }
    LyricCursor {
        line: li as i32,
        word,
        word_progress,
        line_progress,
    }
}

fn find_case_insensitive(dir: &Path, wanted: &[String]) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut hits: Vec<(usize, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if let Some(rank) = wanted.iter().position(|w| *w == name) {
            hits.push((rank, e.path()));
        }
    }
    hits.sort_by_key(|(r, _)| *r);
    hits.into_iter().next().map(|(_, p)| p)
}

/// Fichiers de paroles possibles, du meilleur au moins bon. Le booléen : ce
/// fichier porte le nom de la chanson (« Artiste - Titre.lrc »), pas celui du
/// fichier audio.
fn candidates(track: &Path, extra_dir: Option<&Path>, artist: &str, title: &str) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    let stem = track
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let names = vec![format!("{stem}.lrc"), format!("{stem}.txt")];
    if let Some(dir) = track.parent() {
        if let Some(p) = find_case_insensitive(dir, &names) {
            out.push((p, false));
        }
        for sub in LYRIC_SUBDIRS {
            let d = dir.join(sub);
            if d.is_dir() {
                if let Some(p) = find_case_insensitive(&d, &names) {
                    out.push((p, false));
                }
            }
        }
    }
    if let Some(d) = extra_dir {
        if !artist.is_empty() && !title.is_empty() {
            let own = format!("{} - {}.lrc", artist.to_lowercase(), title.to_lowercase());
            if let Some(p) = find_case_insensitive(d, &[own]) {
                out.push((p, true));
            }
        }
        if let Some(p) = find_case_insensitive(d, &names) {
            out.push((p, false));
        }
    }
    out
}

/// Présence de paroles externes (pour l'indicateur en liste).
pub fn has_external_lyrics(track: &Path) -> bool {
    !candidates(track, None, "", "").is_empty()
}

const LYRIC_SUBDIRS: [&str; 4] = ["Lyrics", "lyrics", "Paroles", "paroles"];

/// Noms (en minuscules) des fichiers d'un dossier et de ses sous-dossiers de
/// paroles : lu une seule fois par dossier pendant l'analyse.
pub fn lyric_file_names(dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut add = |d: &Path| {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.ends_with(".lrc") || n.ends_with(".txt") {
                    names.insert(n);
                }
            }
        }
    };
    add(dir);
    for sub in LYRIC_SUBDIRS {
        let d = dir.join(sub);
        if d.is_dir() {
            add(&d);
        }
    }
    names
}

/// Variante de `has_external_lyrics` à partir des noms déjà lus.
pub fn has_lyrics_named(track: &Path, names: &HashSet<String>) -> bool {
    let Some(stem) = track.file_stem().map(|s| s.to_string_lossy().to_lowercase()) else {
        return false;
    };
    names.contains(&format!("{stem}.lrc")) || names.contains(&format!("{stem}.txt"))
}

/// Charge les meilleures paroles disponibles : `.lrc` externe synchronisé,
/// SYLT intégré, texte intégré (analysé comme LRC s'il contient des
/// horodatages), puis texte brut externe.
pub fn load(track: &Path, lyrics_dir: Option<&Path>, artist: &str, title: &str, start_ms: i64) -> Option<LyricsData> {
    let mut plain_external: Option<LyricsData> = None;
    for (p, own) in candidates(track, lyrics_dir, artist, title) {
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let text = crate::demux::cue::decode_text(&bytes);
        let mut d = parse_lrc(&text);
        d.source = crate::i18n::tf(
            "lyrics_file",
            &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()],
        );
        if d.synced {
            // Les paroles d'une seule chanson partent de son début, celles
            // d'un album entier du début du fichier.
            let d = shift(d, if own { 0 } else { start_ms });
            if d.lines.is_empty() {
                continue;
            }
            return Some(d);
        }
        if plain_external.is_none() && !d.lines.is_empty() {
            plain_external = Some(d);
        }
    }
    if let Some(d) = id3::read_sylt(track) {
        return Some(shift(d, start_ms));
    }
    if let Some(text) = crate::library::metadata::embedded_lyrics(track) {
        let mut d = parse_lrc(&text);
        d.source = if d.synced {
            crate::i18n::t("lyrics_embedded_synced").into()
        } else {
            crate::i18n::t("lyrics_embedded").into()
        };
        if d.synced || plain_external.is_none() {
            return Some(shift(d, start_ms));
        }
    }
    plain_external
}

/// Pistes CUE : les paroles trouvées pour le fichier d'album sont horodatées
/// depuis le début du fichier, alors que la position de lecture est relative
/// au début de la piste. On décale et on ne garde que les lignes de la piste.
fn shift(mut d: LyricsData, start_ms: i64) -> LyricsData {
    if start_ms <= 0 || !d.synced {
        return d;
    }
    d.lines = d
        .lines
        .into_iter()
        .filter(|l| l.end_ms > start_ms)
        .map(|mut l| {
            l.start_ms = (l.start_ms - start_ms).max(0);
            l.end_ms = (l.end_ms - start_ms).max(l.start_ms);
            for w in &mut l.words {
                w.start_ms = (w.start_ms - start_ms).max(0);
                w.end_ms = (w.end_ms - start_ms).max(w.start_ms);
            }
            l
        })
        .collect();
    d
}
