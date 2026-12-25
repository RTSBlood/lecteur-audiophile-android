//! Lecture minimale d'ID3v2 (v2.3 / v2.4) pour extraire les paroles
//! synchronisées SYLT, que les bibliothèques d'étiquettes génériques ne
//! convertissent pas en texte.

use std::io::{BufReader, Read};
use std::path::Path;

use super::{LyricLine, LyricWord, LyricsData};

const MAX_TAG: usize = 16 * 1024 * 1024;

fn syncsafe(b: &[u8]) -> usize {
    ((b[0] as usize & 0x7f) << 21) | ((b[1] as usize & 0x7f) << 14) | ((b[2] as usize & 0x7f) << 7) | (b[3] as usize & 0x7f)
}

fn unsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xFF && i + 1 < data.len() && data[i + 1] == 0x00 {
            i += 1;
        }
        i += 1;
    }
    out
}

/// Lit l'étiquette ID3v2 en tête de fichier : (version majeure, corps).
fn read_tag(path: &Path) -> Option<(u8, Vec<u8>)> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut hdr = [0u8; 10];
    f.read_exact(&mut hdr).ok()?;
    if &hdr[0..3] != b"ID3" || !(3..=4).contains(&hdr[3]) {
        return None;
    }
    let size = syncsafe(&hdr[6..10]);
    if size == 0 || size > MAX_TAG {
        return None;
    }
    let mut body = vec![0u8; size];
    f.read_exact(&mut body).ok()?;
    let flags = hdr[5];
    if hdr[3] == 3 && flags & 0x80 != 0 {
        body = unsync(&body);
    }
    // En-tête étendu.
    if flags & 0x40 != 0 && body.len() >= 4 {
        let ext = if hdr[3] == 4 {
            syncsafe(&body[0..4])
        } else {
            u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize + 4
        };
        if ext < body.len() {
            body.drain(..ext);
        }
    }
    Some((hdr[3], body))
}

fn frames(version: u8, body: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 10 <= body.len() {
        let id = &body[i..i + 4];
        if id[0] == 0 || !id.iter().all(|c| c.is_ascii_alphanumeric()) {
            break;
        }
        let size = if version == 4 {
            syncsafe(&body[i + 4..i + 8])
        } else {
            u32::from_be_bytes([body[i + 4], body[i + 5], body[i + 6], body[i + 7]]) as usize
        };
        let fmt_flags = body[i + 9];
        let start = i + 10;
        let end = start.saturating_add(size);
        if end > body.len() {
            break;
        }
        let mut data = body[start..end].to_vec();
        if version == 4 {
            if fmt_flags & 0x02 != 0 {
                data = unsync(&data);
            }
            if fmt_flags & 0x01 != 0 && data.len() >= 4 {
                data.drain(..4);
            }
        }
        out.push((String::from_utf8_lossy(id).into_owned(), data));
        i = end;
    }
    out
}

/// Lit une chaîne terminée selon l'encodage ID3 ; renvoie (texte, octets lus).
fn read_str(enc: u8, data: &[u8]) -> (String, usize) {
    match enc {
        1 | 2 => {
            let mut end = 0;
            while end + 1 < data.len() && !(data[end] == 0 && data[end + 1] == 0) {
                end += 2;
            }
            let raw = &data[..end.min(data.len())];
            let (be, raw) = if enc == 2 {
                (true, raw)
            } else if raw.starts_with(&[0xFE, 0xFF]) {
                (true, &raw[2..])
            } else if raw.starts_with(&[0xFF, 0xFE]) {
                (false, &raw[2..])
            } else {
                (false, raw)
            };
            let units: Vec<u16> = raw
                .chunks_exact(2)
                .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
                .collect();
            (String::from_utf16_lossy(&units), (end + 2).min(data.len()))
        }
        _ => {
            let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
            let s = if enc == 3 {
                String::from_utf8_lossy(&data[..end]).into_owned()
            } else {
                data[..end].iter().map(|&c| c as char).collect()
            };
            (s, (end + 1).min(data.len()))
        }
    }
}

/// Indique si le fichier contient une trame SYLT, en ne lisant que les
/// en-têtes des trames : l'étiquette porte souvent une pochette de plusieurs
/// centaines de Ko, et l'analyse pose la question pour chaque MP3.
pub fn has_sylt(path: &Path) -> bool {
    scan_headers(path).unwrap_or(false)
}

fn scan_headers(path: &Path) -> Option<bool> {
    let mut f = BufReader::with_capacity(512, std::fs::File::open(path).ok()?);
    let mut hdr = [0u8; 10];
    f.read_exact(&mut hdr).ok()?;
    let (version, flags) = (hdr[3], hdr[5]);
    if &hdr[0..3] != b"ID3" || !(3..=4).contains(&version) {
        return None;
    }
    let size = syncsafe(&hdr[6..10]);
    if size == 0 || size > MAX_TAG {
        return None;
    }
    if version == 3 && flags & 0x80 != 0 {
        // Étiquette entièrement « désynchronisée » : la taille des trames ne
        // correspond plus à leur place dans le fichier.
        let (v, body) = read_tag(path)?;
        return Some(frames(v, &body).iter().any(|(id, _)| id == "SYLT"));
    }
    let mut left = size;
    if flags & 0x40 != 0 && left >= 4 {
        let mut b = [0u8; 4];
        f.read_exact(&mut b).ok()?;
        left -= 4;
        // Taille comptée avec ses 4 octets en v2.4, sans eux en v2.3.
        let ext = if version == 4 { syncsafe(&b).saturating_sub(4) } else { u32::from_be_bytes(b) as usize };
        if ext >= left {
            return Some(false);
        }
        f.seek_relative(ext as i64).ok()?;
        left -= ext;
    }
    while left >= 10 {
        f.read_exact(&mut hdr).ok()?;
        left -= 10;
        if hdr[0] == 0 || !hdr[0..4].iter().all(|c| c.is_ascii_alphanumeric()) {
            break;
        }
        let len = if version == 4 {
            syncsafe(&hdr[4..8])
        } else {
            u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize
        };
        if len > left {
            break;
        }
        if &hdr[0..4] == b"SYLT" {
            return Some(true);
        }
        f.seek_relative(len as i64).ok()?;
        left -= len;
    }
    Some(false)
}

/// Convertit une trame SYLT en paroles. Une entrée commençant par un saut de
/// ligne ouvre une nouvelle ligne ; sinon chaque entrée est un mot/syllabe de
/// la ligne courante. Sans aucun saut de ligne, chaque entrée est une ligne.
pub fn read_sylt(path: &Path) -> Option<LyricsData> {
    let (v, body) = read_tag(path)?;
    let data = frames(v, &body).into_iter().find(|(id, _)| id == "SYLT")?.1;
    if data.len() < 6 {
        return None;
    }
    let enc = data[0];
    let ts_format = data[4];
    let mut pos = 6;
    let (_, n) = read_str(enc, &data[pos..]);
    pos += n;
    let mut entries: Vec<(i64, String)> = Vec::new();
    while pos < data.len() {
        let (text, n) = read_str(enc, &data[pos..]);
        pos += n;
        if pos + 4 > data.len() {
            break;
        }
        let raw = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as i64;
        pos += 4;
        // Format 1 : trames MPEG (1152 échantillons à 44,1 kHz).
        let ms = if ts_format == 1 { raw * 1152 * 1000 / 44100 } else { raw };
        entries.push((ms, text));
    }
    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|e| e.0);
    let word_mode = entries.iter().skip(1).any(|(_, t)| t.starts_with('\n') || t.starts_with('\r'));
    let mut lines: Vec<LyricLine> = Vec::new();
    if word_mode {
        for (t, text) in &entries {
            let new_line = text.starts_with('\n') || text.starts_with('\r') || lines.is_empty();
            let clean = text.trim_start_matches(['\r', '\n']).to_string();
            if new_line {
                lines.push(LyricLine {
                    start_ms: *t,
                    end_ms: *t,
                    text: String::new(),
                    words: Vec::new(),
                });
            }
            let l = lines.last_mut().expect("ligne créée");
            l.text.push_str(&clean);
            l.words.push(LyricWord {
                start_ms: *t,
                end_ms: *t,
                text: clean,
            });
        }
    } else {
        for (t, text) in &entries {
            lines.push(LyricLine {
                start_ms: *t,
                end_ms: *t,
                text: text.trim().to_string(),
                words: Vec::new(),
            });
        }
    }
    // Fins de lignes et de mots.
    let n = lines.len();
    for i in 0..n {
        let next = if i + 1 < n { lines[i + 1].start_ms } else { lines[i].start_ms + 5000 };
        let l = &mut lines[i];
        l.end_ms = next.max(l.start_ms);
        let wn = l.words.len();
        for k in 0..wn {
            let e = if k + 1 < wn { l.words[k + 1].start_ms } else { next };
            l.words[k].end_ms = e.max(l.words[k].start_ms);
        }
    }
    Some(LyricsData {
        synced: true,
        word_synced: word_mode,
        lines,
        source: crate::i18n::t("lyrics_embedded_sylt").into(),
        title: None,
        artist: None,
    })
}
