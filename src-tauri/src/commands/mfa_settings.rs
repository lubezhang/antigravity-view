//! 2FA/MFA Vault commands and Local / WebDAV backup & 7-stage directory migration commands.

use std::path::PathBuf;
use std::sync::Arc;

use antigravity_core::models::{MfaVaultEntry, TotpGenerator};
use antigravity_services::backup::WebDavRemoteBackupItem;
use tauri::{AppHandle, State};

use crate::events::{
    emit_event, emit_toast, MfaChangedEvent, EVENT_BACKUP_MIGRATION_PROGRESS, EVENT_CONFIG_CHANGED,
    EVENT_MFA_CHANGED,
};
use crate::state::AppState;

// MARK: - 2FA Vault

fn emit_mfa_changed(app: &AppHandle, state: &AppState) {
    let entries = state.mfa_store.list_entries(false).unwrap_or_default();
    emit_event(app, EVENT_MFA_CHANGED, &MfaChangedEvent { entries });
}

#[tauri::command]
pub async fn list_mfa_entries(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<MfaVaultEntry>, String> {
    state
        .mfa_store
        .list_entries(false)
        .map_err(|e| format!("读取 2FA 保险库失败: {e}"))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn save_mfa_entry(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    label: String,
    issuer: Option<String>,
    account_email: Option<String>,
    secret_or_uri: String,
    digits: Option<i32>,
    period: Option<i32>,
    notes: Option<String>,
) -> Result<MfaVaultEntry, String> {
    let trimmed_input = secret_or_uri.trim();
    let entry = if trimmed_input.to_ascii_lowercase().starts_with("otpauth://") {
        let mut parsed = TotpGenerator::parse_otpauth_uri(trimmed_input)
            .ok_or_else(|| "无法解析 otpauth:// 二维码链接".to_string())?;
        if !label.trim().is_empty() {
            parsed.label = label.trim().to_string();
        }
        if let Some(iss) = issuer.filter(|s| !s.trim().is_empty()) {
            parsed.issuer = Some(iss.trim().to_string());
        }
        if let Some(email) = account_email.filter(|s| !s.trim().is_empty()) {
            parsed.account_email = Some(email.trim().to_string());
        }
        if let Some(d) = digits {
            parsed.digits = d.clamp(6, 8);
        }
        if let Some(p) = period {
            parsed.period = p.max(10);
        }
        if let Some(n) = notes.filter(|s| !s.trim().is_empty()) {
            parsed.notes = Some(n.trim().to_string());
        }
        parsed
    } else {
        let normalized_secret = TotpGenerator::normalize_base32(trimmed_input);
        if normalized_secret.is_empty() || TotpGenerator::decode_base32(&normalized_secret).is_none()
        {
            return Err("无效的 Base32 密钥格式".to_string());
        }
        let clean_label = label.trim();
        if clean_label.is_empty() {
            return Err("名称标签不能为空".to_string());
        }
        MfaVaultEntry::new(
            clean_label,
            issuer.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            account_email
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            normalized_secret,
            digits.unwrap_or(6).clamp(6, 8),
            period.unwrap_or(30).max(10),
            notes.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        )
    };

    state
        .mfa_store
        .upsert(&entry, false)
        .map_err(|e| format!("保存 2FA 密钥失败: {e}"))?;
    emit_mfa_changed(&app, &state);
    emit_toast(&app, format!("已保存 2FA 条目：{}", entry.label), "success");
    Ok(entry)
}

#[tauri::command]
pub async fn delete_mfa_entry(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    id: String,
) -> Result<(), String> {
    let entries = state
        .mfa_store
        .list_entries(false)
        .map_err(|e| format!("读取 2FA 保险库失败: {e}"))?;
    let target = entries
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| "未找到指定的 2FA 条目".to_string())?;

    state
        .mfa_store
        .remove(&target, false)
        .map_err(|e| format!("删除 2FA 条目失败: {e}"))?;
    emit_mfa_changed(&app, &state);
    emit_toast(&app, format!("已删除 2FA 条目：{}", target.label), "info");
    Ok(())
}

#[tauri::command]
pub async fn parse_otpauth_uri(uri: String) -> Result<MfaVaultEntry, String> {
    TotpGenerator::parse_otpauth_uri(&uri)
        .ok_or_else(|| "无法解析 otpauth:// 链接，请确认格式正确".to_string())
}

// MARK: - Local & WebDAV Backup

#[tauri::command]
pub async fn create_local_backup(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    include_accounts: bool,
    include_config: bool,
) -> Result<String, String> {
    let svc = Arc::clone(&state.backup_service);
    let zip_path = tokio::task::spawn_blocking(move || {
        svc.create_dual_format_backup(include_accounts, include_config)
    })
    .await
    .map_err(|e| format!("创建备份任务失败: {e}"))?
    .map_err(|e| format!("创建本地备份失败: {e}"))?;

    let path_str = zip_path.to_string_lossy().into_owned();
    emit_toast(&app, "本地双格式备份创建成功", "success");
    Ok(path_str)
}

#[tauri::command]
pub async fn restore_local_backup(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    path: String,
) -> Result<usize, String> {
    let svc = Arc::clone(&state.backup_service);
    let pb = PathBuf::from(path.trim());
    let restored_count = tokio::task::spawn_blocking(move || svc.restore_from_backup(&pb))
        .await
        .map_err(|e| format!("恢复备份任务失败: {e}"))?
        .map_err(|e| format!("恢复本地备份失败: {e}"))?;

    state.config_store.invalidate_cache();
    state.account_store.invalidate_cache();
    let cfg = state.config_store.load();
    emit_event(&app, EVENT_CONFIG_CHANGED, &cfg);
    state.emit_accounts_and_refresh_tray(&app);
    emit_mfa_changed(&app, &state);
    emit_toast(
        &app,
        format!("本地备份恢复成功（恢复 {restored_count} 个账号）"),
        "success",
    );
    Ok(restored_count)
}

#[tauri::command]
pub async fn list_webdav_backups(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<WebDavRemoteBackupItem>, String> {
    state
        .backup_service
        .list_webdav_backups()
        .await
        .map_err(|e| format!("读取 WebDAV 备份列表失败: {e}"))
}

#[tauri::command]
pub async fn restore_webdav_backup(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    filename: String,
) -> Result<usize, String> {
    let restored = state
        .backup_service
        .download_and_restore_webdav(&filename)
        .await
        .map_err(|e| format!("恢复 WebDAV 备份失败: {e}"))?;

    state.config_store.invalidate_cache();
    state.account_store.invalidate_cache();
    let cfg = state.config_store.load();
    emit_event(&app, EVENT_CONFIG_CHANGED, &cfg);
    state.emit_accounts_and_refresh_tray(&app);
    emit_mfa_changed(&app, &state);
    emit_toast(
        &app,
        format!("已从 WebDAV 恢复 {restored} 个账号"),
        "success",
    );
    Ok(restored)
}

#[tauri::command]
pub async fn migrate_backup_dir(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    target_dir: String,
) -> Result<(), String> {
    let svc = Arc::clone(&state.backup_service);
    let target = PathBuf::from(target_dir.trim());
    let handle = app.clone();

    tokio::task::spawn_blocking(move || {
        svc.migrate_backup_directory(&target, |progress| {
            emit_event(&handle, EVENT_BACKUP_MIGRATION_PROGRESS, &progress);
        })
    })
    .await
    .map_err(|e| format!("备份目录迁移任务失败: {e}"))?
    .map_err(|e| format!("备份目录迁移失败: {e}"))?;

    let cfg = state.config_store.load();
    emit_event(&app, EVENT_CONFIG_CHANGED, &cfg);
    emit_toast(&app, "备份目录迁移完成", "success");
    Ok(())
}

#[tauri::command]
pub async fn cancel_backup_migration(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.backup_service.cancel_migration();
    Ok(())
}
