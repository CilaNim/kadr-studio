use engine_timeline::MediaId;
use serde::{Deserialize, Serialize};

use crate::error::AutoMontageError;

/// Maximum analysis frame width after downsampling.
pub const MAX_ANALYSIS_WIDTH: u32 = 160;

/// Maximum analysis frame height after downsampling.
pub const MAX_ANALYSIS_HEIGHT: u32 = 90;

/// Default minimum clip duration (700 ms).
pub const DEFAULT_MIN_CLIP_DURATION_US: i64 = 700_000;

/// Default maximum clip duration (4.5 s).
pub const DEFAULT_MAX_CLIP_DURATION_US: i64 = 4_500_000;

/// Hard minimum clip duration guard (100 ms).
pub const HARD_MIN_CLIP_DURATION_US: i64 = 100_000;

/// Auto-montage creative style presets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoMontageStyle {
    #[default]
    DynamicReels,
    VlogTalking,
    CinematicTravel,
    BeatSync,
    Custom,
}

impl AutoMontageStyle {
    /// All built-in style presets in canonical display order.
    pub const ALL: [Self; 5] = [
        Self::DynamicReels,
        Self::VlogTalking,
        Self::CinematicTravel,
        Self::BeatSync,
        Self::Custom,
    ];

    /// Stable lowercase identifier used in FFI payloads and ML feature encoding.
    pub const fn as_id(self) -> &'static str {
        match self {
            Self::DynamicReels => "dynamic_reels",
            Self::VlogTalking => "vlog_talking",
            Self::CinematicTravel => "cinematic_travel",
            Self::BeatSync => "beat_sync",
            Self::Custom => "custom",
        }
    }

    /// Stable index in `0..5` for one-hot ML feature encoding.
    pub const fn as_index(self) -> usize {
        match self {
            Self::DynamicReels => 0,
            Self::VlogTalking => 1,
            Self::CinematicTravel => 2,
            Self::BeatSync => 3,
            Self::Custom => 4,
        }
    }
}

/// Complete configuration for an auto-montage run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMontageConfig {
    pub style: AutoMontageStyle,
    /// Desired total timeline duration in microseconds (`0` = automatic).
    pub target_duration_us: i64,
    /// Cutting pace from `0.0` (calm, long shots) to `1.0` (fast, punchy cuts).
    pub cut_pace: f32,
    /// Probability weight for inserting transitions between adjacent clips (`0.0..=1.0`).
    pub transition_frequency: f32,
    /// Apply gentle exposure/contrast/color balance normalization per clip.
    pub auto_color_balance: bool,
    /// Apply style-matched Bezier speed ramps on energetic segments/drops.
    pub auto_speed_ramp: bool,
    /// Filter out silent segments when source audio is available.
    pub trim_silence: bool,
    /// Emit timed subtitle text clips when subtitle segments are provided.
    pub auto_subtitles: bool,
    /// Deterministic PRNG seed for reproducible variants and re-rolls.
    pub seed: u64,
    /// Minimum allowed output clip duration in microseconds.
    pub min_clip_duration_us: i64,
    /// Maximum allowed output clip duration in microseconds.
    pub max_clip_duration_us: i64,
}

impl Default for AutoMontageConfig {
    fn default() -> Self {
        Self::for_style(AutoMontageStyle::DynamicReels, 0, 42)
    }
}

impl AutoMontageConfig {
    /// Builds a style-tuned configuration using the provided target duration and seed.
    pub fn for_style(style: AutoMontageStyle, target_duration_us: i64, seed: u64) -> Self {
        let (cut_pace, transition_frequency, color, speed, silence, subtitles, min_d, max_d) =
            match style {
                AutoMontageStyle::DynamicReels => (
                    0.82,
                    0.55,
                    true,
                    true,
                    true,
                    true,
                    550_000,
                    2_400_000,
                ),
                AutoMontageStyle::VlogTalking => (
                    0.42,
                    0.22,
                    true,
                    false,
                    true,
                    true,
                    1_200_000,
                    5_500_000,
                ),
                AutoMontageStyle::CinematicTravel => (
                    0.35,
                    0.68,
                    true,
                    true,
                    false,
                    false,
                    1_500_000,
                    5_200_000,
                ),
                AutoMontageStyle::BeatSync => (
                    0.92,
                    0.48,
                    true,
                    true,
                    false,
                    false,
                    380_000,
                    1_800_000,
                ),
                AutoMontageStyle::Custom => (
                    0.55,
                    0.40,
                    true,
                    false,
                    false,
                    true,
                    DEFAULT_MIN_CLIP_DURATION_US,
                    DEFAULT_MAX_CLIP_DURATION_US,
                ),
            };

        Self {
            style,
            target_duration_us: target_duration_us.max(0),
            cut_pace,
            transition_frequency,
            auto_color_balance: color,
            auto_speed_ramp: speed,
            trim_silence: silence,
            auto_subtitles: subtitles,
            seed,
            min_clip_duration_us: min_d,
            max_clip_duration_us: max_d,
        }
    }

    /// Returns a clamped copy with finite numeric fields and valid min/max bounds.
    pub fn normalized(&self) -> Self {
        let cut_pace = if self.cut_pace.is_finite() {
            self.cut_pace.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let transition_frequency = if self.transition_frequency.is_finite() {
            self.transition_frequency.clamp(0.0, 1.0)
        } else {
            0.4
        };
        let min_clip_duration_us = self.min_clip_duration_us.max(HARD_MIN_CLIP_DURATION_US);
        let max_clip_duration_us = self.max_clip_duration_us.max(min_clip_duration_us);

        Self {
            style: self.style,
            target_duration_us: self.target_duration_us.max(0),
            cut_pace,
            transition_frequency,
            auto_color_balance: self.auto_color_balance,
            auto_speed_ramp: self.auto_speed_ramp,
            trim_silence: self.trim_silence,
            auto_subtitles: self.auto_subtitles,
            seed: self.seed,
            min_clip_duration_us,
            max_clip_duration_us,
        }
    }

    /// Validates configuration fields strictly.
    pub fn validate(&self) -> Result<(), AutoMontageError> {
        if self.target_duration_us < 0 {
            return Err(AutoMontageError::InvalidConfig(
                "target_duration_us must be >= 0".to_string(),
            ));
        }
        if !self.cut_pace.is_finite() || !(0.0..=1.0).contains(&self.cut_pace) {
            return Err(AutoMontageError::InvalidConfig(
                "cut_pace must be finite and within 0.0..=1.0".to_string(),
            ));
        }
        if !self.transition_frequency.is_finite()
            || !(0.0..=1.0).contains(&self.transition_frequency)
        {
            return Err(AutoMontageError::InvalidConfig(
                "transition_frequency must be finite and within 0.0..=1.0".to_string(),
            ));
        }
        if self.min_clip_duration_us < HARD_MIN_CLIP_DURATION_US {
            return Err(AutoMontageError::InvalidConfig(format!(
                "min_clip_duration_us must be >= {HARD_MIN_CLIP_DURATION_US}"
            )));
        }
        if self.max_clip_duration_us < self.min_clip_duration_us {
            return Err(AutoMontageError::InvalidConfig(
                "max_clip_duration_us must be >= min_clip_duration_us".to_string(),
            ));
        }
        Ok(())
    }
}

/// Localized preset descriptor returned to UI layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMontagePresetInfo {
    pub style: AutoMontageStyle,
    pub id: String,
    pub title_ru: String,
    pub title_en: String,
    pub description_ru: String,
    pub description_en: String,
    pub default_config: AutoMontageConfig,
}

/// Lightweight sampled video frame used for on-device visual scoring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameSample {
    pub timestamp_us: i64,
    pub width: u32,
    pub height: u32,
    /// Either 1-byte-per-pixel grayscale luma (`is_rgba = false`) or 4-byte RGBA (`is_rgba = true`).
    pub luma_or_rgba: Vec<u8>,
    pub is_rgba: bool,
    /// Optional subject salience/matting score in `0.0..=1.0`.
    pub subject_mask_score: Option<f32>,
}

impl FrameSample {
    /// Converts the frame to single-channel grayscale luma and downsamples if larger than `160x90`.
    pub fn to_analysis_luma(&self) -> Option<(u32, u32, Vec<u8>)> {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 {
            return None;
        }
        let pixels = w.checked_mul(h)?;

        let luma: Vec<u8> = if self.is_rgba {
            let expected = pixels.checked_mul(4)?;
            if self.luma_or_rgba.len() < expected {
                return None;
            }
            self.luma_or_rgba[..expected]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| {
                    let y = 0.2126 * f32::from(px[0])
                        + 0.7152 * f32::from(px[1])
                        + 0.0722 * f32::from(px[2]);
                    y.round().clamp(0.0, 255.0) as u8
                })
                .collect()
        } else {
            if self.luma_or_rgba.len() < pixels {
                return None;
            }
            self.luma_or_rgba[..pixels].to_vec()
        };

        if self.width <= MAX_ANALYSIS_WIDTH && self.height <= MAX_ANALYSIS_HEIGHT {
            return Some((self.width, self.height, luma));
        }

        let scale_x = MAX_ANALYSIS_WIDTH as f32 / self.width as f32;
        let scale_y = MAX_ANALYSIS_HEIGHT as f32 / self.height as f32;
        let scale = scale_x.min(scale_y);
        let dst_w = ((self.width as f32 * scale).round() as u32)
            .clamp(1, MAX_ANALYSIS_WIDTH);
        let dst_h = ((self.height as f32 * scale).round() as u32)
            .clamp(1, MAX_ANALYSIS_HEIGHT);

        let down = downsample_area_luma(&luma, w, h, dst_w as usize, dst_h as usize);
        Some((dst_w, dst_h, down))
    }
}

/// Area-averaging luma downsampler for clean sharpness/exposure preservation.
pub(crate) fn downsample_area_luma(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; dst_w * dst_h];
    for (dy, row) in out.chunks_exact_mut(dst_w).enumerate() {
        let y0 = (dy * src_h) / dst_h;
        let y1 = (((dy + 1) * src_h) / dst_h).max(y0 + 1).min(src_h);
        for (dx, px) in row.iter_mut().enumerate() {
            let x0 = (dx * src_w) / dst_w;
            let x1 = (((dx + 1) * src_w) / dst_w).max(x0 + 1).min(src_w);
            let mut sum = 0u64;
            let mut count = 0u64;
            for sy in y0..y1 {
                let row_off = sy * src_w;
                for &val in &src[row_off + x0..row_off + x1] {
                    sum += u64::from(val);
                    count += 1;
                }
            }
            *px = if count > 0 {
                (sum / count).min(255) as u8
            } else {
                0
            };
        }
    }
    out
}

/// Source video/photo asset provided to the auto-montage engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceMediaInput {
    pub media_id: MediaId,
    pub label: String,
    pub duration_us: i64,
    pub width: u32,
    pub height: u32,
    pub frames: Vec<FrameSample>,
    pub audio_pcm: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Background music track used for beat-aligned cutting and drop detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicTrackInput {
    pub media_id: MediaId,
    pub label: String,
    pub duration_us: i64,
    pub pcm: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Timed subtitle segment (e.g., from Whisper transcription).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleSegmentInput {
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

/// Coarse progress stage emitted during an auto-montage run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoMontageStage {
    AnalyzingVideo,
    AnalyzingAudio,
    ScoringSegments,
    AssemblingTimeline,
    Complete,
}

/// Progress event sent to UI callers during auto-montage generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMontageProgress {
    pub stage: AutoMontageStage,
    pub fraction: f32,
    pub message: String,
}

impl AutoMontageProgress {
    pub fn new(stage: AutoMontageStage, fraction: f32, message: impl Into<String>) -> Self {
        let clamped = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            stage,
            fraction: clamped,
            message: message.into(),
        }
    }
}
