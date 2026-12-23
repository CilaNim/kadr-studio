use thiserror::Error;

/// Result alias used throughout `engine_ml`.
pub type MlResult<T> = Result<T, MlError>;

/// Errors produced by on-demand model management, speech-to-text, and auto cutout engines.
#[derive(Debug, Error)]
pub enum MlError {
    #[error("invalid parameter: {0}")]
    InvalidParameter(String),

    #[error("model not found in registry: {0}")]
    ModelNotFound(String),

    #[error("model is not installed: {0}")]
    ModelNotInstalled(String),

    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("operation cancelled")]
    Cancelled,

    #[error("HTTP error: {0}")]
    Http(String),

    #[error("path traversal rejected: {0}")]
    PathTraversal(String),

    #[error("inference error: {0}")]
    Inference(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

impl From<reqwest::Error> for MlError {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err.to_string())
    }
}
