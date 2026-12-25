//! Doublure du rééchantillonneur : plus proche voisin, canal 0 dupliqué.

use super::PcmBlock;
use crate::error::Result;
use crate::ff::Frame;

pub struct Resampler {
    ch: usize,
    rate: u32,
}

impl Resampler {
    pub fn new(out_mask: u64, out_rate: u32) -> Result<Self> {
        Ok(Resampler { ch: out_mask.count_ones() as usize, rate: out_rate })
    }
    pub fn process(&mut self, f: &Frame) -> Result<PcmBlock> {
        let n_in = f.nb_samples() as usize;
        let n = (n_in as u64 * self.rate as u64 / f.sample_rate() as u64) as usize;
        let mut b = PcmBlock::new(self.ch, self.rate);
        for i in 0..n {
            let s = f.data[(i * n_in / n.max(1)).min(n_in - 1) * f.ch];
            for _ in 0..self.ch {
                b.data.push(s);
            }
        }
        Ok(b)
    }
    pub fn drain(&mut self) -> Result<Option<PcmBlock>> {
        Ok(None)
    }
    pub fn reset(&mut self) {}
}
