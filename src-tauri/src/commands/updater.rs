//! Tauri IPC commands for the in-app auto-updater.

use std::sync::Arc;

use antigravity_core::models::UpdaterConfig;
use antigravity_core::paths::DataPaths;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::events::{emit_event, EVENT_UPDATER_OPEN_DIALOG};
use crate::state::AppState;
use crate::tray;
use crate::updater::{UpdateState, UpdaterOpenDialogEvent, UpdaterSnapshotPayload};

#[tauri::command]
pub async fn updater_get_state(
    state: State<'_, Arc<AppState>>,
) -> Result<UpdaterSnapshotPayload, String> {
    Ok(state.updater.snapshot())
}

#[tauri::command]
pub async fn updater_check(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    manual: bool,
) -> Result<UpdateState, String> {
    Ok(state.updater.check_for_updates(&app, manual).await)
}

#[tauri::command]
pub async fn updater_download(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state.updater.download_update(&app).await
}

#[tauri::command]
pub async fn updater_cancel_download(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state.updater.cancel_download(&app);
    Ok(())
}

#[tauri::command]
pub async fn updater_install_and_restart(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    force_close_sidecar: bool,
) -> Result<(), String> {
    state
        .updater
        .install_and_restart(&app, state.inner(), force_close_sidecar)
        .await
}

#[tauri::command]
pub async fn updater_skip_version(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    version: String,
) -> Result<UpdaterConfig, String> {
    state.updater.skip_version(&app, version)
}

#[tauri::command]
pub async fn updater_clear_skipped_version(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<UpdaterConfig, String> {
    state.updater.clear_skipped_version(&app)
}

#[tauri::command]
pub async fn updater_remind_later(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    hours: u32,
) -> Result<UpdaterConfig, String> {
    state.updater.remind_later(&app, hours)
}

#[tauri::command]
pub async fn updater_save_config(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    config: UpdaterConfig,
) -> Result<UpdaterConfig, String> {
    state.updater.save_config(&app, config)
}

#[tauri::command]
pub async fn updater_open_dialog_from_tray(app: AppHandle) -> Result<(), String> {
    tray::hide_tray_popover(&app);
    tray::show_main_window(&app);
    emit_event(
        &app,
        EVENT_UPDATER_OPEN_DIALOG,
        &UpdaterOpenDialogEvent {
            source: "tray".to_string(),
        },
    );
    Ok(())
}

#[tauri::command]
pub async fn updater_open_installer_dir(app: AppHandle) -> Result<(), String> {
    let dir = DataPaths::updater_temp_dir();
    let _ = std::fs::create_dir_all(&dir);
    let dir_str = dir.to_string_lossy().into_owned();
    app.opener()
        .open_path(dir_str, None::<String>)
        .map_err(|e| format!("打开安装包临时目录失败: {e}"))
}

#[tauri::command]
pub async fn updater_restart_app(app: AppHandle) -> Result<(), String> {
    app.restart();
}
