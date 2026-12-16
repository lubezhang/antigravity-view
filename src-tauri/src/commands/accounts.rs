//! Account listing, switching, quota refresh, notes/2FA editing, export, switch history,
//! recycle bin, and resumable batch delete commands.

use std::path::PathBuf;
use std::sync::Arc;

use antigravity_core::crypto::{to_pretty_sorted_json, write_atomic};
use antigravity_core::domain::AutoSwitchEngine;
use antigravity_core::models::{
    Account, AntigravityLaunchClient, BatchDeleteJob, RecycleBinItemMeta, RecycleBinSnapshot,
    SwitchHistoryEntry,
};
use antigravity_services::client::{
    AgyCliLauncher, ClientDetector, SwitchExecutionResult, SwitchRequest,
};
use antigravity_services::quota::QuotaRefreshBatchResult;
use tauri::{AppHandle, Manager, State};

use crate::events::{
    emit_event, emit_toast, RecycleBinChangedEvent, EVENT_RECYCLE_BIN_CHANGED,
};
use crate::state::AppState;

// MARK: - Accounts & Switching

#[tauri::command]
pub async fn list_accounts(state: State<'_, Arc<AppState>>) -> Result<Vec<Account>, String> {
    state
        .account_store
        .list_accounts(true)
        .map_err(|e| format!("读取账号列表失败: {e}"))
}

#[tauri::command]
pub async fn quick_switch(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_id: String,
    client: Option<AntigravityLaunchClient>,
    launch_after_switch: Option<bool>,
    cli_working_dir: Option<String>,
) -> Result<SwitchExecutionResult, String> {
    let target = state
        .account_store
        .load_account(&account_id)
        .map_err(|e| format!("读取目标账号失败: {e}"))?;
    if target.pending_oauth {
        return Err("该账号尚未完成 OAuth 授权，无法切换".to_string());
    }

    {
        let mut ui = state.ui.write().unwrap_or_else(|e| e.into_inner());
        if ui.switching_account_id.is_some() {
            return Err("已有切换任务正在执行，请稍候".to_string());
        }
        ui.switching_account_id = Some(account_id.clone());
    }
    state.emit_refresh_state(&app);

    let cfg = state.config_store.load();
    let effective_client = client.unwrap_or(cfg.last_launch_client);
    let effective_launch = launch_after_switch.unwrap_or(cfg.launch_on_switch);
    let effective_cwd = cli_working_dir
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let saved = cfg.last_cli_working_dir.trim();
            if !saved.is_empty() {
                Some(saved.to_string())
            } else {
                app.path()
                    .home_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            }
        });

    let req = SwitchRequest {
        account_id: account_id.clone(),
        client: effective_client,
        launch_after_switch: effective_launch,
        trigger_type: "manual".to_string(),
        trigger_source: "ui".to_string(),
        user_data_dir_override: None,
        cli_working_dir: effective_cwd,
        auto_switch_meta: None,
    };

    let res = state.switch_coordinator.switch_account(req).await;

    {
        let mut ui = state.ui.write().unwrap_or_else(|e| e.into_inner());
        ui.switching_account_id = None;
    }
    state.emit_refresh_state(&app);
    state.emit_accounts_and_refresh_tray(&app);

    match res {
        Ok(exec) => {
            if exec.launch_only_retry_available {
                let warn = exec
                    .warnings
                    .first()
                    .map(String::as_str)
                    .unwrap_or("请点击重试启动");
                emit_toast(&app, format!("已切换凭据，但启动失败：{warn}"), "warning");
            } else {
                emit_toast(&app, format!("已切换至 {}", exec.account.email), "success");
            }
            Ok(exec)
        }
        Err(err) => {
            emit_toast(&app, format!("切换失败：{err}"), "error");
            Err(err.to_string())
        }
    }
}

#[tauri::command]
pub async fn launch_current_client(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    client: AntigravityLaunchClient,
    cli_working_dir: Option<String>,
) -> Result<Option<i32>, String> {
    let cfg = state.config_store.load();
    let cwd = cli_working_dir
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let saved = cfg.last_cli_working_dir.trim();
            if !saved.is_empty() {
                Some(saved.to_string())
            } else {
                app.path()
                    .home_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            }
        });

    let pid = state
        .switch_coordinator
        .launch_current_client(client, None, cwd)
        .await
        .map_err(|e| format!("启动客户端失败: {e}"))?;

    emit_toast(&app, format!("已启动 {}", client.display_name()), "success");
    Ok(pid)
}

#[tauri::command]
pub async fn switch_to_recommended(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<SwitchExecutionResult, String> {
    let accounts = state
        .account_store
        .list_accounts(true)
        .map_err(|e| format!("读取账号列表失败: {e}"))?;
    let cur_id = state.account_store.current_account_id();
    let Some(recommended) =
        AutoSwitchEngine::pick_recommended_account_now(cur_id.as_deref(), &accounts)
    else {
        emit_toast(&app, "暂无可推荐的切换账号", "info");
        return Err("暂无可推荐的切换账号".to_string());
    };

    quick_switch(app, state, recommended.id, None, None, None).await
}

#[tauri::command]
pub async fn refresh_all_quotas(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<QuotaRefreshBatchResult, String> {
    state.inner().refresh_all_quotas_flow(&app).await
}

#[tauri::command]
pub async fn refresh_account_quota(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_id: String,
) -> Result<Account, String> {
    state
        .inner()
        .refresh_single_account_flow(&app, account_id)
        .await
}

#[tauri::command]
pub async fn update_account_notes_and_2fa(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_id: String,
    tags: Vec<String>,
    notes: Option<String>,
    two_factor_secret: Option<String>,
    phone_number: Option<String>,
) -> Result<Account, String> {
    let mut acc = state
        .account_store
        .load_account(&account_id)
        .map_err(|e| format!("未找到账号: {e}"))?;
    let expected_gen = acc.storage_generation.clone();

    acc.tags = Account::normalize_tags(&tags);
    acc.notes = notes
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    acc.two_factor_secret = two_factor_secret
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    acc.phone_number = phone_number
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let saved = state
        .account_store
        .save_account(&acc, expected_gen.as_deref())
        .map_err(|e| format!("保存账号信息失败: {e}"))?;

    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(&app, format!("已更新 {} 的备注与安全信息", saved.email), "success");
    Ok(saved)
}

#[tauri::command]
pub async fn export_accounts_json(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_ids: Vec<String>,
    include_sensitive_notes: bool,
    target_path: String,
) -> Result<usize, String> {
    let dest = PathBuf::from(target_path.trim());
    if target_path.trim().is_empty() {
        return Err("导出文件路径不能为空".to_string());
    }
    let all = state
        .account_store
        .list_accounts(true)
        .map_err(|e| format!("读取账号列表失败: {e}"))?;

    let selected: Vec<Account> = if account_ids.is_empty() {
        all.iter()
            .map(|a| a.sanitized_for_export(include_sensitive_notes))
            .collect()
    } else {
        let id_set: std::collections::HashSet<&str> =
            account_ids.iter().map(String::as_str).collect();
        all.iter()
            .filter(|a| id_set.contains(a.id.as_str()))
            .map(|a| a.sanitized_for_export(include_sensitive_notes))
            .collect()
    };

    let count = selected.len();
    let bytes = to_pretty_sorted_json(&selected)
        .map_err(|e| format!("序列化导出 JSON 失败: {e}"))?;
    write_atomic(&bytes, &dest, 0o600, false)
        .map_err(|e| format!("写入导出文件失败: {e}"))?;

    emit_toast(&app, format!("已导出 {count} 个账号"), "success");
    Ok(count)
}

#[tauri::command]
pub async fn get_switch_history(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<SwitchHistoryEntry>, String> {
    Ok(state.wakeup_store.load_switch_history())
}

#[tauri::command]
pub async fn clear_switch_history(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state
        .wakeup_store
        .clear_switch_history()
        .map_err(|e| format!("清空切换历史失败: {e}"))?;
    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(&app, "已清空切换历史", "info");
    Ok(())
}

#[tauri::command]
pub async fn build_cli_launch_command(
    state: State<'_, Arc<AppState>>,
    account_id: String,
    working_dir: String,
) -> Result<String, String> {
    let cfg = state.config_store.load();
    let cli_info = ClientDetector::detect_agy_cli(Some(&cfg.antigravity_cli_path));
    let agy_path = cli_info
        .path
        .unwrap_or_else(|| {
            if !cfg.antigravity_cli_path.trim().is_empty() {
                cfg.antigravity_cli_path.clone()
            } else {
                "agy".to_string()
            }
        });

    let inj = state
        .proxy_service
        .build_launch_injection(&account_id, AntigravityLaunchClient::Cli)
        .await;

    Ok(AgyCliLauncher::build_safe_launch_command(
        &agy_path,
        &working_dir,
        &inj.env,
    ))
}

// MARK: - Recycle Bin & Batch Delete

fn emit_recycle_bin_state(app: &AppHandle, state: &AppState) {
    let items = state.recycle_bin_store.list_items();
    let active_job = state.batch_delete_runner.list_jobs().into_iter().next();
    emit_event(
        app,
        EVENT_RECYCLE_BIN_CHANGED,
        &RecycleBinChangedEvent { items, active_job },
    );
}

#[tauri::command]
pub async fn list_recycle_bin(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<RecycleBinSnapshot>, String> {
    Ok(state.recycle_bin_store.list_items())
}

#[tauri::command]
pub async fn move_to_recycle_bin(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_id: String,
) -> Result<RecycleBinItemMeta, String> {
    let grp_store = Arc::clone(&state.account_group_store);
    let cleanup = move |id: &str| {
        grp_store.remove_account_from_default_groups(id);
    };
    let meta = state
        .recycle_bin_store
        .move_to_recycle_bin(&account_id, Some(&cleanup))
        .map_err(|e| format!("移入回收站失败: {e}"))?;
    state.emit_accounts_and_refresh_tray(&app);
    emit_recycle_bin_state(&app, &state);
    emit_toast(&app, format!("已将 {} 移入回收站", meta.email), "info");
    Ok(meta)
}

#[tauri::command]
pub async fn restore_from_recycle_bin(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    recycle_id: String,
) -> Result<Account, String> {
    let restored = state
        .recycle_bin_store
        .restore(&recycle_id)
        .map_err(|e| format!("恢复账号失败: {e}"))?;
    state.emit_accounts_and_refresh_tray(&app);
    emit_recycle_bin_state(&app, &state);
    emit_toast(&app, format!("已恢复账号 {}", restored.email), "success");
    Ok(restored)
}

#[tauri::command]
pub async fn delete_recycle_bin_item(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    recycle_id: String,
) -> Result<(), String> {
    state
        .recycle_bin_store
        .permanently_delete(&[recycle_id]);
    emit_recycle_bin_state(&app, &state);
    emit_toast(&app, "已彻底删除回收站记录", "info");
    Ok(())
}

#[tauri::command]
pub async fn export_and_clear_recycle_bin(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    target_path: String,
) -> Result<usize, String> {
    let dest = PathBuf::from(target_path.trim());
    let count = state
        .recycle_bin_store
        .export_to_file(&dest, true, true)
        .map_err(|e| format!("导出并清空回收站失败: {e}"))?;
    emit_recycle_bin_state(&app, &state);
    emit_toast(&app, format!("已导出并清空回收站（{count} 条）"), "success");
    Ok(count)
}

#[tauri::command]
pub async fn start_batch_delete(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_ids: Vec<String>,
) -> Result<BatchDeleteJob, String> {
    let job = state
        .batch_delete_runner
        .start_job(account_ids)
        .map_err(|e| format!("启动批量删除任务失败: {e}"))?;
    emit_recycle_bin_state(&app, &state);

    // Watch completion in background to emit final refresh
    let st = Arc::clone(state.inner());
    let handle = app.clone();
    let job_id = job.id.clone();
    tokio::spawn(async move {
        for _ in 0..120 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let Some(cur) = st.batch_delete_runner.get_job(&job_id) else {
                break;
            };
            if cur.status != antigravity_core::models::BatchDeleteJobStatus::Running {
                st.emit_accounts_and_refresh_tray(&handle);
                emit_recycle_bin_state(&handle, &st);
                break;
            }
        }
    });

    Ok(job)
}

#[tauri::command]
pub async fn get_batch_delete_job(
    state: State<'_, Arc<AppState>>,
    job_id: Option<String>,
) -> Result<Option<BatchDeleteJob>, String> {
    if let Some(id) = job_id {
        Ok(state.batch_delete_runner.get_job(&id))
    } else {
        Ok(state.batch_delete_runner.list_jobs().into_iter().next())
    }
}

#[tauri::command]
pub async fn pause_batch_delete(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state
        .batch_delete_runner
        .pause(&job_id)
        .map_err(|e| format!("暂停批量删除失败: {e}"))?;
    emit_recycle_bin_state(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn resume_batch_delete(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state
        .batch_delete_runner
        .resume(&job_id)
        .map_err(|e| format!("恢复批量删除失败: {e}"))?;
    emit_recycle_bin_state(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn retry_failed_batch_delete(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state
        .batch_delete_runner
        .retry_failed(&job_id)
        .map_err(|e| format!("重试失败项失败: {e}"))?;
    emit_recycle_bin_state(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn clear_batch_delete_job(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    job_id: String,
) -> Result<(), String> {
    state.batch_delete_runner.clear_job(&job_id);
    emit_recycle_bin_state(&app, &state);
    Ok(())
}
