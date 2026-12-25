//! Feuilles CUE — portage de `demux/cue.c` de mpv.
//!
//! Permet d'afficher et de lire chaque piste d'un album stocké dans un seul
//! fichier (FLAC/APE/WavPack + .cue).

use std::collections::{HashMap, HashSet};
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
    /// Numéro du disque (`REM DISCNUMBER`), 0 si absent.
    pub disc: u32,
    pub tracks: Vec<CueTrack>,
}

/// Windows-1252, de 0x80 à 0x9F : seule plage où il diffère de Latin-1. Les
/// cinq codes sans caractère sont laissés tels quels.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', //
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

/// Décode le texte : UTF-16 avec BOM (« Unicode » du Bloc-notes), UTF-8 (avec
/// ou sans BOM), sinon Windows-1252/Latin-1.
pub fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return utf16(u16::from_le_bytes);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return utf16(u16::from_be_bytes);
    }
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b
            .iter()
            .map(|&c| match c {
                0x80..=0x9F => WINDOWS_1252[(c - 0x80) as usize],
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

/// Contenu des dossiers déjà lus pour une feuille.
type Listings = HashMap<PathBuf, Vec<PathBuf>>;

/// Résout le fichier référencé : nom exact, sinon à la casse près, sinon même
/// nom avec une autre extension audio (feuille écrite avant la conversion).
/// Le chemin renvoyé est celui du disque : le stockage d'Android ignore la
/// casse, un chemin mal orthographié « existerait » sans correspondre à aucun
/// fichier trouvé par l'analyse.
fn resolve_file(base: &Path, name: &str, listings: &mut Listings) -> PathBuf {
    let direct = base.join(name.replace('\\', "/"));
    let (Some(dir), Some(wanted)) = (direct.parent(), direct.file_name()) else { return direct };
    let files = listings.entry(dir.to_path_buf()).or_insert_with(|| {
        let rd = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut v: Vec<PathBuf> = rd.map(|e| e.path()).collect();
        v.sort();
        v
    });
    let lower = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_lowercase());
    let named = files
        .iter()
        .find(|p| p.file_name() == Some(wanted))
        .or_else(|| files.iter().find(|p| lower(p.file_name()) == lower(Some(wanted))))
        .or_else(|| {
            let stem = lower(direct.file_stem());
            let mut same = files.iter().filter(|p| lower(p.file_stem()) == stem);
            same.find(|p| crate::library::scanner::is_audio_path(p))
        });
    named.cloned().unwrap_or(direct)
}

pub fn parse(text: &str, base_dir: &Path) -> Option<CueSheet> {
    let mut sheet = CueSheet::default();
    let mut file = PathBuf::new();
    let mut cur: Option<CueTrack> = None;
    // INDEX 00 et le fichier où il se trouve.
    let mut index00: Option<(f64, PathBuf)> = None;
    // Piste de données : son titre n'est ni celui de l'album ni celui d'un
    // morceau.
    let mut data_track = false;
    let mut listings = Listings::new();

    let finish = |sheet: &mut CueSheet, cur: &mut Option<CueTrack>, index00: &mut Option<(f64, PathBuf)>| {
        let pregap = index00.take();
        if let Some(mut t) = cur.take() {
            if t.start < 0.0 {
                t.start = 0.0;
                if let Some((start, file)) = pregap {
                    t.start = start;
                    t.file = file;
                }
            }
            sheet.tracks.push(t);
        }
    };

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = read_arg(line);
        match cmd.to_ascii_uppercase().as_str() {
            "FILE" => {
                // Exact Audio Copy (fichiers séparés, silences à la fin du
                // morceau précédent) : TRACK et INDEX 00 précèdent le
                // changement de fichier, INDEX 01 le suit. La piste reste
                // ouverte tant que son début n'est pas connu.
                if cur.as_ref().map(|c| c.start >= 0.0).unwrap_or(true) {
                    finish(&mut sheet, &mut cur, &mut index00);
                }
                let (name, _) = read_arg(rest);
                file = resolve_file(base_dir, &name, &mut listings);
            }
            "TRACK" => {
                finish(&mut sheet, &mut cur, &mut index00);
                let (num, kind) = read_arg(rest);
                data_track = !kind.trim().eq_ignore_ascii_case("AUDIO");
                if data_track {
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
                    Ok(0) => index00 = Some((t, file.clone())),
                    Ok(1) => {
                        if let Some(c) = cur.as_mut() {
                            c.start = t;
                            c.file = file.clone();
                        }
                    }
                    _ => {}
                }
            }
            "TITLE" | "PERFORMER" if data_track => {}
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
                    "DISCNUMBER" => sheet.disc = value.parse().unwrap_or(0),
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

/// Chaque piste a-t-elle déjà son propre fichier ? La feuille ne découpe
/// alors rien : elle ne fait que décrire des fichiers complets.
pub fn is_split(sheet: &CueSheet) -> bool {
    let files: HashSet<&Path> = sheet.tracks.iter().map(|t| t.file.as_path()).collect();
    files.len() == sheet.tracks.len()
}

/// Pistes du fichier `audio` : rang dans la feuille et numéro enregistré en
/// base. Ces numéros identifient les morceaux d'une analyse à l'autre.
pub fn tracks_of(sheet: &CueSheet, audio: &Path) -> Vec<(usize, u32)> {
    sheet
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.file == audio)
        .enumerate()
        .map(|(n, (i, t))| (i, t.number.max(n as u32 + 1)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piste_de_donnees_et_numero_de_disque() {
        let text = "REM DISCNUMBER 2\nTITLE \"Vrai album\"\nFILE \"a.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Un\"\n    INDEX 01 00:00:00\n  TRACK 02 MODE1/2352\n    TITLE \"Donnees\"\n    PERFORMER \"X\"\n    INDEX 01 05:00:00\n";
        let s = parse(text, Path::new("/inexistant")).unwrap();
        assert_eq!((s.title.as_deref(), s.performer.as_deref(), s.disc), (Some("Vrai album"), None, 2));
        assert_eq!(s.tracks.len(), 1);
    }

    #[test]
    fn textes_utf16() {
        let text = "[00:01.00]Première ligne\n";
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!(decode_text(&le), text);
        assert_eq!(decode_text(&be), text);
        assert_eq!(decode_text(&[0xFF, 0xFE, 0x41]), "");
    }

    #[test]
    fn textes_windows_1252() {
        assert_eq!(decode_text(b"\x93\xC9t\xE9\x94 \x85 \x91l\x92\x9Cil\x92"), "“Été” … ‘l’œil’");
        assert_eq!(decode_text(b"\x8A\x8E\x9A\x9E\x9F \x80 \x99 \x95 \x96\x97"), "ŠŽšžŸ € ™ • –—");
        // Une page de code entière, sans caractère de contrôle à l'écran.
        let shown: Vec<u8> = (0x80..=0x9Fu8).filter(|b| ![0x81, 0x8D, 0x8F, 0x90, 0x9D].contains(b)).chain([0xE9]).collect();
        assert!(!decode_text(&shown).chars().any(char::is_control));
    }

    #[test]
    fn debut_de_piste_apres_le_changement_de_fichier() {
        // Feuille d'Exact Audio Copy « multiple WAV files with gaps ».
        let text = "FILE \"01.flac\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Deux\"\n    INDEX 00 03:58:00\nFILE \"02.flac\" WAVE\n    PERFORMER \"B\"\n    INDEX 01 00:00:00\n  TRACK 03 AUDIO\n    TITLE \"Trois\"\n    INDEX 00 03:57:00\nFILE \"03.flac\" WAVE\n    INDEX 01 00:00:00\n";
        let dir = Path::new("/inexistant");
        let s = parse(text, dir).unwrap();
        let v: Vec<(u32, PathBuf, f64)> = s.tracks.iter().map(|t| (t.number, t.file.clone(), t.start)).collect();
        assert_eq!(
            v,
            vec![
                (1, dir.join("01.flac"), 0.0),
                (2, dir.join("02.flac"), 0.0),
                (3, dir.join("03.flac"), 0.0)
            ]
        );
        assert_eq!(s.tracks[1].title.as_deref(), Some("Deux"));
        assert_eq!(s.tracks[1].performer.as_deref(), Some("B"));
        assert!(is_split(&s));
    }

    #[test]
    fn deux_faces_et_numeros_de_la_seconde() {
        // Un fichier par face : la feuille découpe bien ; les numéros de la
        // seconde face ne commencent pas à 1.
        let text = "FILE \"a.flac\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 04:58:00\n    INDEX 01 05:00:00\nFILE \"b.flac\" WAVE\n  TRACK 03 AUDIO\n    INDEX 01 00:00:00\n  TRACK 04 AUDIO\n    INDEX 00 06:00:00\n";
        let dir = Path::new("/inexistant");
        let s = parse(text, dir).unwrap();
        assert!(!is_split(&s));
        assert_eq!(tracks_of(&s, &dir.join("a.flac")), vec![(0, 1), (1, 2)]);
        assert_eq!(tracks_of(&s, &dir.join("b.flac")), vec![(2, 3), (3, 4)]);
        // Sans INDEX 01 : INDEX 00 sert de début, dans son fichier.
        assert_eq!((s.tracks[3].start, s.tracks[3].file.clone()), (360.0, dir.join("b.flac")));
    }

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
