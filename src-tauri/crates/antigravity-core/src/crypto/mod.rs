//! Cryptographic primitives, atomic file I/O, local vault cipher, and Electron SafeStorage decryption.

pub mod atomic_io;
pub mod electron_safe_storage;
pub mod local_vault;
pub mod secure_account;

pub use atomic_io::{
    ensure_not_symlink, quarantine_corrupted_file, set_permissions_0600, set_permissions_0700,
    sha256_hex, with_file_lock, write_atomic, write_cas, AtomicFileError,
};
pub use electron_safe_storage::{
    decode_stored_blob, decrypt as decrypt_safe_storage, encrypt_for_testing,
    ElectronSafeStorage, KeychainCandidate, KEYCHAIN_CANDIDATES,
};
pub use local_vault::LocalVaultCipher;
pub use secure_account::{
    to_compact_sorted_json, to_pretty_sorted_json, to_swift_pretty_sorted_json,
    SecureAccountCrypto, SecureAccountEnvelope,
};

/// Errors produced by cryptographic storage and envelope operations.
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error(transparent)]
    AtomicFile(#[from] AtomicFileError),

    #[error("Master key missing at {0}")]
    MissingMasterKey(String),

    #[error("Invalid master key: {0}")]
    InvalidMasterKey(String),

    #[error("Invalid encrypted envelope: {0}")]
    InvalidEnvelope(String),

    #[error("AES-256-GCM encryption failed: {0}")]
    EncryptionFailed(String),

    #[error("AES-256-GCM decryption failed: {0}")]
    DecryptionFailed(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}
