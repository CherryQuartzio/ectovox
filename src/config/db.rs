use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, ffi::sqlite3_auto_extension};
use sqlite_vec::sqlite3_vec_init;

use crate::error::AppError;

/// Thread-safe handle to the single Ectovox SQLite database.
/// Holds both configuration state and the hybrid vector + FTS5 index.
///
/// For file-backed databases, a dedicated read-only WAL connection is kept separate from the
/// write connection so long index-swap transactions never stall `/health`, `/ready`, or chat reads.
#[derive(Clone)]
pub struct Database {
    write_conn: Arc<Mutex<Connection>>,
    read_conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Open (or create) `<data_dir>/ectovox.db`, register `sqlite-vec`,
    /// enable WAL mode, and apply schema migrations.
    pub fn open(path: &Path) -> Result<Self, AppError> {
        register_sqlite_vec();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::Internal(format!("failed to create db dir: {e}")))?;
        }
        let write_conn = Connection::open(path)
            .map_err(|e| AppError::Internal(format!("failed to open sqlite db: {e}")))?;
        configure_and_migrate(&write_conn)?;

        let read_conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| AppError::Internal(format!("failed to open sqlite read conn: {e}")))?;
        let _ = read_conn.execute_batch("PRAGMA busy_timeout = 5000;");

        Ok(Self {
            write_conn: Arc::new(Mutex::new(write_conn)),
            read_conn: Arc::new(Mutex::new(read_conn)),
        })
    }

    /// In-memory database for unit tests.
    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, AppError> {
        register_sqlite_vec();
        let conn = Connection::open_in_memory()
            .map_err(|e| AppError::Internal(format!("failed to open in-memory db: {e}")))?;
        configure_and_migrate(&conn)?;
        let shared = Arc::new(Mutex::new(conn));
        Ok(Self {
            write_conn: Arc::clone(&shared),
            read_conn: shared,
        })
    }

    /// Run a read-only closure on the dedicated WAL read connection (never blocks on write tx).
    pub fn with_read_conn<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        let guard = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// Run a closure with exclusive access to the SQLite write connection.
    /// Recovers gracefully from mutex poisoning so a single task panic never bricks the server.
    pub fn with_conn<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        let guard = self.write_conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// Run a closure with mutable access to the SQLite write connection (for transactions).
    pub fn with_conn_mut<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut Connection) -> Result<T, AppError>,
    {
        let mut guard = self.write_conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
}

fn register_sqlite_vec() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        // SAFETY: `sqlite3_vec_init` is the documented entry point exposed by `sqlite-vec`
        // and matches SQLite's auto-extension C function signature.
        unsafe {
            type SqliteExtInit = unsafe extern "C" fn(
                *mut rusqlite::ffi::sqlite3,
                *mut *mut std::ffi::c_char,
                *const rusqlite::ffi::sqlite3_api_routines,
            ) -> i32;
            sqlite3_auto_extension(Some(std::mem::transmute::<*const (), SqliteExtInit>(
                sqlite3_vec_init as *const (),
            )));
        }
    });
}

fn configure_and_migrate(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;

        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS secrets (
            key TEXT PRIMARY KEY,
            value_enc TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS admin_auth (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            password_hash TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions (
            token_hash TEXT PRIMARY KEY,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sources (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL CHECK (kind IN ('ghost', 'quartz')),
            enabled INTEGER NOT NULL DEFAULT 1,
            location TEXT NOT NULL,
            fetch_mode TEXT NOT NULL DEFAULT 'http',
            api_key_enc TEXT NOT NULL DEFAULT '',
            tag_mode TEXT NOT NULL DEFAULT 'exclude' CHECK (tag_mode IN ('exclude', 'include')),
            tags_json TEXT NOT NULL DEFAULT '[]',
            skip_index_pages INTEGER NOT NULL DEFAULT 1,
            ignore_encrypted INTEGER NOT NULL DEFAULT 1,
            last_sync_at TEXT,
            last_indexed_count INTEGER NOT NULL DEFAULT 0,
            last_excluded_count INTEGER NOT NULL DEFAULT 0,
            last_error TEXT
        );

        CREATE TABLE IF NOT EXISTS models (
            id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            model_id TEXT NOT NULL,
            provider TEXT NOT NULL CHECK (provider IN ('openai', 'anthropic')),
            base_url TEXT NOT NULL DEFAULT '',
            api_key_enc TEXT NOT NULL DEFAULT '',
            context_limit INTEGER NOT NULL DEFAULT 8192,
            reasoning_effort TEXT NOT NULL DEFAULT '',
            enabled INTEGER NOT NULL DEFAULT 1,
            is_default INTEGER NOT NULL DEFAULT 0,
            sort_order INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS documents (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
            external_id TEXT NOT NULL,
            title TEXT NOT NULL,
            url TEXT NOT NULL,
            tags_json TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'indexed',
            chunk_count INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS chunks (
            rowid INTEGER PRIMARY KEY AUTOINCREMENT,
            chunk_id TEXT NOT NULL UNIQUE,
            document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
            source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
            chunk_index INTEGER NOT NULL,
            text TEXT NOT NULL,
            metadata_json TEXT NOT NULL DEFAULT '{}'
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
            chunk_id UNINDEXED,
            title,
            text
        );

        CREATE TABLE IF NOT EXISTS usage_daily (
            day TEXT PRIMARY KEY,
            tokens INTEGER NOT NULL DEFAULT 0
        );
        ",
    )
    .map_err(|e| AppError::Internal(format!("sqlite migration failed: {e}")))?;

    // Additive column migrations for existing databases.
    ensure_column(
        conn,
        "sources",
        "public_base_url",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column(
        conn,
        "models",
        "supports_reasoning_effort",
        "INTEGER NOT NULL DEFAULT 0",
    )?;

    Ok(())
}

fn ensure_column(conn: &Connection, table: &str, col: &str, decl: &str) -> Result<(), AppError> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let exists = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| AppError::Internal(e.to_string()))?
        .filter_map(|r| r.ok())
        .any(|name| name == col);
    if !exists {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {decl}"), [])
            .map_err(|e| AppError::Internal(format!("migration {table}.{col} failed: {e}")))?;
    }
    Ok(())
}

/// Drop and recreate `chunks_vec` for a specific embedding vector dimension.
pub fn recreate_vec_table(conn: &Connection, dim: usize) -> Result<(), AppError> {
    if dim == 0 {
        return Err(AppError::BadRequest(
            "embedding dimension must be greater than zero".into(),
        ));
    }
    let sql = format!(
        "DROP TABLE IF EXISTS chunks_vec;
         CREATE VIRTUAL TABLE chunks_vec USING vec0(embedding float[{dim}]);"
    );
    conn.execute_batch(&sql)
        .map_err(|e| AppError::Internal(format!("failed to recreate chunks_vec: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_migrates_with_sqlite_vec_and_fts5() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|conn| {
            let ver: String = conn
                .query_row("SELECT vec_version()", [], |r| r.get(0))
                .map_err(|e| AppError::Internal(e.to_string()))?;
            assert!(ver.starts_with('v'), "unexpected vec_version: {ver}");

            recreate_vec_table(conn, 4)?;
            let tables: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name IN ('sources','models','chunks_fts','chunks_vec')",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| AppError::Internal(e.to_string()))?;
            assert_eq!(tables, 4);
            Ok(())
        })
        .unwrap();
    }
}
