//! Encrypted 2FA/MFA vault persisted in `mfa_vault.sqlite` (`list=1` Saved, `list=2` History)
//! with checkpoint backup and dual SHA-256 verified restore (compatible with both Rust and Swift checkpoints).

use std::fs;

use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::crypto::{
    set_permissions_0700, sha256_hex, to_pretty_sorted_json, to_swift_pretty_sorted_json,
    write_atomic, LocalVaultCipher, SecureAccountCrypto,
};
use crate::error::{CoreError, CoreResult};
use crate::models::{MfaCheckpointMeta, MfaVaultEntry};
use crate::paths::DataPaths;
use crate::storage::sqlite::{SqliteDatabase, SqliteOpenOptions};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckpointFile {
    meta: MfaCheckpointMeta,
    sealed_entries: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckpointMetaOnly {
    meta: MfaCheckpointMeta,
}

/// Encrypted 2FA/MFA Vault persisted in `mfa_vault.sqlite` (`list=1` Saved, `list=2` History).
#[derive(Debug)]
pub struct MfaVaultStore {
    paths: DataPaths,
    cipher: LocalVaultCipher,
    db: SqliteDatabase,
}

impl MfaVaultStore {
    pub const SAVED_LIST_ID: i64 = 1;
    pub const HISTORY_LIST_ID: i64 = 2;
    pub const SAVED_KIND: &'static str = "mfa-vault-saved";
    pub const HISTORY_KIND: &'static str = "mfa-vault-history";
    pub const CHECKPOINT_KIND: &'static str = "mfa-vault-checkpoint";

    pub fn new(paths: DataPaths, crypto: &SecureAccountCrypto) -> CoreResult<Self> {
        paths.ensure_directories_exist()?;
        let cp_dir = paths.mfa_checkpoints_dir();
        if !cp_dir.exists() {
            fs::create_dir_all(&cp_dir)?;
        }
        let _ = set_permissions_0700(&cp_dir);

        let cipher = LocalVaultCipher::from_crypto(crypto);
        let db = SqliteDatabase::open(
            paths.mfa_vault_sqlite(),
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 150,
                enable_wal: false,
                foreign_keys: false,
                permissions: Some(0o600),
            },
        )?;

        db.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS vault_progress (
                list INTEGER PRIMARY KEY,
                revision INTEGER NOT NULL DEFAULT 0,
                migration_offset INTEGER NOT NULL DEFAULT 0,
                migration_complete INTEGER NOT NULL DEFAULT 0,
                migration_source TEXT
            );
            INSERT OR IGNORE INTO vault_progress(list) VALUES (1), (2);
            CREATE TABLE IF NOT EXISTS vault_records (
                list INTEGER NOT NULL,
                identity BLOB NOT NULL,
                time INTEGER NOT NULL,
                removed INTEGER NOT NULL DEFAULT 0,
                ciphertext TEXT NOT NULL,
                PRIMARY KEY (list, identity)
            );
            CREATE INDEX IF NOT EXISTS vault_records_order ON vault_records(list, removed, time DESC);
            PRAGMA user_version = 1;
            "#,
        )?;

        Ok(Self { paths, cipher, db })
    }

    pub fn list_entries(&self, is_history: bool) -> CoreResult<Vec<MfaVaultEntry>> {
        let list_id = if is_history {
            Self::HISTORY_LIST_ID
        } else {
            Self::SAVED_LIST_ID
        };
        let kind = if is_history {
            Self::HISTORY_KIND
        } else {
            Self::SAVED_KIND
        };

        let ciphertexts: Vec<String> = self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT ciphertext FROM vault_records \
                 WHERE list = ?1 AND removed = 0 \
                 ORDER BY time DESC",
            )?;
            let rows = stmt
                .query_map(params![list_id], |row| row.get::<_, Option<String>>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows.into_iter().flatten().collect())
        })?;

        let entries = ciphertexts
            .into_iter()
            .filter_map(|ct| self.cipher.open::<MfaVaultEntry>(&ct, kind).ok())
            .collect();

        Ok(entries)
    }

    pub fn upsert(&self, entry: &MfaVaultEntry, is_history: bool) -> CoreResult<()> {
        let list_id = if is_history {
            Self::HISTORY_LIST_ID
        } else {
            Self::SAVED_LIST_ID
        };
        let kind = if is_history {
            Self::HISTORY_KIND
        } else {
            Self::SAVED_KIND
        };

        let identity = self.cipher.identity_blob(kind, &entry.secret_identity());
        let ciphertext = self.cipher.seal(entry, kind, None)?;
        let now = Utc::now().timestamp();

        self.db.transaction_immediate(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO vault_records (list, identity, time, removed, ciphertext) \
                 VALUES (?1, ?2, ?3, 0, ?4)",
                params![list_id, identity, now, ciphertext],
            )?;
            tx.execute(
                "UPDATE vault_progress SET revision = revision + 1 WHERE list = ?1",
                params![list_id],
            )?;
            Ok(())
        })
    }

    pub fn remove(&self, entry: &MfaVaultEntry, is_history: bool) -> CoreResult<()> {
        let list_id = if is_history {
            Self::HISTORY_LIST_ID
        } else {
            Self::SAVED_LIST_ID
        };
        let kind = if is_history {
            Self::HISTORY_KIND
        } else {
            Self::SAVED_KIND
        };

        let identity = self.cipher.identity_blob(kind, &entry.secret_identity());
        self.db.transaction_immediate(|tx| {
            tx.execute(
                "UPDATE vault_records SET removed = 1 WHERE list = ?1 AND identity = ?2",
                params![list_id, identity],
            )?;
            tx.execute(
                "UPDATE vault_progress SET revision = revision + 1 WHERE list = ?1",
                params![list_id],
            )?;
            Ok(())
        })
    }

    /// Snapshot all non-removed saved entries into an encrypted checkpoint file with SHA-256 digest.
    pub fn create_checkpoint(&self, note: Option<String>) -> CoreResult<MfaCheckpointMeta> {
        let entries = self.list_entries(false)?;
        let payload = to_pretty_sorted_json(&entries)?;
        let sealed = self.cipher.seal(&entries, Self::CHECKPOINT_KIND, None)?;
        let id = Uuid::new_v4().to_string();

        let meta = MfaCheckpointMeta {
            id: id.clone(),
            created_at: Utc::now().timestamp(),
            entry_count: entries.len() as i32,
            sha256: sha256_hex(&payload),
            note,
        };

        let file_obj = CheckpointFile {
            meta: meta.clone(),
            sealed_entries: sealed,
        };
        let out_data = to_pretty_sorted_json(&file_obj)?;
        let dest = self.paths.mfa_checkpoints_dir().join(format!("{id}.json"));
        write_atomic(&out_data, &dest, 0o600, false)?;
        Ok(meta)
    }

    pub fn list_checkpoints(&self) -> Vec<MfaCheckpointMeta> {
        let Ok(read_dir) = fs::read_dir(self.paths.mfa_checkpoints_dir()) else {
            return Vec::new();
        };
        let mut metas: Vec<MfaCheckpointMeta> = read_dir
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
            .filter_map(|e| fs::read(e.path()).ok())
            .filter_map(|bytes| serde_json::from_slice::<CheckpointMetaOnly>(&bytes).ok())
            .map(|w| w.meta)
            .collect();
        metas.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        metas
    }

    /// Restore saved entries from a checkpoint after verifying SHA-256 against BOTH
    /// standard Rust pretty-sorted JSON and Swift Foundation pretty-sorted JSON (`"key" : value`).
    pub fn restore_checkpoint(&self, id: &str) -> CoreResult<usize> {
        let path = self.paths.mfa_checkpoints_dir().join(format!("{id}.json"));
        let data = fs::read(&path)?;
        let file_obj: CheckpointFile = serde_json::from_slice(&data)?;
        let entries: Vec<MfaVaultEntry> = self
            .cipher
            .open(&file_obj.sealed_entries, Self::CHECKPOINT_KIND)?;

        let rust_sha = sha256_hex(&to_pretty_sorted_json(&entries)?);
        let swift_sha = sha256_hex(&to_swift_pretty_sorted_json(&entries)?);
        let swift_empty_sha = if entries.is_empty() {
            Some(sha256_hex(b"[\n\n]"))
        } else {
            None
        };

        let expected = &file_obj.meta.sha256;
        let matches = rust_sha == *expected
            || swift_sha == *expected
            || swift_empty_sha.as_deref() == Some(expected.as_str());

        if !matches {
            return Err(CoreError::InvalidEnvelope(
                "MFA checkpoint integrity SHA-256 mismatch".to_string(),
            ));
        }

        for entry in &entries {
            self.upsert(entry, false)?;
        }
        Ok(entries.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mfa_vault_crud_and_dual_sha256_checkpoint_restore() {
        let dir = std::env::temp_dir().join(format!("agv-mfa-test-{}", Uuid::new_v4()));
        let paths = DataPaths::new(&dir, None);
        paths.ensure_directories_exist().unwrap();
        let crypto =
            SecureAccountCrypto::load_or_create(&paths.master_key_file(), &paths.master_key_lock_file())
                .unwrap();

        let store = MfaVaultStore::new(paths.clone(), &crypto).unwrap();
        let entry = MfaVaultEntry::new(
            "alice@example.com",
            Some("Google".into()),
            Some("alice@example.com".into()),
            "JBSWY3DPEHPK3PXP",
            6,
            30,
            None,
        );
        store.upsert(&entry, false).unwrap();
        assert_eq!(store.list_entries(false).unwrap().len(), 1);

        // 1. Standard Rust checkpoint create -> remove -> restore
        let cp = store.create_checkpoint(Some("rust-cp".into())).unwrap();
        store.remove(&entry, false).unwrap();
        assert!(store.list_entries(false).unwrap().is_empty());

        let restored = store.restore_checkpoint(&cp.id).unwrap();
        assert_eq!(restored, 1);
        assert_eq!(store.list_entries(false).unwrap().len(), 1);

        // 2. Simulated Swift-created checkpoint using to_swift_pretty_sorted_json SHA-256
        let entries = store.list_entries(false).unwrap();
        let swift_payload = to_swift_pretty_sorted_json(&entries).unwrap();
        let swift_cp_id = Uuid::new_v4().to_string();
        let cipher = LocalVaultCipher::from_crypto(&crypto);
        let sealed = cipher
            .seal(&entries, MfaVaultStore::CHECKPOINT_KIND, None)
            .unwrap();
        let swift_file = CheckpointFile {
            meta: MfaCheckpointMeta {
                id: swift_cp_id.clone(),
                created_at: Utc::now().timestamp(),
                entry_count: entries.len() as i32,
                sha256: sha256_hex(&swift_payload),
                note: Some("swift-created".into()),
            },
            sealed_entries: sealed,
        };
        let swift_bytes = to_swift_pretty_sorted_json(&swift_file).unwrap();
        fs::write(
            paths.mfa_checkpoints_dir().join(format!("{swift_cp_id}.json")),
            swift_bytes,
        )
        .unwrap();

        store.remove(&entry, false).unwrap();
        assert!(store.list_entries(false).unwrap().is_empty());
        let restored_swift = store.restore_checkpoint(&swift_cp_id).unwrap();
        assert_eq!(restored_swift, 1);
        assert_eq!(store.list_entries(false).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
