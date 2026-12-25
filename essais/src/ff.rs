//! Doublure des enveloppes FFmpeg.

use crate::error::Result;

pub struct Packet {
    pub pts: i64,
    pub n: usize,
    pub amp: f32,
}

impl Packet {
    pub fn pts(&self) -> Option<i64> {
        Some(self.pts)
    }
}

pub struct Frame {
    pub data: Vec<f32>,
    pub ch: usize,
    pub rate: i32,
    pub pts: i64,
}

impl Frame {
    pub fn nb_samples(&self) -> i32 {
        (self.data.len() / self.ch) as i32
    }
    pub fn sample_rate(&self) -> i32 {
        self.rate
    }
    pub fn pts(&self) -> Option<i64> {
        Some(self.pts)
    }
    pub fn layout(&self) -> Result<ChLayout> {
        Ok(ChLayout { ch: self.ch })
    }
}

pub struct ChLayout {
    ch: usize,
}

impl ChLayout {
    pub fn normalized(&self) -> ChLayout {
        ChLayout { ch: self.ch }
    }
    pub fn mask(&self) -> u64 {
        crate::audio::chmap::ChMap::from_channels(self.ch).to_av_mask()
    }
    pub fn nb_channels(&self) -> i32 {
        self.ch as i32
    }
}

pub fn init() {}
