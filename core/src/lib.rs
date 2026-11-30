//! Cœur Rust du lecteur audiophile.
//!
//! Le moteur de lecture est un portage en Rust de la partie fonctionnelle de
//! mpv (démultiplexage libavformat, décodeurs `ad_lavc` / `ad_spdif` / `ad_dsd`,
//! sélection des canaux, sortie AAudio, lecture sans blanc, ReplayGain), étendu
//! avec un décodeur matériel MediaCodec pour Dolby Atmos / AC-4, une chaîne DSP
//! (égaliseur paramétrique, crossfeed, virtualisation binaurale), la
//! bibliothèque musicale SQLite/FTS5, les paroles `.lrc` et les pochettes.

uniffi::setup_scaffolding!();

pub mod api;
pub mod audio;
pub mod demux;
pub mod error;
pub mod ff;
pub mod i18n;
pub mod library;
pub mod lyrics;
pub mod platform;
pub mod player;
pub mod util;

pub use api::*;
