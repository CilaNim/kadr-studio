use std::path::PathBuf;

use thiserror::Error;

/// Result alias used throughout `engine_media`.
pub type MediaResult<T> = Result<T, MediaError>;

/// Errors produced by media decoding, caching, proxying, model management, and export.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid media format: {0}")]
    InvalidFormat(String),

    #[error("unsupported codec or container: {0}")]
    UnsupportedCodec(String),

    #[error("invalid frame buffer: {0}")]
    InvalidFrame(String),

    #[error("media probe failed for {path:?}: {reason}")]
    ProbeFailed { path: PathBuf, reason: String },

    #[error("audio decode error: {0}")]
    AudioDecode(String),

    #[error("video codec error: {0}")]
    VideoCodec(String),

    #[error("muxer error: {0}")]
    MuxError(String),

    #[error("invalid path: {0}")]
    InvalidPath(String),

    #[error("model not found: {0}")]
    ModelNotFound(String),

    #[error("model checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("invalid SRT subtitle at line {line}: {reason}")]
    InvalidSrt { line: usize, reason: String },

    #[error("invalid export settings: {0}")]
    InvalidExportSettings(String),

    #[error("export cancelled")]
    Cancelled,

    #[error("media id not registered: {0}")]
    NotRegistered(String),

    #[error("external tool error: {0}")]
    ExternalTool(String),
}
