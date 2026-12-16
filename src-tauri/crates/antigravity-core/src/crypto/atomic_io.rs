//! Atomic file I/O, symlink rejection, advisory `flock` locking, SHA-256 CAS, and corruption quarantine.
//!
//! Matches `Sources/AntigravityCore/Crypto/AtomicFileIO.swift` verbatim.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::io::AsRawFd;

/// Errors raised by atomic file operations.
#[derive(Debug, thiserror::Error)]
pub enum AtomicFileError {
    #[error("Refusing to operate on symlink: {0}")]
    SymlinkRejected(String),

    #[error("File lock failed for {path}: errno={errno}")]
    LockFailed { path: String, errno: i32 },

    #[error("Open failed for {path}: errno={errno}")]
    OpenFailed { path: String, errno: i32 },

    #[error("Write failed for {path}: errno={errno}")]
    WriteFailed { path: String, errno: i32 },

    #[error("Concurrent modification detected (SHA-256 CAS mismatch) for {0}")]
    CasMismatch(String),

    #[error("Atomic rename failed for {path}: errno={errno}")]
    RenameFailed { path: String, errno: i32 },

    #[error("I/O error for {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

fn io_errno(err: &std::io::Error) -> i32 {
    err.raw_os_error().unwrap_or(-1)
}

/// Reject symlinks at the target path (`lstat` check).
///
/// Missing paths are allowed; only an existing symbolic link triggers `SymlinkRejected`.
pub fn ensure_not_symlink(path: &Path) -> Result<(), AtomicFileError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(AtomicFileError::SymlinkRejected(path.display().to_string()));
            }
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

/// Set POSIX `0o600` permissions on a file (no-op on non-Unix platforms).
pub fn set_permissions_0600(path: &Path) -> Result<(), AtomicFileError> {
    set_permissions(path, 0o600)
}

/// Set POSIX `0o700` permissions on a directory (no-op on non-Unix platforms).
pub fn set_permissions_0700(path: &Path) -> Result<(), AtomicFileError> {
    set_permissions(path, 0o700)
}

#[cfg(unix)]
fn set_permissions(path: &Path, mode: u32) -> Result<(), AtomicFileError> {
    let perms = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, perms).map_err(|source| AtomicFileError::Io {
        path: path.display().to_string(),
        source,
    })
}

#[cfg(not(unix))]
fn set_permissions(_path: &Path, _mode: u32) -> Result<(), AtomicFileError> {
    Ok(())
}

/// Guard that automatically releases an advisory `flock` when dropped.
struct FlockGuard {
    file: File,
}

impl Drop for FlockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
        #[cfg(not(unix))]
        {
            let _ = fs2::FileExt::unlock(&self.file);
        }
    }
}

/// Execute `body` while holding an exclusive advisory `flock` on `lock_path`.
///
/// Opens `lock_path` with `O_CREAT | O_RDWR` and `0o600` permissions after rejecting symlinks.
pub fn with_file_lock<T, E, F>(lock_path: &Path, body: F) -> Result<T, E>
where
    E: From<AtomicFileError>,
    F: FnOnce() -> Result<T, E>,
{
    if let Some(dir) = lock_path.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).map_err(|source| {
                AtomicFileError::Io {
                    path: dir.display().to_string(),
                    source,
                }
            })?;
        }
    }
    ensure_not_symlink(lock_path)?;

    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true);
    #[cfg(unix)]
    opts.mode(0o600);

    let file = opts.open(lock_path).map_err(|err| AtomicFileError::OpenFailed {
        path: lock_path.display().to_string(),
        errno: io_errno(&err),
    })?;

    #[cfg(unix)]
    {
        let fd = file.as_raw_fd();
        loop {
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
            if rc == 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(E::from(AtomicFileError::LockFailed {
                path: lock_path.display().to_string(),
                errno: io_errno(&err),
            }));
        }
    }

    #[cfg(not(unix))]
    {
        use fs2::FileExt;
        file.lock_exclusive().map_err(|err| AtomicFileError::LockFailed {
            path: lock_path.display().to_string(),
            errno: io_errno(&err),
        })?;
    }

    let _guard = FlockGuard { file };
    body()
}

/// Compute lowercase hexadecimal SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex::encode(digest)
}

/// Write `data` atomically using `O_CREAT | O_EXCL | O_WRONLY` temp file + `fchmod` + `fsync` + optional `.bak` + `rename`.
pub fn write_atomic(
    data: &[u8],
    destination: &Path,
    permissions: u32,
    keep_backup: bool,
) -> Result<(), AtomicFileError> {
    if let Some(dir) = destination.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).map_err(|source| AtomicFileError::Io {
                path: dir.display().to_string(),
                source,
            })?;
        }
    }
    ensure_not_symlink(destination)?;

    if keep_backup && destination.exists() {
        let bak_path = append_path_extension(destination, "bak");
        if let Ok(existing) = fs::read(destination) {
            let _ = write_temp_and_rename(&existing, &bak_path, permissions);
        }
    }

    write_temp_and_rename(data, destination, permissions)
}

/// Compare-And-Swap atomic write verifying current file SHA-256 equals `expected_sha256` before replacing.
pub fn write_cas(
    data: &[u8],
    destination: &Path,
    expected_sha256: &str,
    permissions: u32,
    keep_backup: bool,
) -> Result<(), AtomicFileError> {
    ensure_not_symlink(destination)?;
    let current = fs::read(destination)
        .map_err(|_| AtomicFileError::CasMismatch(destination.display().to_string()))?;
    if sha256_hex(&current) != expected_sha256 {
        return Err(AtomicFileError::CasMismatch(destination.display().to_string()));
    }
    write_atomic(data, destination, permissions, keep_backup)
}

/// Quarantine a corrupted JSON file as `<filename>.invalid-json.<unix_sec>-<8hex>`,
/// keeping at most `max_retained` (typically 5) newest quarantined copies by mtime.
pub fn quarantine_corrupted_file(path: &Path, max_retained: usize) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let ts = Utc::now().timestamp();
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let prefix = format!("{file_name}.invalid-json.");
    let target = dir.join(format!("{prefix}{ts}-{short_id}"));

    if fs::rename(path, &target).is_err() {
        return None;
    }

    if let Ok(entries) = fs::read_dir(dir) {
        let mut matching: Vec<(PathBuf, SystemTime)> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with(&prefix) {
                    return None;
                }
                let mtime = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                Some((e.path(), mtime))
            })
            .collect();

        matching.sort_by(|a, b| b.1.cmp(&a.1));
        if matching.len() > max_retained {
            for (stale, _) in matching.into_iter().skip(max_retained) {
                let _ = fs::remove_file(stale);
            }
        }
    }

    Some(target)
}

/// Append `.ext` onto a path without replacing any existing extension (matches Swift `appendingPathExtension`).
fn append_path_extension(path: &Path, ext: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(".");
    os.push(ext);
    PathBuf::from(os)
}

struct TempFileCleanup {
    path: PathBuf,
    armed: bool,
}

impl TempFileCleanup {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileCleanup {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn write_temp_and_rename(
    data: &[u8],
    destination: &Path,
    permissions: u32,
) -> Result<(), AtomicFileError> {
    let dir = destination.parent().unwrap_or_else(|| Path::new("."));
    let base_name = destination
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let uuid_prefix = Uuid::new_v4().to_string()[..8].to_uppercase();
    let tmp_name = format!(".{base_name}.tmp-{}-{uuid_prefix}", std::process::id());
    let tmp_path = dir.join(tmp_name);

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(permissions);
    #[cfg(not(unix))]
    let _ = permissions;

    let mut file = opts.open(&tmp_path).map_err(|err| AtomicFileError::OpenFailed {
        path: tmp_path.display().to_string(),
        errno: io_errno(&err),
    })?;

    let mut cleanup = TempFileCleanup::new(tmp_path.clone());

    file.write_all(data).map_err(|err| AtomicFileError::WriteFailed {
        path: tmp_path.display().to_string(),
        errno: io_errno(&err),
    })?;

    #[cfg(unix)]
    unsafe {
        let _ = libc::fchmod(file.as_raw_fd(), permissions as libc::mode_t);
    }

    let _ = file.sync_all();
    drop(file);

    fs::rename(&tmp_path, destination).map_err(|err| AtomicFileError::RenameFailed {
        path: destination.display().to_string(),
        errno: io_errno(&err),
    })?;

    cleanup.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("agv-atomic-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn write_atomic_backup_and_cas() {
        let dir = temp_dir("cas");
        let target = dir.join("account.json");
        write_atomic(b"{\"v\":1}", &target, 0o600, false).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"v\":1}");

        #[cfg(unix)]
        {
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let hash1 = sha256_hex(b"{\"v\":1}");
        write_cas(b"{\"v\":2}", &target, &hash1, 0o600, true).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"v\":2}");
        assert_eq!(fs::read(dir.join("account.json.bak")).unwrap(), b"{\"v\":1}");

        // Stale hash fails CAS
        let err = write_cas(b"{\"v\":3}", &target, &hash1, 0o600, true).unwrap_err();
        assert!(matches!(err, AtomicFileError::CasMismatch(_)));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_rejected() {
        let dir = temp_dir("symlink");
        let real = dir.join("real.json");
        let link = dir.join("link.json");
        fs::write(&real, b"ok").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let err = ensure_not_symlink(&link).unwrap_err();
        assert!(matches!(err, AtomicFileError::SymlinkRejected(_)));

        let err2 = write_atomic(b"bad", &link, 0o600, false).unwrap_err();
        assert!(matches!(err2, AtomicFileError::SymlinkRejected(_)));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quarantine_keeps_at_most_max_retained() {
        let dir = temp_dir("quarantine");
        let target = dir.join("broken.json");

        for i in 0..7 {
            fs::write(&target, format!("bad-{i}")).unwrap();
            let moved = quarantine_corrupted_file(&target, 5);
            assert!(moved.is_some());
            assert!(!target.exists());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("broken.json.invalid-json."))
            .count();
        assert_eq!(count, 5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_lock_executes_closure() {
        let dir = temp_dir("lock");
        let lock = dir.join("test.lock");
        let val: i32 = with_file_lock::<_, AtomicFileError, _>(&lock, || Ok(42)).unwrap();
        assert_eq!(val, 42);
        let _ = fs::remove_dir_all(&dir);
    }
}
