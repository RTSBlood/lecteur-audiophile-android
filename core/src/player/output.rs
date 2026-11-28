//! Choix de la configuration de sortie et conversion vers le format du
//! périphérique (équivalent de la négociation `ao_init_best` + `af_format`).

use crate::audio::chmap::{ChMap, Speaker};
use crate::audio::chmap_sel;
use crate::audio::filter::PcmBlock;
use crate::audio::format::{ContentKind, OutFormat, OutputConfig};
use crate::demux::StreamInfo;
use crate::platform::{AudioSettings, DeviceCaps};

use super::pipeline::PcmTarget;

use Speaker::*;

/// Dispositions que le Spatializer d'Android accepte en entrée.
fn spatializer_layouts() -> Vec<ChMap> {
    vec![
        ChMap::stereo(),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR]),
        ChMap::new(&[FL, FR, FC, LFE, SL, SR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TFL, TFR, TBL, TBR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR]),
    ]
}

/// Dispositions de sortie AAudio (portage de `aaudio_chmaps` de mpv).
fn aaudio_layouts(max_channels: usize) -> Vec<ChMap> {
    let all = vec![
        ChMap::stereo(),
        ChMap::new(&[FL, FR, LFE]),
        ChMap::new(&[FL, FR, FC]),
        ChMap::new(&[FL, FR, FC, LFE]),
        ChMap::new(&[FL, FR, BL, BR]),
        ChMap::new(&[FL, FR, SL, SR]),
        ChMap::new(&[FL, FR, FC, BL, BR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR]),
        ChMap::new(&[FL, FR, FC, LFE, SL, SR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, BC]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TFL, TFR, TBL, TBR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR, WL, WR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR, TSL, TSR, WL, WR]),
    ];
    all.into_iter().filter(|m| m.num() <= max_channels.max(2)).collect()
}

/// Fréquence de sortie demandée : toujours la fréquence native du morceau,
/// sauf réglage explicite de l'utilisateur (fréquence fixe, ou plafond
/// atteint par divisions entières : 352,8 k → 176,4 k → 88,2 k). Les
/// capacités annoncées par Android (souvent 48 kHz seulement sur le
/// haut-parleur ou en Bluetooth) ne servent plus à rééchantillonner : la
/// sortie est d'abord ouverte à la fréquence native, et l'application ne
/// rééchantillonne que si cette ouverture échoue (`fallback_rates`).
pub fn choose_rate(src: u32, settings: &AudioSettings) -> u32 {
    if settings.fixed_sample_rate > 0 {
        return settings.fixed_sample_rate;
    }
    let mut rate = if src == 0 { 48_000 } else { src };
    let max = settings.max_sample_rate;
    if max > 0 {
        while rate > max {
            if rate % 2 == 0 && rate / 2 >= 32_000 {
                rate /= 2;
            } else {
                rate = max;
            }
        }
    }
    rate.max(8_000)
}

/// Fréquences de repli si la sortie refuse la fréquence native : divisions
/// entières (rééchantillonnage le plus simple), puis 48 kHz.
pub fn fallback_rates(rate: u32) -> Vec<u32> {
    let mut v = Vec::new();
    let mut r = rate;
    while r % 2 == 0 && r / 2 >= 44_100 {
        r /= 2;
        v.push(r);
    }
    if !v.contains(&48_000) && rate != 48_000 {
        v.push(48_000);
    }
    v
}

/// Décision complète pour un flux PCM.
pub fn decide(info: &StreamInfo, decoded_layout: Option<&ChMap>, decoded_rate: u32, settings: &AudioSettings, caps: &DeviceCaps) -> (OutputConfig, PcmTarget) {
    let src = decoded_layout.cloned().unwrap_or_else(|| info.channels.clone());
    let src_rate = if decoded_rate > 0 { decoded_rate } else { info.sample_rate };
    let rate = choose_rate(src_rate, settings);

    let mut spatialize = false;
    let mut binaural = false;
    let layout = if src.num() <= 2 {
        ChMap::stereo()
    } else if settings.spatial_audio
        && caps.api_level >= 32
        && caps.spatializer_available
        && caps.spatializer_enabled
        && caps.spatializer_multichannel
        && caps.output_kind.is_headphones()
    {
        spatialize = true;
        chmap_sel::select(&src, &spatializer_layouts()).unwrap_or_else(ChMap::stereo)
    } else if caps.max_channels > 2 && caps.api_level >= 32 {
        chmap_sel::select(&src, &aaudio_layouts(caps.max_channels as usize)).unwrap_or_else(ChMap::stereo)
    } else {
        binaural = settings.headphone_virtualizer && caps.output_kind.is_headphones();
        ChMap::stereo()
    };

    let config = OutputConfig {
        format: OutFormat::F32,
        rate,
        chmap: layout.aaudio_order(),
        content: ContentKind::Pcm,
        spatialize: spatialize || (settings.spatial_audio && layout.num() <= 2 && !binaural),
    };
    let target = PcmTarget {
        rate,
        layout: layout.native_order(),
        binaural,
    };
    (config, target)
}

/// Cible PCM correspondant à une sortie déjà ouverte (lecture sans blanc,
/// fondu enchaîné ou configuration imposée par le système).
pub fn target_for_output(cfg: &OutputConfig, binaural_wanted: bool) -> PcmTarget {
    PcmTarget {
        rate: cfg.rate,
        layout: cfg.chmap.native_order(),
        binaural: binaural_wanted && cfg.chmap.num() == 2,
    }
}

/// Mise en forme pour le tampon de sortie : flottant 32 bits entrelacé dans
/// l'ordre des canaux du périphérique. La conversion vers le format du
/// périphérique (entier exact, dither 16 bits si le signal a été traité) est
/// faite par le rendu temps réel.
pub struct DeviceWriter {
    perm: Option<Vec<usize>>,
}

impl DeviceWriter {
    pub fn new(cfg: &OutputConfig) -> Self {
        let native = cfg.chmap.native_order();
        DeviceWriter {
            perm: native.reorder_to(&cfg.chmap),
        }
    }

    pub fn convert(&mut self, block: &PcmBlock, out: &mut Vec<u8>) {
        let ch = block.channels.max(1);
        out.clear();
        out.reserve(block.data.len() * 4);
        match &self.perm {
            None => {
                for s in &block.data {
                    out.extend_from_slice(&s.to_le_bytes());
                }
            }
            Some(p) => {
                for frame in block.data.chunks_exact(ch) {
                    for c in 0..ch {
                        out.extend_from_slice(&frame[p[c]].to_le_bytes());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequence_native_sans_plafond() {
        // Les capacités annoncées (48 kHz) n'imposent plus de rééchantillonnage.
        let s = AudioSettings::default();
        assert_eq!(choose_rate(192_000, &s), 192_000);
        assert_eq!(choose_rate(96_000, &s), 96_000);
        assert_eq!(choose_rate(44_100, &s), 44_100);
        let mut c = DeviceCaps::default();
        c.max_sample_rate = 48_000;
        let info = StreamInfo {
            channels: ChMap::stereo(),
            sample_rate: 96_000,
            ..Default::default()
        };
        let (cfg, target) = decide(&info, None, 0, &s, &c);
        assert_eq!(cfg.rate, 96_000);
        assert_eq!(target.rate, 96_000);
    }

    #[test]
    fn plafond_utilisateur_par_division_entiere() {
        let mut s = AudioSettings::default();
        s.max_sample_rate = 96_000;
        assert_eq!(choose_rate(352_800, &s), 88_200);
        assert_eq!(choose_rate(44_100, &s), 44_100);
        assert_eq!(choose_rate(192_000, &s), 96_000);
        s.fixed_sample_rate = 48_000;
        assert_eq!(choose_rate(44_100, &s), 48_000);
    }

    #[test]
    fn replis() {
        assert_eq!(fallback_rates(352_800), vec![176_400, 88_200, 44_100, 48_000]);
        assert_eq!(fallback_rates(96_000), vec![48_000]);
        assert_eq!(fallback_rates(48_000), Vec::<u32>::new());
    }

    #[test]
    fn multichannel_on_speaker_downmixes() {
        let s = AudioSettings::default();
        let c = DeviceCaps::default();
        let info = StreamInfo {
            channels: ChMap::from_channels(6).native_order(),
            sample_rate: 48_000,
            ..Default::default()
        };
        let (cfg, target) = decide(&info, None, 0, &s, &c);
        assert_eq!(cfg.channels(), 2);
        assert!(!target.binaural);
    }
}
