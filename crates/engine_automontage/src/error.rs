use thiserror::Error;

/// Result alias used across `engine_automontage`.
pub type AutoMontageResult<T> = Result<T, AutoMontageError>;

/// Errors returned by the on-device AI auto-montage engine.
#[derive(Debug, Error)]
pub enum AutoMontageError {
    #[error("auto-montage operation cancelled")]
    Cancelled,

    #[error("no usable source media available for auto-montage")]
    EmptyMedia,

    #[error("invalid auto-montage configuration: {0}")]
    InvalidConfig(String),

    #[error("auto-montage inference error: {0}")]
    Inference(String),

    #[error(transparent)]
    Timeline(#[from] engine_timeline::TimelineError),
}
