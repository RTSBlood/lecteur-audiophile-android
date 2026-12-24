//! Extraction des métadonnées : étiquettes via `lofty` (ID3v2, Vorbis,
//! MP4, APE…), informations techniques et étiquettes de repli via FFmpeg
//! (DSF, Matroska, flux Dolby/DTS bruts…).

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Seek, SeekFrom};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::iff::aiff::{AiffCompressionType, AiffFile};
use lofty::iff::wav::{WavFile, WavFormat};
use lofty::mp4::{AudioObjectType, Mp4Codec, Mp4File};
use lofty::mpeg::{Layer, MpegFile};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::properties::FileProperties;
use lofty::tag::{Accessor, ItemKey, Tag};
use lofty::wavpack::WavPackFile;
use parking_lot::Mutex;

use crate::audio::chmap::ChMap;
use crate::audio::quality;
use crate::demux::cue::{self, CueSheet, CueTrack};
use crate::demux::{Demuxer, ReplayGainInfo, StreamInfo};
use crate::error::Result;
use crate::util::{folder_sort_key, hash_hex, sort_key};

/// Contexte partagé par les threads d'une analyse : cache des fichiers de
/// paroles par dossier (un seul parcours du dossier pour tous ses morceaux).
#[derive(Default)]
pub struct ScanContext {
    lyric_dirs: Mutex<HashMap<PathBuf, Arc<HashSet<String>>>>,
}

impl ScanContext {
    pub fn new() -> Self {
        Self::default()
    }

    fn has_external_lyrics(&self, track: &Path) -> bool {
        let Some(dir) = track.parent() else { return false };
        let cached = self.lyric_dirs.lock().get(dir).cloned();
        let names = match cached {
            Some(n) => n,
            None => {
                let n = Arc::new(crate::lyrics::lyric_file_names(dir));
                let mut m = self.lyric_dirs.lock();
                // Borne la mémoire sur les très grandes bibliothèques.
                if m.len() > 4096 {
                    m.clear();
                }
                m.insert(dir.to_path_buf(), n.clone());
                n
            }
        };
        crate::lyrics::has_lyrics_named(track, &names)
    }
}

/// Caractéristiques techniques d'un flux.
#[derive(Clone, Debug, Default)]
struct TechInfo {
    codec: String,
    codec_label: String,
    container: String,
    /// Fréquence (pour le DSD : débit binaire, 2,8224 MHz pour le DSD64).
    sample_rate: u32,
    /// Résolution réelle de la source.
    bits: u32,
    bitrate_kbps: u32,
    channels: u32,
    channel_layout: String,
    lossless: bool,
    dsd: bool,
    immersive: String,
    duration_ms: i64,
}

/// Morceau prêt à être enregistré en base.
#[derive(Clone, Debug, Default)]
pub struct ScannedTrack {
    pub path: String,
    pub cue_index: u32,
    pub folder: String,
    pub filename: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub composer: String,
    pub year: u32,
    pub track_no: u32,
    pub disc_no: u32,
    pub duration_ms: i64,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub codec: String,
    pub codec_label: String,
    pub container: String,
    pub sample_rate: u32,
    pub bits: u32,
    pub bitrate: u32,
    pub channels: u32,
    pub channel_layout: String,
    pub lossless: bool,
    pub hires: bool,
    pub immersive: String,
    pub dsd: bool,
    pub rg: ReplayGainInfo,
    pub has_art: bool,
    pub has_lyrics: bool,
    pub album_key: String,
    pub art_key: String,
    pub sort_title: String,
    pub sort_artist: String,
    pub sort_album: String,
    pub mtime: i64,
    pub size: i64,
    /// Aucune étiquette de titre, d'artiste ni d'album dans le fichier (non
    /// enregistré en base).
    pub untagged: bool,
}

#[derive(Default)]
struct Tags {
    title: Option<String>,
    /// Tous les artistes, séparés par des virgules.
    artist: Option<String>,
    /// Premier artiste, quand il y en a plusieurs.
    lead_artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    genre: Option<String>,
    composer: Option<String>,
    year: Option<u32>,
    track: Option<u32>,
    disc: Option<u32>,
    rg: ReplayGainInfo,
    has_art: bool,
    has_lyrics: bool,
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().trim_matches('\0').to_string()).filter(|v| !v.is_empty())
}

/// « 2019-05-03 », « 20190503 », « 03/05/2019 », « 1999/2000 » → l'année.
pub fn parse_year(s: &str) -> Option<u32> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.get(..4)?.parse().ok())
        .find(|y| *y > 1000 && *y < 3000)
}

/// « 3/12 » → 3.
fn parse_index(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse().ok().filter(|n| *n > 0)
}

/// « -6.54 dB » → −6,54.
fn parse_gain(s: &str) -> Option<f32> {
    let t: String = s
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ','))
        .collect();
    t.replace(',', ".").parse().ok()
}

/// Valeur d'un champ que lofty ne connaît pas (Vorbis, APE…), sans tenir
/// compte de la casse.
fn unknown_field(tag: &Tag, name: &str) -> Option<String> {
    let mut items = tag.items();
    items.find_map(|i| match i.key() {
        ItemKey::Unknown(k) if k.eq_ignore_ascii_case(name) => clean(i.value().text().map(str::to_string)),
        _ => None,
    })
}

/// Paroles intégrées en texte.
fn lyrics_of(tag: &Tag) -> Option<String> {
    clean(tag.get_string(&ItemKey::Lyrics).map(str::to_string)).or_else(|| unknown_field(tag, "UNSYNCEDLYRICS"))
}

/// Étiquettes d'un fichier lu par lofty.
fn tags_of(tagged: &TaggedFile) -> Tags {
    let mut out = Tags::default();
    let tags: Vec<&Tag> = match tagged.primary_tag() {
        Some(p) => std::iter::once(p)
            .chain(tagged.tags().iter().filter(|t| t.tag_type() != p.tag_type()))
            .collect(),
        None => tagged.tags().iter().collect(),
    };
    for tag in tags {
        let s = |k: ItemKey| clean(tag.get_string(&k).map(|v| v.to_string()));
        // Une étiquette peut avoir plusieurs valeurs (deux artistes, deux
        // genres) : toutes sont gardées, une fois chacune.
        let all = |k: ItemKey| {
            let mut v: Vec<String> = Vec::new();
            for x in tag.get_strings(&k).filter_map(|x| clean(Some(x.to_string()))) {
                if !v.contains(&x) {
                    v.push(x);
                }
            }
            v
        };
        let joined = |k: ItemKey| Some(all(k).join(", ")).filter(|v| !v.is_empty());
        if out.title.is_none() {
            out.title = clean(tag.title().map(|v| v.to_string()));
        }
        if out.artist.is_none() {
            out.artist = joined(ItemKey::TrackArtist);
            out.lead_artist = Some(all(ItemKey::TrackArtist)).filter(|v| v.len() > 1).map(|v| v[0].clone());
        }
        if out.album.is_none() {
            out.album = clean(tag.album().map(|v| v.to_string()));
        }
        if out.genre.is_none() {
            out.genre = joined(ItemKey::Genre);
        }
        if out.album_artist.is_none() {
            out.album_artist = joined(ItemKey::AlbumArtist).or_else(|| unknown_field(tag, "ALBUM ARTIST"));
        }
        if out.composer.is_none() {
            out.composer = joined(ItemKey::Composer);
        }
        if out.year.is_none() {
            out.year = s(ItemKey::Year)
                .or_else(|| s(ItemKey::RecordingDate))
                .or_else(|| s(ItemKey::OriginalReleaseDate))
                // ID3v2.3 : dates lues telles quelles (`guard_lofty`).
                .or_else(|| unknown_field(tag, "TYER"))
                .and_then(|v| parse_year(&v));
        }
        if out.track.is_none() {
            out.track = tag.track().filter(|n| *n > 0);
        }
        if out.disc.is_none() {
            out.disc = tag.disk().filter(|n| *n > 0);
        }
        if out.rg.track_gain.is_none() {
            out.rg.track_gain = s(ItemKey::ReplayGainTrackGain).and_then(|v| parse_gain(&v));
            out.rg.track_peak = s(ItemKey::ReplayGainTrackPeak).and_then(|v| parse_gain(&v));
            out.rg.album_gain = s(ItemKey::ReplayGainAlbumGain).and_then(|v| parse_gain(&v));
            out.rg.album_peak = s(ItemKey::ReplayGainAlbumPeak).and_then(|v| parse_gain(&v));
        }
        if out.rg.track_gain.is_none() {
            // Opus : R128 en Q7.8 relatif à −23 LUFS (+5 dB → référence ReplayGain).
            let r128 = |k: &str| {
                s(ItemKey::Unknown(k.to_string()))
                    .and_then(|v| v.trim().parse::<i32>().ok())
                    .map(|q| q as f32 / 256.0 + 5.0)
            };
            out.rg.track_gain = r128("R128_TRACK_GAIN");
            out.rg.album_gain = r128("R128_ALBUM_GAIN");
        }
        if !out.has_art {
            out.has_art = !tag.pictures().is_empty();
        }
        if !out.has_lyrics {
            out.has_lyrics = lyrics_of(tag).is_some();
        }
    }
    out
}

/// Disposition des canaux d'après le masque WAVE (mêmes bits qu'`AV_CH_*`).
fn layout_of(channels: u32, mask: Option<u32>) -> String {
    let n = channels.max(1) as usize;
    let map = mask
        .map(|m| ChMap::from_av_mask(m as u64))
        .filter(|m| m.num() == n)
        .unwrap_or_else(|| ChMap::from_channels(n).native_order());
    map.describe()
}

/// Caractéristiques techniques déduites des propriétés lofty.
fn tech_from(props: &FileProperties, codec: &str, label: &str, container: &str, lossless: bool) -> Option<TechInfo> {
    let rate = props.sample_rate().unwrap_or(0);
    let channels = props.channels().unwrap_or(0) as u32;
    if rate == 0 || channels == 0 {
        return None;
    }
    // Résolution réelle d'après le conteneur (STREAMINFO, cookie ALAC,
    // en-tête WAVE…) ; sans objet pour les formats avec perte.
    let bits = if lossless { props.bit_depth().unwrap_or(0) as u32 } else { 0 };
    let bitrate = props.audio_bitrate().or(props.overall_bitrate()).unwrap_or(0);
    Some(TechInfo {
        codec: codec.to_string(),
        codec_label: label.to_string(),
        container: container.to_string(),
        sample_rate: rate,
        bits,
        bitrate_kbps: bitrate,
        channels,
        channel_layout: layout_of(channels, props.channel_mask().map(|m| m.bits())),
        lossless,
        dsd: false,
        immersive: String::new(),
        duration_ms: props.duration().as_millis() as i64,
    })
}

/// Appelle lofty en interceptant ses paniques : la version 0.21 en déclenche
/// sur des fichiers valides (Opus de plus de 8 canaux). FFmpeg prend alors le
/// relais.
///
/// Les dates ID3v2.3 sont lues telles quelles : en les convertissant, lofty
/// refuse toute l'étiquette pour une année mal écrite (« 03/05 »), et panique
/// si la date coupe un caractère. `tags_of` lit l'année dans `TYER`.
fn guard_lofty<T>(path: &Path, f: impl FnOnce(ParseOptions) -> Option<T>) -> Option<T> {
    let mut opts = ParseOptions::new();
    opts.implicit_conversions(false);
    std::panic::catch_unwind(AssertUnwindSafe(|| f(opts))).unwrap_or_else(|_| {
        log::warn!("lofty a échoué sur {} : repli sur FFmpeg", path.display());
        None
    })
}

/// Lecture rapide par lofty : étiquettes et, pour les formats qu'il décrit
/// entièrement, caractéristiques techniques (sans ouvrir FFmpeg). `None` en
/// second élément : FFmpeg reste nécessaire (Dolby/DTS, DSD, Matroska,
/// ADPCM…).
fn lofty_read(path: &Path, opts: ParseOptions) -> Option<(Tags, Option<TechInfo>)> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let ft = Probe::new(&mut reader).guess_file_type().ok()?.file_type()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let (tagged, tech): (TaggedFile, Option<TechInfo>) = match ft {
        FileType::Mp4 => {
            let f = Mp4File::read_from(&mut reader, opts).ok()?;
            let p = f.properties().clone();
            let props: FileProperties = p.clone().into();
            let tech = match p.codec() {
                Mp4Codec::AAC => {
                    let label = match p.audio_object_type() {
                        Some(AudioObjectType::SpectralBandReplication) => "AAC (HE-AAC)",
                        Some(AudioObjectType::ParametricStereo) => "AAC (HE-AAC v2)",
                        _ => "AAC",
                    };
                    tech_from(&props, "aac", label, "mov", false)
                }
                Mp4Codec::ALAC => tech_from(&props, "alac", "ALAC", "mov", true),
                Mp4Codec::FLAC => tech_from(&props, "flac", "FLAC", "mov", true),
                Mp4Codec::MP3 => tech_from(&props, "mp3", "MP3", "mov", false),
                // E-AC-3 (Atmos), AC-4, Opus en MP4… : FFmpeg.
                _ => None,
            };
            (f.into(), tech)
        }
        FileType::Wav => {
            let f = WavFile::read_from(&mut reader, opts).ok()?;
            let p = *f.properties();
            let props: FileProperties = p.into();
            let bits = p.bit_depth() as u32;
            let tech = match p.format() {
                WavFormat::PCM => {
                    let codec = if bits <= 8 {
                        "pcm_u8".to_string()
                    } else {
                        format!("pcm_s{bits}le")
                    };
                    tech_from(&props, &codec, "WAV", "wav", true)
                }
                WavFormat::IEEE_FLOAT => tech_from(&props, &format!("pcm_f{bits}le"), "WAV", "wav", true),
                WavFormat::Other(_) => None,
            };
            (f.into(), tech)
        }
        FileType::Aiff => {
            let f = AiffFile::read_from(&mut reader, opts).ok()?;
            let p = f.properties().clone();
            let props: FileProperties = p.clone().into();
            let bits = p.sample_size() as u32;
            let tech = match p.compression_type() {
                None | Some(AiffCompressionType::None) => {
                    tech_from(&props, &format!("pcm_s{bits}be"), "AIFF", "aiff", true)
                }
                Some(AiffCompressionType::sowt) => tech_from(&props, &format!("pcm_s{bits}le"), "AIFF", "aiff", true),
                Some(AiffCompressionType::fl32 | AiffCompressionType::FL32) => {
                    tech_from(&props, "pcm_f32be", "AIFF", "aiff", true)
                }
                Some(AiffCompressionType::fl64) => tech_from(&props, "pcm_f64be", "AIFF", "aiff", true),
                _ => None,
            };
            (f.into(), tech)
        }
        FileType::WavPack => {
            let f = WavPackFile::read_from(&mut reader, opts).ok()?;
            let p = *f.properties();
            let props: FileProperties = p.into();
            let tech = tech_from(&props, "wavpack", "WavPack", "wv", p.is_lossless());
            (f.into(), tech)
        }
        FileType::Mpeg => {
            let f = MpegFile::read_from(&mut reader, opts).ok()?;
            let p = *f.properties();
            let props: FileProperties = p.into();
            let tech = match p.layer() {
                Layer::Layer3 => tech_from(&props, "mp3", "MP3", "mp3", false),
                Layer::Layer2 => tech_from(&props, "mp2", "MP2", "mp3", false),
                Layer::Layer1 => tech_from(&props, "mp1", "MP1", "mp3", false),
            };
            (f.into(), tech)
        }
        _ => {
            let tagged = Probe::new(&mut reader).options(opts).guess_file_type().ok()?.read().ok()?;
            let props = tagged.properties().clone();
            let tech = match ft {
                FileType::Flac => tech_from(&props, "flac", "FLAC", "flac", true),
                FileType::Ape => tech_from(&props, "ape", "Monkey's Audio", "ape", true),
                FileType::Opus => tech_from(&props, "opus", "Opus", "ogg", false),
                FileType::Vorbis => tech_from(&props, "vorbis", "Vorbis", "ogg", false),
                FileType::Speex => tech_from(&props, "speex", "Speex", "ogg", false),
                FileType::Mpc => tech_from(&props, "musepack8", "Musepack", "mpc", false),
                FileType::Aac => tech_from(&props, "aac", "AAC", "aac", false),
                _ => None,
            };
            (tagged, tech)
        }
    };
    Some((tags_of(&tagged), tech))
}

/// Étiquettes seules (pochette, paroles), sans analyse du flux audio.
fn lofty_tags(path: &Path) -> Option<TaggedFile> {
    guard_lofty(path, |mut opts| {
        opts.read_properties(false);
        // D'après le contenu : l'extension (.oga, .mpga, .bwf…) ne dit pas
        // toujours le format à lofty.
        Probe::open(path).ok()?.options(opts).guess_file_type().ok()?.read().ok()
    })
}

/// Pochette intégrée : couverture avant en priorité.
pub fn embedded_picture(path: &Path) -> Option<Vec<u8>> {
    if let Some(tagged) = lofty_tags(path) {
        let mut best: Option<Vec<u8>> = None;
        for tag in tagged.tags() {
            for pic in tag.pictures() {
                if pic.pic_type() == PictureType::CoverFront {
                    return Some(pic.data().to_vec());
                }
                if best.is_none() {
                    best = Some(pic.data().to_vec());
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    Demuxer::open(&path.to_string_lossy()).ok()?.attached_picture()
}

/// Paroles intégrées en texte (USLT, ©lyr, LYRICS…).
pub fn embedded_lyrics(path: &Path) -> Option<String> {
    let tagged = lofty_tags(path)?;
    tagged.tags().iter().find_map(lyrics_of)
}

fn ff_tag(tags: &[(String, String)], keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some((_, v)) = tags.iter().find(|(tk, _)| tk.eq_ignore_ascii_case(k)) {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn tech_from_stream(info: &StreamInfo) -> TechInfo {
    TechInfo {
        codec: info.codec.clone(),
        codec_label: info.codec_label(),
        container: info.container.clone(),
        sample_rate: if info.is_dsd {
            info.dsd_byte_rate * 8
        } else {
            info.sample_rate
        },
        bits: info.bits,
        bitrate_kbps: (info.bitrate / 1000) as u32,
        channels: info.channels.num() as u32,
        channel_layout: info.channels.describe(),
        lossless: info.lossless,
        dsd: info.is_dsd,
        immersive: info.immersive_label().unwrap_or("").to_string(),
        duration_ms: (info.duration * 1000.0).round() as i64,
    }
}

fn apply_tech(t: &mut ScannedTrack, tech: &TechInfo) {
    t.codec = tech.codec.clone();
    t.codec_label = tech.codec_label.clone();
    t.container = tech.container.clone();
    t.sample_rate = tech.sample_rate;
    t.bits = tech.bits;
    t.bitrate = tech.bitrate_kbps;
    t.channels = tech.channels;
    t.channel_layout = tech.channel_layout.clone();
    t.lossless = tech.lossless;
    // Règle commune « Hi-Res Lossless » (24 bits et 88,2 kHz au moins, ou DSD).
    t.hires = quality::is_hires_lossless(tech.lossless, tech.bits, tech.sample_rate, tech.dsd);
    t.immersive = tech.immersive.clone();
    t.dsd = tech.dsd;
    t.duration_ms = tech.duration_ms;
}

/// Extensions pouvant porter une étiquette ID3v2 en tête (trame SYLT).
fn may_have_id3(path: &Path) -> bool {
    path.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_lowercase();
            matches!(
                e.as_str(),
                "mp3" | "mp2" | "mpga" | "aac" | "adts" | "aif" | "aiff" | "aifc" | "wav" | "wave"
            )
        })
        .unwrap_or(false)
}

fn finish_keys(t: &mut ScannedTrack) {
    let group_artist = if t.album_artist.is_empty() {
        t.artist.clone()
    } else {
        t.album_artist.clone()
    };
    t.album_key = if t.album.is_empty() {
        hash_hex(&["dossier", &t.folder])
    } else {
        hash_hex(&[&group_artist, &t.album])
    };
    t.art_key = if t.album.is_empty() {
        hash_hex(&["fichier", &t.path])
    } else {
        t.album_key.clone()
    };
    t.sort_title = sort_key(&t.title);
    t.sort_artist = sort_key(&group_artist);
    t.sort_album = if t.album.is_empty() {
        folder_sort_key(&t.folder)
    } else {
        sort_key(&t.album)
    };
}

/// Analyse un fichier audio complet. lofty fournit les étiquettes et, pour
/// les formats courants (FLAC, ALAC, AAC, MP3, Ogg, WAV, AIFF, APE,
/// WavPack, Musepack), les caractéristiques techniques : FFmpeg
/// (`avformat_find_stream_info`, beaucoup plus coûteux) n'est ouvert que
/// pour les autres (Dolby, DTS, DSD, Matroska…).
pub fn scan_file(path: &Path, mtime: i64, size: i64, ctx: &ScanContext) -> Result<ScannedTrack> {
    let (lt, fast) = match guard_lofty(path, |opts| lofty_read(path, opts)) {
        Some((tags, tech)) => (tags, tech),
        None => (Tags::default(), None),
    };
    let (tech, fft, side_rg, ff_pic) = match fast {
        Some(t) => (t, Vec::new(), None, false),
        None => {
            let demux = Demuxer::open(&path.to_string_lossy())?;
            let tech = tech_from_stream(&demux.info);
            let fft = demux.tags();
            let side_rg = demux.replaygain();
            let ff_pic = demux.attached_picture().is_some();
            (tech, fft, side_rg, ff_pic)
        }
    };

    let mut t = ScannedTrack {
        path: path.to_string_lossy().into_owned(),
        folder: path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        filename: path
            .file_name()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        mtime,
        size,
        ..Default::default()
    };
    let title = lt.title.or_else(|| ff_tag(&fft, &["title"]));
    t.artist = lt.artist.or_else(|| ff_tag(&fft, &["artist", "performer"])).unwrap_or_default();
    t.album = lt.album.or_else(|| ff_tag(&fft, &["album"])).unwrap_or_default();
    t.untagged = title.is_none() && t.artist.is_empty() && t.album.is_empty();
    t.title = title.unwrap_or_else(|| {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    t.album_artist = lt
        .album_artist
        .or_else(|| ff_tag(&fft, &["album_artist", "albumartist", "album artist"]))
        // Plusieurs artistes sans artiste d'album : l'album reste classé sous
        // le premier, avec les titres qu'il signe seul.
        .or(lt.lead_artist)
        .unwrap_or_default();
    t.genre = lt.genre.or_else(|| ff_tag(&fft, &["genre"])).unwrap_or_default();
    t.composer = lt.composer.or_else(|| ff_tag(&fft, &["composer"])).unwrap_or_default();
    t.year = lt
        .year
        .or_else(|| ff_tag(&fft, &["date", "year", "originaldate"]).and_then(|v| parse_year(&v)))
        .unwrap_or(0);
    t.track_no = lt
        .track
        .or_else(|| ff_tag(&fft, &["track", "tracknumber"]).and_then(|v| parse_index(&v)))
        .unwrap_or(0);
    t.disc_no = lt
        .disc
        .or_else(|| ff_tag(&fft, &["disc", "discnumber"]).and_then(|v| parse_index(&v)))
        .unwrap_or(0);
    t.rg = if lt.rg.track_gain.is_some() || lt.rg.album_gain.is_some() {
        lt.rg
    } else {
        side_rg.unwrap_or_default()
    };
    t.has_art = lt.has_art || ff_pic;
    t.has_lyrics = lt.has_lyrics
        || ctx.has_external_lyrics(path)
        || (may_have_id3(path) && crate::lyrics::id3::has_sylt(path));
    apply_tech(&mut t, &tech);
    finish_keys(&mut t);
    Ok(t)
}

/// Décrit `t` d'après la piste `ct` de la feuille (titre à part).
fn apply_sheet(t: &mut ScannedTrack, sheet: &CueSheet, ct: &CueTrack) {
    if let Some(p) = ct.performer.as_ref().or(sheet.performer.as_ref()) {
        t.artist = p.clone();
    }
    if let Some(p) = sheet.performer.as_ref() {
        t.album_artist = p.clone();
    }
    if let Some(a) = sheet.title.as_ref() {
        t.album = a.clone();
    }
    if let Some(g) = sheet.genre.as_ref() {
        t.genre = g.clone();
    }
    if let Some(y) = sheet.date.as_deref().and_then(parse_year) {
        t.year = y;
    }
    if sheet.disc > 0 {
        t.disc_no = sheet.disc;
    }
    t.track_no = ct.number;
}

/// Analyse un fichier d'un album déjà découpé (une feuille, un fichier par
/// piste) : le fichier entier, avec ses propres étiquettes et son
/// ReplayGain. La feuille ne sert qu'à nommer un fichier sans étiquettes.
pub fn scan_split(sheet: &CueSheet, audio: &Path, mtime: i64, size: i64, ctx: &ScanContext) -> Result<ScannedTrack> {
    let mut t = scan_file(audio, mtime, size, ctx)?;
    if t.untagged {
        if let Some(ct) = sheet.tracks.iter().find(|c| c.file == audio) {
            apply_sheet(&mut t, sheet, ct);
            if let Some(title) = ct.title.clone() {
                t.title = title;
            }
            finish_keys(&mut t);
        }
    }
    Ok(t)
}

/// Analyse un fichier découpé par une feuille CUE : une entrée par piste.
pub fn scan_cue(sheet: &CueSheet, audio: &Path, mtime: i64, size: i64, ctx: &ScanContext) -> Result<Vec<ScannedTrack>> {
    let base = scan_file(audio, mtime, size, ctx)?;
    let file_dur = base.duration_ms;
    let mut out = Vec::new();
    for (i, cue_index) in cue::tracks_of(sheet, audio) {
        let ct = &sheet.tracks[i];
        let start_ms = (ct.start * 1000.0).round() as i64;
        let end_ms = cue::track_end(sheet, i).map(|e| (e * 1000.0).round() as i64);
        let mut t = base.clone();
        t.cue_index = cue_index;
        apply_sheet(&mut t, sheet, ct);
        t.title = ct.title.clone().unwrap_or_else(|| crate::i18n::tf("cue_track", &[&ct.number]));
        t.start_ms = start_ms;
        t.end_ms = end_ms;
        // Fichier plus court que sa feuille : durée nulle, jamais négative.
        t.duration_ms = (end_ms.unwrap_or(file_dur) - start_ms).max(0);
        t.rg.track_gain = None;
        t.rg.track_peak = None;
        finish_keys(&mut t);
        out.push(t);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers() {
        assert_eq!(parse_year("2019-05-03"), Some(2019));
        assert_eq!(parse_year("20190503"), Some(2019));
        assert_eq!(parse_year("03/05/2019"), Some(2019));
        assert_eq!(parse_year("1999/2000"), Some(1999));
        assert_eq!(parse_year("03/05"), None);
        assert_eq!(parse_index("3/12"), Some(3));
        assert_eq!(parse_gain("-6.54 dB"), Some(-6.54));
        assert_eq!(parse_gain("+1,20 dB"), Some(1.2));
    }
}
