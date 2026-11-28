//! Feuilles CUE — portage de `demux/cue.c` de mpv.
//!
//! Permet d'afficher et de lire chaque piste d'un album stocké dans un seul
//! fichier (FLAC/APE/WavPack + .cue).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct CueTrack {
    pub number: u32,
    /// Fichier audio référencé (chemin absolu résolu).
    pub file: PathBuf,
    /// Début en secondes (INDEX 01, sinon INDEX 00).
    pub start: f64,
    pub title: Option<String>,
    pub performer: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CueSheet {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub genre: Option<String>,
    pub date: Option<String>,
    pub tracks: Vec<CueTrack>,
}

/// Décode le texte : UTF-8 (avec ou sans BOM), sinon Windows-1252/Latin-1.
pub fn decode_text(bytes: &[u8]) -> String {
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b
            .iter()
            .map(|&c| match c {
                0x80 => '€',
                0x8C => 'Œ',
                0x92 => '’',
                0x9C => 'œ',
                0x96 => '–',
                0x97 => '—',
                c => c as char,
            })
            .collect(),
    }
}

/// Lit un argument éventuellement entre guillemets.
fn read_arg(s: &str) -> (String, &str) {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => (rest[..end].to_string(), &rest[end + 1..]),
            None => (rest.trim_end().to_string(), ""),
        }
    } else {
        match s.find(char::is_whitespace) {
            Some(end) => (s[..end].to_string(), &s[end..]),
            None => (s.to_string(), ""),
        }
    }
}

/// « mm:ss:ff » (75 trames par seconde) → secondes.
fn parse_msf(s: &str) -> Option<f64> {
    let mut it = s.trim().split(':');
    let m: u64 = it.next()?.parse().ok()?;
    let sec: u64 = it.next()?.parse().ok()?;
    let f: u64 = it.next()?.parse().ok()?;
    if sec >= 60 || f >= 75 {
        return None;
    }
    Some(m as f64 * 60.0 + sec as f64 + f as f64 / 75.0)
}

/// Résout le fichier référencé (insensible à la casse, extension parfois
/// erronée : on accepte un fichier de même nom avec une autre extension audio).
fn resolve_file(dir: &Path, name: &str) -> PathBuf {
    let direct = dir.join(name);
    if direct.exists() {
        return direct;
    }
    let wanted = Path::new(name);
    let stem = wanted
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut same_stem = None;
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.to_lowercase() == lower {
                return e.path();
            }
            let p = e.path();
            let s = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if s == stem && crate::library::scanner::is_audio_path(&p) {
                same_stem = Some(p);
            }
        }
        if let Some(p) = same_stem {
            return p;
        }
    }
    direct
}

pub fn parse(text: &str, base_dir: &Path) -> Option<CueSheet> {
    let mut sheet = CueSheet::default();
    let mut file = PathBuf::new();
    let mut cur: Option<CueTrack> = None;
    let mut index00: Option<f64> = None;

    let finish = |sheet: &mut CueSheet, cur: &mut Option<CueTrack>, index00: &mut Option<f64>| {
        if let Some(mut t) = cur.take() {
            if t.start < 0.0 {
                t.start = index00.unwrap_or(0.0);
            }
            sheet.tracks.push(t);
        }
        *index00 = None;
    };

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = read_arg(line);
        match cmd.to_ascii_uppercase().as_str() {
            "FILE" => {
                finish(&mut sheet, &mut cur, &mut index00);
                let (name, _) = read_arg(rest);
                file = resolve_file(base_dir, &name);
            }
            "TRACK" => {
                finish(&mut sheet, &mut cur, &mut index00);
                let (num, kind) = read_arg(rest);
                if !kind.trim().eq_ignore_ascii_case("AUDIO") {
                    continue;
                }
                cur = Some(CueTrack {
                    number: num.parse().unwrap_or(sheet.tracks.len() as u32 + 1),
                    file: file.clone(),
                    start: -1.0,
                    title: None,
                    performer: None,
                });
            }
            "INDEX" => {
                let (idx, time) = read_arg(rest);
                let (time, _) = read_arg(time);
                let Some(t) = parse_msf(&time) else { continue };
                match idx.parse::<u32>() {
                    Ok(0) => index00 = Some(t),
                    Ok(1) => {
                        if let Some(c) = cur.as_mut() {
                            c.start = t;
                        }
                    }
                    _ => {}
                }
            }
            "TITLE" => {
                let (v, _) = read_arg(rest);
                match cur.as_mut() {
                    Some(c) => c.title = Some(v),
                    None => sheet.title = Some(v),
                }
            }
            "PERFORMER" => {
                let (v, _) = read_arg(rest);
                match cur.as_mut() {
                    Some(c) => c.performer = Some(v),
                    None => sheet.performer = Some(v),
                }
            }
            "REM" => {
                let (key, value) = read_arg(rest);
                let (value, _) = read_arg(value);
                match key.to_ascii_uppercase().as_str() {
                    "GENRE" => sheet.genre = Some(value),
                    "DATE" => sheet.date = Some(value),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    finish(&mut sheet, &mut cur, &mut index00);
    (!sheet.tracks.is_empty()).then_some(sheet)
}

/// Fin de chaque piste : début de la suivante dans le même fichier, sinon
/// `None` (fin du fichier).
pub fn track_end(sheet: &CueSheet, i: usize) -> Option<f64> {
    let t = sheet.tracks.get(i)?;
    sheet
        .tracks
        .get(i + 1)
        .filter(|n| n.file == t.file && n.start > t.start)
        .map(|n| n.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_cue() {
        let text = "REM GENRE Jazz\nREM DATE 1959\nPERFORMER \"Miles Davis\"\nTITLE \"Kind of Blue\"\nFILE \"album.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"So What\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Freddie Freeloader\"\n    INDEX 00 09:20:50\n    INDEX 01 09:22:00\n";
        let s = parse(text, Path::new("/tmp")).unwrap();
        assert_eq!(s.tracks.len(), 2);
        assert_eq!(s.genre.as_deref(), Some("Jazz"));
        assert_eq!(s.tracks[1].title.as_deref(), Some("Freddie Freeloader"));
        assert!((s.tracks[1].start - 562.0).abs() < 1e-6);
        assert_eq!(track_end(&s, 0), Some(562.0));
        assert_eq!(track_end(&s, 1), None);
    }
}
