//! Recherche en grec. L'index de recherche ignore les accents des lettres
//! latines, mais pas ceux des lettres grecques : « ελλαδα » ne trouverait pas
//! « Ελλάδα », ni « δρόμος » le titre en capitales « ΔΡΟΜΟΣ », qui s'écrivent
//! sans accent. Le mot cherché est donc essayé sous toutes ses accentuations ;
//! l'index, lui, ne change pas.

use std::collections::BTreeSet;

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

const TONOS: char = '\u{301}';
const DIALYTIKA: char = '\u{308}';

/// Écritures possibles d'un mot grec, avec ou sans accent. Un mot grec moderne
/// porte au plus un accent (« ό ») et un tréma (« ϋ »), parfois sur la même
/// lettre. `None` si le mot n'a aucune lettre grecque.
pub fn forms(word: &str) -> Option<Vec<String>> {
    if !word.chars().any(|c| matches!(c, '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}')) {
        return None;
    }
    let word = word.to_lowercase();
    let letters: Vec<char> = word.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let at = |vowels: &str| -> Vec<Option<usize>> {
        let places = letters.iter().enumerate().filter(|(_, c)| vowels.contains(**c)).map(|(i, _)| Some(i));
        std::iter::once(None).chain(places).collect()
    };
    let mut all = BTreeSet::from([word.clone()]);
    for dialytika in at("ιυ") {
        for tonos in at("αεηιουω") {
            let mut s = String::new();
            for (i, c) in letters.iter().enumerate() {
                s.push(*c);
                if dialytika == Some(i) {
                    s.push(DIALYTIKA);
                }
                if tonos == Some(i) {
                    s.push(TONOS);
                }
            }
            all.insert(s.nfc().collect());
        }
    }
    Some(all.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accentuations_d_un_mot() {
        assert!(forms("Émilie").is_none());
        let f = forms("Ελλαδα").unwrap();
        assert_eq!(f.len(), 4);
        assert!(f.contains(&"ελλάδα".to_string()));
        for (typed, written) in [("μαιου", "μαΐου"), ("προυποθεση", "προϋπόθεση"), ("ΚΑΦΕ", "καφέ"), ("καφέ", "καφε")] {
            assert!(forms(typed).unwrap().contains(&written.to_string()), "{typed}");
        }
        // Un mot très long reste raisonnable.
        assert!(forms("ηλεκτροεγκεφαλογραφηματος").unwrap().len() < 60);
    }
}
