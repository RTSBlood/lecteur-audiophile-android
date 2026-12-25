//! Enregistrements exposés à l'interface (via uniffi).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AudioBadge {
    HiResLossless,
    Lossless,
    DolbyAtmos,
    DolbyAudio,
    DtsX,
    Dts,
    Dsd,
    Multicanal,
}

impl AudioBadge {
    pub fn label(self) -> &'static str {
        match self {
            AudioBadge::HiResLossless => "Hi-Res Lossless",
            AudioBadge::Lossless => "Lossless",
            AudioBadge::DolbyAtmos => "Dolby Atmos",
            AudioBadge::DolbyAudio => "Dolby Audio",
            AudioBadge::DtsX => "DTS:X",
            AudioBadge::Dts => "DTS",
            AudioBadge::Dsd => "DSD",
            AudioBadge::Multicanal => crate::i18n::t("badge_multichannel"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct TrackInfo {
    pub id: i64,
    pub path: String,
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
    pub codec: String,
    pub container: String,
    pub sample_rate: u32,
    pub bits: u32,
    pub bitrate_kbps: u32,
    pub channels: u32,
    pub channel_layout: String,
    pub badges: Vec<AudioBadge>,
    /// Résumé technique : « FLAC · 24 bits · 96 kHz ».
    pub format_summary: String,
    pub favorite: bool,
    pub play_count: u32,
    pub last_played: Option<i64>,
    pub date_added: i64,
    pub album_key: String,
    pub art_key: String,
    pub has_lyrics: bool,
    pub folder: String,
    pub is_cue: bool,
    /// Lettre d'index pour la barre alphabétique (selon le tri demandé).
    pub letter: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AlbumInfo {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub year: u32,
    pub genre: String,
    pub track_count: u32,
    pub duration_ms: i64,
    pub art_key: String,
    pub badges: Vec<AudioBadge>,
    pub letter: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtistInfo {
    pub name: String,
    pub album_count: u32,
    pub track_count: u32,
    pub art_key: String,
    pub letter: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtistDetail {
    pub name: String,
    pub albums: Vec<AlbumInfo>,
    pub tracks: Vec<TrackInfo>,
    pub total_duration_ms: i64,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct GenreInfo {
    pub name: String,
    pub track_count: u32,
    pub album_count: u32,
    pub art_key: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct FolderEntry {
    pub path: String,
    pub name: String,
    pub track_count: u32,
    pub art_key: String,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct FolderListing {
    pub path: String,
    pub name: String,
    pub parent: Option<String>,
    pub folders: Vec<FolderEntry>,
    pub tracks: Vec<TrackInfo>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PlaylistInfo {
    pub id: i64,
    pub name: String,
    pub track_count: u32,
    pub duration_ms: i64,
    pub art_key: String,
    pub modified: i64,
}

/// Résultat d'un import M3U.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PlaylistImport {
    /// Playlist créée ; aucune si aucun titre n'a été trouvé.
    pub id: Option<i64>,
    pub name: String,
    /// Titres du fichier retrouvés dans la bibliothèque, sur `total`.
    pub found: u32,
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SearchResults {
    pub tracks: Vec<TrackInfo>,
    pub albums: Vec<AlbumInfo>,
    pub artists: Vec<ArtistInfo>,
    pub genres: Vec<GenreInfo>,
    pub folders: Vec<FolderEntry>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ScanSummary {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    pub total: u32,
    pub errors: u32,
    pub duration_ms: i64,
    /// Dossiers illisibles, ou vides alors que la bibliothèque y connaît des
    /// morceaux : ceux-ci ont été conservés tels quels.
    pub unavailable: Vec<String>,
    /// Dossiers choisis contenant un fichier `.nomedia` (« ne pas montrer aux
    /// applications ») : ils sont ignorés, sauf accord de l'utilisateur.
    pub hidden: Vec<String>,
    /// Vérification au lancement, que l'utilisateur n'a pas demandée.
    pub quiet: bool,
}

impl ScanSummary {
    /// Bilan de deux analyses enchaînées.
    pub fn followed_by(self, next: ScanSummary) -> ScanSummary {
        ScanSummary {
            added: self.added + next.added,
            updated: self.updated + next.updated,
            removed: self.removed + next.removed,
            duration_ms: self.duration_ms + next.duration_ms,
            ..next
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LibraryStats {
    pub tracks: u32,
    pub albums: u32,
    pub artists: u32,
    pub genres: u32,
    pub total_duration_ms: i64,
    pub total_size_bytes: i64,
    pub hires_tracks: u32,
    pub lossless_tracks: u32,
    pub immersive_tracks: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TrackSort {
    Titre,
    Artiste,
    Album,
    DateAjout,
    Duree,
    Annee,
    Ecoutes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AlbumSort {
    Titre,
    Artiste,
    Annee,
    DateAjout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SmartPlaylist {
    PlusEcoutes,
    AjoutsRecents,
    JamaisEcoutes,
    HauteResolution,
    SonImmersif,
    SansPerte,
    ARedecouvrir,
}

impl SmartPlaylist {
    pub fn title(self) -> &'static str {
        match self {
            SmartPlaylist::PlusEcoutes => crate::i18n::t("smart_most_played"),
            SmartPlaylist::AjoutsRecents => crate::i18n::t("smart_recently_added"),
            SmartPlaylist::JamaisEcoutes => crate::i18n::t("smart_never_played"),
            SmartPlaylist::HauteResolution => crate::i18n::t("smart_high_res"),
            SmartPlaylist::SonImmersif => crate::i18n::t("smart_immersive"),
            SmartPlaylist::SansPerte => crate::i18n::t("smart_lossless"),
            SmartPlaylist::ARedecouvrir => crate::i18n::t("smart_rediscover"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtPalette {
    pub dominant: u32,
    pub vibrant: u32,
    pub muted: u32,
    pub dark: u32,
    pub light: u32,
    pub is_dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ArtSize {
    Miniature,
    Grande,
}

impl ArtSize {
    pub fn pixels(self) -> u32 {
        match self {
            ArtSize::Miniature => 256,
            ArtSize::Grande => 1024,
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            ArtSize::Miniature => "s",
            ArtSize::Grande => "l",
        }
    }
}
