//! Atomic `state.vscdb` injector supporting both legacy (<2.0 Desktop / <2.6 IDE) Protobuf injection
//! and IDE >= 2.6 `antigravity.authSync` SafeStorage check + synchronized credential commit.
//!
//! Matches `Sources/AntigravityServices/Client/StateVscdbInjector.swift`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use antigravity_core::crypto::ElectronSafeStorage;
use antigravity_core::models::{Account, TokenData};
use antigravity_core::protobuf::state_vscdb::{
    build_enterprise_preferences_topic_base64, build_updated_oauth_topic_base64,
    build_user_status_topic_base64, extract_user_status_email, OAuthTokenInfo,
    AUTH_SYNC_SECRET_KEY, ENTERPRISE_PREFERENCES_KEY, OAUTH_TOKEN_KEY, ONBOARDING_KEY,
    USER_STATUS_KEY,
};
use antigravity_core::storage::{SqliteDatabase, SqliteOpenOptions};
use antigravity_core::CoreError;
use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::client::keychain_and_hub::MacOSCredentialService;
use crate::error::{ServiceError, ServiceResult};

/// Atomic `state.vscdb` injector for Antigravity Desktop (<2.0) and Antigravity IDE (<2.6 & >=2.6).
pub struct StateVscdbInjector;

impl StateVscdbInjector {
    pub fn state_db_path(user_data_dir: &str) -> PathBuf {
        PathBuf::from(user_data_dir).join("User/globalStorage/state.vscdb")
    }

    pub fn is_initialized(user_data_dir: &str) -> bool {
        let db_path = Self::state_db_path(user_data_dir);
        if !db_path.is_file() {
            return false;
        }
        let Ok(ro) = SqliteDatabase::open(
            &db_path,
            SqliteOpenOptions {
                read_only: true,
                busy_timeout_ms: 200,
                enable_wal: false,
                foreign_keys: false,
                permissions: None,
            },
        ) else {
            return false;
        };
        ro.with_conn(|conn| {
            let name: Option<String> = conn
                .query_row(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name='ItemTable'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(name.is_some())
        })
        .unwrap_or(false)
    }

    /// Wait up to `timeout` (default 25s) for IDE first-time initialization to create `ItemTable`.
    pub async fn wait_for_initialization(
        user_data_dir: &str,
        timeout: Option<Duration>,
        on_progress: Option<Arc<dyn Fn(f64) + Send + Sync>>,
    ) -> bool {
        let timeout = timeout.unwrap_or_else(|| Duration::from_secs(25));
        let start = Instant::now();
        while start.elapsed() < timeout {
            if Self::is_initialized(user_data_dir) {
                if let Some(ref cb) = on_progress {
                    cb(1.0);
                }
                return true;
            }
            if let Some(ref cb) = on_progress {
                let frac = (start.elapsed().as_secs_f64() / timeout.as_secs_f64()).min(0.95);
                cb(frac);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Self::is_initialized(user_data_dir)
    }

    /// Convenience wrapper for [`Self::inject`] without a `sync_credentials_before_commit` callback.
    pub fn inject_simple(
        account: &Account,
        user_data_dir: &str,
        check_auth_sync_secret: bool,
    ) -> ServiceResult<()> {
        Self::inject(
            account,
            user_data_dir,
            check_auth_sync_secret,
            None::<fn() -> ServiceResult<()>>,
        )
    }

    /// Inject account credentials into `state.vscdb` inside a `BEGIN IMMEDIATE` transaction
    /// (`busy_timeout_ms = 500`).
    ///
    /// When `sync_credentials_before_commit` is provided (IDE >= 2.6 or Desktop >= 2.0 companion sync),
    /// it executes inside the transaction right before SQLite commit; if it returns `Err`, the
    /// transaction is rolled back automatically.
    pub fn inject<F>(
        account: &Account,
        user_data_dir: &str,
        check_auth_sync_secret: bool,
        sync_credentials_before_commit: Option<F>,
    ) -> ServiceResult<()>
    where
        F: FnOnce() -> ServiceResult<()>,
    {
        let db_path = Self::state_db_path(user_data_dir);
        let db = SqliteDatabase::open(
            &db_path,
            SqliteOpenOptions {
                read_only: false,
                busy_timeout_ms: 500,
                enable_wal: false,
                foreign_keys: false,
                permissions: None,
            },
        )?;

        // Pre-read authSync secret outside transaction (so Keychain read never holds SQLite lock)
        let mut auth_sync_snapshot: Option<String> = None;
        let mut should_delete_auth_sync = false;
        if check_auth_sync_secret {
            if let Ok(Some(raw_secret)) = db.with_conn(|conn| {
                Ok(query_item_value(conn, AUTH_SYNC_SECRET_KEY).unwrap_or(None))
            }) {
                should_delete_auth_sync = !auth_sync_matches_email(&raw_secret, &account.email);
                auth_sync_snapshot = Some(raw_secret);
            }
        }

        let mut hook_error: Option<ServiceError> = None;
        let tx_res = db.transaction_immediate(|tx| {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
            )?;

            // 1. oauthToken
            let existing_oauth = query_item_value(tx, OAUTH_TOKEN_KEY).unwrap_or(None);
            let info = OAuthTokenInfo {
                access_token: account.token.access_token.clone(),
                token_type: account.token.token_type.clone(),
                refresh_token: account.token.refresh_token.clone(),
                expiry_seconds: account.token.expiry_timestamp,
                id_token: account.token.id_token.clone(),
                is_gcp_tos: account.token.is_gcp_tos,
            };
            let updated_oauth =
                build_updated_oauth_topic_base64(existing_oauth.as_deref(), &info);
            tx.execute(
                "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![OAUTH_TOKEN_KEY, updated_oauth],
            )?;

            // 2. userStatus (preserve cached status if same email)
            let existing_user_status = query_item_value(tx, USER_STATUS_KEY).unwrap_or(None);
            let existing_email = existing_user_status
                .as_deref()
                .and_then(extract_user_status_email);
            let same_email = existing_email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(&account.email));
            if !same_email {
                let minimal_status = build_user_status_topic_base64(&account.email);
                tx.execute(
                    "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                    params![USER_STATUS_KEY, minimal_status],
                )?;
            }

            // 3. enterprisePreferences
            if let Some(project_id) =
                TokenData::sanitize_project_id(account.token.project_id.as_deref())
            {
                let ent = build_enterprise_preferences_topic_base64(&project_id);
                tx.execute(
                    "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                    params![ENTERPRISE_PREFERENCES_KEY, ent],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM ItemTable WHERE key = ?1",
                    params![ENTERPRISE_PREFERENCES_KEY],
                )?;
            }

            // 4. antigravityOnboarding
            tx.execute(
                "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                params![ONBOARDING_KEY, "true"],
            )?;

            // 5. IDE >= 2.6 authSync cleanup if snapshot unchanged and mismatched
            if check_auth_sync_secret && should_delete_auth_sync {
                if let Some(ref snapshot) = auth_sync_snapshot {
                    let current_secret = query_item_value(tx, AUTH_SYNC_SECRET_KEY).unwrap_or(None);
                    if current_secret.as_deref() == Some(snapshot.as_str()) {
                        tx.execute(
                            "DELETE FROM ItemTable WHERE key = ?1",
                            params![AUTH_SYNC_SECRET_KEY],
                        )?;
                    }
                }
            }

            // 6. Synchronize system Keychain + fallback files before committing SQLite transaction
            if let Some(sync_hook) = sync_credentials_before_commit {
                if let Err(err) = sync_hook() {
                    hook_error = Some(err);
                    return Err(CoreError::Other(
                        "sync_credentials_before_commit aborted transaction".to_string(),
                    ));
                }
            }

            Ok(())
        });

        if let Some(err) = hook_error {
            return Err(err);
        }
        tx_res?;
        Ok(())
    }
}

fn query_item_value(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM ItemTable WHERE key = ?1",
        params![key],
        |row| match row.get_ref(0)? {
            ValueRef::Text(bytes) => Ok(Some(String::from_utf8_lossy(bytes).into_owned())),
            ValueRef::Blob(bytes) => Ok(Some(String::from_utf8_lossy(bytes).into_owned())),
            ValueRef::Null => Ok(None),
            ValueRef::Integer(i) => Ok(Some(i.to_string())),
            ValueRef::Real(f) => Ok(Some(f.to_string())),
        },
    )
    .optional()
    .map(|opt| opt.flatten())
}

fn auth_sync_matches_email(raw_secret: &str, target_email: &str) -> bool {
    let Some(blob) = ElectronSafeStorage::decode_stored_blob(raw_secret) else {
        return false;
    };
    for cand in ElectronSafeStorage::KEYCHAIN_CANDIDATES {
        let Some(pass) =
            MacOSCredentialService::read_keychain_generic_password(cand.service, cand.account)
        else {
            continue;
        };
        let Some(decrypted) = ElectronSafeStorage::decrypt(&blob, &pass) else {
            continue;
        };
        let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&decrypted) else {
            continue;
        };
        let signed_in = obj
            .get("signedIn")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let Some(email) = obj.get("email").and_then(Value::as_str) else {
            continue;
        };
        if !signed_in {
            continue;
        }
        return email.eq_ignore_ascii_case(target_email);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::protobuf::state_vscdb::{
        extract_enterprise_project_id, extract_oauth_token_info,
    };
    use std::collections::HashMap;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn test_state_vscdb_injector() {
        let dir = std::env::temp_dir().join(format!("agv-vscdb-{}", Uuid::new_v4()));
        let dir_str = dir.to_string_lossy().into_owned();

        let mut acc = Account::new("alice@example.com");
        acc.token = TokenData::new(
            "ya29.access",
            "1//refresh",
            3600,
            1_900_000_000,
            "Bearer",
            None,
            Some("alice@example.com".into()),
            None,
            Some("my-gcp-project".into()),
            true,
            None,
            None,
        );

        StateVscdbInjector::inject_simple(&acc, &dir_str, false).unwrap();
        assert!(StateVscdbInjector::is_initialized(&dir_str));

        let db_path = StateVscdbInjector::state_db_path(&dir_str);
        let ro = SqliteDatabase::open(
            &db_path,
            SqliteOpenOptions {
                read_only: true,
                ..SqliteOpenOptions::default()
            },
        )
        .unwrap();

        let dict: HashMap<String, String> = ro
            .with_conn(|conn| {
                let mut stmt = conn.prepare("SELECT key, value FROM ItemTable")?;
                let rows = stmt
                    .query_map([], |row| {
                        let k: String = row.get(0)?;
                        let v = match row.get_ref(1)? {
                            ValueRef::Text(b) | ValueRef::Blob(b) => {
                                String::from_utf8_lossy(b).into_owned()
                            }
                            _ => String::new(),
                        };
                        Ok((k, v))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows.into_iter().collect())
            })
            .unwrap();

        assert_eq!(dict.get(ONBOARDING_KEY).map(String::as_str), Some("true"));
        assert_eq!(
            dict.get(ENTERPRISE_PREFERENCES_KEY)
                .and_then(|v| extract_enterprise_project_id(v))
                .as_deref(),
            Some("my-gcp-project")
        );
        let extracted = dict
            .get(OAUTH_TOKEN_KEY)
            .and_then(|v| extract_oauth_token_info(v))
            .unwrap();
        assert_eq!(extracted.refresh_token, "1//refresh");
        assert!(extracted.is_gcp_tos);

        // Same-email userStatus must be preserved on subsequent inject
        let custom_us = dict.get(USER_STATUS_KEY).cloned().unwrap();
        acc.token.project_id = None;
        StateVscdbInjector::inject_simple(&acc, &dir_str, false).unwrap();

        let after_us = ro
            .with_conn(|c| Ok(query_item_value(c, USER_STATUS_KEY).unwrap_or(None)))
            .unwrap();
        assert_eq!(after_us.as_deref(), Some(custom_us.as_str()));
        let after_ent = ro
            .with_conn(|c| Ok(query_item_value(c, ENTERPRISE_PREFERENCES_KEY).unwrap_or(None)))
            .unwrap();
        assert!(after_ent.is_none());

        // Hook error must roll back transaction atomically
        let mut bob = Account::new("bob@example.com");
        bob.token.refresh_token = "1//bob-should-rollback".into();
        let err = StateVscdbInjector::inject(
            &bob,
            &dir_str,
            false,
            Some(|| Err(ServiceError::Message("simulated keychain failure".into()))),
        )
        .unwrap_err();
        assert!(err.to_string().contains("simulated keychain failure"));

        let still_alice = ro
            .with_conn(|c| Ok(query_item_value(c, OAUTH_TOKEN_KEY).unwrap_or(None)))
            .unwrap()
            .and_then(|v| extract_oauth_token_info(&v))
            .unwrap();
        assert_eq!(still_alice.refresh_token, "1//refresh");

        let _ = fs::remove_dir_all(&dir);
    }
}
