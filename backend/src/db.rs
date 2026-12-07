use std::path::{Path, PathBuf};

use r2d2::{Pool, PooledConnection};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{Connection, OptionalExtension};

use crate::error::{BackendError, BackendResult};

const CURRENT_SCHEMA_VERSION: i64 = 7;

#[derive(Debug, Clone)]
pub struct Db {
    db_path: PathBuf,
    pool: Pool<SqliteConnectionManager>,
}

impl Db {
    pub fn new(data_dir: impl AsRef<Path>) -> BackendResult<Self> {
        let data_dir = data_dir.as_ref();
        std::fs::create_dir_all(data_dir)?;

        let db_path = data_dir.join("backend.db");
        let manager = SqliteConnectionManager::file(&db_path);
        let pool = Pool::builder().max_size(8).build(manager).map_err(|err| {
            BackendError::Internal(format!("failed to create sqlite pool: {err}"))
        })?;
        let db = Self { db_path, pool };
        db.migrate()?;
        Ok(db)
    }

    pub fn connect(&self) -> BackendResult<PooledConnection<SqliteConnectionManager>> {
        let conn = self.pool.get().map_err(|err| {
            BackendError::Internal(format!("failed to get sqlite connection: {err}"))
        })?;
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            "#,
        )?;
        Ok(conn)
    }

    /// A connection of its own, outside the pool, for a holder that must never
    /// wait on the rest of the app (or make it wait).
    pub fn open_dedicated(&self) -> BackendResult<Connection> {
        let conn = Connection::open(&self.db_path)?;
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            "#,
        )?;
        Ok(conn)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.db_path
            .parent()
            .map_or_else(|| PathBuf::from("."), |p| p.to_path_buf())
    }

    fn migrate(&self) -> BackendResult<()> {
        let conn = self.connect()?;
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS usb_devices {USB_DEVICES_COLUMNS};"
        ))?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS tracks (
              id TEXT PRIMARY KEY,
              title TEXT NOT NULL,
              artist TEXT NOT NULL,
              album TEXT,
              track_number INTEGER,
              bpm REAL,
              tonality TEXT,
              file_path TEXT NOT NULL UNIQUE,
              file_size_bytes INTEGER,
              file_modified_at INTEGER,
              file_created_at INTEGER,
              format_ext TEXT,
              sample_rate_hz INTEGER,
              bit_depth INTEGER,
              bitrate_kbps INTEGER,
              disc_number INTEGER,
              subtitle TEXT,
              comment TEXT,
              isrc TEXT,
              release_year INTEGER,
              release_date TEXT,
              recorded_date TEXT,
              duration_ms INTEGER,
              artwork_path TEXT,
              waveform_peaks_path TEXT,
              title_for_search TEXT,
              kuvo_delivery_comment TEXT,
              dj_play_count INTEGER,
              rating INTEGER,
              color_id INTEGER,
              artist_id_lyricist INTEGER,
              artist_id_original_artist INTEGER,
              artist_id_remixer INTEGER,
              artist_id_composer INTEGER,
              genre_id INTEGER,
              label_id INTEGER,
              match_fingerprint TEXT,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS track_cues (
              id TEXT PRIMARY KEY,
              track_id TEXT NOT NULL,
              position_ms INTEGER NOT NULL,
              color_id INTEGER,
              name TEXT,
              sort_order INTEGER NOT NULL DEFAULT 0,
              is_playback_start INTEGER NOT NULL DEFAULT 0,
              is_memory INTEGER NOT NULL DEFAULT 0,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL,
              FOREIGN KEY(track_id) REFERENCES tracks(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS playlists (
              id TEXT PRIMARY KEY,
              name TEXT NOT NULL,
              source TEXT NOT NULL,
              last_exported_at TEXT,
              last_exported_usb_root TEXT,
              last_exported_track_count INTEGER,
              last_exported_usb_name TEXT,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlist_folders (
              id TEXT PRIMARY KEY,
              name TEXT NOT NULL,
              parent_id TEXT,
              sort_order INTEGER,
              collapsed INTEGER NOT NULL DEFAULT 0,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlist_tracks (
              id TEXT PRIMARY KEY,
              playlist_id TEXT NOT NULL,
              track_id TEXT NOT NULL,
              position INTEGER NOT NULL,
              added_at TEXT NOT NULL,
              FOREIGN KEY(playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
              FOREIGN KEY(track_id) REFERENCES tracks(id) ON DELETE CASCADE,
              UNIQUE(playlist_id, position)
            );

            CREATE TABLE IF NOT EXISTS track_usb_links (
              id TEXT PRIMARY KEY,
              track_id TEXT NOT NULL,
              usb_device_id TEXT NOT NULL,
              usb_file_path TEXT NOT NULL,
              first_seen_at TEXT NOT NULL,
              last_seen_at TEXT NOT NULL,
              FOREIGN KEY(track_id) REFERENCES tracks(id) ON DELETE CASCADE,
              FOREIGN KEY(usb_device_id) REFERENCES usb_devices(id) ON DELETE CASCADE,
              UNIQUE(usb_device_id, usb_file_path)
            );

            CREATE TABLE IF NOT EXISTS usb_device_exports (
              id TEXT PRIMARY KEY,
              usb_device_id TEXT NOT NULL,
              playlist_id TEXT,
              playlist_name TEXT NOT NULL,
              exported_at TEXT NOT NULL,
              track_count INTEGER NOT NULL,
              track_fingerprints TEXT NOT NULL,
              created_at TEXT NOT NULL,
              FOREIGN KEY(usb_device_id) REFERENCES usb_devices(id) ON DELETE CASCADE,
              FOREIGN KEY(playlist_id) REFERENCES playlists(id) ON DELETE SET NULL
            );

            -- Extra files of a track in another format (service::transcode).
            -- No foreign key: when a track row goes away, the transcode's
            -- file must be deleted too, so `sweep_orphan_transcodes` finds
            -- these rows, removes the files, then the rows.
            CREATE TABLE IF NOT EXISTS track_transcodes (
              track_id TEXT NOT NULL,
              format TEXT NOT NULL,
              file_path TEXT NOT NULL,
              file_size_bytes INTEGER NOT NULL,
              sample_rate_hz INTEGER,
              bit_depth INTEGER,
              bitrate_kbps INTEGER,
              duration_ms INTEGER,
              offset_ms REAL NOT NULL DEFAULT 0,
              source_size_bytes INTEGER,
              source_modified_at INTEGER,
              created_at TEXT NOT NULL,
              PRIMARY KEY (track_id, format)
            );

            -- Each track's masterContentId on USBs (service::export): its id,
            -- or `<id>:<format>` for a transcode, kept so a track keeps its
            -- number across exports and repairs.
            CREATE TABLE IF NOT EXISTS track_export_identity (
              track_id TEXT PRIMARY KEY,
              master_content_id INTEGER NOT NULL UNIQUE,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS data_migrations (
              id TEXT PRIMARY KEY,
              applied_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS schema_version (
              id INTEGER PRIMARY KEY CHECK (id = 1),
              version INTEGER NOT NULL,
              updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_tracks_title_artist_album
              ON tracks (title, artist, album);
            CREATE INDEX IF NOT EXISTS idx_playlist_tracks_playlist
              ON playlist_tracks (playlist_id, position);
            CREATE INDEX IF NOT EXISTS idx_playlist_tracks_track
              ON playlist_tracks (track_id);
            CREATE INDEX IF NOT EXISTS idx_usb_devices_last_seen
              ON usb_devices (last_seen_at DESC);
            CREATE INDEX IF NOT EXISTS idx_track_usb_links_track
              ON track_usb_links (track_id);
            CREATE INDEX IF NOT EXISTS idx_track_usb_links_device
              ON track_usb_links (usb_device_id);
            CREATE INDEX IF NOT EXISTS idx_usb_device_exports_device
              ON usb_device_exports (usb_device_id, exported_at DESC);
            CREATE INDEX IF NOT EXISTS idx_track_cues_track
              ON track_cues (track_id, sort_order);
            "#,
        )?;

        rename_legacy_rekordbox_names(&conn)?;
        ensure_tracks_column(&conn, "track_number", "INTEGER")?;
        ensure_tracks_column(&conn, "waveform_peaks_path", "TEXT")?;
        ensure_tracks_column(&conn, "match_fingerprint", "TEXT")?;
        ensure_tracks_column(&conn, "format_ext", "TEXT")?;
        ensure_tracks_column(&conn, "sample_rate_hz", "INTEGER")?;
        ensure_tracks_column(&conn, "bit_depth", "INTEGER")?;
        ensure_tracks_column(&conn, "bitrate_kbps", "INTEGER")?;
        ensure_tracks_column(&conn, "duration_ms", "INTEGER")?;
        ensure_tracks_column(&conn, "title_for_search", "TEXT")?;
        ensure_tracks_column(&conn, "kuvo_delivery_comment", "TEXT")?;
        ensure_tracks_column(&conn, "dj_play_count", "INTEGER")?;
        ensure_tracks_column(&conn, "rating", "INTEGER")?;
        ensure_tracks_column(&conn, "color_id", "INTEGER")?;
        ensure_tracks_column(&conn, "artist_id_lyricist", "INTEGER")?;
        ensure_tracks_column(&conn, "artist_id_original_artist", "INTEGER")?;
        ensure_tracks_column(&conn, "artist_id_remixer", "INTEGER")?;
        ensure_tracks_column(&conn, "artist_id_composer", "INTEGER")?;
        ensure_tracks_column(&conn, "genre_id", "INTEGER")?;
        ensure_tracks_column(&conn, "label_id", "INTEGER")?;
        ensure_tracks_column(&conn, "bpm_analyzer", "TEXT")?;
        ensure_tracks_column(&conn, "first_beat_ms", "INTEGER")?;
        ensure_tracks_column(&conn, "first_beat_ms_source", "TEXT")?;
        ensure_tracks_column(&conn, "genre", "TEXT")?;
        ensure_tracks_column(&conn, "rekordbox_db_source", "INTEGER NOT NULL DEFAULT 0")?;
        ensure_tracks_column(&conn, "mixxx_db_source", "INTEGER NOT NULL DEFAULT 0")?;
        ensure_tracks_column(&conn, "wav_extensible_kind", "TEXT")?;
        ensure_tracks_column(&conn, "tonality_source", "TEXT")?;
        ensure_tracks_column(&conn, "genre_source", "TEXT")?;
        ensure_tracks_column(&conn, "release_date_source", "TEXT")?;
        ensure_tracks_column(&conn, "file_created_at", "INTEGER")?;
        ensure_tracks_column(&conn, "cue_source", "TEXT")?;
        ensure_tracks_column(&conn, "loudness_lufs", "REAL")?;
        ensure_tracks_column(&conn, "peak_dbfs", "REAL")?;
        ensure_playlists_column(&conn, "last_exported_at", "TEXT")?;
        ensure_playlists_column(&conn, "last_exported_usb_root", "TEXT")?;
        ensure_playlists_column(&conn, "last_exported_track_count", "INTEGER")?;
        ensure_playlists_column(&conn, "last_exported_usb_name", "TEXT")?;
        ensure_playlists_column(&conn, "import_source", "TEXT")?;
        ensure_playlists_column(&conn, "sort_order", "INTEGER")?;
        ensure_playlists_column(&conn, "folder_id", "TEXT")?;
        ensure_track_cues_column(&conn, "is_playback_start", "INTEGER NOT NULL DEFAULT 0")?;
        ensure_track_cues_column(&conn, "is_memory", "INTEGER NOT NULL DEFAULT 0")?;
        conn.execute_batch(
            r#"
            CREATE INDEX IF NOT EXISTS idx_tracks_match_fingerprint
              ON tracks (match_fingerprint);
            "#,
        )?;
        store_file_modified_at_as_integer(&conn)?;
        key_usb_devices_by_drive_name(&conn)?;
        conn.execute_batch(
            r#"
            CREATE UNIQUE INDEX IF NOT EXISTS idx_usb_devices_unnamed_path
              ON usb_devices (root_path_key) WHERE name_slug IS NULL;
            "#,
        )?;
        // Counts every change to `tracks`, whichever command makes it: the
        // built library list is reused while it stays the same.
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS tracks_revision (
              id INTEGER PRIMARY KEY CHECK (id = 0),
              revision INTEGER NOT NULL
            );
            INSERT OR IGNORE INTO tracks_revision (id, revision) VALUES (0, 0);
            CREATE TRIGGER IF NOT EXISTS tracks_revision_insert AFTER INSERT ON tracks
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            CREATE TRIGGER IF NOT EXISTS tracks_revision_update AFTER UPDATE ON tracks
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            CREATE TRIGGER IF NOT EXISTS tracks_revision_delete AFTER DELETE ON tracks
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            "#,
        )?;
        // The other places a track's file is found: byte-identical copies
        // (service::track_copies). A track is its audio, not one path.
        // `file_path` is never also a `tracks.file_path`. A copy changes
        // where the library shows a track, so it moves the revision too.
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS track_file_copies (
              file_path TEXT PRIMARY KEY,
              track_id TEXT NOT NULL,
              file_size_bytes INTEGER NOT NULL,
              file_modified_at INTEGER,
              content_hash TEXT NOT NULL,
              rekordbox_db_source INTEGER NOT NULL DEFAULT 0,
              mixxx_db_source INTEGER NOT NULL DEFAULT 0,
              found_at TEXT NOT NULL,
              FOREIGN KEY(track_id) REFERENCES tracks(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_track_file_copies_track
              ON track_file_copies (track_id);
            CREATE TRIGGER IF NOT EXISTS track_file_copies_revision_insert
              AFTER INSERT ON track_file_copies
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            CREATE TRIGGER IF NOT EXISTS track_file_copies_revision_update
              AFTER UPDATE ON track_file_copies
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            CREATE TRIGGER IF NOT EXISTS track_file_copies_revision_delete
              AFTER DELETE ON track_file_copies
              BEGIN UPDATE tracks_revision SET revision = revision + 1; END;
            "#,
        )?;
        set_schema_version(&conn, CURRENT_SCHEMA_VERSION)?;

        Ok(())
    }
}

/// Allowed column names for dynamic ALTER TABLE. Prevents SQL injection if
/// callers ever pass user-controlled strings (currently all literal).
const ALLOWED_TRACK_COLUMNS: &[&str] = &[
    "track_number",
    "match_fingerprint",
    "waveform_peaks_path",
    "format_ext",
    "sample_rate_hz",
    "bit_depth",
    "bitrate_kbps",
    "duration_ms",
    "title_for_search",
    "kuvo_delivery_comment",
    "dj_play_count",
    "rating",
    "color_id",
    "artist_id_lyricist",
    "artist_id_original_artist",
    "artist_id_remixer",
    "artist_id_composer",
    "genre_id",
    "label_id",
    "bpm_analyzer",
    "first_beat_ms",
    "first_beat_ms_source",
    "genre",
    "rekordbox_db_source",
    "mixxx_db_source",
    "wav_extensible_kind",
    "tonality_source",
    "genre_source",
    "release_date_source",
    "file_created_at",
    "cue_source",
    "loudness_lufs",
    "peak_dbfs",
];
const ALLOWED_PLAYLIST_COLUMNS: &[&str] = &[
    "last_exported_at",
    "last_exported_usb_root",
    "last_exported_track_count",
    "last_exported_usb_name",
    "import_source",
    "sort_order",
    "folder_id",
];

const ALLOWED_TRACK_CUES_COLUMNS: &[&str] = &["is_playback_start", "is_memory"];

const ALLOWED_USB_DRIVE_NAMES_COLUMNS: &[&str] = &["last_export_at", "total_bytes"];

fn ensure_tracks_column(
    conn: &Connection,
    column_name: &str,
    definition: &str,
) -> BackendResult<()> {
    ensure_column(
        conn,
        "tracks",
        ALLOWED_TRACK_COLUMNS,
        column_name,
        definition,
    )
}

fn ensure_playlists_column(
    conn: &Connection,
    column_name: &str,
    definition: &str,
) -> BackendResult<()> {
    ensure_column(
        conn,
        "playlists",
        ALLOWED_PLAYLIST_COLUMNS,
        column_name,
        definition,
    )
}

fn ensure_track_cues_column(
    conn: &Connection,
    column_name: &str,
    definition: &str,
) -> BackendResult<()> {
    ensure_column(
        conn,
        "track_cues",
        ALLOWED_TRACK_CUES_COLUMNS,
        column_name,
        definition,
    )
}

fn ensure_usb_drive_names_column(
    conn: &Connection,
    column_name: &str,
    definition: &str,
) -> BackendResult<()> {
    ensure_column(
        conn,
        "usb_drive_names",
        ALLOWED_USB_DRIVE_NAMES_COLUMNS,
        column_name,
        definition,
    )
}

/// Idempotent `ALTER TABLE {table} ADD COLUMN`, gated on `allowed`.
fn ensure_column(
    conn: &Connection,
    table: &str,
    allowed: &[&str],
    column_name: &str,
    definition: &str,
) -> BackendResult<()> {
    if !allowed.contains(&column_name) {
        return Err(crate::error::BackendError::Internal(format!(
            "ensure_{table}_column: column '{column_name}' not in allowlist"
        )));
    }

    if has_column(conn, table, column_name)? {
        return Ok(());
    }

    let sql = format!("ALTER TABLE {table} ADD COLUMN {column_name} {definition}");
    conn.execute_batch(&sql)?;
    Ok(())
}

/// Schema v3 renamed the rekordbox library's "master DB" names: the
/// `tracks.master_db_source` column and the chip's stored on/off setting.
/// Both steps are no-ops once done, and on a fresh database.
fn rename_legacy_rekordbox_names(conn: &Connection) -> BackendResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(tracks)")?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    let has = |name: &str| columns.iter().any(|c| c.eq_ignore_ascii_case(name));
    if has("master_db_source") && !has("rekordbox_db_source") {
        conn.execute_batch(
            "ALTER TABLE tracks RENAME COLUMN master_db_source TO rekordbox_db_source",
        )?;
    }
    conn.execute(
        "UPDATE OR IGNORE app_settings SET key = 'ui_rekordbox_db_enabled_v1'
         WHERE key = 'ui_master_db_enabled_v1'",
        [],
    )?;
    conn.execute(
        "DELETE FROM app_settings WHERE key = 'ui_master_db_enabled_v1'",
        [],
    )?;
    Ok(())
}

/// Schema v4: `tracks.file_modified_at` (the file's Unix seconds) is an
/// `INTEGER` column. Before, it was `TEXT`, and SQLite keeps whatever goes
/// into a `TEXT` column as text, so the column's declared type has to
/// change. SQLite can't change a column's type in place, so this rebuilds
/// `tracks` the way SQLite's docs describe ("Making Other Kinds Of Table
/// Schema Changes"): a copy made from the table's own current definition with
/// only that column's type changed, so every other column, index and row
/// stays exactly as it was. A no-op once done, and on a fresh database.
fn store_file_modified_at_as_integer(conn: &Connection) -> BackendResult<()> {
    let declared_type: Option<String> = conn
        .prepare("SELECT type FROM pragma_table_info('tracks') WHERE name = 'file_modified_at'")?
        .query_row([], |row| row.get(0))
        .optional()?;
    if !declared_type.is_some_and(|t| t.eq_ignore_ascii_case("TEXT")) {
        return Ok(());
    }

    let table_sql: String = conn.query_row(
        "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'tracks'",
        [],
        |row| row.get(0),
    )?;
    let new_table_sql = rebuilt_tracks_sql(&table_sql).ok_or_else(|| {
        BackendError::Internal(format!(
            "schema v4: unexpected tracks definition, not rebuilding: {table_sql}"
        ))
    })?;
    let index_sql = conn
        .prepare(
            "SELECT sql FROM sqlite_schema
             WHERE type = 'index' AND tbl_name = 'tracks' AND sql IS NOT NULL",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    // Dropping the old table would otherwise cascade-delete every cue,
    // playlist entry and USB link pointing at it. This pragma is ignored
    // inside a transaction, so it is set before and restored after.
    conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    let result = (|| -> BackendResult<()> {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(&new_table_sql)?;
        tx.execute_batch(
            "INSERT INTO tracks_v4 SELECT * FROM tracks;
             UPDATE tracks_v4 SET file_modified_at = NULL
               WHERE typeof(file_modified_at) NOT IN ('integer', 'null');
             DROP TABLE tracks;
             ALTER TABLE tracks_v4 RENAME TO tracks;",
        )?;
        for sql in &index_sql {
            tx.execute_batch(sql)?;
        }
        let broken_links: i64 =
            tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if broken_links > 0 {
            return Err(BackendError::Internal(format!(
                "schema v4: tracks rebuild would break {broken_links} foreign key(s)"
            )));
        }
        tx.commit()?;
        Ok(())
    })();
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    result
}

/// `tracks`' `CREATE TABLE` text as `tracks_v4` with `file_modified_at` as
/// `INTEGER`, or `None` if that column isn't declared exactly once as
/// `file_modified_at TEXT`. Everything from the column list on is kept as is;
/// the name before it may be quoted (SQLite quotes it after a rename).
fn rebuilt_tracks_sql(table_sql: &str) -> Option<String> {
    let body = &table_sql[table_sql.find('(')?..];
    let old_column = "file_modified_at TEXT";
    if body.matches(old_column).count() != 1 {
        return None;
    }
    Some(format!(
        "CREATE TABLE tracks_v4 {}",
        body.replacen(old_column, "file_modified_at INTEGER", 1)
    ))
}

/// The drive-name registry (`usb::identity`): one row per name in use, keyed
/// by its slug since that is the drive's cache/backup key. Unlike
/// `usb_devices.label` it isn't tied to a mount path, so two drives that the
/// OS mounts at the same path still can't end up with the same name. Seeded
/// once, from the names `usb_devices` held before the registry existed.
///
/// `last_export_at` / `total_bytes` tell a drive apart from a copy carrying
/// the same name marker (see `BackendService::check_drive_identity`).
/// `last_export_at` starts from this computer's export history.
fn create_usb_drive_names(conn: &Connection) -> BackendResult<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'usb_drive_names')",
        [],
        |row| row.get(0),
    )?;
    let tx = conn.unchecked_transaction()?;
    let backfill_exports = if exists {
        let had_last_export = has_column(&tx, "usb_drive_names", "last_export_at")?;
        ensure_usb_drive_names_column(&tx, "last_export_at", "TEXT")?;
        ensure_usb_drive_names_column(&tx, "total_bytes", "INTEGER")?;
        !had_last_export
    } else {
        tx.execute_batch(
            "CREATE TABLE usb_drive_names (
               slug TEXT PRIMARY KEY,
               name TEXT NOT NULL,
               last_seen_at TEXT NOT NULL,
               last_export_at TEXT,
               total_bytes INTEGER
             );",
        )?;
        let labels: Vec<(String, String)> = tx
            .prepare(
                "SELECT label, last_seen_at FROM usb_devices
                 WHERE deleted_at IS NULL AND label IS NOT NULL AND TRIM(label) != ''
                 ORDER BY last_seen_at",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (label, last_seen_at) in labels {
            let name = label.trim();
            tx.execute(
                "INSERT OR REPLACE INTO usb_drive_names (slug, name, last_seen_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![crate::service::usb::identity::slug(name), name, last_seen_at],
            )?;
        }
        true
    };

    if backfill_exports {
        // `usb_device_exports.exported_at` is the same string the export
        // wrote into the drive's export log.
        let exports: Vec<(String, String)> = tx
            .prepare(
                "SELECT d.label, e.exported_at FROM usb_device_exports e
                 JOIN usb_devices d ON d.id = e.usb_device_id
                 WHERE d.label IS NOT NULL AND TRIM(d.label) != ''
                 ORDER BY e.created_at",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut latest = std::collections::HashMap::new();
        for (label, exported_at) in exports {
            latest.insert(
                crate::service::usb::identity::slug(label.trim()),
                exported_at,
            );
        }
        for (slug, exported_at) in latest {
            tx.execute(
                "UPDATE usb_drive_names SET last_export_at = ?1 WHERE slug = ?2",
                rusqlite::params![exported_at, slug],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// `usb_devices`: the drives this computer knows. A named drive is one row,
/// found by its name (`name_slug`, `usb::identity::slug`) wherever it mounts;
/// `root_path` is where it was last seen. An unnamed drive is known only by
/// its mount path, one row per path (`idx_usb_devices_unnamed_path`). A row
/// with `deleted_at` is a forgotten drive's path: links and name gone, kept
/// so the path still counts as removable media
/// (`usb::identity::all_usb_device_root_paths`).
const USB_DEVICES_COLUMNS: &str = "(
  id TEXT PRIMARY KEY,
  root_path TEXT NOT NULL,
  root_path_key TEXT NOT NULL,
  label TEXT,
  name_slug TEXT UNIQUE,
  last_export_at TEXT,
  total_bytes INTEGER,
  mounted INTEGER NOT NULL DEFAULT 0,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT NOT NULL,
  deleted_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
)";

/// Schema v6: `usb_devices` was one row per mount path, and drive names lived
/// in a separate `usb_drive_names` registry. Sticks that mount at the same
/// path (one drive letter on Windows, one volume label on Linux) shared a row
/// and its USB links, and a stick seen at two paths had two. Now a named
/// drive is one row holding its name, last export and size, found by name.
///
/// Each registered name goes to the live row last labelled with it; the
/// drive's other live rows hand it their links and exports (the newest row's
/// link wins where both link the same file) and are kept as forgotten paths.
/// Every other row is unnamed. Rows removed from the list stay as they were
/// (their links go in `0.6.7-forget-removed-usb-drives`). A no-op once done,
/// and on a fresh database.
fn key_usb_devices_by_drive_name(conn: &Connection) -> BackendResult<()> {
    if has_column(conn, "usb_devices", "name_slug")? {
        return Ok(());
    }
    // A database from before the registry gets it first.
    create_usb_drive_names(conn)?;

    // Dropping the old table would otherwise cascade-delete every USB link
    // and export record. Ignored inside a transaction, so set around it.
    conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    let result = (|| -> BackendResult<()> {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(&format!(
            "CREATE TABLE usb_devices_v6 {USB_DEVICES_COLUMNS};
             INSERT INTO usb_devices_v6 (id, root_path, root_path_key, mounted, first_seen_at,
                                         last_seen_at, deleted_at, created_at, updated_at)
               SELECT id, root_path, root_path_key, mounted, first_seen_at, last_seen_at,
                      deleted_at, created_at, updated_at
               FROM usb_devices;"
        ))?;
        let labelled: Vec<(String, String)> = tx
            .prepare(
                "SELECT id, label FROM usb_devices
                 WHERE deleted_at IS NULL AND label IS NOT NULL
                 ORDER BY last_seen_at DESC",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let registry: Vec<(String, String, Option<String>, Option<i64>)> = tx
            .prepare("SELECT slug, name, last_export_at, total_bytes FROM usb_drive_names")?
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        let now = crate::service::now();
        for (slug, name, last_export_at, total_bytes) in registry {
            let mut rows = labelled
                .iter()
                .filter(|(_, label)| crate::service::usb::identity::slug(label.trim()) == slug)
                .map(|(id, _)| id);
            let Some(drive) = rows.next() else {
                continue;
            };
            tx.execute(
                "UPDATE usb_devices_v6
                 SET name_slug = ?1, label = ?2, last_export_at = ?3, total_bytes = ?4
                 WHERE id = ?5",
                rusqlite::params![slug, name, last_export_at, total_bytes, drive],
            )?;
            for other in rows {
                tx.execute(
                    "UPDATE OR IGNORE track_usb_links SET usb_device_id = ?1 WHERE usb_device_id = ?2",
                    rusqlite::params![drive, other],
                )?;
                tx.execute(
                    "DELETE FROM track_usb_links WHERE usb_device_id = ?1",
                    rusqlite::params![other],
                )?;
                tx.execute(
                    "UPDATE usb_device_exports SET usb_device_id = ?1 WHERE usb_device_id = ?2",
                    rusqlite::params![drive, other],
                )?;
                tx.execute(
                    "UPDATE usb_devices_v6 SET deleted_at = ?1, mounted = 0 WHERE id = ?2",
                    rusqlite::params![now, other],
                )?;
            }
        }
        tx.execute_batch(
            "DROP TABLE usb_devices;
             ALTER TABLE usb_devices_v6 RENAME TO usb_devices;
             DROP TABLE usb_drive_names;
             CREATE INDEX IF NOT EXISTS idx_usb_devices_last_seen
               ON usb_devices (last_seen_at DESC);",
        )?;
        let broken_links: i64 =
            tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if broken_links > 0 {
            return Err(BackendError::Internal(format!(
                "schema v6: usb_devices rebuild would break {broken_links} foreign key(s)"
            )));
        }
        tx.commit()?;
        Ok(())
    })();
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    result
}

fn has_column(conn: &Connection, table: &str, column_name: &str) -> BackendResult<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for col in columns {
        if col?.eq_ignore_ascii_case(column_name) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn set_schema_version(conn: &Connection, version: i64) -> BackendResult<()> {
    conn.execute(
        r#"
        INSERT INTO schema_version (id, version, updated_at)
        VALUES (1, ?1, datetime('now'))
        ON CONFLICT(id) DO UPDATE SET
          version = CASE
            WHEN excluded.version > schema_version.version THEN excluded.version
            ELSE schema_version.version
          END,
          updated_at = CASE
            WHEN excluded.version > schema_version.version THEN datetime('now')
            ELSE schema_version.updated_at
          END
        "#,
        rusqlite::params![version],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CURRENT_SCHEMA_VERSION, Db, ensure_tracks_column};
    use rusqlite::Connection;

    #[test]
    fn every_change_to_tracks_moves_the_revision() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::new(dir.path()).unwrap();
        let conn = db.connect().unwrap();
        let revision = || -> i64 {
            conn.query_row("SELECT revision FROM tracks_revision", [], |row| row.get(0))
                .unwrap()
        };
        let start = revision();
        conn.execute(
            "INSERT INTO tracks (id, title, artist, file_path, created_at, updated_at) \
             VALUES ('t1', 'Song', 'Artist', '/music/a.mp3', 'now', 'now')",
            [],
        )
        .unwrap();
        let inserted = revision();
        assert!(inserted > start);
        conn.execute("UPDATE tracks SET bpm = 174 WHERE id = 't1'", [])
            .unwrap();
        let updated = revision();
        assert!(updated > inserted);
        conn.execute("DELETE FROM tracks WHERE id = 't1'", [])
            .unwrap();
        assert!(revision() > updated);
        // Migrating again keeps the count.
        drop(conn);
        let again = Db::new(dir.path()).unwrap();
        let count: i64 = again
            .connect()
            .unwrap()
            .query_row("SELECT revision FROM tracks_revision", [], |row| row.get(0))
            .unwrap();
        assert!(count > updated);
    }

    #[test]
    fn migrate_sets_schema_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::new(dir.path()).expect("db init");
        let conn = db.connect().expect("db connect");
        let version: i64 = conn
            .query_row(
                "SELECT version FROM schema_version WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .expect("schema_version row");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn migrate_renames_legacy_master_db_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let db = Db::new(dir.path()).expect("db init");
            let conn = db.connect().expect("db connect");
            // Put the database back in its pre-v3 shape.
            conn.execute_batch(
                r#"
                ALTER TABLE tracks RENAME COLUMN rekordbox_db_source TO master_db_source;
                INSERT INTO tracks (id, title, artist, file_path, created_at, updated_at,
                                    master_db_source)
                  VALUES ('t1', 'T', 'A', '/m/a.mp3', 'now', 'now', 1);
                INSERT INTO app_settings (key, value, updated_at)
                  VALUES ('ui_master_db_enabled_v1', 'false', 'now');
                "#,
            )
            .expect("downgrade schema");
        }

        let db = Db::new(dir.path()).expect("db reopen");
        let conn = db.connect().expect("db connect");
        let source: i64 = conn
            .query_row(
                "SELECT rekordbox_db_source FROM tracks WHERE id = 't1'",
                [],
                |row| row.get(0),
            )
            .expect("renamed column keeps its value");
        assert_eq!(source, 1);
        let setting: String = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'ui_rekordbox_db_enabled_v1'",
                [],
                |row| row.get(0),
            )
            .expect("setting moved to the new key");
        assert_eq!(setting, "false");
        let legacy: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM app_settings WHERE key = 'ui_master_db_enabled_v1'",
                [],
                |row| row.get(0),
            )
            .expect("count legacy setting");
        assert_eq!(legacy, 0);
    }

    fn column_type(conn: &Connection, table: &str, column: &str) -> String {
        conn.query_row(
            "SELECT type FROM pragma_table_info(?1) WHERE name = ?2",
            [table, column],
            |row| row.get(0),
        )
        .expect("column type")
    }

    #[test]
    fn migrate_stores_file_modified_at_as_integer_and_keeps_linked_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let index_count = |conn: &Connection| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'index' AND tbl_name = 'tracks'",
                [],
                |row| row.get(0),
            )
            .expect("count indexes")
        };
        let indexes_before;
        let columns_before: Vec<String>;
        {
            let db = Db::new(dir.path()).expect("db init");
            let conn = db.connect().expect("db connect");
            indexes_before = index_count(&conn);
            // Put `tracks` back in its pre-v4 shape: the column declared TEXT.
            let sql: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'tracks'",
                    [],
                    |row| row.get(0),
                )
                .expect("tracks sql");
            let old_sql = sql
                .replacen("CREATE TABLE tracks", "CREATE TABLE tracks_old", 1)
                .replacen("file_modified_at INTEGER", "file_modified_at TEXT", 1);
            conn.execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 {old_sql};
                 DROP TABLE tracks;
                 ALTER TABLE tracks_old RENAME TO tracks;
                 CREATE INDEX idx_tracks_title_artist_album ON tracks (title, artist, album);
                 CREATE INDEX idx_tracks_match_fingerprint ON tracks (match_fingerprint);
                 PRAGMA foreign_keys = ON;
                 UPDATE schema_version SET version = 3;"
            ))
            .expect("downgrade tracks");
            assert_eq!(column_type(&conn, "tracks", "file_modified_at"), "TEXT");
            columns_before = conn
                .prepare("SELECT name FROM pragma_table_info('tracks')")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            conn.execute_batch(
                r#"
                INSERT INTO tracks (id, title, artist, file_path, file_modified_at,
                                    created_at, updated_at)
                  VALUES ('t1', 'T1', 'A', '/m/a.mp3', 1714521600, 'now', 'now'),
                         ('t2', 'T2', 'A', '/m/b.mp3', 'not a number', 'now', 'now'),
                         ('t3', 'T3', 'A', '/m/c.mp3', NULL, 'now', 'now');
                INSERT INTO track_cues (id, track_id, position_ms, created_at, updated_at)
                  VALUES ('c1', 't1', 1000, 'now', 'now');
                INSERT INTO playlists (id, name, source, created_at, updated_at)
                  VALUES ('p1', 'Set', 'app', 'now', 'now');
                INSERT INTO playlist_tracks (id, playlist_id, track_id, position, added_at)
                  VALUES ('pt1', 'p1', 't1', 0, 'now');
                INSERT INTO usb_devices (id, root_path, root_path_key, first_seen_at,
                                         last_seen_at, created_at, updated_at)
                  VALUES ('u1', '/media/stick', '/media/stick', 'now', 'now', 'now', 'now');
                INSERT INTO track_usb_links (id, track_id, usb_device_id, usb_file_path,
                                             first_seen_at, last_seen_at)
                  VALUES ('l1', 't1', 'u1', '/Contents/a.mp3', 'now', 'now');
                "#,
            )
            .expect("seed rows");
            let stored: String = conn
                .query_row(
                    "SELECT typeof(file_modified_at) FROM tracks WHERE id = 't1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(stored, "text", "a TEXT column stores the number as text");
        }

        let db = Db::new(dir.path()).expect("db reopen");
        let conn = db.connect().expect("db connect");
        assert_eq!(column_type(&conn, "tracks", "file_modified_at"), "INTEGER");
        let columns_after: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info('tracks')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(columns_after, columns_before, "same columns, same order");
        assert_eq!(index_count(&conn), indexes_before);

        let modified = |id: &str| -> Option<i64> {
            conn.query_row(
                "SELECT file_modified_at FROM tracks WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .expect("read file_modified_at")
        };
        assert_eq!(modified("t1"), Some(1_714_521_600));
        assert_eq!(
            modified("t2"),
            None,
            "a value that isn't a number is dropped"
        );
        assert_eq!(modified("t3"), None);

        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM tracks"), 3);
        assert_eq!(count("SELECT COUNT(*) FROM track_cues"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM playlist_tracks"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM track_usb_links"), 1);
        assert_eq!(count("PRAGMA foreign_keys"), 1, "foreign keys are back on");
        assert_eq!(
            count("SELECT version FROM schema_version"),
            CURRENT_SCHEMA_VERSION
        );

        // The links still cascade: they point at the rebuilt table.
        conn.execute("DELETE FROM tracks WHERE id = 't1'", [])
            .expect("delete track");
        assert_eq!(count("SELECT COUNT(*) FROM track_cues"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM playlist_tracks"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM track_usb_links"), 0);
    }

    /// Puts `usb_devices` back in its schema v5 shape: one row per mount path.
    fn downgrade_usb_devices_to_v5(conn: &rusqlite::Connection) {
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = OFF;
            DROP TABLE usb_devices;
            CREATE TABLE usb_devices (
              id TEXT PRIMARY KEY, root_path TEXT NOT NULL, root_path_key TEXT NOT NULL UNIQUE,
              label TEXT, mounted INTEGER NOT NULL DEFAULT 0, first_seen_at TEXT NOT NULL,
              last_seen_at TEXT NOT NULL, deleted_at TEXT, created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL);
            PRAGMA foreign_keys = ON;
            UPDATE schema_version SET version = 5;
            "#,
        )
        .expect("downgrade usb_devices");
    }

    type DeviceRow = (String, Option<String>, Option<String>, Option<String>, bool);

    /// `(id, name_slug, label, last_export_at, forgotten)` by id.
    fn device_rows(db: &Db) -> Vec<DeviceRow> {
        db.connect()
            .unwrap()
            .prepare(
                "SELECT id, name_slug, label, last_export_at, deleted_at IS NOT NULL
                 FROM usb_devices ORDER BY id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn has_table(db: &Db, name: &str) -> bool {
        db.connect()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
                [name],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[test]
    fn migrate_names_usb_devices_from_their_labels_before_the_registry() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let db = Db::new(dir.path()).expect("db init");
            let conn = db.connect().expect("db connect");
            downgrade_usb_devices_to_v5(&conn);
            conn.execute_batch(
                r#"
                INSERT INTO usb_devices (id, root_path, root_path_key, label, first_seen_at,
                                         last_seen_at, deleted_at, created_at, updated_at)
                  VALUES ('u1', '/media/a', '/media/a', 'Club Stick', 'now', 'now', NULL, 'now', 'now'),
                         ('u2', '/media/b', '/media/b', NULL, 'now', 'now', NULL, 'now', 'now'),
                         ('u3', '/media/c', '/media/c', 'Gone', 'now', 'now', 'then', 'now', 'now');
                INSERT INTO usb_device_exports (id, usb_device_id, playlist_name, exported_at,
                                                track_count, track_fingerprints, created_at)
                  VALUES ('e1', 'u1', 'Set', '2026-01-01T10:00:00+02:00', 1, '[]', '2026-01-01T08:00:00Z'),
                         ('e2', 'u1', 'Set', '2026-01-02T10:00:00+02:00', 1, '[]', '2026-01-02T08:00:00Z');
                "#,
            )
            .expect("v5 rows");
        }

        let db = Db::new(dir.path()).expect("db reopen");
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            device_rows(&db),
            vec![
                // Starts from the latest export this computer made to the drive.
                (
                    "u1".into(),
                    s("club-stick"),
                    s("Club Stick"),
                    s("2026-01-02T10:00:00+02:00"),
                    false
                ),
                ("u2".into(), None, None, None, false),
                // A drive removed from the list held no name.
                ("u3".into(), None, None, None, true),
            ]
        );
        assert!(!has_table(&db, "usb_drive_names"));

        // Later opens leave the rows alone.
        db.connect()
            .unwrap()
            .execute("UPDATE usb_devices SET name_slug = NULL, label = NULL", [])
            .unwrap();
        drop(db);
        let db = Db::new(dir.path()).expect("db reopen again");
        assert_eq!(device_rows(&db)[0].1, None);
    }

    #[test]
    fn migrate_makes_one_row_of_a_drive_seen_at_two_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let db = Db::new(dir.path()).expect("db init");
            let conn = db.connect().expect("db connect");
            downgrade_usb_devices_to_v5(&conn);
            // The registry before it remembered a drive's last export and size.
            conn.execute_batch(
                r#"
                CREATE TABLE usb_drive_names (
                  slug TEXT PRIMARY KEY, name TEXT NOT NULL, last_seen_at TEXT NOT NULL);
                INSERT INTO usb_drive_names VALUES ('club-stick', 'Club Stick', 'now');
                INSERT INTO usb_devices (id, root_path, root_path_key, label, first_seen_at,
                                         last_seen_at, created_at, updated_at)
                  VALUES ('u1', '/media/a', '/media/a', 'Club Stick', 'now', '2026-01-01', 'now', 'now'),
                         ('u2', '/media/b', '/media/b', 'club stick', 'now', '2026-02-01', 'now', 'now'),
                         ('u3', '/media/c', '/media/c', 'Not Registered', 'now', '2026-02-01', 'now', 'now');
                INSERT INTO tracks (id, title, artist, file_path, created_at, updated_at)
                  VALUES ('t1', 'T1', 'A', '/media/a/Contents/a.mp3', 'now', 'now'),
                         ('t2', 'T2', 'A', '/media/b/Contents/a.mp3', 'now', 'now'),
                         ('t3', 'T3', 'A', '/media/a/Contents/b.mp3', 'now', 'now');
                INSERT INTO track_usb_links (id, track_id, usb_device_id, usb_file_path,
                                             first_seen_at, last_seen_at)
                  VALUES ('l1', 't1', 'u1', '/Contents/a.mp3', 'now', 'now'),
                         ('l2', 't2', 'u2', '/Contents/a.mp3', 'now', 'now'),
                         ('l3', 't3', 'u1', '/Contents/b.mp3', 'now', 'now');
                INSERT INTO usb_device_exports (id, usb_device_id, playlist_name, exported_at,
                                                track_count, track_fingerprints, created_at)
                  VALUES ('e1', 'u1', 'Set', '2026-01-01T10:00:00+02:00', 1, '[]', 'now');
                "#,
            )
            .expect("v5 rows");
        }

        let db = Db::new(dir.path()).expect("db reopen");
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            device_rows(&db),
            vec![
                // The other path stays known as removable media, without the drive.
                ("u1".into(), None, None, None, true),
                // The row last labelled with the name is the drive, under the
                // registry's spelling, with the export the registry gained.
                (
                    "u2".into(),
                    s("club-stick"),
                    s("Club Stick"),
                    s("2026-01-01T10:00:00+02:00"),
                    false
                ),
                ("u3".into(), None, None, None, false),
            ]
        );
        let conn = db.connect().unwrap();
        let links: Vec<(String, String)> = conn
            .prepare("SELECT id, usb_device_id FROM track_usb_links ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Both rows linked the same file: the drive's newest row's link wins.
        assert_eq!(
            links,
            vec![("l2".into(), "u2".into()), ("l3".into(), "u2".into())]
        );
        let export_device: String = conn
            .query_row("SELECT usb_device_id FROM usb_device_exports", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(export_device, "u2");
        assert!(!has_table(&db, "usb_drive_names"));
    }

    #[test]
    fn migrate_creates_track_cues_table_and_first_beat_source_column() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::new(dir.path()).expect("db init");
        let conn = db.connect().expect("db connect");

        let cue_cols: Vec<String> = conn
            .prepare("PRAGMA table_info(track_cues)")
            .expect("prepare")
            .query_map([], |row| row.get::<_, String>(1))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("collect");
        for expected in [
            "id",
            "track_id",
            "position_ms",
            "color_id",
            "name",
            "sort_order",
            "is_playback_start",
            "is_memory",
        ] {
            assert!(
                cue_cols.iter().any(|c| c == expected),
                "track_cues missing column {expected}; got {cue_cols:?}"
            );
        }
        for absent in ["kind", "hot_cue_index", "is_loop"] {
            assert!(
                !cue_cols.iter().any(|c| c == absent),
                "track_cues should not have column {absent}; got {cue_cols:?}"
            );
        }

        let track_cols: Vec<String> = conn
            .prepare("PRAGMA table_info(tracks)")
            .expect("prepare")
            .query_map([], |row| row.get::<_, String>(1))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("collect");
        assert!(
            track_cols.iter().any(|c| c == "first_beat_ms_source"),
            "tracks missing first_beat_ms_source; got {track_cols:?}"
        );

        // Cues cascade-delete with their track.
        conn.execute_batch(
            r#"
            INSERT INTO tracks (id, title, artist, file_path, created_at, updated_at)
              VALUES ('t1', 'a', 'b', '/x.wav', 'now', 'now');
            INSERT INTO track_cues (id, track_id, position_ms, color_id, name, sort_order, created_at, updated_at)
              VALUES ('c1', 't1', 1000, 5, 'Drop', 0, 'now', 'now');
            "#,
        )
        .expect("seed cue");
        conn.execute("DELETE FROM tracks WHERE id = 't1'", [])
            .expect("delete track");
        let remaining: i64 = conn
            .query_row("SELECT COUNT(1) FROM track_cues", [], |r| r.get(0))
            .expect("count");
        assert_eq!(
            remaining, 0,
            "track_cues should cascade-delete with the track"
        );
    }

    #[test]
    fn ensure_tracks_column_rejects_unknown_column_name() {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(
            r#"
            CREATE TABLE tracks (
              id TEXT PRIMARY KEY,
              title TEXT NOT NULL,
              artist TEXT NOT NULL,
              file_path TEXT NOT NULL UNIQUE,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL
            );
            "#,
        )
        .expect("create tracks table");

        let err = ensure_tracks_column(&conn, "totally_unknown_column", "TEXT")
            .expect_err("unknown column should be rejected");
        let msg = err.english();
        assert!(
            msg.contains("not in allowlist"),
            "unexpected error for disallowed ensure_tracks_column: {msg}"
        );
    }
}
