//! Utilitaires partagés : temps, hachage stable, normalisation du texte.

use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Horodatage Unix en millisecondes.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Horloge monotone en nanosecondes (même base que `CLOCK_MONOTONIC`,
/// utilisée par `AAudioStream_getTimestamp`).
#[cfg(unix)]
pub fn monotonic_ns() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` est une structure valide et CLOCK_MONOTONIC existe sur
    // toutes les plateformes Unix ciblées.
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64
}

/// Variante portable pour les tests sur hôte non Unix.
#[cfg(not(unix))]
pub fn monotonic_ns() -> i64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

/// Hachage FNV-1a 64 bits, stable d'une exécution à l'autre (clés de cache).
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub fn hash_hex(parts: &[&str]) -> String {
    let mut joined = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            joined.push('\u{1f}');
        }
        joined.push_str(&p.to_lowercase());
    }
    format!("{:016x}", fnv1a64(joined.as_bytes()))
}

/// Supprime les accents et met en minuscules (tri et recherche).
pub fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Clé de tri : ignore les articles initiaux courants (« Le », « La », « Les »,
/// « L' », « The », « A ») et les accents.
pub fn sort_key(s: &str) -> String {
    let f = fold(s.trim());
    for prefix in ["the ", "les ", "le ", "la ", "l'", "l’", "a ", "an "] {
        if let Some(rest) = f.strip_prefix(prefix) {
            if !rest.is_empty() {
                return rest.trim_start().to_string();
            }
        }
    }
    f
}

/// Nom d'un dossier d'après son chemin.
pub fn folder_name(folder: &str) -> String {
    std::path::Path::new(folder)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string())
}

/// Rang d'un morceau sans album, affiché sous le nom de son dossier : ce nom,
/// puis le chemin pour ne pas mêler deux dossiers homonymes.
pub fn folder_sort_key(folder: &str) -> String {
    format!("{} {folder}", sort_key(&folder_name(folder)))
}

/// Lettre d'index pour la barre alphabétique : A–Z ou « # ».
pub fn index_letter(s: &str) -> String {
    match sort_key(s).chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase().to_string(),
        _ => "#".to_string(),
    }
}

/// Convertit des décibels en gain linéaire.
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Convertit un gain linéaire en décibels.
pub fn gain_to_db(g: f32) -> f32 {
    if g <= 0.0 {
        -120.0
    } else {
        20.0 * g.log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_keys() {
        assert_eq!(sort_key("The Beatles"), "beatles");
        assert_eq!(sort_key("Les Négresses Vertes"), "negresses vertes");
        assert_eq!(sort_key("L'Impératrice"), "imperatrice");
        assert_eq!(index_letter("Émilie Simon"), "E");
        assert_eq!(index_letter("123"), "#");
    }

    #[test]
    fn stable_hash() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash_hex(&["A", "b"]), hash_hex(&["a", "B"]));
    }
}
