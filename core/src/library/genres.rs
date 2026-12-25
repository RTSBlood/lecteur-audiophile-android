//! Genres réunis sous un seul nom : les étiquettes écrivent le même genre de
//! plusieurs façons (« J-Pop », « J-pop », « J Pop »), selon la boutique ou le
//! logiciel. Les fichiers et la base gardent leur écriture ; seules les listes
//! les réunissent.

use std::collections::{BTreeMap, HashSet};

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use super::blank_names;
use super::models::GenreInfo;
use crate::util::sort_key;

/// Ce qui identifie un genre : ses lettres et ses chiffres, sans majuscules,
/// accents latins, espaces ni ponctuation. Les autres signes (voyelles du
/// hindi, sons du japonais…) changent le mot et sont gardés. Vide : sans genre.
pub fn key(name: &str) -> String {
    let lower: String = name
        .trim()
        .nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect();
    let letters: String = lower.chars().filter(|c| c.is_alphanumeric() || is_combining_mark(*c)).collect();
    // Un nom fait seulement de signes reste un genre à part entière.
    if letters.is_empty() { lower } else { letters }
}

/// Comme [`key`], mais « Sans genre » dans n'importe quelle langue est vide.
pub fn group_key(name: &str) -> String {
    let k = key(name);
    if blank_names("no_genre").iter().any(|b| key(b) == k) { String::new() } else { k }
}

#[derive(Default)]
struct Group {
    /// Morceaux par écriture.
    spellings: BTreeMap<String, u32>,
    albums: HashSet<String>,
    art_key: String,
}

/// Genres en cours de regroupement.
#[derive(Default)]
pub struct Groups(BTreeMap<String, Group>);

impl Groups {
    pub fn add(&mut self, genre: &str, album_key: &str, art_key: &str, tracks: u32) {
        let g = self.0.entry(group_key(genre)).or_default();
        *g.spellings.entry(genre.trim().to_string()).or_insert(0) += tracks;
        g.albums.insert(album_key.to_string());
        if art_key > g.art_key.as_str() {
            g.art_key = art_key.to_string();
        }
    }

    /// Un genre par groupe, sous son écriture la plus courante, par ordre
    /// alphabétique.
    pub fn into_infos(self) -> Vec<GenreInfo> {
        let mut v: Vec<GenreInfo> = self
            .0
            .into_iter()
            .map(|(k, g)| GenreInfo {
                track_count: g.spellings.values().sum(),
                album_count: g.albums.len() as u32,
                art_key: g.art_key,
                name: if k.is_empty() {
                    crate::i18n::t("no_genre").into()
                } else {
                    // À égalité, la première par ordre alphabétique : toujours la même.
                    let most = g.spellings.values().copied().max().unwrap_or(0);
                    g.spellings.into_iter().find(|(_, n)| *n == most).map(|(s, _)| s).unwrap_or_default()
                },
            })
            .collect();
        v.sort_by_cached_key(|g| sort_key(&g.name));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecritures_d_un_meme_genre() {
        for (a, b) in [
            ("J-Pop", "J-pop"),
            ("Hip-Hop/Rap", "Hip-hop/Rap"),
            ("Hip Hop", "hip-hop"),
            ("Électronique", "electronique "),
            ("R&B", "r & b"),
        ] {
            assert_eq!(key(a), key(b), "{a} / {b}");
        }
        for (a, b) in [("Pop", "K-Pop"), ("Rock", "Hard Rock"), ("House", "House, Disco"), ("ハハ", "パパ"), ("???", "!!!")] {
            assert_ne!(key(a), key(b), "{a} / {b}");
        }
        assert_eq!(group_key("sans genre"), "");
        assert_ne!(group_key("???"), "");
    }
}
