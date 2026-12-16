//! Persistent storage engines for `antigravity-core`.
//!
//! All stores are thread-safe (`Send + Sync`) and schema-compatible with the
//! Swift `AntigravityCore/Storage` and `cockpit-tools` on-disk formats.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

pub mod account_store;
pub mod config_store;
pub mod group_store;
pub mod instance_store;
pub mod mfa_store;
pub mod quota_history_store;
pub mod sqlite;
pub mod wakeup_store;

pub use account_store::{AccountStore, BatchDeleteJobRunner, RecycleBinStore};
pub use config_store::ConfigStore;
pub use group_store::{AccountGroupStore, GroupSettingsStore};
pub use instance_store::{InstanceRegistrySnapshot, InstanceRegistryStore};
pub use mfa_store::MfaVaultStore;
pub use quota_history_store::{QuotaHistoryStore, QuotaObservation};
pub use sqlite::{SqliteDatabase, SqliteOpenOptions};
pub use wakeup_store::{SpeedTestHistoryStore, WakeupAndHistoryStore};

/// Append `.ext` onto a path without replacing any existing extension
/// (matches Swift `URL.appendingPathExtension`).
pub(crate) fn append_path_extension(path: &Path, ext: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(".");
    os.push(ext);
    PathBuf::from(os)
}

/// Lexically normalize `.` and `..` components without requiring the path to exist.
pub(crate) fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn all_stores_are_send_and_sync() {
        assert_send_sync::<SqliteDatabase>();
        assert_send_sync::<ConfigStore>();
        assert_send_sync::<AccountStore>();
        assert_send_sync::<RecycleBinStore>();
        assert_send_sync::<BatchDeleteJobRunner>();
        assert_send_sync::<AccountGroupStore>();
        assert_send_sync::<GroupSettingsStore>();
        assert_send_sync::<InstanceRegistryStore>();
        assert_send_sync::<MfaVaultStore>();
        assert_send_sync::<QuotaHistoryStore>();
        assert_send_sync::<WakeupAndHistoryStore>();
        assert_send_sync::<SpeedTestHistoryStore>();
    }
}
