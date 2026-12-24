//! Self-contained render parameter DTOs and `bytemuck`-safe GPU uniform structs.
//!
//! Keeping these types local to `engine_render` avoids cyclic dependencies and lets
//! `kadr_ffi` map from `engine_timeline` cleanly while keeping parallel builds fast.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Pixel format for planar YUV video input frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum YuvFormat {
    /// Semi-planar 4:2:0: Y plane + interleaved UV plane (NV12).
    Nv12,
    /// Planar 4:2:0: separate Y, U, and V planes (I420 / YV12).
    I420,
}

/// Matrix / transfer color space for YUV input conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorSpace {
    /// HD / UHD standard (ITU-R BT.709).
    Bt709,
    /// SD legacy standard (ITU-R BT.601).
    Bt601,
}

/// Planar YUV frame buffer (8-bit unsigned samples).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YuvFrame {
    pub width: u32,
    pub height: u32,
    pub format: YuvFormat,
    pub color_space: ColorSpace,
    /// True for full-range 0..255 JPEG/mobile video; false for limited-range 16..235 / 16..240.
    pub full_range: bool,
    pub y_plane: Vec<u8>,
    /// For `Nv12`, interleaved UV bytes (`width * height / 2`). For `I420`, U plane (`width * height / 4`).
    pub u_plane: Vec<u8>,
    /// Empty for `Nv12`. For `I420`, V plane (`width * height / 4`).
    pub v_plane: Vec<u8>,
}

/// Linear RGBA float image buffer used internally by the software reference renderer
/// and for GPU texture staging.
#[derive(Debug, Clone, PartialEq)]
pub struct RgbaImageF32 {
    pub width: u32,
    pub height: u32,
    /// Length is always `width * height`.
    pub pixels: Vec<[f32; 4]>,
}

impl RgbaImageF32 {
    /// Allocate a transparent black image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; (width as usize).saturating_mul(height as usize)],
        }
    }

    /// Allocate filled with a constant linear RGBA color.
    pub fn filled(width: u32, height: u32, color: [f32; 4]) -> Self {
        Self {
            width,
            height,
            pixels: vec![color; (width as usize).saturating_mul(height as usize)],
        }
    }

    /// Build from 8-bit sRGB RGBA bytes, decoding RGB to linear light and keeping alpha linear.
    pub fn from_rgba8_srgb(width: u32, height: u32, data: &[u8]) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if data.len() != expected {
            return None;
        }
        let mut pixels = Vec::with_capacity((width as usize) * (height as usize));
        for chunk in data.as_chunks::<4>().0.iter() {
            let r = crate::hsl::srgb_to_linear(chunk[0] as f32 / 255.0);
            let g = crate::hsl::srgb_to_linear(chunk[1] as f32 / 255.0);
            let b = crate::hsl::srgb_to_linear(chunk[2] as f32 / 255.0);
            let a = chunk[3] as f32 / 255.0;
            pixels.push([r, g, b, a]);
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    /// Encode to 8-bit sRGB RGBA bytes (clamped to `[0, 1]`).
    pub fn to_rgba8_srgb(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for px in &self.pixels {
            out.push((crate::hsl::linear_to_srgb(px[0].clamp(0.0, 1.0)) * 255.0).round() as u8);
            out.push((crate::hsl::linear_to_srgb(px[1].clamp(0.0, 1.0)) * 255.0).round() as u8);
            out.push((crate::hsl::linear_to_srgb(px[2].clamp(0.0, 1.0)) * 255.0).round() as u8);
            out.push((px[3].clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        out
    }

    /// Sample with bilinear filtering and clamp-to-edge.
    #[inline]
    pub fn sample_bilinear(&self, u: f32, v: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0; 4];
        }
        let u = if u.is_finite() { u } else { 0.0 };
        let v = if v.is_finite() { v } else { 0.0 };
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let p00 = self.get(x0, y0);
        let p10 = self.get(x1, y0);
        let p01 = self.get(x0, y1);
        let p11 = self.get(x1, y1);

        let mut out = [0.0f32; 4];
        for c in 0..4 {
            let top = p00[c] * (1.0 - tx) + p10[c] * tx;
            let bot = p01[c] * (1.0 - tx) + p11[c] * tx;
            out[c] = top * (1.0 - ty) + bot * ty;
        }
        out
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> [f32; 4] {
        self.pixels[(y as usize) * (self.width as usize) + (x as usize)]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, color: [f32; 4]) {
        self.pixels[(y as usize) * (self.width as usize) + (x as usize)] = color;
    }
}

mod serde_u32_256 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(arr: &[u32; 256], s: S) -> Result<S::Ok, S::Error> {
        arr.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u32; 256], D::Error> {
        let vec = Vec::<u32>::deserialize(d)?;
        vec.try_into()
            .map_err(|_| serde::de::Error::custom("expected array of length 256"))
    }
}

/// 256-bin RGB and Rec.709 luminance histogram.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Histogram256 {
    #[serde(with = "serde_u32_256")]
    pub r: [u32; 256],
    #[serde(with = "serde_u32_256")]
    pub g: [u32; 256],
    #[serde(with = "serde_u32_256")]
    pub b: [u32; 256],
    #[serde(with = "serde_u32_256")]
    pub luma: [u32; 256],
}

impl Default for Histogram256 {
    fn default() -> Self {
        Self {
            r: [0; 256],
            g: [0; 256],
            b: [0; 256],
            luma: [0; 256],
        }
    }
}

impl Histogram256 {
    /// Maximum count across all 4 channels (at least 1 to avoid division by zero in UI).
    pub fn max_bin(&self) -> u32 {
        let mut m = 1u32;
        for i in 0..256 {
            m = m
                .max(self.r[i])
                .max(self.g[i])
                .max(self.b[i])
                .max(self.luma[i]);
        }
        m
    }
}

/// Normalized crop rectangle `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropParams {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for CropParams {
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        }
    }
}

/// Layer transform parameters in normalized canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransformParams {
    /// Translation X in normalized canvas units (`0.0` = centered).
    pub translate_x: f32,
    /// Translation Y in normalized canvas units (`0.0` = centered).
    pub translate_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    /// Rotation in radians counter-clockwise.
    pub rotation_rad: f32,
    pub mirror_x: bool,
    pub flip_y: bool,
    pub opacity: f32,
    pub crop: CropParams,
    /// Source-to-canvas aspect ratio fit mode: `0` = contain, `1` = cover, `2` = stretch.
    pub fit_mode: u32,
}

impl Default for TransformParams {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_rad: 0.0,
            mirror_x: false,
            flip_y: false,
            opacity: 1.0,
            crop: CropParams::default(),
            fit_mode: 0,
        }
    }
}

/// Canvas background fill mode.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CanvasBg {
    Solid([f32; 4]),
    Gradient { top: [f32; 4], bottom: [f32; 4] },
    BlurSource { radius: f32 },
}

impl Default for CanvasBg {
    fn default() -> Self {
        Self::Solid([0.0, 0.0, 0.0, 1.0])
    }
}

/// Parametric mask shape type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum MaskType {
    None = 0,
    Linear = 1,
    Mirror = 2,
    Radial = 3,
    Rect = 4,
    Heart = 5,
    Star = 6,
}

/// Parametric SDF mask configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MaskParams {
    pub mask_type: MaskType,
    pub center_x: f32,
    pub center_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_rad: f32,
    pub feather: f32,
    pub corner_radius: f32,
    pub invert: bool,
}

impl Default for MaskParams {
    fn default() -> Self {
        Self {
            mask_type: MaskType::None,
            center_x: 0.5,
            center_y: 0.5,
            scale_x: 0.4,
            scale_y: 0.4,
            rotation_rad: 0.0,
            feather: 0.05,
            corner_radius: 0.05,
            invert: false,
        }
    }
}

/// Auto Cutout mask post-processing parameters matching `mask_chromakey.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CutoutRenderParams {
    pub enabled: bool,
    /// Soft edge feather ramp `[0.0, 1.0]`.
    pub feather: f32,
    /// Edge expansion / contraction `[-1.0, 1.0]` (`> 0` dilates, `< 0` erodes).
    pub expand: f32,
    /// Invert resulting alpha mask (`1.0 - alpha`).
    pub invert: bool,
}

impl Default for CutoutRenderParams {
    fn default() -> Self {
        Self {
            enabled: false,
            feather: 0.1,
            expand: 0.0,
            invert: false,
        }
    }
}

/// YCbCr chroma key parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChromaKeyParams {
    pub enabled: bool,
    /// Key color in sRGB `[0, 1]`.
    pub key_color_srgb: [f32; 3],
    /// Distance threshold / removal strength `[0, 1]`.
    pub intensity: f32,
    /// Soft edge transition width `[0, 1]`.
    pub smooth: f32,
    /// Despill strength removing key tint from edges `[0, 1]`.
    pub spill: f32,
}

impl Default for ChromaKeyParams {
    fn default() -> Self {
        Self {
            enabled: false,
            key_color_srgb: [0.0, 1.0, 0.0],
            intensity: 0.25,
            smooth: 0.1,
            spill: 0.5,
        }
    }
}

/// Control point in `[0, 1] x [0, 1]` for RGB tone curves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

impl CurvePoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// 4-channel RGB curves (`Master`, `Red`, `Green`, `Blue`), each with `2..=16` control points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RgbCurves {
    pub master: Vec<CurvePoint>,
    pub red: Vec<CurvePoint>,
    pub green: Vec<CurvePoint>,
    pub blue: Vec<CurvePoint>,
}

impl Default for RgbCurves {
    fn default() -> Self {
        let identity = vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1.0, 1.0)];
        Self {
            master: identity.clone(),
            red: identity.clone(),
            green: identity.clone(),
            blue: identity,
        }
    }
}

/// Single HSL channel adjustment (normalized `[-1, 1]`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HslChannelParams {
    /// Hue shift in normalized units (`-1..=1` maps to `-30°..=+30°`).
    pub hue: f32,
    /// Saturation adjustment (`-1..=1`).
    pub saturation: f32,
    /// Luminance adjustment (`-1..=1`).
    pub luminance: f32,
}

/// 8-channel selective HSL color grading config.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HslConfig {
    /// 0=Red(0°), 1=Orange(30°), 2=Yellow(60°), 3=Green(120°),
    /// 4=Aqua(180°), 5=Blue(240°), 6=Purple(275°), 7=Magenta(320°).
    pub channels: [HslChannelParams; 8],
}

impl HslConfig {
    /// Returns true when all 8 channels are effectively neutral.
    pub fn is_identity(&self) -> bool {
        self.channels.iter().all(|c| {
            c.hue.abs() < 1e-6 && c.saturation.abs() < 1e-6 && c.luminance.abs() < 1e-6
        })
    }
}

/// 13 primary color adjustment parameters.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct AdjustParams {
    /// Exposure in EV stops (`-3.0..=3.0`).
    pub exposure: f32,
    /// Contrast around 0.18 middle grey (`-1.0..=1.0`).
    pub contrast: f32,
    /// Midtone gamma brightness (`-1.0..=1.0`).
    pub brightness: f32,
    /// Global saturation multiplier delta (`-1.0..=1.0`, `0.0` = neutral).
    pub saturation: f32,
    /// Skin-tone-protected vibrance (`-1.0..=1.0`).
    pub vibrance: f32,
    /// Bradford white balance temperature (`-1.0..=1.0`, warm positive).
    pub temperature: f32,
    /// Bradford white balance tint (`-1.0..=1.0`, magenta positive).
    pub tint: f32,
    /// Highlights recovery / boost (`-1.0..=1.0`).
    pub highlights: f32,
    /// Shadows lift / deepen (`-1.0..=1.0`).
    pub shadows: f32,
    /// Fade black lift (`0.0..=1.0`).
    pub fade: f32,
    /// Unsharp mask sharpen amount (`0.0..=1.0`).
    pub sharpen: f32,
    /// Radial vignette strength (`-1.0..=1.0`, positive darkens corners).
    pub vignette: f32,
    /// Deterministic film grain amount (`0.0..=1.0`).
    pub grain: f32,
}

/// Complete color grade configuration for a clip.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ColorGradeParams {
    pub adjust: AdjustParams,
    pub curves: RgbCurves,
    pub hsl: HslConfig,
    /// 3D LUT mix intensity (`0.0..=1.0`).
    pub lut_intensity: f32,
    /// Optional built-in preset ID or identifier for the bound LUT texture.
    pub lut_enabled: bool,
    /// Before/After bypass toggle (shows original ungraded pixels when true).
    pub bypass: bool,
    /// Deterministic frame index for film grain seeding.
    pub frame_index: u32,
}

/// 12 active visual FX types applied in `sharpen_fx.wgsl` (plus `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum FxType {
    None = 0,
    Glitch = 1,
    ChromaticAberration = 2,
    Vhs = 3,
    FilmGrain = 4,
    Flash = 5,
    Blur = 6,
    ZoomPulse = 7,
    Shake = 8,
    Halation = 9,
    PrismSplit = 10,
    VignettePulse = 11,
    RetroScanlines = 12,
}

/// Effect parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FxParams {
    pub fx_type: FxType,
    pub intensity: f32,
    pub speed: f32,
    pub time_sec: f32,
    pub frame_index: u32,
}

impl Default for FxParams {
    fn default() -> Self {
        Self {
            fx_type: FxType::None,
            intensity: 0.0,
            speed: 1.0,
            time_sec: 0.0,
            frame_index: 0,
        }
    }
}

/// 13 active video transitions between clips (plus `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum TransitionType {
    None = 0,
    Dissolve = 1,
    BlackFade = 2,
    WhiteFade = 3,
    ZoomIn = 4,
    ZoomOut = 5,
    Slide = 6,
    Wipe = 7,
    Blur = 8,
    Glitch = 9,
    Shake = 10,
    Spin = 11,
    RadialWipe = 12,
    CrossZoom = 13,
}

impl TransitionType {
    /// Deprecated alias for the former combined `GlitchShake` variant.
    #[allow(non_upper_case_globals)]
    #[deprecated(note = "use TransitionType::Glitch or TransitionType::Shake")]
    pub const GlitchShake: Self = Self::Glitch;
}

/// Transition execution parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransitionParams {
    pub transition_type: TransitionType,
    /// Progress in `[0.0, 1.0]`.
    pub progress: f32,
    /// Direction angle in radians (used by Slide / Wipe).
    pub direction_rad: f32,
}

impl Default for TransitionParams {
    fn default() -> Self {
        Self {
            transition_type: TransitionType::None,
            progress: 0.0,
            direction_rad: 0.0,
        }
    }
}

/// 11 Porter-Duff / Photoshop blend modes for overlay compositing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum BlendMode {
    Normal = 0,
    Darken = 1,
    Multiply = 2,
    ColorBurn = 3,
    Lighten = 4,
    Screen = 5,
    Overlay = 6,
    SoftLight = 7,
    HardLight = 8,
    Difference = 9,
    Exclusion = 10,
}

/// Text overlay animation styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAnimation {
    None,
    Fade,
    SlideUp,
    SlideDown,
    SlideLeft,
    SlideRight,
    Pop,
    Typewriter,
    Bounce,
    Pulse,
}

/// Text fill style.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TextFill {
    Solid([f32; 4]),
    LinearGradient {
        start: [f32; 4],
        end: [f32; 4],
        angle_rad: f32,
    },
}

/// Text outline stroke config.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextStroke {
    pub color: [f32; 4],
    pub width_px: f32,
}

/// Text drop shadow config.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextShadow {
    pub color: [f32; 4],
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_px: f32,
}

/// Rounded background pill behind text block.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextBgPill {
    pub color: [f32; 4],
    pub padding_x: f32,
    pub padding_y: f32,
    pub corner_radius: f32,
}

/// Text overlay layout and styling parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextOverlayParams {
    pub text: String,
    pub font_size_px: f32,
    pub letter_spacing_px: f32,
    pub line_height_mult: f32,
    pub fill: TextFill,
    pub stroke: Option<TextStroke>,
    pub shadow: Option<TextShadow>,
    pub background: Option<TextBgPill>,
    pub opacity: f32,
    /// Horizontal center `[0, 1]`.
    pub center_x: f32,
    /// Vertical center `[0, 1]`.
    pub center_y: f32,
    pub anim_in: TextAnimation,
    pub anim_out: TextAnimation,
    pub anim_loop: TextAnimation,
    pub anim_in_duration_sec: f32,
    pub anim_out_duration_sec: f32,
    pub clip_duration_sec: f32,
    pub local_time_sec: f32,
}

impl Default for TextOverlayParams {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_size_px: 48.0,
            letter_spacing_px: 0.0,
            line_height_mult: 1.25,
            fill: TextFill::Solid([1.0, 1.0, 1.0, 1.0]),
            stroke: None,
            shadow: None,
            background: None,
            opacity: 1.0,
            center_x: 0.5,
            center_y: 0.5,
            anim_in: TextAnimation::None,
            anim_out: TextAnimation::None,
            anim_loop: TextAnimation::None,
            anim_in_duration_sec: 0.35,
            anim_out_duration_sec: 0.35,
            clip_duration_sec: 3.0,
            local_time_sec: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// GPU Uniform Structs (strictly 16-byte aligned, matching WGSL byte-for-byte)
// ---------------------------------------------------------------------------

/// Uniform buffer for `yuv_to_linear.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct YuvUniform {
    /// 0 = NV12, 1 = I420.
    pub format: u32,
    /// 0 = BT.709, 1 = BT.601.
    pub color_space: u32,
    /// 0 = limited range, 1 = full range.
    pub full_range: u32,
    pub _pad: u32,
}

/// Uniform buffer for `transform_crop.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TransformUniform {
    /// Inverse 2x2 linear matrix packed as `(m00, m01, m10, m11)`.
    pub inv_mat: [f32; 4],
    /// `(translate_x, translate_y, mirror_sign_x, flip_sign_y)`.
    pub translate_flags: [f32; 4],
    /// `(crop_left, crop_top, crop_right, crop_bottom)`.
    pub crop: [f32; 4],
    /// `(src_aspect, dst_aspect, opacity, bg_mode)` where bg_mode: 0=solid, 1=gradient, 2=blur.
    pub meta: [f32; 4],
    /// Primary background color (or gradient top).
    pub bg_color_a: [f32; 4],
    /// Secondary background color (gradient bottom).
    pub bg_color_b: [f32; 4],
}

/// Uniform buffer for `mask_chromakey.wgsl` (96 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct MaskChromaUniform {
    /// `(mask_type as f32, invert as f32, feather, corner_radius)`.
    pub mask_meta: [f32; 4],
    /// `(center_x, center_y, scale_x, scale_y)`.
    pub mask_rect: [f32; 4],
    /// `(cos_rot, sin_rot, cutout_inv_w, cutout_inv_h)`.
    pub mask_rot: [f32; 4],
    /// `(key_r_srgb, key_g_srgb, key_b_srgb, chroma_enabled)`.
    pub chroma_color: [f32; 4],
    /// `(intensity, smooth, spill, _pad)`.
    pub chroma_params: [f32; 4],
    /// `(cutout_enabled, cutout_feather, cutout_expand, cutout_invert)`.
    pub cutout_params: [f32; 4],
}

/// Uniform buffer for `color_grade.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ColorGradeUniform {
    /// `(exposure, contrast, brightness, saturation)`.
    pub adjust0: [f32; 4],
    /// `(vibrance, temperature, tint, highlights)`.
    pub adjust1: [f32; 4],
    /// `(shadows, fade, vignette, grain)`.
    pub adjust2: [f32; 4],
    /// `(lut_intensity, lut_enabled, bypass, frame_index as f32)`.
    pub flags: [f32; 4],
    /// `(curves_enabled, hsl_enabled, lut_size, aspect_ratio)`.
    pub flags2: [f32; 4],
    /// HSL Hue shifts for channels 0..4 and 4..8.
    pub hsl_hue: [[f32; 4]; 2],
    /// HSL Saturation shifts for channels 0..4 and 4..8.
    pub hsl_sat: [[f32; 4]; 2],
    /// HSL Luminance shifts for channels 0..4 and 4..8.
    pub hsl_lum: [[f32; 4]; 2],
}

/// Uniform buffer for `sharpen_fx.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SharpenFxUniform {
    /// `(sharpen_amount, fx_type as f32, fx_intensity, fx_speed)`.
    pub params0: [f32; 4],
    /// `(time_sec, frame_index as f32, inv_width, inv_height)`.
    pub params1: [f32; 4],
}

/// Uniform buffer for `transition_composite.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TransitionCompositeUniform {
    /// `(mode: 0=blend, 1=transition; blend_mode; transition_type; progress)`.
    pub params0: [f32; 4],
    /// `(direction_rad, overlay_opacity, inv_width, inv_height)`.
    pub params1: [f32; 4],
}

/// Uniform buffer for `text_overlay.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TextOverlayUniform {
    /// `(opacity, shadow_enabled, shadow_offset_u, shadow_offset_v)`.
    pub params0: [f32; 4],
    /// Shadow RGBA color (linear).
    pub shadow_color: [f32; 4],
}
