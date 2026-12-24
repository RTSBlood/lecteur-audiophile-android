//! Analyseur LRC : horodatages de ligne `[mm:ss.xx]` (multiples par ligne),
//! balises `[offset:±ms]`, `[ti:]`, `[ar:]`, et LRC enrichi mot à mot
//! `<mm:ss.xx>`.

use super::{LyricLine, LyricWord, LyricsData};

/// « mm:ss.xx », « mm:ss.xxx », « mm:ss:xx », « mm:ss », « h:mm:ss.xx » → ms.
pub fn parse_time(s: &str) -> Option<i64> {
    // Caractères invisibles laissés par certains éditeurs.
    let s: String = s.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')).collect();
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec_part) = match parts.len() {
        2 => (0i64, parts[0], parts[1].to_string()),
        3 => {
            // « mm:ss:xx » (centièmes) ou « h:mm:ss.xx ».
            if parts[2].contains('.') || parts[0].len() <= 1 && parts[1].len() == 2 && parts[2].len() > 2 {
                (parts[0].parse().ok()?, parts[1], parts[2].to_string())
            } else {
                (0, parts[0], format!("{}.{}", parts[1], parts[2]))
            }
        }
        _ => return None,
    };
    let m: i64 = m.trim().parse().ok()?;
    let (sec, frac) = match sec_part.split_once('.') {
        Some((a, b)) => (a, b),
        None => (sec_part.as_str(), ""),
    };
    let sec: i64 = sec.trim().parse().ok()?;
    if sec >= 60 {
        return None;
    }
    // Chiffres seulement : un caractère de trop (« 34… ») est ignoré.
    let digits: String = frac.chars().take_while(|c| c.is_ascii_digit()).take(3).collect();
    let frac_ms = match digits.len() {
        0 if frac.trim().is_empty() => 0,
        0 => return None,
        1 => digits.parse::<i64>().ok()? * 100,
        2 => digits.parse::<i64>().ok()? * 10,
        _ => digits.parse::<i64>().ok()?,
    };
    h.checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec)?
        .checked_mul(1000)?
        .checked_add(frac_ms)
}

/// Balises LRC : toute autre mention entre crochets (« [Couplet 1 : Nom] »)
/// est du texte.
const TAGS: &[&str] = &[
    "ti", "ar", "al", "au", "by", "offset", "length", "re", "ve", "tool", "la", "id", "lr", "#", "hash", "sign", "total", "qq",
    "language", "encoding",
];

struct RawLine {
    time: i64,
    text: String,
    words: Vec<(i64, String)>,
    trailing: Option<i64>,
}

/// Découpe le texte d'une ligne en mots horodatés `<t>mot`.
fn parse_words(body: &str) -> (String, Vec<(i64, String)>, Option<i64>) {
    let mut words: Vec<(i64, String)> = Vec::new();
    let mut plain = String::new();
    let mut rest = body;
    let mut current: Option<(i64, String)> = None;
    let mut trailing = None;
    loop {
        match rest.find('<') {
            Some(i) => {
                let before = &rest[..i];
                plain.push_str(before);
                match &mut current {
                    Some((_, w)) => w.push_str(before),
                    None => {
                        if !before.trim().is_empty() {
                            current = Some((-1, before.to_string()));
                        }
                    }
                }
                let after = &rest[i + 1..];
                match after.find('>') {
                    Some(j) => {
                        if let Some(t) = parse_time(&after[..j]) {
                            if let Some(w) = current.take() {
                                if !w.1.is_empty() {
                                    words.push(w);
                                }
                            }
                            current = Some((t, String::new()));
                            trailing = Some(t);
                        } else {
                            plain.push('<');
                            plain.push_str(&after[..j]);
                            plain.push('>');
                        }
                        rest = &after[j + 1..];
                    }
                    None => {
                        plain.push('<');
                        plain.push_str(after);
                        break;
                    }
                }
            }
            None => {
                plain.push_str(rest);
                if let Some((_, w)) = &mut current {
                    w.push_str(rest);
                }
                break;
            }
        }
    }
    let mut trailing_out = None;
    if let Some(w) = current.take() {
        if w.1.trim().is_empty() {
            // Horodatage final seul : fin du dernier mot.
            trailing_out = trailing;
        } else {
            words.push(w);
        }
    }
    (plain, words, trailing_out)
}

pub fn parse_lrc(text: &str) -> LyricsData {
    let mut offset = 0i64;
    let mut title = None;
    let mut artist = None;
    let mut raw: Vec<RawLine> = Vec::new();
    let mut unsynced: Vec<String> = Vec::new();

    for line in text.lines() {
        let mut rest = line.trim_end_matches('\r');
        let mut times = Vec::new();
        let mut is_tag = false;
        while let Some(stripped) = rest.trim_start().strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let inner = &stripped[..end];
            if let Some(t) = parse_time(inner) {
                times.push(t);
            } else if let Some((k, v)) = inner
                .split_once(':')
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()))
                .filter(|(k, _)| TAGS.contains(&k.as_str()))
            {
                is_tag = true;
                match k.as_str() {
                    "offset" => offset = v.trim_start_matches('+').parse().unwrap_or(0),
                    "ti" if !v.is_empty() => title = Some(v.to_string()),
                    "ar" if !v.is_empty() => artist = Some(v.to_string()),
                    _ => {}
                }
            } else {
                break;
            }
            rest = &stripped[end + 1..];
        }
        if times.is_empty() {
            if !is_tag {
                let t = rest.trim();
                if !t.is_empty() || !unsynced.is_empty() {
                    unsynced.push(t.to_string());
                }
            }
            continue;
        }
        let (plain, words, trailing) = parse_words(rest);
        for t in times {
            raw.push(RawLine {
                time: t,
                text: plain.trim().to_string(),
                words: words.clone(),
                trailing,
            });
        }
    }

    if raw.is_empty() {
        while unsynced.last().map(|s| s.is_empty()).unwrap_or(false) {
            unsynced.pop();
        }
        return LyricsData {
            synced: false,
            word_synced: false,
            lines: unsynced
                .into_iter()
                .map(|t| LyricLine {
                    start_ms: 0,
                    end_ms: 0,
                    text: t,
                    words: Vec::new(),
                })
                .collect(),
            source: String::new(),
            title,
            artist,
        };
    }

    // `offset` positif : les paroles apparaissent plus tôt.
    raw.sort_by_key(|r| r.time);
    let n = raw.len();
    let mut lines = Vec::with_capacity(n);
    let mut word_synced = false;
    for i in 0..n {
        let start = (raw[i].time - offset).max(0);
        let next_start = if i + 1 < n {
            (raw[i + 1].time - offset).max(start)
        } else {
            start + 5000
        };
        let mut words = Vec::new();
        let ws = &raw[i].words;
        if ws.iter().any(|(t, _)| *t >= 0) {
            word_synced = true;
            for (k, (t, w)) in ws.iter().enumerate() {
                let ws_start = if *t >= 0 { (*t - offset).max(0) } else { start };
                let ws_end = ws
                    .get(k + 1)
                    .map(|(t2, _)| (*t2 - offset).max(ws_start))
                    .or(raw[i].trailing.map(|t| (t - offset).max(ws_start)))
                    .unwrap_or(next_start);
                words.push(LyricWord {
                    start_ms: ws_start,
                    end_ms: ws_end,
                    text: w.clone(),
                });
            }
        }
        let end = words.last().map(|w| w.end_ms.max(next_start.min(w.end_ms + 3000))).unwrap_or(next_start);
        lines.push(LyricLine {
            start_ms: start,
            end_ms: end.max(start),
            text: raw[i].text.clone(),
            words,
        });
    }
    LyricsData {
        synced: true,
        word_synced,
        lines,
        source: String::new(),
        title,
        artist,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::cursor;

    #[test]
    fn times() {
        assert_eq!(parse_time("01:02.50"), Some(62_500));
        assert_eq!(parse_time("01:02.505"), Some(62_505));
        assert_eq!(parse_time("01:02"), Some(62_000));
        assert_eq!(parse_time("01:02:50"), Some(62_500));
        assert_eq!(parse_time("ti"), None);
        // Caractères invisibles ou superflus : ignorés, jamais de panique.
        assert_eq!(parse_time("00:12.34…"), Some(12_340));
        assert_eq!(parse_time("\u{200b}00:12.34\u{200b}"), Some(12_340));
        assert_eq!(parse_time("00:05.12é"), Some(5_120));
        assert_eq!(parse_time("00:05.é"), None);
        assert_eq!(parse_time("99999999999999999:00.00"), None);
    }

    #[test]
    fn mentions_entre_crochets_gardees() {
        let d = parse_lrc("[ar:Nom]\n[Verse 1: Eminem]\nLigne A\n[Chorus]\nLigne B\n");
        let lines: Vec<&str> = d.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, vec!["[Verse 1: Eminem]", "Ligne A", "[Chorus]", "Ligne B"]);
        assert_eq!(d.artist.as_deref(), Some("Nom"));
        let d = parse_lrc("[00:01.00][Refrain: tous] La la\n");
        assert_eq!(d.lines[0].text, "[Refrain: tous] La la");
    }

    #[test]
    fn multi_timestamp_and_offset() {
        let d = parse_lrc("[ti:Chanson]\n[offset:+500]\n[00:10.00][00:30.00]Refrain\n[00:20.00]Couplet\n");
        assert!(d.synced);
        assert_eq!(d.title.as_deref(), Some("Chanson"));
        assert_eq!(d.lines.len(), 3);
        assert_eq!(d.lines[0].start_ms, 9_500);
        assert_eq!(d.lines[1].text, "Couplet");
        assert_eq!(d.lines[2].text, "Refrain");
        assert_eq!(cursor(&d, 25_000).line, 1);
        assert_eq!(cursor(&d, 1_000).line, -1);
    }

    #[test]
    fn enhanced_words() {
        let d = parse_lrc("[00:01.00]<00:01.00>Je <00:01.50>suis <00:02.00>là<00:03.00>\n[00:04.00]Fin\n");
        assert!(d.word_synced);
        let l = &d.lines[0];
        assert_eq!(l.text, "Je suis là");
        assert_eq!(l.words.len(), 3);
        assert_eq!(l.words[1].start_ms, 1_500);
        assert_eq!(l.words[2].end_ms, 3_000);
        let c = cursor(&d, 1_750);
        assert_eq!((c.line, c.word), (0, 1));
        assert!((c.word_progress - 0.5).abs() < 0.01);
    }

    #[test]
    fn plain_text() {
        let d = parse_lrc("Première ligne\nDeuxième ligne\n");
        assert!(!d.synced);
        assert_eq!(d.lines.len(), 2);
    }
}
