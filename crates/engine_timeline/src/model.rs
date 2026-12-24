use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::TimelineError;
use crate::keyframes::{ClipKeyframes, Vec2};
use crate::speed::SpeedConfig;
use crate::time::{RationalFps, TimeUs};

pub const PROJECT_SCHEMA_VERSION: u32 = 1;
pub const MAX_RGB_CURVE_POINTS: usize = 16;
pub const MIN_AUDIO_VOLUME: f32 = 0.0;
pub const MAX_AUDIO_VOLUME: f32 = 2.0;

macro_rules! id_newtype {
    ($name:ident) => {
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            PartialOrd,
            Ord,
            Hash,
            Serialize,
            Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_newtype!(ClipId);
id_newtype!(TrackId);
id_newtype!(MediaId);

/// Project canvas aspect ratio presets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AspectRatio {
    #[default]
    Portrait9x16,
    Landscape16x9,
    Square1x1,
    Portrait4x5,
    Portrait3x4,
    Cinema235x1,
    Original,
    Custom {
        width: u32,
        height: u32,
    },
}

impl AspectRatio {
    /// Returns the default canvas pixel dimensions `(width, height)` targeting a 1080p baseline.
    pub fn default_dimensions(self) -> (u32, u32) {
        match self {
            Self::Portrait9x16 => (1080, 1920),
            Self::Landscape16x9 => (1920, 1080),
            Self::Square1x1 => (1080, 1080),
            Self::Portrait4x5 => (1080, 1350),
            Self::Portrait3x4 => (1080, 1440),
            Self::Cinema235x1 => (1920, 816),
            Self::Original => (1920, 1080),
            Self::Custom { width, height } => (width.max(2), height.max(2)),
        }
    }
}

/// Background fill rendered behind clips that do not cover the canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CanvasBackground {
    Color {
        rgba: [f32; 4],
    },
    Gradient {
        start_rgba: [f32; 4],
        end_rgba: [f32; 4],
        angle_deg: f32,
    },
    BlurSource {
        sigma: f32,
    },
    Image {
        media_ref: MediaId,
    },
}

impl Default for CanvasBackground {
    fn default() -> Self {
        Self::Color {
            rgba: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// Global canvas geometry and timing configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasConfig {
    pub aspect_ratio: AspectRatio,
    pub background: CanvasBackground,
    pub fps: RationalFps,
    pub width: u32,
    pub height: u32,
}

impl Default for CanvasConfig {
    fn default() -> Self {
        let aspect_ratio = AspectRatio::Portrait9x16;
        let (width, height) = aspect_ratio.default_dimensions();
        Self {
            aspect_ratio,
            background: CanvasBackground::default(),
            fps: RationalFps::FPS_30,
            width,
            height,
        }
    }
}

impl CanvasConfig {
    pub fn with_aspect(aspect_ratio: AspectRatio, fps: RationalFps) -> Self {
        let (width, height) = aspect_ratio.default_dimensions();
        Self {
            aspect_ratio,
            background: CanvasBackground::default(),
            fps,
            width,
            height,
        }
    }

    pub fn validate(&self) -> Result<(), TimelineError> {
        if self.width < 2 || self.height < 2 {
            return Err(TimelineError::InvalidCanvasDimensions {
                width: self.width,
                height: self.height,
            });
        }
        RationalFps::new(self.fps.num, self.fps.den)?;
        Ok(())
    }
}

/// Geometric transform applied to a clip on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Normalized horizontal offset from center (`-1.0..=1.0`).
    pub position_x: f64,
    /// Normalized vertical offset from center (`-1.0..=1.0`).
    pub position_y: f64,
    /// Uniform scale multiplier (`1.0` = nominal fit).
    pub scale: f64,
    /// Clockwise rotation in degrees.
    pub rotation_deg: f64,
    /// Layer opacity (`0.0..=1.0`).
    pub opacity: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position_x: 0.0,
            position_y: 0.0,
            scale: 1.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            flip_h: false,
            flip_v: false,
        }
    }
}

/// Normalized crop margins (`0.0..=1.0` removed from each edge).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// How source media fits inside the project canvas.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FitMode {
    #[default]
    Fit,
    Fill,
    Stretch,
}

/// 13-parameter primary color adjustment block.
/// Neutral default is `0.0` for every control.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorAdjust {
    /// Exposure in EV stops (`-2.0..=2.0`).
    pub exposure: f32,
    /// Contrast around middle gray (`-1.0..=1.0`).
    pub contrast: f32,
    /// Midtone brightness lift (`-1.0..=1.0`).
    pub brightness: f32,
    /// Global saturation (`-1.0..=1.0`).
    pub saturation: f32,
    /// Skin-tone-aware vibrance (`-1.0..=1.0`).
    pub vibrance: f32,
    /// White balance temperature (`-1.0..=1.0`, cool..warm).
    pub temperature: f32,
    /// White balance tint (`-1.0..=1.0`, green..magenta).
    pub tint: f32,
    /// Highlights recovery/boost (`-1.0..=1.0`).
    pub highlights: f32,
    /// Shadows lift/crush (`-1.0..=1.0`).
    pub shadows: f32,
    /// Matte black-point fade (`0.0..=1.0`).
    pub fade: f32,
    /// Unsharp mask sharpen (`0.0..=1.0`).
    pub sharpen: f32,
    /// Radial vignette strength (`0.0..=1.0`).
    pub vignette: f32,
    /// Film grain intensity (`0.0..=1.0`).
    pub grain: f32,
}

impl ColorAdjust {
    pub fn clamped(self) -> Self {
        Self {
            exposure: self.exposure.clamp(-2.0, 2.0),
            contrast: self.contrast.clamp(-1.0, 1.0),
            brightness: self.brightness.clamp(-1.0, 1.0),
            saturation: self.saturation.clamp(-1.0, 1.0),
            vibrance: self.vibrance.clamp(-1.0, 1.0),
            temperature: self.temperature.clamp(-1.0, 1.0),
            tint: self.tint.clamp(-1.0, 1.0),
            highlights: self.highlights.clamp(-1.0, 1.0),
            shadows: self.shadows.clamp(-1.0, 1.0),
            fade: self.fade.clamp(0.0, 1.0),
            sharpen: self.sharpen.clamp(0.0, 1.0),
            vignette: self.vignette.clamp(0.0, 1.0),
            grain: self.grain.clamp(0.0, 1.0),
        }
    }

    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }
}

/// Control point on an RGB tone curve in `[0.0, 1.0] x [0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

impl CurvePoint {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
        }
    }
}

/// Master + R/G/B tone curves, each supporting up to 16 control points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RgbCurves {
    pub master: Vec<CurvePoint>,
    pub red: Vec<CurvePoint>,
    pub green: Vec<CurvePoint>,
    pub blue: Vec<CurvePoint>,
}

impl Default for RgbCurves {
    fn default() -> Self {
        let identity = || vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1.0, 1.0)];
        Self {
            master: identity(),
            red: identity(),
            green: identity(),
            blue: identity(),
        }
    }
}

impl RgbCurves {
    pub fn validate(&self) -> Result<(), TimelineError> {
        for (name, pts) in [
            ("master", &self.master),
            ("red", &self.red),
            ("green", &self.green),
            ("blue", &self.blue),
        ] {
            if pts.len() < 2 || pts.len() > MAX_RGB_CURVE_POINTS {
                return Err(TimelineError::InvalidCurve(format!(
                    "{name} curve must contain 2..={MAX_RGB_CURVE_POINTS} points, got {}",
                    pts.len()
                )));
            }
            for p in pts {
                if !p.x.is_finite() || !p.y.is_finite() {
                    return Err(TimelineError::InvalidCurve(format!(
                        "{name} curve contains non-finite coordinate"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// 8-channel selective HSL bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(usize)]
pub enum HslChannel {
    Red = 0,
    Orange = 1,
    Yellow = 2,
    Green = 3,
    Aqua = 4,
    Blue = 5,
    Purple = 6,
    Magenta = 7,
}

impl HslChannel {
    pub const ALL: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Aqua,
        Self::Blue,
        Self::Purple,
        Self::Magenta,
    ];
}

/// Selective adjustment for one HSL color band (`-1.0..=1.0`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HslAdjustment {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

impl HslAdjustment {
    pub fn clamped(self) -> Self {
        Self {
            hue: self.hue.clamp(-1.0, 1.0),
            saturation: self.saturation.clamp(-1.0, 1.0),
            luminance: self.luminance.clamp(-1.0, 1.0),
        }
    }
}

/// Complete 8-channel HSL grading table.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HslConfig {
    pub channels: [HslAdjustment; 8],
}

impl HslConfig {
    pub fn get(&self, channel: HslChannel) -> HslAdjustment {
        self.channels[channel as usize]
    }

    pub fn set(&mut self, channel: HslChannel, adj: HslAdjustment) {
        self.channels[channel as usize] = adj.clamped();
    }
}

/// 3D LUT / Filter reference and blend intensity (`0.0..=1.0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LutConfig {
    pub lut_id: Option<String>,
    pub path: Option<String>,
    pub intensity: f32,
}

impl Default for LutConfig {
    fn default() -> Self {
        Self {
            lut_id: None,
            path: None,
            intensity: 1.0,
        }
    }
}

/// Complete non-destructive color grading stack for a clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorGrade {
    pub adjust: ColorAdjust,
    pub curves: RgbCurves,
    pub hsl: HslConfig,
    pub lut: Option<LutConfig>,
    pub enabled: bool,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            adjust: ColorAdjust::default(),
            curves: RgbCurves::default(),
            hsl: HslConfig::default(),
            lut: None,
            enabled: true,
        }
    }
}

/// Geometric mask shape presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaskShape {
    Linear,
    Mirror,
    Radial,
    Rectangle,
    Heart,
    Star,
}

/// Clip alpha mask descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MaskConfig {
    pub shape: MaskShape,
    /// Normalized mask center (`0.5, 0.5` is frame center).
    pub center: Vec2,
    /// Normalized mask half-size / scale.
    pub scale: Vec2,
    pub rotation_deg: f64,
    pub invert: bool,
    /// Edge feather softness (`0.0..=1.0`).
    pub feather: f64,
}

impl Default for MaskConfig {
    fn default() -> Self {
        Self {
            shape: MaskShape::Radial,
            center: Vec2::new(0.5, 0.5),
            scale: Vec2::new(0.5, 0.5),
            rotation_deg: 0.0,
            invert: false,
            feather: 0.1,
        }
    }
}

/// Auto Cutout (AI background removal) post-processing configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CutoutConfig {
    pub enabled: bool,
    /// Soft alpha edge feathering (`0.0..=1.0`).
    pub feather: f32,
    /// Edge expand (`> 0.0`) or contract (`< 0.0`) in `-1.0..=1.0`.
    pub expand: f32,
    /// Invert the cutout matte (`1.0 - alpha`).
    pub invert: bool,
}

impl Default for CutoutConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            feather: 0.1,
            expand: 0.0,
            invert: false,
        }
    }
}

impl CutoutConfig {
    pub fn clamped(self) -> Self {
        Self {
            enabled: self.enabled,
            feather: self.feather.clamp(0.0, 1.0),
            expand: self.expand.clamp(-1.0, 1.0),
            invert: self.invert,
        }
    }
}

/// YCbCr chroma key configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChromaKeyConfig {
    /// Key RGB color (`0.0..=1.0`).
    pub key_color: [f32; 3],
    /// Keying threshold strength (`0.0..=1.0`).
    pub intensity: f32,
    /// Color spill suppression (`0.0..=1.0`).
    pub spill: f32,
    /// Edge smoothing (`0.0..=1.0`).
    pub smooth: f32,
    pub enabled: bool,
}

impl Default for ChromaKeyConfig {
    fn default() -> Self {
        Self {
            key_color: [0.0, 1.0, 0.0],
            intensity: 0.35,
            spill: 0.25,
            smooth: 0.1,
            enabled: true,
        }
    }
}

/// 11 layer compositing blend modes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    Lighten,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
}

/// 13 active clip transition types (+ `None`, plus legacy `GlitchShake` alias).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransitionType {
    #[default]
    None,
    Dissolve,
    BlackFade,
    WhiteFade,
    ZoomIn,
    ZoomOut,
    Slide,
    Wipe,
    Blur,
    Glitch,
    Shake,
    Spin,
    RadialWipe,
    CrossZoom,
    /// Legacy combined transition kept for backward compatibility with older projects/callers.
    GlitchShake,
}

impl TransitionType {
    pub const ACTIVE_ALL: [Self; 13] = [
        Self::Dissolve,
        Self::BlackFade,
        Self::WhiteFade,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::Slide,
        Self::Wipe,
        Self::Blur,
        Self::Glitch,
        Self::Shake,
        Self::Spin,
        Self::RadialWipe,
        Self::CrossZoom,
    ];
}

/// Transition attached to a clip boundary.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransitionConfig {
    pub kind: TransitionType,
    pub duration_us: TimeUs,
}

impl TransitionConfig {
    pub fn new(kind: TransitionType, duration_us: TimeUs) -> Self {
        Self {
            kind,
            duration_us: duration_us.max_zero(),
        }
    }
}

/// 12 active built-in temporal/spatial FX types (+ `None`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FxType {
    #[default]
    None,
    Glitch,
    ChromaticAberration,
    Vhs,
    FilmGrain,
    Flash,
    Blur,
    ZoomPulse,
    Shake,
    Halation,
    PrismSplit,
    VignettePulse,
    RetroScanlines,
}

impl FxType {
    pub const ACTIVE_ALL: [Self; 12] = [
        Self::Glitch,
        Self::ChromaticAberration,
        Self::Vhs,
        Self::FilmGrain,
        Self::Flash,
        Self::Blur,
        Self::ZoomPulse,
        Self::Shake,
        Self::Halation,
        Self::PrismSplit,
        Self::VignettePulse,
        Self::RetroScanlines,
    ];
}

/// Clip-scoped FX instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxConfig {
    pub kind: FxType,
    pub intensity: f32,
    pub start_offset_us: TimeUs,
    /// `None` means the FX spans until the end of the clip.
    pub duration_us: Option<TimeUs>,
}

/// Voice changer presets matching `engine_audio`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoiceChangerPreset {
    #[default]
    None,
    Chipmunk,
    Deep,
    Robot,
    Echo,
    Telephone,
}

/// Audio settings attached to a video or audio clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioClipConfig {
    /// Gain multiplier (`0.0..=2.0`, i.e. 0%..200%).
    pub volume: f32,
    pub muted: bool,
    pub fade_in_us: TimeUs,
    pub fade_out_us: TimeUs,
    /// Spectral denoise intensity (`0.0..=1.0`).
    pub denoise: f32,
    pub voice_changer: VoiceChangerPreset,
    /// Manual or detected beat markers in clip-local output microseconds.
    pub beat_markers: Vec<TimeUs>,
}

impl Default for AudioClipConfig {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            fade_in_us: TimeUs::ZERO,
            fade_out_us: TimeUs::ZERO,
            denoise: 0.0,
            voice_changer: VoiceChangerPreset::None,
            beat_markers: Vec::new(),
        }
    }
}

impl AudioClipConfig {
    pub fn clamped(mut self) -> Self {
        self.volume = self.volume.clamp(MIN_AUDIO_VOLUME, MAX_AUDIO_VOLUME);
        self.fade_in_us = self.fade_in_us.max_zero();
        self.fade_out_us = self.fade_out_us.max_zero();
        self.denoise = self.denoise.clamp(0.0, 1.0);
        self.beat_markers.sort();
        self.beat_markers.dedup();
        self
    }
}

/// Text animation presets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextAnimationType {
    #[default]
    None,
    Fade,
    Slide,
    Pop,
    Typewriter,
    Bounce,
    Pulse,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextAnimation {
    pub kind: TextAnimationType,
    pub duration_us: TimeUs,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextGradient {
    pub start_rgba: [f32; 4],
    pub end_rgba: [f32; 4],
    pub angle_deg: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextStroke {
    pub color: [f32; 4],
    pub width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextShadow {
    pub color: [f32; 4],
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextBackground {
    pub color: [f32; 4],
    pub corner_radius: f32,
    pub padding_x: f32,
    pub padding_y: f32,
}

/// Rich text styling and animation configuration for text/subtitle clips.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyleConfig {
    pub text: String,
    pub font_path: Option<String>,
    pub font_size: f32,
    pub color: [f32; 4],
    pub gradient: Option<TextGradient>,
    pub stroke: Option<TextStroke>,
    pub shadow: Option<TextShadow>,
    pub background: Option<TextBackground>,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub animation_in: TextAnimation,
    pub animation_out: TextAnimation,
    pub animation_loop: TextAnimation,
}

impl Default for TextStyleConfig {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_path: None,
            font_size: 48.0,
            color: [1.0, 1.0, 1.0, 1.0],
            gradient: None,
            stroke: None,
            shadow: None,
            background: None,
            letter_spacing: 0.0,
            line_height: 1.2,
            animation_in: TextAnimation::default(),
            animation_out: TextAnimation::default(),
            animation_loop: TextAnimation::default(),
        }
    }
}

/// Replaceable media slot metadata for VN-style project templates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSlot {
    pub slot_id: String,
    pub label: String,
    pub expected_duration_us: TimeUs,
    pub accepts_video: bool,
    pub accepts_photo: bool,
    pub required: bool,
}

/// Media/content kind of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClipKind {
    Video,
    Photo,
    Gif,
    Sticker,
    Text,
    Audio,
}

/// Overlay track classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OverlayTrackKind {
    Video,
    Photo,
    Gif,
    Sticker,
    Text,
}

/// Audio track classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioTrackKind {
    Music,
    Sfx,
    Extracted,
    Voiceover,
}

/// Non-destructive timeline clip entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub kind: ClipKind,
    pub media_ref: Option<MediaId>,
    pub timeline_start_us: TimeUs,
    pub source_in_us: TimeUs,
    pub source_out_us: TimeUs,
    pub speed: SpeedConfig,
    pub reversed: bool,
    pub frozen: bool,
    pub transform: Transform,
    pub crop: CropRect,
    pub fit_mode: FitMode,
    pub color_grade: ColorGrade,
    pub mask: Option<MaskConfig>,
    pub chroma_key: Option<ChromaKeyConfig>,
    #[serde(default)]
    pub cutout: CutoutConfig,
    pub blend_mode: BlendMode,
    pub fx: Vec<FxConfig>,
    pub transition_in: Option<TransitionConfig>,
    pub transition_out: Option<TransitionConfig>,
    pub keyframes: ClipKeyframes,
    pub audio: AudioClipConfig,
    pub text_style: Option<TextStyleConfig>,
    pub template_slot: Option<TemplateSlot>,
}

impl Clip {
    /// Creates a new video clip with default non-destructive parameters.
    pub fn new_video(media_ref: MediaId, duration_us: TimeUs) -> Self {
        Self::new_with_kind(ClipKind::Video, Some(media_ref), duration_us)
    }

    /// Creates a new photo clip.
    pub fn new_photo(media_ref: MediaId, duration_us: TimeUs) -> Self {
        Self::new_with_kind(ClipKind::Photo, Some(media_ref), duration_us)
    }

    /// Creates a new audio clip.
    pub fn new_audio(media_ref: MediaId, duration_us: TimeUs) -> Self {
        Self::new_with_kind(ClipKind::Audio, Some(media_ref), duration_us)
    }

    /// Creates a new text clip.
    pub fn new_text(style: TextStyleConfig, duration_us: TimeUs) -> Self {
        let mut clip = Self::new_with_kind(ClipKind::Text, None, duration_us);
        clip.text_style = Some(style);
        clip
    }

    pub fn new_with_kind(kind: ClipKind, media_ref: Option<MediaId>, duration_us: TimeUs) -> Self {
        Self {
            id: ClipId::new(),
            kind,
            media_ref,
            timeline_start_us: TimeUs::ZERO,
            source_in_us: TimeUs::ZERO,
            source_out_us: duration_us.max_zero(),
            speed: SpeedConfig::default(),
            reversed: false,
            frozen: false,
            transform: Transform::default(),
            crop: CropRect::default(),
            fit_mode: FitMode::default(),
            color_grade: ColorGrade::default(),
            mask: None,
            chroma_key: None,
            cutout: CutoutConfig::default(),
            blend_mode: BlendMode::default(),
            fx: Vec::new(),
            transition_in: None,
            transition_out: None,
            keyframes: ClipKeyframes::default(),
            audio: AudioClipConfig::default(),
            text_style: None,
            template_slot: None,
        }
    }

    /// Duration of the source span in microseconds.
    #[inline]
    pub fn source_duration_us(&self) -> TimeUs {
        (self.source_out_us - self.source_in_us).max_zero()
    }

    /// Effective timeline output duration in microseconds after speed curve mapping.
    /// Frozen clips use their exact `source_duration_us` directly (static frame).
    #[inline]
    pub fn timeline_duration_us(&self) -> TimeUs {
        let src = self.source_duration_us();
        if self.frozen {
            src
        } else {
            self.speed.output_duration_us(src)
        }
    }

    /// Exclusive timeline end timestamp in microseconds.
    #[inline]
    pub fn timeline_end_us(&self) -> TimeUs {
        self.timeline_start_us + self.timeline_duration_us()
    }

    /// Returns the safe effective duration of `transition_in`, clamped to
    /// `min(self_dur / 2, prev_dur / 2)` so short clips never overlap or produce invalid ratios.
    pub fn effective_transition_in_us(&self, prev_clip_dur_us: Option<TimeUs>) -> TimeUs {
        let Some(tr) = self.transition_in else {
            return TimeUs::ZERO;
        };
        if tr.kind == TransitionType::None || tr.duration_us.0 <= 0 {
            return TimeUs::ZERO;
        }
        let curr_half = TimeUs(self.timeline_duration_us().0.max(0) / 2);
        let max_dur = match prev_clip_dur_us {
            Some(prev) => curr_half.min(TimeUs(prev.0.max(0) / 2)),
            None => curr_half,
        };
        tr.duration_us.clamp(TimeUs::ZERO, max_dur)
    }

    /// Validates that clip timing is well-formed.
    pub fn validate(&self) -> Result<(), TimelineError> {
        if self.source_out_us <= self.source_in_us {
            return Err(TimelineError::InvalidDuration {
                start_us: self.source_in_us.0,
                end_us: self.source_out_us.0,
            });
        }
        self.color_grade.curves.validate()?;
        Ok(())
    }
}

/// Primary magnetic ripple track: clips are strictly contiguous starting at `0`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct MainTrack {
    pub id: TrackId,
    pub clips: Vec<Clip>,
}

impl MainTrack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reflows every clip magnetically so there are zero gaps and zero overlaps.
    pub fn ripple_reflow(&mut self) {
        let mut cursor = TimeUs::ZERO;
        for clip in &mut self.clips {
            clip.timeline_start_us = cursor;
            cursor += clip.timeline_duration_us();
        }
    }

    /// Total duration of the magnetic main track.
    pub fn total_duration_us(&self) -> TimeUs {
        self.clips
            .iter()
            .fold(TimeUs::ZERO, |acc, c| acc + c.timeline_duration_us())
    }

    /// Returns true if all main-track clips obey strict zero-gap magnetic contiguity.
    pub fn check_ripple_invariant(&self) -> bool {
        let mut expected = TimeUs::ZERO;
        for clip in &self.clips {
            if clip.timeline_start_us != expected {
                return false;
            }
            expected += clip.timeline_duration_us();
        }
        true
    }

    pub fn find_clip_index(&self, clip_id: ClipId) -> Option<usize> {
        self.clips.iter().position(|c| c.id == clip_id)
    }
}

/// Free-positioned overlay track (video PIP, photo, GIF, sticker, text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayTrack {
    pub id: TrackId,
    pub name: String,
    pub kind: OverlayTrackKind,
    pub z_index: i32,
    pub muted: bool,
    pub visible: bool,
    pub clips: Vec<Clip>,
}

impl OverlayTrack {
    pub fn new(name: impl Into<String>, kind: OverlayTrackKind, z_index: i32) -> Self {
        Self {
            id: TrackId::new(),
            name: name.into(),
            kind,
            z_index,
            muted: false,
            visible: true,
            clips: Vec::new(),
        }
    }

    pub fn find_clip_index(&self, clip_id: ClipId) -> Option<usize> {
        self.clips.iter().position(|c| c.id == clip_id)
    }
}

/// Independent audio track (music, SFX, extracted audio, voiceover).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    pub id: TrackId,
    pub name: String,
    pub kind: AudioTrackKind,
    pub volume: f32,
    pub muted: bool,
    pub clips: Vec<Clip>,
}

impl AudioTrack {
    pub fn new(name: impl Into<String>, kind: AudioTrackKind) -> Self {
        Self {
            id: TrackId::new(),
            name: name.into(),
            kind,
            volume: 1.0,
            muted: false,
            clips: Vec::new(),
        }
    }

    pub fn find_clip_index(&self, clip_id: ClipId) -> Option<usize> {
        self.clips.iter().position(|c| c.id == clip_id)
    }
}

/// Root non-destructive project document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub version: u32,
    pub created_at_epoch_ms: u64,
    pub modified_at_epoch_ms: u64,
    pub canvas: CanvasConfig,
    pub main_track: MainTrack,
    pub overlay_tracks: Vec<OverlayTrack>,
    pub audio_tracks: Vec<AudioTrack>,
    /// Optional known full durations for referenced media assets (used to clamp trim/slip).
    pub media_durations: BTreeMap<MediaId, TimeUs>,
}

impl Project {
    pub fn new(name: impl Into<String>, canvas: CanvasConfig) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            version: PROJECT_SCHEMA_VERSION,
            created_at_epoch_ms: 0,
            modified_at_epoch_ms: 0,
            canvas,
            main_track: MainTrack::new(),
            overlay_tracks: Vec::new(),
            audio_tracks: Vec::new(),
            media_durations: BTreeMap::new(),
        }
    }

    /// Computes total project duration across main, overlay, and audio tracks.
    pub fn total_duration_us(&self) -> TimeUs {
        let mut max_end = self.main_track.total_duration_us();
        for track in &self.overlay_tracks {
            for clip in &track.clips {
                max_end = max_end.max(clip.timeline_end_us());
            }
        }
        for track in &self.audio_tracks {
            for clip in &track.clips {
                max_end = max_end.max(clip.timeline_end_us());
            }
        }
        max_end
    }

    /// Looks up a clip immutably across all tracks.
    pub fn find_clip(&self, clip_id: ClipId) -> Option<(&Clip, TrackLocation)> {
        if let Some(idx) = self.main_track.find_clip_index(clip_id) {
            return Some((&self.main_track.clips[idx], TrackLocation::Main(idx)));
        }
        for (t_idx, track) in self.overlay_tracks.iter().enumerate() {
            if let Some(c_idx) = track.find_clip_index(clip_id) {
                return Some((
                    &track.clips[c_idx],
                    TrackLocation::Overlay {
                        track_idx: t_idx,
                        track_id: track.id,
                        clip_idx: c_idx,
                    },
                ));
            }
        }
        for (t_idx, track) in self.audio_tracks.iter().enumerate() {
            if let Some(c_idx) = track.find_clip_index(clip_id) {
                return Some((
                    &track.clips[c_idx],
                    TrackLocation::Audio {
                        track_idx: t_idx,
                        track_id: track.id,
                        clip_idx: c_idx,
                    },
                ));
            }
        }
        None
    }

    /// Looks up a clip mutably across all tracks.
    pub fn find_clip_mut(&mut self, clip_id: ClipId) -> Option<(&mut Clip, TrackLocation)> {
        if let Some(idx) = self.main_track.find_clip_index(clip_id) {
            return Some((&mut self.main_track.clips[idx], TrackLocation::Main(idx)));
        }
        for (t_idx, track) in self.overlay_tracks.iter_mut().enumerate() {
            if let Some(c_idx) = track.find_clip_index(clip_id) {
                let track_id = track.id;
                return Some((
                    &mut track.clips[c_idx],
                    TrackLocation::Overlay {
                        track_idx: t_idx,
                        track_id,
                        clip_idx: c_idx,
                    },
                ));
            }
        }
        for (t_idx, track) in self.audio_tracks.iter_mut().enumerate() {
            if let Some(c_idx) = track.find_clip_index(clip_id) {
                let track_id = track.id;
                return Some((
                    &mut track.clips[c_idx],
                    TrackLocation::Audio {
                        track_idx: t_idx,
                        track_id,
                        clip_idx: c_idx,
                    },
                ));
            }
        }
        None
    }

    /// Reflows the main track and keeps its ripple invariant intact.
    pub fn reflow_main(&mut self) {
        self.main_track.ripple_reflow();
    }
}

/// Location of a clip within a [`Project`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackLocation {
    Main(usize),
    Overlay {
        track_idx: usize,
        track_id: TrackId,
        clip_idx: usize,
    },
    Audio {
        track_idx: usize,
        track_id: TrackId,
        clip_idx: usize,
    },
}
