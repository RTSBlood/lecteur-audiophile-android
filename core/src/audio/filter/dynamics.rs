//! Volume logiciel, atténuation (« ducking »), fondus et limiteur de crête.

use super::PcmBlock;

/// Courbe de volume perceptuelle (cubique, comme le volume logiciel de mpv).
pub fn volume_curve(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * v
}

/// Lisse les variations de gain pour éviter les clics.
pub struct SmoothGain {
    current: f32,
    target: f32,
}

impl SmoothGain {
    pub fn new(g: f32) -> Self {
        SmoothGain {
            current: g,
            target: g,
        }
    }

    pub fn set(&mut self, g: f32) {
        self.target = g;
    }

    pub fn jump(&mut self, g: f32) {
        self.target = g;
        self.current = g;
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn process(&mut self, block: &mut PcmBlock) {
        let ch = block.channels.max(1);
        if self.current == self.target {
            block.apply_gain(self.current);
            return;
        }
        // Rampe de 30 ms.
        let step = 1.0 / (block.rate.max(1) as f32 * 0.03);
        for frame in block.data.chunks_exact_mut(ch) {
            if self.current < self.target {
                self.current = (self.current + step).min(self.target);
            } else {
                self.current = (self.current - step).max(self.target);
            }
            for s in frame.iter_mut() {
                *s *= self.current;
            }
        }
    }
}

/// Limiteur de crête sans anticipation : attaque instantanée, relâchement
/// exponentiel de 150 ms, seuil à −0,3 dBFS. N'agit que si le signal dépasse
/// le seuil (égaliseur ou ReplayGain positifs).
#[derive(Clone, Copy, Debug)]
pub struct Limiter {
    threshold: f32,
    gain: f32,
    release_coef: f32,
    rate: u32,
    pub active_frames: u64,
}

impl Limiter {
    pub fn new() -> Self {
        Limiter {
            threshold: 0.966,
            gain: 1.0,
            release_coef: 0.0,
            rate: 0,
            active_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn process(&mut self, block: &mut PcmBlock) {
        let (ch, rate) = (block.channels, block.rate);
        self.process_slice(&mut block.data, ch, rate);
    }

    /// Variante sur un tableau entrelacé (rendu temps réel, sans allocation).
    pub fn process_slice(&mut self, data: &mut [f32], channels: usize, rate: u32) {
        let ch = channels.max(1);
        if rate != self.rate {
            self.rate = rate;
            self.release_coef = (-1.0 / (0.15 * rate.max(1) as f32)).exp();
        }
        for frame in data.chunks_exact_mut(ch) {
            let peak = frame.iter().fold(0f32, |m, s| m.max(s.abs()));
            let needed = if peak > self.threshold {
                self.threshold / peak
            } else {
                1.0
            };
            if needed < self.gain {
                self.gain = needed;
            } else {
                self.gain = needed + (self.gain - needed) * self.release_coef;
            }
            if self.gain < 0.9999 {
                self.active_frames += 1;
                for s in frame.iter_mut() {
                    *s *= self.gain;
                }
            }
        }
    }
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}
