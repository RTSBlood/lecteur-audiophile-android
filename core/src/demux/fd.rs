//! Lecture d'un fichier par un descripteur déjà ouvert (« Ouvrir avec » :
//! `content://`). Android n'autorise pas toujours à rouvrir par son adresse
//! `/proc/self/fd/N` un fichier privé d'une autre application (pièce jointe) ;
//! le descripteur reçu, lui, reste lisible.
//!
//! Chaque lecteur garde sa propre position (`pread`) : les étiquettes et la
//! lecture peuvent passer par le même descripteur sans se gêner.

use std::ffi::{c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use ffsys as sys;

use crate::error::{CoreError, Result};

const BUFFER: usize = 64 * 1024;

struct Reader {
    fd: OwnedFd,
    pos: i64,
    size: i64,
}

/// Contexte d'entrée libavformat adossé à un descripteur.
pub struct FdInput {
    pb: *mut sys::AVIOContext,
    reader: *mut Reader,
}

/// Numéro du descripteur désigné par `path`, s'il s'agit d'une telle adresse.
pub fn descriptor(path: &str) -> Option<i32> {
    path.strip_prefix("/proc/self/fd/")?.parse().ok()
}

fn last_error() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO)
}

unsafe extern "C" fn read(opaque: *mut c_void, buf: *mut u8, len: c_int) -> c_int {
    // SAFETY: `opaque` est le `Reader` créé par `FdInput::open`, vivant tant
    // que le contexte existe ; FFmpeg n'appelle ces fonctions que depuis le
    // thread qui lit.
    let r = &mut *(opaque as *mut Reader);
    loop {
        let n = libc::pread64(r.fd.as_raw_fd(), buf as *mut c_void, len.max(0) as usize, r.pos);
        if n > 0 {
            r.pos += n as i64;
            return n as c_int;
        }
        if n == 0 {
            return sys::AVERROR_EOF;
        }
        let e = last_error();
        if e != libc::EINTR {
            return sys::averror(e);
        }
    }
}

unsafe extern "C" fn seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    // SAFETY: voir `read`.
    let r = &mut *(opaque as *mut Reader);
    let base = match whence & !(sys::AVSEEK_FORCE as c_int) {
        w if w == sys::AVSEEK_SIZE as c_int => return r.size,
        libc::SEEK_SET => 0,
        libc::SEEK_CUR => r.pos,
        libc::SEEK_END => r.size,
        _ => return sys::averror(libc::EINVAL) as i64,
    };
    match base.checked_add(offset).filter(|p| *p >= 0) {
        Some(p) => {
            r.pos = p;
            p
        }
        None => sys::averror(libc::EINVAL) as i64,
    }
}

impl FdInput {
    pub fn open(fd: i32) -> Result<FdInput> {
        // SAFETY: `dup` valide le descripteur ; la copie nous appartient, le
        // descripteur d'origine reste à son propriétaire (Kotlin).
        let fd = unsafe {
            let copy = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0);
            if copy < 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            OwnedFd::from_raw_fd(copy)
        };
        let file = std::fs::File::from(fd);
        let size = file.metadata().map_err(CoreError::Io)?.len() as i64;
        let reader = Box::into_raw(Box::new(Reader {
            fd: file.into(),
            pos: 0,
            size,
        }));
        // SAFETY: tampon alloué par FFmpeg, qui peut le remplacer ; tout est
        // libéré par `Drop`, ou ici en cas d'échec.
        unsafe {
            let buffer = sys::av_malloc(BUFFER) as *mut u8;
            let pb = if buffer.is_null() {
                std::ptr::null_mut()
            } else {
                sys::avio_alloc_context(buffer, BUFFER as c_int, 0, reader as *mut c_void, Some(read), None, Some(seek))
            };
            if pb.is_null() {
                let mut buffer = buffer;
                sys::av_freep(&mut buffer as *mut *mut u8 as *mut c_void);
                drop(Box::from_raw(reader));
                return Err(CoreError::Ffmpeg {
                    context: "avio_alloc_context".into(),
                    message: crate::i18n::t("out_of_memory").into(),
                });
            }
            Ok(FdInput { pb, reader })
        }
    }

    pub fn as_ptr(&self) -> *mut sys::AVIOContext {
        self.pb
    }
}

impl Drop for FdInput {
    fn drop(&mut self) {
        // SAFETY: le contexte de format qui utilisait `pb` est déjà fermé
        // (`Demuxer::drop`) ; il ne libère jamais une entrée fournie par
        // l'appelant.
        unsafe {
            sys::av_freep(&mut (*self.pb).buffer as *mut *mut u8 as *mut c_void);
            sys::avio_context_free(&mut self.pb);
            drop(Box::from_raw(self.reader));
        }
    }
}
