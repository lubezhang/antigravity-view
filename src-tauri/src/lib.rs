//! Tauri 2 host shell for Antigravity View.

pub mod commands;
pub mod events;
pub mod state;
pub mod tray;
pub mod updater;

use std::sync::Arc;

use antigravity_core::models::WindowCloseBehavior;
use antigravity_services::integrations::DeepLinkRouter;
use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;

use crate::events::{emit_event, emit_toast, EVENT_DEEP_LINK_RECEIVED};
use crate::state::AppState;

fn handle_deep_link_urls(app: &tauri::AppHandle, urls: Vec<String>) {
    let Some(state) = app.try_state::<Arc<AppState>>() else {
        return;
    };
    for raw in urls {
        if let Some(parsed) = DeepLinkRouter::parse(&raw) {
            tray::show_main_window(app);
            emit_event(app, EVENT_DEEP_LINK_RECEIVED, &parsed);
            if parsed.auto_submit {
                if let Some(payload) = parsed.payload.clone() {
                    let st = Arc::clone(state.inner());
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let report = st
                            .import_service
                            .import_from_text(&payload, None, None)
                            .await;
                        st.emit_accounts_and_refresh_tray(&handle);
                        emit_toast(
                            &handle,
                            format!("Deep Link 导入完成：新增 {} 个账号", report.imported_count),
                            "success",
                        );
                    });
                }
            } else {
                emit_toast(app, "已收到外部导入链接，请在添加账号弹窗中确认", "info");
            }
        }
    }
}

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    #[cfg_attr(debug_assertions, allow(unused_mut))]
    let mut builder = tauri::Builder::default();

    // Disable single-instance lock in debug/dev mode so `tauri dev` hot-restarts
    // and coexists cleanly with an installed release app.
    #[cfg(not(debug_assertions))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            tray::show_main_window(app);
            let deep_links: Vec<String> = argv
                .into_iter()
                .filter(|arg| {
                    let lower = arg.to_ascii_lowercase();
                    lower.starts_with("antigravity-view://")
                        || lower.starts_with("cockpit-tools://")
                        || lower.starts_with("cockpittools://")
                })
                .collect();
            if !deep_links.is_empty() {
                handle_deep_link_urls(app, deep_links);
            }
        }));
    }

    let app = builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let resources_dir = app.path().resource_dir().ok();

            let state = Arc::new(
                AppState::new(resources_dir)
                    .map_err(std::io::Error::other)?,
            );
            app.manage(Arc::clone(&state));

            // Setup native macOS / desktop tray icon & popover vibrancy
            if let Err(err) = tray::setup_tray(&handle) {
                tracing::error!("Failed to setup tray icon: {err}");
            }

            // Respect start_minimized on launch
            let cfg = state.config_store.load();
            if cfg.start_minimized {
                if let Some(main_win) = app.get_webview_window("main") {
                    let _ = main_win.hide();
                }
            }

            // Forward runtime deep-link open events
            let handle_for_dl = handle.clone();
            app.deep_link().on_open_url(move |event| {
                let urls: Vec<String> = event.urls().into_iter().map(|u| u.to_string()).collect();
                handle_deep_link_urls(&handle_for_dl, urls);
            });

            // Check startup deep-link URLs
            if let Ok(Some(start_urls)) = app.deep_link().get_current() {
                let urls: Vec<String> = start_urls.into_iter().map(|u| u.to_string()).collect();
                handle_deep_link_urls(&handle, urls);
            }

            // Spawn non-blocking background bootstrap (hooks, client detection, 6+ daemons, initial token scan)
            let state_boot = Arc::clone(&state);
            let handle_boot = handle.clone();
            tauri::async_runtime::spawn(async move {
                state_boot.bootstrap(handle_boot).await;
            });

            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            ("tray-popover", WindowEvent::Focused(false)) => {
                let _ = window.hide();
            }
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                let app = window.app_handle();
                if let Some(state) = app.try_state::<Arc<AppState>>() {
                    if state.is_quitting() {
                        return;
                    }
                    let cfg = state.config_store.load();
                    if cfg.close_behavior != WindowCloseBehavior::Quit {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            // App / Config / Window
            commands::bootstrap_state,
            commands::reload_all_data,
            commands::get_config,
            commands::update_config,
            commands::detect_clients,
            commands::handle_deep_link,
            commands::open_data_dir,
            commands::show_main_window,
            commands::hide_tray_popover,
            commands::quit_app,
            // Accounts & Switching
            commands::accounts::list_accounts,
            commands::accounts::quick_switch,
            commands::accounts::launch_current_client,
            commands::accounts::switch_to_recommended,
            commands::accounts::refresh_all_quotas,
            commands::accounts::refresh_account_quota,
            commands::accounts::update_account_notes_and_2fa,
            commands::accounts::export_accounts_json,
            commands::accounts::get_switch_history,
            commands::accounts::clear_switch_history,
            commands::accounts::build_cli_launch_command,
            // Recycle Bin & Batch Delete
            commands::accounts::list_recycle_bin,
            commands::accounts::move_to_recycle_bin,
            commands::accounts::restore_from_recycle_bin,
            commands::accounts::delete_recycle_bin_item,
            commands::accounts::export_and_clear_recycle_bin,
            commands::accounts::start_batch_delete,
            commands::accounts::get_batch_delete_job,
            commands::accounts::pause_batch_delete,
            commands::accounts::resume_batch_delete,
            commands::accounts::retry_failed_batch_delete,
            commands::accounts::clear_batch_delete_job,
            // Auth, Import & Refresh Tokens
            commands::auth_import::oauth_start_login,
            commands::auth_import::oauth_cancel_login,
            commands::auth_import::oauth_submit_manual_callback,
            commands::auth_import::import_from_text,
            commands::auth_import::import_from_files,
            commands::auth_import::import_from_cockpit_tools,
            commands::auth_import::import_from_local_client,
            commands::auth_import::import_from_legacy_tools,
            commands::auth_import::extract_refresh_tokens,
            commands::auth_import::persist_recovered_rt,
            commands::auth_import::export_refresh_tokens,
            // Token Usage & Forecast
            commands::token_usage::refresh_token_usage,
            commands::token_usage::query_token_usage_report,
            commands::token_usage::load_conversation_audit,
            commands::token_usage::set_runway_window,
            commands::token_usage::get_rehydrate_hook_status,
            commands::token_usage::set_rehydrate_hook_enabled,
            // Speed Test
            commands::speed_test::get_speed_test_state,
            commands::speed_test::start_speed_test,
            commands::speed_test::cancel_speed_test,
            commands::speed_test::start_idle_keep_alive,
            commands::speed_test::cancel_idle_keep_alive,
            commands::speed_test::refresh_system_proxy,
            commands::speed_test::delete_speed_test_report,
            commands::speed_test::clear_speed_test_history,
            commands::speed_test::format_speed_test_markdown,
            // 2FA Vault & Backup / WebDAV
            commands::mfa_settings::list_mfa_entries,
            commands::mfa_settings::save_mfa_entry,
            commands::mfa_settings::delete_mfa_entry,
            commands::mfa_settings::parse_otpauth_uri,
            commands::mfa_settings::create_local_backup,
            commands::mfa_settings::restore_local_backup,
            commands::mfa_settings::list_webdav_backups,
            commands::mfa_settings::restore_webdav_backup,
            commands::mfa_settings::migrate_backup_dir,
            commands::mfa_settings::cancel_backup_migration,
            // Integrations / Proxy / Instances / Wakeup
            commands::integrations::list_proxy_routes,
            commands::integrations::list_instances,
            commands::integrations::list_wakeup_rules,
            commands::integrations::run_batch_verification,
            // Auto Updater
            commands::updater::updater_get_state,
            commands::updater::updater_check,
            commands::updater::updater_download,
            commands::updater::updater_cancel_download,
            commands::updater::updater_install_and_restart,
            commands::updater::updater_skip_version,
            commands::updater::updater_clear_skipped_version,
            commands::updater::updater_remind_later,
            commands::updater::updater_save_config,
            commands::updater::updater_open_dialog_from_tray,
            commands::updater::updater_open_installer_dir,
            commands::updater::updater_restart_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Antigravity View");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { .. } | RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<Arc<AppState>>() {
                let st = Arc::clone(state.inner());
                tauri::async_runtime::block_on(async move {
                    st.shutdown_gracefully().await;
                });
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            if !has_visible_windows {
                tray::show_main_window(app_handle);
            }
        }
        _ => {}
    });
}
