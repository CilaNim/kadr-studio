//! Error types for `engine_render`.

use thiserror::Error;

/// Errors produced by shader validation, LUT parsing, font loading, or rendering.
#[derive(Debug, Error)]
pub enum RenderError {
    /// A `.cube` 3D LUT file failed parsing or validation.
    #[error("invalid .cube LUT: {0}")]
    InvalidLut(String),

    /// A curve definition had invalid points or violated range constraints.
    #[error("invalid curve definition: {0}")]
    InvalidCurve(String),

    /// A WGSL shader failed to parse via `naga`.
    #[error("WGSL parse error in `{name}`: {message}")]
    ShaderParse { name: String, message: String },

    /// A WGSL shader failed `naga` validation.
    #[error("WGSL validation error in `{name}`: {message}")]
    ShaderValidation { name: String, message: String },

    /// A GPU adapter could not be acquired.
    #[error("no suitable GPU adapter available")]
    NoGpuAdapter,

    /// GPU device creation failed.
    #[error("failed to create GPU device: {0}")]
    GpuDevice(String),

    /// Invalid input image buffer dimensions or byte length.
    #[error("invalid image buffer: {0}")]
    InvalidBuffer(String),

    /// Font byte payload could not be parsed.
    #[error("invalid font data: {0}")]
    InvalidFont(String),

    /// GPU readback or mapping failed.
    #[error("GPU buffer readback failed: {0}")]
    ReadbackFailed(String),
}
