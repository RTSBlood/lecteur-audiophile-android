//! Banc d'essai du cœur sur l'ordinateur : vrais modules, FFmpeg et décodeurs
//! remplacés par des doublures (`demux`, `ff`, `audio::decode`,
//! `audio::filter::resample`). Les essais sont dans les modules eux-mêmes.
#![allow(dead_code, unused_imports)]

uniffi::setup_scaffolding!();

pub mod audio;
pub mod demux;
pub mod ff;

#[path = "../../core/src/api.rs"]
pub mod api;
#[path = "../../core/src/error.rs"]
pub mod error;
#[path = "../../core/src/i18n.rs"]
pub mod i18n;
#[path = "../../core/src/library/mod.rs"]
pub mod library;
#[path = "../../core/src/lyrics/mod.rs"]
pub mod lyrics;
#[path = "../../core/src/platform.rs"]
pub mod platform;
#[path = "../../core/src/player/mod.rs"]
pub mod player;
#[path = "../../core/src/util.rs"]
pub mod util;

pub use api::*;
