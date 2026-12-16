//! Thread-safe SQLite3 wrapper supporting read-only mode, WAL, `foreign_keys`,
//! `busy_timeout`, `0o600` permissions, and `BEGIN IMMEDIATE` transactions.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::error::{CoreError, CoreResult};

/// Configuration options for opening a [`SqliteDatabase`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqliteOpenOptions {
    pub read_only: bool,
    pub busy_timeout_ms: u64,
    pub enable_wal: bool,
    pub foreign_keys: bool,
    pub permissions: Option<u32>,
}

impl Default for SqliteOpenOptions {
    fn default() -> Self {
        Self {
            read_only: false,
            busy_timeout_ms: 150,
            enable_wal: false,
            foreign_keys: false,
            permissions: None,
        }
    }
}

/// Thread-safe (`Send + Sync`) wrapper around a `rusqlite::Connection`.
pub struct SqliteDatabase {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl std::fmt::Debug for SqliteDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteDatabase")
            .field("path", &self.path)
            .finish()
    }
}

impl SqliteDatabase {
    /// Open or create a SQLite database at `path` with the given options.
    pub fn open(path: impl AsRef<Path>, options: SqliteOpenOptions) -> CoreResult<Self> {
        let path = path.as_ref().to_path_buf();

        if !options.read_only {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            if let Some(perms) = options.permissions {
                #[cfg(not(unix))]
                let _ = perms;
                if !path.exists() {
                    let mut opts = OpenOptions::new();
                    opts.create(true).read(true).write(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        opts.mode(perms);
                    }
                    if let Ok(file) = opts.open(&path) {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = file.set_permissions(fs::Permissions::from_mode(perms));
                        }
                        drop(file);
                    }
                }
            }
        }

        let flags = if options.read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_FULL_MUTEX
        };

        let conn = Connection::open_with_flags(&path, flags)?;
        conn.busy_timeout(Duration::from_millis(options.busy_timeout_ms))?;

        if options.read_only {
            let _ = conn.execute_batch(
                "PRAGMA query_only = ON; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 67108864;",
            );
        } else {
            #[cfg(unix)]
            if let Some(perms) = options.permissions {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(perms));
            }
            if options.enable_wal {
                let _ = conn.execute_batch("PRAGMA journal_mode = WAL;");
            }
            if options.foreign_keys {
                let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
            }
        }

        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Execute one or more semicolon-separated SQL statements.
    pub fn execute_batch(&self, sql: &str) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch(sql)?;
        Ok(())
    }

    /// Execute a closure with shared access to the underlying `rusqlite::Connection`.
    pub fn with_conn<T, F>(&self, f: F) -> CoreResult<T>
    where
        F: FnOnce(&Connection) -> CoreResult<T>,
    {
        let conn = self.lock_conn()?;
        f(&conn)
    }

    /// Execute a closure inside a `BEGIN IMMEDIATE` transaction.
    /// Automatically commits on `Ok` and rolls back on `Err`.
    pub fn transaction_immediate<T, F>(&self, f: F) -> CoreResult<T>
    where
        F: FnOnce(&Transaction<'_>) -> CoreResult<T>,
    {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Execute a closure inside a deferred `BEGIN TRANSACTION`.
    pub fn transaction_deferred<T, F>(&self, f: F) -> CoreResult<T>
    where
        F: FnOnce(&Transaction<'_>) -> CoreResult<T>,
    {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    fn lock_conn(&self) -> CoreResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| CoreError::SqliteMessage {
            operation: "lock".to_string(),
            message: format!("SQLite connection mutex poisoned for {}", self.path.display()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn opens_with_permissions_wal_and_foreign_keys() {
        let dir = std::env::temp_dir().join(format!("agv-sqlite-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.sqlite");

        let db = SqliteDatabase::open(
            &db_path,
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 200,
                enable_wal: true,
                foreign_keys: true,
                permissions: Some(0o600),
            },
        )
        .unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&db_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let (wal, fk): (String, i64) = db
            .with_conn(|conn| {
                let w: String = conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?;
                let f: i64 = conn.query_row("PRAGMA foreign_keys;", [], |r| r.get(0))?;
                Ok((w, f))
            })
            .unwrap();
        assert_eq!(wal.to_lowercase(), "wal");
        assert_eq!(fk, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
