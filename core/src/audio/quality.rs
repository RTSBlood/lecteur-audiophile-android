//! Classement qualité d'une source : « Hi-Res Lossless », « Lossless » ou
//! avec perte. Règle unique (convention d'Apple Music), utilisée partout :
//! badges des morceaux et des albums, playlist « Haute résolution »,
//! statistiques, résumé du format, inspecteur du trajet du signal et
//! migration de la base.

/// Résolution minimale d'une source haute résolution (bits).
pub const HIRES_MIN_BITS: u32 = 24;
/// Fréquence minimale d'une source haute résolution (Hz) : 88,2 kHz.
pub const HIRES_MIN_RATE: u32 = 88_200;

/// Niveau de qualité d'une source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityTier {
    /// Sans perte, au moins 24 bits et au moins 88,2 kHz (ou DSD).
    HiResLossless,
    /// Sans perte, en deçà du seuil haute résolution.
    Lossless,
    /// Compression avec perte.
    Lossy,
}

/// Règle « Hi-Res Lossless » : codec sans perte, résolution réelle de la
/// source d'au moins 24 bits (entiers 32 bits et flottants 32/64 bits
/// compris) **et** fréquence d'au moins 88,2 kHz. Le DSD (DSD64 et au-delà)
/// est toujours classé en haute résolution.
///
/// `bits` doit être la résolution réelle de la source (`bits_per_raw_sample`
/// ou métadonnées du conteneur), jamais le format de sortie du décodeur.
pub fn is_hires_lossless(lossless: bool, bits: u32, sample_rate: u32, dsd: bool) -> bool {
    if dsd {
        return true;
    }
    lossless && bits >= HIRES_MIN_BITS && sample_rate >= HIRES_MIN_RATE
}

/// Niveau de qualité selon la règle ci-dessus.
pub fn tier(lossless: bool, bits: u32, sample_rate: u32, dsd: bool) -> QualityTier {
    if is_hires_lossless(lossless, bits, sample_rate, dsd) {
        QualityTier::HiResLossless
    } else if lossless || dsd {
        QualityTier::Lossless
    } else {
        QualityTier::Lossy
    }
}

impl QualityTier {
    /// Libellé affiché (mêmes termes que les badges).
    pub fn label(self) -> &'static str {
        match self {
            QualityTier::HiResLossless => "Hi-Res Lossless",
            QualityTier::Lossless => "Lossless",
            QualityTier::Lossy => crate::i18n::t("tier_lossy"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regle_apple_music() {
        // 24 bits / 48 kHz : Lossless seulement.
        assert!(!is_hires_lossless(true, 24, 48_000, false));
        assert_eq!(tier(true, 24, 48_000, false), QualityTier::Lossless);
        // 24 bits / 88,2 kHz : Hi-Res (comme sur Apple Music).
        assert!(is_hires_lossless(true, 24, 88_200, false));
        // 24 bits / 96 kHz : Hi-Res.
        assert!(is_hires_lossless(true, 24, 96_000, false));
        // 16 bits / 96 kHz : Lossless seulement.
        assert!(!is_hires_lossless(true, 16, 96_000, false));
        // 16 bits / 44,1 kHz : Lossless.
        assert!(!is_hires_lossless(true, 16, 44_100, false));
        assert_eq!(tier(true, 16, 44_100, false), QualityTier::Lossless);
        // 24 bits / 44,1 kHz : Lossless.
        assert!(!is_hires_lossless(true, 24, 44_100, false));
        // DSD64 (2,8224 MHz, 1 bit) : Hi-Res.
        assert!(is_hires_lossless(true, 1, 2_822_400, true));
        // Avec perte à 96 kHz : ni l'un ni l'autre.
        assert!(!is_hires_lossless(false, 24, 96_000, false));
        assert_eq!(tier(false, 0, 96_000, false), QualityTier::Lossy);
        // Entiers 32 bits et flottants 32/64 bits comptent.
        assert!(is_hires_lossless(true, 32, 192_000, false));
        assert!(is_hires_lossless(true, 64, 352_800, false));
        // Résolution inconnue : jamais Hi-Res.
        assert!(!is_hires_lossless(true, 0, 192_000, false));
    }
}
