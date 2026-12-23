//! Embedded WGSL shader sources and `naga` validation utilities.
//!
//! All shaders are compiled into the binary via `include_str!` so Android APKs and iOS IPAs
//! never fail due to missing external shader files.

use crate::error::RenderError;

pub const YUV_TO_LINEAR_WGSL: &str = include_str!("shaders/yuv_to_linear.wgsl");
pub const TRANSFORM_CROP_WGSL: &str = include_str!("shaders/transform_crop.wgsl");
pub const MASK_CHROMAKEY_WGSL: &str = include_str!("shaders/mask_chromakey.wgsl");
pub const COLOR_GRADE_WGSL: &str = include_str!("shaders/color_grade.wgsl");
pub const SHARPEN_FX_WGSL: &str = include_str!("shaders/sharpen_fx.wgsl");
pub const TRANSITION_COMPOSITE_WGSL: &str = include_str!("shaders/transition_composite.wgsl");
pub const TEXT_OVERLAY_WGSL: &str = include_str!("shaders/text_overlay.wgsl");

/// Ordered list of every WGSL shader embedded in `engine_render`.
pub const ALL_SHADERS: [(&str, &str); 7] = [
    ("yuv_to_linear.wgsl", YUV_TO_LINEAR_WGSL),
    ("transform_crop.wgsl", TRANSFORM_CROP_WGSL),
    ("mask_chromakey.wgsl", MASK_CHROMAKEY_WGSL),
    ("color_grade.wgsl", COLOR_GRADE_WGSL),
    ("sharpen_fx.wgsl", SHARPEN_FX_WGSL),
    ("transition_composite.wgsl", TRANSITION_COMPOSITE_WGSL),
    ("text_overlay.wgsl", TEXT_OVERLAY_WGSL),
];

/// Parse and strictly validate a single WGSL shader using `naga`.
pub fn validate_shader(name: &str, source: &str) -> Result<naga::Module, RenderError> {
    let module = naga::front::wgsl::parse_str(source).map_err(|err| RenderError::ShaderParse {
        name: name.to_string(),
        message: err.emit_to_string(source),
    })?;

    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .map_err(|err| RenderError::ShaderValidation {
            name: name.to_string(),
            message: err.emit_to_string(source),
        })?;

    Ok(module)
}

/// Validate all embedded WGSL shaders.
pub fn validate_all_shaders() -> Result<(), RenderError> {
    for (name, src) in ALL_SHADERS {
        validate_shader(name, src)?;
    }
    Ok(())
}
