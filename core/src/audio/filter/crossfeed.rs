//! Crossfeed pour casque (algorithme de Bauer « bs2b ») : réduit la
//! séparation stéréo excessive à l'écoute au casque en mélangeant à chaque
//! oreille une version filtrée (passe-bas) et atténuée de l'autre voie.

use super::PcmBlock;
use crate::platform::CrossfeedLevel;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Crossfeed {
    level: CrossfeedLevel,
    rate: u32,
    a0_lo: f64,
    b1_lo: f64,
    a0_hi: f64,
    a1_hi: f64,
    b1_hi: f64,
    gain: f64,
    lo: [f64; 2],
    hi: [f64; 2],
    asis: [f64; 2],
}

impl Crossfeed {
    pub fn new() -> Self {
        Crossfeed {
            level: CrossfeedLevel::Desactive,
            rate: 0,
            a0_lo: 0.0,
            b1_lo: 0.0,
            a0_hi: 1.0,
            a1_hi: 0.0,
            b1_hi: 0.0,
            gain: 1.0,
            lo: [0.0; 2],
            hi: [0.0; 2],
            asis: [0.0; 2],
        }
    }

    pub fn set_level(&mut self, level: CrossfeedLevel) {
        if level != self.level {
            self.level = level;
            self.rate = 0;
        }
    }

    pub fn is_active(&self) -> bool {
        self.level != CrossfeedLevel::Desactive
    }

    /// Fréquence de coupure (Hz) et atténuation du signal croisé (dB).
    fn params(&self) -> (f64, f64) {
        match self.level {
            CrossfeedLevel::Fort => (700.0, 4.5),
            CrossfeedLevel::Moyen => (700.0, 6.0),
            CrossfeedLevel::Leger | CrossfeedLevel::Desactive => (650.0, 9.5),
        }
    }

    fn init(&mut self, rate: u32) {
        self.rate = rate;
        let (fc_lo, feed) = self.params();
        let srate = rate as f64;
        let gb_lo = feed * -5.0 / 6.0 - 3.0;
        let gb_hi = feed / 6.0 - 3.0;
        let g_lo = 10f64.powf(gb_lo / 20.0);
        let g_hi = 1.0 - 10f64.powf(gb_hi / 20.0);
        let fc_hi = fc_lo * 2f64.powf((gb_lo - 20.0 * g_hi.log10()) / 12.0);

        let x = (-2.0 * PI * fc_lo / srate).exp();
        self.b1_lo = x;
        self.a0_lo = g_lo * (1.0 - x);

        let x = (-2.0 * PI * fc_hi / srate).exp();
        self.b1_hi = x;
        self.a0_hi = 1.0 - g_hi * (1.0 - x);
        self.a1_hi = -x;

        self.gain = 1.0 / (1.0 - g_hi + g_lo);
        self.lo = [0.0; 2];
        self.hi = [0.0; 2];
        self.asis = [0.0; 2];
    }

    pub fn reset(&mut self) {
        self.lo = [0.0; 2];
        self.hi = [0.0; 2];
        self.asis = [0.0; 2];
    }

    pub fn level(&self) -> CrossfeedLevel {
        self.level
    }

    pub fn process(&mut self, block: &mut PcmBlock) {
        let (ch, rate) = (block.channels, block.rate);
        self.process_slice(&mut block.data, ch, rate);
    }

    /// Variante sur un tableau entrelacé (rendu temps réel, sans allocation).
    pub fn process_slice(&mut self, data: &mut [f32], channels: usize, rate: u32) {
        if !self.is_active() || channels != 2 {
            return;
        }
        if self.rate != rate {
            self.init(rate);
        }
        for fr in data.chunks_exact_mut(2) {
            let input = [fr[0] as f64, fr[1] as f64];
            for c in 0..2 {
                self.lo[c] = self.a0_lo * input[c] + self.b1_lo * self.lo[c];
                self.hi[c] = self.a0_hi * input[c] + self.a1_hi * self.asis[c] + self.b1_hi * self.hi[c];
                self.asis[c] = input[c];
            }
            fr[0] = ((self.hi[0] + self.lo[1]) * self.gain) as f32;
            fr[1] = ((self.hi[1] + self.lo[0]) * self.gain) as f32;
        }
    }
}

impl Default for Crossfeed {
    fn default() -> Self {
        Self::new()
    }
}
