//! Liaisons brutes FFmpeg 7.x. Toute utilisation passe par les enveloppes sûres
//! de `lecteur_core::ff`.
#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    dead_code,
    improper_ctypes,
    unnecessary_transmutes,
    clippy::all
)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

/// Valeur « pas d'horodatage » (`AV_NOPTS_VALUE`), macro non traduite par bindgen.
pub const AV_NOPTS_VALUE: i64 = i64::MIN;
/// Base de temps interne d'FFmpeg en microsecondes.
pub const AV_TIME_BASE_I64: i64 = 1_000_000;

const fn fferrtag(a: u8, b: u8, c: u8, d: u8) -> i32 {
    -((a as i32) | ((b as i32) << 8) | ((c as i32) << 16) | ((d as i32) << 24))
}

pub const AVERROR_EOF: i32 = fferrtag(b'E', b'O', b'F', b' ');
pub const AVERROR_INVALIDDATA: i32 = fferrtag(b'I', b'N', b'D', b'A');
pub const AVERROR_DECODER_NOT_FOUND: i32 = fferrtag(0xF8, b'D', b'E', b'C');
pub const AVERROR_DEMUXER_NOT_FOUND: i32 = fferrtag(0xF8, b'D', b'E', b'M');
pub const AVERROR_EAGAIN: i32 = -libc::EAGAIN;
pub const AVERROR_ENOMEM: i32 = -libc::ENOMEM;

/// `AVERROR(e)`.
pub const fn averror(e: i32) -> i32 {
    -e
}
