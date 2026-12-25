//! Types partagés avec la couche Android : réglages audio, capacités de
//! l'appareil (interrogées en Kotlin : MediaCodecList, Spatializer,
//! AudioManager) et pont synchrone vers le système.

use crate::library::db::KvStore;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ReplayGainMode {
    Desactive,
    Piste,
    Album,
    /// Album si la file suit l'ordre d'un album, sinon piste.
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DsdMode {
    /// Conversion DSD → PCM haute résolution (compatible partout).
    Pcm,
    /// DSD natif via DoP vers un DAC USB compatible.
    Dop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CrossfeedLevel {
    Desactive,
    Leger,
    Moyen,
    Fort,
}

/// Que faire en touchant un morceau dans une liste de la bibliothèque
/// (Titres, Favoris, Recherche, Accueil).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TapAction {
    /// Lire uniquement ce morceau.
    MorceauSeul,
    /// Lire ce morceau puis la suite de la liste.
    SuiteDeLaListe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum EqBandType {
    Crete,
    PlateauGrave,
    PlateauAigu,
    PasseHaut,
    PasseBas,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct EqBand {
    pub frequency: f32,
    pub gain_db: f32,
    pub q: f32,
    pub kind: EqBandType,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AudioSettings {
    pub replaygain_mode: ReplayGainMode,
    pub replaygain_preamp_db: f32,
    pub replaygain_clip_protection: bool,
    pub replaygain_fallback_db: f32,
    pub gapless: bool,
    pub crossfade_ms: u32,
    pub crossfade_skip_albums: bool,
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_preamp_db: f32,
    pub eq_bands: Vec<EqBand>,
    pub crossfeed: CrossfeedLevel,
    pub headphone_virtualizer: bool,
    pub spatial_audio: bool,
    pub prefer_hw_dolby: bool,
    pub passthrough: bool,
    pub dsd_mode: DsdMode,
    /// 0 = limite de l'appareil.
    pub max_sample_rate: u32,
    /// 0 = fréquence native de chaque morceau.
    pub fixed_sample_rate: u32,
    pub exclusive_mode: bool,
    pub fade_on_pause: bool,
    pub limiter: bool,
    pub bit_perfect_usb: bool,
    /// Écran éteint, sortie économe : grand tampon et mixeur basse
    /// consommation d'Android. Un réglage ou une atténuation s'entend alors
    /// avec environ une demi-seconde de retard.
    pub power_saving: bool,
    pub tap_action: TapAction,
    /// Retard supplémentaire de la sortie que le système ne signale pas
    /// (certains casques Bluetooth, effets du constructeur), en ms : la
    /// barre de progression, les paroles et Media3 sont décalés d'autant.
    /// Positif : le son sort plus tard que mesuré.
    pub latency_compensation_ms: i32,
}

/// Bornes du réglage « Compensation de latence » (ms).
pub const LATENCY_COMPENSATION_MIN_MS: i32 = -200;
pub const LATENCY_COMPENSATION_MAX_MS: i32 = 500;

pub fn default_eq_bands() -> Vec<EqBand> {
    [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0]
        .iter()
        .enumerate()
        .map(|(i, f)| EqBand {
            frequency: *f,
            gain_db: 0.0,
            q: 1.0,
            kind: match i {
                0 => EqBandType::PlateauGrave,
                9 => EqBandType::PlateauAigu,
                _ => EqBandType::Crete,
            },
        })
        .collect()
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            replaygain_mode: ReplayGainMode::Desactive,
            replaygain_preamp_db: 0.0,
            replaygain_clip_protection: true,
            replaygain_fallback_db: 0.0,
            gapless: true,
            crossfade_ms: 0,
            crossfade_skip_albums: true,
            eq_enabled: false,
            eq_preset: "Plat".into(),
            eq_preamp_db: 0.0,
            eq_bands: default_eq_bands(),
            crossfeed: CrossfeedLevel::Desactive,
            headphone_virtualizer: true,
            spatial_audio: true,
            prefer_hw_dolby: true,
            passthrough: false,
            dsd_mode: DsdMode::Pcm,
            max_sample_rate: 0,
            fixed_sample_rate: 0,
            exclusive_mode: false,
            fade_on_pause: true,
            limiter: true,
            bit_perfect_usb: false,
            power_saving: false,
            tap_action: TapAction::MorceauSeul,
            latency_compensation_ms: 0,
        }
    }
}

impl AudioSettings {
    /// La chaîne DSP modifie-t-elle le signal ? (sinon trajet « transparent »)
    pub fn dsp_active(&self) -> bool {
        self.eq_enabled || self.crossfeed != CrossfeedLevel::Desactive
    }

    fn enum_name<T: std::fmt::Debug>(v: T) -> String {
        format!("{v:?}")
    }

    /// Sérialisation clé=valeur pour la table `settings`.
    pub fn save(&self, kv: &KvStore) -> crate::error::Result<()> {
        let bands = self
            .eq_bands
            .iter()
            .map(|b| format!("{}:{}:{}:{:?}", b.frequency, b.gain_db, b.q, b.kind))
            .collect::<Vec<_>>()
            .join(";");
        let pairs: Vec<(&str, String)> = vec![
            ("audio.rg_mode", Self::enum_name(self.replaygain_mode)),
            ("audio.rg_preamp", self.replaygain_preamp_db.to_string()),
            ("audio.rg_clip", self.replaygain_clip_protection.to_string()),
            ("audio.rg_fallback", self.replaygain_fallback_db.to_string()),
            ("audio.gapless", self.gapless.to_string()),
            ("audio.crossfade_ms", self.crossfade_ms.to_string()),
            ("audio.crossfade_skip_albums", self.crossfade_skip_albums.to_string()),
            ("audio.eq_enabled", self.eq_enabled.to_string()),
            ("audio.eq_preset", self.eq_preset.clone()),
            ("audio.eq_preamp", self.eq_preamp_db.to_string()),
            ("audio.eq_bands", bands),
            ("audio.crossfeed", Self::enum_name(self.crossfeed)),
            ("audio.virtualizer", self.headphone_virtualizer.to_string()),
            ("audio.spatial", self.spatial_audio.to_string()),
            ("audio.hw_dolby", self.prefer_hw_dolby.to_string()),
            ("audio.passthrough", self.passthrough.to_string()),
            ("audio.dsd_mode", Self::enum_name(self.dsd_mode)),
            ("audio.max_rate", self.max_sample_rate.to_string()),
            ("audio.fixed_rate", self.fixed_sample_rate.to_string()),
            ("audio.exclusive", self.exclusive_mode.to_string()),
            ("audio.fade_pause", self.fade_on_pause.to_string()),
            ("audio.limiter", self.limiter.to_string()),
            ("audio.bit_perfect_usb", self.bit_perfect_usb.to_string()),
            ("audio.power_saving", self.power_saving.to_string()),
            ("lecture.toucher", Self::enum_name(self.tap_action)),
            ("audio.latency_comp_ms", self.latency_compensation_ms.to_string()),
        ];
        kv.set_many(&pairs)
    }

    pub fn load(kv: &KvStore) -> AudioSettings {
        let d = AudioSettings::default();
        let get = |k: &str| kv.get(k).ok().flatten();
        let b = |k: &str, def: bool| get(k).and_then(|v| v.parse().ok()).unwrap_or(def);
        let f = |k: &str, def: f32| get(k).and_then(|v| v.parse().ok()).unwrap_or(def);
        let u = |k: &str, def: u32| get(k).and_then(|v| v.parse().ok()).unwrap_or(def);
        let bands = get("audio.eq_bands")
            .map(|s| {
                s.split(';')
                    .filter_map(|p| {
                        let mut it = p.split(':');
                        let frequency = it.next()?.parse().ok()?;
                        let gain_db = it.next()?.parse().ok()?;
                        let q = it.next()?.parse().ok()?;
                        let kind = match it.next()? {
                            "PlateauGrave" => EqBandType::PlateauGrave,
                            "PlateauAigu" => EqBandType::PlateauAigu,
                            "PasseHaut" => EqBandType::PasseHaut,
                            "PasseBas" => EqBandType::PasseBas,
                            _ => EqBandType::Crete,
                        };
                        Some(EqBand {
                            frequency,
                            gain_db,
                            q,
                            kind,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| d.eq_bands.clone());
        AudioSettings {
            replaygain_mode: match get("audio.rg_mode").as_deref() {
                Some("Piste") => ReplayGainMode::Piste,
                Some("Album") => ReplayGainMode::Album,
                Some("Auto") => ReplayGainMode::Auto,
                _ => ReplayGainMode::Desactive,
            },
            replaygain_preamp_db: f("audio.rg_preamp", d.replaygain_preamp_db),
            replaygain_clip_protection: b("audio.rg_clip", d.replaygain_clip_protection),
            replaygain_fallback_db: f("audio.rg_fallback", d.replaygain_fallback_db),
            gapless: b("audio.gapless", d.gapless),
            crossfade_ms: u("audio.crossfade_ms", d.crossfade_ms).min(12_000),
            crossfade_skip_albums: b("audio.crossfade_skip_albums", d.crossfade_skip_albums),
            eq_enabled: b("audio.eq_enabled", d.eq_enabled),
            eq_preset: get("audio.eq_preset").unwrap_or(d.eq_preset.clone()),
            eq_preamp_db: f("audio.eq_preamp", d.eq_preamp_db),
            eq_bands: bands,
            crossfeed: match get("audio.crossfeed").as_deref() {
                Some("Leger") => CrossfeedLevel::Leger,
                Some("Moyen") => CrossfeedLevel::Moyen,
                Some("Fort") => CrossfeedLevel::Fort,
                _ => CrossfeedLevel::Desactive,
            },
            headphone_virtualizer: b("audio.virtualizer", d.headphone_virtualizer),
            spatial_audio: b("audio.spatial", d.spatial_audio),
            prefer_hw_dolby: b("audio.hw_dolby", d.prefer_hw_dolby),
            passthrough: b("audio.passthrough", d.passthrough),
            dsd_mode: match get("audio.dsd_mode").as_deref() {
                Some("Dop") => DsdMode::Dop,
                _ => DsdMode::Pcm,
            },
            max_sample_rate: u("audio.max_rate", d.max_sample_rate),
            fixed_sample_rate: u("audio.fixed_rate", d.fixed_sample_rate),
            exclusive_mode: b("audio.exclusive", d.exclusive_mode),
            fade_on_pause: b("audio.fade_pause", d.fade_on_pause),
            limiter: b("audio.limiter", d.limiter),
            bit_perfect_usb: b("audio.bit_perfect_usb", d.bit_perfect_usb),
            power_saving: b("audio.power_saving", d.power_saving),
            tap_action: match get("lecture.toucher").as_deref() {
                Some("SuiteDeLaListe") => TapAction::SuiteDeLaListe,
                _ => TapAction::MorceauSeul,
            },
            latency_compensation_ms: get("audio.latency_comp_ms")
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(d.latency_compensation_ms)
                .clamp(LATENCY_COMPENSATION_MIN_MS, LATENCY_COMPENSATION_MAX_MS),
        }
    }

    /// Compensation de latence bornée, en secondes.
    pub fn latency_compensation_seconds(&self) -> f64 {
        self.latency_compensation_ms
            .clamp(LATENCY_COMPENSATION_MIN_MS, LATENCY_COMPENSATION_MAX_MS) as f64
            / 1000.0
    }

    /// Les réglages diffèrent-ils seulement par la chaîne de traitement
    /// temps réel (égaliseur, crossfeed, limiteur) ?
    pub fn only_dsp_differs(&self, other: &AudioSettings) -> bool {
        let mut a = self.clone();
        a.eq_enabled = other.eq_enabled;
        a.eq_preset = other.eq_preset.clone();
        a.eq_preamp_db = other.eq_preamp_db;
        a.eq_bands = other.eq_bands.clone();
        a.crossfeed = other.crossfeed;
        a.limiter = other.limiter;
        &a == other
    }
}

/// Protection de la dalle OLED contre le marquage (usure inégale des pixels
/// qui affichent la même chose pendant des heures).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BurnInProtection {
    /// Contenu immobile.
    Desactivee,
    /// Décalage de 2 dp au plus, à chaque morceau et toutes les deux minutes :
    /// invisible, le contenu reste centré.
    Legere,
    /// Dérive lente et continue du contenu (16 dp au plus), commandes
    /// masquées après 10 s sans toucher, gris plus sombres.
    Renforcee,
}

/// Bornes de la fréquence d'image du mode OLED (images par seconde).
pub const OLED_FRAME_RATE_MIN: u32 = 1;
pub const OLED_FRAME_RATE_MAX: u32 = 60;

/// Réglages d'affichage : plein écran dans toute l'application, et mode
/// OLED (écran de lecture minimal sur fond noir, pour laisser le téléphone
/// allumé sur un support, en voiture ou la nuit en économisant la batterie ;
/// seuls les éléments choisis allument des pixels).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DisplaySettings {
    /// Barres d'état et de navigation masquées partout (balayer depuis un
    /// bord les fait réapparaître un instant).
    pub full_screen: bool,
    /// Mode OLED : pochette réduite et atténuée. Désactivée par défaut : une
    /// image allume beaucoup de pixels et, fixe pendant des heures, peut
    /// marquer une dalle OLED.
    pub oled_artwork: bool,
    /// Mode OLED : ligne de paroles en cours (paroles synchronisées).
    pub oled_lyrics: bool,
    /// Mode OLED : heure actuelle en haut de l'écran.
    pub oled_clock: bool,
    /// Mode OLED : toucher ou glisser le long de la barre pour changer de
    /// position dans le morceau.
    pub oled_seek: bool,
    /// Mode OLED : protection contre le marquage de la dalle.
    pub oled_burn_in: BurnInProtection,
    /// Mode OLED : fréquence d'image limitée à `oled_frame_rate`. Désactivé,
    /// l'écran garde la fréquence par défaut du téléphone et l'affichage
    /// suit chaque image (défilement fluide, consommation plus élevée).
    pub oled_limit_frame_rate: bool,
    /// Images par seconde quand la limite est active (1 à 60).
    pub oled_frame_rate: u32,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        DisplaySettings {
            full_screen: false,
            oled_artwork: false,
            oled_lyrics: true,
            oled_clock: true,
            oled_seek: true,
            oled_burn_in: BurnInProtection::Legere,
            oled_limit_frame_rate: true,
            // Comportement de la version 3.0.0 : une image par seconde.
            oled_frame_rate: OLED_FRAME_RATE_MIN,
        }
    }
}

impl DisplaySettings {
    pub fn save(&self, kv: &KvStore) -> crate::error::Result<()> {
        kv.set_many(&[
            ("affichage.plein_ecran", self.full_screen.to_string()),
            ("oled.pochette", self.oled_artwork.to_string()),
            ("oled.paroles", self.oled_lyrics.to_string()),
            ("oled.heure", self.oled_clock.to_string()),
            ("oled.recherche", self.oled_seek.to_string()),
            ("oled.protection", format!("{:?}", self.oled_burn_in)),
            ("oled.limiter_images", self.oled_limit_frame_rate.to_string()),
            ("oled.images_par_seconde", self.frame_rate().to_string()),
        ])
    }

    /// Les clés `oled.*` de la version 3.0.0 sont reprises telles quelles.
    pub fn load(kv: &KvStore) -> DisplaySettings {
        let d = DisplaySettings::default();
        let get = |k: &str| kv.get(k).ok().flatten();
        let b = |k: &str, def: bool| get(k).and_then(|v| v.parse().ok()).unwrap_or(def);
        DisplaySettings {
            full_screen: b("affichage.plein_ecran", d.full_screen),
            oled_artwork: b("oled.pochette", d.oled_artwork),
            oled_lyrics: b("oled.paroles", d.oled_lyrics),
            oled_clock: b("oled.heure", d.oled_clock),
            oled_seek: b("oled.recherche", d.oled_seek),
            oled_burn_in: match get("oled.protection").as_deref() {
                Some("Desactivee") => BurnInProtection::Desactivee,
                Some("Legere") => BurnInProtection::Legere,
                Some("Renforcee") => BurnInProtection::Renforcee,
                // Interrupteur de la version 3.1.0 (« Protéger l'écran du
                // marquage »), ou réglage absent.
                _ => match get("oled.decalage").as_deref() {
                    Some("false") => BurnInProtection::Desactivee,
                    _ => d.oled_burn_in,
                },
            },
            oled_limit_frame_rate: b("oled.limiter_images", d.oled_limit_frame_rate),
            oled_frame_rate: get("oled.images_par_seconde")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(d.oled_frame_rate)
                .clamp(OLED_FRAME_RATE_MIN, OLED_FRAME_RATE_MAX),
        }
    }

    /// Fréquence d'image du mode OLED, bornée à 1–60 images par seconde.
    pub fn frame_rate(&self) -> u32 {
        self.oled_frame_rate.clamp(OLED_FRAME_RATE_MIN, OLED_FRAME_RATE_MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OutputKind {
    HautParleur,
    Filaire,
    Bluetooth,
    Usb,
    Hdmi,
    Autre,
}

impl OutputKind {
    pub fn is_headphones(self) -> bool {
        matches!(self, OutputKind::Filaire | OutputKind::Bluetooth | OutputKind::Usb)
    }

    pub fn label(self) -> &'static str {
        match self {
            OutputKind::HautParleur => crate::i18n::t("out_speaker"),
            OutputKind::Filaire => crate::i18n::t("out_wired"),
            OutputKind::Bluetooth => "Bluetooth",
            OutputKind::Usb => "USB",
            OutputKind::Hdmi => "HDMI",
            OutputKind::Autre => crate::i18n::t("out_other"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct HwDecoder {
    pub mime: String,
    pub name: String,
    pub max_channels: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct DeviceCaps {
    pub api_level: i32,
    pub hw_decoders: Vec<HwDecoder>,
    pub spatializer_available: bool,
    pub spatializer_enabled: bool,
    /// Le Spatializer accepte le 5.1 / 7.1 pour la sortie actuelle.
    pub spatializer_multichannel: bool,
    /// Le Spatializer traite aussi la stéréo sur la sortie actuelle
    /// (`Spatializer.canBeSpatialized` pour un flux stéréo).
    pub spatializer_stereo: bool,
    pub head_tracking: bool,
    pub output_kind: OutputKind,
    pub output_name: String,
    /// Fréquence maximale acceptée par la sortie (0 = inconnue).
    pub max_sample_rate: u32,
    pub max_channels: u32,
    /// Formats compressés acceptés en direct : « ac3 », « eac3 », « eac3-joc »,
    /// « dts », « dts-hd », « truehd ».
    pub passthrough_formats: Vec<String>,
    pub usb_dac: bool,
    pub bit_perfect_active: bool,
}

impl Default for DeviceCaps {
    fn default() -> Self {
        DeviceCaps {
            api_level: 26,
            hw_decoders: Vec::new(),
            spatializer_available: false,
            spatializer_enabled: false,
            spatializer_multichannel: false,
            spatializer_stereo: false,
            head_tracking: false,
            output_kind: OutputKind::HautParleur,
            output_name: "Haut-parleur".into(),
            max_sample_rate: 0,
            max_channels: 2,
            passthrough_formats: Vec::new(),
            usb_dac: false,
            bit_perfect_active: false,
        }
    }
}

/// Format d'échantillon imposé par la plateforme pour la prochaine ouverture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PreferredFormat {
    /// Aucune contrainte : flottant 32 bits.
    Auto,
    Pcm16,
    Pcm24,
    Pcm32,
    Flottant,
}

/// Nature du flux à ouvrir.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OutputContent {
    Pcm,
    /// Flux Dolby/DTS encapsulé IEC 61937.
    Passthrough,
    /// DSD encapsulé dans du PCM (exige une sortie bit-perfect).
    Dop,
}

/// Sortie sur le point d'être ouverte.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct OutputRequest {
    pub sample_rate: u32,
    pub channels: u32,
    /// Résolution réelle de la source (0 si inconnue).
    pub bits: u32,
    pub content: OutputContent,
    /// Mode bit-perfect USB demandé dans les réglages.
    pub bit_perfect_usb: bool,
}

/// Réponse de la plateforme avant l'ouverture.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PreparedOutput {
    pub format: PreferredFormat,
    /// Le mixeur USB bit-perfect (Android 14+) est configuré pour ce flux :
    /// aucun mélange, rééchantillonnage ni volume logiciel du système.
    pub bit_perfect: bool,
}

impl PreparedOutput {
    pub fn neutral() -> Self {
        PreparedOutput {
            format: PreferredFormat::Auto,
            bit_perfect: false,
        }
    }
}

/// Appels synchrones du cœur vers Android (implémentés en Kotlin).
#[uniffi::export(with_foreign)]
pub trait PlatformBridge: Send + Sync {
    /// Appelé juste avant l'ouverture de la sortie : permet à Kotlin de
    /// configurer le mixeur USB bit-perfect (`setPreferredMixerAttributes`,
    /// Android 14+) à la fréquence exacte du morceau et d'imposer le format
    /// d'échantillon correspondant.
    fn prepare_output(&self, request: OutputRequest) -> PreparedOutput;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::Db;

    #[test]
    fn compensation_de_latence_enregistree_et_bornee() {
        let dir = std::env::temp_dir().join(format!("lecteur-reglages-{}", std::process::id()));
        let db = Db::open(&dir.join("reglages.db")).unwrap();
        let kv = db.kv();
        let mut s = AudioSettings::default();
        assert_eq!(s.latency_compensation_ms, 0);
        s.latency_compensation_ms = 120;
        s.tap_action = TapAction::SuiteDeLaListe;
        s.save(&kv).unwrap();
        let relu = AudioSettings::load(&kv);
        assert_eq!(relu, s);
        // Valeur hors bornes (saisie ou ancienne version) : ramenée dans la plage.
        kv.set("audio.latency_comp_ms", "9000").unwrap();
        let borne = AudioSettings::load(&kv);
        assert_eq!(borne.latency_compensation_ms, LATENCY_COMPENSATION_MAX_MS);
        assert!((borne.latency_compensation_seconds() - 0.5).abs() < 1e-9);
        kv.set("audio.latency_comp_ms", "abc").unwrap();
        assert_eq!(AudioSettings::load(&kv).latency_compensation_ms, 0);
        drop(kv);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reglages_affichage_par_defaut_et_enregistres() {
        let dir = std::env::temp_dir().join(format!("lecteur-affichage-{}", std::process::id()));
        let db = Db::open(&dir.join("reglages.db")).unwrap();
        let kv = db.kv();
        // Base neuve : pas de plein écran ; mode OLED sans pochette, avec
        // paroles, heure, recherche et décalage, limité à 1 image par seconde.
        let d = DisplaySettings::load(&kv);
        assert_eq!(d, DisplaySettings::default());
        assert!(!d.full_screen && !d.oled_artwork && d.oled_lyrics && d.oled_clock);
        assert!(d.oled_seek && d.oled_limit_frame_rate);
        assert_eq!(d.oled_burn_in, BurnInProtection::Legere);
        assert_eq!(d.frame_rate(), 1);
        let s = DisplaySettings {
            full_screen: true,
            oled_artwork: true,
            oled_lyrics: false,
            oled_clock: false,
            oled_seek: false,
            oled_burn_in: BurnInProtection::Renforcee,
            oled_limit_frame_rate: false,
            oled_frame_rate: 24,
        };
        s.save(&kv).unwrap();
        assert_eq!(DisplaySettings::load(&kv), s);
        // Valeur illisible : retour à la valeur par défaut de ce seul réglage.
        kv.set("oled.paroles", "peut-être").unwrap();
        let relu = DisplaySettings::load(&kv);
        assert!(relu.oled_artwork && relu.oled_lyrics && !relu.oled_clock);
        // Fréquence hors bornes ou illisible : ramenée entre 1 et 60.
        kv.set("oled.images_par_seconde", "0").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_frame_rate, 1);
        kv.set("oled.images_par_seconde", "500").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_frame_rate, 60);
        kv.set("oled.images_par_seconde", "vite").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_frame_rate, 1);
        drop(kv);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protection_marquage_reprise_de_la_version_3_1_0() {
        let dir = std::env::temp_dir().join(format!("lecteur-protection-{}", std::process::id()));
        let db = Db::open(&dir.join("reglages.db")).unwrap();
        let kv = db.kv();
        // Interrupteur de la 3.1.0 désactivé : la protection reste désactivée.
        kv.set("oled.decalage", "false").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_burn_in, BurnInProtection::Desactivee);
        // Activé : protection légère (le comportement d'alors).
        kv.set("oled.decalage", "true").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_burn_in, BurnInProtection::Legere);
        // Le nouveau réglage l'emporte sur l'ancien, et survit à l'enregistrement.
        let mut s = DisplaySettings::load(&kv);
        s.oled_burn_in = BurnInProtection::Renforcee;
        s.save(&kv).unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_burn_in, BurnInProtection::Renforcee);
        // Valeur illisible : retour à l'ancien interrupteur, ici activé.
        kv.set("oled.protection", "maximale").unwrap();
        assert_eq!(DisplaySettings::load(&kv).oled_burn_in, BurnInProtection::Legere);
        drop(kv);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reglages_oled_de_la_version_3_0_0_conserves() {
        let dir = std::env::temp_dir().join(format!("lecteur-oled-300-{}", std::process::id()));
        let db = Db::open(&dir.join("reglages.db")).unwrap();
        let kv = db.kv();
        // Clés écrites par la 3.0.0 : seules les trois options d'alors existent.
        kv.set("oled.pochette", "true").unwrap();
        kv.set("oled.paroles", "false").unwrap();
        kv.set("oled.heure", "true").unwrap();
        let r = DisplaySettings::load(&kv);
        assert!(r.oled_artwork && !r.oled_lyrics && r.oled_clock);
        // Les nouveaux réglages prennent leur valeur par défaut.
        assert!(!r.full_screen && r.oled_seek && r.oled_limit_frame_rate);
        assert_eq!(r.oled_burn_in, BurnInProtection::Legere);
        assert_eq!(r.oled_frame_rate, 1);
        drop(kv);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
