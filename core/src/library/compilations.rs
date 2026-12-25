//! Compilations : morceaux d'artistes différents d'un même album, sans
//! « artiste de l'album » dans leurs étiquettes.
//!
//! La clé d'un album vient de son artiste et de son titre : une compilation de
//! six artistes donnait six albums. Après chaque analyse, ces morceaux sont
//! réunis sous une clé tirée de leur dossier et du titre. Le calcul porte sur
//! toute la bibliothèque et ne dépend que des étiquettes : il se défait de
//! lui-même si elles changent.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};

use crate::error::Result;
use crate::util::{fold, hash_hex};

/// Début des clés d'album réunissant plusieurs artistes.
pub const PREFIX: &str = "va-";

/// À partir de ce nombre de morceaux chacun, deux artistes ont plutôt chacun
/// leur album du même nom (« Greatest Hits »).
const OWN_ALBUM: usize = 3;

struct Item {
    id: i64,
    folder: String,
    album: String,
    artist: String,
    disc: i64,
    track: i64,
    key: String,
}

/// Dossier de l'album : celui qui contient « CD1 », « Disc 2 »…
fn album_folder(folder: &str) -> &str {
    let Some((parent, name)) = folder.rsplit_once(['/', '\\']) else { return folder };
    let name = name.to_lowercase();
    let disc = ["cd", "disc", "disk", "disque", "disco"].iter().any(|p| {
        name.strip_prefix(p)
            .map(|n| n.trim_start_matches([' ', '-', '_', '.']))
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    });
    if disc && !parent.is_empty() {
        parent
    } else {
        folder
    }
}

/// Artiste principal : « Daft Punk feat. Pharrell » et « Daft Punk; Pharrell »
/// comptent pour « Daft Punk ».
fn main_artist(artist: &str) -> String {
    let folded = fold(artist);
    let end = [";", " feat.", " feat ", " ft.", " ft ", " featuring "]
        .iter()
        .filter_map(|s| folded.find(s))
        .min()
        .unwrap_or(folded.len());
    folded[..end].trim().to_string()
}

/// Ces morceaux (même dossier, même titre d'album) forment-ils un seul album
/// de plusieurs artistes ?
fn is_compilation(items: &[&Item]) -> bool {
    let artists: HashSet<&str> = items.iter().map(|i| i.artist.as_str()).collect();
    if artists.len() < 2 {
        return false;
    }
    // Deux morceaux au même rang : deux albums dans le même dossier.
    let mut ranks = HashSet::new();
    if items.iter().any(|i| i.track > 0 && !ranks.insert((&i.folder, i.disc, i.track))) {
        return false;
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for i in items {
        *counts.entry(main_artist(&i.artist)).or_default() += 1;
    }
    counts.values().filter(|n| **n >= OWN_ALBUM).count() < 2
}

/// Réunit les compilations et sépare celles qui n'en sont plus. Renvoie les
/// nouvelles clés d'album (et de pochette) des morceaux déplacés.
pub fn regroup(conn: &Connection) -> Result<HashSet<String>> {
    let items: Vec<Item> = conn
        .prepare(
            "SELECT id, folder, album, artist, disc_no, track_no, album_key FROM present_tracks
             WHERE album <> '' AND album_artist = ''",
        )?
        .query_map([], |r| {
            Ok(Item {
                id: r.get(0)?,
                folder: r.get(1)?,
                album: r.get(2)?,
                artist: r.get(3)?,
                disc: r.get(4)?,
                track: r.get(5)?,
                key: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut groups: HashMap<(&str, String), Vec<&Item>> = HashMap::new();
    for i in &items {
        groups.entry((album_folder(&i.folder), i.album.to_lowercase())).or_default().push(i);
    }
    let mut st = conn.prepare("UPDATE tracks SET album_key = ?1, art_key = ?1 WHERE id = ?2")?;
    let mut changed = HashSet::new();
    for ((folder, album), group) in &groups {
        let common = is_compilation(group).then(|| format!("{PREFIX}{}", hash_hex(&[folder, album])));
        for i in group {
            let key = common.clone().unwrap_or_else(|| hash_hex(&[&i.artist, &i.album]));
            if key != i.key {
                st.execute(params![key, i.id])?;
                changed.insert(key);
            }
        }
    }
    Ok(changed)
}

/// Artiste à afficher pour chaque compilation : celui de plus de la moitié des
/// morceaux (invités sur quelques titres), sinon aucun (artistes multiples).
pub fn artists(conn: &Connection) -> Result<HashMap<String, String>> {
    let mut st = conn.prepare_cached(
        "SELECT album_key, artist FROM present_tracks WHERE album_key >= ?1 AND album_key < ?2 ORDER BY id",
    )?;
    // Clés commençant par le préfixe : intervalle lu par l'index.
    let mut rows = st.query(params![PREFIX, "va."])?;
    let mut totals: HashMap<String, (usize, HashMap<String, (usize, String)>)> = HashMap::new();
    while let Some(r) = rows.next()? {
        let artist: String = r.get(1)?;
        let (total, names) = totals.entry(r.get(0)?).or_default();
        *total += 1;
        // Le nom le plus court désigne l'artiste seul, sans ses invités.
        let e = names.entry(main_artist(&artist)).or_insert((0, artist.clone()));
        e.0 += 1;
        if artist.len() < e.1.len() {
            e.1 = artist;
        }
    }
    Ok(totals
        .into_iter()
        .filter_map(|(key, (total, names))| {
            let (_, name) = names.into_values().find(|(n, name)| n * 2 > total && !name.is_empty())?;
            Some((key, name))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(artist: &str, disc: i64, track: i64) -> Item {
        Item {
            id: 0,
            folder: "/m/x".into(),
            album: "A".into(),
            artist: artist.into(),
            disc,
            track,
            key: String::new(),
        }
    }

    fn check(items: &[Item]) -> bool {
        is_compilation(&items.iter().collect::<Vec<_>>())
    }

    #[test]
    fn compilation_ou_albums_de_meme_nom() {
        assert!(check(&[item("A", 0, 1), item("B", 0, 2), item("C", 0, 3)]));
        // Un seul artiste.
        assert!(!check(&[item("A", 0, 1), item("A", 0, 2)]));
        // Deux « Greatest Hits » rangés ensemble : mêmes numéros de piste.
        assert!(!check(&[item("A", 0, 1), item("B", 0, 1)]));
        // Même cas, sans numéros : chacun a de quoi faire un album.
        let two: Vec<Item> = ["A", "A", "A", "B", "B", "B"].iter().map(|a| item(a, 0, 0)).collect();
        assert!(!check(&two));
        // Un artiste et ses invités.
        let guests = ["A", "A", "A", "A feat. B", "A; C"];
        let guests: Vec<Item> = guests.iter().zip(1..).map(|(a, n)| item(a, 0, n)).collect();
        assert!(check(&guests));
        // Disques différents : mêmes numéros permis.
        assert!(check(&[item("A", 1, 1), item("B", 2, 1)]));
    }

    #[test]
    fn dossier_des_disques() {
        assert_eq!(album_folder("/m/Compil/CD1"), "/m/Compil");
        assert_eq!(album_folder("/m/Compil/Disc 02"), "/m/Compil");
        assert_eq!(album_folder("/m/Compil/Disque-3"), "/m/Compil");
        assert_eq!(album_folder("/m/Discographie"), "/m/Discographie");
        assert_eq!(album_folder("/m/CD"), "/m/CD");
        assert_eq!(album_folder("CD1"), "CD1");
    }

    #[test]
    fn artiste_principal() {
        assert_eq!(main_artist("Daft Punk; Pharrell"), "daft punk");
        assert_eq!(main_artist("Daft Punk feat. Pharrell"), "daft punk");
        assert_eq!(main_artist("Beyoncé"), "beyonce");
        assert_eq!(main_artist(""), "");
    }
}
