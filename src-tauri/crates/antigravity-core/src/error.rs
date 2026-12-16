use thiserror::Error;

/// Unified result type for `antigravity-core`.
pub type CoreResult<T> = std::result::Result<T, CoreError>;

/// Core error type covering I/O, JSON, SQLite, crypto, storage, and domain validation failures.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization/deserialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("SQLite {operation} failed: {message}")]
    SqliteMessage { operation: String, message: String },

    #[error("Refusing to operate on symlink: {0}")]
    SymlinkRejected(String),

    #[error("File lock failed for {path}: {message}")]
    FileLockFailed { path: String, message: String },

    #[error("Concurrent modification detected (SHA-256 CAS mismatch) for {0}")]
    CasMismatch(String),

    #[error("Master key missing at {0}")]
    MissingMasterKey(String),

    #[error("Invalid master key: {0}")]
    InvalidMasterKey(String),

    #[error("Invalid encrypted envelope: {0}")]
    InvalidEnvelope(String),

    #[error("AES-256-GCM decryption failed: {0}")]
    DecryptionFailed(String),

    #[error("Encryption failed: {0}")]
    EncryptionFailed(String),

    #[error("Index lists {0} account(s) but none could be decrypted or loaded. Refusing to overwrite state.")]
    AllAccountFilesUnreadable(usize),

    #[error("Account not found: {0}")]
    AccountNotFound(String),

    #[error("Active account with email {0} already exists.")]
    DuplicateEmailConflict(String),

    #[error("Account {0} was replaced (storage_generation mismatch); discarding stale write.")]
    StorageGenerationMismatch(String),

    #[error("Revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict { expected: i64, actual: i64 },

    #[error("Invalid protobuf payload: {0}")]
    InvalidProtobuf(String),

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("{0}")]
    Other(String),
}

impl From<crate::crypto::AtomicFileError> for CoreError {
    fn from(err: crate::crypto::AtomicFileError) -> Self {
        match err {
            crate::crypto::AtomicFileError::SymlinkRejected(p) => CoreError::SymlinkRejected(p),
            crate::crypto::AtomicFileError::LockFailed { path, errno } => {
                CoreError::FileLockFailed {
                    path,
                    message: format!("errno={errno}"),
                }
            }
            crate::crypto::AtomicFileError::CasMismatch(p) => CoreError::CasMismatch(p),
            crate::crypto::AtomicFileError::Io { source, .. } => CoreError::Io(source),
            other => CoreError::Other(other.to_string()),
        }
    }
}

impl From<crate::crypto::CryptoError> for CoreError {
    fn from(err: crate::crypto::CryptoError) -> Self {
        match err {
            crate::crypto::CryptoError::AtomicFile(e) => e.into(),
            crate::crypto::CryptoError::Io(e) => CoreError::Io(e),
            crate::crypto::CryptoError::Json(e) => CoreError::Json(e),
            crate::crypto::CryptoError::MissingMasterKey(p) => CoreError::MissingMasterKey(p),
            crate::crypto::CryptoError::InvalidMasterKey(m) => CoreError::InvalidMasterKey(m),
            crate::crypto::CryptoError::InvalidEnvelope(m) => CoreError::InvalidEnvelope(m),
            crate::crypto::CryptoError::DecryptionFailed(m) => CoreError::DecryptionFailed(m),
            crate::crypto::CryptoError::EncryptionFailed(m) => CoreError::EncryptionFailed(m),
        }
    }
}

impl From<crate::protobuf::ProtoError> for CoreError {
    fn from(err: crate::protobuf::ProtoError) -> Self {
        CoreError::InvalidProtobuf(err.to_string())
    }
}
