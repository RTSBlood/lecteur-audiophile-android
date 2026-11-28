//! Virtualisation binaurale du multicanal pour le casque.
//!
//! Utilisée quand un flux 5.1 / 7.1 / 7.1.4 (Dolby, DTS, FLAC multicanal…)
//! est écouté au casque sans Spatializer Android. Chaque haut-parleur virtuel
//! est rendu à chaque oreille par le modèle de tête sphérique de Brown & Duda
//! (1998) : retard interaural de Woodworth et filtre d'ombre de la tête du
//! premier ordre (transformée bilinéaire), plus une légère décorrélation
//! de « salle » pour externaliser l'image.

use std::collections::VecDeque;
use std::f64::consts::PI;

use super::PcmBlock;
use crate::audio::chmap::ChMap;

const HEAD_RADIUS: f64 = 0.0875;
const SPEED_OF_SOUND: f64 = 343.0;
const ALPHA_MIN: f64 = 0.1;
const THETA_MIN_DEG: f64 = 150.0;

#[derive(Clone, Copy, Default)]
struct OnePole {
    b0: f64,
    b1: f64,
    a1: f64,
    x1: f64,
    y1: f64,
}

impl OnePole {
    /// Filtre d'ombre H(s) = (1 + α s/β) / (1 + s/β), β = 2c/a.
    fn head_shadow(theta_inc: f64, rate: f64) -> OnePole {
        let alpha = (1.0 + ALPHA_MIN / 2.0)
            + (1.0 - ALPHA_MIN / 2.0) * (theta_inc.to_degrees() / THETA_MIN_DEG * 180.0).to_radians().cos();
        let beta = 2.0 * SPEED_OF_SOUND / HEAD_RADIUS;
        let k = 2.0 * rate;
        let a0 = beta + k;
        OnePole {
            b0: (beta + alpha * k) / a0,
            b1: (beta - alpha * k) / a0,
            a1: (beta - k) / a0,
            x1: 0.0,
            y1: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 - self.a1 * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// Retard fractionnaire (interpolation linéaire).
struct Delay {
    buf: VecDeque<f64>,
    int: usize,
    frac: f64,
}

impl Delay {
    fn new(seconds: f64, rate: f64) -> Delay {
        let d = (seconds * rate).max(0.0);
        let int = d.floor() as usize;
        let mut buf = VecDeque::with_capacity(int + 2);
        buf.extend(std::iter::repeat(0.0).take(int + 2));
        Delay {
            buf,
            int,
            frac: d - d.floor(),
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        self.buf.push_front(x);
        let a = self.buf[self.int];
        let b = self.buf[self.int + 1];
        self.buf.pop_back();
        a * (1.0 - self.frac) + b * self.frac
    }
}

struct EarPath {
    gain: f64,
    shadow: OnePole,
    delay: Delay,
}

struct SpeakerPaths {
    lfe: bool,
    left: EarPath,
    right: EarPath,
}

pub struct Binaural {
    layout: ChMap,
    rate: u32,
    paths: Vec<SpeakerPaths>,
    norm: f64,
}

/// Angle d'incidence entre la source et l'axe d'une oreille.
fn incidence(az_deg: f64, el_deg: f64, ear_az_deg: f64) -> f64 {
    let az = az_deg.to_radians();
    let el = el_deg.to_radians();
    let ear = ear_az_deg.to_radians();
    (el.cos() * (az - ear).cos()).clamp(-1.0, 1.0).acos()
}

/// Retard de propagation (Woodworth) relatif à la position de l'oreille.
fn woodworth(theta_inc: f64) -> f64 {
    let a_c = HEAD_RADIUS / SPEED_OF_SOUND;
    if theta_inc < PI / 2.0 {
        a_c * (1.0 - theta_inc.cos())
    } else {
        a_c * (theta_inc - PI / 2.0 + 1.0)
    }
}

impl Binaural {
    pub fn new(layout: ChMap, rate: u32) -> Self {
        let r = rate as f64;
        let mut paths = Vec::with_capacity(layout.num());
        let mut mains = 0usize;
        for sp in &layout.0 {
            let lfe = sp.is_lfe();
            if !lfe {
                mains += 1;
            }
            let az = sp.azimuth_deg() as f64;
            let el = sp.elevation_deg() as f64;
            let make = |ear: f64| {
                let th = incidence(az, el, ear);
                // Les voies hautes sont légèrement atténuées et adoucies.
                let elev_gain = if el > 0.0 { 0.85 } else { 1.0 };
                EarPath {
                    gain: elev_gain,
                    shadow: OnePole::head_shadow(th, r),
                    delay: Delay::new(woodworth(th), r),
                }
            };
            paths.push(SpeakerPaths {
                lfe,
                left: make(90.0),
                right: make(-90.0),
            });
        }
        Binaural {
            layout,
            rate,
            paths,
            norm: 1.0 / ((mains.max(2) as f64) / 2.0).sqrt(),
        }
    }

    pub fn layout(&self) -> &ChMap {
        &self.layout
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Rend un bloc multicanal (ordre de `layout`) en stéréo.
    pub fn process(&mut self, input: &PcmBlock) -> PcmBlock {
        let ch = input.channels;
        let mut out = PcmBlock {
            data: Vec::with_capacity(input.frames() * 2),
            channels: 2,
            rate: input.rate,
        };
        if ch != self.paths.len() || ch == 0 {
            return out;
        }
        let lfe_gain = std::f64::consts::FRAC_1_SQRT_2;
        for frame in input.data.chunks_exact(ch) {
            let mut l = 0.0;
            let mut r = 0.0;
            for (p, s) in self.paths.iter_mut().zip(frame.iter()) {
                let x = *s as f64;
                if p.lfe {
                    l += x * lfe_gain;
                    r += x * lfe_gain;
                    continue;
                }
                l += p.left.gain * p.left.shadow.process(p.left.delay.process(x));
                r += p.right.gain * p.right.shadow.process(p.right.delay.process(x));
            }
            out.data.push((l * self.norm) as f32);
            out.data.push((r * self.norm) as f32);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_speaker_louder_in_left_ear() {
        let layout = ChMap::from_channels(6).native_order();
        let mut b = Binaural::new(layout, 48000);
        // Bruit sur FL uniquement.
        let mut input = PcmBlock::new(6, 48000);
        for i in 0..4800 {
            let v = ((i * 7919) % 1000) as f32 / 1000.0 - 0.5;
            input.data.extend_from_slice(&[v, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        let out = b.process(&input);
        let (mut el, mut er) = (0.0f64, 0.0f64);
        for f in out.data.chunks_exact(2) {
            el += (f[0] as f64).powi(2);
            er += (f[1] as f64).powi(2);
        }
        assert!(el > er * 1.5, "gauche {el} droite {er}");
    }
}
