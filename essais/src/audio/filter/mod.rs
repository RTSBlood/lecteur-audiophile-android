//! Filtres du cœur ; seul `resample` est une doublure.

#[path = "../../../../core/src/audio/filter/binaural.rs"]
pub mod binaural;
#[path = "../../../../core/src/audio/filter/biquad.rs"]
pub mod biquad;
#[path = "../../../../core/src/audio/filter/crossfeed.rs"]
pub mod crossfeed;
#[path = "../../../../core/src/audio/filter/dynamics.rs"]
pub mod dynamics;
#[path = "../../../../core/src/audio/filter/eq.rs"]
pub mod eq;
pub mod resample;

/// Copie de `PcmBlock` (`core/src/audio/filter/mod.rs`).
#[derive(Clone, Debug, Default)]
pub struct PcmBlock {
    pub data: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}

impl PcmBlock {
    pub fn new(channels: usize, rate: u32) -> Self {
        PcmBlock { data: Vec::new(), channels, rate }
    }
    pub fn frames(&self) -> usize {
        if self.channels == 0 { 0 } else { self.data.len() / self.channels }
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
    pub fn skip_frames(&mut self, n: usize) {
        let n = n.min(self.frames()) * self.channels;
        self.data.drain(..n);
    }
    pub fn truncate_frames(&mut self, n: usize) {
        self.data.truncate(n * self.channels);
    }
}
