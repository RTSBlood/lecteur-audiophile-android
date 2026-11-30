//! Égaliseur paramétrique multibande et préréglages.

use super::biquad::{Coeffs, State};
use super::PcmBlock;
use crate::platform::{default_eq_bands, EqBand};
use crate::util::db_to_gain;

pub struct Equalizer {
    bands: Vec<EqBand>,
    preamp: f32,
    rate: u32,
    channels: usize,
    coeffs: Vec<Coeffs>,
    states: Vec<Vec<State>>,
}

impl Equalizer {
    pub fn new() -> Self {
        Equalizer {
            bands: Vec::new(),
            preamp: 1.0,
            rate: 0,
            channels: 0,
            coeffs: Vec::new(),
            states: Vec::new(),
        }
    }

    /// Met à jour les bandes ; l'état des filtres est conservé si la structure
    /// ne change pas (pas de clic lors du réglage en direct).
    pub fn configure(&mut self, bands: &[EqBand], preamp_db: f32) {
        let structure_changed = bands.len() != self.bands.len();
        self.bands = bands.to_vec();
        self.preamp = db_to_gain(preamp_db);
        if structure_changed {
            self.rate = 0;
        } else if self.rate > 0 {
            self.compute();
        }
    }

    fn compute(&mut self) {
        self.coeffs = self
            .bands
            .iter()
            .map(|b| {
                if b.gain_db.abs() < 0.01 && matches!(b.kind, crate::platform::EqBandType::Crete | crate::platform::EqBandType::PlateauGrave | crate::platform::EqBandType::PlateauAigu) {
                    Coeffs::IDENTITY
                } else {
                    Coeffs::design(b.kind, b.frequency as f64, b.gain_db as f64, b.q as f64, self.rate as f64)
                }
            })
            .collect();
    }

    fn prepare(&mut self, rate: u32, channels: usize) {
        if rate != self.rate || channels != self.channels {
            self.rate = rate;
            self.channels = channels;
            self.compute();
            self.states = vec![vec![State::default(); channels]; self.bands.len()];
        }
    }

    pub fn reset(&mut self) {
        for b in &mut self.states {
            for s in b.iter_mut() {
                *s = State::default();
            }
        }
    }

    pub fn process(&mut self, block: &mut PcmBlock) {
        self.prepare(block.rate, block.channels);
        let ch = block.channels;
        if ch == 0 {
            return;
        }
        let pre = self.preamp;
        for frame in block.data.chunks_exact_mut(ch) {
            for (c, s) in frame.iter_mut().enumerate() {
                let mut x = (*s * pre) as f64;
                for (bi, coeffs) in self.coeffs.iter().enumerate() {
                    x = self.states[bi][c].process(coeffs, x);
                }
                *s = x as f32;
            }
        }
    }
}

impl Default for Equalizer {
    fn default() -> Self {
        Self::new()
    }
}

/// Réponse globale en dB à une fréquence donnée (courbe de l'écran EQ).
pub fn response_db(bands: &[EqBand], preamp_db: f32, freq: f32) -> f32 {
    let rate = 48000.0;
    let mut mag = db_to_gain(preamp_db) as f64;
    for b in bands {
        let c = Coeffs::design(b.kind, b.frequency as f64, b.gain_db as f64, b.q as f64, rate);
        mag *= c.magnitude(freq as f64, rate);
    }
    (20.0 * mag.max(1e-9).log10()) as f32
}

/// Préréglage nommé (gains des 10 bandes standard).
pub struct Preset {
    pub name: &'static str,
    pub gains: [f32; 10],
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "Plat", gains: [0.0; 10] },
    Preset { name: "Basses renforcées", gains: [6.0, 5.0, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0] },
    Preset { name: "Aigus renforcés", gains: [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 2.0, 3.5, 4.5, 5.0] },
    Preset { name: "Voix", gains: [-2.0, -1.5, -1.0, 1.0, 3.0, 3.5, 3.0, 1.5, 0.0, -1.0] },
    Preset { name: "Rock", gains: [4.5, 3.5, 2.0, -0.5, -1.5, -0.5, 1.5, 3.0, 3.5, 4.0] },
    Preset { name: "Pop", gains: [-1.0, 0.5, 2.0, 3.0, 3.5, 2.5, 1.0, 0.0, -0.5, -1.0] },
    Preset { name: "Jazz", gains: [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0] },
    Preset { name: "Classique", gains: [3.5, 2.5, 1.5, 1.0, -0.5, -0.5, 0.0, 1.5, 2.5, 3.0] },
    Preset { name: "Électro", gains: [5.0, 4.0, 1.5, 0.0, -1.5, 1.0, 0.5, 1.5, 4.0, 4.5] },
    Preset { name: "Acoustique", gains: [3.0, 3.0, 2.0, 1.0, 1.5, 1.0, 2.0, 2.5, 2.0, 1.5] },
    Preset { name: "Hip-hop", gains: [5.0, 4.0, 1.5, 3.0, -1.0, -1.0, 1.5, -0.5, 1.5, 2.5] },
    Preset { name: "Loudness", gains: [5.0, 4.0, 1.5, 0.0, -1.0, 0.0, -0.5, 1.0, 3.5, 4.0] },
    Preset { name: "Écoute nocturne", gains: [-3.0, -2.0, -1.0, 0.0, 1.0, 1.5, 1.0, 0.0, -1.5, -3.0] },
];

/// Displayed name of a preset. Preset identifiers (`PRESETS[i].name`,
/// « Personnalisé ») are stored in the settings and stay unchanged; only
/// their label is translated.
pub fn preset_label(name: &str) -> String {
    let key = match name {
        "Plat" => "eq_flat",
        "Basses renforcées" => "eq_bass_boost",
        "Aigus renforcés" => "eq_treble_boost",
        "Voix" => "eq_vocal",
        "Classique" => "eq_classical",
        "Électro" => "eq_electro",
        "Acoustique" => "eq_acoustic",
        "Écoute nocturne" => "eq_night",
        "Personnalisé" => "eq_custom",
        other => return other.to_string(),
    };
    crate::i18n::t(key).to_string()
}

pub fn preset_bands(name: &str) -> Option<Vec<EqBand>> {
    let p = PRESETS.iter().find(|p| p.name == name)?;
    let mut bands = default_eq_bands();
    for (b, g) in bands.iter_mut().zip(p.gains.iter()) {
        b.gain_db = *g;
    }
    Some(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_is_transparent() {
        let mut eq = Equalizer::new();
        eq.configure(&preset_bands("Plat").unwrap(), 0.0);
        let mut b = PcmBlock {
            data: (0..2000).map(|i| ((i as f32) * 0.01).sin() * 0.5).collect(),
            channels: 2,
            rate: 48000,
        };
        let orig = b.data.clone();
        eq.process(&mut b);
        for (a, o) in b.data.iter().zip(orig.iter()) {
            assert!((a - o).abs() < 1e-6);
        }
    }

    #[test]
    fn boost_response() {
        let bands = preset_bands("Basses renforcées").unwrap();
        assert!(response_db(&bands, 0.0, 31.0) > 4.0);
        assert!(response_db(&bands, 0.0, 10000.0).abs() < 1.0);
    }
}
