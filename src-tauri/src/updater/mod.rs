//! In-app auto-updater engine for Antigravity View.

pub mod lifecycle;
pub mod models;
pub mod network;
pub mod service;

pub use models::{
    DownloadProgress, UpdateError, UpdateErrorCode, UpdateInfo, UpdateState,
    UpdaterOpenDialogEvent, UpdaterSnapshotPayload,
};
pub use service::UpdaterManager;
