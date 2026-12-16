//! Account groups (`account_groups.sqlite`) with optimistic locking & foreign-key cascade,
//! plus shared model group settings (`group_settings.json`) with automatic migration.

use std::fs;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::crypto::{quarantine_corrupted_file, to_pretty_sorted_json, write_atomic};
use crate::error::{CoreError, CoreResult};
use crate::models::{AccountGroup, ModelGroupSettings};
use crate::paths::DataPaths;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

/// Manages `account_groups.sqlite` with optimistic locking (`revision`) and foreign-key cascade.
#[derive(Debug)]
pub struct AccountGroupStore {
    db: SqliteDatabase,
}

impl AccountGroupStore {
    pub const ANTIGRAVITY_SCOPE: &'static str = "account_groups.json";

    pub fn new(paths: &DataPaths) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let db = SqliteDatabase::open(
            paths.account_groups_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 120,
                enable_wal: false,
                foreign_keys: true,
                permissions: Some(0o600),
            },
        )?;
        db.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS collections (
                scope TEXT PRIMARY KEY,
                state TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS account_groups (
                scope TEXT NOT NULL,
                source INTEGER NOT NULL,
                position INTEGER NOT NULL,
                group_id TEXT,
                name_key TEXT,
                sort_order INTEGER,
                metadata TEXT NOT NULL,
                has_members INTEGER NOT NULL,
                PRIMARY KEY(scope, source, position)
            );
            CREATE INDEX IF NOT EXISTS group_by_id ON account_groups(scope, source, group_id);
            CREATE INDEX IF NOT EXISTS group_by_name ON account_groups(scope, source, name_key);
            CREATE TABLE IF NOT EXISTS group_members (
                scope TEXT NOT NULL,
                source INTEGER NOT NULL,
                position INTEGER NOT NULL,
                member_position INTEGER NOT NULL,
                account_key TEXT,
                payload TEXT NOT NULL,
                PRIMARY KEY(scope, source, position, member_position),
                FOREIGN KEY(scope, source, position)
                    REFERENCES account_groups(scope, source, position) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS group_by_account ON group_members(scope, source, account_key);
            PRAGMA user_version = 1;
            "#,
        )?;
        Ok(Self { db })
    }

    /// Load `(revision, groups)` for the default Antigravity scope.
    pub fn load_default(&self) -> CoreResult<(i64, Vec<AccountGroup>)> {
        self.load(Self::ANTIGRAVITY_SCOPE)
    }

    /// Load `(revision, groups)` for a given scope.
    pub fn load(&self, scope: &str) -> CoreResult<(i64, Vec<AccountGroup>)> {
        self.db.with_conn(|conn| {
            let state_json: Option<String> = conn
                .query_row(
                    "SELECT state FROM collections WHERE scope = ?1",
                    params![scope],
                    |row| row.get(0),
                )
                .optional()?;

            let revision = state_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v.get("revision").and_then(Value::as_i64))
                .unwrap_or(0);

            let mut grp_stmt = conn.prepare(
                "SELECT position, group_id, metadata, sort_order \
                 FROM account_groups \
                 WHERE scope = ?1 AND source = 0 \
                 ORDER BY sort_order ASC, position ASC",
            )?;

            let raw_groups: Vec<(i64, String, String, i32)> = grp_stmt
                .query_map(params![scope], |row| {
                    let pos: i64 = row.get(0)?;
                    let id: Option<String> = row.get(1)?;
                    let meta: Option<String> = row.get(2)?;
                    let sort_order: Option<i32> = row.get(3)?;
                    Ok((
                        pos,
                        id.unwrap_or_default(),
                        meta.unwrap_or_else(|| "{}".to_string()),
                        sort_order.unwrap_or(0),
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut mem_stmt = conn.prepare(
                "SELECT account_key FROM group_members \
                 WHERE scope = ?1 AND source = 0 AND position = ?2 \
                 ORDER BY member_position ASC",
            )?;

            let mut groups = Vec::with_capacity(raw_groups.len());
            for (pos, id, meta, sort_order) in raw_groups {
                let member_ids: Vec<String> = mem_stmt
                    .query_map(params![scope, pos], |row| {
                        let key: Option<String> = row.get(0)?;
                        Ok(key.unwrap_or_default())
                    })?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();

                let mut name = id.clone();
                let mut created_at = Utc::now().timestamp();
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&meta) {
                    if let Some(n) = map.get("name").and_then(Value::as_str) {
                        name = n.to_string();
                    }
                    if let Some(c) = map.get("created_at").and_then(Value::as_i64) {
                        created_at = c;
                    }
                }

                groups.push(AccountGroup {
                    id,
                    name,
                    sort_order,
                    account_ids: member_ids,
                    created_at,
                });
            }

            Ok((revision, groups))
        })
    }

    /// Save groups for the default Antigravity scope with optional optimistic lock check.
    pub fn save_default(
        &self,
        groups: &[AccountGroup],
        expected_revision: Option<i64>,
    ) -> CoreResult<i64> {
        self.save(groups, expected_revision, Self::ANTIGRAVITY_SCOPE)
    }

    /// Save groups atomically inside `BEGIN IMMEDIATE`, checking `expected_revision` if supplied.
    /// Returns the newly incremented revision.
    pub fn save(
        &self,
        groups: &[AccountGroup],
        expected_revision: Option<i64>,
        scope: &str,
    ) -> CoreResult<i64> {
        self.db.transaction_immediate(|tx| {
            let state_json: Option<String> = tx
                .query_row(
                    "SELECT state FROM collections WHERE scope = ?1",
                    params![scope],
                    |row| row.get(0),
                )
                .optional()?;

            let current_rev = state_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v.get("revision").and_then(Value::as_i64))
                .unwrap_or(0);

            if let Some(expected) = expected_revision {
                if expected != current_rev {
                    return Err(CoreError::RevisionConflict {
                        expected,
                        actual: current_rev,
                    });
                }
            }

            let next_rev = current_rev + 1;
            // Foreign-key ON DELETE CASCADE removes matching group_members rows automatically.
            tx.execute(
                "DELETE FROM account_groups WHERE scope = ?1 AND source = 0",
                params![scope],
            )?;

            for (pos, group) in groups.iter().enumerate() {
                let meta_json = json!({
                    "name": group.name,
                    "created_at": group.created_at,
                })
                .to_string();

                tx.execute(
                    "INSERT INTO account_groups \
                     (scope, source, position, group_id, name_key, sort_order, metadata, has_members) \
                     VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        scope,
                        pos as i64,
                        group.id,
                        group.name.to_lowercase(),
                        group.sort_order as i64,
                        meta_json,
                        if group.account_ids.is_empty() { 0i64 } else { 1i64 },
                    ],
                )?;

                for (m_pos, account_id) in group.account_ids.iter().enumerate() {
                    tx.execute(
                        "INSERT INTO group_members \
                         (scope, source, position, member_position, account_key, payload) \
                         VALUES (?1, 0, ?2, ?3, ?4, ?5)",
                        params![
                            scope,
                            pos as i64,
                            m_pos as i64,
                            account_id,
                            account_id,
                        ],
                    )?;
                }
            }

            let state_str = json!({ "revision": next_rev }).to_string();
            tx.execute(
                "INSERT OR REPLACE INTO collections (scope, state) VALUES (?1, ?2)",
                params![scope, state_str],
            )?;

            Ok(next_rev)
        })
    }

    /// Remove `account_id` from all groups in `scope` (best-effort, matching Swift semantics).
    pub fn remove_account_from_all_groups(&self, account_id: &str, scope: &str) {
        let Ok((rev, groups)) = self.load(scope) else {
            return;
        };
        let mut changed = false;
        let updated: Vec<AccountGroup> = groups
            .into_iter()
            .map(|mut g| {
                let before = g.account_ids.len();
                g.account_ids.retain(|id| id != account_id);
                if g.account_ids.len() != before {
                    changed = true;
                }
                g
            })
            .collect();

        if changed {
            let _ = self.save(&updated, Some(rev), scope);
        }
    }

    /// Convenience helper removing `account_id` from the default Antigravity scope.
    pub fn remove_account_from_default_groups(&self, account_id: &str) {
        self.remove_account_from_all_groups(account_id, Self::ANTIGRAVITY_SCOPE);
    }
}

/// Manages `group_settings.json` with automatic migration of legacy group names,
/// stripping of retired groups/models, and backfilling of the 4 default groups.
#[derive(Debug, Clone)]
pub struct GroupSettingsStore {
    paths: DataPaths,
}

impl GroupSettingsStore {
    pub fn new(paths: DataPaths) -> Self {
        Self { paths }
    }

    pub fn load(&self) -> ModelGroupSettings {
        let path = self.paths.group_settings_file();
        if !path.exists() {
            return ModelGroupSettings::default_settings();
        }
        match fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ModelGroupSettings>(&bytes).ok())
        {
            Some(decoded) => decoded.migrated(),
            None => {
                let _ = quarantine_corrupted_file(&path, 5);
                ModelGroupSettings::default_settings()
            }
        }
    }

    pub fn save(&self, settings: &ModelGroupSettings) -> CoreResult<()> {
        self.paths.ensure_directories_exist()?;
        let mut copy = settings.migrated();
        copy.updated_at = Utc::now().timestamp_millis();
        copy.updated_by = "desktop".to_string();
        let data = to_pretty_sorted_json(&copy)?;
        write_atomic(&data, &self.paths.group_settings_file(), 0o600, true)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn account_group_store_optimistic_lock_cascade_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("agv-group-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        let store = AccountGroupStore::new(&paths).unwrap();

        let (rev0, initial) = store.load_default().unwrap();
        assert_eq!(rev0, 0);
        assert!(initial.is_empty());

        let mut g1 = AccountGroup::new("Pro Pool");
        g1.account_ids = vec!["acc-1".into(), "acc-2".into()];
        let rev1 = store.save_default(&[g1.clone()], Some(rev0)).unwrap();
        assert_eq!(rev1, 1);

        // Stale revision rejected
        let err = store.save_default(&[], Some(rev0)).unwrap_err();
        assert!(matches!(
            err,
            CoreError::RevisionConflict {
                expected: 0,
                actual: 1
            }
        ));

        // Cleanup removes account from all groups
        store.remove_account_from_default_groups("acc-1");
        let (rev2, loaded) = store.load_default().unwrap();
        assert_eq!(rev2, 2);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].account_ids, vec!["acc-2".to_string()]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_settings_store_migrates_legacy_file() {
        let dir = std::env::temp_dir().join(format!("agv-gsettings-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        paths.ensure_directories_exist().unwrap();

        let legacy_json = json!({
            "groupMappings": {
                "gemini-2.5-pro": "g3_pro",
                "argon:weekly": "g4_argon",
                "custom-model": "g3_pro"
            },
            "groupNames": {
                "g3_pro": "G3-Pro",
                "g3_flash": "G3-Flash",
                "g4_argon": "Argon"
            },
            "groupOrder": ["g3_pro", "g4_argon"],
            "updatedAt": 1700000000000i64,
            "updatedBy": "legacy"
        });
        fs::write(
            paths.group_settings_file(),
            serde_json::to_vec(&legacy_json).unwrap(),
        )
        .unwrap();

        let store = GroupSettingsStore::new(paths.clone());
        let loaded = store.load();
        assert_eq!(
            loaded.group_names.get("g3_pro").map(String::as_str),
            Some("Gemini Pro")
        );
        assert_eq!(
            loaded.group_names.get("g3_flash").map(String::as_str),
            Some("Gemini Flash")
        );
        assert!(!loaded.group_names.contains_key("g4_argon"));
        assert!(!loaded.group_mappings.contains_key("gemini-2.5-pro"));
        assert_eq!(
            loaded.group_mappings.get("custom-model").map(String::as_str),
            Some("g3_pro")
        );
        assert!(loaded.group_order.contains(&"g4_carbon".to_string()));
        assert!(loaded.group_order.contains(&"claude_45".to_string()));
        assert!(loaded.group_order.contains(&"g3_pro".to_string()));
        assert!(loaded.group_order.contains(&"g3_flash".to_string()));

        let _ = fs::remove_dir_all(&dir);
    }
}
