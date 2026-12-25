//! Essais de la bibliothèque sur de vrais fichiers, fabriqués dans un dossier
//! temporaire : analyse, morceaux absents ou déplacés, feuilles CUE, pochettes.
//!
//! Exécutés sur l'ordinateur par la crate `essais`. Sa doublure de `Demuxer`
//! accepte les `.opus` et `.mp3` et refuse le reste : elle tient lieu de
//! secours FFmpeg.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::error::Result as CoreResult;

struct Env {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    lib: Library,
}

impl Env {
    fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        std::fs::create_dir_all(dir.join("musique")).unwrap();
        let lib = Library::open(&dir.join("data"), &dir.join("cache")).unwrap();
        Env { _tmp: tmp, dir, lib }
    }

    /// Fichier (ou dossier) de la racine « musique ».
    fn m(&self, name: &str) -> PathBuf {
        self.dir.join("musique").join(name)
    }

    fn scan_roots(&self, roots: &[PathBuf], full: bool) -> CoreResult<ScanSummary> {
        let roots: Vec<String> = roots.iter().map(|r| r.to_string_lossy().into_owned()).collect();
        self.run(&roots, full, &AtomicBool::new(false), false).summary
    }

    fn run(&self, roots: &[String], full: bool, cancel: &AtomicBool, quiet: bool) -> ScanOutcome {
        let unhidden = self.lib.unhidden_roots().unwrap();
        let req = scanner::Request {
            roots,
            unhidden: &unhidden,
            full,
            cancel,
            progress: &|_, _, _| {},
            saved: &|| {},
        };
        self.lib.scan(&req, quiet)
    }

    fn root(&self) -> String {
        self.dir.join("musique").to_string_lossy().into_owned()
    }

    /// Analyse, et morceaux dont le fichier a changé de place.
    fn moved(&self) -> Vec<(i64, i64)> {
        self.run(&[self.root()], false, &AtomicBool::new(false), false).moved
    }

    fn scan(&self) -> ScanSummary {
        self.scan_roots(&[self.dir.join("musique")], false).unwrap()
    }

    fn titles(&self) -> Vec<String> {
        self.lib.all_tracks(TrackSort::Titre).unwrap().into_iter().map(|t| t.title).collect()
    }

    fn find(&self, title: &str) -> TrackInfo {
        let v = self.lib.all_tracks(TrackSort::Titre).unwrap();
        v.into_iter().find(|t| t.title == title).unwrap_or_else(|| panic!("{title} introuvable"))
    }

    /// Favori, deux écoutes et une playlist pour chaque titre donné.
    fn cherish(&self, titles: &[&str]) -> i64 {
        let list = self.lib.create_playlist("Ma liste").unwrap();
        for t in titles {
            let id = self.find(t).id;
            self.lib.set_favorite(id, true).unwrap();
            self.lib.record_play(id).unwrap();
            self.lib.record_play(id).unwrap();
            self.lib.add_to_playlist(list, &[id]).unwrap();
        }
        list
    }

    fn list(&self, id: i64) -> Vec<String> {
        self.lib.playlist_tracks(id).unwrap().into_iter().map(|t| t.title).collect()
    }

    fn cherished(&self) -> Vec<(String, u32)> {
        let v = self.lib.favorites().unwrap();
        v.into_iter().map(|t| (t.title, t.play_count)).collect()
    }
}

/// FLAC valide pour lofty : en-têtes, étiquettes, pochette, sans audio.
fn flac(path: &Path, tags: &[(&str, &str)], picture: Option<&[u8]>, secs: u64) {
    let mut out = b"fLaC".to_vec();
    let mut block = |last: bool, kind: u8, data: &[u8]| {
        out.push(if last { 0x80 | kind } else { kind });
        out.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(data);
    };
    let mut info = vec![0x10, 0, 0x10, 0, 0, 0, 14, 0, 16, 0];
    info.extend_from_slice(&((44_100u64 << 44) | (1 << 41) | (15 << 36) | (44_100 * secs)).to_be_bytes());
    info.extend_from_slice(&[0; 16]);
    block(false, 0, &info);
    if let Some(p) = picture {
        let mut b = 3u32.to_be_bytes().to_vec();
        b.extend_from_slice(&10u32.to_be_bytes());
        b.extend_from_slice(b"image/jpeg");
        b.extend_from_slice(&[0; 20]);
        b.extend_from_slice(&(p.len() as u32).to_be_bytes());
        b.extend_from_slice(p);
        block(false, 6, &b);
    }
    let mut vc = 0u32.to_le_bytes().to_vec();
    vc.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for (k, v) in tags {
        let e = format!("{k}={v}");
        vc.extend_from_slice(&(e.len() as u32).to_le_bytes());
        vc.extend_from_slice(e.as_bytes());
    }
    block(true, 4, &vc);
    out.extend_from_slice(&[0xFF, 0xF8, 0xC9, 0x18, 0, 0xC2]);
    out.extend_from_slice(&[0; 600]);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

/// Morceau étiqueté ; la durée distingue les fichiers entre eux.
fn song(path: &Path, title: &str, secs: u64) {
    flac(path, &[("TITLE", title), ("ARTIST", "A"), ("ALBUM", "B")], None, secs);
}

fn jpeg(px: u32, shade: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(px, px, image::Rgb([shade, 40, 90]));
    let mut out = Vec::new();
    img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new(&mut out)).unwrap();
    out
}

/// Opus de 12 canaux (famille 255, RFC 7845) : fichier valide.
fn opus_12_channels() -> Vec<u8> {
    let page = |seq: u32, flags: u8, granule: u64, body: &[u8]| {
        let mut p = b"OggS\0".to_vec();
        p.push(flags);
        p.extend_from_slice(&granule.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(&[0; 4]);
        p.push((body.len() / 255 + 1) as u8);
        p.extend(std::iter::repeat(255u8).take(body.len() / 255));
        p.push((body.len() % 255) as u8);
        p.extend_from_slice(body);
        p
    };
    let mut head = b"OpusHead\x01\x0c\x38\x01\x80\xbb\0\0\0\0\xff\x0c\0".to_vec();
    head.extend(0..12u8);
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&[0; 8]);
    [page(0, 2, 0, &head), page(1, 0, 0, &tags), page(2, 4, 480_000, &[0xFC; 300])].concat()
}

/// MP3 dont la date (TDAT) est coupée au milieu d'un caractère.
fn mp3_broken_date() -> Vec<u8> {
    let mut frames = Vec::new();
    for (id, text) in [("TIT2", &b"\0x"[..]), ("TYER", b"\x001999"), ("TDAT", b"\x000\xb71")] {
        frames.extend_from_slice(id.as_bytes());
        frames.extend_from_slice(&(text.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(text);
    }
    let mut out = b"ID3\x03\0\0\0\0\0".to_vec();
    out.push(frames.len() as u8);
    out.extend(frames);
    for _ in 0..20 {
        out.extend_from_slice(&[0xFF, 0xFB, 0x90, 0]);
        out.extend_from_slice(&[0; 413]);
    }
    out
}

// ---------------------------------------------------------------- absents et déplacés

#[test]
fn carte_retiree_ne_change_rien() {
    let e = Env::new();
    for i in 1..=5 {
        song(&e.m(&format!("{i}.flac")), &format!("T{i}"), 60 + i);
    }
    assert_eq!(e.scan().added, 5);
    let list = e.cherish(&["T1", "T2", "T3"]);
    let root = e.dir.join("musique");
    let away = e.dir.join("retiree");
    std::fs::rename(&root, &away).unwrap();
    // Dossier inexistant, puis point de montage vide : même protection.
    for mounted in [false, true] {
        if mounted {
            std::fs::create_dir(&root).unwrap();
        }
        let r = e.scan_roots(&[root.clone()], mounted).unwrap();
        assert_eq!((r.removed, r.total), (0, 5));
        assert_eq!(r.unavailable, vec![root.to_string_lossy().into_owned()]);
        assert_eq!(e.list(list), vec!["T1", "T2", "T3"]);
    }
    std::fs::remove_dir(&root).unwrap();
    std::fs::rename(&away, &root).unwrap();
    let r = e.scan();
    assert_eq!((r.added, r.updated, r.removed, r.unavailable.len()), (0, 0, 0, 0));
    assert_eq!(e.cherished().len(), 3);
}

#[test]
fn dossier_retire_puis_ajoute_de_nouveau() {
    let e = Env::new();
    song(&e.m("a.flac"), "Interne", 60);
    song(&e.dir.join("carte/b.flac"), "Carte 1", 61);
    song(&e.dir.join("carte/c.flac"), "Carte 2", 62);
    let (interne, carte) = (e.dir.join("musique"), e.dir.join("carte"));
    e.scan_roots(&[interne.clone(), carte.clone()], false).unwrap();
    let list = e.cherish(&["Interne", "Carte 1", "Carte 2"]);
    let added = e.find("Carte 1").date_added;

    let r = e.scan();
    assert_eq!((r.removed, r.total), (2, 1));
    // Masqués partout.
    assert_eq!(e.titles(), vec!["Interne"]);
    assert_eq!(e.list(list), vec!["Interne"]);
    assert_eq!(e.cherished().len(), 1);
    assert_eq!(e.lib.favorite_ids().unwrap().len(), 1);
    assert_eq!(e.lib.stats().unwrap().tracks, 1);
    assert_eq!(e.lib.playlists().unwrap()[0].track_count, 1);
    assert_eq!(e.lib.recently_played(10).unwrap().len(), 1);
    assert_eq!(e.lib.recently_added(10).unwrap().len(), 1);
    assert_eq!(e.lib.smart_playlist(SmartPlaylist::PlusEcoutes).unwrap().len(), 1);
    assert_eq!(e.lib.artists().unwrap()[0].track_count, 1);
    assert_eq!(e.lib.genres().unwrap()[0].track_count, 1);
    assert_eq!(e.lib.albums(AlbumSort::Titre).unwrap()[0].track_count, 1);
    assert!(e.lib.search("Carte", 10).unwrap().tracks.is_empty());
    assert!(e.lib.folder_tracks_recursive(&carte.to_string_lossy()).unwrap().is_empty());

    let r = e.scan_roots(&[interne, carte], false).unwrap();
    assert_eq!((r.added, r.updated, r.total), (2, 0, 3));
    assert_eq!(e.list(list), vec!["Interne", "Carte 1", "Carte 2"]);
    assert_eq!(e.cherished().iter().map(|(_, n)| *n).collect::<Vec<_>>(), vec![2, 2, 2]);
    assert_eq!(e.find("Carte 1").date_added, added);
}

#[test]
fn playlist_modifiee_pendant_une_absence() {
    let e = Env::new();
    for (i, t) in ["A", "B", "C", "D"].iter().enumerate() {
        song(&e.m(&format!("{t}.flac")), t, 60 + i as u64);
    }
    e.scan();
    let list = e.cherish(&["A", "B", "C", "D"]);
    let away = e.dir.join("B.flac");
    std::fs::rename(e.m("B.flac"), &away).unwrap();
    assert_eq!(e.scan().removed, 1);
    assert_eq!(e.list(list), vec!["A", "C", "D"]);
    // Les rangs viennent de la liste affichée, sans B.
    e.lib.move_in_playlist(list, 2, 0).unwrap();
    assert_eq!(e.list(list), vec!["D", "A", "C"]);
    e.lib.move_in_playlist(list, 0, 2).unwrap();
    assert_eq!(e.list(list), vec!["A", "C", "D"]);
    // Double appui : le second ne retire pas le morceau suivant.
    let c = e.find("C").id;
    e.lib.remove_from_playlist(list, 1, c).unwrap();
    e.lib.remove_from_playlist(list, 1, c).unwrap();
    assert_eq!(e.list(list), vec!["A", "D"]);
    std::fs::rename(&away, e.m("B.flac")).unwrap();
    assert_eq!(e.scan().added, 1);
    let mut back = e.list(list);
    back.sort();
    assert_eq!(back, vec!["A", "B", "D"]);
}

#[test]
fn fichiers_deplaces_ou_renommes() {
    let e = Env::new();
    song(&e.m("un.flac"), "Un", 60);
    song(&e.m("deux.flac"), "Deux", 61);
    // Sans étiquettes : le titre vient du nom du fichier.
    flac(&e.m("sans.flac"), &[], None, 62);
    e.scan();
    let list = e.cherish(&["Un", "Deux", "sans"]);
    let id = e.find("Un").id;
    std::fs::create_dir_all(e.m("Album")).unwrap();
    std::fs::rename(e.m("un.flac"), e.m("Album/01.flac")).unwrap();
    std::fs::rename(e.m("sans.flac"), e.m("Album/nouveau nom.flac")).unwrap();
    let r = e.scan();
    assert_eq!((r.added, r.updated, r.removed, r.total), (0, 2, 0, 3));
    // Même identifiant : la file enregistrée retrouve aussi le morceau.
    assert_eq!(e.find("Un").id, id);
    assert!(e.find("Un").path.ends_with("01.flac"));
    assert_eq!(e.list(list), vec!["Un", "Deux", "nouveau nom"]);
    assert_eq!(e.cherished().len(), 3);
}

#[test]
fn morceaux_differents_jamais_confondus() {
    let e = Env::new();
    song(&e.m("a.flac"), "Un", 60);
    e.scan();
    e.cherish(&["Un"]);
    std::fs::remove_file(e.m("a.flac")).unwrap();
    // Même taille et même durée, autre titre.
    song(&e.m("b.flac"), "Ux", 60);
    let r = e.scan();
    assert_eq!((r.added, r.removed), (1, 1));
    assert_eq!(e.titles(), vec!["Ux"]);
    assert!(e.cherished().is_empty());
}

#[test]
fn musique_copiee_avant_le_retrait_du_dossier() {
    // Tout déplacer d'un dossier racine à un autre : l'ancien, vide, est
    // protégé ; favoris et playlists suivent quand il est retiré des réglages.
    let e = Env::new();
    let (old, new) = (e.dir.join("carte"), e.dir.join("musique"));
    song(&old.join("a.flac"), "Un", 60);
    song(&old.join("b.flac"), "Deux", 61);
    e.scan_roots(&[old.clone()], false).unwrap();
    let list = e.cherish(&["Un", "Deux"]);
    for f in ["a.flac", "b.flac"] {
        std::fs::rename(old.join(f), new.join(f)).unwrap();
    }
    let r = e.scan_roots(&[old.clone(), new.clone()], false).unwrap();
    assert_eq!((r.added, r.removed, r.unavailable.len()), (2, 0, 1));
    let r = e.scan_roots(&[new], false).unwrap();
    assert_eq!((r.removed, r.total), (2, 2));
    assert_eq!(e.list(list), vec!["Un", "Deux"]);
    assert_eq!(e.cherished().iter().map(|(_, n)| *n).collect::<Vec<_>>(), vec![2, 2]);
}

#[test]
fn analyse_interrompue_ne_masque_rien() {
    let e = Env::new();
    song(&e.m("a.flac"), "Un", 60);
    song(&e.m("b.flac"), "Deux", 61);
    e.scan();
    std::fs::remove_file(e.m("a.flac")).unwrap();
    let cancelled = AtomicBool::new(true);
    let r = e.run(&[e.root()], true, &cancelled, false).summary.unwrap();
    assert!(cancelled.load(Ordering::Relaxed));
    assert_eq!((r.removed, r.total), (0, 2));
}

// ---------------------------------------------------------------- fichiers qui font paniquer lofty

#[test]
fn fichiers_illisibles_par_lofty_gardes_par_ffmpeg() {
    let e = Env::new();
    for i in 0..10 {
        song(&e.m(&format!("{i}.flac")), &format!("T{i}"), 60 + i);
    }
    std::fs::write(e.m("atmos.opus"), opus_12_channels()).unwrap();
    std::fs::write(e.m("abime.mp3"), mp3_broken_date()).unwrap();
    let r = e.scan();
    assert_eq!((r.added, r.errors, r.total), (12, 0, 12));
    assert_eq!(e.find("atmos").channels, 12);
    // Pochette et paroles passent par le même lecteur d'étiquettes.
    let t = e.find("x");
    assert!(e.lib.artwork(&t.art_key, ArtSize::Miniature).unwrap().is_none());
    assert!(crate::lyrics::load(Path::new(&t.path), None, "", "", 0).is_none());
}

// ---------------------------------------------------------------- feuilles CUE

const EAC: &str = "PERFORMER \"CUE\"\nTITLE \"Album CUE\"\nFILE \"01.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Un\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Deux\"\n    INDEX 00 03:58:00\nFILE \"02.flac\" WAVE\n    INDEX 01 00:00:00\n  TRACK 03 AUDIO\n    TITLE \"Trois\"\n    INDEX 00 03:57:00\nFILE \"03.flac\" WAVE\n    INDEX 01 00:00:00\n";

#[test]
fn feuille_d_un_album_deja_decoupe_ignoree() {
    let e = Env::new();
    for i in 1..=3u64 {
        let title = format!("Vrai {i}");
        let tags = [("TITLE", &title[..]), ("ARTIST", "A"), ("ALBUM", "B"), ("REPLAYGAIN_TRACK_GAIN", "-7.50 dB")];
        flac(&e.m(&format!("0{i}.flac")), &tags, None, 240 + i);
    }
    std::fs::write(e.m("album.cue"), EAC).unwrap();
    assert_eq!(e.scan().added, 3);
    assert_eq!(e.titles(), vec!["Vrai 1", "Vrai 2", "Vrai 3"]);
    let t = e.find("Vrai 2");
    assert_eq!((t.artist.as_str(), t.album.as_str(), t.duration_ms, t.is_cue), ("A", "B", 242_000, false));
    assert_eq!(e.lib.play_items(&[t.id]).unwrap()[0].replaygain.track_gain, Some(-7.5));
    // Rien n'a changé : rien n'est relu.
    assert_eq!(e.scan().updated, 0);
}

#[test]
fn feuille_seule_source_des_titres() {
    // WAV et autres fichiers sans étiquettes : la feuille les nomme encore.
    let e = Env::new();
    for i in 1..=3u64 {
        flac(&e.m(&format!("0{i}.flac")), &[], None, 240 + i);
    }
    std::fs::write(e.m("album.cue"), EAC).unwrap();
    e.scan();
    let t = e.find("Deux");
    assert_eq!((t.artist.as_str(), t.album.as_str(), t.track_no), ("CUE", "Album CUE", 2));
    assert_eq!((t.duration_ms, t.is_cue), (242_000, false));
}

#[test]
fn morceaux_crees_par_la_version_3_4_0_repris() {
    let e = Env::new();
    for i in 1..=3u64 {
        song(&e.m(&format!("0{i}.flac")), &format!("Vrai {i}"), 240 + i);
    }
    std::fs::write(e.m("album.cue"), EAC).unwrap();
    // La 3.4.0 rangeait la piste 2 dans 01.flac et la piste 3 dans 02.flac,
    // et gardait 03.flac comme fichier à part.
    let list = {
        let c = e.lib.db.write.lock();
        for (id, file, cue, title) in [(11, "01", 1, "Un"), (12, "01", 2, "Deux"), (13, "02", 3, "Trois"), (14, "03", 0, "Vrai 3")] {
            let p = e.m(&format!("{file}.flac"));
            c.execute(
                "INSERT INTO tracks(id, path, cue_index, folder, filename, title, favorite, play_count)
                 VALUES (?1, ?2, ?3, '', '', ?4, ?5, ?1)",
                params![id, p.to_string_lossy(), cue, title, (id != 14) as i64],
            )
            .unwrap();
        }
        drop(c);
        let list = e.lib.create_playlist("L").unwrap();
        e.lib.add_to_playlist(list, &[13, 11, 12]).unwrap();
        list
    };
    let r = e.scan();
    assert_eq!((r.added, r.removed, r.total), (0, 0, 3));
    assert_eq!(e.list(list), vec!["Vrai 3", "Vrai 1", "Vrai 2"]);
    assert_eq!((e.find("Vrai 1").id, e.find("Vrai 2").id, e.find("Vrai 3").id), (11, 12, 14));
    // Vrai 3 existait déjà : les écoutes s'ajoutent (13 + 14).
    assert_eq!(e.cherished(), vec![("Vrai 1".into(), 11), ("Vrai 2".into(), 12), ("Vrai 3".into(), 27)]);
    assert_eq!(e.scan().updated, 0);
}

#[test]
fn album_en_un_seul_fichier_toujours_decoupe() {
    let e = Env::new();
    song(&e.m("a.flac"), "Face A", 600);
    song(&e.m("b.flac"), "Face B", 600);
    let sheet = "TITLE \"Vinyle\"\nFILE \"a.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"P1\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"P2\"\n    INDEX 01 05:00:00\nFILE \"b.flac\" WAVE\n  TRACK 03 AUDIO\n    TITLE \"P3\"\n    INDEX 01 00:00:00\n  TRACK 04 AUDIO\n    TITLE \"P4\"\n    INDEX 01 04:00:00\n";
    std::fs::write(e.m("disque.cue"), sheet).unwrap();
    assert_eq!(e.scan().added, 4);
    assert_eq!(e.titles(), vec!["P1", "P2", "P3", "P4"]);
    assert_eq!(e.find("P3").duration_ms, 240_000);
    // La seconde face n'est plus relue à chaque analyse.
    assert_eq!(e.scan().updated, 0);
}

// ---------------------------------------------------------------- pochettes

#[test]
fn pochette_ajoutee_puis_changee() {
    let e = Env::new();
    song(&e.m("a.flac"), "T", 60);
    e.scan();
    let key = e.find("T").art_key;
    let art = || e.lib.artwork(&key, ArtSize::Grande).unwrap();
    assert!(art().is_none());
    // Image de dossier ajoutée : aucun morceau n'a changé.
    std::fs::write(e.m("cover.jpg"), jpeg(300, 10)).unwrap();
    e.scan();
    let first = art().expect("image ajoutée");
    assert!(e.lib.palette(&key).unwrap().is_some());
    // Rien de neuf : la pochette en cache est gardée.
    std::thread::sleep(std::time::Duration::from_millis(30));
    let generated = e.lib.art.generated_ms(&key);
    e.scan();
    assert_eq!(e.lib.art.generated_ms(&key), generated);
    // Image de dossier remplacée.
    std::fs::write(e.m("cover.jpg"), jpeg(300, 200)).unwrap();
    e.scan();
    let second = art().expect("image remplacée");
    assert_ne!(first, second);
    // Pochette intégrée ajoutée au fichier.
    flac(&e.m("a.flac"), &[("TITLE", "T"), ("ARTIST", "A"), ("ALBUM", "B")], Some(&jpeg(500, 90)), 60);
    assert_eq!(e.scan().updated, 1);
    assert_ne!(art().expect("image intégrée"), second);
}

#[test]
fn cache_de_pochettes_purge_en_partie() {
    let e = Env::new();
    flac(&e.m("a.flac"), &[("TITLE", "T"), ("ALBUM", "B")], Some(&jpeg(1200, 0)), 60);
    e.scan();
    let key = e.find("T").art_key;
    assert!(e.lib.artwork(&key, ArtSize::Grande).unwrap().is_some());
    let cache = e.dir.join("cache/pochettes");
    std::fs::remove_file(cache.join(format!("{key}_l.jpg"))).unwrap();
    std::fs::remove_file(cache.join(format!("{key}.palette"))).unwrap();
    // Après redémarrage : ce qui manque est régénéré.
    let lib = Library::open(&e.dir.join("data"), &e.dir.join("cache")).unwrap();
    assert!(lib.palette(&key).unwrap().is_some());
    assert!(lib.artwork(&key, ArtSize::Grande).unwrap().is_some());
}

// ---------------------------------------------------------------- libellés

#[test]
fn une_seule_ligne_pour_les_inconnus() {
    let e = Env::new();
    flac(&e.m("a.flac"), &[("TITLE", "vide")], None, 60);
    // Libellés écrits tels quels dans les fichiers, dans deux langues.
    let fr = [("TITLE", "fr"), ("ARTIST", "Artiste inconnu"), ("GENRE", "Sans genre")];
    flac(&e.m("b.flac"), &fr, None, 61);
    flac(&e.m("c.flac"), &[("TITLE", "en"), ("ARTIST", "Unknown artist"), ("GENRE", "No genre")], None, 62);
    flac(&e.m("d.flac"), &[("TITLE", "vrai"), ("ARTIST", "Zoé"), ("GENRE", "Jazz")], None, 63);
    e.scan();
    let artists = e.lib.artists().unwrap();
    let genres = e.lib.genres().unwrap();
    assert_eq!(artists.iter().map(|a| a.track_count).sum::<u32>(), 4);
    assert_eq!((artists.len(), genres.len()), (2, 2));
    let unknown = artists.iter().find(|a| a.name != "Zoé").unwrap();
    assert_eq!((unknown.track_count, unknown.album_count), (3, 1));
    // La page ouverte montre exactement ces trois morceaux.
    let shown = |mut v: Vec<TrackInfo>| {
        v.sort_by(|a, b| a.title.cmp(&b.title));
        v.into_iter().map(|t| t.title).collect::<Vec<_>>()
    };
    assert_eq!(shown(e.lib.artist_detail(&unknown.name).unwrap().tracks), vec!["en", "fr", "vide"]);
    assert_eq!(shown(e.lib.artist_detail("Zoé").unwrap().tracks), vec!["vrai"]);
    let blank = genres.iter().find(|g| g.name != "Jazz").unwrap();
    assert_eq!(shown(e.lib.genre_tracks(&blank.name).unwrap()), vec!["en", "fr", "vide"]);
}

#[test]
fn disposition_des_canaux_dans_la_langue_actuelle() {
    let stereo: Vec<&str> = crate::i18n::all("ch_stereo").collect();
    for stored in &stereo {
        assert!(stereo.contains(&labels::layout_label(stored, 2).as_str()));
    }
    assert_eq!(labels::layout_label("Estéreo", 2), labels::layout_label("Stéréo", 2));
    assert_eq!(labels::layout_label("9 canaux", 9), labels::layout_label("9 channels", 9));
    assert_eq!(labels::layout_label("5.1", 6), "5.1");
}

// ---------------------------------------------------------------- fichiers déplacés, stockage plein

#[test]
fn file_en_cours_prevenue_des_deplacements() {
    let e = Env::new();
    song(&e.m("un.flac"), "Un", 60);
    song(&e.m("deux.flac"), "Deux", 61);
    e.scan();
    let id = e.find("Un").id;
    assert!(e.moved().is_empty());
    std::fs::create_dir_all(e.m("Album")).unwrap();
    std::fs::rename(e.m("un.flac"), e.m("Album/un.flac")).unwrap();
    assert_eq!(e.moved(), vec![(id, id)]);
    assert!(e.lib.play_items(&[id]).unwrap()[0].path.contains("Album"));
}

#[test]
fn stockage_plein_ne_bloque_pas_l_analyse() {
    let e = Env::new();
    for i in 0..1200 {
        song(&e.m(&format!("{i}.flac")), &format!("Titre {i}"), 60 + i);
    }
    {
        let c = e.lib.db.write.lock();
        let pages: i64 = c.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
        let _: i64 = c.query_row(&format!("PRAGMA max_page_count = {}", pages + 5), [], |r| r.get(0)).unwrap();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let root = e.dir.join("musique");
    std::thread::spawn(move || {
        let _ = tx.send(e.scan_roots(&[root], false).is_err());
    });
    // L'erreur est rendue, au lieu d'attendre indéfiniment.
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
}

#[test]
fn dossiers_imbriques() {
    let e = Env::new();
    for i in 0..3 {
        song(&e.m(&format!("Rock/{i}.flac")), &format!("T{i}"), 60 + i);
    }
    let roots = [e.dir.join("musique"), e.m("Rock")];
    let r = e.scan_roots(&roots, false).unwrap();
    assert_eq!((r.added, r.total), (3, 3));
    std::fs::remove_file(e.m("Rock/0.flac")).unwrap();
    let r = e.scan_roots(&roots, false).unwrap();
    assert_eq!((r.removed, r.total, r.unavailable.len()), (1, 2, 0));
}

// ---------------------------------------------------------------- recherche, étiquettes

#[test]
fn recherche_dans_toutes_les_ecritures() {
    let e = Env::new();
    let titles = [
        "사랑", "ドラゴン", "がらくた", "Цой жив", "Ёлка", "हिन्दी", "ที่รัก", "Émilie", "Björk", "Đà Nẵng", "日本", "Straße",
        "Ελλάδα", "שלום", "AC/DC", "Sigur Rós", "Łódź", "don't", "P!nk", "R.E.M.",
    ];
    for (i, t) in titles.iter().enumerate() {
        song(&e.m(&format!("{i}.flac")), t, 60 + i as u64);
    }
    e.scan();
    let found = |q: &str| -> Vec<String> { e.lib.search(q, 50).unwrap().tracks.into_iter().map(|t| t.title).collect() };
    for t in titles {
        assert!(found(t).contains(&t.to_string()), "{t}");
    }
    // Sans accents, sans majuscules, début de mot, plusieurs mots.
    for (q, t) in [("emilie", "Émilie"), ("BJOR", "Björk"), ("rós sig", "Sigur Rós"), ("ac dc", "AC/DC")] {
        assert!(found(q).contains(&t.to_string()), "{q}");
    }
    for q in ["\"", "*", "a\"b", "NEAR(", "AND", "title:x", "-", "^", "(", "a* OR b", "\0", "🎵", "   ", "{a b}"] {
        assert!(e.lib.search(q, 50).is_ok(), "{q:?}");
    }
}

fn id3(version: u8, frames: &[(&str, &[u8])]) -> Vec<u8> {
    let syncsafe = |n: usize| [21, 14, 7, 0].map(|s| (n >> s) as u8 & 0x7f);
    let mut body = Vec::new();
    for (id, data) in frames {
        body.extend_from_slice(id.as_bytes());
        let size = if version == 4 { syncsafe(data.len()) } else { (data.len() as u32).to_be_bytes() };
        body.extend_from_slice(&size);
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(data);
    }
    let mut out = b"ID3".to_vec();
    out.extend_from_slice(&[version, 0, 0]);
    out.extend_from_slice(&syncsafe(body.len()));
    out.extend(body);
    for _ in 0..20 {
        out.extend_from_slice(&[0xFF, 0xFB, 0x90, 0]);
        out.extend_from_slice(&[0; 413]);
    }
    out
}

#[test]
fn plusieurs_artistes_et_genres() {
    let e = Env::new();
    let duo = [
        ("TITLE", "Duo"), ("ARTIST", "Daft Punk"), ("ARTIST", "Pharrell"), ("ALBUM", "RAM"), ("GENRE", "House"), ("GENRE", "Disco"),
    ];
    flac(&e.m("1.flac"), &duo, None, 60);
    flac(&e.m("2.flac"), &[("TITLE", "Solo"), ("ARTIST", "Daft Punk"), ("ALBUM", "RAM")], None, 61);
    flac(&e.m("3.flac"), &[("TITLE", "Espace"), ("Album Artist", "Collectif"), ("DATE", "03/05/2019")], None, 62);
    let v24 = id3(4, &[("TIT2", b"\x03Quatre"), ("TPE1", b"\x03Un\0Deux"), ("TDRC", b"\x032013-05-17")]);
    std::fs::write(e.m("4.mp3"), v24).unwrap();
    e.scan();
    let t = e.find("Duo");
    assert_eq!((t.artist.as_str(), t.genre.as_str()), ("Daft Punk, Pharrell", "House, Disco"));
    // L'album n'est pas coupé en deux pour autant.
    assert_eq!(t.album_artist, "Daft Punk");
    assert_eq!(t.album_key, e.find("Solo").album_key);
    let t = e.find("Espace");
    assert_eq!((t.album_artist.as_str(), t.year), ("Collectif", 2019));
    assert_eq!((e.find("Quatre").artist.as_str(), e.find("Quatre").year), ("Un, Deux", 2013));
}

#[test]
fn date_mal_ecrite_ne_fait_pas_perdre_l_etiquette() {
    let e = Env::new();
    for (i, (year, expected)) in [("1999/2000", 1999), ("03/05", 0), ("", 0)].into_iter().enumerate() {
        let title = format!("\0Titre {i}");
        let tyer = format!("\0{year}");
        let tag = id3(3, &[("TIT2", title.as_bytes()), ("TPE1", b"\0Zoe"), ("TYER", tyer.as_bytes()), ("USLT", b"\0eng\0paroles")]);
        std::fs::write(e.m(&format!("{i}.mp3")), tag).unwrap();
        e.scan();
        let t = e.find(&format!("Titre {i}"));
        assert_eq!((t.artist.as_str(), t.year, t.has_lyrics), ("Zoe", expected, true), "{year:?}");
        assert!(crate::lyrics::load(Path::new(&t.path), None, "", "", 0).is_some());
    }
}

#[test]
fn ordre_par_album_et_barre_alphabetique() {
    let e = Env::new();
    flac(&e.m("Zebre/x.flac"), &[("TITLE", "x")], None, 60);
    flac(&e.m("Mangue/y.flac"), &[("TITLE", "y")], None, 61);
    flac(&e.m("1.flac"), &[("TITLE", "a"), ("ALBUM", "Abba")], None, 62);
    flac(&e.m("2.flac"), &[("TITLE", "n"), ("ALBUM", "Nina")], None, 63);
    e.scan();
    let v = e.lib.all_tracks(TrackSort::Album).unwrap();
    assert_eq!(v.iter().map(|t| t.letter.as_str()).collect::<Vec<_>>(), vec!["A", "M", "N", "Z"]);
}

// ---------------------------------------------------------------- feuilles CUE : petits défauts

#[test]
fn feuille_casse_differente_disques_et_fichier_court() {
    let e = Env::new();
    for d in 1..=2 {
        song(&e.m(&format!("CD{d}/Album.flac")), "x", 600);
        let sheet = format!("REM DISCNUMBER {d}\nPERFORMER \"P\"\nTITLE \"Double\"\nFILE \"ALBUM.FLAC\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"D{d}P1\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"D{d}P2\"\n    INDEX 01 05:00:00\n");
        std::fs::write(e.m(&format!("CD{d}/Album.cue")), sheet).unwrap();
    }
    song(&e.m("court/c.flac"), "x", 60);
    let short = "FILE \"c.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"C1\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"C2\"\n    INDEX 01 05:00:00\n";
    std::fs::write(e.m("court/c.cue"), short).unwrap();
    assert_eq!(e.scan().added, 6);
    let album: Vec<String> = e.lib.album_tracks(&e.find("D1P1").album_key).unwrap().into_iter().map(|t| t.title).collect();
    assert_eq!(album, vec!["D1P1", "D1P2", "D2P1", "D2P2"]);
    assert_eq!(e.find("C2").duration_ms, 0);
    assert_eq!(e.scan().updated, 0);
}

#[test]
fn playlist_exportee_puis_importee() {
    let e = Env::new();
    song(&e.m("album.flac"), "x", 600);
    let sheet = "PERFORMER \"P\"\nFILE \"album.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Un\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Deux\"\n    INDEX 01 05:00:00\n";
    std::fs::write(e.m("album.cue"), sheet).unwrap();
    song(&e.m("Autre/01.flac"), "Trois", 200);
    e.scan();
    let list = e.cherish(&["Deux", "Trois", "Un"]);
    let file = e.dir.join("export.m3u8").to_string_lossy().into_owned();
    e.lib.export_m3u(list, &file).unwrap();
    let r = e.lib.import_m3u(&file, Some("proposé".into())).unwrap();
    assert_eq!((r.name.as_str(), r.found, r.total), ("Ma liste", 3, 3));
    assert_eq!(e.list(r.id.unwrap()), vec!["Deux", "Trois", "Un"]);
    // Rien de reconnu : pas de playlist vide.
    std::fs::write(&file, "inconnu.mp3\n").unwrap();
    let r = e.lib.import_m3u(&file, Some("vide".into())).unwrap();
    assert_eq!((r.id, r.found, r.total), (None, 0, 1));
    assert_eq!(e.lib.playlists().unwrap().len(), 2);
}

// ---------------------------------------------------------------- paroles

#[test]
fn paroles_d_une_piste_de_feuille() {
    let e = Env::new();
    song(&e.m("album.flac"), "x", 1200);
    let own = e.dir.join("paroles");
    std::fs::create_dir_all(&own).unwrap();
    let load = |start_ms: i64| {
        let d = crate::lyrics::load(&e.m("album.flac"), Some(&own), "Artiste", "Deux", start_ms).unwrap();
        d.lines.iter().map(|l| (l.start_ms, l.text.clone())).collect::<Vec<_>>()
    };
    // Paroles de l'album entier : seulement le passage de la piste.
    std::fs::write(own.join("album.lrc"), "[00:10.00]Un\n[10:20.00]Deux\n").unwrap();
    assert_eq!(load(600_000).last().unwrap(), &(20_000, "Deux".to_string()));
    // Paroles de cette chanson : telles quelles.
    std::fs::write(own.join("Artiste - Deux.lrc"), "[00:01.00]Début\n[00:20.00]Suite\n").unwrap();
    assert_eq!(load(600_000), vec![(1_000, "Début".to_string()), (20_000, "Suite".to_string())]);
}

#[test]
fn paroles_integrees_selon_le_champ_et_l_extension() {
    let e = Env::new();
    flac(&e.m("a.flac"), &[("TITLE", "champ"), ("UNSYNCEDLYRICS", "Bonjour")], None, 60);
    // Contenu reconnu quelle que soit l'extension (.oga, .mpga, .bwf…).
    flac(&e.m("b.oga"), &[("TITLE", "extension"), ("LYRICS", "Bonjour")], Some(&jpeg(300, 50)), 61);
    e.scan();
    for title in ["champ", "extension"] {
        let t = e.find(title);
        assert!(t.has_lyrics, "{title}");
        let d = crate::lyrics::load(Path::new(&t.path), None, "", "", 0).expect(title);
        assert_eq!(d.lines[0].text, "Bonjour");
    }
    assert!(e.lib.artwork(&e.find("extension").art_key, ArtSize::Miniature).unwrap().is_some());
}

#[test]
fn pochette_d_un_fichier_ouvert_hors_bibliotheque() {
    let e = Env::new();
    song(&e.m("a.flac"), "T", 60);
    let path = e.m("a.flac").to_string_lossy().into_owned();
    let art = artwork::ExternalArt::new(&path, Some(jpeg(1200, 80)));
    assert!(art.get(ArtSize::Grande).unwrap().len() > art.get(ArtSize::Miniature).unwrap().len());
    assert!(art.palette().is_some());
    // Sans image intégrée : celle du dossier, sinon aucune.
    assert!(artwork::ExternalArt::new(&path, None).get(ArtSize::Grande).is_none());
    std::fs::write(e.m("cover.jpg"), jpeg(300, 10)).unwrap();
    assert!(artwork::ExternalArt::new(&path, None).get(ArtSize::Grande).is_some());
    // Rien n'est écrit sur disque.
    assert_eq!(e.lib.art.disk_usage(), 0);
}

#[test]
fn grec_trouve_avec_ou_sans_accents() {
    let e = Env::new();
    let titles = ["Ελλάδα", "Μαΐου", "Προϋπόθεση", "ΔΡΟΜΟΣ", "Ο δρόμος", "Emilie"];
    for (i, t) in titles.iter().enumerate() {
        song(&e.m(&format!("{i}.flac")), t, 60 + i as u64);
    }
    e.scan();
    let found = |q: &str| {
        let mut v: Vec<String> = e.lib.search(q, 50).unwrap().tracks.into_iter().map(|t| t.title).collect();
        v.sort();
        v
    };
    for q in ["Ελλάδα", "ελλαδα", "ΕΛΛΑΔΑ", "ελλαδ", "έλλαδα"] {
        assert_eq!(found(q), vec!["Ελλάδα"], "{q}");
    }
    assert_eq!(found("μαιου"), vec!["Μαΐου"]);
    assert_eq!(found("προυποθεση"), vec!["Προϋπόθεση"]);
    // Les capitales s'écrivent sans accent : les deux titres sont trouvés.
    assert_eq!(found("δρομος"), vec!["ΔΡΟΜΟΣ", "Ο δρόμος"]);
    assert_eq!(found("δρόμος"), vec!["ΔΡΟΜΟΣ", "Ο δρόμος"]);
    // Plusieurs mots, et les autres écritures comme avant.
    assert_eq!(found("ο δρομος"), vec!["Ο δρόμος"]);
    assert_eq!(found("émilie"), vec!["Emilie"]);
    assert!(found("ελλαδα emilie").is_empty());
}

#[test]
fn genres_reunis_quelle_que_soit_l_ecriture() {
    crate::i18n::set_language("fr");
    let e = Env::new();
    let songs = [("a", "J-pop", "X"), ("b", "J-Pop", "X"), ("c", "J-pop", "Y"), ("d", "Rock", "Y"), ("e", "sans genre", "Z"), ("f", "", "Z")];
    for (t, genre, album) in songs {
        tagged(&e, &format!("{t}.flac"), t, "A", album, 1, &[("GENRE", genre)]);
    }
    e.scan();
    let genres = e.lib.genres().unwrap();
    let shown: Vec<(&str, u32, u32)> = genres.iter().map(|g| (g.name.as_str(), g.track_count, g.album_count)).collect();
    assert_eq!(shown, vec![("J-pop", 3, 2), ("Rock", 1, 1), ("Sans genre", 2, 1)]);
    // Les deux écritures ouvrent la même liste, et la recherche n'en montre qu'une.
    for name in ["J-pop", "J-Pop", "j pop"] {
        assert_eq!(e.lib.genre_tracks(name).unwrap().len(), 3, "{name}");
    }
    let found = e.lib.search("pop", 20).unwrap().genres;
    assert_eq!((found.len(), found[0].track_count), (1, 3));
    assert_eq!(e.lib.tracks_for_request("j pop").unwrap().0.len(), 3);
    assert_eq!(e.lib.stats().unwrap().genres, 3);
    assert!(e.lib.genre_tracks("Inconnu au bataillon").unwrap().is_empty());
}

#[test]
fn demande_vocale() {
    let e = Env::new();
    tagged(&e, "1.flac", "Around the World", "Daft Punk", "Homework", 7, &[("GENRE", "Electro")]);
    tagged(&e, "2.flac", "Da Funk", "Daft Punk", "Homework", 4, &[("GENRE", "Electro")]);
    tagged(&e, "3.flac", "Homework", "Autre", "Divers", 1, &[("GENRE", "Rock")]);
    e.scan();
    let id = e.lib.create_playlist("Soirée").unwrap();
    e.lib.add_to_playlist(id, &[e.find("Homework").id, e.find("Da Funk").id]).unwrap();
    let ask = |q: &str| {
        let (ids, shuffle) = e.lib.tracks_for_request(q).unwrap();
        let titles: Vec<String> = ids.iter().map(|i| e.lib.track(*i).unwrap().unwrap().title).collect();
        (titles, shuffle)
    };
    let sorted = |(mut t, s): (Vec<String>, bool)| {
        t.sort();
        (t, s)
    };
    let v = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    // Artiste et genre : mélangés. Album et playlist : dans leur ordre.
    assert_eq!(sorted(ask("daft punk")), (v(&["Around the World", "Da Funk"]), true));
    assert_eq!(sorted(ask("Electro")), (v(&["Around the World", "Da Funk"]), true));
    assert_eq!(ask("homework"), (v(&["Da Funk", "Around the World"]), false));
    assert_eq!(ask("soiree"), (v(&["Homework", "Da Funk"]), false));
    // Titre et artiste ensemble ; rien de précis ; rien du tout.
    assert_eq!(ask("around the world daft punk"), (v(&["Around the World"]), false));
    assert_eq!(ask("  ").0.len(), 3);
    assert!(ask("introuvable").0.is_empty());
}

// ---------------------------------------------------------------- compilations, .nomedia, miniatures

fn tagged(e: &Env, name: &str, title: &str, artist: &str, album: &str, n: u32, extra: &[(&str, &str)]) {
    let n = n.to_string();
    let mut tags = vec![("TITLE", title), ("ARTIST", artist), ("ALBUM", album), ("TRACKNUMBER", n.as_str())];
    tags.extend_from_slice(extra);
    flac(&e.m(name), &tags, None, 60 + title.len() as u64);
}

fn albums(e: &Env) -> Vec<(String, String, u32)> {
    let v = e.lib.albums(AlbumSort::Titre).unwrap();
    v.into_iter().map(|a| (a.title, a.artist, a.track_count)).collect()
}

#[test]
fn compilation_reunie_en_un_album() {
    crate::i18n::set_language("fr");
    let e = Env::new();
    std::fs::create_dir_all(e.m("Compil/CD1")).unwrap();
    std::fs::create_dir_all(e.m("Compil/CD2")).unwrap();
    for (i, a) in ["Air", "Blur", "Can", "Air"].iter().enumerate() {
        let cd = i / 2 + 1;
        let disc = cd.to_string();
        let extra = [("DISCNUMBER", disc.as_str())];
        tagged(&e, &format!("Compil/CD{cd}/{i}.flac"), &format!("T{i}"), a, "Compil", i as u32 % 2 + 1, &extra);
    }
    e.scan();
    assert_eq!(albums(&e), vec![("Compil".into(), "Artistes multiples".into(), 4)]);
    let album = e.lib.albums(AlbumSort::Titre).unwrap().remove(0);
    let titles: Vec<String> = e.lib.album_tracks(&album.key).unwrap().into_iter().map(|t| t.title).collect();
    assert_eq!(titles, vec!["T0", "T1", "T2", "T3"]);
    // Chaque artiste garde ses morceaux et retrouve l'album.
    let d = e.lib.artist_detail("Blur").unwrap();
    assert_eq!((d.tracks.len(), d.albums[0].key == album.key), (1, true));
    // Une analyse sans changement ne touche plus à rien, même complète.
    let again = e.run(&[e.root()], false, &AtomicBool::new(false), true);
    assert!(!again.changed);
    e.scan_roots(&[e.dir.join("musique")], true).unwrap();
    assert_eq!(albums(&e).len(), 1);
    // « Artiste de l'album » ajouté dans les étiquettes : il l'emporte.
    for (i, a) in ["Air", "Blur", "Can", "Air"].iter().enumerate() {
        let cd = i / 2 + 1;
        let disc = cd.to_string();
        let extra = [("DISCNUMBER", disc.as_str()), ("ALBUMARTIST", "Divers")];
        tagged(&e, &format!("Compil/CD{cd}/{i}.flac"), &format!("T{i}"), a, "Compil", i as u32 % 2 + 1, &extra);
    }
    e.scan();
    assert_eq!(albums(&e), vec![("Compil".into(), "Divers".into(), 4)]);
}

#[test]
fn album_avec_invites_et_albums_de_meme_nom() {
    crate::i18n::set_language("fr");
    let e = Env::new();
    std::fs::create_dir_all(e.m("RAM")).unwrap();
    for (i, a) in ["Daft Punk", "Daft Punk", "Daft Punk feat. Pharrell"].iter().enumerate() {
        tagged(&e, &format!("RAM/{i}.flac"), &format!("R{i}"), a, "RAM", i as u32 + 1, &[]);
    }
    // Deux « Best of » en vrac dans le même dossier.
    for a in ["Abba", "Queen"] {
        for i in 1..=2 {
            tagged(&e, &format!("{a}{i}.flac"), &format!("{a}{i}"), a, "Best of", i, &[]);
        }
    }
    e.scan();
    let mut v = albums(&e);
    v.sort();
    let want: Vec<(String, String, u32)> =
        vec![("Best of".into(), "Abba".into(), 2), ("Best of".into(), "Queen".into(), 2), ("RAM".into(), "Daft Punk".into(), 3)];
    assert_eq!(v, want);
}

#[test]
fn pochette_changee_d_une_compilation() {
    let e = Env::new();
    let song = |name: &str, artist: &str, n: &str, shade: u8| {
        let tags = [("TITLE", name), ("ARTIST", artist), ("ALBUM", "C"), ("TRACKNUMBER", n)];
        flac(&e.m(&format!("{name}.flac")), &tags, Some(&jpeg(64, shade)), 60 + shade as u64);
    };
    song("un", "A", "1", 10);
    song("deux", "B", "2", 10);
    e.scan();
    let key = e.find("un").art_key;
    assert_eq!(key, e.find("deux").art_key);
    let before = e.lib.artwork(&key, ArtSize::Miniature).unwrap().unwrap();
    song("un", "A", "1", 200);
    song("deux", "B", "2", 200);
    e.scan();
    assert_eq!(e.find("un").art_key, key);
    assert_ne!(e.lib.artwork(&key, ArtSize::Miniature).unwrap().unwrap(), before);
}

#[test]
fn dossier_masque_signale_puis_accepte() {
    let e = Env::new();
    song(&e.m("a.flac"), "Un", 60);
    std::fs::create_dir_all(e.m("prive")).unwrap();
    song(&e.m("prive/b.flac"), "Deux", 61);
    std::fs::write(e.m("prive/.nomedia"), b"").unwrap();
    // Un sous-dossier masqué l'est volontairement : rien à signaler.
    let s = e.scan();
    assert_eq!((s.total, s.hidden.len()), (1, 0));
    std::fs::write(e.m(".nomedia"), b"").unwrap();
    let e2 = Env::new();
    let roots = [e.dir.join("musique")];
    let s = e2.scan_roots(&roots, false).unwrap();
    assert_eq!((s.total, s.hidden.clone(), s.unavailable.len()), (0, vec![e.root()], 0));
    // Accepté : le dossier est lu, son sous-dossier masqué toujours pas.
    e2.lib.unhide_root(&e.root()).unwrap();
    e2.lib.unhide_root(&e.root()).unwrap();
    assert_eq!(e2.lib.unhidden_roots().unwrap().len(), 1);
    let s = e2.scan_roots(&roots, false).unwrap();
    assert_eq!((s.total, s.hidden.len()), (1, 0));
}

#[test]
fn morceaux_annonces_pendant_l_analyse() {
    let e = Env::new();
    for i in 0..450 {
        song(&e.m(&format!("{i}.flac")), &format!("Titre {i}"), 60 + i);
    }
    let totals = std::cell::RefCell::new(Vec::new());
    let count = || totals.borrow_mut().push(e.lib.stats().unwrap().tracks);
    let req = scanner::Request {
        roots: &[e.root()],
        unhidden: &[],
        full: false,
        cancel: &AtomicBool::new(false),
        progress: &|_, _, _| {},
        saved: &count,
    };
    assert_eq!(e.lib.scan(&req, false).summary.unwrap().total, 450);
    // Lisibles dès leur enregistrement, sans attendre la fin.
    assert_eq!(*totals.borrow(), vec![200, 400]);
}

#[test]
fn miniatures_de_la_bonne_taille() {
    let e = Env::new();
    flac(&e.m("a.flac"), &[("TITLE", "Un")], Some(&jpeg(3000, 90)), 60);
    flac(&e.m("b.flac"), &[("TITLE", "Deux")], Some(&jpeg(100, 90)), 61);
    e.scan();
    let side = |title: &str, size: ArtSize| {
        let bytes = e.lib.artwork(&e.find(title).art_key, size).unwrap().unwrap();
        image::load_from_memory(&bytes).unwrap().width()
    };
    assert_eq!((side("Un", ArtSize::Grande), side("Un", ArtSize::Miniature)), (1024, 256));
    // Une petite image n'est jamais agrandie.
    assert_eq!((side("Deux", ArtSize::Grande), side("Deux", ArtSize::Miniature)), (100, 100));
}

#[test]
fn image_demesuree_refusee() {
    let e = Env::new();
    let img = image::DynamicImage::new_luma8(9000, 16);
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    flac(&e.m("a.flac"), &[("TITLE", "Un")], Some(png.get_ref()), 60);
    e.scan();
    assert!(e.lib.artwork(&e.find("Un").art_key, ArtSize::Miniature).unwrap().is_none());
}

#[test]
fn trame_sylt_trouvee_sans_tout_lire() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mp3");
    let check = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        crate::lyrics::id3::has_sylt(&path)
    };
    let art = vec![7u8; 300_000];
    let sylt: &[u8] = b"\x00fra\x02\x01\x00Bonjour\x00\x00\x00\x03\xe8";
    for v in [3, 4] {
        assert!(check(&id3(v, &[("TIT2", b"\x00Un"), ("APIC", &art), ("SYLT", sylt)])));
        assert!(!check(&id3(v, &[("TIT2", b"\x00Un"), ("APIC", &art)])));
        // Trame annoncée plus longue que l'étiquette : on s'arrête là.
        let mut cut = id3(v, &[("APIC", &art), ("SYLT", sylt)]);
        cut.truncate(1000);
        assert!(!check(&cut));
    }
    assert!(!check(b""));
    assert!(!check(b"ID3"));
    assert!(!check(&[0xFF; 64]));
}
