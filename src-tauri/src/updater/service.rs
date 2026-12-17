//! Core auto-updater state machine, scheduler, two-phase mirror download, and safe install orchestration.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use antigravity_core::models::{AppConfig, UpdaterConfig};
use antigravity_core::paths::DataPaths;
use antigravity_core::storage::ConfigStore;
use antigravity_services::token_usage::RehydrateHookService;
use chrono::Utc;
use semver::Version;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::events::{
    emit_event, emit_toast, EVENT_CONFIG_CHANGED, EVENT_UPDATER_DOWNLOAD_PROGRESS,
    EVENT_UPDATER_STATE_CHANGED,
};
use crate::state::AppState;
use crate::updater::lifecycle;
use crate::updater::models::{
    current_app_version, current_build_number, current_target_platform, DownloadProgress,
    UpdateError, UpdateErrorCode, UpdateInfo, UpdateState, UpdaterSnapshotPayload,
    GITHUB_RELEASES_PAGE_URL,
};
use crate::updater::network::{
    build_manifest_endpoints, describe_effective_proxy, normalize_mirror_prefix,
    resolve_effective_proxy, rewrite_github_url_with_mirror,
};

const STARTUP_CHECK_DELAY_SECS: u64 = 15;
const MANIFEST_TIMEOUT_SECS: u64 = 15;
const CONNECT_TIMEOUT_SECS: u64 = 15;
const STREAM_READ_IDLE_TIMEOUT_SECS: u64 = 30;
const DOWNLOAD_TIMEOUT_SECS: u64 = 600;
const PROGRESS_EMIT_MIN_INTERVAL_MS: u128 = 100;

struct CachedUpdate {
    update: Update,
    original_download_url: Url,
    info: UpdateInfo,
    downloaded_bytes: Option<Vec<u8>>,
    sha256: Option<String>,
}

struct InnerState {
    state: UpdateState,
    cached: Option<CachedUpdate>,
    download_cancel: Option<CancellationToken>,
    scheduler_cancel: Option<CancellationToken>,
    just_upgraded_version: Option<String>,
}

pub struct UpdaterManager {
    paths: DataPaths,
    config_store: Arc<ConfigStore>,
    inner: Mutex<InnerState>,
    op_lock: AsyncMutex<()>,
}

impl UpdaterManager {
    pub fn new(paths: DataPaths, config_store: Arc<ConfigStore>) -> Self {
        Self {
            paths,
            config_store,
            inner: Mutex::new(InnerState {
                state: UpdateState::Idle,
                cached: None,
                download_cancel: None,
                scheduler_cancel: None,
                just_upgraded_version: None,
            }),
            op_lock: AsyncMutex::new(()),
        }
    }

    /// Build a complete snapshot suitable for IPC commands, `BootstrapPayload`, and `updater:state_changed`.
    pub fn snapshot(&self) -> UpdaterSnapshotPayload {
        let cfg = self.config_store.load();
        let (state, just_upgraded_version) = self
            .inner
            .lock()
            .map(|g| (g.state.clone(), g.just_upgraded_version.clone()))
            .unwrap_or((UpdateState::Idle, None));
        UpdaterSnapshotPayload {
            current_version: current_app_version().to_string(),
            build_number: current_build_number(),
            target_platform: current_target_platform().to_string(),
            state,
            effective_proxy_summary: describe_effective_proxy(&cfg),
            config: cfg.updater,
            release_page_url: GITHUB_RELEASES_PAGE_URL.to_string(),
            just_upgraded_version,
        }
    }

    fn emit_snapshot(&self, app: &AppHandle) {
        let snap = self.snapshot();
        emit_event(app, EVENT_UPDATER_STATE_CHANGED, &snap);
    }

    /// Re-broadcast snapshot (e.g. after global proxy / outbound toggle changes in settings).
    pub fn refresh_snapshot(&self, app: &AppHandle) {
        self.emit_snapshot(app);
    }

    fn set_state_and_emit(&self, app: &AppHandle, next: UpdateState) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.state = next;
        }
        self.emit_snapshot(app);
    }

    /// Run post-update boot verification hook (including RehydrateHook script refresh)
    /// and start delayed startup + periodic background checks.
    pub fn start_background_scheduler(
        self: &Arc<Self>,
        app: AppHandle,
        bundled_rehydrate_script: Option<PathBuf>,
    ) {
        // 1. Check whether we just restarted into a newly installed version
        if let Some(upgraded_version) = lifecycle::consume_post_update_marker(&self.paths) {
            if let Ok(mut guard) = self.inner.lock() {
                guard.just_upgraded_version = Some(upgraded_version.clone());
            }
            // Refresh bundled cockpit_rehydrate_after_compact.py when RehydrateHook is installed
            tokio::task::spawn_blocking(move || {
                let status = RehydrateHookService::status(None);
                if status.enabled {
                    if let Err(err) = RehydrateHookService::set_enabled(
                        true,
                        None,
                        bundled_rehydrate_script.as_deref(),
                    ) {
                        tracing::warn!("Post-update RehydrateHook script refresh failed: {err}");
                    } else {
                        tracing::info!("Post-update RehydrateHook script refreshed successfully");
                    }
                }
            });
            self.emit_snapshot(&app);
        }

        self.spawn_scheduler_loop(app, true);
    }

    /// Reload periodic background check timer after `UpdaterConfig` changes.
    pub fn reload_scheduler(self: &Arc<Self>, app: AppHandle) {
        self.spawn_scheduler_loop(app, false);
    }

    fn spawn_scheduler_loop(self: &Arc<Self>, app: AppHandle, run_initial_check: bool) {
        let cancel = CancellationToken::new();
        let child = cancel.clone();
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(prev) = guard.scheduler_cancel.replace(cancel) {
                prev.cancel();
            }
        }

        // In debug builds, disable background auto-checks unless explicit mock endpoint is provided.
        let allow_auto = !cfg!(debug_assertions)
            || std::env::var("ANTIGRAVITY_VIEW_UPDATER_ENDPOINT")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
        if !allow_auto {
            return;
        }

        let manager = Arc::clone(self);
        tokio::spawn(async move {
            if run_initial_check {
                tokio::select! {
                    _ = child.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(STARTUP_CHECK_DELAY_SECS)) => {}
                }
                if child.is_cancelled() {
                    return;
                }
                let cfg = manager.config_store.load();
                if cfg.updater.auto_check_enabled && cfg.global_outbound_enabled {
                    let _ = manager.check_for_updates(&app, false).await;
                }
            }

            loop {
                let interval_hours = manager.config_store.load().updater.check_interval_hours;
                if interval_hours == 0 {
                    // Startup-only mode: wait until cancelled or reloaded
                    child.cancelled().await;
                    break;
                }
                let sleep_dur = Duration::from_secs(u64::from(interval_hours) * 3600);
                tokio::select! {
                    _ = child.cancelled() => break,
                    _ = tokio::time::sleep(sleep_dur) => {
                        if child.is_cancelled() {
                            break;
                        }
                        let cfg = manager.config_store.load();
                        if cfg.updater.auto_check_enabled && cfg.global_outbound_enabled {
                            let _ = manager.check_for_updates(&app, false).await;
                        }
                    }
                }
            }
        });
    }

    /// Cancel active background scheduler and any in-flight download during app shutdown.
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(c) = guard.scheduler_cancel.take() {
                c.cancel();
            }
            if let Some(c) = guard.download_cancel.take() {
                c.cancel();
            }
        }
    }

    /// Check for updates. When `manual == true`, bypasses skipped-version & remind-later filters.
    pub async fn check_for_updates(
        self: &Arc<Self>,
        app: &AppHandle,
        manual: bool,
    ) -> UpdateState {
        // Single-flight guard: do not interrupt active checking / downloading / installing
        {
            if let Ok(guard) = self.inner.lock() {
                match &guard.state {
                    UpdateState::Checking { .. }
                    | UpdateState::Downloading { .. }
                    | UpdateState::Installing { .. } => {
                        return guard.state.clone();
                    }
                    _ => {}
                }
            }
        }

        let _op_guard = self.op_lock.lock().await;
        let cfg = self.config_store.load();

        if !cfg.global_outbound_enabled {
            if !manual {
                return self.snapshot().state;
            }
            let err = UpdateError::new(
                UpdateErrorCode::OutboundDisabled,
                "当前已关闭全局外连总开关，无法检查更新。",
                None,
                true,
                Some("open_settings_network"),
            );
            let next = UpdateState::Error {
                error: err,
                info: None,
            };
            self.set_state_and_emit(app, next.clone());
            return next;
        }

        if !has_effective_pubkey(app) {
            if !manual {
                return self.snapshot().state;
            }
            let err = UpdateError::new(
                UpdateErrorCode::NotConfigured,
                "当前构建尚未配置有效的 minisign 更新验签公钥，暂无法使用应用内更新。请前往 GitHub Releases 手动下载。",
                Some("plugins.updater.pubkey is empty".to_string()),
                false,
                Some("open_release_page"),
            );
            let next = UpdateState::Error {
                error: err,
                info: None,
            };
            self.set_state_and_emit(app, next.clone());
            return next;
        }

        let resolved_proxy = match resolve_effective_proxy(&cfg) {
            Ok(p) => p,
            Err(detail) => {
                if !manual {
                    return self.snapshot().state;
                }
                let err = UpdateError::new(
                    UpdateErrorCode::ProxyError,
                    "更新代理配置无效，请检查代理地址格式。",
                    Some(detail),
                    true,
                    Some("open_release_page"),
                );
                let next = UpdateState::Error {
                    error: err,
                    info: None,
                };
                self.set_state_and_emit(app, next.clone());
                return next;
            }
        };

        let endpoints = match build_manifest_endpoints(&cfg) {
            Ok(eps) => eps,
            Err(detail) => {
                if !manual {
                    return self.snapshot().state;
                }
                let err = UpdateError::new(
                    UpdateErrorCode::ManifestInvalid,
                    "镜像加速地址配置无效，请检查是否为合法 HTTPS 前缀。",
                    Some(detail),
                    true,
                    Some("open_release_page"),
                );
                let next = UpdateState::Error {
                    error: err,
                    info: None,
                };
                self.set_state_and_emit(app, next.clone());
                return next;
            }
        };

        self.set_state_and_emit(app, UpdateState::Checking { manual });

        let mut builder = app
            .updater_builder()
            .timeout(Duration::from_secs(MANIFEST_TIMEOUT_SECS))
            .configure_client(|client| {
                client
                    .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
                    .read_timeout(Duration::from_secs(STREAM_READ_IDLE_TIMEOUT_SECS))
            });

        // Optional pubkey override for local mock testing (debug builds only)
        #[cfg(debug_assertions)]
        if let Ok(pubkey_override) = std::env::var("ANTIGRAVITY_VIEW_UPDATER_PUBKEY") {
            let trimmed = pubkey_override.trim();
            if !trimmed.is_empty() {
                builder = builder.pubkey(trimmed.to_string());
            }
        }

        builder = match builder.endpoints(endpoints) {
            Ok(b) => b,
            Err(e) => {
                let next = self.handle_check_failure(app, manual, e.to_string());
                return next;
            }
        };

        if let Some(proxy_url) = resolved_proxy.url.clone() {
            builder = builder.proxy(proxy_url);
        }

        let updater = match builder.build() {
            Ok(u) => u,
            Err(e) => {
                return self.handle_check_failure(app, manual, e.to_string());
            }
        };

        let check_result = updater.check().await;
        let now_ms = Utc::now().timestamp_millis();
        self.persist_updater_config_patch(|u| {
            u.last_checked_at_ms = Some(now_ms);
        });

        match check_result {
            Ok(None) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard.cached = None;
                }
                let next = UpdateState::UpToDate {
                    checked_at_ms: now_ms,
                };
                self.set_state_and_emit(app, next.clone());
                next
            }
            Ok(Some(update)) => {
                // Strict anti-downgrade check: remote SemVer MUST be strictly greater than current
                if !is_strictly_newer_version(current_app_version(), &update.version) {
                    tracing::warn!(
                        "Rejecting non-newer remote release {} (current={})",
                        update.version,
                        current_app_version()
                    );
                    let next = UpdateState::UpToDate {
                        checked_at_ms: now_ms,
                    };
                    self.set_state_and_emit(app, next.clone());
                    return next;
                }

                // Honor skipped version & remind-later cooldown for background checks
                let latest_cfg = self.config_store.load();
                if !manual
                    && should_suppress_background_prompt(
                        &update.version,
                        &latest_cfg.updater,
                        now_ms,
                    )
                {
                    tracing::info!(
                        "Suppressing background update prompt for v{} (skipped or in cooldown)",
                        update.version
                    );
                    self.set_state_and_emit(app, UpdateState::Idle);
                    return UpdateState::Idle;
                }

                let release_tag = format!("v{}", update.version.trim_start_matches('v'));
                let info = UpdateInfo {
                    current_version: current_app_version().to_string(),
                    latest_version: update.version.clone(),
                    release_date: update.date.map(|d| d.to_string()),
                    release_notes: update
                        .body
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| {
                            format!("Antigravity View {release_tag} 现已发布，包含功能改进与问题修复。")
                        }),
                    download_url: update.download_url.to_string(),
                    release_page_url: format!("{GITHUB_RELEASES_PAGE_URL}/tag/{release_tag}"),
                    target_platform: current_target_platform().to_string(),
                };
                let orig_url = update.download_url.clone();

                if let Ok(mut guard) = self.inner.lock() {
                    guard.cached = Some(CachedUpdate {
                        update,
                        original_download_url: orig_url,
                        info: info.clone(),
                        downloaded_bytes: None,
                        sha256: None,
                    });
                }

                let next = UpdateState::UpdateAvailable { info: info.clone() };
                self.set_state_and_emit(app, next.clone());

                // Send one-time OS notification when app is minimized/hidden in background
                if !manual {
                    self.maybe_notify_new_version(app, &info, &latest_cfg.updater);
                }

                // Trigger background auto-download when explicitly opted in by user
                if !manual && latest_cfg.updater.auto_download_enabled {
                    let mgr = Arc::clone(self);
                    let handle = app.clone();
                    tokio::spawn(async move {
                        if let Err(err) = mgr.download_update(&handle).await {
                            tracing::warn!("Background auto-download failed: {err}");
                        }
                    });
                }

                next
            }
            Err(err) => self.handle_check_failure(app, manual, err.to_string()),
        }
    }

    fn handle_check_failure(
        &self,
        app: &AppHandle,
        manual: bool,
        raw_err: String,
    ) -> UpdateState {
        tracing::warn!("Update check failed (manual={manual}): {raw_err}");
        if !manual {
            // Silent failure for background checks: restore previous non-checking state
            let next = UpdateState::Idle;
            self.set_state_and_emit(app, next.clone());
            return next;
        }
        let error = classify_updater_error(&raw_err, false);
        let next = UpdateState::Error { error, info: None };
        self.set_state_and_emit(app, next.clone());
        next
    }

    fn maybe_notify_new_version(
        &self,
        app: &AppHandle,
        info: &UpdateInfo,
        updater_cfg: &UpdaterConfig,
    ) {
        if updater_cfg.last_notified_version.as_deref() == Some(info.latest_version.as_str()) {
            return;
        }
        let main_visible = app
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(true);
        if main_visible {
            return;
        }

        let _ = app
            .notification()
            .builder()
            .title(format!("Antigravity View 发现新版本 v{}", info.latest_version))
            .body("打开应用查看更新日志并一键安全升级")
            .show();

        let ver = info.latest_version.clone();
        self.persist_updater_config_patch(move |u| {
            u.last_notified_version = Some(ver);
        });
    }

    /// Stream-download the cached update package with two-phase mirror rewrite + fallback + minisign verify.
    pub async fn download_update(self: &Arc<Self>, app: &AppHandle) -> Result<(), String> {
        let _op_guard = self.op_lock.lock().await;

        let (base_update, original_url, info) = {
            let guard = self.inner.lock().map_err(|_| "更新器内部锁异常".to_string())?;
            if let UpdateState::ReadyToInstall { .. } = guard.state {
                return Ok(());
            }
            let Some(cached) = guard.cached.as_ref() else {
                return Err("当前没有可下载的更新，请先检查更新".to_string());
            };
            (
                cached.update.clone(),
                cached.original_download_url.clone(),
                cached.info.clone(),
            )
        };

        // Preflight check: verify a signing public key is configured BEFORE downloading bytes
        if !has_effective_pubkey(app) {
            let err = UpdateError::new(
                UpdateErrorCode::NotConfigured,
                "当前构建尚未配置有效的 minisign 更新验签公钥，已阻止下载以节省流量。请前往 GitHub Releases 手动下载。",
                Some("plugins.updater.pubkey is empty".to_string()),
                false,
                Some("open_release_page"),
            );
            let msg = err.message.clone();
            self.set_state_and_emit(
                app,
                UpdateState::Error {
                    error: err,
                    info: Some(info),
                },
            );
            return Err(msg);
        }

        // Check temp disk space before downloading
        let temp_dir = DataPaths::updater_temp_dir();
        if let Err(disk_err) = lifecycle::check_temp_disk_space(&temp_dir) {
            self.set_state_and_emit(
                app,
                UpdateState::Error {
                    error: disk_err.clone(),
                    info: Some(info),
                },
            );
            return Err(disk_err.message);
        }

        let cancel = CancellationToken::new();
        {
            if let Ok(mut guard) = self.inner.lock() {
                guard.download_cancel = Some(cancel.clone());
                guard.state = UpdateState::Downloading {
                    info: info.clone(),
                    progress: DownloadProgress {
                        downloaded_bytes: 0,
                        total_bytes: None,
                        percent: Some(0.0),
                        speed_bytes_per_sec: 0.0,
                    },
                };
            }
        }
        self.emit_snapshot(app);

        let cfg = self.config_store.load();
        let resolved_proxy = resolve_effective_proxy(&cfg).ok().and_then(|p| p.url);
        let mirror_prefix = normalize_mirror_prefix(&cfg.updater.custom_mirror_prefix)
            .ok()
            .flatten();

        // Phase 2 mirror rewrite: build ordered download candidates [mirrored_url, original_url]
        let mut candidates: Vec<(Url, bool)> = Vec::with_capacity(2);
        if let Some(prefix) = mirror_prefix.as_deref() {
            if let Some(mirrored) = rewrite_github_url_with_mirror(&original_url, prefix) {
                candidates.push((mirrored, true));
            }
        }
        candidates.push((original_url.clone(), false));

        let mut last_error: Option<String> = None;
        let mut verified_bytes: Option<Vec<u8>> = None;

        for (candidate_url, is_mirror) in candidates {
            let mut attempt_update = base_update.clone();
            attempt_update.download_url = candidate_url.clone();
            attempt_update.timeout = Some(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS));
            attempt_update.proxy = resolved_proxy.clone();

            tracing::info!(
                "Downloading update v{} from {} (mirror={})",
                info.latest_version,
                candidate_url,
                is_mirror
            );

            let app_progress = app.clone();
            let manager_progress = Arc::clone(self);
            let started_at = Instant::now();
            let mut downloaded: u64 = 0;
            let mut last_emit_at = Instant::now() - Duration::from_secs(1);
            let mut last_emit_percent: f64 = -1.0;
            let mut last_chunk_at = Instant::now();
            let mut ema_speed: f64 = 0.0;

            let dl_fut = attempt_update.download(
                |chunk_len, content_length| {
                    downloaded = downloaded.saturating_add(chunk_len as u64);
                    let now = Instant::now();
                    let dt = now.duration_since(last_chunk_at).as_secs_f64();
                    if dt > 0.01 {
                        let inst_speed = chunk_len as f64 / dt;
                        ema_speed = if ema_speed == 0.0 {
                            inst_speed
                        } else {
                            ema_speed * 0.75 + inst_speed * 0.25
                        };
                        last_chunk_at = now;
                    } else if ema_speed == 0.0 {
                        let total_dt = now.duration_since(started_at).as_secs_f64().max(0.05);
                        ema_speed = downloaded as f64 / total_dt;
                    }

                    let percent = content_length
                        .filter(|&t| t > 0)
                        .map(|t| ((downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0));
                    let elapsed_ms = now.duration_since(last_emit_at).as_millis();
                    let pct_delta = percent
                        .map(|p| (p - last_emit_percent).abs())
                        .unwrap_or(0.0);

                    if elapsed_ms >= PROGRESS_EMIT_MIN_INTERVAL_MS || pct_delta >= 1.0 {
                        last_emit_at = now;
                        if let Some(p) = percent {
                            last_emit_percent = p;
                        }
                        let progress = DownloadProgress {
                            downloaded_bytes: downloaded,
                            total_bytes: content_length,
                            percent,
                            speed_bytes_per_sec: ema_speed,
                        };
                        if let Ok(mut guard) = manager_progress.inner.lock() {
                            if let UpdateState::Downloading {
                                progress: ref mut state_progress,
                                ..
                            } = guard.state
                            {
                                *state_progress = progress.clone();
                            }
                        }
                        emit_event(&app_progress, EVENT_UPDATER_DOWNLOAD_PROGRESS, &progress);
                    }
                },
                || {},
            );

            let outcome = tokio::select! {
                _ = cancel.cancelled() => {
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.download_cancel = None;
                        guard.state = UpdateState::UpdateAvailable { info: info.clone() };
                    }
                    self.emit_snapshot(app);
                    return Ok(());
                }
                res = dl_fut => res,
            };

            match outcome {
                Ok(bytes) => {
                    verified_bytes = Some(bytes);
                    break;
                }
                Err(err) => {
                    let err_str = err.to_string();
                    tracing::warn!(
                        "Update download attempt failed (mirror={is_mirror}, url={candidate_url}): {err_str}"
                    );
                    last_error = Some(err_str);
                    // If mirror failed (timeout / HTTP error / signature mismatch), automatically fallback to official URL
                    if is_mirror {
                        emit_toast(
                            app,
                            "镜像下载或验签异常，正在自动回退官方源重试…",
                            "warning",
                        );
                        continue;
                    }
                }
            }
        }

        if let Ok(mut guard) = self.inner.lock() {
            guard.download_cancel = None;
        }

        let Some(bytes) = verified_bytes else {
            let raw_err = last_error.unwrap_or_else(|| "下载更新包失败".to_string());
            let err = classify_updater_error(&raw_err, true);
            let msg = err.message.clone();
            self.set_state_and_emit(
                app,
                UpdateState::Error {
                    error: err,
                    info: Some(info),
                },
            );
            return Err(msg);
        };

        // Compute SHA-256 audit digest
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha256 = hex::encode(hasher.finalize());
        tracing::info!(
            "Update v{} downloaded & minisign-verified ({} bytes, sha256={})",
            info.latest_version,
            bytes.len(),
            sha256
        );

        // Emit 100% progress completion
        emit_event(
            app,
            EVENT_UPDATER_DOWNLOAD_PROGRESS,
            &DownloadProgress {
                downloaded_bytes: bytes.len() as u64,
                total_bytes: Some(bytes.len() as u64),
                percent: Some(100.0),
                speed_bytes_per_sec: 0.0,
            },
        );

        if let Ok(mut guard) = self.inner.lock() {
            if let Some(cached) = guard.cached.as_mut() {
                cached.downloaded_bytes = Some(bytes);
                cached.sha256 = Some(sha256.clone());
            }
            guard.state = UpdateState::ReadyToInstall {
                info: info.clone(),
                sha256,
            };
        }
        self.emit_snapshot(app);

        // Notify user if main window is hidden in tray
        let main_visible = app
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(true);
        if !main_visible {
            let _ = app
                .notification()
                .builder()
                .title(format!("Antigravity View v{} 已下载就绪", info.latest_version))
                .body("点击打开应用即可重启并完成安装")
                .show();
        } else {
            emit_toast(
                app,
                format!("新版本 v{} 已下载并通过签名校验，点击即可重启安装", info.latest_version),
                "success",
            );
        }

        Ok(())
    }

    pub fn cancel_download(&self, app: &AppHandle) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(c) = guard.download_cancel.take() {
                c.cancel();
            }
            if let Some(cached) = guard.cached.as_ref() {
                guard.state = UpdateState::UpdateAvailable {
                    info: cached.info.clone(),
                };
            } else {
                guard.state = UpdateState::Idle;
            }
        }
        self.emit_snapshot(app);
    }

    /// Execute platform-safe install & restart sequence:
    /// - macOS: preflight -> write marker -> `update.install(&bytes)` FIRST (zero damage on failure) -> 9-step shutdown -> `app.restart()`
    /// - Windows: preflight (with Sidecar confirmation) -> stage fallback installer + marker -> 9-step shutdown -> `update.install(&bytes)` (NSIS passive + auto-relaunch)
    pub async fn install_and_restart(
        self: &Arc<Self>,
        app: &AppHandle,
        app_state: &Arc<AppState>,
        force_close_sidecar: bool,
    ) -> Result<(), String> {
        let _op_guard = self.op_lock.lock().await;

        let (update, bytes, info) = {
            let guard = self.inner.lock().map_err(|_| "更新器内部锁异常".to_string())?;
            let Some(cached) = guard.cached.as_ref() else {
                return Err("尚未下载更新包".to_string());
            };
            let Some(bytes) = cached.downloaded_bytes.clone() else {
                return Err("更新包尚未下载完成".to_string());
            };
            (cached.update.clone(), bytes, cached.info.clone())
        };

        // Step 1: Platform-specific preflight checks
        if let Err(preflight_err) = lifecycle::run_install_preflight(force_close_sidecar).await {
            let msg = preflight_err.message.clone();
            self.set_state_and_emit(
                app,
                UpdateState::Error {
                    error: preflight_err,
                    info: Some(info),
                },
            );
            return Err(msg);
        }

        self.set_state_and_emit(app, UpdateState::Installing { info: info.clone() });

        #[cfg(target_os = "macos")]
        {
            let _ = lifecycle::write_install_marker(&self.paths, &info.latest_version, None);

            // macOS installs atomically in-place without killing the current process.
            // Install BEFORE irreversible shutdown so any failure leaves the running app 100% healthy.
            let install_res = tokio::task::spawn_blocking(move || update.install(bytes))
                .await
                .map_err(|e| format!("安装线程异常: {e}"))
                .and_then(|r| r.map_err(|e| e.to_string()));

            if let Err(raw_err) = install_res {
                lifecycle::clear_install_marker(&self.paths);
                let err = UpdateError::new(
                    UpdateErrorCode::InstallFailed,
                    "替换应用程序包失败，当前版本未受影响，可重试或使用终端一键升级。",
                    Some(raw_err),
                    true,
                    Some("copy_install_sh"),
                );
                let msg = err.message.clone();
                self.set_state_and_emit(
                    app,
                    UpdateState::Error {
                        error: err,
                        info: Some(info),
                    },
                );
                return Err(msg);
            }

            // Replacement succeeded: perform ordered 9-step shutdown then restart into the new bundle.
            app_state.shutdown_gracefully().await;
            app.restart();
        }

        #[cfg(target_os = "windows")]
        {
            let staged_path = lifecycle::stage_fallback_installer_file(&info.latest_version, &bytes)
                .map(|p| p.to_string_lossy().into_owned());
            let _ = lifecycle::write_install_marker(&self.paths, &info.latest_version, staged_path);

            // Windows NSIS overwrites executables in %LOCALAPPDATA%\Antigravity View and exits current process.
            // Perform ordered 9-step shutdown first to release all handles cleanly.
            app_state.shutdown_gracefully().await;

            if let Err(raw_err) = update.install(bytes) {
                lifecycle::clear_install_marker(&self.paths);
                let err = UpdateError::new(
                    UpdateErrorCode::InstallFailed,
                    "启动 Windows 安装程序失败（可能被安全软件拦截）。请点击下方按钮打开安装包目录手动运行，或重启应用恢复后台服务。",
                    Some(raw_err.to_string()),
                    false,
                    Some("open_installer_dir"),
                );
                let msg = err.message.clone();
                self.set_state_and_emit(
                    app,
                    UpdateState::Error {
                        error: err,
                        info: Some(info),
                    },
                );
                return Err(msg);
            }
            Ok(())
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (update, bytes, app_state);
            let err = UpdateError::new(
                UpdateErrorCode::InstallFailed,
                "当前操作系统暂不支持原地自动安装，请前往 GitHub Releases 手动下载。",
                None,
                false,
                Some("open_release_page"),
            );
            let msg = err.message.clone();
            self.set_state_and_emit(
                app,
                UpdateState::Error {
                    error: err,
                    info: Some(info),
                },
            );
            Err(msg)
        }
    }

    pub fn skip_version(&self, app: &AppHandle, version: String) -> Result<UpdaterConfig, String> {
        let cleaned = version.trim().trim_start_matches('v').to_string();
        let saved = self.persist_updater_config_patch_result(app, move |u| {
            u.skipped_version = Some(cleaned);
        })?;
        self.set_state_and_emit(app, UpdateState::Idle);
        Ok(saved)
    }

    pub fn clear_skipped_version(&self, app: &AppHandle) -> Result<UpdaterConfig, String> {
        let saved = self.persist_updater_config_patch_result(app, |u| {
            u.skipped_version = None;
            u.remind_later_until_ms = None;
        })?;
        self.emit_snapshot(app);
        Ok(saved)
    }

    pub fn remind_later(&self, app: &AppHandle, hours: u32) -> Result<UpdaterConfig, String> {
        let until_ms = Utc::now().timestamp_millis() + i64::from(hours.max(1)) * 3_600_000;
        let saved = self.persist_updater_config_patch_result(app, move |u| {
            u.remind_later_until_ms = Some(until_ms);
        })?;
        self.set_state_and_emit(app, UpdateState::Idle);
        Ok(saved)
    }

    pub fn save_config(
        self: &Arc<Self>,
        app: &AppHandle,
        next_updater_cfg: UpdaterConfig,
    ) -> Result<UpdaterConfig, String> {
        // Validate mirror prefix & custom proxy before persisting
        normalize_mirror_prefix(&next_updater_cfg.custom_mirror_prefix)?;
        if !next_updater_cfg.custom_proxy_url.trim().is_empty() {
            crate::updater::network::parse_proxy_url(&next_updater_cfg.custom_proxy_url)?;
        }

        let prev = self.config_store.load().updater;
        let saved = self.persist_updater_config_patch_result(app, move |u| {
            *u = next_updater_cfg;
        })?;

        if prev.auto_check_enabled != saved.auto_check_enabled
            || prev.check_interval_hours != saved.check_interval_hours
        {
            self.reload_scheduler(app.clone());
        }
        self.emit_snapshot(app);
        Ok(saved)
    }

    fn persist_updater_config_patch(&self, mutate: impl FnOnce(&mut UpdaterConfig)) {
        let mut cfg: AppConfig = self.config_store.load();
        mutate(&mut cfg.updater);
        let _ = self.config_store.save(&cfg);
    }

    fn persist_updater_config_patch_result(
        &self,
        app: &AppHandle,
        mutate: impl FnOnce(&mut UpdaterConfig),
    ) -> Result<UpdaterConfig, String> {
        let mut cfg: AppConfig = self.config_store.load();
        mutate(&mut cfg.updater);
        self.config_store
            .save(&cfg)
            .map_err(|e| format!("保存更新配置失败: {e}"))?;
        emit_event(app, EVENT_CONFIG_CHANGED, &cfg);
        Ok(cfg.updater)
    }
}

/// Check whether a non-empty minisign verification public key is available.
fn has_effective_pubkey(app: &AppHandle) -> bool {
    #[cfg(debug_assertions)]
    if let Ok(override_key) = std::env::var("ANTIGRAVITY_VIEW_UPDATER_PUBKEY") {
        if !override_key.trim().is_empty() {
            return true;
        }
    }
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Strict SemVer comparison: returns `true` ONLY if `remote > current`.
pub fn is_strictly_newer_version(current_raw: &str, remote_raw: &str) -> bool {
    let cur = Version::parse(current_raw.trim().trim_start_matches('v'));
    let rem = Version::parse(remote_raw.trim().trim_start_matches('v'));
    match (cur, rem) {
        (Ok(c), Ok(r)) => r > c,
        _ => false,
    }
}

/// Returns `true` when background prompt should be suppressed due to skipped version or remind-later cooldown.
pub fn should_suppress_background_prompt(
    remote_version: &str,
    cfg: &UpdaterConfig,
    now_ms: i64,
) -> bool {
    let norm_remote = remote_version.trim().trim_start_matches('v');
    if let Some(skipped) = cfg.skipped_version.as_deref() {
        if skipped.trim().trim_start_matches('v') == norm_remote {
            return true;
        }
    }
    if let Some(until_ms) = cfg.remind_later_until_ms {
        if now_ms < until_ms {
            return true;
        }
    }
    false
}

/// Map low-level `tauri-plugin-updater` / `reqwest` error messages to structured, friendly `UpdateError`.
pub fn classify_updater_error(raw: &str, during_download: bool) -> UpdateError {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("pubkey") || lower.contains("public key") || lower.contains("empty pubkey") {
        return UpdateError::new(
            UpdateErrorCode::NotConfigured,
            "当前构建尚未配置有效的 minisign 更新验签公钥，暂无法使用应用内更新。请前往 GitHub Releases 手动下载。",
            Some(raw.to_string()),
            false,
            Some("open_release_page"),
        );
    }
    if lower.contains("signature") || lower.contains("minisign") || lower.contains("verify") {
        return UpdateError::new(
            UpdateErrorCode::SignatureMismatch,
            "更新包安全签名校验失败，已自动拦截安装。如配置了加速镜像，请尝试清空镜像后直连官方源重试。",
            Some(raw.to_string()),
            true,
            Some("open_release_page"),
        );
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return UpdateError::new(
            UpdateErrorCode::Timeout,
            if during_download {
                "下载更新包超时，建议开启代理或配置自定义加速镜像后重试。"
            } else {
                "连接 GitHub 更新源超时，建议开启代理或配置加速镜像后重试。"
            },
            Some(raw.to_string()),
            true,
            Some("open_release_page"),
        );
    }
    if lower.contains("proxy") || lower.contains("407") {
        return UpdateError::new(
            UpdateErrorCode::ProxyError,
            "代理连接失败，请检查代理服务是否运行或代理地址是否正确。",
            Some(raw.to_string()),
            true,
            Some("open_release_page"),
        );
    }
    if lower.contains("could not fetch a valid release json")
        || lower.contains("valid release json")
        || lower.contains("release not found")
        || lower.contains("404")
        || lower.contains("not found")
        || lower.contains("target")
    {
        return UpdateError::new(
            UpdateErrorCode::ManifestNotFound,
            "远端暂未发布有效的更新清单（latest.json）或适配当前系统架构的安装包，请前往 GitHub Releases 查看。",
            Some(raw.to_string()),
            true,
            Some("open_release_page"),
        );
    }
    if lower.contains("deserialize")
        || lower.contains("missing field")
        || lower.contains("invalid json")
        || lower.contains("eof while parsing")
        || lower.contains("expected value at line")
    {
        return UpdateError::new(
            UpdateErrorCode::ManifestInvalid,
            "远端更新清单格式异常，请稍后重试或前往 GitHub Releases 手动下载。",
            Some(raw.to_string()),
            true,
            Some("open_release_page"),
        );
    }
    if lower.contains("no space") || lower.contains("enospc") {
        return UpdateError::new(
            UpdateErrorCode::DiskSpaceInsufficient,
            "磁盘剩余空间不足，请清理空间后重试下载。",
            Some(raw.to_string()),
            true,
            None,
        );
    }
    UpdateError::new(
        UpdateErrorCode::NetworkUnreachable,
        if during_download {
            "下载更新包失败，请检查网络连接或稍后重试。"
        } else {
            "无法连接到更新服务器，请检查网络或代理设置。"
        },
        Some(raw.to_string()),
        true,
        Some("open_release_page"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_anti_downgrade_check() {
        assert!(is_strictly_newer_version("0.7.0", "0.8.0"));
        assert!(is_strictly_newer_version("v0.7.0", "v0.7.1"));
        assert!(!is_strictly_newer_version("0.7.0", "0.7.0"));
        assert!(!is_strictly_newer_version("0.8.0", "0.7.9"));
        assert!(!is_strictly_newer_version("0.8.0", "invalid"));
    }

    #[test]
    fn suppress_background_prompt_respects_skip_and_cooldown() {
        let mut cfg = UpdaterConfig::default();
        assert!(!should_suppress_background_prompt("0.8.0", &cfg, 1_000));

        cfg.skipped_version = Some("0.8.0".into());
        assert!(should_suppress_background_prompt("0.8.0", &cfg, 1_000));
        assert!(!should_suppress_background_prompt("0.8.1", &cfg, 1_000));

        cfg.skipped_version = None;
        cfg.remind_later_until_ms = Some(5_000);
        assert!(should_suppress_background_prompt("0.8.0", &cfg, 4_999));
        assert!(!should_suppress_background_prompt("0.8.0", &cfg, 5_000));
    }

    #[test]
    fn error_classification_identifies_signature_and_timeout() {
        let sig = classify_updater_error("Signature verification failed", true);
        assert_eq!(sig.code, UpdateErrorCode::SignatureMismatch);

        let timeout = classify_updater_error("operation timed out", false);
        assert_eq!(timeout.code, UpdateErrorCode::Timeout);

        let release_not_found =
            classify_updater_error("Could not fetch a valid release JSON from the remote", false);
        assert_eq!(release_not_found.code, UpdateErrorCode::ManifestNotFound);

        let invalid_json = classify_updater_error("missing field `version` at line 1 column 2", false);
        assert_eq!(invalid_json.code, UpdateErrorCode::ManifestInvalid);
    }
}
