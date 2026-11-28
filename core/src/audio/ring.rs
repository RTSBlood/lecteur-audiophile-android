//! Tampon circulaire d'octets à un producteur et un consommateur, sans verrou.
//!
//! Le producteur est le thread du moteur ; le consommateur est le rappel temps
//! réel de la sortie audio (qui ne doit jamais bloquer). Les positions sont des
//! compteurs monotones de 64 bits, ce qui sert aussi de chronologie pour
//! savoir quel morceau est réellement audible (lecture sans blanc).
//!
//! Les lectures et écritures portent toujours sur des trames entières : une
//! trame partielle décalerait les canaux (5.1, 7.1… dont la taille de trame
//! ne divise pas la capacité, puissance de deux).

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct ByteRing {
    buf: Box<[UnsafeCell<u8>]>,
    mask: u64,
    frame: usize,
    write_pos: AtomicU64,
    read_pos: AtomicU64,
    /// Position (octets) jusqu'à laquelle le consommateur doit tout jeter.
    discard_to: AtomicU64,
}

// SAFETY: un seul producteur écrit dans la zone libre et un seul consommateur
// lit la zone occupée ; les positions atomiques (Acquire/Release) garantissent
// que ces zones ne se chevauchent jamais.
unsafe impl Sync for ByteRing {}
unsafe impl Send for ByteRing {}

impl ByteRing {
    /// Crée un tampon d'au moins `min_capacity` octets (arrondi à une
    /// puissance de deux) pour des trames de `frame` octets.
    pub fn new(min_capacity: usize, frame: usize) -> Self {
        let frame = frame.max(1);
        let cap = min_capacity.max(4096).max(frame * 64).next_power_of_two();
        let buf: Vec<UnsafeCell<u8>> = (0..cap).map(|_| UnsafeCell::new(0)).collect();
        ByteRing {
            buf: buf.into_boxed_slice(),
            mask: cap as u64 - 1,
            frame,
            write_pos: AtomicU64::new(0),
            read_pos: AtomicU64::new(0),
            discard_to: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    pub fn frame_bytes(&self) -> usize {
        self.frame
    }

    fn base(&self) -> *mut u8 {
        // `UnsafeCell<u8>` a la même disposition mémoire que `u8`.
        self.buf.as_ptr() as *mut u8
    }

    pub fn available_read(&self) -> usize {
        let w = self.write_pos.load(Ordering::Acquire);
        let r = self.read_pos.load(Ordering::Acquire).max(self.discard_to.load(Ordering::Acquire).min(w));
        (w - r) as usize
    }

    pub fn available_write(&self) -> usize {
        let w = self.write_pos.load(Ordering::Acquire);
        let r = self.read_pos.load(Ordering::Acquire);
        let free = self.capacity() - (w - r) as usize;
        free / self.frame * self.frame
    }

    pub fn write_pos(&self) -> u64 {
        self.write_pos.load(Ordering::Acquire)
    }

    pub fn read_pos(&self) -> u64 {
        self.read_pos.load(Ordering::Acquire)
    }

    /// Côté producteur uniquement. N'écrit que des trames entières ; renvoie
    /// le nombre d'octets écrits.
    pub fn write(&self, data: &[u8]) -> usize {
        let r = self.read_pos.load(Ordering::Acquire);
        let w = self.write_pos.load(Ordering::Relaxed);
        let free = self.capacity() - (w - r) as usize;
        let n = data.len().min(free) / self.frame * self.frame;
        if n == 0 {
            return 0;
        }
        let start = (w & self.mask) as usize;
        let first = n.min(self.capacity() - start);
        // SAFETY: la zone [w, w+n) est libre (n ≤ free) et appartient au
        // producteur jusqu'à la publication de write_pos.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), self.base().add(start), first);
            if n > first {
                std::ptr::copy_nonoverlapping(data.as_ptr().add(first), self.base(), n - first);
            }
        }
        self.write_pos.store(w + n as u64, Ordering::Release);
        n
    }

    /// Côté consommateur uniquement. Applique d'abord une éventuelle demande
    /// d'abandon, puis lit des trames entières ; renvoie le nombre d'octets lus.
    pub fn read(&self, out: &mut [u8]) -> usize {
        let w = self.write_pos.load(Ordering::Acquire);
        let mut r = self.read_pos.load(Ordering::Relaxed);
        let d = self.discard_to.load(Ordering::Acquire).min(w);
        if d > r {
            r = d;
            self.read_pos.store(r, Ordering::Release);
        }
        let avail = (w - r) as usize;
        let n = out.len().min(avail) / self.frame * self.frame;
        if n == 0 {
            return 0;
        }
        let start = (r & self.mask) as usize;
        let first = n.min(self.capacity() - start);
        // SAFETY: la zone [r, r+n) a été publiée par le producteur.
        unsafe {
            std::ptr::copy_nonoverlapping(self.base().add(start), out.as_mut_ptr(), first);
            if n > first {
                std::ptr::copy_nonoverlapping(self.base(), out.as_mut_ptr().add(first), n - first);
            }
        }
        self.read_pos.store(r + n as u64, Ordering::Release);
        n
    }

    /// Côté consommateur : applique une éventuelle demande d'abandon et
    /// renvoie la position de lecture (octets) qui en résulte.
    pub fn apply_discard(&self) -> u64 {
        let w = self.write_pos.load(Ordering::Acquire);
        let r = self.read_pos.load(Ordering::Relaxed);
        let d = self.discard_to.load(Ordering::Acquire).min(w);
        if d > r {
            self.read_pos.store(d, Ordering::Release);
            d
        } else {
            r
        }
    }

    /// Demande au consommateur (éventuellement en cours d'exécution) de jeter
    /// tout ce qui a été écrit jusqu'ici. Côté producteur.
    pub fn request_discard(&self) {
        let w = self.write_pos.load(Ordering::Acquire);
        self.discard_to.store(w, Ordering::Release);
    }

    /// Vide le tampon immédiatement. À n'appeler que lorsque le consommateur
    /// est arrêté (flux en pause ou fermé), comme `ao_reset` dans mpv.
    pub fn clear(&self) {
        let w = self.write_pos.load(Ordering::Acquire);
        self.discard_to.store(w, Ordering::Release);
        self.read_pos.store(w, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraparound() {
        let r = ByteRing::new(4096, 1);
        let data: Vec<u8> = (0..3000u32).map(|i| i as u8).collect();
        assert_eq!(r.write(&data), 3000);
        let mut out = vec![0u8; 2000];
        assert_eq!(r.read(&mut out), 2000);
        assert_eq!(&out[..], &data[..2000]);
        assert_eq!(r.write(&data), 3000);
        let mut rest = vec![0u8; 4000];
        assert_eq!(r.read(&mut rest), 4000);
        assert_eq!(&rest[..1000], &data[2000..]);
        assert_eq!(&rest[1000..], &data[..3000]);
        assert_eq!(r.available_read(), 0);
    }

    #[test]
    fn trames_entieres_uniquement() {
        // 5.1 en flottant : 24 octets par trame, capacité 4096 (non multiple).
        let r = ByteRing::new(4096, 24);
        let data = vec![7u8; 24 * 1000];
        let n = r.write(&data);
        assert_eq!(n % 24, 0);
        assert!(n <= r.capacity());
        let mut out = vec![0u8; 50];
        assert_eq!(r.read(&mut out), 48);
        // Toujours des trames entières après l'enroulement.
        let n2 = r.write(&data);
        assert_eq!(n2 % 24, 0);
        let mut big = vec![0u8; 100_000];
        let got = r.read(&mut big);
        assert_eq!(got % 24, 0);
        assert_eq!(got, n - 48 + n2);
    }

    #[test]
    fn abandon_demande() {
        let r = ByteRing::new(4096, 4);
        r.write(&[1u8; 400]);
        r.request_discard();
        assert_eq!(r.available_read(), 0);
        r.write(&[2u8; 8]);
        let mut out = [0u8; 16];
        assert_eq!(r.read(&mut out), 8);
        assert_eq!(&out[..8], &[2u8; 8]);
        assert_eq!(r.read_pos(), 408);
    }
}
