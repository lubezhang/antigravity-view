use std::fs;
use std::path::{Path, PathBuf};

use antigravity_core::crypto::{to_pretty_sorted_json, write_atomic};
use antigravity_core::domain::{QuotaProjection, TierClass, TierNormalizer};
use antigravity_core::models::{Account, QuotaData};
use antigravity_core::CoreError;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::ServiceResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyPowertoolsSyncReport {
    pub accounts_json_updated: bool,
    pub app_storage_updated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_powertools_id: Option<String>,
}

/// 同步更新 `WhiteBr1ck/agy-powertools` 插件的当前生效账号配置：
/// 1. `~/.gemini/antigravity/plugin_data/agy-powertools/accounts.json`（`activeId`、`pendingSwitch`、目标账号指纹与配额组）
/// 2. `~/Library/Application Support/Antigravity/app_storage.json`（`agy.onboarding.lastLoginUsername` 与 `agy.onboarding.lastLoginIsGcpTos`）
///
/// 仅在目标目录/文件已存在时原地无损原子更新，保留插件原有全部自定义字段与账号备注/别名/头像。
pub struct AgyPowertoolsSyncService;

impl AgyPowertoolsSyncService {
    pub fn default_plugin_data_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".gemini/antigravity/plugin_data/agy-powertools")
    }

    pub fn default_app_storage_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/Antigravity/app_storage.json")
    }

    /// 计算与 `agy-powertools/lib/credential-vault.mjs` `shortHash()` 一致的 12 位大写 SHA-256 指纹。
    pub fn credential_short_hash(raw_value: &str) -> String {
        let trimmed = raw_value.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let digest = Sha256::digest(trimmed.as_bytes());
        hex::encode_upper(digest).chars().take(12).collect()
    }

    /// 计算与 `agy-powertools/lib/credential-vault.mjs` `hashSecretLower()` 一致的 12 位小写 SHA-256 指纹。
    pub fn refresh_token_short_hash(refresh_token: &str) -> String {
        let trimmed = refresh_token.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let digest = Sha256::digest(trimmed.as_bytes());
        hex::encode(digest).chars().take(12).collect()
    }

    /// 切号完成后同步更新 `agy-powertools` 当前生效账号配置及桌面端 onboarding 用户名记录。
    pub fn sync_active_account(
        account: &Account,
        encoded_keychain_value: Option<&str>,
        plugin_data_dir: Option<&Path>,
        app_storage_path: Option<&Path>,
        now_ms: Option<i64>,
    ) -> ServiceResult<AgyPowertoolsSyncReport> {
        let plugin_dir = plugin_data_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(Self::default_plugin_data_dir);
        let app_storage = app_storage_path
            .map(Path::to_path_buf)
            .unwrap_or_else(Self::default_app_storage_path);
        let now_ms = now_ms.unwrap_or_else(|| Utc::now().timestamp_millis());

        let app_storage_updated = Self::sync_app_storage_if_present(account, &app_storage)?;
        let active_id = Self::sync_accounts_json_if_installed(
            account,
            encoded_keychain_value,
            &plugin_dir,
            now_ms,
        )?;

        Ok(AgyPowertoolsSyncReport {
            accounts_json_updated: active_id.is_some(),
            app_storage_updated,
            active_powertools_id: active_id,
        })
    }

    // MARK: - app_storage.json

    fn sync_app_storage_if_present(account: &Account, app_storage_path: &Path) -> ServiceResult<bool> {
        if !app_storage_path.is_file() {
            return Ok(false);
        }
        let raw_data = fs::read(app_storage_path)?;
        let cleaned = strip_utf8_bom(&raw_data);
        let Value::Object(mut obj) = serde_json::from_slice::<Value>(cleaned)? else {
            return Ok(false);
        };
        let clean_email = account.email.trim();
        if clean_email.is_empty() {
            return Ok(false);
        }

        obj.insert(
            "agy.onboarding.lastLoginUsername".to_string(),
            Value::String(clean_email.to_string()),
        );
        obj.insert(
            "agy.onboarding.lastLoginIsGcpTos".to_string(),
            Value::String(if account.token.is_gcp_tos {
                "true".to_string()
            } else {
                "false".to_string()
            }),
        );

        let out_data = to_pretty_sorted_json(&Value::Object(obj)).map_err(CoreError::from)?;
        let existing_perms = existing_file_mode(app_storage_path).unwrap_or(0o600);
        write_atomic(&out_data, app_storage_path, existing_perms & 0o777, false)
            .map_err(CoreError::from)?;
        Ok(true)
    }

    // MARK: - agy-powertools/accounts.json

    fn sync_accounts_json_if_installed(
        account: &Account,
        encoded_keychain_value: Option<&str>,
        plugin_data_dir: &Path,
        now_ms: i64,
    ) -> ServiceResult<Option<String>> {
        let accounts_file = plugin_data_dir.join("accounts.json");
        let dir_exists = plugin_data_dir.is_dir();
        let file_exists = accounts_file.exists();
        if !dir_exists && !file_exists {
            return Ok(None);
        }

        let clean_email = account.email.trim();
        let norm_email = clean_email.to_lowercase();
        if norm_email.is_empty() {
            return Ok(None);
        }

        let mut root: Map<String, Value> = if file_exists {
            fs::read(&accounts_file)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(strip_utf8_bom(&bytes)).ok())
                .and_then(|v| match v {
                    Value::Object(map) => Some(map),
                    _ => None,
                })
                .unwrap_or_else(default_accounts_root)
        } else {
            default_accounts_root()
        };

        let mut accounts: Vec<Map<String, Value>> = root
            .get("accounts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_object().cloned())
                    .collect()
            })
            .unwrap_or_default();

        let cred_hash = encoded_keychain_value
            .map(Self::credential_short_hash)
            .unwrap_or_default();
        let refresh_hash = Self::refresh_token_short_hash(&account.token.refresh_token);
        let mapped_groups = Self::build_powertools_groups(account.quota.as_ref());
        let mapped_tier = Self::build_powertools_tier(
            account
                .quota
                .as_ref()
                .and_then(|q| q.subscription_tier.as_deref()),
        );
        let current_active_id = root
            .get("activeId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");

        // 找到当前生效账号所在槽位（优先匹配 activeId；若未命中但列表非空则替换第 0 条），原地替换而非追加新条目
        let active_slot_index: Option<usize> = if !current_active_id.is_empty() {
            accounts
                .iter()
                .position(|entry| {
                    entry.get("id").and_then(Value::as_str).unwrap_or("") == current_active_id
                })
                .or_else(|| if accounts.is_empty() { None } else { Some(0) })
        } else if accounts.is_empty() {
            None
        } else {
            Some(0)
        };

        // 若列表中已有与目标邮箱一致的条目，提取其可保留元数据（别名/备注/头像/套餐富化等）
        let same_email_index = accounts.iter().position(|entry| {
            entry
                .get("email")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_lowercase())
                .as_deref()
                == Some(norm_email.as_str())
        });

        let (target_id, replacement_entry) = if let Some(idx) = same_email_index {
            let mut existing = accounts[idx].clone();
            let existing_id = existing
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let target_id = if existing_id.is_empty() {
                new_powertools_account_id()
            } else {
                existing_id.to_string()
            };

            existing.insert("id".to_string(), Value::String(target_id.clone()));
            existing.insert("email".to_string(), Value::String(clean_email.to_string()));
            if let Some(name) = account.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                existing.insert("name".to_string(), Value::String(name.to_string()));
            } else if existing
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
            {
                let fallback = clean_email.split('@').next().unwrap_or(clean_email);
                existing.insert("name".to_string(), Value::String(fallback.to_string()));
            }

            if let Some(incoming_tier) = mapped_tier {
                let merged_tier = Self::merge_tier(
                    existing.get("tier").and_then(Value::as_object),
                    incoming_tier,
                );
                existing.insert("tier".to_string(), Value::Object(merged_tier));
            }
            if !mapped_groups.is_empty() {
                existing.insert("groups".to_string(), Value::Array(mapped_groups));
                existing.insert("syncedAtMs".to_string(), Value::from(now_ms));
                existing.insert("quotaObservedAtMs".to_string(), Value::from(now_ms));
            }
            existing.insert("disabled".to_string(), Value::Bool(false));
            existing.insert("hasCredential".to_string(), Value::Bool(true));
            if !cred_hash.is_empty() {
                existing.insert("credHash".to_string(), Value::String(cred_hash.clone()));
            }
            if !refresh_hash.is_empty() {
                existing.insert(
                    "refreshHash".to_string(),
                    Value::String(refresh_hash.clone()),
                );
            }
            existing.insert("invalidCredHash".to_string(), Value::String(String::new()));
            existing.insert(
                "invalidRefreshHash".to_string(),
                Value::String(String::new()),
            );
            existing.insert("quarantined".to_string(), Value::Bool(false));
            existing.insert("onboardingAccepted".to_string(), Value::Bool(true));
            existing.insert("isGcpTos".to_string(), Value::Bool(account.token.is_gcp_tos));
            existing.insert("lastUsedAtMs".to_string(), Value::from(now_ms));

            (target_id, existing)
        } else {
            // 切换到不同邮箱：生成新 id（避免复用旧账号在 agy-powertools-account Keychain 里的旧邮箱槽位）并构造全新条目
            let target_id = new_powertools_account_id();
            let display_name = account
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_email.split('@').next().unwrap_or(clean_email));
            let mut tier_default = Map::new();
            tier_default.insert("id".to_string(), Value::String(String::new()));
            tier_default.insert("name".to_string(), Value::String(String::new()));

            let groups_empty = mapped_groups.is_empty();
            let mut entry = Map::new();
            entry.insert("id".to_string(), Value::String(target_id.clone()));
            entry.insert("email".to_string(), Value::String(clean_email.to_string()));
            entry.insert("name".to_string(), Value::String(display_name.to_string()));
            entry.insert("alias".to_string(), Value::String(String::new()));
            entry.insert("avatarUrl".to_string(), Value::String(String::new()));
            entry.insert(
                "tier".to_string(),
                Value::Object(mapped_tier.unwrap_or(tier_default)),
            );
            entry.insert("groups".to_string(), Value::Array(mapped_groups));
            entry.insert("disabled".to_string(), Value::Bool(false));
            entry.insert("hasCredential".to_string(), Value::Bool(true));
            entry.insert("credHash".to_string(), Value::String(cred_hash.clone()));
            entry.insert(
                "refreshHash".to_string(),
                Value::String(refresh_hash.clone()),
            );
            entry.insert("invalidCredHash".to_string(), Value::String(String::new()));
            entry.insert(
                "invalidRefreshHash".to_string(),
                Value::String(String::new()),
            );
            entry.insert("quarantined".to_string(), Value::Bool(false));
            entry.insert("onboardingAccepted".to_string(), Value::Bool(true));
            entry.insert("isGcpTos".to_string(), Value::Bool(account.token.is_gcp_tos));
            entry.insert(
                "syncedAtMs".to_string(),
                if groups_empty {
                    Value::Null
                } else {
                    Value::from(now_ms)
                },
            );
            entry.insert(
                "quotaObservedAtMs".to_string(),
                if groups_empty {
                    Value::Null
                } else {
                    Value::from(now_ms)
                },
            );
            entry.insert("lastUsedAtMs".to_string(), Value::from(now_ms));

            if let Some(note) = account
                .notes
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let truncated: String = note.chars().take(80).collect();
                entry.insert("note".to_string(), Value::String(truncated));
            }
            (target_id, entry)
        };

        if let Some(slot_idx) = active_slot_index {
            // 原地替换当前生效槽位
            accounts[slot_idx] = replacement_entry;
            // 如果列表中其他位置原本有同邮箱条目（避免重复），移除旧副本
            if let Some(dup_idx) = same_email_index {
                if dup_idx != slot_idx {
                    accounts.remove(dup_idx);
                }
            }
        } else {
            accounts = vec![replacement_entry];
        }

        // 防止其他账号残留与当前目标冲突的凭据指纹导致 agy-powertools 判定 conflictingOwner
        if !cred_hash.is_empty() || !refresh_hash.is_empty() {
            for entry in &mut accounts {
                let entry_id = entry.get("id").and_then(Value::as_str).unwrap_or("");
                if entry_id == target_id {
                    continue;
                }
                let other_cred = entry.get("credHash").and_then(Value::as_str).unwrap_or("");
                let other_refresh = entry
                    .get("refreshHash")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                let collides = (!cred_hash.is_empty()
                    && !other_cred.is_empty()
                    && other_cred.eq_ignore_ascii_case(&cred_hash))
                    || (!refresh_hash.is_empty()
                        && !other_refresh.is_empty()
                        && other_refresh == refresh_hash);
                if collides {
                    entry.insert("hasCredential".to_string(), Value::Bool(false));
                    entry.insert("credHash".to_string(), Value::String(String::new()));
                    entry.insert("refreshHash".to_string(), Value::String(String::new()));
                }
            }
        }

        root.insert("version".to_string(), Value::from(2));
        root.insert("activeId".to_string(), Value::String(target_id.clone()));
        root.insert("pendingSwitch".to_string(), Value::Null);
        if same_email_index != active_slot_index {
            // 原生效账号已被替换，清除指向旧槽位的 recoverySlot
            root.insert("recoverySlot".to_string(), Value::Null);
        }
        root.insert(
            "accounts".to_string(),
            Value::Array(accounts.into_iter().map(Value::Object).collect()),
        );

        let out_data = to_pretty_sorted_json(&Value::Object(root)).map_err(CoreError::from)?;
        write_atomic(&out_data, &accounts_file, 0o600, false).map_err(CoreError::from)?;
        Ok(Some(target_id))
    }

    // MARK: - Helpers

    fn build_powertools_tier(raw_tier: Option<&str>) -> Option<Map<String, Value>> {
        let raw = raw_tier?.trim();
        if raw.is_empty() {
            return None;
        }
        let norm = TierNormalizer::normalize(Some(raw));
        let friendly_name = match norm.tier_class {
            TierClass::Ultra => "Google AI Ultra",
            TierClass::Pro => {
                if norm.is_plus() {
                    "Google AI Plus"
                } else {
                    "Google AI Pro"
                }
            }
            TierClass::Free => "Free",
            TierClass::Unknown => raw,
        };
        let mut map = Map::new();
        map.insert("id".to_string(), Value::String(raw.to_string()));
        map.insert("name".to_string(), Value::String(friendly_name.to_string()));
        Some(map)
    }

    fn merge_tier(
        existing: Option<&Map<String, Value>>,
        incoming: Map<String, Value>,
    ) -> Map<String, Value> {
        let Some(existing) = existing else {
            return incoming;
        };
        let prev_id = existing.get("id").and_then(Value::as_str).unwrap_or("");
        let next_id = incoming.get("id").and_then(Value::as_str).unwrap_or("");
        let prev_name = existing.get("name").and_then(Value::as_str).unwrap_or("");
        let next_name = incoming.get("name").and_then(Value::as_str).unwrap_or("");

        let same_identity = (!prev_id.is_empty()
            && !next_id.is_empty()
            && prev_id.eq_ignore_ascii_case(next_id))
            || (!prev_name.is_empty()
                && !next_name.is_empty()
                && prev_name.eq_ignore_ascii_case(next_name));
        if !same_identity {
            return incoming;
        }

        let mut merged = existing.clone();
        if !next_id.is_empty() {
            merged.insert("id".to_string(), Value::String(next_id.to_string()));
        }
        if !next_name.is_empty() {
            merged.insert("name".to_string(), Value::String(next_name.to_string()));
        }
        merged
    }

    fn build_powertools_groups(quota: Option<&QuotaData>) -> Vec<Value> {
        let Some(q) = quota.map(QuotaProjection::effective_now) else {
            return Vec::new();
        };
        let Some(summary_groups) = q.quota_summary_groups.as_ref() else {
            return Vec::new();
        };
        if summary_groups.is_empty() {
            return Vec::new();
        }

        summary_groups
            .iter()
            .filter_map(|grp| {
                if grp.windows.is_empty() {
                    return None;
                }
                let buckets: Vec<Value> = grp
                    .windows
                    .iter()
                    .map(|w| {
                        let is_weekly = w.period.to_lowercase().contains("week")
                            || w.id.to_lowercase().contains("week");
                        let frac = (w.percentage as f64 / 100.0).clamp(0.0, 1.0);
                        let reset_ms = QuotaProjection::parse_rfc3339_ms(&w.reset_time);
                        let reset_val = if frac >= 1.0 && reset_ms.is_none() {
                            Value::Null
                        } else {
                            reset_ms.map(Value::from).unwrap_or(Value::Null)
                        };
                        let mut b = Map::new();
                        b.insert("bucketId".to_string(), Value::String(w.id.clone()));
                        b.insert(
                            "window".to_string(),
                            Value::String(if is_weekly { "weekly" } else { "5h" }.to_string()),
                        );
                        b.insert("remainingFraction".to_string(), Value::from(frac));
                        b.insert("resetTimeMs".to_string(), reset_val);
                        Value::Object(b)
                    })
                    .collect();

                let mut g = Map::new();
                g.insert("displayName".to_string(), Value::String(grp.name.clone()));
                g.insert("buckets".to_string(), Value::Array(buckets));
                Some(Value::Object(g))
            })
            .collect()
    }
}

fn default_accounts_root() -> Map<String, Value> {
    let mut root = Map::new();
    root.insert("version".to_string(), Value::from(2));
    root.insert("activeId".to_string(), Value::String(String::new()));
    root.insert("recoverySlot".to_string(), Value::Null);
    root.insert("pendingAlias".to_string(), Value::String(String::new()));
    root.insert("pendingSwitch".to_string(), Value::Null);
    root.insert("lastAutoSwitchAtMs".to_string(), Value::from(0));
    root.insert("accounts".to_string(), Value::Array(Vec::new()));
    root
}

fn new_powertools_account_id() -> String {
    let hex8 = &Uuid::new_v4().simple().to_string()[..8];
    format!("acct-{hex8}")
}

fn strip_utf8_bom(data: &[u8]) -> &[u8] {
    data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data)
}

#[cfg(unix)]
fn existing_file_mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).ok().map(|m| m.permissions().mode())
}

#[cfg(not(unix))]
fn existing_file_mode(_path: &Path) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use antigravity_core::models::{QuotaSummaryGroup, QuotaSummaryWindow, TokenData};
    use serde_json::json;

    #[test]
    fn test_agy_powertools_sync_service() {
        let root = std::env::temp_dir().join(format!("agv-powertools-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        let plugin_dir = root.join("agy-powertools");
        let app_storage_path = root.join("app_storage.json");

        let token = TokenData::new(
            "ya29.test",
            "1//refresh-secret-abc",
            3600,
            Utc::now().timestamp() + 3600,
            "Bearer",
            None,
            Some("alice@example.com".to_string()),
            None,
            Some("my-gcp-project".to_string()),
            true,
            None,
            None,
        );
        let quota = QuotaData {
            models: Vec::new(),
            quota_summary_groups: Some(vec![QuotaSummaryGroup {
                id: "gemini".to_string(),
                name: "Gemini Models".to_string(),
                models: Vec::new(),
                windows: vec![QuotaSummaryWindow::new(
                    "gemini-5h",
                    "5h",
                    75,
                    "2026-12-20T10:00:00Z",
                    None,
                )],
            }]),
            subscription_tier: Some("g1-pro-tier".to_string()),
            ..QuotaData::default()
        };
        let mut alice = Account::new("alice@example.com");
        alice.name = Some("Alice".to_string());
        alice.token = token.clone();
        alice.quota = Some(quota);

        let fake_keychain = "go-keyring-base64:eyJ0ZXN0IjoxfQ==";

        // 1. Uninstalled plugin dir & missing app_storage -> gracefully skipped without creating dirs
        let skipped = AgyPowertoolsSyncService::sync_active_account(
            &alice,
            Some(fake_keychain),
            Some(&plugin_dir),
            Some(&app_storage_path),
            None,
        )
        .unwrap();
        assert!(!skipped.accounts_json_updated);
        assert!(!skipped.app_storage_updated);
        assert!(skipped.active_powertools_id.is_none());
        assert!(!plugin_dir.exists());

        // 2. Installed plugin with existing accounts.json & BOM-prefixed app_storage.json
        fs::create_dir_all(&plugin_dir).unwrap();
        let initial_accounts_json = json!({
            "version": 2,
            "activeId": "acct-old00001",
            "recoverySlot": { "id": "acct-old00001", "hash": "AABBCCDDEEFF" },
            "pendingAlias": "",
            "pendingSwitch": { "targetId": "acct-old00001", "targetEmail": "bob@example.com", "atMs": 12345 },
            "lastAutoSwitchAtMs": 999,
            "accounts": [
                {
                    "id": "acct-old00001",
                    "email": "bob@example.com",
                    "name": "Bob",
                    "hasCredential": true,
                    "credHash": AgyPowertoolsSyncService::credential_short_hash(fake_keychain),
                    "refreshHash": AgyPowertoolsSyncService::refresh_token_short_hash(&token.refresh_token)
                },
                {
                    "id": "acct-alice001",
                    "email": "ALICE@example.com",
                    "name": "Old Alice",
                    "alias": "主力",
                    "note": "保留备注",
                    "avatarUrl": "https://example.com/a.png",
                    "tier": {
                        "id": "g1-pro-tier",
                        "name": "Google AI Pro",
                        "upgradeSubscriptionUri": "https://antigravity.google/g1-upgrade"
                    },
                    "groups": [],
                    "hasCredential": false,
                    "quarantined": true
                }
            ]
        });
        let accounts_path = plugin_dir.join("accounts.json");
        fs::write(
            &accounts_path,
            serde_json::to_vec_pretty(&initial_accounts_json).unwrap(),
        )
        .unwrap();

        let mut storage_bytes = vec![0xEF, 0xBB, 0xBF]; // Test UTF-8 BOM stripping
        storage_bytes.extend_from_slice(
            &serde_json::to_vec(&json!({
                "sidebarWidth": 240,
                "agy.onboarding.lastLoginUsername": "bob@example.com",
                "agy.onboarding.lastLoginIsGcpTos": "false"
            }))
            .unwrap(),
        );
        fs::write(&app_storage_path, storage_bytes).unwrap();

        let report = AgyPowertoolsSyncService::sync_active_account(
            &alice,
            Some(fake_keychain),
            Some(&plugin_dir),
            Some(&app_storage_path),
            Some(1_797_300_000_000),
        )
        .unwrap();
        assert!(report.accounts_json_updated);
        assert!(report.app_storage_updated);
        assert_eq!(report.active_powertools_id.as_deref(), Some("acct-alice001"));

        // Verify accounts.json replaced the active slot in place (deduped old bob slot -> only alice remains)
        let updated_root: Value =
            serde_json::from_slice(&fs::read(&accounts_path).unwrap()).unwrap();
        assert_eq!(updated_root["activeId"], "acct-alice001");
        assert!(updated_root["pendingSwitch"].is_null());
        assert!(updated_root["recoverySlot"].is_null());

        let updated_accounts = updated_root["accounts"].as_array().unwrap();
        assert_eq!(updated_accounts.len(), 1);
        let updated_alice = &updated_accounts[0];
        assert_eq!(updated_alice["id"], "acct-alice001");
        assert_eq!(updated_alice["alias"], "主力");
        assert_eq!(updated_alice["note"], "保留备注");
        assert_eq!(updated_alice["avatarUrl"], "https://example.com/a.png");
        assert_eq!(updated_alice["quarantined"], false);
        assert_eq!(updated_alice["hasCredential"], true);
        assert_eq!(updated_alice["isGcpTos"], true);
        let expected_cred_hash = AgyPowertoolsSyncService::credential_short_hash(fake_keychain);
        let expected_refresh_hash =
            AgyPowertoolsSyncService::refresh_token_short_hash(&token.refresh_token);
        assert_eq!(expected_cred_hash.len(), 12);
        assert_eq!(expected_cred_hash, expected_cred_hash.to_uppercase());
        assert_eq!(expected_refresh_hash.len(), 12);
        assert_eq!(expected_refresh_hash, expected_refresh_hash.to_lowercase());
        assert_eq!(updated_alice["credHash"], expected_cred_hash);
        assert_eq!(updated_alice["refreshHash"], expected_refresh_hash);
        assert_eq!(
            updated_alice["tier"]["upgradeSubscriptionUri"],
            "https://antigravity.google/g1-upgrade"
        );
        assert_eq!(updated_alice["groups"].as_array().unwrap().len(), 1);
        assert_eq!(
            updated_alice["groups"][0]["buckets"][0]["bucketId"],
            "gemini-5h"
        );

        // Verify app_storage.json preserved sidebarWidth and updated onboarding keys
        let updated_storage: Value =
            serde_json::from_slice(&fs::read(&app_storage_path).unwrap()).unwrap();
        assert_eq!(updated_storage["sidebarWidth"], 240);
        assert_eq!(
            updated_storage["agy.onboarding.lastLoginUsername"],
            "alice@example.com"
        );
        assert_eq!(updated_storage["agy.onboarding.lastLoginIsGcpTos"], "true");

        // 3. Switching to a brand-new email REPLACES the active entry in place (count stays 1, does not append!)
        let mut carol = Account::new("carol@example.com");
        carol.name = Some("Carol".to_string());
        carol.token.refresh_token = "1//carol-tok".to_string();

        let report2 = AgyPowertoolsSyncService::sync_active_account(
            &carol,
            Some("go-keyring-base64:Y2Fyb2w="),
            Some(&plugin_dir),
            Some(&app_storage_path),
            None,
        )
        .unwrap();
        let carol_id = report2.active_powertools_id.as_deref().unwrap();
        assert!(carol_id.starts_with("acct-"));
        assert_eq!(carol_id.len(), 13);
        assert_ne!(carol_id, "acct-alice001");

        let root2: Value = serde_json::from_slice(&fs::read(&accounts_path).unwrap()).unwrap();
        assert_eq!(root2["activeId"], carol_id);
        let accounts2 = root2["accounts"].as_array().unwrap();
        assert_eq!(accounts2.len(), 1);
        assert_eq!(accounts2[0]["email"], "carol@example.com");
        assert_eq!(accounts2[0]["avatarUrl"], "");

        // 4. Conflicting credential hash cleanup on non-active sibling entries
        let mut root3 = root2.clone();
        root3["accounts"].as_array_mut().unwrap().push(json!({
            "id": "acct-dave0001",
            "email": "dave@example.com",
            "name": "Dave",
            "hasCredential": true,
            "credHash": AgyPowertoolsSyncService::credential_short_hash("go-keyring-base64:ZXZl"),
            "refreshHash": ""
        }));
        fs::write(&accounts_path, serde_json::to_vec_pretty(&root3).unwrap()).unwrap();

        let mut eve = Account::new("eve@example.com");
        eve.token.refresh_token = "1//eve-tok".to_string();
        let _report3 = AgyPowertoolsSyncService::sync_active_account(
            &eve,
            Some("go-keyring-base64:ZXZl"),
            Some(&plugin_dir),
            Some(&app_storage_path),
            None,
        )
        .unwrap();
        let after_conflict: Value =
            serde_json::from_slice(&fs::read(&accounts_path).unwrap()).unwrap();
        let dave = after_conflict["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "acct-dave0001")
            .unwrap();
        assert_eq!(dave["hasCredential"], false);
        assert_eq!(dave["credHash"], "");
        assert_eq!(dave["refreshHash"], "");

        let _ = fs::remove_dir_all(&root);
    }
}
