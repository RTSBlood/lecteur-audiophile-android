//! Sélection de la disposition de sortie — portage simplifié de
//! `audio/chmap_sel.c` de mpv (`mp_chmap_sel_adjust` / `mp_chmap_sel_fallback`).
//!
//! Règles, dans l'ordre :
//! 1. correspondance exacte (mêmes haut-parleurs) ;
//! 2. correspondance après remplacements standard (arrière ↔ latéraux,
//!    centre arrière ↔ arrière gauche/droite) ;
//! 3. sur-ensemble minimal (canaux en trop laissés silencieux) ;
//! 4. repli : la carte qui perd le moins de haut-parleurs, puis celle qui en
//!    ajoute le moins.

use super::chmap::{ChMap, Speaker};

const REPLACEMENTS: &[(&[Speaker], &[Speaker])] = &[
    (&[Speaker::BL, Speaker::BR], &[Speaker::SL, Speaker::SR]),
    (&[Speaker::SL, Speaker::SR], &[Speaker::BL, Speaker::BR]),
    (&[Speaker::BC], &[Speaker::BL, Speaker::BR]),
    (&[Speaker::FLC, Speaker::FRC], &[Speaker::FL, Speaker::FR]),
    (&[Speaker::TSL, Speaker::TSR], &[Speaker::TFL, Speaker::TFR]),
];

fn apply_replacements(src: &ChMap, allowed: &ChMap) -> ChMap {
    let mut out = src.clone();
    for (from, to) in REPLACEMENTS {
        let has_from = from.iter().all(|s| out.contains(*s));
        let from_missing_in_allowed = from.iter().any(|s| !allowed.contains(*s));
        let to_free = to.iter().all(|s| !out.contains(*s) && allowed.contains(*s));
        if has_from && from_missing_in_allowed && to_free {
            out.0.retain(|s| !from.contains(s));
            out.0.extend_from_slice(to);
        }
    }
    out
}

/// Nombre de haut-parleurs de `a` absents de `b`.
fn missing(a: &ChMap, b: &ChMap) -> usize {
    a.0.iter().filter(|s| !b.contains(**s)).count()
}

/// Choisit la meilleure carte parmi `allowed` pour diffuser `src`.
pub fn select(src: &ChMap, allowed: &[ChMap]) -> Option<ChMap> {
    if allowed.is_empty() {
        return None;
    }
    if let Some(m) = allowed.iter().find(|m| m.same_set(src)) {
        return Some(m.clone());
    }
    for m in allowed {
        if apply_replacements(src, m).same_set(m) {
            return Some(m.clone());
        }
    }
    let superset = allowed
        .iter()
        .filter(|m| missing(&apply_replacements(src, m), m) == 0)
        .min_by_key(|m| m.num());
    if let Some(m) = superset {
        return Some(m.clone());
    }
    allowed
        .iter()
        .min_by_key(|m| {
            let r = apply_replacements(src, m);
            // Les canaux LFE perdus comptent moins (ils sont repliés dans le
            // grave des voies principales par le mélange descendant) ; à
            // égalité, la carte qui garde le LFE l'emporte (7.1 → 5.1 et non
            // 5.0 vers un amplificateur 5.1).
            let lost = r.0.iter().filter(|s| !m.contains(**s) && !s.is_lfe()).count();
            let lost_lfe = r.0.iter().filter(|s| !m.contains(**s) && s.is_lfe()).count();
            let added = missing(m, &r);
            (lost, lost_lfe, added)
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Speaker::*;

    #[test]
    fn exact_and_replacement() {
        let allowed = vec![
            ChMap::stereo(),
            ChMap::new(&[FL, FR, FC, LFE, SL, SR]),
            ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR]),
        ];
        let src = ChMap::new(&[FL, FR, FC, LFE, BL, BR]);
        assert_eq!(select(&src, &allowed), Some(allowed[1].clone()));
        assert_eq!(select(&ChMap::stereo(), &allowed), Some(ChMap::stereo()));
    }

    #[test]
    fn fallback_to_stereo() {
        let allowed = vec![ChMap::mono(), ChMap::stereo()];
        let src = ChMap::from_channels(12);
        assert_eq!(select(&src, &allowed), Some(ChMap::stereo()));
    }

    #[test]
    fn repli_garde_le_lfe() {
        // 7.1 vers une sortie 5.1 : le 5.0 perd autant de voies principales,
        // mais aussi le LFE.
        let cinq_zero = ChMap::new(&[FL, FR, FC, BL, BR]);
        let cinq_un = ChMap::new(&[FL, FR, FC, LFE, BL, BR]);
        let allowed = vec![ChMap::stereo(), cinq_zero, cinq_un.clone()];
        assert_eq!(select(&ChMap::from_channels(8), &allowed), Some(cinq_un));
    }
}
