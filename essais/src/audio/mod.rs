//! Chaîne audio du cœur ; seul `decode` est une doublure.

#[path = "../../../core/src/audio/chmap.rs"]
pub mod chmap;
#[path = "../../../core/src/audio/chmap_sel.rs"]
pub mod chmap_sel;
#[path = "../../../core/src/audio/format.rs"]
pub mod format;
#[path = "../../../core/src/audio/out/mod.rs"]
pub mod out;
#[path = "../../../core/src/audio/quality.rs"]
pub mod quality;
#[path = "../../../core/src/audio/ring.rs"]
pub mod ring;

pub mod decode;
pub mod filter;
