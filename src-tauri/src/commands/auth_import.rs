//! OAuth login flow, multi-source account import, and Refresh Token extraction / recovery / export.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use antigravity_core::crypto::write_atomic;
use antigravity_core::models::{Account, TokenData};
use antigravity_services::auth::{
    AccountImportService, BatchImportReport, ExtractedRefreshToken, LocalAutoImportWatcher,
    OAuthCallbackServer, RefreshTokenExportFormat, RefreshTokenExtractor,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::events::{emit_event, emit_toast, OAuthStatusEvent, EVENT_OAUTH_STATUS};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthStartResult {
    pub auth_url: String,
    pub redirect_uri: String,
    pub state: String,
}

/// Start local OAuth callback server, open Google consent URL in browser, and complete account
/// creation asynchronously in the background (emitting `oauth:status` events).
#[tauri::command]
pub async fn oauth_start_login(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    browser_path: Option<String>,
) -> Result<OAuthStartResult, String> {
    let start_info = state
        .oauth_server
        .start()
        .await
        .map_err(|e| format!("启动 OAuth 回调监听失败: {e}"))?;

    let auth_url = state
        .oauth_service
        .build_auth_url(&start_info.redirect_uri, &start_info.state)
        .map_err(|e| format!("构造授权 URL 失败: {e}"))?
        .to_string();

    let cfg = state.config_store.load();
    let (preferred_browser, custom_path) = match browser_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) if custom.starts_with('/') || custom.contains(":\\") => {
            ("custom".to_string(), custom.to_string())
        }
        Some(browser_id) => (browser_id.to_string(), cfg.custom_browser_path.clone()),
        None => (cfg.preferred_browser.clone(), cfg.custom_browser_path.clone()),
    };

    if let Err(err) =
        OAuthCallbackServer::open_in_browser(&auth_url, &preferred_browser, &custom_path)
    {
        tracing::warn!("Failed to open browser automatically: {err}");
    }

    emit_event(
        &app,
        EVENT_OAUTH_STATUS,
        &OAuthStatusEvent {
            stage: "started".to_string(),
            auth_url: Some(auth_url.clone()),
            redirect_uri: Some(start_info.redirect_uri.clone()),
            account: None,
            error: None,
        },
    );

    // Spawn background waiter for browser redirect or manual callback
    let st = Arc::clone(state.inner());
    let handle = app.clone();
    let redirect_uri = start_info.redirect_uri.clone();
    tokio::spawn(async move {
        match st.oauth_server.wait_for_callback(None).await {
            Ok(cb) => match complete_oauth_exchange(&st, &cb.code, &redirect_uri).await {
                Ok(saved) => {
                    st.emit_accounts_and_refresh_tray(&handle);
                    let _ = st
                        .quota_scheduler
                        .enqueue_follow_up_refresh(saved.id.clone())
                        .await;
                    emit_event(
                        &handle,
                        EVENT_OAUTH_STATUS,
                        &OAuthStatusEvent {
                            stage: "succeeded".to_string(),
                            auth_url: None,
                            redirect_uri: Some(redirect_uri),
                            account: Some(saved.clone()),
                            error: None,
                        },
                    );
                    emit_toast(&handle, format!("OAuth 登录成功：{}", saved.email), "success");
                }
                Err(err) => {
                    emit_event(
                        &handle,
                        EVENT_OAUTH_STATUS,
                        &OAuthStatusEvent {
                            stage: "failed".to_string(),
                            auth_url: None,
                            redirect_uri: Some(redirect_uri),
                            account: None,
                            error: Some(err.clone()),
                        },
                    );
                    emit_toast(&handle, format!("OAuth 换取凭据失败：{err}"), "error");
                }
            },
            Err(err) => {
                let cancelled = matches!(err, antigravity_services::ServiceError::Cancelled(_));
                emit_event(
                    &handle,
                    EVENT_OAUTH_STATUS,
                    &OAuthStatusEvent {
                        stage: if cancelled { "cancelled" } else { "failed" }.to_string(),
                        auth_url: None,
                        redirect_uri: Some(redirect_uri),
                        account: None,
                        error: if cancelled { None } else { Some(err.to_string()) },
                    },
                );
            }
        }
    });

    Ok(OAuthStartResult {
        auth_url,
        redirect_uri: start_info.redirect_uri,
        state: start_info.state,
    })
}

async fn complete_oauth_exchange(
    state: &AppState,
    code: &str,
    redirect_uri: &str,
) -> Result<Account, String> {
    let now = Utc::now().timestamp();
    let exchanged = state
        .oauth_service
        .exchange_code(code, redirect_uri)
        .await
        .map_err(|e| e.to_string())?;
    let refresh_token = exchanged
        .refresh_token
        .clone()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Google OAuth 未返回 refresh_token，请撤销应用授权后重试".to_string())?;
    let user_info = state
        .oauth_service
        .fetch_user_info(&exchanged.access_token)
        .await
        .map_err(|e| e.to_string())?;

    let email = user_info.email.trim().to_string();
    if email.is_empty() {
        return Err("无法从 Google 账户信息中读取邮箱".to_string());
    }

    let mut account = Account::new(&email);
    account.name = user_info.resolved_display_name();
    account.token = TokenData::new(
        exchanged.access_token,
        refresh_token,
        exchanged.expires_in,
        now + exchanged.expires_in,
        exchanged
            .token_type
            .unwrap_or_else(|| "Bearer".to_string()),
        exchanged.id_token,
        Some(email),
        None,
        None,
        false,
        Some(antigravity_services::auth::GoogleOAuthService::CLIENT_KEY.to_string()),
        exchanged.scope,
    );
    account.pending_oauth = false;

    state
        .account_store
        .upsert_account(account, false)
        .map_err(|e| format!("保存账号失败: {e}"))
}

#[tauri::command]
pub async fn oauth_cancel_login(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state.oauth_server.cancel().await;
    emit_event(
        &app,
        EVENT_OAUTH_STATUS,
        &OAuthStatusEvent {
            stage: "cancelled".to_string(),
            auth_url: None,
            redirect_uri: None,
            account: None,
            error: None,
        },
    );
    Ok(())
}

/// Submit a manually copied OAuth callback URL/query string.
/// If a background `oauth_start_login` listener is active, feeds it; otherwise exchanges directly.
#[tauri::command]
pub async fn oauth_submit_manual_callback(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    raw_url: String,
) -> Result<Option<Account>, String> {
    let active_redirect = state.oauth_server.active_redirect_uri().await;
    let parsed = state
        .oauth_server
        .submit_manual_callback(&raw_url)
        .await
        .map_err(|e| format!("解析回调链接失败: {e}"))?;

    if active_redirect.is_some() {
        // The background waiter task started by `oauth_start_login` receives `parsed` and finishes exchange.
        return Ok(None);
    }

    // Fallback: user pasted a callback URL containing its own redirect URI without an active listener
    let trimmed_raw = raw_url.trim();
    let candidate_url = if trimmed_raw.starts_with("http://") || trimmed_raw.starts_with("https://")
    {
        trimmed_raw.to_string()
    } else if trimmed_raw
        .split_once('?')
        .is_some_and(|(before_q, _)| !before_q.starts_with('/') && !before_q.contains('='))
    {
        format!("http://{trimmed_raw}")
    } else {
        trimmed_raw.to_string()
    };
    let redirect_uri = tauri::Url::parse(&candidate_url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
        .map(|mut u| {
            u.set_query(None);
            u.set_fragment(None);
            u.to_string()
        })
        .ok_or_else(|| "当前没有进行中的 OAuth 会话，请提供包含完整回调地址的 URL".to_string())?;

    let saved = complete_oauth_exchange(&state, &parsed.code, &redirect_uri).await?;
    state.emit_accounts_and_refresh_tray(&app);
    let _ = state
        .quota_scheduler
        .enqueue_follow_up_refresh(saved.id.clone())
        .await;
    emit_toast(&app, format!("OAuth 登录成功：{}", saved.email), "success");
    Ok(Some(saved))
}

// MARK: - Multi-Source Account Import

#[tauri::command]
pub async fn import_from_text(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    text: String,
) -> Result<BatchImportReport, String> {
    let report = state
        .import_service
        .import_from_text(&text, None, None)
        .await;
    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!(
            "导入完成：新增 {}，更新 {}，草稿 {}",
            report.imported_count, report.updated_count, report.pending_draft_count
        ),
        "success",
    );
    Ok(report)
}

#[tauri::command]
pub async fn import_from_files(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    paths: Vec<String>,
) -> Result<BatchImportReport, String> {
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let report = state
        .import_service
        .import_from_files(&path_bufs, None)
        .await;
    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!(
            "文件导入完成：新增 {}，更新 {}，草稿 {}",
            report.imported_count, report.updated_count, report.pending_draft_count
        ),
        "success",
    );
    Ok(report)
}

#[tauri::command]
pub async fn import_from_cockpit_tools(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<BatchImportReport, String> {
    let imp = Arc::clone(&state.import_service);
    let report = tokio::task::spawn_blocking(move || imp.import_from_cockpit_tools_read_only(None))
        .await
        .map_err(|e| format!("导入任务执行失败: {e}"))?
        .map_err(|e| format!("从 Cockpit Tools 导入失败: {e}"))?;

    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!(
            "已从 Cockpit Tools 迁移 {} 个账号",
            report.imported_count + report.updated_count
        ),
        "success",
    );
    Ok(report)
}

#[tauri::command]
pub async fn import_from_local_client(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<BatchImportReport, String> {
    let mut report = BatchImportReport::default();
    let mut candidate_rts: Vec<String> = Vec::new();

    for db_path in LocalAutoImportWatcher::default_state_vscdb_candidates() {
        if let Some(rt) = AccountImportService::read_refresh_token_from_state_vscdb(&db_path) {
            if !candidate_rts.contains(&rt) {
                candidate_rts.push(rt);
            }
        }
    }

    for fallback_path in [
        RefreshTokenExtractor::default_standalone_fallback_path(),
        RefreshTokenExtractor::default_cli_token_file_path(),
    ] {
        if let Some(rt) = AccountImportService::read_refresh_token_from_fallback_file(&fallback_path)
        {
            if !candidate_rts.contains(&rt) {
                candidate_rts.push(rt);
            }
        }
    }

    if candidate_rts.is_empty() {
        report
            .errors
            .push("未在本机 Antigravity 客户端凭据中找到可导入的 Refresh Token".to_string());
        return Ok(report);
    }

    for rt in candidate_rts {
        match state.import_service.authenticate_from_refresh_token(&rt).await {
            Ok(acc) => match state.account_store.upsert_account(acc, false) {
                Ok(_) => report.imported_count += 1,
                Err(e) => report.errors.push(format!("保存账号失败: {e}")),
            },
            Err(e) => report.errors.push(format!("校验本机凭据失败: {e}")),
        }
    }

    state.emit_accounts_and_refresh_tray(&app);
    if report.imported_count > 0 {
        emit_toast(
            &app,
            format!("已从本机客户端导入 {} 个账号", report.imported_count),
            "success",
        );
    }
    Ok(report)
}

#[tauri::command]
pub async fn import_from_legacy_tools(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<BatchImportReport, String> {
    let imp = Arc::clone(&state.import_service);
    let report = tokio::task::spawn_blocking(move || imp.import_from_legacy_tools(None))
        .await
        .map_err(|e| format!("导入任务执行失败: {e}"))?
        .map_err(|e| format!("从旧版工具导入失败: {e}"))?;

    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!("从旧版目录导入 {} 个账号", report.imported_count),
        "success",
    );
    Ok(report)
}

// MARK: - Refresh Token Extraction, Recovery & Export

#[tauri::command]
pub async fn extract_refresh_tokens(
    state: State<'_, Arc<AppState>>,
    account_ids: Option<Vec<String>>,
    include_local_fallback: bool,
    include_keychain: bool,
) -> Result<Vec<ExtractedRefreshToken>, String> {
    let all = state
        .account_store
        .list_accounts(true)
        .map_err(|e| format!("读取账号失败: {e}"))?;
    let cur_id = state.account_store.current_account_id();

    let filtered: Vec<Account> = match account_ids {
        Some(ids) if !ids.is_empty() => {
            let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
            all.into_iter()
                .filter(|a| set.contains(a.id.as_str()))
                .collect()
        }
        _ => all,
    };

    let extracted = tokio::task::spawn_blocking(move || {
        RefreshTokenExtractor::extract_all(
            &filtered,
            cur_id.as_deref(),
            include_local_fallback,
            include_keychain,
        )
    })
    .await
    .map_err(|e| format!("提取 RT 任务失败: {e}"))?;

    Ok(extracted)
}

#[tauri::command]
pub async fn persist_recovered_rt(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    account_id: String,
    refresh_token: String,
) -> Result<Account, String> {
    let clean_rt = refresh_token.trim().to_string();
    if clean_rt.is_empty() {
        return Err("Refresh Token 不能为空".to_string());
    }

    let mut acc = state
        .account_store
        .load_account(&account_id)
        .map_err(|e| format!("未找到目标账号: {e}"))?;
    let expected_gen = acc.storage_generation.clone();
    acc.token.refresh_token = clean_rt;
    if acc.pending_oauth {
        acc.pending_oauth = false;
    }

    let saved = state
        .account_store
        .save_account(&acc, expected_gen.as_deref())
        .map_err(|e| format!("写回 RT 失败: {e}"))?;

    state.emit_accounts_and_refresh_tray(&app);
    emit_toast(
        &app,
        format!("已将补提的 RT 写入账号库（{}）", saved.email),
        "success",
    );
    Ok(saved)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RefreshTokenExportInput {
    Items(Vec<ExtractedRefreshToken>),
    AccountIds(Vec<String>),
}

#[tauri::command]
pub async fn export_refresh_tokens(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    items_or_ids: RefreshTokenExportInput,
    format: RefreshTokenExportFormat,
    target_path: String,
) -> Result<usize, String> {
    let trimmed_path = target_path.trim();
    if trimmed_path.is_empty() {
        return Err("导出文件路径不能为空".to_string());
    }

    let items: Vec<ExtractedRefreshToken> = match items_or_ids {
        RefreshTokenExportInput::Items(list) => list,
        RefreshTokenExportInput::AccountIds(ids) => {
            let all = state
                .account_store
                .list_accounts(true)
                .map_err(|e| format!("读取账号失败: {e}"))?;
            let cur_id = state.account_store.current_account_id();
            let filtered: Vec<Account> = if ids.is_empty() {
                all
            } else {
                let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                all.into_iter()
                    .filter(|a| set.contains(a.id.as_str()))
                    .collect()
            };
            RefreshTokenExtractor::extract_all(&filtered, cur_id.as_deref(), true, false)
        }
    };

    let valid_count = items.iter().filter(|i| i.has_token()).count();
    let formatted = RefreshTokenExtractor::format_export(&items, format);
    write_atomic(formatted.as_bytes(), &PathBuf::from(trimmed_path), 0o600, false)
        .map_err(|e| format!("写入导出文件失败: {e}"))?;

    emit_toast(&app, format!("已导出 {valid_count} 条 Refresh Token"), "success");
    Ok(valid_count)
}
