use thiserror::Error;

pub type ServiceResult<T> = std::result::Result<T, ServiceError>;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error(transparent)]
    Core(#[from] antigravity_core::CoreError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("URL parse error: {0}")]
    Url(#[from] url::ParseError),

    #[error("OAuth invalid_grant: {0}")]
    InvalidGrant(String),

    #[error("OAuth permanent error ({code}): {message}")]
    PermanentOAuth { code: String, message: String },

    #[error("Transient network/API error: {0}")]
    Transient(String),

    #[error("Timeout: {0}")]
    Timeout(String),

    #[error("Cancelled: {0}")]
    Cancelled(String),

    #[error("Coded error [{code}]: {message}")]
    Coded { code: String, message: String },

    #[error("{0}")]
    Message(String),
}

impl From<antigravity_core::crypto::CryptoError> for ServiceError {
    fn from(err: antigravity_core::crypto::CryptoError) -> Self {
        Self::Core(err.into())
    }
}

impl From<antigravity_core::crypto::AtomicFileError> for ServiceError {
    fn from(err: antigravity_core::crypto::AtomicFileError) -> Self {
        Self::Core(err.into())
    }
}

impl ServiceError {
    pub fn coded(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Coded {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Coded { code, .. } => Some(code.as_str()),
            Self::InvalidGrant(_) => Some("INVALID_GRANT"),
            Self::PermanentOAuth { code, .. } => Some(code.as_str()),
            Self::Timeout(_) => Some("TIMEOUT"),
            Self::Cancelled(_) => Some("CANCELLED"),
            _ => None,
        }
    }
}
