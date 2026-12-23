use thiserror::Error;

use crate::model::{ClipId, TrackId};
use crate::time::TimeUs;

/// Errors produced by timeline operations, validation, and persistence.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum TimelineError {
    #[error("clip not found: {0}")]
    ClipNotFound(ClipId),

    #[error("track not found: {0}")]
    TrackNotFound(TrackId),

    #[error("invalid clip duration: start={start_us}, end={end_us}")]
    InvalidDuration { start_us: i64, end_us: i64 },

    #[error("invalid split position {at_us} for clip {clip_id} (range {start_us}..{end_us})")]
    InvalidSplitPosition {
        clip_id: ClipId,
        at_us: TimeUs,
        start_us: TimeUs,
        end_us: TimeUs,
    },

    #[error("invalid index {index} (len={len})")]
    IndexOutOfBounds { index: usize, len: usize },

    #[error("invalid speed value {0}; expected 0.1..=8.0")]
    InvalidSpeed(f64),

    #[error("invalid speed curve: {0}")]
    InvalidSpeedCurve(String),

    #[error("invalid frame rate: {num}/{den}")]
    InvalidFps { num: u32, den: u32 },

    #[error("invalid canvas dimensions: {width}x{height}")]
    InvalidCanvasDimensions { width: u32, height: u32 },

    #[error("invalid curve points: {0}")]
    InvalidCurve(String),

    #[error("operation not supported for clip kind: {0}")]
    UnsupportedOperation(String),

    #[error("template error: {0}")]
    Template(String),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("io error: {0}")]
    Io(String),
}
