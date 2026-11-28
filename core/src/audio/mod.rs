//! Chaîne audio : formats, cartes de canaux (portage de `audio/chmap*.c` de
//! mpv), décodeurs, filtres DSP et sorties.

pub mod chmap;
pub mod chmap_sel;
pub mod decode;
pub mod filter;
pub mod format;
pub mod out;
pub mod quality;
pub mod ring;
