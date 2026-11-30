//! Enveloppes sûres (RAII) autour des objets FFmpeg utilisés par le moteur.
//!
//! Chaque pointeur brut est possédé par exactement une enveloppe et libéré
//! dans `Drop`. Les blocs `unsafe` sont limités à ce module et aux modules
//! `demux`, `audio::decode` et `audio::filter::resample`.

use std::ffi::{CStr, CString};
use std::ptr;

use ffsys as sys;

use crate::error::{CoreError, Result};

/// Message d'erreur FFmpeg lisible.
pub fn err_string(code: i32) -> String {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: le tampon est valide et sa taille est transmise.
    unsafe {
        sys::av_strerror(code, buf.as_mut_ptr(), buf.len());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

pub fn ff_error(context: &str, code: i32) -> CoreError {
    CoreError::Ffmpeg {
        context: context.to_string(),
        message: err_string(code),
    }
}

/// Convertit un code de retour FFmpeg en `Result`.
pub fn check(code: i32, context: &str) -> Result<i32> {
    if code < 0 {
        Err(ff_error(context, code))
    } else {
        Ok(code)
    }
}

pub fn cstring(s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| CoreError::Invalid(crate::i18n::tf("nul_in_string", &[&s])))
}

/// Configure la verbosité des journaux FFmpeg (une seule fois).
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: appel global sans pointeur.
        unsafe { sys::av_log_set_level(sys::AV_LOG_ERROR as i32) };
    });
}

/// Paquet compressé (`AVPacket`).
pub struct Packet(*mut sys::AVPacket);

// SAFETY: un AVPacket n'est lié à aucun thread ; il n'est jamais partagé
// simultanément (pas de `Sync`).
unsafe impl Send for Packet {}

impl Packet {
    pub fn new() -> Result<Self> {
        // SAFETY: allocation FFmpeg, nulle en cas d'échec.
        let p = unsafe { sys::av_packet_alloc() };
        if p.is_null() {
            return Err(CoreError::Ffmpeg {
                context: "av_packet_alloc".into(),
                message: crate::i18n::t("out_of_memory").into(),
            });
        }
        Ok(Packet(p))
    }

    /// Crée un paquet contenant une copie de `data`.
    pub fn from_bytes(data: &[u8], pts: i64) -> Result<Self> {
        let pkt = Packet::new()?;
        // SAFETY: av_new_packet alloue `size` octets + remplissage.
        unsafe {
            check(sys::av_new_packet(pkt.0, data.len() as i32), "av_new_packet")?;
            if !data.is_empty() {
                ptr::copy_nonoverlapping(data.as_ptr(), (*pkt.0).data, data.len());
            }
            (*pkt.0).pts = pts;
            (*pkt.0).dts = pts;
        }
        Ok(pkt)
    }

    pub fn as_ptr(&self) -> *const sys::AVPacket {
        self.0
    }

    pub fn as_mut_ptr(&mut self) -> *mut sys::AVPacket {
        self.0
    }

    pub fn unref(&mut self) {
        // SAFETY: pointeur valide possédé.
        unsafe { sys::av_packet_unref(self.0) }
    }

    pub fn data(&self) -> &[u8] {
        // SAFETY: data/size décrivent le tampon du paquet tant qu'il vit.
        unsafe {
            let p = &*self.0;
            if p.data.is_null() || p.size <= 0 {
                &[]
            } else {
                std::slice::from_raw_parts(p.data, p.size as usize)
            }
        }
    }

    pub fn stream_index(&self) -> i32 {
        unsafe { (*self.0).stream_index }
    }

    pub fn pts(&self) -> Option<i64> {
        let v = unsafe { (*self.0).pts };
        (v != sys::AV_NOPTS_VALUE).then_some(v)
    }

    pub fn dts(&self) -> Option<i64> {
        let v = unsafe { (*self.0).dts };
        (v != sys::AV_NOPTS_VALUE).then_some(v)
    }

    pub fn duration(&self) -> i64 {
        unsafe { (*self.0).duration }
    }

    pub fn set_timestamps(&mut self, pts: i64) {
        unsafe {
            (*self.0).pts = pts;
            (*self.0).dts = pts;
        }
    }

    /// Nouvelle référence vers les mêmes données.
    pub fn try_clone(&self) -> Result<Packet> {
        let out = Packet::new()?;
        // SAFETY: deux paquets valides.
        unsafe { check(sys::av_packet_ref(out.0, self.0), "av_packet_ref")? };
        Ok(out)
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        // SAFETY: av_packet_free accepte un pointeur vers notre pointeur.
        unsafe { sys::av_packet_free(&mut self.0) }
    }
}

/// Trame audio décodée (`AVFrame`).
pub struct Frame(*mut sys::AVFrame);

// SAFETY: voir `Packet`.
unsafe impl Send for Frame {}

impl Frame {
    pub fn new() -> Result<Self> {
        let p = unsafe { sys::av_frame_alloc() };
        if p.is_null() {
            return Err(CoreError::Ffmpeg {
                context: "av_frame_alloc".into(),
                message: crate::i18n::t("out_of_memory").into(),
            });
        }
        Ok(Frame(p))
    }

    /// Alloue une trame audio entrelacée ou planaire.
    pub fn alloc_audio(
        format: sys::AVSampleFormat,
        layout: &ChLayout,
        rate: i32,
        nb_samples: i32,
    ) -> Result<Self> {
        let f = Frame::new()?;
        // SAFETY: champs remplis avant av_frame_get_buffer comme l'exige l'API.
        unsafe {
            (*f.0).format = format.0 as i32;
            (*f.0).sample_rate = rate;
            (*f.0).nb_samples = nb_samples;
            check(
                sys::av_channel_layout_copy(&mut (*f.0).ch_layout, layout.as_ptr()),
                "av_channel_layout_copy",
            )?;
            check(sys::av_frame_get_buffer(f.0, 0), "av_frame_get_buffer")?;
        }
        Ok(f)
    }

    pub fn as_ptr(&self) -> *const sys::AVFrame {
        self.0
    }

    pub fn as_mut_ptr(&mut self) -> *mut sys::AVFrame {
        self.0
    }

    pub fn unref(&mut self) {
        unsafe { sys::av_frame_unref(self.0) }
    }

    pub fn nb_samples(&self) -> i32 {
        unsafe { (*self.0).nb_samples }
    }

    pub fn format(&self) -> sys::AVSampleFormat {
        sys::AVSampleFormat(unsafe { (*self.0).format } as _)
    }

    pub fn sample_rate(&self) -> i32 {
        unsafe { (*self.0).sample_rate }
    }

    pub fn channels(&self) -> i32 {
        unsafe { (*self.0).ch_layout.nb_channels }
    }

    pub fn layout(&self) -> Result<ChLayout> {
        ChLayout::copy_from(unsafe { &(*self.0).ch_layout })
    }

    /// Horodatage le plus fiable (best_effort puis pts).
    pub fn pts(&self) -> Option<i64> {
        unsafe {
            let b = (*self.0).best_effort_timestamp;
            if b != sys::AV_NOPTS_VALUE {
                return Some(b);
            }
            let p = (*self.0).pts;
            (p != sys::AV_NOPTS_VALUE).then_some(p)
        }
    }

    pub fn set_pts(&mut self, pts: Option<i64>) {
        unsafe { (*self.0).pts = pts.unwrap_or(sys::AV_NOPTS_VALUE) }
    }

    /// Pointeurs de plans (`extended_data`).
    pub fn planes(&self) -> *const *const u8 {
        unsafe { (*self.0).extended_data as *const *const u8 }
    }

    /// Premier plan, en écriture.
    pub fn data_mut(&mut self, plane: usize) -> *mut u8 {
        unsafe { *(*self.0).extended_data.add(plane) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { sys::av_frame_free(&mut self.0) }
    }
}

/// Disposition des canaux (`AVChannelLayout`) avec libération automatique.
pub struct ChLayout(sys::AVChannelLayout);

// SAFETY: structure de valeurs ; une disposition « custom » possède son
// tableau, libéré une seule fois dans Drop.
unsafe impl Send for ChLayout {}

impl ChLayout {
    pub fn from_mask(mask: u64) -> Result<Self> {
        let mut l = sys::AVChannelLayout::default();
        unsafe {
            check(
                sys::av_channel_layout_from_mask(&mut l, mask),
                "av_channel_layout_from_mask",
            )?
        };
        Ok(ChLayout(l))
    }

    pub fn default_for(channels: i32) -> Self {
        let mut l = sys::AVChannelLayout::default();
        unsafe { sys::av_channel_layout_default(&mut l, channels.max(1)) };
        ChLayout(l)
    }

    pub fn copy_from(src: *const sys::AVChannelLayout) -> Result<Self> {
        let mut l = sys::AVChannelLayout::default();
        unsafe { check(sys::av_channel_layout_copy(&mut l, src), "av_channel_layout_copy")? };
        Ok(ChLayout(l))
    }

    pub fn as_ptr(&self) -> *const sys::AVChannelLayout {
        &self.0
    }

    pub fn nb_channels(&self) -> i32 {
        self.0.nb_channels
    }

    /// Masque des haut-parleurs présents (ordre natif ou personnalisé).
    pub fn mask(&self) -> u64 {
        unsafe { sys::av_channel_layout_subset(&self.0, u64::MAX) }
    }

    pub fn is_native(&self) -> bool {
        self.0.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
    }

    /// Disposition en ordre natif équivalente (ordre non spécifié → défaut).
    pub fn normalized(&self) -> ChLayout {
        let n = self.nb_channels();
        if self.is_native() {
            if let Ok(c) = ChLayout::copy_from(&self.0) {
                return c;
            }
        }
        let m = self.mask();
        if m != 0 && m.count_ones() as i32 == n {
            if let Ok(l) = ChLayout::from_mask(m) {
                return l;
            }
        }
        ChLayout::default_for(n)
    }

    pub fn describe(&self) -> String {
        let mut buf = [0 as libc::c_char; 128];
        unsafe {
            if sys::av_channel_layout_describe(&self.0, buf.as_mut_ptr(), buf.len()) < 0 {
                return crate::i18n::tf("n_channels", &[&self.nb_channels()]);
            }
            CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
        }
    }

    pub fn equals(&self, other: &ChLayout) -> bool {
        unsafe { sys::av_channel_layout_compare(&self.0, &other.0) == 0 }
    }
}

impl Clone for ChLayout {
    fn clone(&self) -> Self {
        ChLayout::copy_from(&self.0).unwrap_or_else(|_| ChLayout::default_for(self.nb_channels()))
    }
}

impl Drop for ChLayout {
    fn drop(&mut self) {
        unsafe { sys::av_channel_layout_uninit(&mut self.0) }
    }
}

/// Nom court libavcodec d'un codec (« flac », « eac3 », « dsd_lsbf_planar »…).
pub fn codec_name(id: sys::AVCodecID) -> String {
    unsafe {
        let p = sys::avcodec_get_name(id);
        if p.is_null() {
            crate::i18n::t("unknown").into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// Nom long d'un codec (« FLAC (Free Lossless Audio Codec) »).
pub fn codec_long_name(id: sys::AVCodecID) -> Option<String> {
    unsafe {
        let d = sys::avcodec_descriptor_get(id);
        if d.is_null() || (*d).long_name.is_null() {
            None
        } else {
            Some(CStr::from_ptr((*d).long_name).to_string_lossy().into_owned())
        }
    }
}

/// Identifiant libavcodec à partir du nom court.
pub fn codec_id_by_name(name: &str) -> Option<sys::AVCodecID> {
    let c = cstring(name).ok()?;
    unsafe {
        let d = sys::avcodec_descriptor_get_by_name(c.as_ptr());
        (!d.is_null()).then(|| (*d).id)
    }
}

pub fn profile_name(id: sys::AVCodecID, profile: i32) -> Option<String> {
    if profile < 0 {
        return None;
    }
    unsafe {
        let p = sys::avcodec_profile_name(id, profile);
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

pub fn has_decoder(id: sys::AVCodecID) -> bool {
    unsafe { !sys::avcodec_find_decoder(id).is_null() }
}

/// Lit toutes les entrées d'un dictionnaire FFmpeg.
///
/// # Safety
/// `dict` doit être nul ou pointer vers un dictionnaire valide.
pub unsafe fn dict_entries(dict: *const sys::AVDictionary) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if dict.is_null() {
        return out;
    }
    let mut e: *const sys::AVDictionaryEntry = ptr::null();
    loop {
        e = sys::av_dict_get(dict, c"".as_ptr(), e, sys::AV_DICT_IGNORE_SUFFIX as i32);
        if e.is_null() {
            break;
        }
        let k = CStr::from_ptr((*e).key).to_string_lossy().into_owned();
        let v = CStr::from_ptr((*e).value).to_string_lossy().into_owned();
        out.push((k, v));
    }
    out
}

/// Nom d'un format d'échantillon (« fltp », « s32 »…).
pub fn sample_fmt_name(fmt: sys::AVSampleFormat) -> String {
    unsafe {
        let p = sys::av_get_sample_fmt_name(fmt);
        if p.is_null() {
            "?".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub fn bytes_per_sample(fmt: sys::AVSampleFormat) -> i32 {
    unsafe { sys::av_get_bytes_per_sample(fmt) }
}

pub fn is_planar(fmt: sys::AVSampleFormat) -> bool {
    unsafe { sys::av_sample_fmt_is_planar(fmt) != 0 }
}

/// Conversion d'un horodatage en secondes.
pub fn ts_to_secs(ts: i64, tb: sys::AVRational) -> f64 {
    if tb.den == 0 {
        return 0.0;
    }
    ts as f64 * tb.num as f64 / tb.den as f64
}

pub fn secs_to_ts(secs: f64, tb: sys::AVRational) -> i64 {
    if tb.num == 0 {
        return 0;
    }
    (secs * tb.den as f64 / tb.num as f64).round() as i64
}
