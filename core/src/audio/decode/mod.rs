//! Décodeurs audio et sélection — équivalent de `filters/f_decoder_wrapper.c`
//! de mpv (liste ordonnée de décodeurs candidats, repli automatique).
//!
//! Ordre de préférence :
//! 1. passthrough IEC 61937 (`ad_spdif`) si activé et accepté par la sortie ;
//! 2. DoP pour le DSD (`ad_dsd`) si activé ;
//! 3. décodeur matériel MediaCodec pour Dolby/DTS si disponible (Atmos via
//!    le décodeur Dolby du constructeur) ;
//! 4. libavcodec (`ad_lavc`), toujours en dernier recours.

pub mod ad_dsd;
pub mod ad_lavc;
#[cfg(target_os = "android")]
pub mod ad_mediacodec;
pub mod ad_spdif;

use crate::audio::format::OutputConfig;
use crate::demux::{CodecPar, StreamInfo};
use crate::error::{CoreError, Result};
use crate::ff;
use crate::platform::{AudioSettings, DeviceCaps, DsdMode};

/// Famille de décodeur, affichée dans l'inspecteur du trajet du signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DecoderKind {
    Logiciel,
    Materiel,
    Passthrough,
    Dop,
}

impl DecoderKind {
    pub fn label(self) -> &'static str {
        match self {
            DecoderKind::Logiciel => crate::i18n::t("dec_software"),
            DecoderKind::Materiel => crate::i18n::t("dec_hardware"),
            DecoderKind::Passthrough => "Passthrough bitstream",
            DecoderKind::Dop => crate::i18n::t("dec_dop"),
        }
    }
}

/// Sortie d'un décodeur.
pub enum DecodedFrame {
    /// PCM à convertir par la chaîne de filtres.
    Pcm(ff::Frame),
    /// Données déjà au format du périphérique (IEC 61937 ou DoP).
    Raw {
        data: Vec<u8>,
        frames: usize,
        /// Horodatage dans la base de temps du flux.
        pts: Option<i64>,
    },
}

pub enum DecodeStatus {
    Frame(DecodedFrame),
    NeedInput,
    Eof,
}

pub trait AudioDecoder: Send {
    fn kind(&self) -> DecoderKind;
    /// Nom du composant (« libavcodec flac », « c2.dolby.eac3-joc.decoder »…).
    fn description(&self) -> String;
    /// Envoie un paquet ; `None` signale la fin du flux.
    fn send_packet(&mut self, pkt: Option<&ff::Packet>) -> Result<()>;
    fn receive(&mut self) -> Result<DecodeStatus>;
    fn flush(&mut self);
    /// Configuration de sortie imposée (passthrough, DoP), sinon `None`.
    fn fixed_output(&self) -> Option<OutputConfig> {
        None
    }
}

/// Décodeur candidat.
#[derive(Clone, Debug, PartialEq)]
pub enum DecoderChoice {
    Spdif { dts_hd: bool },
    Dop,
    MediaCodec { mime: String, name: String },
    Lavc,
}

/// Types MIME Android candidats pour un flux Dolby/DTS.
pub fn mediacodec_mimes(info: &StreamInfo) -> Vec<&'static str> {
    match info.codec.as_str() {
        "eac3" if info.is_atmos() => vec!["audio/eac3-joc", "audio/eac3"],
        "eac3" => vec!["audio/eac3"],
        "ac3" => vec!["audio/ac3"],
        "ac4" => vec!["audio/ac4"],
        "truehd" => vec!["audio/true-hd"],
        "dts" if info.is_dts_hd() => vec!["audio/vnd.dts.hd", "audio/vnd.dts"],
        "dts" => vec!["audio/vnd.dts"],
        _ => vec![],
    }
}

/// Nom de passthrough (`audio-spdif` de mpv) correspondant au codec.
fn spdif_name(info: &StreamInfo) -> Option<&'static str> {
    match info.codec.as_str() {
        "ac3" => Some("ac3"),
        "eac3" => Some("eac3"),
        "dts" => Some("dts"),
        "truehd" => Some("truehd"),
        _ => None,
    }
}

/// Construit la liste ordonnée des décodeurs à essayer.
pub fn candidates(info: &StreamInfo, settings: &AudioSettings, caps: &DeviceCaps) -> Vec<DecoderChoice> {
    let mut list = Vec::new();

    if settings.passthrough && caps.api_level >= 34 {
        if let Some(name) = spdif_name(info) {
            let supported = |n: &str| caps.passthrough_formats.iter().any(|f| f == n);
            if name == "dts" && info.is_dts_hd() && supported("dts-hd") {
                list.push(DecoderChoice::Spdif { dts_hd: true });
            } else if supported(name) || (name == "eac3" && supported("eac3-joc")) {
                list.push(DecoderChoice::Spdif { dts_hd: false });
            }
        }
    }

    if info.is_dsd && settings.dsd_mode == DsdMode::Dop && caps.usb_dac && ad_dsd::supports(&info.codec) {
        list.push(DecoderChoice::Dop);
    }

    if settings.prefer_hw_dolby {
        for mime in mediacodec_mimes(info) {
            if let Some(dec) = caps.hw_decoders.iter().find(|d| d.mime == mime) {
                list.push(DecoderChoice::MediaCodec {
                    mime: mime.to_string(),
                    name: dec.name.clone(),
                });
            }
        }
    }

    if info.codec_id_has_decoder {
        list.push(DecoderChoice::Lavc);
    }
    list
}

/// Instancie un décodeur.
pub fn open(choice: &DecoderChoice, par: &CodecPar, info: &StreamInfo) -> Result<Box<dyn AudioDecoder>> {
    match choice {
        DecoderChoice::Lavc => Ok(Box::new(ad_lavc::LavcDecoder::new(par)?)),
        DecoderChoice::Spdif { dts_hd } => Ok(Box::new(ad_spdif::SpdifDecoder::new(par, info, *dts_hd)?)),
        DecoderChoice::Dop => Ok(Box::new(ad_dsd::DopDecoder::new(par, info)?)),
        #[cfg(target_os = "android")]
        DecoderChoice::MediaCodec { mime, name } => Ok(Box::new(
            ad_mediacodec::MediaCodecDecoder::new(par, info, mime, name)?,
        )),
        #[cfg(not(target_os = "android"))]
        DecoderChoice::MediaCodec { .. } => Err(CoreError::Unsupported(
            "MediaCodec n'existe que sur Android".into(),
        )),
    }
}

/// Ouvre le premier décodeur qui accepte le flux (repli comme mpv).
pub fn open_first(
    list: &[DecoderChoice],
    par: &CodecPar,
    info: &StreamInfo,
) -> Result<(Box<dyn AudioDecoder>, usize)> {
    let mut last_err = None;
    for (i, c) in list.iter().enumerate() {
        match open(c, par, info) {
            Ok(d) => return Ok((d, i)),
            Err(e) => {
                log::warn!("décodeur {:?} refusé : {e}", c);
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| {
        CoreError::Unsupported(crate::i18n::tf("no_decoder_for", &[&info.codec]))
    }))
}
