//! Bibliothèque musicale : base, analyse, requêtes de navigation, recherche
//! FTS5, listes de lecture (M3U/M3U8), historique et pochettes.

pub mod artwork;
mod compilations;
pub mod db;
mod genres;
mod greek;
pub mod labels;
mod m3u;
pub mod metadata;
pub mod models;
pub mod scan_gate;
pub mod scanner;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, params_from_iter, Row};

use crate::audio::quality;
use crate::demux::ReplayGainInfo;
use crate::error::{CoreError, Result};
use crate::player::PlayItem;
use crate::util::{fold, folder_name, index_letter, now_ms, sort_key};

use artwork::ArtworkCache;
use db::Db;
pub use labels::{badges, format_summary};
use models::*;

const TRACK_COLS: &str = "id, path, title, artist, album, album_artist, genre, composer, year, \
    track_no, disc_no, duration_ms, codec_label, container, sample_rate, bits, bitrate, channels, \
    channel_layout, lossless, hires, immersive, dsd, favorite, play_count, last_played, date_added, \
    album_key, art_key, has_lyrics, folder, cue_index, start_ms, end_ms, rg_track_gain, \
    rg_track_peak, rg_album_gain, rg_album_peak";

/// Morceaux dont le fichier est là : toutes les listes affichées.
const PRESENT: &str = "present_tracks";
/// Morceaux présents ou absents : fiche d'un morceau déjà dans la file.
const ALL: &str = "tracks";

/// Artiste sous lequel un morceau est classé.
const GROUP_ARTIST: &str = "CASE WHEN album_artist <> '' THEN album_artist ELSE artist END";

/// Étiquettes classées sous le libellé `key` (« Artiste inconnu », « Sans
/// genre ») : vide, ou ce libellé même dans l'une des langues, écrit dans
/// les fichiers par certains logiciels. Une seule ligne pour toutes.
fn blank_names(key: &'static str) -> Vec<&'static str> {
    std::iter::once("").chain(crate::i18n::all(key)).collect()
}

/// Regroupe `expr` selon `blank_names`, passés en paramètres 1 à `n`.
fn grouped(expr: &str, n: usize) -> String {
    format!("CASE WHEN {expr} IN ({}) THEN '' ELSE {expr} END", placeholders(n))
}

fn placeholders(n: usize) -> String {
    (1..=n).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",")
}

fn row_to_track(r: &Row) -> rusqlite::Result<(TrackInfo, PlayItem)> {
    let lossless: bool = r.get::<_, i64>(19)? != 0;
    let immersive: String = r.get(21)?;
    let dsd: bool = r.get::<_, i64>(22)? != 0;
    let channels = r.get::<_, i64>(17)? as u32;
    let codec: String = r.get(12)?;
    let bits = r.get::<_, i64>(15)?.max(0) as u32;
    let rate = r.get::<_, i64>(14)?.max(0) as u32;
    // Même règle que la colonne `hires` (recalculée à la migration).
    let hires = quality::is_hires_lossless(lossless, bits, rate, dsd);
    let bitrate = r.get::<_, i64>(16)? as u32;
    let album: String = r.get(4)?;
    let folder: String = r.get(30)?;
    let album_shown = if album.is_empty() { folder_name(&folder) } else { album.clone() };
    let t = TrackInfo {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album: album_shown,
        album_artist: r.get(5)?,
        genre: r.get(6)?,
        composer: r.get(7)?,
        year: r.get::<_, i64>(8)? as u32,
        track_no: r.get::<_, i64>(9)? as u32,
        disc_no: r.get::<_, i64>(10)? as u32,
        duration_ms: r.get(11)?,
        format_summary: format_summary(&codec, bits, rate, bitrate, lossless, dsd),
        codec,
        container: r.get(13)?,
        sample_rate: rate,
        bits,
        bitrate_kbps: bitrate,
        channels,
        channel_layout: labels::layout_label(&r.get::<_, String>(18)?, channels),
        badges: badges(lossless, hires, dsd, &immersive, channels),
        favorite: r.get::<_, i64>(23)? != 0,
        play_count: r.get::<_, i64>(24)? as u32,
        last_played: r.get(25)?,
        date_added: r.get(26)?,
        album_key: r.get(27)?,
        art_key: r.get(28)?,
        has_lyrics: r.get::<_, i64>(29)? != 0,
        folder,
        is_cue: r.get::<_, i64>(31)? != 0,
        letter: String::new(),
    };
    let rg = ReplayGainInfo {
        track_gain: r.get::<_, Option<f64>>(34)?.map(|v| v as f32),
        track_peak: r.get::<_, Option<f64>>(35)?.map(|v| v as f32),
        album_gain: r.get::<_, Option<f64>>(36)?.map(|v| v as f32),
        album_peak: r.get::<_, Option<f64>>(37)?.map(|v| v as f32),
    };
    let item = PlayItem {
        track_id: t.id,
        path: t.path.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        album_artist: t.album_artist.clone(),
        album_key: t.album_key.clone(),
        track_no: t.track_no,
        disc_no: t.disc_no,
        duration_ms: t.duration_ms,
        start_ms: r.get(32)?,
        end_ms: r.get(33)?,
        replaygain: rg,
    };
    Ok((t, item))
}

/// Requête FTS5 sûre : chaque mot devient un préfixe entre guillemets.
/// L'index découpe lui-même les mots et ignore les accents selon ses propres
/// règles : les retirer ici rendrait introuvables le coréen, « が » ou « й »,
/// dont le signe fait partie de la lettre. Il garde en revanche les accents
/// grecs : un mot grec est cherché sous toutes ses accentuations.
fn fts_query(q: &str) -> Option<String> {
    let tokens: Vec<String> = q
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| {
            let forms = greek::forms(w).unwrap_or_else(|| vec![w.to_string()]);
            let quoted: Vec<String> =
                forms.iter().map(|f| format!("\"{}\"*", f.replace('\0', "").replace('"', "\"\""))).collect();
            format!("({})", quoted.join(" OR "))
        })
        .collect();
    (!tokens.is_empty()).then(|| tokens.join(" AND "))
}

/// Réglage : dossiers choisis à lire malgré leur `.nomedia`, un par ligne.
const UNHIDDEN: &str = "scan.unhidden";

/// Ce qui résulte d'une analyse.
pub struct ScanOutcome {
    pub summary: Result<ScanSummary>,
    /// Morceaux dont le fichier a changé de place (ancien identifiant,
    /// identifiant actuel), pour la file en cours.
    pub moved: Vec<(i64, i64)>,
    /// Quelque chose est à recharger à l'écran.
    pub changed: bool,
}

pub struct Library {
    pub db: Db,
    pub art: ArtworkCache,
}

impl Library {
    pub fn open(data_dir: &Path, cache_dir: &Path) -> Result<Self> {
        let db = Db::open(&data_dir.join("bibliotheque.sqlite"))?;
        let art = ArtworkCache::new(cache_dir.join("pochettes"))?;
        Ok(Library { db, art })
    }

    /// Analyse les dossiers puis oublie les pochettes qui ont pu changer.
    /// `quiet` : vérification au lancement, qui ne remet rien en cause si rien
    /// n'a changé.
    pub fn scan(&self, req: &scanner::Request, quiet: bool) -> ScanOutcome {
        let mut changes = scanner::Changes::default();
        let summary = scanner::scan(&self.db, req, &mut changes).map(|s| ScanSummary { quiet, ..s });
        if let Err(e) = self.add_changed_folder_images(&mut changes) {
            log::warn!("images de dossier : {e}");
        }
        let touched = summary.as_ref().map(|s| s.added + s.updated + s.removed > 0).unwrap_or(true);
        let changed = touched || !changes.art_keys.is_empty() || !changes.moved.is_empty();
        if changed || !quiet {
            self.art.refresh(&changes.art_keys);
        }
        ScanOutcome { summary, moved: changes.moved, changed }
    }

    /// Dossiers choisis à lire malgré leur fichier `.nomedia`.
    pub fn unhidden_roots(&self) -> Result<Vec<String>> {
        let v = self.db.kv().get(UNHIDDEN)?.unwrap_or_default();
        Ok(v.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
    }

    /// Accepte de lire le dossier `root` malgré son fichier `.nomedia`.
    pub fn unhide_root(&self, root: &str) -> Result<()> {
        let mut v = self.unhidden_roots()?;
        if !v.iter().any(|r| r == root) {
            v.push(root.to_string());
        }
        self.db.kv().set(UNHIDDEN, &v.join("\n"))
    }

    /// Une image de dossier plus récente que la pochette en cache : à relire,
    /// même si aucun morceau n'a changé.
    fn add_changed_folder_images(&self, changes: &mut scanner::Changes) -> Result<()> {
        if changes.images.is_empty() {
            return Ok(());
        }
        let c = self.db.read.lock();
        let mut st = c.prepare("SELECT DISTINCT folder, art_key FROM present_tracks")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let folder: String = r.get(0)?;
            let Some(changed) = changes.images.get(&folder) else { continue };
            let key: String = r.get(1)?;
            if self.art.generated_ms(&key).map(|t| *changed >= t).unwrap_or(false) {
                changes.art_keys.insert(key);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Dossiers racines
    // ------------------------------------------------------------------

    pub fn roots(&self) -> Result<Vec<String>> {
        let c = self.db.read.lock();
        let mut st = c.prepare("SELECT path FROM roots ORDER BY path")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(v)
    }

    pub fn set_roots(&self, roots: &[String]) -> Result<()> {
        let mut c = self.db.write.lock();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM roots", [])?;
        for r in roots {
            let r = r.trim_end_matches('/');
            if !r.is_empty() {
                tx.execute("INSERT OR IGNORE INTO roots(path) VALUES (?1)", params![r])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Requêtes génériques
    // ------------------------------------------------------------------

    fn tracks(&self, where_order: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<TrackInfo>> {
        let c = self.db.read.lock();
        let sql = format!("SELECT {TRACK_COLS} FROM {PRESENT} {where_order}");
        let mut st = c.prepare_cached(&sql)?;
        let rows = st.query_map(args, |r| Ok(row_to_track(r)?.0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Fiche d'un morceau, même si son fichier est absent (il peut être dans
    /// la file).
    pub fn track(&self, id: i64) -> Result<Option<TrackInfo>> {
        Ok(self.tracks_by_ids(&[id])?.into_iter().next())
    }

    /// Fiches des morceaux de la file, absents compris, dans l'ordre des
    /// identifiants fournis.
    pub fn tracks_by_ids(&self, ids: &[i64]) -> Result<Vec<TrackInfo>> {
        Ok(self.items_with_info(ALL, ids)?.into_iter().map(|(t, _)| t).collect())
    }

    /// Morceaux présents, dans l'ordre des identifiants fournis.
    fn present_by_ids(&self, ids: &[i64]) -> Result<Vec<TrackInfo>> {
        Ok(self.items_with_info(PRESENT, ids)?.into_iter().map(|(t, _)| t).collect())
    }

    pub fn play_items(&self, ids: &[i64]) -> Result<Vec<Arc<PlayItem>>> {
        Ok(self
            .items_with_info(PRESENT, ids)?
            .into_iter()
            .map(|(_, p)| Arc::new(p))
            .collect())
    }

    fn items_with_info(&self, table: &str, ids: &[i64]) -> Result<Vec<(TrackInfo, PlayItem)>> {
        let mut map: HashMap<i64, (TrackInfo, PlayItem)> = HashMap::new();
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let c = self.db.read.lock();
            let sql = format!("SELECT {TRACK_COLS} FROM {table} WHERE id IN ({placeholders})");
            let mut st = c.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), row_to_track)?;
            for r in rows {
                let r = r?;
                map.insert(r.0.id, r);
            }
        }
        Ok(ids.iter().filter_map(|id| map.get(id).cloned()).collect())
    }

    pub fn all_tracks(&self, sort: TrackSort) -> Result<Vec<TrackInfo>> {
        let order = match sort {
            TrackSort::Titre => "ORDER BY sort_title, sort_artist",
            TrackSort::Artiste => "ORDER BY sort_artist, sort_album, disc_no, track_no",
            TrackSort::Album => "ORDER BY sort_album, disc_no, track_no",
            TrackSort::DateAjout => "ORDER BY date_added DESC, sort_album, disc_no, track_no",
            TrackSort::Duree => "ORDER BY duration_ms DESC",
            TrackSort::Annee => "ORDER BY year DESC, sort_album, disc_no, track_no",
            TrackSort::Ecoutes => "ORDER BY play_count DESC, last_played DESC",
        };
        let mut v = self.tracks(order, &[])?;
        for t in &mut v {
            t.letter = match sort {
                TrackSort::Titre => index_letter(&t.title),
                TrackSort::Artiste => index_letter(if t.album_artist.is_empty() { &t.artist } else { &t.album_artist }),
                TrackSort::Album => index_letter(&t.album),
                TrackSort::Annee => {
                    if t.year > 0 {
                        format!("{}", t.year / 10 * 10)
                    } else {
                        "#".into()
                    }
                }
                _ => String::new(),
            };
        }
        Ok(v)
    }

    // ------------------------------------------------------------------
    // Albums, artistes, genres
    // ------------------------------------------------------------------

    fn albums_where(&self, filter: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<(AlbumInfo, String, i64)>> {
        let c = self.db.read.lock();
        let sql = format!(
            "SELECT album_key, MAX(album),
                    MAX(CASE WHEN album_artist <> '' THEN album_artist ELSE artist END),
                    MAX(year), MAX(genre), COUNT(*), SUM(duration_ms), MAX(art_key),
                    MAX(lossless), MAX(hires), MAX(dsd), MAX(immersive), MAX(channels),
                    MIN(folder), MAX(date_added),
                    COUNT(DISTINCT CASE WHEN album_artist <> '' THEN album_artist ELSE artist END)
             FROM {PRESENT} {filter} GROUP BY album_key"
        );
        let mut st = c.prepare_cached(&sql)?;
        let compilations = compilations::artists(&c)?;
        let rows = st.query_map(args, |r| {
            let key: String = r.get(0)?;
            let title: String = r.get(1)?;
            let folder: String = r.get(13)?;
            let artist_count: i64 = r.get(15)?;
            let mut artist: String = r.get(2)?;
            if artist_count > 1 && (title.is_empty() || key.starts_with(compilations::PREFIX)) {
                artist = compilations
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| crate::i18n::t("various_artists").into());
            }
            let title = if title.is_empty() { folder_name(&folder) } else { title };
            let immersive: String = r.get(11)?;
            let lossless = r.get::<_, i64>(8)? != 0;
            let hires = r.get::<_, i64>(9)? != 0;
            let dsd = r.get::<_, i64>(10)? != 0;
            let channels = r.get::<_, i64>(12)? as u32;
            Ok((
                AlbumInfo {
                    key,
                    letter: index_letter(&title),
                    title,
                    artist,
                    year: r.get::<_, i64>(3)? as u32,
                    genre: r.get(4)?,
                    track_count: r.get::<_, i64>(5)? as u32,
                    duration_ms: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                    art_key: r.get(7)?,
                    badges: badges(lossless, hires, dsd, &immersive, channels),
                },
                folder,
                r.get::<_, i64>(14)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn albums(&self, sort: AlbumSort) -> Result<Vec<AlbumInfo>> {
        let mut v = self.albums_where("", &[])?;
        match sort {
            AlbumSort::Titre => v.sort_by_cached_key(|(a, _, _)| sort_key(&a.title)),
            AlbumSort::Artiste => v.sort_by_cached_key(|(a, _, _)| (sort_key(&a.artist), a.year, sort_key(&a.title))),
            AlbumSort::Annee => v.sort_by_cached_key(|(a, _, _)| (std::cmp::Reverse(a.year), sort_key(&a.title))),
            AlbumSort::DateAjout => v.sort_by_key(|(_, _, added)| std::cmp::Reverse(*added)),
        }
        Ok(v.into_iter()
            .map(|(mut a, _, _)| {
                a.letter = match sort {
                    AlbumSort::Artiste => index_letter(&a.artist),
                    AlbumSort::Titre => index_letter(&a.title),
                    AlbumSort::Annee if a.year > 0 => format!("{}", a.year / 10 * 10),
                    _ => String::new(),
                };
                a
            })
            .collect())
    }

    pub fn recent_albums(&self, limit: u32) -> Result<Vec<AlbumInfo>> {
        let mut v = self.albums(AlbumSort::DateAjout)?;
        v.truncate(limit as usize);
        Ok(v)
    }

    pub fn album(&self, key: &str) -> Result<Option<AlbumInfo>> {
        Ok(self
            .albums_where("WHERE album_key = ?1", &[&key])?
            .into_iter()
            .next()
            .map(|(a, _, _)| a))
    }

    pub fn album_tracks(&self, key: &str) -> Result<Vec<TrackInfo>> {
        self.tracks(
            "WHERE album_key = ?1 ORDER BY disc_no, track_no, start_ms, sort_title",
            &[&key],
        )
    }

    pub fn artists(&self) -> Result<Vec<ArtistInfo>> {
        let blank = blank_names("unknown_artist");
        let c = self.db.read.lock();
        let mut st = c.prepare_cached(&format!(
            "SELECT {} AS name, COUNT(DISTINCT album_key), COUNT(*), MAX(art_key)
             FROM (SELECT {GROUP_ARTIST} AS a, album_key, art_key FROM {PRESENT}) GROUP BY name",
            grouped("a", blank.len())
        ))?;
        let rows = st.query_map(params_from_iter(blank.iter()), |r| {
            let name: String = r.get(0)?;
            Ok(ArtistInfo {
                letter: index_letter(&name),
                name: if name.is_empty() { crate::i18n::t("unknown_artist").into() } else { name },
                album_count: r.get::<_, i64>(1)? as u32,
                track_count: r.get::<_, i64>(2)? as u32,
                art_key: r.get(3)?,
            })
        })?;
        let mut v = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        v.sort_by_cached_key(|a| sort_key(&a.name));
        Ok(v)
    }

    pub fn artist_detail(&self, name: &str) -> Result<ArtistDetail> {
        let blank = blank_names("unknown_artist");
        // « Artiste inconnu » : exactement les morceaux classés sous cette
        // ligne ; un nom réel réunit aussi les participations.
        let (names, of_albums, of_tracks) = if blank.contains(&name) {
            let f = format!("WHERE {GROUP_ARTIST} IN ({})", placeholders(blank.len()));
            (blank, f.clone(), f)
        } else {
            let f = format!("WHERE {GROUP_ARTIST} = ?1");
            (vec![name], f, "WHERE artist = ?1 OR album_artist = ?1".to_string())
        };
        let args: Vec<&dyn rusqlite::ToSql> = names.iter().map(|n| n as &dyn rusqlite::ToSql).collect();
        let mut albums: Vec<AlbumInfo> = self
            .albums_where(&of_albums, &args)?
            .into_iter()
            .map(|(a, _, _)| a)
            .collect();
        albums.sort_by_key(|a| (std::cmp::Reverse(a.year), sort_key(&a.title)));
        let tracks = self.tracks(&format!("{of_tracks} ORDER BY year DESC, sort_album, disc_no, track_no"), &args)?;
        let total = tracks.iter().map(|t| t.duration_ms).sum();
        Ok(ArtistDetail {
            name: name.to_string(),
            albums,
            tracks,
            total_duration_ms: total,
        })
    }

    /// Genres, chacun sous son écriture la plus courante (voir [`genres`]).
    pub fn genres(&self) -> Result<Vec<GenreInfo>> {
        let c = self.db.read.lock();
        let mut st = c.prepare_cached(&format!(
            "SELECT genre, album_key, MAX(art_key), COUNT(*) FROM {PRESENT} GROUP BY genre, album_key"
        ))?;
        let mut rows = st.query([])?;
        let mut groups = genres::Groups::default();
        while let Some(r) = rows.next()? {
            let (genre, album, art): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            groups.add(&genre, &album, &art, r.get(3)?);
        }
        Ok(groups.into_infos())
    }

    /// Morceaux d'un genre, quelle que soit son écriture dans les étiquettes.
    pub fn genre_tracks(&self, name: &str) -> Result<Vec<TrackInfo>> {
        let wanted = genres::group_key(name);
        let spellings: Vec<String> = {
            let c = self.db.read.lock();
            let mut st = c.prepare_cached(&format!("SELECT DISTINCT genre FROM {PRESENT}"))?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            let all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            all.into_iter().filter(|g| genres::group_key(g) == wanted).collect()
        };
        let args: Vec<&dyn rusqlite::ToSql> = spellings.iter().map(|n| n as &dyn rusqlite::ToSql).collect();
        self.tracks(
            &format!(
                "WHERE genre IN ({}) ORDER BY sort_artist, sort_album, disc_no, track_no",
                placeholders(spellings.len())
            ),
            &args,
        )
    }

    // ------------------------------------------------------------------
    // Dossiers
    // ------------------------------------------------------------------

    pub fn folder_listing(&self, path: Option<String>) -> Result<FolderListing> {
        let roots = self.roots()?;
        let Some(path) = path.map(|p| p.trim_end_matches('/').to_string()) else {
            let mut folders = Vec::new();
            for r in &roots {
                let (count, art) = self.folder_stats(r)?;
                folders.push(FolderEntry {
                    path: r.clone(),
                    name: folder_name(r),
                    track_count: count,
                    art_key: art,
                });
            }
            return Ok(FolderListing {
                path: String::new(),
                name: crate::i18n::t("folders").into(),
                parent: None,
                folders,
                tracks: Vec::new(),
            });
        };
        let prefix = format!("{path}/");
        let plen = prefix.chars().count() as i64;
        let mut children: BTreeMap<String, (u32, String)> = BTreeMap::new();
        {
            let c = self.db.read.lock();
            let mut st = c.prepare_cached(
                "SELECT folder, COUNT(*), MAX(art_key) FROM present_tracks
                 WHERE substr(folder, 1, ?1) = ?2 GROUP BY folder",
            )?;
            let rows = st.query_map(params![plen, prefix], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })?;
            for row in rows {
                let (folder, count, art) = row?;
                let rest = &folder[prefix.len()..];
                let child = rest.split('/').next().unwrap_or(rest).to_string();
                let e = children.entry(child).or_insert((0, art));
                e.0 += count as u32;
            }
        }
        let mut folders: Vec<FolderEntry> = children
            .into_iter()
            .map(|(name, (count, art))| FolderEntry {
                path: format!("{prefix}{name}"),
                name,
                track_count: count,
                art_key: art,
            })
            .collect();
        folders.sort_by_cached_key(|f| sort_key(&f.name));
        let tracks = self.tracks(
            "WHERE folder = ?1 ORDER BY disc_no, track_no, start_ms, filename",
            &[&path],
        )?;
        let is_root = roots.iter().any(|r| r == &path);
        let parent = if is_root {
            Some(String::new())
        } else {
            Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned())
        };
        Ok(FolderListing {
            name: folder_name(&path),
            path,
            parent,
            folders,
            tracks,
        })
    }

    fn folder_stats(&self, path: &str) -> Result<(u32, String)> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        let plen = prefix.chars().count() as i64;
        let c = self.db.read.lock();
        let (n, art): (i64, Option<String>) = c.query_row(
            "SELECT COUNT(*), MAX(art_key) FROM present_tracks WHERE folder = ?1 OR substr(folder, 1, ?2) = ?3",
            params![path.trim_end_matches('/'), plen, prefix],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((n as u32, art.unwrap_or_default()))
    }

    /// Tous les morceaux d'un dossier et de ses sous-dossiers.
    pub fn folder_tracks_recursive(&self, path: &str) -> Result<Vec<TrackInfo>> {
        let p = path.trim_end_matches('/').to_string();
        let prefix = format!("{p}/");
        let plen = prefix.chars().count() as i64;
        self.tracks(
            "WHERE folder = ?1 OR substr(folder, 1, ?2) = ?3 ORDER BY folder, disc_no, track_no, filename",
            &[&p, &plen, &prefix],
        )
    }

    // ------------------------------------------------------------------
    // Favoris, historique, accueil
    // ------------------------------------------------------------------

    pub fn favorites(&self) -> Result<Vec<TrackInfo>> {
        self.tracks(
            "WHERE favorite = 1 ORDER BY sort_artist, sort_album, disc_no, track_no",
            &[],
        )
    }

    /// Identifiants des favoris (léger : l'interface s'en sert pour afficher
    /// les cœurs sans recharger les listes).
    pub fn favorite_ids(&self) -> Result<Vec<i64>> {
        let c = self.db.read.lock();
        let mut st = c.prepare_cached("SELECT id FROM present_tracks WHERE favorite = 1")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        Ok(v)
    }

    pub fn set_favorite(&self, id: i64, fav: bool) -> Result<()> {
        self.db
            .write
            .lock()
            .execute("UPDATE tracks SET favorite = ?1 WHERE id = ?2", params![fav as i64, id])?;
        Ok(())
    }

    pub fn record_play(&self, id: i64) -> Result<()> {
        if id < 0 {
            return Ok(());
        }
        let now = now_ms();
        let mut c = self.db.write.lock();
        let tx = c.transaction()?;
        tx.execute(
            "UPDATE tracks SET play_count = play_count + 1, last_played = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        tx.execute(
            "INSERT INTO history(track_id, played_at) VALUES (?1, ?2)",
            params![id, now],
        )?;
        // L'historique est borné aux 5 000 dernières écoutes.
        tx.execute(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY played_at DESC LIMIT 5000)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn recently_played(&self, limit: u32) -> Result<Vec<TrackInfo>> {
        self.tracks(
            "WHERE last_played IS NOT NULL ORDER BY last_played DESC LIMIT ?1",
            &[&(limit as i64)],
        )
    }

    pub fn recently_added(&self, limit: u32) -> Result<Vec<TrackInfo>> {
        self.tracks(
            "ORDER BY date_added DESC, sort_album, disc_no, track_no LIMIT ?1",
            &[&(limit as i64)],
        )
    }

    pub fn smart_playlist(&self, kind: SmartPlaylist) -> Result<Vec<TrackInfo>> {
        let month_ago = now_ms() - 30 * 24 * 3600 * 1000;
        let quarter_ago = now_ms() - 90 * 24 * 3600 * 1000;
        match kind {
            SmartPlaylist::PlusEcoutes => self.tracks(
                "WHERE play_count > 0 ORDER BY play_count DESC, last_played DESC LIMIT 100",
                &[],
            ),
            SmartPlaylist::AjoutsRecents => self.tracks(
                "WHERE date_added >= ?1 ORDER BY date_added DESC, sort_album, disc_no, track_no",
                &[&month_ago],
            ),
            SmartPlaylist::JamaisEcoutes => self.tracks(
                "WHERE play_count = 0 ORDER BY sort_artist, sort_album, disc_no, track_no",
                &[],
            ),
            SmartPlaylist::HauteResolution => self.tracks(
                "WHERE hires = 1 ORDER BY sort_artist, sort_album, disc_no, track_no",
                &[],
            ),
            SmartPlaylist::SonImmersif => self.tracks(
                "WHERE immersive <> '' OR channels > 2 ORDER BY sort_artist, sort_album, disc_no, track_no",
                &[],
            ),
            SmartPlaylist::SansPerte => self.tracks(
                "WHERE lossless = 1 ORDER BY sort_artist, sort_album, disc_no, track_no",
                &[],
            ),
            SmartPlaylist::ARedecouvrir => self.tracks(
                "WHERE play_count >= 3 AND last_played < ?1 ORDER BY play_count DESC LIMIT 100",
                &[&quarter_ago],
            ),
        }
    }

    pub fn stats(&self) -> Result<LibraryStats> {
        let genres = self.genres()?.len() as u32;
        let c = self.db.read.lock();
        Ok(c.query_row(
            "SELECT COUNT(*), COUNT(DISTINCT album_key),
                    COUNT(DISTINCT CASE WHEN album_artist <> '' THEN album_artist ELSE artist END),
                    COALESCE(SUM(duration_ms), 0), COALESCE(SUM(size), 0),
                    COALESCE(SUM(hires), 0), COALESCE(SUM(lossless), 0),
                    COALESCE(SUM(CASE WHEN immersive <> '' OR channels > 2 THEN 1 ELSE 0 END), 0)
             FROM present_tracks",
            [],
            |r| {
                Ok(LibraryStats {
                    tracks: r.get::<_, i64>(0)? as u32,
                    albums: r.get::<_, i64>(1)? as u32,
                    artists: r.get::<_, i64>(2)? as u32,
                    genres,
                    total_duration_ms: r.get(3)?,
                    total_size_bytes: r.get(4)?,
                    hires_tracks: r.get::<_, i64>(5)? as u32,
                    lossless_tracks: r.get::<_, i64>(6)? as u32,
                    immersive_tracks: r.get::<_, i64>(7)? as u32,
                })
            },
        )?)
    }

    // ------------------------------------------------------------------
    // Recherche
    // ------------------------------------------------------------------

    /// Morceaux à lire pour une demande de l'assistant vocal (« mets … »), et
    /// s'il faut les mélanger. Un nom exact d'artiste, de playlist, d'album ou
    /// de genre l'emporte ; sinon, les titres trouvés, le meilleur en premier.
    /// Demande vide (« mets de la musique ») : toute la bibliothèque.
    pub fn tracks_for_request(&self, query: &str) -> Result<(Vec<i64>, bool)> {
        let ids = |v: Vec<TrackInfo>| v.into_iter().map(|t| t.id).collect::<Vec<i64>>();
        if fts_query(query).is_none() {
            return Ok((ids(self.all_tracks(TrackSort::Titre)?), true));
        }
        let wanted = fold(query.trim());
        let found = self.search(query, 100)?;
        if let Some(a) = found.artists.iter().find(|a| fold(&a.name) == wanted) {
            return Ok((ids(self.artist_detail(&a.name)?.tracks), true));
        }
        if let Some(p) = self.playlists()?.iter().find(|p| p.track_count > 0 && fold(p.name.trim()) == wanted) {
            return Ok((ids(self.playlist_tracks(p.id)?), false));
        }
        if let Some(a) = found.albums.iter().find(|a| fold(&a.title) == wanted) {
            return Ok((ids(self.album_tracks(&a.key)?), false));
        }
        if let Some(g) = found.genres.iter().find(|g| genres::key(&g.name) == genres::key(query)) {
            return Ok((ids(self.genre_tracks(&g.name)?), true));
        }
        Ok((ids(found.tracks), false))
    }

    pub fn search(&self, query: &str, limit: u32) -> Result<SearchResults> {
        let empty = SearchResults {
            tracks: Vec::new(),
            albums: Vec::new(),
            artists: Vec::new(),
            genres: Vec::new(),
            folders: Vec::new(),
        };
        let Some(fts) = fts_query(query) else { return Ok(empty) };
        let ids: Vec<i64> = {
            let c = self.db.read.lock();
            let mut st = c.prepare_cached(
                "SELECT f.rowid FROM tracks_fts f JOIN present_tracks t ON t.id = f.rowid
                 WHERE tracks_fts MATCH ?1 ORDER BY f.rank LIMIT 2000",
            )?;
            let rows = st.query_map(params![fts], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<i64>>>()?
        };
        let all = self.present_by_ids(&ids)?;
        let words: Vec<String> = fold(query)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|s| s.to_string())
            .collect();
        let matches = |s: &str| {
            let f = fold(s);
            words.iter().all(|w| f.contains(w.as_str()))
        };

        let mut album_keys = Vec::new();
        let mut artists: BTreeMap<String, (u32, String)> = BTreeMap::new();
        let mut found_genres = genres::Groups::default();
        let mut folders: BTreeMap<String, u32> = BTreeMap::new();
        for t in &all {
            if matches(&t.album) && !album_keys.contains(&t.album_key) {
                album_keys.push(t.album_key.clone());
            }
            let a = if t.album_artist.is_empty() { &t.artist } else { &t.album_artist };
            if matches(a) {
                let e = artists.entry(a.clone()).or_insert((0, t.art_key.clone()));
                e.0 += 1;
            }
            if !t.artist.is_empty() && t.artist != *a && matches(&t.artist) {
                let e = artists.entry(t.artist.clone()).or_insert((0, t.art_key.clone()));
                e.0 += 1;
            }
            if !t.genre.is_empty() && matches(&t.genre) {
                found_genres.add(&t.genre, &t.album_key, "", 1);
            }
            if matches(&folder_name(&t.folder)) {
                *folders.entry(t.folder.clone()).or_insert(0) += 1;
            }
        }
        let mut albums = Vec::new();
        for k in album_keys.iter().take(limit as usize) {
            if let Some(a) = self.album(k)? {
                albums.push(a);
            }
        }
        let tracks: Vec<TrackInfo> = all.into_iter().take(limit as usize).collect();
        Ok(SearchResults {
            tracks,
            albums,
            artists: artists
                .into_iter()
                .take(limit as usize)
                .map(|(name, (n, art))| ArtistInfo {
                    letter: index_letter(&name),
                    name,
                    album_count: 0,
                    track_count: n,
                    art_key: art,
                })
                .collect(),
            genres: found_genres.into_infos().into_iter().take(limit as usize).collect(),
            folders: folders
                .into_iter()
                .take(limit as usize)
                .map(|(path, n)| FolderEntry {
                    name: folder_name(&path),
                    path,
                    track_count: n,
                    art_key: String::new(),
                })
                .collect(),
        })
    }

    // ------------------------------------------------------------------
    // Listes de lecture
    // ------------------------------------------------------------------

    pub fn playlists(&self) -> Result<Vec<PlaylistInfo>> {
        let c = self.db.read.lock();
        let mut st = c.prepare_cached(
            "SELECT p.id, p.name, p.modified, COUNT(t.id), COALESCE(SUM(t.duration_ms), 0),
                    (SELECT t2.art_key FROM playlist_items i2 JOIN tracks t2 ON t2.id = i2.track_id
                     WHERE i2.playlist_id = p.id AND t2.absent = 0 ORDER BY i2.position LIMIT 1)
             FROM playlists p
             LEFT JOIN playlist_items i ON i.playlist_id = p.id
             LEFT JOIN tracks t ON t.id = i.track_id AND t.absent = 0
             GROUP BY p.id ORDER BY p.modified DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PlaylistInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                modified: r.get(2)?,
                track_count: r.get::<_, i64>(3)? as u32,
                duration_ms: r.get(4)?,
                art_key: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn create_playlist(&self, name: &str) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CoreError::Invalid(crate::i18n::t("playlist_name_empty").into()));
        }
        let now = now_ms();
        let c = self.db.write.lock();
        c.execute(
            "INSERT INTO playlists(name, created, modified) VALUES (?1, ?2, ?2)",
            params![name, now],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CoreError::Invalid(crate::i18n::t("playlist_name_empty").into()));
        }
        self.db.write.lock().execute(
            "UPDATE playlists SET name = ?1, modified = ?2 WHERE id = ?3",
            params![name, now_ms(), id],
        )?;
        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.db
            .write
            .lock()
            .execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn playlist_name(&self, id: i64) -> Result<String> {
        Ok(self
            .db
            .read
            .lock()
            .query_row("SELECT name FROM playlists WHERE id = ?1", params![id], |r| r.get(0))?)
    }

    pub fn playlist_tracks(&self, id: i64) -> Result<Vec<TrackInfo>> {
        let ids: Vec<i64> = {
            let c = self.db.read.lock();
            let mut st = c.prepare_cached(
                "SELECT track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
            )?;
            let rows = st.query_map(params![id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<i64>>>()?
        };
        self.present_by_ids(&ids)
    }

    pub fn add_to_playlist(&self, id: i64, track_ids: &[i64]) -> Result<()> {
        let mut c = self.db.write.lock();
        let tx = c.transaction()?;
        let start: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_items WHERE playlist_id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        {
            let mut st = tx.prepare("INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (?1, ?2, ?3)")?;
            for (i, t) in track_ids.iter().enumerate() {
                st.execute(params![id, start + i as i64, t])?;
            }
        }
        tx.execute("UPDATE playlists SET modified = ?1 WHERE id = ?2", params![now_ms(), id])?;
        tx.commit()?;
        Ok(())
    }

    /// Réécrit une playlist. `f` reçoit ses morceaux et, pour chacun, s'il
    /// est affiché : les positions de l'interface ne comptent pas les absents,
    /// qui gardent leur place.
    fn rewrite_playlist(&self, id: i64, f: impl FnOnce(&mut Vec<(i64, bool)>)) -> Result<()> {
        let mut c = self.db.write.lock();
        let tx = c.transaction()?;
        let mut items: Vec<(i64, bool)> = {
            let mut st = tx.prepare(
                "SELECT i.track_id, t.absent = 0 FROM playlist_items i JOIN tracks t ON t.id = i.track_id
                 WHERE i.playlist_id = ?1 ORDER BY i.position",
            )?;
            let rows = st.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        f(&mut items);
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![id])?;
        {
            let mut st = tx.prepare("INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (?1, ?2, ?3)")?;
            for (i, (t, _)) in items.iter().enumerate() {
                st.execute(params![id, i as i64, t])?;
            }
        }
        tx.execute("UPDATE playlists SET modified = ?1 WHERE id = ?2", params![now_ms(), id])?;
        tx.commit()?;
        Ok(())
    }

    /// Rang réel du `n`-ième morceau affiché.
    fn shown_rank(items: &[(i64, bool)], n: usize) -> Option<usize> {
        items.iter().enumerate().filter(|(_, (_, shown))| *shown).nth(n).map(|(i, _)| i)
    }

    /// Retire le morceau affiché au rang `position`, s'il s'agit bien de
    /// `track_id` : un second appui rapide ne retire pas le suivant.
    pub fn remove_from_playlist(&self, id: i64, position: u32, track_id: i64) -> Result<()> {
        self.rewrite_playlist(id, |v| {
            let rank = Self::shown_rank(v, position as usize);
            if let Some(i) = rank.filter(|i| v[*i].0 == track_id) {
                v.remove(i);
            }
        })
    }

    pub fn move_in_playlist(&self, id: i64, from: u32, to: u32) -> Result<()> {
        self.rewrite_playlist(id, |v| {
            let (from, to) = (from as usize, to as usize);
            let (Some(src), Some(_)) = (Self::shown_rank(v, from), Self::shown_rank(v, to)) else { return };
            let x = v.remove(src);
            // Devant le morceau affiché à ce rang, sinon après le dernier.
            let dest = Self::shown_rank(v, to).or_else(|| to.checked_sub(1).and_then(|n| Self::shown_rank(v, n)).map(|i| i + 1));
            v.insert(dest.unwrap_or(0), x);
        })
    }

    /// Exporte une liste au format M3U8 étendu (UTF-8). Les chemins sont
    /// relatifs au fichier lorsque c'est possible.
    pub fn export_m3u(&self, id: i64, dest: &str) -> Result<()> {
        let name = self.playlist_name(id)?;
        let tracks = self.playlist_tracks(id)?;
        let dest_dir = Path::new(dest).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut out = String::from("#EXTM3U\n");
        out.push_str(&format!("#PLAYLIST:{name}\n"));
        for t in tracks {
            out.push_str(&format!(
                "#EXTINF:{},{} - {}\n",
                t.duration_ms / 1000,
                t.artist,
                t.title
            ));
            let p = Path::new(&t.path);
            let shown = p
                .strip_prefix(&dest_dir)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_else(|_| t.path.clone());
            out.push_str(&shown);
            out.push('\n');
        }
        std::fs::write(dest, out)?;
        Ok(())
    }

    /// Importe un fichier M3U/M3U8. `name` : nom proposé, sauf si le fichier
    /// en contient un.
    pub fn import_m3u(&self, src: &str, name: Option<String>) -> Result<PlaylistImport> {
        let bytes = std::fs::read(src)?;
        let parsed = m3u::parse(&crate::demux::cue::decode_text(&bytes));
        let title = parsed.title.or(name).unwrap_or_else(|| crate::i18n::t("imported_playlist").into());
        let known: Vec<m3u::Known> = {
            let c = self.db.read.lock();
            let mut st = c.prepare(
                "SELECT id, path, artist, title, duration_ms FROM present_tracks ORDER BY path, cue_index",
            )?;
            let rows = st.query_map([], |r| {
                Ok(m3u::Known {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    artist: r.get(2)?,
                    title: r.get(3)?,
                    duration_ms: r.get(4)?,
                })
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let ids: Vec<i64> = m3u::resolve(&parsed.entries, &known).into_iter().flatten().collect();
        let id = if ids.is_empty() {
            None
        } else {
            let id = self.create_playlist(&title)?;
            self.add_to_playlist(id, &ids)?;
            Some(id)
        };
        Ok(PlaylistImport {
            id,
            name: title.trim().to_string(),
            found: ids.len() as u32,
            total: parsed.entries.len() as u32,
        })
    }

    // ------------------------------------------------------------------
    // Pochettes
    // ------------------------------------------------------------------

    /// Chemin d'un morceau représentatif pour une clé de pochette.
    pub fn art_source(&self, art_key: &str) -> Result<Option<String>> {
        let c = self.db.read.lock();
        Ok(c.query_row(
            "SELECT path FROM tracks WHERE art_key = ?1 ORDER BY absent, has_art DESC, disc_no, track_no LIMIT 1",
            params![art_key],
            |r| r.get(0),
        )
        .ok())
    }

    pub fn artwork(&self, art_key: &str, size: ArtSize) -> Result<Option<Vec<u8>>> {
        let Some(src) = self.art_source(art_key)? else { return Ok(None) };
        Ok(self.art.get(art_key, &src, size).map(|a| a.as_ref().clone()))
    }

    pub fn palette(&self, art_key: &str) -> Result<Option<ArtPalette>> {
        let Some(src) = self.art_source(art_key)? else { return Ok(None) };
        Ok(self.art.palette(art_key, &src))
    }
}

