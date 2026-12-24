use thiserror::Error;

/// Unified error type returned by `kadr_ffi` session and API operations.
#[derive(Debug, Error)]
pub enum FfiError {
    #[error("timeline error: {0}")]
    Timeline(#[from] engine_timeline::TimelineError),

    #[error("render error: {0}")]
    Render(#[from] engine_render::RenderError),

    #[error("audio error: {0}")]
    Audio(#[from] engine_audio::AudioError),

    #[error("media error: {0}")]
    Media(#[from] engine_media::MediaError),

    #[error("ml error: {0}")]
    Ml(#[from] engine_ml::MlError),

    #[error("automontage error: {0}")]
    AutoMontage(#[from] engine_automontage::AutoMontageError),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("export already running")]
    ExportAlreadyRunning,

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("io error: {0}")]
    Io(String),
}

pub type FfiResult<T> = Result<T, FfiError>;
