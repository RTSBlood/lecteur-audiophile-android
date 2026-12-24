//! Lecture des playlists M3U/M3U8 et rapprochement avec la bibliothèque.
//!
//! Une playlist vient souvent d'ailleurs (ordinateur, autre lecteur, fichier
//! téléchargé) : ses chemins ne sont pas ceux du téléphone. Chaque entrée est
//! donc rapprochée du morceau dont la fin de chemin lui ressemble le plus,
//! puis départagée par son titre et sa durée (`#EXTINF`), enfin par le
//! dossier où se trouvent les autres entrées.
//!
//! Module sans dépendance native (testé sur l'hôte).

use std::collections::HashMap;

use crate::util::fold;

/// Écart de durée toléré entre `#EXTINF` (secondes entières) et le fichier.
const DURATION_SLACK_MS: i64 = 2_500;

#[derive(Debug, Default, PartialEq)]
pub struct Entry {
    /// Composants du chemin, sans accents ni majuscules, du nom de fichier
    /// vers la racine.
    parts: Vec<String>,
    /// Mêmes composants, une fois les `%20` décodés, s'ils diffèrent.
    decoded: Option<Vec<String>>,
    /// Texte de `#EXTINF`, en général « Artiste - Titre ».
    label: Option<String>,
    duration_ms: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub title: Option<String>,
    pub entries: Vec<Entry>,
}

/// Morceau de la bibliothèque.
pub struct Known {
    pub id: i64,
    pub path: String,
    pub artist: String,
    pub title: String,
    pub duration_ms: i64,
}

fn parts(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .rev()
        .map(fold)
        .collect()
}

/// « Ma%20Chanson » → « Ma Chanson » ; `None` si rien n'est à décoder ou si le
/// résultat n'est pas du texte.
fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    let mut found = false;
    while let Some((&b, tail)) = rest.split_first() {
        let hex = tail.get(..2).and_then(|h| std::str::from_utf8(h).ok());
        match hex.filter(|_| b == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                rest = &tail[2..];
                found = true;
            }
            None => {
                out.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8(out).ok().filter(|_| found)
}

pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut pending = Entry::default();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if let Some(name) = l.strip_prefix("#PLAYLIST:") {
            parsed.title = Some(name.trim().to_string()).filter(|n| !n.is_empty()).or(parsed.title);
        } else if let Some(info) = l.strip_prefix("#EXTINF:") {
            let (secs, label) = info.split_once(',').unwrap_or((info, ""));
            // « 215 tvg-id=… » : seul le premier nombre est la durée.
            let secs = secs.split_whitespace().next().and_then(|s| s.parse::<f64>().ok());
            pending.duration_ms = secs.filter(|s| *s > 0.0).map(|s| (s * 1000.0) as i64);
            pending.label = Some(fold(label.trim())).filter(|s| !s.is_empty());
        } else if !l.is_empty() && !l.starts_with('#') {
            let path = l.strip_prefix("file://").unwrap_or(l);
            pending.parts = parts(path);
            pending.decoded = percent_decode(path).map(|d| parts(&d));
            parsed.entries.push(std::mem::take(&mut pending));
        }
    }
    parsed
}

/// Ressemblance d'un morceau avec une entrée : composants communs en fin de
/// chemin, puis titre, puis durée.
type Score = (usize, bool, bool);

fn score(e: &Entry, wanted: &[String], k: &Known, path: &[String]) -> Score {
    let common = wanted.iter().zip(path).take_while(|(a, b)| a == b).count();
    let title = fold(&k.title);
    let named = e
        .label
        .as_ref()
        .map(|l| *l == title || *l == format!("{} - {title}", fold(&k.artist)) || l.ends_with(&format!(" - {title}")))
        .unwrap_or(false);
    let timed = e.duration_ms.map(|d| (d - k.duration_ms).abs() <= DURATION_SLACK_MS).unwrap_or(false);
    (common, named, timed)
}

/// Morceau correspondant à chaque entrée, `None` si aucun ne convient.
pub fn resolve(entries: &[Entry], known: &[Known]) -> Vec<Option<i64>> {
    let paths: Vec<Vec<String>> = known.iter().map(|k| parts(&k.path)).collect();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in paths.iter().enumerate() {
        if let Some(name) = p.first() {
            by_name.entry(name).or_default().push(i);
        }
    }

    // Meilleurs candidats de chaque entrée, ex æquo compris.
    let candidates: Vec<Vec<usize>> = entries
        .iter()
        .map(|e| {
            let forms = std::iter::once(&e.parts).chain(e.decoded.as_ref());
            let mut best: Vec<usize> = Vec::new();
            let mut top: Score = (0, false, false);
            for wanted in forms {
                let same_name = wanted.first().and_then(|n| by_name.get(n.as_str()));
                for &i in same_name.into_iter().flatten() {
                    let s = score(e, wanted, &known[i], &paths[i]);
                    if s > top {
                        top = s;
                        best.clear();
                    }
                    if s == top {
                        best.push(i);
                    }
                }
            }
            // Seul le nom du fichier correspond, dans un autre dossier que
            // celui demandé : à confirmer par le titre ou la durée, ou à
            // défaut par l'absence de tout homonyme.
            let elsewhere = top.0 == 1 && e.parts.len() > 1;
            let described = e.label.is_some() || e.duration_ms.is_some();
            let confirmed = if described { top.1 || top.2 } else { best.len() == 1 };
            if elsewhere && !confirmed {
                best.clear();
            }
            best
        })
        .collect();

    // Homonymes (« 01 - Intro ») : le dossier où se trouvent le plus d'entrées
    // de la playlist l'emporte.
    let folder = |i: usize| known[i].path.rsplit_once(['/', '\\']).map(|(d, _)| d).unwrap_or("");
    let mut votes: HashMap<&str, usize> = HashMap::new();
    for c in &candidates {
        for i in c {
            *votes.entry(folder(*i)).or_default() += 1;
        }
    }
    candidates
        .iter()
        .map(|c| {
            let most = c.iter().map(|i| votes[folder(*i)]).max()?;
            c.iter().find(|i| votes[folder(**i)] == most).map(|i| known[*i].id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(id: i64, path: &str, title: &str, secs: i64) -> Known {
        Known {
            id,
            path: format!("/storage/emulated/0/Music/{path}"),
            artist: "Zoé".into(),
            title: title.into(),
            duration_ms: secs * 1000,
        }
    }

    fn library() -> Vec<Known> {
        vec![
            known(1, "Alpha/01 - Intro.flac", "Intro A", 60),
            known(2, "Beta/01 - Intro.flac", "Intro B", 90),
            known(3, "Beta/02 - Ma Chanson.mp3", "Ma chanson", 200),
            known(4, "Beta/Été.mp3", "Été", 180),
            known(5, "Disque/album.flac", "Piste 1", 100),
            known(6, "Disque/album.flac", "Piste 2", 150),
            known(7, "Disque/album.flac", "Piste 3", 200),
        ]
    }

    fn import(text: &str) -> Vec<Option<i64>> {
        resolve(&parse(text).entries, &library())
    }

    #[test]
    fn chemins_relatifs_et_d_ordinateur() {
        assert_eq!(import("Beta/01 - Intro.flac\n"), vec![Some(2)]);
        assert_eq!(import("..\\Beta\\01 - Intro.flac\r\n"), vec![Some(2)]);
        assert_eq!(import("D:\\Musique\\Alpha\\01 - Intro.flac\n"), vec![Some(1)]);
        assert_eq!(import("/storage/emulated/0/Music/Alpha/01 - Intro.flac\n"), vec![Some(1)]);
    }

    #[test]
    fn adresses_encodees_et_accents() {
        assert_eq!(import("file:///storage/emulated/0/Music/Beta/02%20-%20Ma%20Chanson.mp3\n"), vec![Some(3)]);
        assert_eq!(import("beta/%C3%89t%C3%A9.mp3\nBETA/ÉTÉ.MP3\n"), vec![Some(4), Some(4)]);
        // Un « % » ordinaire n'est pas un code.
        assert_eq!(percent_decode("100% pur"), None);
    }

    #[test]
    fn homonymes_departages_par_les_autres_entrees() {
        // Playlist enregistrée dans le dossier de l'album : noms seuls.
        assert_eq!(import("01 - Intro.flac\n02 - Ma Chanson.mp3\nÉté.mp3\n"), vec![Some(2), Some(3), Some(4)]);
        // Ou par la durée annoncée.
        assert_eq!(import("#EXTINF:60,?\n01 - Intro.flac\n"), vec![Some(1)]);
    }

    #[test]
    fn autre_dossier_seulement_si_c_est_confirme() {
        // Homonymes ailleurs : ne pas deviner.
        assert_eq!(import("Gamma/01 - Intro.flac\n"), vec![None]);
        // Seul de son nom : accepté, sauf si la description dit le contraire.
        assert_eq!(import("Autre/02 - Ma Chanson.mp3\n"), vec![Some(3)]);
        assert_eq!(import("#EXTINF:30,X - Autre titre\nAutre/02 - Ma Chanson.mp3\n"), vec![None]);
        assert_eq!(import("#EXTINF:201,Zoé - Ma chanson\nAutre/02 - Ma Chanson.mp3\n"), vec![Some(3)]);
        assert_eq!(import("http://radio.example/flux\n"), vec![None]);
    }

    #[test]
    fn pistes_d_un_meme_fichier() {
        let text = "#EXTM3U\n#PLAYLIST:Mon disque\n#EXTINF:150,Zoé - Piste 2\nDisque/album.flac\n#EXTINF:200,Zoé - Piste 3\nDisque/album.flac\n#EXTINF:100,Zoé - Piste 1\nDisque/album.flac\n";
        assert_eq!(import(text), vec![Some(6), Some(7), Some(5)]);
        assert_eq!(parse(text).title.as_deref(), Some("Mon disque"));
    }
}
