//! Proxy routes, multi-instance management, wakeup rules, and batch account verification commands.

use std::sync::Arc;

use antigravity_core::models::{
    AccountProxyRouteView, InstanceRegistryKind, InstanceViewItem, VerificationBatchRecord,
    WakeupTaskRule,
};
use tauri::{AppHandle, State};

use crate::events::{
    emit_event, emit_toast, VerificationProgressEvent, EVENT_VERIFICATION_PROGRESS,
};
use crate::state::AppState;

/// Return safe UI proxy route views for all managed accounts (credentials redacted).
#[tauri::command]
pub async fn list_proxy_routes(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<AccountProxyRouteView>, String> {
    let accounts = state
        .account_store
        .list_accounts(false)
        .map_err(|e| format!("读取账号列表失败: {e}"))?;
    let mut views = Vec::with_capacity(accounts.len());
    for acc in accounts {
        views.push(state.proxy_service.view_for_account(&acc.id).await);
    }
    Ok(views)
}

/// List Desktop and/or IDE managed instances with live process & initialization status.
#[tauri::command]
pub async fn list_instances(
    state: State<'_, Arc<AppState>>,
    kind: Option<InstanceRegistryKind>,
) -> Result<Vec<InstanceViewItem>, String> {
    match kind {
        Some(k) => state
            .instance_manager
            .list_instances(k)
            .await
            .map_err(|e| format!("读取实例列表失败: {e}")),
        None => {
            let mut combined = Vec::new();
            for k in InstanceRegistryKind::ALL {
                if let Ok(items) = state.instance_manager.list_instances(*k).await {
                    combined.extend(items);
                }
            }
            Ok(combined)
        }
    }
}

#[tauri::command]
pub async fn list_wakeup_rules(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<WakeupTaskRule>, String> {
    Ok(state.wakeup_store.load_rules().tasks)
}

#[tauri::command]
pub async fn run_batch_verification(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_ids: Vec<String>,
) -> Result<VerificationBatchRecord, String> {
    let target_ids = if account_ids.is_empty() {
        state
            .account_store
            .list_accounts(true)
            .unwrap_or_default()
            .into_iter()
            .filter(|a| !a.pending_oauth)
            .map(|a| a.id)
            .collect()
    } else {
        account_ids
    };

    let handle = app.clone();
    let progress_cb: antigravity_services::wakeup::VerificationProgressHandler =
        Arc::new(move |result, completed, total| {
            emit_event(
                &handle,
                EVENT_VERIFICATION_PROGRESS,
                &VerificationProgressEvent {
                    result,
                    completed,
                    total,
                },
            );
        });

    let batch = state
        .wakeup_service
        .run_batch_verification(target_ids, None, Some(progress_cb))
        .await
        .map_err(|e| format!("批量验证失败: {e}"))?;

    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!("批量验证完成（共 {} 个账号）", batch.results.len()),
        "success",
    );
    Ok(batch)
}
