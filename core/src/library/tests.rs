//! Essais de la bibliothèque sur de vrais fichiers, fabriqués dans un dossier
//! temporaire : analyse, morceaux absents ou déplacés, feuilles CUE, pochettes.
//!
//! Exécutés sur l'hôte dans la crate jetable décrite au README (section
//! « Building »). Sa doublure de `Demuxer` accepte les `.opus` et `.mp3` et
//! refuse le reste : elle tient lieu de secours FFmpeg.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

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
        self.lib.scan(&roots, full, &AtomicBool::new(false), &|_, _, _| {})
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
    e.lib.remove_from_playlist(list, 1).unwrap();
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
    let root = e.dir.join("musique").to_string_lossy().into_owned();
    let r = e.lib.scan(&[root], true, &cancelled, &|_, _, _| {}).unwrap();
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
    let t = e.find("abime");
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
