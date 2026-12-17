//! Data structures for the Antigravity View auto-updater engine.

use antigravity_core::models::UpdaterConfig;
use serde::{Deserialize, Serialize};

pub const GITHUB_REPO_SLUG: &str = "lubezhang/antigravity-view";
pub const GITHUB_RELEASES_PAGE_URL: &str =
    "https://github.com/lubezhang/antigravity-view/releases";
pub const GITHUB_LATEST_MANIFEST_URL: &str =
    "https://github.com/lubezhang/antigravity-view/releases/latest/download/latest.json";
pub const GITHUB_DOWNLOAD_PREFIX: &str =
    "https://github.com/lubezhang/antigravity-view/releases/download/";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    pub release_notes: String,
    pub download_url: String,
    pub release_page_url: String,
    pub target_platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    pub speed_bytes_per_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateErrorCode {
    OutboundDisabled,
    NetworkUnreachable,
    ProxyError,
    Timeout,
    ManifestNotFound,
    ManifestInvalid,
    SignatureMismatch,
    DiskSpaceInsufficient,
    ReadOnlyInstallLocation,
    SidecarFileLocked,
    InstallFailed,
    Cancelled,
    NotConfigured,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateError {
    pub code: UpdateErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub recoverable: bool,
    /// Suggested fallback action key:
    /// `"open_release_page"` | `"copy_install_sh"` | `"close_sidecar"` | `"open_settings_network"` | `"open_installer_dir"` | `"restart_app"`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_action: Option<String>,
}

impl UpdateError {
    pub fn new(
        code: UpdateErrorCode,
        message: impl Into<String>,
        detail: Option<String>,
        recoverable: bool,
        fallback_action: Option<&str>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            detail,
            recoverable,
            fallback_action: fallback_action.map(ToString::to_string),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum UpdateState {
    #[default]
    Idle,
    Checking {
        manual: bool,
    },
    UpToDate {
        #[serde(rename = "checkedAtMs")]
        checked_at_ms: i64,
    },
    UpdateAvailable {
        info: UpdateInfo,
    },
    Downloading {
        info: UpdateInfo,
        progress: DownloadProgress,
    },
    ReadyToInstall {
        info: UpdateInfo,
        sha256: String,
    },
    Installing {
        info: UpdateInfo,
    },
    Error {
        error: UpdateError,
        #[serde(skip_serializing_if = "Option::is_none")]
        info: Option<UpdateInfo>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterSnapshotPayload {
    pub current_version: String,
    pub build_number: String,
    pub target_platform: String,
    pub state: UpdateState,
    pub config: UpdaterConfig,
    pub effective_proxy_summary: String,
    pub release_page_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub just_upgraded_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterOpenDialogEvent {
    /// `"tray"` | `"menu"` | `"notification"` | `"command_palette"`
    pub source: String,
}

/// Persisted transiently at `~/.antigravity_view/updater_state.json` across install -> restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterInstallMarker {
    pub from_version: String,
    pub target_version: String,
    pub installed_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staged_installer_path: Option<String>,
}

/// Canonical Tauri v2 updater target platform key for the current build.
pub fn current_target_platform() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "darwin-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "darwin-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-aarch64"
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

/// Current application SemVer embedded at compile time.
pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Current build number (`CFBundleVersion` on macOS when bundled, or `"dev"` fallback).
pub fn current_build_number() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(exe) = std::env::current_exe() {
            // <App>.app/Contents/MacOS/<bin> -> <App>.app/Contents/Info.plist
            if let Some(contents_dir) = exe.parent().and_then(|p| p.parent()) {
                let plist_path = contents_dir.join("Info.plist");
                if let Ok(text) = std::fs::read_to_string(&plist_path) {
                    if let Some(idx) = text.find("<key>CFBundleVersion</key>") {
                        let tail = &text[idx..];
                        if let (Some(s), Some(e)) = (tail.find("<string>"), tail.find("</string>")) {
                            let val = tail[s + 8..e].trim();
                            if !val.is_empty() {
                                return val.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    option_env!("APP_BUILD_NUMBER")
        .unwrap_or(if cfg!(debug_assertions) { "dev" } else { "1" })
        .to_string()
}
