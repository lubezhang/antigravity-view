//! Multi-instance registry persistence (`instance_registry.sqlite`) for Antigravity Desktop
//! and Antigravity IDE profiles, guarded by `instance_registry.lock`.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::crypto::{to_compact_sorted_json, with_file_lock};
use crate::error::{CoreError, CoreResult};
use crate::models::{DefaultInstanceConfig, InstanceProfile, InstanceRegistryKind};
use crate::paths::DataPaths;
use crate::storage::normalize_lexical_path;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

/// Snapshot of a single instance registry (`Desktop` or `Ide`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct InstanceRegistrySnapshot {
    pub revision: i64,
    pub default_instance: DefaultInstanceConfig,
    pub profiles: Vec<InstanceProfile>,
}

/// On-disk JSON stored in `instance_registry.state`: `{"defaultInstance":...,"revision":N}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RegState {
    revision: i64,
    default_instance: DefaultInstanceConfig,
}

/// Manages `instance_registry.sqlite` for both Antigravity Desktop and Antigravity IDE profiles.
#[derive(Debug)]
pub struct InstanceRegistryStore {
    paths: DataPaths,
    db: SqliteDatabase,
}

impl InstanceRegistryStore {
    pub fn new(paths: DataPaths) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let db = SqliteDatabase::open(
            paths.instance_registry_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 80,
                enable_wal: false,
                foreign_keys: false,
                permissions: Some(0o600),
            },
        )?;
        with_file_lock::<_, CoreError, _>(&paths.instance_registry_lock(), || {
            db.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS instance_registry (
                    registry TEXT PRIMARY KEY,
                    active INTEGER NOT NULL,
                    state TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS instance_profiles (
                    registry TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    instance_id TEXT NOT NULL,
                    user_data_dir TEXT NOT NULL,
                    account_id TEXT,
                    profile TEXT NOT NULL,
                    PRIMARY KEY(registry, position)
                );
                CREATE INDEX IF NOT EXISTS instance_profiles_id ON instance_profiles(registry, instance_id);
                CREATE INDEX IF NOT EXISTS instance_profiles_account ON instance_profiles(registry, account_id);
                PRAGMA user_version = 1;
                "#,
            )
        })?;
        Ok(Self { paths, db })
    }

    pub fn load(&self, kind: InstanceRegistryKind) -> CoreResult<InstanceRegistrySnapshot> {
        with_file_lock(&self.paths.instance_registry_lock(), || {
            self.load_unlocked(kind)
        })
    }

    fn load_unlocked(&self, kind: InstanceRegistryKind) -> CoreResult<InstanceRegistrySnapshot> {
        let reg_name = kind.raw_value();
        self.db.with_conn(|conn| {
            let state_json: Option<String> = conn
                .query_row(
                    "SELECT state FROM instance_registry WHERE registry = ?1",
                    params![reg_name],
                    |row| row.get(0),
                )
                .optional()?;

            let reg_state = state_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<RegState>(s).ok())
                .unwrap_or_default();

            let mut stmt = conn.prepare(
                "SELECT profile FROM instance_profiles WHERE registry = ?1 ORDER BY position ASC",
            )?;
            let profile_rows: Vec<Option<String>> = stmt
                .query_map(params![reg_name], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;

            let profiles: Vec<InstanceProfile> = profile_rows
                .into_iter()
                .flatten()
                .filter_map(|json| serde_json::from_str::<InstanceProfile>(&json).ok())
                .collect();

            Ok(InstanceRegistrySnapshot {
                revision: reg_state.revision,
                default_instance: reg_state.default_instance,
                profiles,
            })
        })
    }

    pub fn save(
        &self,
        snapshot: &InstanceRegistrySnapshot,
        kind: InstanceRegistryKind,
    ) -> CoreResult<InstanceRegistrySnapshot> {
        with_file_lock(&self.paths.instance_registry_lock(), || {
            let mut updated = snapshot.clone();
            updated.revision += 1;
            let reg_name = kind.raw_value();

            let state_bytes = to_compact_sorted_json(&RegState {
                revision: updated.revision,
                default_instance: updated.default_instance.clone(),
            })?;
            let state_json = String::from_utf8(state_bytes)
                .map_err(|e| CoreError::Other(e.to_string()))?;

            self.db.transaction_immediate(|tx| {
                tx.execute(
                    "INSERT OR REPLACE INTO instance_registry (registry, active, state) \
                     VALUES (?1, 1, ?2)",
                    params![reg_name, state_json],
                )?;
                tx.execute(
                    "DELETE FROM instance_profiles WHERE registry = ?1",
                    params![reg_name],
                )?;

                for (pos, profile) in updated.profiles.iter().enumerate() {
                    let p_bytes = to_compact_sorted_json(profile)?;
                    let p_json = String::from_utf8(p_bytes)
                        .map_err(|e| CoreError::Other(e.to_string()))?;
                    tx.execute(
                        "INSERT INTO instance_profiles \
                         (registry, position, instance_id, user_data_dir, account_id, profile) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            reg_name,
                            pos as i64,
                            profile.id,
                            profile.user_data_dir,
                            profile.bind_account_id,
                            p_json,
                        ],
                    )?;
                }
                Ok(())
            })?;

            Ok(updated)
        })
    }

    /// Collect standardized paths of all registered instance user_data_dir directories across all kinds.
    pub fn all_registered_directories(&self) -> HashSet<String> {
        let mut dirs = HashSet::new();
        for &kind in InstanceRegistryKind::ALL {
            if let Ok(snap) = self.load(kind) {
                for p in snap.profiles {
                    let norm = normalize_lexical_path(Path::new(&p.user_data_dir));
                    dirs.insert(norm.to_string_lossy().into_owned());
                }
            }
        }
        dirs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn instance_registry_save_load_and_directories() {
        let dir = std::env::temp_dir().join(format!("agv-inst-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        let store = InstanceRegistryStore::new(paths).unwrap();

        let snap0 = store.load(InstanceRegistryKind::Ide).unwrap();
        assert_eq!(snap0.revision, 0);
        assert!(snap0.profiles.is_empty());

        let mut snap1 = snap0;
        snap1.default_instance.bind_account_id = Some("acc-1".into());
        snap1
            .profiles
            .push(InstanceProfile::new("Work", "/tmp/work-profile/../work-profile"));
        let saved = store.save(&snap1, InstanceRegistryKind::Ide).unwrap();
        assert_eq!(saved.revision, 1);

        let reloaded = store.load(InstanceRegistryKind::Ide).unwrap();
        assert_eq!(reloaded.revision, 1);
        assert_eq!(
            reloaded.default_instance.bind_account_id.as_deref(),
            Some("acc-1")
        );
        assert_eq!(reloaded.profiles.len(), 1);
        assert_eq!(reloaded.profiles[0].name, "Work");

        let dirs = store.all_registered_directories();
        let expected = normalize_lexical_path(Path::new("/tmp/work-profile"))
            .to_string_lossy()
            .into_owned();
        assert!(dirs.contains(&expected));

        let _ = fs::remove_dir_all(&dir);
    }
}
