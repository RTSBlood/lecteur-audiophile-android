//! Base SQLite de la bibliothèque (mode WAL, recherche plein texte FTS5).

use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;

/// Version 2 : colonne `hires` recalculée selon la règle Apple Music
/// (24 bits et 88,2 kHz au moins, ou DSD).
/// Version 3 : colonne `absent`. Un fichier disparu n'est plus effacé de la
/// base mais marqué absent : ses favoris, compteurs et playlists reviennent
/// avec lui. Les requêtes d'affichage lisent la vue `present_tracks`.
/// Version 4 : les morceaux sans album sont rangés sous le nom de leur
/// dossier, celui qui est affiché, et non sous son chemin.
const SCHEMA_VERSION: i32 = 4;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS tracks (
    id              INTEGER PRIMARY KEY,
    path            TEXT    NOT NULL,
    cue_index       INTEGER NOT NULL DEFAULT 0,
    folder          TEXT    NOT NULL,
    filename        TEXT    NOT NULL,
    title           TEXT    NOT NULL,
    artist          TEXT    NOT NULL DEFAULT '',
    album           TEXT    NOT NULL DEFAULT '',
    album_artist    TEXT    NOT NULL DEFAULT '',
    genre           TEXT    NOT NULL DEFAULT '',
    composer        TEXT    NOT NULL DEFAULT '',
    year            INTEGER NOT NULL DEFAULT 0,
    track_no        INTEGER NOT NULL DEFAULT 0,
    disc_no         INTEGER NOT NULL DEFAULT 0,
    duration_ms     INTEGER NOT NULL DEFAULT 0,
    start_ms        INTEGER NOT NULL DEFAULT 0,
    end_ms          INTEGER,
    codec           TEXT    NOT NULL DEFAULT '',
    codec_label     TEXT    NOT NULL DEFAULT '',
    container       TEXT    NOT NULL DEFAULT '',
    sample_rate     INTEGER NOT NULL DEFAULT 0,
    bits            INTEGER NOT NULL DEFAULT 0,
    bitrate         INTEGER NOT NULL DEFAULT 0,
    channels        INTEGER NOT NULL DEFAULT 2,
    channel_layout  TEXT    NOT NULL DEFAULT '',
    lossless        INTEGER NOT NULL DEFAULT 0,
    hires           INTEGER NOT NULL DEFAULT 0,
    immersive       TEXT    NOT NULL DEFAULT '',
    dsd             INTEGER NOT NULL DEFAULT 0,
    rg_track_gain   REAL,
    rg_track_peak   REAL,
    rg_album_gain   REAL,
    rg_album_peak   REAL,
    has_art         INTEGER NOT NULL DEFAULT 0,
    art_key         TEXT    NOT NULL DEFAULT '',
    has_lyrics      INTEGER NOT NULL DEFAULT 0,
    album_key       TEXT    NOT NULL DEFAULT '',
    sort_title      TEXT    NOT NULL DEFAULT '',
    sort_artist     TEXT    NOT NULL DEFAULT '',
    sort_album      TEXT    NOT NULL DEFAULT '',
    mtime           INTEGER NOT NULL DEFAULT 0,
    size            INTEGER NOT NULL DEFAULT 0,
    date_added      INTEGER NOT NULL DEFAULT 0,
    play_count      INTEGER NOT NULL DEFAULT 0,
    last_played     INTEGER,
    favorite        INTEGER NOT NULL DEFAULT 0,
    absent          INTEGER NOT NULL DEFAULT 0,
    UNIQUE(path, cue_index)
);
CREATE VIEW IF NOT EXISTS present_tracks AS SELECT * FROM tracks WHERE absent = 0;
CREATE INDEX IF NOT EXISTS idx_tracks_album_key ON tracks(album_key);
CREATE INDEX IF NOT EXISTS idx_tracks_art_key ON tracks(art_key);
CREATE INDEX IF NOT EXISTS idx_tracks_album_artist ON tracks(album_artist);
CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);
CREATE INDEX IF NOT EXISTS idx_tracks_folder ON tracks(folder);
CREATE INDEX IF NOT EXISTS idx_tracks_favorite ON tracks(favorite);
CREATE INDEX IF NOT EXISTS idx_tracks_last_played ON tracks(last_played);
CREATE INDEX IF NOT EXISTS idx_tracks_date_added ON tracks(date_added);
CREATE INDEX IF NOT EXISTS idx_tracks_sort_title ON tracks(sort_title);

CREATE VIRTUAL TABLE IF NOT EXISTS tracks_fts USING fts5(
    title, artist, album, album_artist, genre, composer, filename, folder,
    content='tracks', content_rowid='id',
    tokenize='unicode61 remove_diacritics 2',
    prefix='1 2 3'
);

CREATE TRIGGER IF NOT EXISTS tracks_ai AFTER INSERT ON tracks BEGIN
    INSERT INTO tracks_fts(rowid, title, artist, album, album_artist, genre, composer, filename, folder)
    VALUES (new.id, new.title, new.artist, new.album, new.album_artist, new.genre, new.composer, new.filename, new.folder);
END;
CREATE TRIGGER IF NOT EXISTS tracks_ad AFTER DELETE ON tracks BEGIN
    INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album, album_artist, genre, composer, filename, folder)
    VALUES ('delete', old.id, old.title, old.artist, old.album, old.album_artist, old.genre, old.composer, old.filename, old.folder);
END;
CREATE TRIGGER IF NOT EXISTS tracks_au AFTER UPDATE OF title, artist, album, album_artist, genre, composer, filename, folder ON tracks BEGIN
    INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album, album_artist, genre, composer, filename, folder)
    VALUES ('delete', old.id, old.title, old.artist, old.album, old.album_artist, old.genre, old.composer, old.filename, old.folder);
    INSERT INTO tracks_fts(rowid, title, artist, album, album_artist, genre, composer, filename, folder)
    VALUES (new.id, new.title, new.artist, new.album, new.album_artist, new.genre, new.composer, new.filename, new.folder);
END;

CREATE TABLE IF NOT EXISTS playlists (
    id          INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL,
    created     INTEGER NOT NULL,
    modified    INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_items (
    id          INTEGER PRIMARY KEY,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_playlist_items ON playlist_items(playlist_id, position);

CREATE TABLE IF NOT EXISTS history (
    id          INTEGER PRIMARY KEY,
    track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    played_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_history_played ON history(played_at);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS roots (
    path TEXT PRIMARY KEY
);
"#;

fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

/// Recalcule la colonne `hires` à partir des colonnes `lossless`, `bits`,
/// `sample_rate` et `dsd` avec la règle commune, sans nouvelle analyse des
/// fichiers. Renvoie le nombre de morceaux corrigés.
pub fn migrate_hires(conn: &mut Connection) -> Result<usize> {
    let tx = conn.transaction()?;
    let rows: Vec<(i64, bool, bool)> = {
        let mut st = tx.prepare("SELECT id, lossless, bits, sample_rate, dsd, hires FROM tracks")?;
        let it = st.query_map([], |r| {
            let lossless = r.get::<_, i64>(1)? != 0;
            let bits = r.get::<_, i64>(2)?.max(0) as u32;
            let rate = r.get::<_, i64>(3)?.max(0) as u32;
            let dsd = r.get::<_, i64>(4)? != 0;
            let old = r.get::<_, i64>(5)? != 0;
            Ok((r.get::<_, i64>(0)?, old, crate::audio::quality::is_hires_lossless(lossless, bits, rate, dsd)))
        })?;
        it.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut changed = 0;
    {
        let mut up = tx.prepare("UPDATE tracks SET hires = ?1 WHERE id = ?2")?;
        for (id, old, new) in rows {
            if old != new {
                up.execute(params![new as i64, id])?;
                changed += 1;
            }
        }
    }
    tx.commit()?;
    Ok(changed)
}

/// Ajoute la colonne `absent` à une base antérieure à la version 3. À faire
/// avant `SCHEMA`, dont la vue la lit. Sans effet sur une base neuve ou déjà
/// à jour.
fn migrate_absent(conn: &Connection) -> Result<()> {
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('tracks')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if !columns.is_empty() && !columns.iter().any(|c| c == "absent") {
        conn.execute("ALTER TABLE tracks ADD COLUMN absent INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}

/// Recalcule le rang des morceaux sans album (version 4).
fn migrate_folder_sort(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    let folders: Vec<String> = tx
        .prepare("SELECT DISTINCT folder FROM tracks WHERE album = ''")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut st = tx.prepare("UPDATE tracks SET sort_album = ?1 WHERE folder = ?2 AND album = ''")?;
        for f in folders {
            st.execute(params![crate::util::folder_sort_key(&f), f])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Reporte favori, écoutes et playlists du morceau `from` sur `to` (le même
/// enregistrement, sous un autre chemin), puis masque `from`. La ligne n'est
/// pas supprimée : son identifiant ne doit pas désigner un jour un autre
/// morceau.
pub fn merge_tracks(conn: &Connection, from: i64, to: i64) -> Result<()> {
    conn.execute(
        "UPDATE tracks SET
             favorite = MAX(favorite, (SELECT favorite FROM tracks WHERE id = ?1)),
             play_count = play_count + (SELECT play_count FROM tracks WHERE id = ?1),
             last_played = NULLIF(MAX(COALESCE(last_played, 0),
                 COALESCE((SELECT last_played FROM tracks WHERE id = ?1), 0)), 0),
             date_added = MIN(date_added, (SELECT date_added FROM tracks WHERE id = ?1))
         WHERE id = ?2",
        params![from, to],
    )?;
    // Une playlist qui contient déjà `to` ne le reçoit pas en double.
    conn.execute(
        "DELETE FROM playlist_items WHERE track_id = ?1
         AND playlist_id IN (SELECT playlist_id FROM playlist_items WHERE track_id = ?2)",
        params![from, to],
    )?;
    conn.execute("UPDATE playlist_items SET track_id = ?2 WHERE track_id = ?1", params![from, to])?;
    conn.execute("UPDATE history SET track_id = ?2 WHERE track_id = ?1", params![from, to])?;
    conn.execute(
        "UPDATE tracks SET absent = 1, favorite = 0, play_count = 0, last_played = NULL WHERE id = ?1",
        params![from],
    )?;
    Ok(())
}

/// Connexions : une pour les écritures (scanner, listes), une pour les
/// lectures de l'interface, afin que le scan ne fige jamais l'affichage.
pub struct Db {
    pub write: Arc<Mutex<Connection>>,
    pub read: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut w = Connection::open(path)?;
        configure(&w)?;
        let version: i32 = w.pragma_query_value(None, "user_version", |r| r.get(0))?;
        migrate_absent(&w)?;
        w.execute_batch(SCHEMA)?;
        if version < 2 {
            let n = migrate_hires(&mut w)?;
            if n > 0 {
                log::info!("migration : badge Hi-Res corrigé pour {n} morceaux");
            }
        }
        if version < 4 {
            migrate_folder_sort(&mut w)?;
        }
        if version < SCHEMA_VERSION {
            w.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        let r = Connection::open(path)?;
        configure(&r)?;
        Ok(Db {
            write: Arc::new(Mutex::new(w)),
            read: Mutex::new(r),
        })
    }

    pub fn kv(&self) -> KvStore {
        KvStore {
            conn: self.write.clone(),
        }
    }
}

/// Table de réglages clé → valeur.
#[derive(Clone)]
pub struct KvStore {
    conn: Arc<Mutex<Connection>>,
}

impl KvStore {
    pub fn get(&self, key: &str) -> Result<Option<String>> {
        let c = self.conn.lock();
        Ok(c
            .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        let c = self.conn.lock();
        c.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn set_many(&self, pairs: &[(&str, String)]) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?;
            for (k, v) in pairs {
                st.execute(params![k, v])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Base telle que la version 3.4.0 la laisse (schéma 2, sans `absent`).
    #[test]
    fn migration_d_une_base_3_4_0() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.sqlite");
        {
            let c = Connection::open(&path).unwrap();
            let old = SCHEMA
                .replace("    absent          INTEGER NOT NULL DEFAULT 0,\n", "")
                .replace("CREATE VIEW IF NOT EXISTS present_tracks AS SELECT * FROM tracks WHERE absent = 0;\n", "");
            assert!(!old.contains("absent"));
            c.execute_batch(&old).unwrap();
            c.execute_batch(
                "INSERT INTO tracks(id, path, folder, filename, title, favorite, play_count) VALUES (7, 'a', '/m/Les Démos', 'a', 'Été', 1, 3);
                 INSERT INTO playlists(id, name, created, modified) VALUES (1, 'p', 0, 0);
                 INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (1, 0, 7);
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        // Deux ouvertures : la migration ne s'applique qu'une fois.
        for _ in 0..2 {
            let db = Db::open(&path).unwrap();
            let c = db.read.lock();
            let row: (i64, i64, i64, i64) = c
                .query_row(
                    "SELECT id, favorite, play_count, (SELECT COUNT(*) FROM playlist_items) FROM present_tracks",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(row, (7, 1, 3, 1));
            let v: i32 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
            assert_eq!(v, SCHEMA_VERSION);
            let sort: String = c.query_row("SELECT sort_album FROM tracks", [], |r| r.get(0)).unwrap();
            assert_eq!(sort, "demos /m/Les Démos");
        }
    }

    #[test]
    fn fusion_de_deux_morceaux() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO tracks(id, path, folder, filename, title, favorite, play_count, last_played, date_added) VALUES
                 (1, 'a', '/', 'a', 'a', 1, 4, 50, 10), (2, 'b', '/', 'b', 'b', 0, 1, NULL, 90), (3, 'c', '/', 'c', 'c', 0, 0, NULL, 0);
             INSERT INTO playlists(id, name, created, modified) VALUES (1, 'p', 0, 0), (2, 'q', 0, 0);
             INSERT INTO playlist_items(playlist_id, position, track_id) VALUES (1, 0, 3), (1, 1, 1), (2, 0, 1), (2, 1, 2);
             INSERT INTO history(track_id, played_at) VALUES (1, 50);",
        )
        .unwrap();
        merge_tracks(&c, 1, 2).unwrap();
        let row = |id: i64| -> (i64, i64, Option<i64>, i64, i64) {
            c.query_row(
                "SELECT favorite, play_count, last_played, date_added, absent FROM tracks WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap()
        };
        assert_eq!(row(2), (1, 5, Some(50), 10, 0));
        assert_eq!(row(1), (0, 0, None, 10, 1));
        let list = |p: i64| -> Vec<i64> {
            let mut st = c.prepare("SELECT track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position").unwrap();
            let v = st.query_map(params![p], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
            v
        };
        assert_eq!(list(1), vec![3, 2]);
        assert_eq!(list(2), vec![2]);
        let h: i64 = c.query_row("SELECT track_id FROM history", [], |r| r.get(0)).unwrap();
        assert_eq!(h, 2);
    }

    #[test]
    fn migration_hires_sans_nouvelle_analyse() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let ins = |c: &Connection, path: &str, lossless: i64, bits: i64, rate: i64, dsd: i64, hires: i64| {
            c.execute(
                "INSERT INTO tracks(path, folder, filename, title, lossless, bits, sample_rate, dsd, hires)
                 VALUES (?1, '/', ?1, ?1, ?2, ?3, ?4, ?5, ?6)",
                params![path, lossless, bits, rate, dsd, hires],
            )
            .unwrap();
        };
        // Anciennes valeurs calculées avec l'ancienne règle (24 bits OU > 48 kHz).
        ins(&c, "24-48", 1, 24, 48_000, 0, 1);
        ins(&c, "24-88", 1, 24, 88_200, 0, 1);
        ins(&c, "16-96", 1, 16, 96_000, 0, 1);
        ins(&c, "16-44", 1, 16, 44_100, 0, 0);
        ins(&c, "dsd64", 1, 1, 2_822_400, 1, 1);
        ins(&c, "aac-96", 0, 0, 96_000, 0, 0);
        assert_eq!(migrate_hires(&mut c).unwrap(), 2);
        let hires = |c: &Connection, p: &str| -> i64 {
            c.query_row("SELECT hires FROM tracks WHERE path = ?1", params![p], |r| r.get(0)).unwrap()
        };
        assert_eq!(hires(&c, "24-48"), 0);
        assert_eq!(hires(&c, "24-88"), 1);
        assert_eq!(hires(&c, "16-96"), 0);
        assert_eq!(hires(&c, "16-44"), 0);
        assert_eq!(hires(&c, "dsd64"), 1);
        assert_eq!(hires(&c, "aac-96"), 0);
    }
}
