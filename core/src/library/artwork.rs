//! Pochettes : extraction (intégrée ou image du dossier), cache à deux
//! niveaux (LRU en mémoire + miniatures JPEG sur disque) et palette de
//! couleurs dominantes pour l'arrière-plan dynamique.

use std::collections::HashSet;
use std::io::Cursor;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageReader};
use lru::LruCache;
use parking_lot::Mutex;

use super::metadata::embedded_picture;
use super::models::{ArtPalette, ArtSize};
use crate::error::{CoreError, Result};

const FOLDER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart", "albumartlarge", "thumb"];
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "gif"];

/// Pochette prête à l'emploi : les deux tailles en JPEG et la palette.
struct Rendered {
    large: Vec<u8>,
    small: Vec<u8>,
    palette: ArtPalette,
}

/// Côté maximal et mémoire maximale d'une image décodée : au-delà, un petit
/// fichier démesuré (20 000 × 20 000) prendrait des centaines de Mo.
const MAX_SIDE: u32 = 8192;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

/// Décode une image, quel que soit son format, dans ces limites.
fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    r.limits(limits);
    Ok(r.decode()?)
}

/// Réduit une image pour qu'elle tienne dans `size`, sans jamais l'agrandir.
fn fit(img: &DynamicImage, size: ArtSize, filter: FilterType) -> Option<DynamicImage> {
    let px = size.pixels();
    let (w, h) = img.dimensions();
    (w > px || h > px).then(|| img.resize(px, px, filter))
}

/// Réduit une image aux deux tailles affichées et en tire la palette. Seule
/// la grande taille part de l'image d'origine (souvent 3000 × 3000) ; la
/// miniature et la palette partent du résultat, à une fraction du coût.
fn render(img: &DynamicImage) -> Result<Rendered> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(CoreError::Image("0 × 0".into()));
    }
    let reduced = fit(img, ArtSize::Grande, FilterType::Triangle);
    let large = reduced.as_ref().unwrap_or(img);
    let thumb = fit(large, ArtSize::Miniature, FilterType::Lanczos3);
    let small = thumb.as_ref().unwrap_or(large);
    Ok(Rendered {
        large: encode_jpeg(large, 90)?,
        small: encode_jpeg(small, 85)?,
        palette: compute_palette(small),
    })
}

/// Pochette d'un fichier ouvert hors bibliothèque : gardée en mémoire
/// seulement, le temps que ce fichier est dans la file.
pub struct ExternalArt {
    source: Vec<u8>,
    rendered: OnceLock<Option<Rendered>>,
}

impl ExternalArt {
    /// `embedded` : image intégrée au fichier, sinon celle de son dossier.
    pub fn new(path: &str, embedded: Option<Vec<u8>>) -> Self {
        let folder = || std::fs::read(folder_image(Path::new(path).parent()?)?).ok();
        ExternalArt {
            source: embedded.or_else(folder).unwrap_or_default(),
            rendered: OnceLock::new(),
        }
    }

    fn rendered(&self) -> Option<&Rendered> {
        self.rendered
            .get_or_init(|| {
                let img = decode(&self.source).ok()?;
                render(&img).ok()
            })
            .as_ref()
    }

    pub fn get(&self, size: ArtSize) -> Option<Vec<u8>> {
        self.rendered().map(|r| match size {
            ArtSize::Grande => r.large.clone(),
            ArtSize::Miniature => r.small.clone(),
        })
    }

    pub fn palette(&self) -> Option<ArtPalette> {
        self.rendered().map(|r| r.palette.clone())
    }
}

pub struct ArtworkCache {
    dir: PathBuf,
    mem: Mutex<LruCache<(String, ArtSize), Arc<Vec<u8>>>>,
    palettes: Mutex<LruCache<String, Option<ArtPalette>>>,
    /// Verrou d'extraction : évite de décoder deux fois la même image.
    extracting: Mutex<()>,
}

/// Fichier pouvant servir d'image de dossier.
pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .map(|e| IMAGE_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Image de dossier (cover.jpg, folder.jpg, front.png…), insensible à la casse.
pub fn folder_image(dir: &Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<(usize, PathBuf)> = Vec::new();
    let mut any_image: Option<PathBuf> = None;
    for e in rd.flatten() {
        let p = e.path();
        if !is_image_path(&p) {
            continue;
        }
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if let Some(rank) = FOLDER_NAMES.iter().position(|n| *n == stem) {
            candidates.push((rank, p));
        } else if stem.starts_with("albumart") || stem.starts_with("cover") || stem.starts_with("front") {
            candidates.push((FOLDER_NAMES.len(), p));
        } else if any_image.is_none() {
            any_image = Some(p);
        }
    }
    candidates.sort_by_key(|(r, _)| *r);
    candidates.into_iter().next().map(|(_, p)| p).or(any_image)
}

fn encode_jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    img.to_rgb8().write_with_encoder(enc)?;
    Ok(out)
}

fn argb(r: f32, g: f32, b: f32) -> u32 {
    0xFF00_0000 | ((r.clamp(0.0, 255.0) as u32) << 16) | ((g.clamp(0.0, 255.0) as u32) << 8) | (b.clamp(0.0, 255.0) as u32)
}

fn luminance(c: [f32; 3]) -> f32 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0
}

fn saturation(c: [f32; 3]) -> f32 {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    if max <= 0.0 {
        0.0
    } else {
        (max - min) / max
    }
}

/// Palette par k-moyennes sur une version réduite de l'image.
pub fn compute_palette(img: &DynamicImage) -> ArtPalette {
    let small = img.resize_exact(48, 48, FilterType::Triangle).to_rgb8();
    let px: Vec<[f32; 3]> = small.pixels().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let k = 6;
    // Initialisation déterministe répartie sur la luminance.
    let mut sorted = px.clone();
    sorted.sort_by(|a, b| luminance(*a).partial_cmp(&luminance(*b)).unwrap_or(std::cmp::Ordering::Equal));
    let mut centers: Vec<[f32; 3]> = (0..k).map(|i| sorted[(i * (sorted.len() - 1)) / (k - 1)]).collect();
    let mut counts = vec![0usize; k];
    for _ in 0..10 {
        let mut sums = vec![[0f32; 3]; k];
        counts = vec![0usize; k];
        for p in &px {
            let mut best = 0;
            let mut bd = f32::MAX;
            for (i, c) in centers.iter().enumerate() {
                let d = (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2);
                if d < bd {
                    bd = d;
                    best = i;
                }
            }
            counts[best] += 1;
            for j in 0..3 {
                sums[best][j] += p[j];
            }
        }
        for i in 0..k {
            if counts[i] > 0 {
                for j in 0..3 {
                    centers[i][j] = sums[i][j] / counts[i] as f32;
                }
            }
        }
    }
    let total = px.len().max(1) as f32;
    let clusters: Vec<([f32; 3], f32)> = centers
        .iter()
        .zip(counts.iter())
        .filter(|(_, n)| **n > 0)
        .map(|(c, n)| (*c, *n as f32 / total))
        .collect();
    let pick = |score: &dyn Fn(&([f32; 3], f32)) -> f32| {
        clusters
            .iter()
            .max_by(|a, b| score(a).partial_cmp(&score(b)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|c| c.0)
            .unwrap_or([40.0, 40.0, 48.0])
    };
    let dominant = pick(&|c| c.1);
    let vibrant = pick(&|c| saturation(c.0) * (1.0 - (luminance(c.0) - 0.55).abs()) * (0.2 + c.1));
    let muted = pick(&|c| (1.0 - saturation(c.0)) * (1.0 - (luminance(c.0) - 0.45).abs()) * (0.2 + c.1));
    let dark = pick(&|c| (1.0 - luminance(c.0)) * (0.3 + c.1));
    let light = pick(&|c| luminance(c.0) * (0.3 + c.1));
    let rgb = |c: [f32; 3]| argb(c[0], c[1], c[2]);
    ArtPalette {
        dominant: rgb(dominant),
        vibrant: rgb(vibrant),
        muted: rgb(muted),
        dark: rgb(dark),
        light: rgb(light),
        is_dark: luminance(dominant) < 0.5,
    }
}

impl ArtworkCache {
    pub fn new(dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(ArtworkCache {
            dir,
            mem: Mutex::new(LruCache::new(NonZeroUsize::new(400).expect("non nul"))),
            palettes: Mutex::new(LruCache::new(NonZeroUsize::new(200).expect("non nul"))),
            extracting: Mutex::new(()),
        })
    }

    fn file(&self, key: &str, size: ArtSize) -> PathBuf {
        self.dir.join(format!("{key}_{}.jpg", size.suffix()))
    }

    fn none_marker(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.aucune"))
    }

    fn palette_file(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.palette"))
    }

    /// Image source d'un morceau : intégrée, sinon image du dossier.
    fn load_source(track_path: &str) -> Option<DynamicImage> {
        let p = Path::new(track_path);
        if let Some(bytes) = embedded_picture(p) {
            if let Ok(img) = decode(&bytes) {
                return Some(img);
            }
        }
        decode(&std::fs::read(folder_image(p.parent()?)?).ok()?).ok()
    }

    /// Les deux tailles et la palette sont-elles sur disque ? Android peut
    /// purger une partie seulement du cache.
    fn complete(&self, key: &str) -> bool {
        self.file(key, ArtSize::Miniature).exists()
            && self.file(key, ArtSize::Grande).exists()
            && self.palette_file(key).exists()
    }

    /// Génère les miniatures et la palette sur disque.
    fn generate(&self, key: &str, track_path: &str) -> Result<bool> {
        let _g = self.extracting.lock();
        if self.complete(key) {
            return Ok(true);
        }
        let Some(img) = Self::load_source(track_path) else {
            std::fs::write(self.none_marker(key), b"")?;
            return Ok(false);
        };
        let r = render(&img)?;
        for (size, bytes) in [(ArtSize::Grande, &r.large), (ArtSize::Miniature, &r.small)] {
            let tmp = self.dir.join(format!("{key}_{}.tmp", size.suffix()));
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, self.file(key, size))?;
        }
        let pal = r.palette;
        let text = format!(
            "{} {} {} {} {} {}",
            pal.dominant, pal.vibrant, pal.muted, pal.dark, pal.light, pal.is_dark as u8
        );
        std::fs::write(self.palette_file(key), text)?;
        Ok(true)
    }

    /// Octets JPEG de la pochette (`None` si aucune image n'existe).
    pub fn get(&self, key: &str, track_path: &str, size: ArtSize) -> Option<Arc<Vec<u8>>> {
        if key.is_empty() {
            return None;
        }
        let k = (key.to_string(), size);
        if let Some(v) = self.mem.lock().get(&k) {
            return Some(v.clone());
        }
        let f = self.file(key, size);
        if !f.exists() && !self.ensure(key, track_path) {
            return None;
        }
        let bytes = Arc::new(std::fs::read(&f).ok()?);
        self.mem.lock().put(k, bytes.clone());
        Some(bytes)
    }

    /// Génère ce qui manque sur disque ; `false` si le morceau n'a pas de
    /// pochette utilisable.
    fn ensure(&self, key: &str, track_path: &str) -> bool {
        if self.none_marker(key).exists() {
            return false;
        }
        self.generate(key, track_path).unwrap_or_else(|e| {
            log::warn!("pochette illisible pour {track_path} : {e}");
            let _ = std::fs::write(self.none_marker(key), b"");
            false
        })
    }

    pub fn palette(&self, key: &str, track_path: &str) -> Option<ArtPalette> {
        if let Some(p) = self.palettes.lock().get(key) {
            return p.clone();
        }
        if key.is_empty() || (!self.palette_file(key).exists() && !self.ensure(key, track_path)) {
            return None;
        }
        let text = std::fs::read_to_string(self.palette_file(key)).ok()?;
        let v: Vec<u32> = text.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let pal = (v.len() == 6).then(|| ArtPalette {
            dominant: v[0],
            vibrant: v[1],
            muted: v[2],
            dark: v[3],
            light: v[4],
            is_dark: v[5] != 0,
        });
        self.palettes.lock().put(key.to_string(), pal.clone());
        pal
    }

    /// Date de génération de la pochette (ms), si elle est en cache.
    pub fn generated_ms(&self, key: &str) -> Option<i64> {
        let t = std::fs::metadata(self.file(key, ArtSize::Miniature)).ok()?.modified().ok()?;
        Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64)
    }

    /// Après une analyse : oublie les pochettes `keys`, dont les fichiers ont
    /// changé, et tous les marqueurs « pas de pochette » (image ajoutée, ou
    /// accès aux images accordé depuis). Elles seront relues à l'affichage.
    pub fn refresh(&self, keys: &HashSet<String>) {
        // Aucune génération en cours à partir des anciens fichiers.
        let _g = self.extracting.lock();
        for key in keys {
            for s in [ArtSize::Miniature, ArtSize::Grande] {
                let _ = std::fs::remove_file(self.file(key, s));
                self.mem.lock().pop(&(key.clone(), s));
            }
            let _ = std::fs::remove_file(self.palette_file(key));
            self.palettes.lock().pop(key);
        }
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                if e.path().extension().map(|x| x == "aucune").unwrap_or(false) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// Vide entièrement le cache disque.
    pub fn clear(&self) -> Result<()> {
        self.mem.lock().clear();
        self.palettes.lock().clear();
        for e in std::fs::read_dir(&self.dir)?.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        Ok(())
    }

    /// Taille du cache disque en octets.
    pub fn disk_usage(&self) -> u64 {
        std::fs::read_dir(&self.dir)
            .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
            .unwrap_or(0)
    }
}
