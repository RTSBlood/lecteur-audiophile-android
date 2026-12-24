//! Libellés dérivés de la qualité d'un morceau : badges et résumé du format.
//! Module sans dépendance native (testé sur l'hôte).

use crate::audio::quality::{self, QualityTier};

use super::models::AudioBadge;

pub fn badges(lossless: bool, hires: bool, dsd: bool, immersive: &str, channels: u32) -> Vec<AudioBadge> {
    let mut b = Vec::new();
    if immersive.contains("Atmos") || immersive == "Dolby AC-4" {
        b.push(AudioBadge::DolbyAtmos);
    } else if immersive.starts_with("Dolby") {
        b.push(AudioBadge::DolbyAudio);
    } else if immersive == "DTS:X" {
        b.push(AudioBadge::DtsX);
    } else if immersive.starts_with("DTS") {
        b.push(AudioBadge::Dts);
    } else if channels > 2 {
        b.push(AudioBadge::Multicanal);
    }
    if dsd {
        b.push(AudioBadge::Dsd);
    }
    if hires {
        b.push(AudioBadge::HiResLossless);
    } else if lossless {
        b.push(AudioBadge::Lossless);
    }
    b
}

/// Disposition des canaux enregistrée à l'analyse, dans la langue d'alors :
/// la redonne dans la langue actuelle.
pub fn layout_label(stored: &str, channels: u32) -> String {
    for key in ["ch_stereo", "ch_none"] {
        if crate::i18n::all(key).any(|l| l == stored) {
            return crate::i18n::t(key).into();
        }
    }
    let n = channels.to_string();
    if crate::i18n::all("n_channels").any(|l| l.replace("{0}", &n) == stored) {
        return crate::i18n::tf("n_channels", &[&channels]);
    }
    stored.to_string()
}

pub fn khz_label(rate: u32) -> String {
    let k = rate as f64 / 1000.0;
    if (k - k.round()).abs() < 1e-6 {
        format!("{} kHz", k.round() as u64)
    } else {
        crate::i18n::dec(format!("{:.1} kHz", k))
    }
}

/// Résumé du format, classé par la règle commune (`audio::quality`) :
/// « Hi-Res Lossless · FLAC 24 bits / 96 kHz », « Lossless · ALAC 16 bits /
/// 44,1 kHz », « AAC · 256 kb/s · 44,1 kHz ».
pub fn format_summary(codec: &str, bits: u32, rate: u32, bitrate_kbps: u32, lossless: bool, dsd: bool) -> String {
    let tier = quality::tier(lossless, bits, rate, dsd);
    if dsd {
        return format!(
            "{} · {codec} · {} MHz",
            tier.label(),
            crate::i18n::dec(format!("{:.1}", rate as f64 / 1e6))
        );
    }
    match tier {
        QualityTier::Lossy => {
            let mut parts = vec![codec.to_string()];
            if bitrate_kbps > 0 {
                parts.push(format!("{bitrate_kbps} kb/s"));
            }
            if rate > 0 {
                parts.push(khz_label(rate));
            }
            parts.join(" · ")
        }
        _ => {
            let mut tech = codec.to_string();
            match (bits > 1, rate > 0) {
                (true, true) => tech.push_str(&format!(" {} / {}", crate::i18n::tf("bits", &[&bits]), khz_label(rate))),
                (true, false) => tech.push_str(&format!(" {}", crate::i18n::tf("bits", &[&bits]))),
                (false, true) => tech.push_str(&format!(" {}", khz_label(rate))),
                (false, false) => {}
            }
            format!("{} · {tech}", tier.label())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::quality;

    #[test]
    fn resume_du_format_selon_la_regle() {
        crate::i18n::set_language("fr");
        assert_eq!(format_summary("FLAC", 24, 96_000, 2800, true, false), "Hi-Res Lossless · FLAC 24 bits / 96 kHz");
        assert_eq!(format_summary("FLAC", 24, 48_000, 1500, true, false), "Lossless · FLAC 24 bits / 48 kHz");
        assert_eq!(format_summary("ALAC", 16, 96_000, 1500, true, false), "Lossless · ALAC 16 bits / 96 kHz");
        assert_eq!(format_summary("AAC", 0, 96_000, 256, false, false), "AAC · 256 kb/s · 96 kHz");
        assert_eq!(format_summary("DSD64", 1, 2_822_400, 5600, true, true), "Hi-Res Lossless · DSD64 · 2,8 MHz");
        let b = badges(true, quality::is_hires_lossless(true, 24, 88_200, false), false, "", 2);
        assert_eq!(b, vec![AudioBadge::HiResLossless]);
        let b = badges(true, quality::is_hires_lossless(true, 24, 48_000, false), false, "", 2);
        assert_eq!(b, vec![AudioBadge::Lossless]);
    }
}
