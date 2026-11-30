//! Formats d'échantillons côté sortie et description de la configuration de
//! sortie (équivalent de `audio/format.c` + champs de `struct ao` de mpv).

use super::chmap::ChMap;

/// Format transmis au périphérique.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutFormat {
    I16,
    /// Entiers 24 bits sur 3 octets (AAudio API 31+).
    I24,
    I32,
    F32,
    /// Flux compressé encapsulé IEC 61937 (S/PDIF, HDMI), transporté comme du
    /// PCM 16 bits stéréo ou 8 canaux.
    Iec61937,
}

impl OutFormat {
    pub fn bytes_per_sample(self) -> usize {
        match self {
            OutFormat::I16 | OutFormat::Iec61937 => 2,
            OutFormat::I24 => 3,
            OutFormat::I32 | OutFormat::F32 => 4,
        }
    }

    /// Code `aaudio_format_t`.
    pub fn aaudio_code(self) -> i32 {
        match self {
            OutFormat::I16 => 1,
            OutFormat::F32 => 2,
            OutFormat::I24 => 3,
            OutFormat::I32 => 4,
            OutFormat::Iec61937 => 5,
        }
    }

    /// Format correspondant à un code `aaudio_format_t`.
    pub fn from_aaudio_code(code: i32) -> Option<OutFormat> {
        match code {
            1 => Some(OutFormat::I16),
            2 => Some(OutFormat::F32),
            3 => Some(OutFormat::I24),
            4 => Some(OutFormat::I32),
            5 => Some(OutFormat::Iec61937),
            _ => None,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            OutFormat::I16 | OutFormat::Iec61937 => 16,
            OutFormat::I24 => 24,
            OutFormat::I32 => 32,
            OutFormat::F32 => 32,
        }
    }

    /// Format entier : les échantillons y sont transmis exactement.
    pub fn is_integer(self) -> bool {
        matches!(self, OutFormat::I16 | OutFormat::I24 | OutFormat::I32)
    }

    /// Résolution entière qui transite sans perte par ce format (0 si aucune
    /// limite propre, pour le flottant : 24 bits de mantisse).
    pub fn exact_bits(self) -> u32 {
        match self {
            OutFormat::I16 | OutFormat::Iec61937 => 16,
            OutFormat::I24 | OutFormat::F32 => 24,
            OutFormat::I32 => 32,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OutFormat::I16 => crate::i18n::t("fmt_pcm16"),
            OutFormat::I24 => crate::i18n::t("fmt_pcm24"),
            OutFormat::I32 => crate::i18n::t("fmt_pcm32"),
            OutFormat::F32 => crate::i18n::t("fmt_float32"),
            OutFormat::Iec61937 => "Bitstream IEC 61937",
        }
    }
}

/// Nature du contenu envoyé à la sortie.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContentKind {
    Pcm,
    /// Passthrough compressé (AC-3, E-AC-3, DTS, TrueHD).
    Passthrough,
    /// DSD encapsulé dans du PCM (DoP).
    Dop,
}

/// Configuration d'ouverture de la sortie.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OutputConfig {
    pub format: OutFormat,
    pub rate: u32,
    /// Carte des canaux telle qu'elle est écrite dans le tampon (ordre AAudio).
    pub chmap: ChMap,
    pub content: ContentKind,
    /// Autoriser la spatialisation Android (Spatializer) de ce flux.
    pub spatialize: bool,
}

impl OutputConfig {
    pub fn channels(&self) -> usize {
        self.chmap.num()
    }

    pub fn frame_bytes(&self) -> usize {
        self.format.bytes_per_sample() * self.channels()
    }

    /// Deux configurations permettent un enchaînement sans blanc si la sortie
    /// n'a pas besoin d'être rouverte (« gapless faible » de mpv).
    pub fn gapless_compatible(&self, other: &OutputConfig) -> bool {
        self == other && self.content == ContentKind::Pcm
    }
}
