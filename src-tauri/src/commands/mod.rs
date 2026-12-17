//! Tauri IPC command modules and top-level application / configuration / window commands.

pub mod accounts;
pub mod auth_import;
pub mod integrations;
pub mod mfa_settings;
pub mod speed_test;
pub mod token_usage;
pub mod updater;

use std::sync::Arc;

use antigravity_core::models::AppConfig;
use antigravity_services::integrations::DeepLinkRouter;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt as AutostartManagerExt;
use tauri_plugin_opener::OpenerExt;

use crate::events::{
    emit_event, emit_toast, BootstrapPayload, DetectedClientsPayload, EVENT_CLIENTS_DETECTED,
    EVENT_CONFIG_CHANGED, EVENT_DEEP_LINK_RECEIVED,
};
use crate::state::AppState;
use crate::tray;

/// Return the full initial application state for the React frontend (main window & tray popover).
#[tauri::command]
pub async fn bootstrap_state(state: State<'_, Arc<AppState>>) -> Result<BootstrapPayload, String> {
    Ok(state.build_bootstrap_payload())
}

/// Reload all on-disk stores, recompute derived state, refresh tray icon, and return a fresh payload.
#[tauri::command]
pub async fn reload_all_data(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<BootstrapPayload, String> {
    state.config_store.invalidate_cache();
    state.account_store.invalidate_cache();
    state.emit_accounts_and_refresh_tray(&app);
    Ok(state.build_bootstrap_payload())
}

#[tauri::command]
pub async fn get_config(state: State<'_, Arc<AppState>>) -> Result<AppConfig, String> {
    Ok(state.config_store.load())
}

/// Persist updated `AppConfig`, sync OS autostart registration, re-render tray icon,
/// and restart WS / Web Report servers when their configuration changes.
#[tauri::command]
pub async fn update_config(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    config: AppConfig,
) -> Result<AppConfig, String> {
    let prev = state.config_store.load();
    state
        .config_store
        .save(&config)
        .map_err(|e| format!("保存配置失败: {e}"))?;

    // Sync macOS / OS autostart if changed
    if prev.launch_at_login != config.launch_at_login {
        let autostart = app.autolaunch();
        if config.launch_at_login {
            let _ = autostart.enable();
        } else {
            let _ = autostart.disable();
        }
    }

    // Restart local WebSocket server if toggled or port changed
    if prev.ws_enabled != config.ws_enabled || prev.ws_port != config.ws_port {
        let new_port = match state.ws_server.start().await {
            Ok(p) if p > 0 => Some(p),
            _ => None,
        };
        if let Ok(mut ui) = state.ui.write() {
            ui.active_ws_port = new_port;
        }
    }

    // Restart Web Report server if toggled / port / token changed
    if prev.report_enabled != config.report_enabled
        || prev.report_port != config.report_port
        || prev.report_token != config.report_token
    {
        let new_port = match state.web_report_server.start().await {
            Ok(p) if p > 0 => Some(p),
            _ => None,
        };
        if let Ok(mut ui) = state.ui.write() {
            ui.active_report_port = new_port;
        }
    }

    // Re-render tray icon immediately
    state.refresh_tray(&app);
    emit_event(&app, EVENT_CONFIG_CHANGED, &config);
    state.updater.refresh_snapshot(&app);

    Ok(config)
}

#[tauri::command]
pub async fn detect_clients(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DetectedClientsPayload, String> {
    let detected = state.detect_clients_now().await;
    emit_event(&app, EVENT_CLIENTS_DETECTED, &detected);
    Ok(detected)
}

/// Parse and handle an incoming `antigravity-view://` / `cockpit-tools://` deep link URL.
#[tauri::command]
pub async fn handle_deep_link(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    raw_url: String,
) -> Result<Option<antigravity_services::integrations::ExternalImportDeepLink>, String> {
    let parsed = DeepLinkRouter::parse(&raw_url);
    if let Some(ref link) = parsed {
        emit_event(&app, EVENT_DEEP_LINK_RECEIVED, link);
        if link.auto_submit {
            if let Some(ref payload) = link.payload {
                let report = state
                    .import_service
                    .import_from_text(payload, None, None)
                    .await;
                state.emit_accounts_and_refresh_tray(&app);
                emit_toast(
                    &app,
                    format!("Deep Link 导入完成：新增 {} 个账号", report.imported_count),
                    "success",
                );
            }
        } else {
            emit_toast(&app, "已收到外部导入链接，请在添加账号弹窗中确认", "info");
        }
    }
    Ok(parsed)
}

#[tauri::command]
pub async fn open_data_dir(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let dir_str = state.paths.root_dir.to_string_lossy().into_owned();
    app.opener()
        .open_path(dir_str, None::<String>)
        .map_err(|e| format!("打开数据目录失败: {e}"))
}

#[tauri::command]
pub async fn show_main_window(app: AppHandle) -> Result<(), String> {
    tray::hide_tray_popover(&app);
    tray::show_main_window(&app);
    Ok(())
}

#[tauri::command]
pub async fn hide_tray_popover(app: AppHandle) -> Result<(), String> {
    tray::hide_tray_popover(&app);
    Ok(())
}

#[tauri::command]
pub async fn quit_app(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.mark_quitting();
    app.exit(0);
    Ok(())
}
