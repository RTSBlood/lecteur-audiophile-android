//! Filtres audio. `resample` est le portage de `filters/f_swresample.c` de
//! mpv ; les autres filtres (égaliseur, crossfeed, binaural, limiteur) sont
//! implémentés en Rust pur et opèrent sur du PCM flottant entrelacé.

pub mod binaural;
pub mod biquad;
pub mod crossfeed;
pub mod dynamics;
pub mod eq;
pub mod resample;

/// Bloc PCM flottant entrelacé.
#[derive(Clone, Debug, Default)]
pub struct PcmBlock {
    pub data: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}

impl PcmBlock {
    pub fn new(channels: usize, rate: u32) -> Self {
        PcmBlock {
            data: Vec::new(),
            channels,
            rate,
        }
    }

    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.data.len() / self.channels
        }
    }

    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.rate.max(1) as f64
    }

    pub fn apply_gain(&mut self, g: f32) {
        if g != 1.0 {
            for s in &mut self.data {
                *s *= g;
            }
        }
    }

    /// Supprime les `n` premières trames.
    pub fn skip_frames(&mut self, n: usize) {
        let n = n.min(self.frames()) * self.channels;
        self.data.drain(..n);
    }

    /// Garde les `n` premières trames.
    pub fn truncate_frames(&mut self, n: usize) {
        self.data.truncate(n * self.channels);
    }
}
