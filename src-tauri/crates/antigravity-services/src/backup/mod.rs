//! Full data transfer bundles, dual-format scheduled local backups (`.json` + `.zip`),
//! 7-stage cancellable backup directory migration, and allowlisted WebDAV cloud sync.

pub mod backup_service;

pub use backup_service::{
    BackupAndWebDavService, BackupMigrationProgress, BackupMigrationStage, FullDataTransferBundle,
    SemanticAccountRef, WebDavRemoteBackupItem,
};
