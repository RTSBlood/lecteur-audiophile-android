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

/// Amplitude au-delà de laquelle un échantillon est tenu pour invalide
/// (+60 dB au-dessus du maximum normal).
const MAX_SAMPLE: f32 = 1000.0;

/// Dispositions confiées à Android (spatialiseur ou mixeur) : les masques
/// canoniques d'Android (`AudioFormat.CHANNEL_OUT_*`), ceux que produisent
/// ses décodeurs Dolby. Les surround latéraux d'un 5.1 (« 5.1(side) » de
/// FFmpeg) y deviennent les surround arrière du 5.1 d'Android, par simple
/// renommage (coefficient 1, sans mélange) : un spatialiseur dont l'entrée
/// est le 5.1 arrière ne les perd pas.
fn android_layouts() -> Vec<ChMap> {
    vec![
        ChMap::stereo(),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, TFL, TFR, TBL, TBR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TSL, TSR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR, WL, WR]),
        ChMap::new(&[FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR, TSL, TSR, WL, WR]),
    ]
}

/// Le spatialiseur d'Android traitera-t-il le multicanal sur la sortie
/// actuelle ? (réglage « Audio spatial Android » de l'application, audio
/// spatial disponible et activé dans Android, sortie compatible avec le 5.1)
pub fn android_spatializes_multichannel(settings: &AudioSettings, caps: &DeviceCaps) -> bool {
    settings.spatial_audio
        && caps.api_level >= 32
        && caps.spatializer_available
        && caps.spatializer_enabled
        && caps.spatializer_multichannel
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
///
/// Le multicanal (Dolby Atmos, 5.1, 7.1…) est confié au téléphone avec tous
/// ses canaux, comme le fait ExoPlayer (Media3) : le spatialiseur
/// d'Android le restitue (suivi de la tête compris), sinon le mixeur
/// d'Android le mélange lui-même au nombre de voies de la sortie.
/// L'application ne le transforme que dans deux cas :
/// - virtualisation binaurale au casque, si l'utilisateur l'a activée et
///   qu'Android ne peut pas spatialiser ce flux ;
/// - Android 12 et antérieur (pas de masque de canaux dans AAudio) :
///   mélange en stéréo, ou binaural au casque.
///
/// Une sortie HDMI ou USB multicanal reçoit la disposition la plus proche
/// qu'elle accepte.
pub fn decide(info: &StreamInfo, decoded_layout: Option<&ChMap>, decoded_rate: u32, settings: &AudioSettings, caps: &DeviceCaps) -> (OutputConfig, PcmTarget) {
    let src = decoded_layout.cloned().unwrap_or_else(|| info.channels.clone());
    let src_rate = if decoded_rate > 0 { decoded_rate } else { info.sample_rate };
    let rate = choose_rate(src_rate, settings);
    // Masques de canaux AAudio (Android 12L, API 32) : sans eux, Android ne
    // reçoit que des voies sans position.
    let masks = caps.api_level >= 32;

    let mut binaural = false;
    let mut to_android = false;
    let layout = if src.num() <= 2 {
        ChMap::stereo()
    } else if masks && android_spatializes_multichannel(settings, caps) {
        to_android = true;
        chmap_sel::select(&src, &android_layouts()).unwrap_or_else(ChMap::stereo)
    } else if masks && caps.max_channels > 2 {
        chmap_sel::select(&src, &aaudio_layouts(caps.max_channels as usize)).unwrap_or_else(ChMap::stereo)
    } else if settings.headphone_virtualizer && caps.output_kind.is_headphones() {
        binaural = true;
        ChMap::stereo()
    } else if masks {
        // Le mixeur d'Android mélange lui-même (et spatialise si l'audio
        // spatial est activé plus tard : le flux l'autorise).
        to_android = true;
        chmap_sel::select(&src, &android_layouts()).unwrap_or_else(ChMap::stereo)
    } else {
        ChMap::stereo()
    };

    let config = OutputConfig {
        format: OutFormat::F32,
        rate,
        chmap: layout.aaudio_order(),
        content: ContentKind::Pcm,
        // Jamais de seconde virtualisation après le binaural ; pas de
        // spatialisation vers un amplificateur multicanal.
        spatialize: settings.spatial_audio && !binaural && (layout.num() <= 2 || to_android),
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

    /// Un échantillon invalide (NaN, infini, valeur absurde d'un fichier
    /// abîmé) devient du silence : entré dans un filtre, il n'en ressortirait
    /// jamais.
    pub fn convert(&mut self, block: &PcmBlock, out: &mut Vec<u8>) {
        let valid = |s: f32| if s.abs() <= MAX_SAMPLE { s } else { 0.0 };
        let ch = block.channels.max(1);
        out.clear();
        out.reserve(block.data.len() * 4);
        match &self.perm {
            None => {
                for s in &block.data {
                    out.extend_from_slice(&valid(*s).to_le_bytes());
                }
            }
            Some(p) => {
                for frame in block.data.chunks_exact(ch) {
                    for c in 0..ch {
                        out.extend_from_slice(&valid(frame[p[c]]).to_le_bytes());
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
    fn echantillons_invalides_remplaces_par_du_silence() {
        let cfg = OutputConfig {
            format: OutFormat::F32,
            rate: 48_000,
            chmap: ChMap::stereo(),
            content: ContentKind::Pcm,
            spatialize: false,
        };
        let block = PcmBlock {
            data: vec![0.5, f32::NAN, f32::INFINITY, -1.5, f32::MAX, f32::NEG_INFINITY],
            channels: 2,
            rate: 48_000,
        };
        let mut out = Vec::new();
        DeviceWriter::new(&cfg).convert(&block, &mut out);
        let v: Vec<f32> = out.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        assert_eq!(v, vec![0.5, 0.0, 0.0, -1.5, 0.0, 0.0]);
    }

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
        // Android 11 (pas de masque de canaux) : mélange par l'application.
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

    /// Téléphone récent, écouteurs Bluetooth, audio spatial activé.
    fn caps_spatial() -> DeviceCaps {
        DeviceCaps {
            api_level: 35,
            spatializer_available: true,
            spatializer_enabled: true,
            spatializer_multichannel: true,
            spatializer_stereo: true,
            head_tracking: true,
            output_kind: crate::platform::OutputKind::Bluetooth,
            ..DeviceCaps::default()
        }
    }

    fn source(layout: ChMap) -> StreamInfo {
        StreamInfo {
            channels: layout,
            sample_rate: 48_000,
            ..Default::default()
        }
    }

    #[test]
    fn atmos_confie_au_spatialiseur_android() {
        // Le décodeur Dolby rend tous ses canaux : Android les spatialise,
        // l'application ne mélange rien.
        let s = AudioSettings::default();
        let c = caps_spatial();
        let bed = ChMap::new(&[FL, FR, FC, LFE, BL, BR]);
        let (cfg, target) = decide(&source(bed.clone()), Some(&bed), 48_000, &s, &c);
        assert!(cfg.chmap.same_set(&bed));
        assert!(cfg.spatialize && !target.binaural);
        assert!(target.layout.same_set(&bed));
        // 7.1.4 rendu par le décodeur : transmis tel quel.
        let full = ChMap::from_channels(12);
        let (cfg, _) = decide(&source(full.clone()), Some(&full), 48_000, &s, &c);
        assert_eq!(cfg.chmap.describe(), "7.1.4");
        assert!(cfg.spatialize);
        // Même règle sur le haut-parleur, si Android sait l'y spatialiser.
        let mut hp = caps_spatial();
        hp.output_kind = crate::platform::OutputKind::HautParleur;
        let (cfg, _) = decide(&source(bed.clone()), Some(&bed), 48_000, &s, &hp);
        assert_eq!(cfg.channels(), 6);
    }

    #[test]
    fn surround_lateraux_renommes_en_5_1_android() {
        // « 5.1(side) » de FFmpeg (AC-3, E-AC-3, FLAC) → 5.1 d'Android.
        let s = AudioSettings::default();
        let side = ChMap::new(&[FL, FR, FC, LFE, SL, SR]);
        let (cfg, _) = decide(&source(side.clone()), None, 0, &s, &caps_spatial());
        assert!(cfg.chmap.same_set(&ChMap::new(&[FL, FR, FC, LFE, BL, BR])));
        // 7.1 complet : conservé.
        let s71 = ChMap::from_channels(8);
        let (cfg, _) = decide(&source(s71.clone()), None, 0, &s, &caps_spatial());
        assert!(cfg.chmap.same_set(&s71));
    }

    #[test]
    fn binaural_seulement_si_android_ne_spatialise_pas() {
        let bed = ChMap::from_channels(6);
        let mut s = AudioSettings::default();
        assert!(s.headphone_virtualizer && s.spatial_audio);
        // Pas d'audio spatial sur le téléphone : binaural par l'application.
        let mut c = caps_spatial();
        c.spatializer_available = false;
        c.spatializer_enabled = false;
        c.spatializer_multichannel = false;
        let (cfg, target) = decide(&source(bed.clone()), None, 0, &s, &c);
        assert_eq!(cfg.channels(), 2);
        assert!(target.binaural && !cfg.spatialize);
        // Binaural désactivé : tous les canaux vont à Android, qui mélange.
        s.headphone_virtualizer = false;
        let (cfg, target) = decide(&source(bed.clone()), None, 0, &s, &c);
        assert_eq!(cfg.channels(), 6);
        assert!(!target.binaural && cfg.spatialize);
        // « Audio spatial Android » coupé dans l'application, binaural actif :
        // l'application rend le binaural, sans seconde spatialisation.
        s.headphone_virtualizer = true;
        s.spatial_audio = false;
        let (cfg, target) = decide(&source(bed.clone()), None, 0, &s, &caps_spatial());
        assert!(target.binaural && !cfg.spatialize);
        // Ni l'un ni l'autre : Android mélange, sans spatialiser.
        s.headphone_virtualizer = false;
        let (cfg, target) = decide(&source(bed), None, 0, &s, &caps_spatial());
        assert_eq!(cfg.channels(), 6);
        assert!(!target.binaural && !cfg.spatialize);
    }

    #[test]
    fn stereo_et_amplificateur_multicanal_inchanges() {
        let s = AudioSettings::default();
        // Stéréo : spatialisation laissée à Android.
        let (cfg, target) = decide(&source(ChMap::stereo()), None, 0, &s, &caps_spatial());
        assert_eq!(cfg.channels(), 2);
        assert!(cfg.spatialize && !target.binaural);
        // HDMI 5.1 : disposition la plus proche acceptée, jamais spatialisée.
        let hdmi = DeviceCaps {
            api_level: 34,
            output_kind: crate::platform::OutputKind::Hdmi,
            max_channels: 6,
            ..DeviceCaps::default()
        };
        let (cfg, _) = decide(&source(ChMap::from_channels(8)), None, 0, &s, &hdmi);
        assert_eq!(cfg.channels(), 6);
        assert!(!cfg.spatialize);
    }
}
