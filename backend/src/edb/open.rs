use super::*;

/// The passphrase rekordbox encrypts a USB's eDB with.
const DEFAULT_USB_EDB_KEY: &str =
    "r8gddnr4k847830ar6cqzbkk0el6qytmb3trbbx805jm74vez64i5o8fnrqryqls";
/// The passphrase of rekordbox's own library database (`master.db`).
const DEFAULT_MASTER_DB_KEY: &str =
    "402fd482c38817c35ffa8ffb8c7d93143b749e7d315df7a81732a1ff43608497";

/// Whether `conn` sees a schema: at least one table or view of its own. A
/// wrong key reads the file as garbage and sees none.
pub(super) fn has_schema(conn: &rusqlite::Connection) -> bool {
    conn.query_row(
        "SELECT COUNT(1) FROM sqlite_master
         WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get::<_, i64>(0),
    )
    .ok()
    .unwrap_or(0)
        > 0
}

/// SQLCipher 4's defaults, which the eDB uses: PBKDF2-HMAC-SHA512 over
/// 256 000 iterations, a 32-byte key and the file's first 16 bytes as salt.
pub(super) const SQLCIPHER_KDF_ITERATIONS: i32 = 256_000;
pub(super) const SQLCIPHER_SALT_LEN: usize = 16;
pub(super) const SQLITE_PLAIN_HEADER: &[u8; SQLCIPHER_SALT_LEN] = b"SQLite format 3\0";

/// eDB keys derived from `DEFAULT_USB_EDB_KEY`, by the file's salt. Deriving
/// one is what makes opening the eDB slow (tens of ms), and commands that run
/// together each open it; a rewritten eDB keeps its salt, so a key derived
/// once opens it from then on. Same salt, same key: a memo, not state.
pub(super) static EDB_KEY_BY_SALT: std::sync::OnceLock<
    std::sync::Mutex<HashMap<[u8; SQLCIPHER_SALT_LEN], [u8; 32]>>,
> = std::sync::OnceLock::new();

pub(super) fn edb_salt(path: &Path) -> Option<[u8; SQLCIPHER_SALT_LEN]> {
    use std::io::Read;
    let mut salt = [0u8; SQLCIPHER_SALT_LEN];
    std::fs::File::open(path).ok()?.read_exact(&mut salt).ok()?;
    (&salt != SQLITE_PLAIN_HEADER).then_some(salt)
}

pub(super) fn derive_edb_key(salt: &[u8; SQLCIPHER_SALT_LEN]) -> Option<[u8; 32]> {
    let pass = DEFAULT_USB_EDB_KEY.as_bytes();
    let mut key = [0u8; 32];
    // SAFETY: every pointer is to a live buffer of the length passed with it,
    // and `EVP_sha512` returns a static digest description.
    let ok = unsafe {
        openssl_sys::PKCS5_PBKDF2_HMAC(
            pass.as_ptr().cast(),
            i32::try_from(pass.len()).ok()?,
            salt.as_ptr(),
            SQLCIPHER_SALT_LEN as i32,
            SQLCIPHER_KDF_ITERATIONS,
            openssl_sys::EVP_sha512(),
            key.len() as i32,
            key.as_mut_ptr(),
        )
    };
    (ok == 1).then_some(key)
}

pub(super) fn edb_key_for_salt(salt: &[u8; SQLCIPHER_SALT_LEN]) -> Option<[u8; 32]> {
    let memo = EDB_KEY_BY_SALT.get_or_init(Default::default);
    if let Some(key) = memo.lock().ok().and_then(|m| m.get(salt).copied()) {
        return Some(key);
    }
    derive_edb_key(salt)
}

/// Open the eDB at `path` with `flags`: as plain SQLite, else with its key.
/// The key comes derived from the memo (`EDB_KEY_BY_SALT`); an eDB it
/// doesn't open (other SQLCipher settings) is opened with the passphrase.
pub(super) fn open_edb_with_flags(
    path: &Path,
    flags: rusqlite::OpenFlags,
) -> Option<rusqlite::Connection> {
    let open = || rusqlite::Connection::open_with_flags(path, flags).ok();
    if let Some(plain) = open()
        && has_schema(&plain)
    {
        return Some(plain);
    }

    let salt = edb_salt(path)?;
    if let Some(key) = edb_key_for_salt(&salt) {
        let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
        if let Some(conn) = open()
            && conn
                .execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .is_ok()
            && has_schema(&conn)
        {
            let memo = EDB_KEY_BY_SALT.get_or_init(Default::default);
            if let Ok(mut memo) = memo.lock() {
                memo.insert(salt, key);
            }
            return Some(conn);
        }
    }

    let conn = open()?;
    unlock_edb(&conn).ok()?;
    has_schema(&conn).then_some(conn)
}

/// Unlocks `conn`, a freshly opened eDB, with rekordbox's passphrase.
fn unlock_edb(conn: &rusqlite::Connection) -> EdbResult<()> {
    conn.execute_batch(&format!("PRAGMA key='{DEFAULT_USB_EDB_KEY}';"))?;
    Ok(())
}

/// Unlocks `conn`, a freshly opened rekordbox `master.db`, with its key.
pub fn unlock_master_db(conn: &rusqlite::Connection) -> EdbResult<()> {
    conn.execute_batch(&format!("PRAGMA key='{DEFAULT_MASTER_DB_KEY}';"))?;
    Ok(())
}

/// A new, empty eDB at `path`, encrypted as rekordbox encrypts one; its
/// tables are the caller's to create.
pub fn create_edb_at(path: &Path) -> EdbResult<rusqlite::Connection> {
    let conn = rusqlite::Connection::open(path)?;
    unlock_edb(&conn)?;
    Ok(conn)
}

/// A new, empty rekordbox `master.db` at `path`, encrypted with its key: for
/// tools and tests that build one.
pub fn create_master_db_at(path: &Path) -> EdbResult<rusqlite::Connection> {
    let conn = rusqlite::Connection::open(path)?;
    unlock_master_db(&conn)?;
    Ok(conn)
}

/// A read-only connection to the eDB at `path`; `None` when it isn't there
/// or can't be opened.
pub fn open_edb_at(path: &Path) -> Option<rusqlite::Connection> {
    if !path.exists() {
        return None;
    }
    open_edb_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// A dev tool's read-only connection to any rekordbox database at `path`:
/// an eDB as [`open_edb_at`] unlocks it, else a rekordbox `master.db` with its
/// key.
pub fn open_rekordbox_db_for_tools(path: &Path) -> Result<rusqlite::Connection, String> {
    open_rekordbox_db_for_tools_with(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// [`open_rekordbox_db_for_tools`], read-write: for `sqlcipher_query`, whose
/// statements may change the database.
pub fn open_rekordbox_db_for_tools_rw(path: &Path) -> Result<rusqlite::Connection, String> {
    open_rekordbox_db_for_tools_with(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
}

pub(super) fn open_rekordbox_db_for_tools_with(
    path: &Path,
    flags: rusqlite::OpenFlags,
) -> Result<rusqlite::Connection, String> {
    if !path.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if let Some(conn) = open_edb_with_flags(path, flags) {
        return Ok(conn);
    }
    if let Ok(conn) = rusqlite::Connection::open_with_flags(path, flags)
        && unlock_master_db(&conn).is_ok()
        && has_schema(&conn)
    {
        return Ok(conn);
    }
    Err(format!(
        "{} doesn't open with any known key",
        path.display()
    ))
}

/// A read-write connection to the eDB at `path`; `None` when it isn't there
/// or can't be opened.
pub fn open_edb_rw_at(path: &Path) -> Option<rusqlite::Connection> {
    if !path.exists() {
        return None;
    }
    open_edb_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
}
