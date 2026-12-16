//! Local Token Usage scanning, backend analytics aggregation, per-conversation audit,
//! paid account runway window selection, and Post-Compact Context Rehydration Hook management.

use std::sync::Arc;

use antigravity_core::domain::{PaidAccountRunwayEstimate, RunwayBurnRateWindow};
use antigravity_core::models::ConversationAuditDetail;
use antigravity_services::token_usage::{
    PaginatedTokenUsageReport, RehydrateHookService, RehydrateHookStatus, TokenUsageAnalytics,
    TokenUsageFilterState, TokenUsageQuery,
};
use serde::Deserialize;
use tauri::{AppHandle, State};

use crate::events::{emit_toast, TokenUsageUpdatedEvent};
use crate::state::AppState;

/// Accepts either a full `TokenUsageQuery` (with pagination) or a bare `TokenUsageFilterState`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum TokenReportQueryInput {
    Query(TokenUsageQuery),
    Filter(TokenUsageFilterState),
}

impl TokenReportQueryInput {
    fn into_query(self) -> TokenUsageQuery {
        match self {
            Self::Query(q) => q,
            Self::Filter(filter) => TokenUsageQuery {
                filter,
                ..TokenUsageQuery::default()
            },
        }
    }
}

#[tauri::command]
pub async fn refresh_token_usage(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    force: bool,
) -> Result<TokenUsageUpdatedEvent, String> {
    let updated = state
        .refresh_token_usage_and_forecast(&app, force)
        .await;
    Ok(updated)
}

#[tauri::command]
pub async fn query_token_usage_report(
    state: State<'_, Arc<AppState>>,
    filter: TokenReportQueryInput,
) -> Result<PaginatedTokenUsageReport, String> {
    let query = filter.into_query();
    let snapshot = {
        let ui = state.ui.read().unwrap_or_else(|e| e.into_inner());
        ui.token_snapshot.clone()
    };

    let report = tokio::task::spawn_blocking(move || {
        TokenUsageAnalytics::query_report_now(&snapshot, &query)
    })
    .await
    .map_err(|e| format!("Token 聚合分析失败: {e}"))?;

    Ok(report)
}

#[tauri::command]
pub async fn load_conversation_audit(
    state: State<'_, Arc<AppState>>,
    conversation_id: String,
) -> Result<ConversationAuditDetail, String> {
    let scanner = Arc::clone(&state.token_scanner);
    let detail = tokio::task::spawn_blocking(move || scanner.load_conversation_audit(&conversation_id))
        .await
        .map_err(|e| format!("读取会话审计详情失败: {e}"))?;
    Ok(detail)
}

#[tauri::command]
pub async fn set_runway_window(
    state: State<'_, Arc<AppState>>,
    window: RunwayBurnRateWindow,
) -> Result<PaidAccountRunwayEstimate, String> {
    {
        let mut ui = state.ui.write().unwrap_or_else(|e| e.into_inner());
        ui.runway_window = window;
    }
    let accounts = state.account_store.list_accounts(false).unwrap_or_default();
    let cur_id = state.account_store.current_account_id();
    Ok(state.recompute_paid_runway_inner(&accounts, cur_id.as_deref()))
}

#[tauri::command]
pub async fn get_rehydrate_hook_status(
    state: State<'_, Arc<AppState>>,
) -> Result<RehydrateHookStatus, String> {
    let status = tokio::task::spawn_blocking(|| RehydrateHookService::status(None))
        .await
        .map_err(|e| format!("检查上下文恢复 Hook 状态失败: {e}"))?;
    if let Ok(mut ui) = state.ui.write() {
        ui.rehydrate_status = status.clone();
    }
    Ok(status)
}

#[tauri::command]
pub async fn set_rehydrate_hook_enabled(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    enabled: bool,
) -> Result<RehydrateHookStatus, String> {
    let bundled = state.bundled_rehydrate_script_path();
    let status = tokio::task::spawn_blocking(move || {
        RehydrateHookService::set_enabled(enabled, None, bundled.as_deref())
    })
    .await
    .map_err(|e| format!("配置上下文恢复 Hook 失败: {e}"))?
    .map_err(|e| e.to_string())?;

    if let Ok(mut ui) = state.ui.write() {
        ui.rehydrate_status = status.clone();
    }
    emit_toast(
        &app,
        if enabled {
            "已启用压缩后无损上下文恢复 Hook"
        } else {
            "已关闭压缩后无损上下文恢复 Hook"
        },
        "success",
    );
    Ok(status)
}
