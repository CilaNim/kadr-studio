use std::sync::atomic::{AtomicBool, Ordering};

use engine_audio::BeatDensity;
use engine_timeline::{
    Clip, ColorAdjust, CommandStack, Project, SpeedConfig, SpeedPreset, TextAnimation,
    TextAnimationType, TextBackground, TextStyleConfig, TimeUs, TimelineCommand, TransitionConfig,
    TransitionType,
};
use serde::{Deserialize, Serialize};

use crate::config::{
    AutoMontageConfig, AutoMontagePresetInfo, AutoMontageProgress, AutoMontageStage,
    AutoMontageStyle, MusicTrackInput, SourceMediaInput, SubtitleSegmentInput,
    HARD_MIN_CLIP_DURATION_US,
};
use crate::error::AutoMontageError;
use crate::features::{analyze_music, extract_video_segments, CandidateSegment, MusicAnalysis};
use crate::scorer::{OnnxScorer, ScoredSegment, SegmentScorer};

const DEFAULT_AUTO_MAX_DURATION_US: i64 = 60_000_000;
const MIN_TRANSITION_DURATION_US: i64 = 80_000;
const MIN_CLIP_FOR_TRANSITION_US: i64 = 200_000;
const BEAT_SNAP_WINDOW_US: i64 = 450_000;
const DROP_PROXIMITY_US: i64 = 650_000;

/// Deterministic SplitMix64 pseudo-random generator for reproducible montage variants.
#[derive(Debug, Clone)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f32(&mut self) -> f32 {
        // Upper 24 bits mapped uniformly into [0.0, 1.0).
        let bits = (self.next_u64() >> 40) as u32;
        bits as f32 / ((1_u32 << 24) as f32)
    }

    fn choose_index(&mut self, len: usize) -> usize {
        if len <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % len
    }
}

/// Assembled non-destructive montage ready to apply atomically to a [`Project`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMontagePlan {
    pub main_clips: Vec<Clip>,
    pub audio_clips: Vec<Clip>,
    pub text_clips: Vec<Clip>,
    pub beat_markers_us: Vec<i64>,
    pub used_onnx: bool,
    pub seed: u64,
    pub total_duration_us: i64,
}

/// Compact summary returned after applying an [`AutoMontagePlan`] to a [`Project`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMontageSummary {
    pub clip_count: usize,
    pub audio_clip_count: usize,
    pub subtitle_count: usize,
    pub total_duration_us: i64,
    pub beat_count: usize,
    pub used_onnx: bool,
    pub seed: u64,
}

/// Returns the 5 built-in localized auto-montage style presets and defaults.
pub fn list_presets() -> Vec<AutoMontagePresetInfo> {
    vec![
        AutoMontagePresetInfo {
            style: AutoMontageStyle::DynamicReels,
            id: AutoMontageStyle::DynamicReels.as_id().to_string(),
            title_ru: "Динамичный Reels".to_string(),
            title_en: "Dynamic Reels".to_string(),
            description_ru: "Быстрые склейки, спид-рампы и акцент на самых энергичных моментах."
                .to_string(),
            description_en: "Punchy cuts, speed ramps, and high-energy highlight pacing."
                .to_string(),
            default_config: AutoMontageConfig::for_style(AutoMontageStyle::DynamicReels, 0, 42),
        },
        AutoMontagePresetInfo {
            style: AutoMontageStyle::VlogTalking,
            id: AutoMontageStyle::VlogTalking.as_id().to_string(),
            title_ru: "Влог и речь".to_string(),
            title_en: "Vlog & Talking".to_string(),
            description_ru: "Приоритет речи, удаление пауз и плавные естественные склейки."
                .to_string(),
            description_en: "Speech-first pacing with silence trimming and clean transitions."
                .to_string(),
            default_config: AutoMontageConfig::for_style(AutoMontageStyle::VlogTalking, 0, 42),
        },
        AutoMontagePresetInfo {
            style: AutoMontageStyle::CinematicTravel,
            id: AutoMontageStyle::CinematicTravel.as_id().to_string(),
            title_ru: "Кино-путешествие".to_string(),
            title_en: "Cinematic Travel".to_string(),
            description_ru: "Плавные длинные планы, мягкие переходы и кинематографичный баланс."
                .to_string(),
            description_en: "Smooth wide shots, atmospheric dissolves, and gentle grading."
                .to_string(),
            default_config: AutoMontageConfig::for_style(AutoMontageStyle::CinematicTravel, 0, 42),
        },
        AutoMontagePresetInfo {
            style: AutoMontageStyle::BeatSync,
            id: AutoMontageStyle::BeatSync.as_id().to_string(),
            title_ru: "Под бит".to_string(),
            title_en: "Beat Sync".to_string(),
            description_ru: "Жёсткая синхронизация склеек и рывков скорости с ударами музыки."
                .to_string(),
            description_en: "Tight cut snapping and speed ramps locked directly to music beats."
                .to_string(),
            default_config: AutoMontageConfig::for_style(AutoMontageStyle::BeatSync, 0, 42),
        },
        AutoMontagePresetInfo {
            style: AutoMontageStyle::Custom,
            id: AutoMontageStyle::Custom.as_id().to_string(),
            title_ru: "Свой стиль".to_string(),
            title_en: "Custom".to_string(),
            description_ru: "Полный контроль над темпом, переходами, цветом и скоростью."
                .to_string(),
            description_en: "Full manual control over pacing, transitions, grading, and ramps."
                .to_string(),
            default_config: AutoMontageConfig::for_style(AutoMontageStyle::Custom, 0, 42),
        },
    ]
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), AutoMontageError> {
    if cancel.load(Ordering::Relaxed) {
        Err(AutoMontageError::Cancelled)
    } else {
        Ok(())
    }
}

fn beat_density_for_config(config: &AutoMontageConfig) -> BeatDensity {
    match config.style {
        AutoMontageStyle::BeatSync => BeatDensity::High,
        AutoMontageStyle::CinematicTravel | AutoMontageStyle::VlogTalking => BeatDensity::Low,
        AutoMontageStyle::DynamicReels => {
            if config.cut_pace >= 0.75 {
                BeatDensity::High
            } else {
                BeatDensity::Medium
            }
        }
        AutoMontageStyle::Custom => {
            if config.cut_pace >= 0.72 {
                BeatDensity::High
            } else if config.cut_pace <= 0.35 {
                BeatDensity::Low
            } else {
                BeatDensity::Medium
            }
        }
    }
}

fn build_synthetic_beat_grid(target_duration_us: i64, cut_pace: f32) -> Vec<i64> {
    let pace = cut_pace.clamp(0.0, 1.0);
    // Maps pace 0.0 -> 1.8 s grid, pace 1.0 -> 0.45 s grid.
    let step_us = (1_800_000.0 - f64::from(pace) * 1_350_000.0).round() as i64;
    let step_us = step_us.max(350_000);
    let mut beats = Vec::new();
    let mut t = step_us;
    while t <= target_duration_us {
        beats.push(t);
        t += step_us;
    }
    beats
}

fn snap_cut_to_beat(
    current_timeline_us: i64,
    desired_dur_us: i64,
    min_dur_us: i64,
    max_dur_us: i64,
    beat_markers_us: &[i64],
    snap_window_us: i64,
) -> i64 {
    if beat_markers_us.is_empty() {
        return desired_dur_us.clamp(min_dur_us, max_dur_us);
    }
    let desired_end = current_timeline_us + desired_dur_us;
    let lo = current_timeline_us + min_dur_us;
    let hi = current_timeline_us + max_dur_us;

    let mut best_end: Option<i64> = None;
    let mut best_dist = i64::MAX;

    for &beat in beat_markers_us {
        if beat < lo {
            continue;
        }
        if beat > hi {
            break;
        }
        let dist = (beat - desired_end).abs();
        if dist <= snap_window_us && dist < best_dist {
            best_dist = dist;
            best_end = Some(beat);
        }
    }

    if let Some(end_us) = best_end {
        (end_us - current_timeline_us).clamp(min_dur_us, max_dur_us)
    } else {
        desired_dur_us.clamp(min_dur_us, max_dur_us)
    }
}

fn pick_speed_curve(
    style: AutoMontageStyle,
    near_drop: bool,
    rng: &mut SplitMix64,
) -> SpeedConfig {
    if near_drop {
        return match style {
            AutoMontageStyle::BeatSync => SpeedConfig::from_preset(SpeedPreset::Bullet),
            AutoMontageStyle::DynamicReels => {
                if rng.choose_index(2) == 0 {
                    SpeedConfig::from_preset(SpeedPreset::Montage)
                } else {
                    SpeedConfig::from_preset(SpeedPreset::Hero)
                }
            }
            AutoMontageStyle::CinematicTravel => SpeedConfig::from_preset(SpeedPreset::Hero),
            _ => SpeedConfig::from_preset(SpeedPreset::FlashIn),
        };
    }

    let pool: &[SpeedPreset] = match style {
        AutoMontageStyle::DynamicReels => &[
            SpeedPreset::Montage,
            SpeedPreset::FlashIn,
            SpeedPreset::FlashOut,
        ],
        AutoMontageStyle::BeatSync => &[
            SpeedPreset::JumpCut,
            SpeedPreset::Bullet,
            SpeedPreset::FlashIn,
        ],
        AutoMontageStyle::CinematicTravel => &[SpeedPreset::Hero, SpeedPreset::FlashOut],
        AutoMontageStyle::VlogTalking | AutoMontageStyle::Custom => &[SpeedPreset::FlashIn],
    };
    SpeedConfig::from_preset(pool[rng.choose_index(pool.len())])
}

fn pick_transition_type(
    style: AutoMontageStyle,
    near_drop: bool,
    rng: &mut SplitMix64,
) -> TransitionType {
    if near_drop {
        let drop_pool: &[TransitionType] = match style {
            AutoMontageStyle::BeatSync => &[
                TransitionType::ZoomIn,
                TransitionType::Glitch,
                TransitionType::Shake,
                TransitionType::CrossZoom,
            ],
            AutoMontageStyle::DynamicReels => &[
                TransitionType::ZoomIn,
                TransitionType::CrossZoom,
                TransitionType::Slide,
                TransitionType::WhiteFade,
            ],
            AutoMontageStyle::CinematicTravel => &[
                TransitionType::Dissolve,
                TransitionType::BlackFade,
                TransitionType::Blur,
            ],
            _ => &[TransitionType::Dissolve, TransitionType::ZoomIn],
        };
        return drop_pool[rng.choose_index(drop_pool.len())];
    }

    let pool: &[TransitionType] = match style {
        AutoMontageStyle::DynamicReels => &[
            TransitionType::Slide,
            TransitionType::ZoomIn,
            TransitionType::ZoomOut,
            TransitionType::Wipe,
            TransitionType::Dissolve,
        ],
        AutoMontageStyle::VlogTalking => &[
            TransitionType::Dissolve,
            TransitionType::BlackFade,
            TransitionType::Slide,
        ],
        AutoMontageStyle::CinematicTravel => &[
            TransitionType::Dissolve,
            TransitionType::Blur,
            TransitionType::BlackFade,
            TransitionType::RadialWipe,
        ],
        AutoMontageStyle::BeatSync => &[
            TransitionType::ZoomIn,
            TransitionType::Shake,
            TransitionType::Glitch,
            TransitionType::Spin,
            TransitionType::CrossZoom,
        ],
        AutoMontageStyle::Custom => &[
            TransitionType::Dissolve,
            TransitionType::Slide,
            TransitionType::ZoomIn,
            TransitionType::Wipe,
            TransitionType::Blur,
        ],
    };
    pool[rng.choose_index(pool.len())]
}

fn build_auto_color_adjust(avg_luma: f32, style: AutoMontageStyle) -> ColorAdjust {
    let luma = if avg_luma.is_finite() {
        avg_luma.clamp(0.0, 1.0)
    } else {
        0.5
    };
    // Gentle exposure nudge toward balanced mid-gray (strictly bounded).
    let exposure = ((0.50 - luma) * 0.85).clamp(-0.35, 0.35);
    let shadows = if luma < 0.36 { 0.14 } else { 0.04 };
    let highlights = if luma > 0.68 { -0.14 } else { -0.03 };

    let (contrast, saturation, vibrance, temperature) = match style {
        AutoMontageStyle::DynamicReels => (0.10, 0.08, 0.14, 0.03),
        AutoMontageStyle::VlogTalking => (0.06, 0.04, 0.08, 0.02),
        AutoMontageStyle::CinematicTravel => (0.14, -0.02, 0.12, 0.07),
        AutoMontageStyle::BeatSync => (0.16, 0.10, 0.16, -0.02),
        AutoMontageStyle::Custom => (0.08, 0.05, 0.08, 0.0),
    };

    ColorAdjust {
        exposure,
        contrast,
        brightness: 0.0,
        saturation,
        vibrance,
        temperature,
        tint: 0.0,
        highlights,
        shadows,
        fade: 0.0,
        sharpen: 0.06,
        vignette: if matches!(style, AutoMontageStyle::CinematicTravel) {
            0.12
        } else {
            0.0
        },
        grain: 0.0,
    }
    .clamped()
}

fn is_near_energy_drop(time_us: i64, energy_drops_us: &[i64]) -> bool {
    energy_drops_us
        .iter()
        .any(|&drop| (drop - time_us).abs() <= DROP_PROXIMITY_US)
}

fn build_subtitle_clips(
    subtitles: &[SubtitleSegmentInput],
    total_duration_us: i64,
    style: AutoMontageStyle,
) -> Vec<Clip> {
    if total_duration_us <= 0 {
        return Vec::new();
    }

    let mut sorted: Vec<&SubtitleSegmentInput> = subtitles
        .iter()
        .filter(|s| !s.text.trim().is_empty() && s.end_us > s.start_us)
        .collect();
    sorted.sort_by_key(|s| (s.start_us, s.end_us));

    let font_size = match style {
        AutoMontageStyle::DynamicReels | AutoMontageStyle::BeatSync => 52.0,
        AutoMontageStyle::CinematicTravel => 42.0,
        AutoMontageStyle::VlogTalking | AutoMontageStyle::Custom => 46.0,
    };

    let mut clips = Vec::new();
    for seg in sorted {
        let start_us = seg.start_us.max(0);
        if start_us >= total_duration_us {
            break;
        }
        let end_us = seg.end_us.min(total_duration_us);
        let dur_us = end_us - start_us;
        if dur_us < HARD_MIN_CLIP_DURATION_US {
            continue;
        }
        let anim_dur = TimeUs::from_micros((dur_us / 5).clamp(40_000, 180_000));
        let text_style = TextStyleConfig {
            text: seg.text.trim().to_string(),
            font_path: None,
            font_size,
            color: [1.0, 1.0, 1.0, 1.0],
            gradient: None,
            stroke: None,
            shadow: None,
            background: Some(TextBackground {
                color: [0.05, 0.05, 0.08, 0.65],
                corner_radius: 10.0,
                padding_x: 16.0,
                padding_y: 8.0,
            }),
            letter_spacing: 0.0,
            line_height: 1.2,
            animation_in: TextAnimation {
                kind: TextAnimationType::Fade,
                duration_us: anim_dur,
            },
            animation_out: TextAnimation {
                kind: TextAnimationType::Fade,
                duration_us: anim_dur,
            },
            animation_loop: TextAnimation::default(),
        };
        let mut clip = Clip::new_text(text_style, TimeUs::from_micros(dur_us));
        clip.timeline_start_us = TimeUs::from_micros(start_us);
        clip.transform.position_y = 0.68;
        clips.push(clip);
    }
    clips
}

/// Runs the complete on-device AI auto-montage pipeline using [`OnnxScorer`] (with automatic
/// fallback to [`HeuristicScorer`](crate::scorer::HeuristicScorer) when weights are unavailable).
pub fn run_automontage(
    config: &AutoMontageConfig,
    sources: &[SourceMediaInput],
    music: Option<&MusicTrackInput>,
    subtitles: Option<&[SubtitleSegmentInput]>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(AutoMontageProgress),
) -> Result<AutoMontagePlan, AutoMontageError> {
    let scorer = OnnxScorer::new();
    run_automontage_with_scorer(config, sources, music, subtitles, &scorer, cancel, on_progress)
}

/// Runs the auto-montage pipeline using an injected [`SegmentScorer`] (for custom models or
/// `OnnxScorer::from_model_manager`).
pub fn run_automontage_with_scorer(
    config: &AutoMontageConfig,
    sources: &[SourceMediaInput],
    music: Option<&MusicTrackInput>,
    subtitles: Option<&[SubtitleSegmentInput]>,
    scorer: &dyn SegmentScorer,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(AutoMontageProgress),
) -> Result<AutoMontagePlan, AutoMontageError> {
    check_cancelled(cancel)?;
    config.validate()?;
    if sources.is_empty() {
        return Err(AutoMontageError::EmptyMedia);
    }

    // Stage 1: Analyze video frames & extract candidate segments.
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::AnalyzingVideo,
        0.05,
        "Analyzing video shots and quality",
    ));
    let mut candidates: Vec<CandidateSegment> = Vec::new();
    let total_sources = sources.len().max(1);
    for (idx, source) in sources.iter().enumerate() {
        check_cancelled(cancel)?;
        let extracted = extract_video_segments(source, idx, config.trim_silence);
        candidates.extend(extracted);
        let frac = 0.05 + 0.30 * ((idx + 1) as f32 / total_sources as f32);
        on_progress(AutoMontageProgress::new(
            AutoMontageStage::AnalyzingVideo,
            frac,
            format!("Analyzed source {}/{}", idx + 1, total_sources),
        ));
    }

    if candidates.is_empty() {
        return Err(AutoMontageError::EmptyMedia);
    }

    // Stage 2: Analyze background music beats & energy drops.
    check_cancelled(cancel)?;
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::AnalyzingAudio,
        0.40,
        "Analyzing rhythm and beat markers",
    ));
    let density = beat_density_for_config(config);
    let music_analysis: MusicAnalysis = music
        .map(|track| analyze_music(track, density))
        .unwrap_or_default();
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::AnalyzingAudio,
        0.55,
        "Audio analysis complete",
    ));

    // Stage 3: Score segments and filter out defective/rejected footage.
    check_cancelled(cancel)?;
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::ScoringSegments,
        0.60,
        "Scoring candidate segments",
    ));
    let scoring = scorer.score_all(&candidates, config);
    let usable: Vec<ScoredSegment> = scoring
        .segments
        .into_iter()
        .filter(|s| {
            !s.candidate.is_rejected
                && !(config.trim_silence && s.candidate.is_silent)
                && s.candidate.duration_us() >= HARD_MIN_CLIP_DURATION_US
        })
        .collect();

    if usable.is_empty() {
        return Err(AutoMontageError::EmptyMedia);
    }

    on_progress(AutoMontageProgress::new(
        AutoMontageStage::ScoringSegments,
        0.72,
        format!("Selected {} usable segments", usable.len()),
    ));

    // Stage 4: Assemble timeline deterministically using SplitMix64(config.seed).
    check_cancelled(cancel)?;
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::AssemblingTimeline,
        0.76,
        "Assembling beat-aligned timeline",
    ));

    let total_usable_us: i64 = usable.iter().map(|s| s.candidate.duration_us()).sum();
    let auto_target_us = if let Some(track) = music.filter(|t| t.duration_us > 0) {
        total_usable_us.min(track.duration_us).min(DEFAULT_AUTO_MAX_DURATION_US)
    } else {
        total_usable_us.min(DEFAULT_AUTO_MAX_DURATION_US)
    };
    let target_duration_us = if config.target_duration_us > 0 {
        config.target_duration_us.max(config.min_clip_duration_us)
    } else {
        auto_target_us.max(config.min_clip_duration_us)
    };

    let has_music_beats = !music_analysis.beat_markers_us.is_empty();
    let beat_markers_us = if has_music_beats {
        music_analysis.beat_markers_us.clone()
    } else {
        build_synthetic_beat_grid(target_duration_us, config.cut_pace)
    };
    let snap_window_us = if has_music_beats {
        BEAT_SNAP_WINDOW_US
    } else {
        280_000
    };

    let mut rng = SplitMix64::new(config.seed);

    // Deterministic ranked pool: blend quality score with seeded jitter so `seed` vs `seed + 1`
    // explore distinct high-quality variants while keeping identical seeds bit-exact.
    let mut ranked: Vec<(f32, &ScoredSegment)> = usable
        .iter()
        .map(|seg| {
            let jitter = rng.next_f32() * 0.35;
            (seg.score + jitter, seg)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));

    let pace_span = (config.max_clip_duration_us - config.min_clip_duration_us).max(0) as f64;
    let base_clip_dur_us = config.min_clip_duration_us
        + (pace_span * (1.0 - f64::from(config.cut_pace.clamp(0.0, 1.0)))).round() as i64;

    let mut main_clips: Vec<Clip> = Vec::new();
    let mut used_indices = vec![false; ranked.len()];
    let mut cursor_us = 0_i64;
    let mut prev_source_index: Option<usize> = None;
    let mut prev_clip_dur_us: Option<i64> = None;

    let max_clips = ((target_duration_us / HARD_MIN_CLIP_DURATION_US).max(1) as usize).min(200);
    while cursor_us < target_duration_us && main_clips.len() < max_clips {
        check_cancelled(cancel)?;
        let remaining_us = target_duration_us - cursor_us;
        if remaining_us < HARD_MIN_CLIP_DURATION_US {
            break;
        }

        // Choose highest-ranked unused candidate preferring a different source than the previous clip.
        let picked_pos = ranked
            .iter()
            .enumerate()
            .find(|&(i, (_, seg))| {
                !used_indices[i] && prev_source_index != Some(seg.candidate.source_index)
            })
            .map(|(i, _)| i)
            .or_else(|| used_indices.iter().position(|&used| !used));

        let Some(pos) = picked_pos else {
            break;
        };
        used_indices[pos] = true;
        let seg = &ranked[pos].1.candidate;
        let src_span_us = seg.duration_us();
        if src_span_us < HARD_MIN_CLIP_DURATION_US {
            continue;
        }

        let desired_jitter = 0.80 + f64::from(rng.next_f32()) * 0.40;
        let raw_desired = (base_clip_dur_us as f64 * desired_jitter).round() as i64;
        let clamped_desired = raw_desired
            .clamp(config.min_clip_duration_us, config.max_clip_duration_us)
            .min(remaining_us.max(config.min_clip_duration_us));

        let near_drop = is_near_energy_drop(cursor_us, &music_analysis.energy_drops_us);
        let speed_cfg = if config.auto_speed_ramp
            && src_span_us >= 600_000
            && (near_drop || rng.next_f32() < 0.35)
        {
            pick_speed_curve(config.style, near_drop, &mut rng)
        } else {
            SpeedConfig::default()
        };

        let inv_factor = speed_cfg.integrate_inverse_speed(1.0).max(0.125);
        let max_out_from_src = (src_span_us as f64 * inv_factor).floor() as i64;
        let eff_max_dur = config.max_clip_duration_us.min(max_out_from_src.max(HARD_MIN_CLIP_DURATION_US));
        let eff_min_dur = config.min_clip_duration_us.min(eff_max_dur);

        let snapped_out_us = snap_cut_to_beat(
            cursor_us,
            clamped_desired.min(eff_max_dur),
            eff_min_dur,
            eff_max_dur,
            &beat_markers_us,
            snap_window_us,
        )
        .min(remaining_us.max(HARD_MIN_CLIP_DURATION_US));

        let desired_src_us = ((snapped_out_us as f64 / inv_factor).round() as i64)
            .clamp(HARD_MIN_CLIP_DURATION_US, src_span_us);

        let src_in_max_offset = src_span_us.saturating_sub(desired_src_us);
        let src_offset = if src_in_max_offset > 0 {
            (f64::from(rng.next_f32()) * src_in_max_offset as f64).round() as i64
        } else {
            0
        };
        let source_in_us = seg.source_in_us + src_offset;
        let source_out_us = (source_in_us + desired_src_us).min(seg.source_out_us);
        if source_out_us - source_in_us < HARD_MIN_CLIP_DURATION_US {
            continue;
        }

        let mut clip = Clip::new_video(seg.media_id, TimeUs::from_micros(source_out_us - source_in_us));
        clip.timeline_start_us = TimeUs::from_micros(cursor_us);
        clip.source_in_us = TimeUs::from_micros(source_in_us);
        clip.source_out_us = TimeUs::from_micros(source_out_us);
        clip.speed = speed_cfg;

        if config.auto_color_balance {
            clip.color_grade.adjust = build_auto_color_adjust(seg.avg_luma, config.style);
        }

        let clip_dur_us = clip.timeline_duration_us().as_micros();
        if clip_dur_us <= 0 {
            continue;
        }

        if let Some(prev_dur) = prev_clip_dur_us {
            let should_transition =
                config.transition_frequency > 0.0 && rng.next_f32() <= config.transition_frequency;
            if should_transition
                && clip_dur_us >= MIN_CLIP_FOR_TRANSITION_US
                && prev_dur >= MIN_CLIP_FOR_TRANSITION_US
            {
                let tr_type = pick_transition_type(config.style, near_drop, &mut rng);
                let base_tr_us = match config.style {
                    AutoMontageStyle::BeatSync => 220_000_i64,
                    AutoMontageStyle::DynamicReels => 280_000_i64,
                    AutoMontageStyle::CinematicTravel => 520_000_i64,
                    AutoMontageStyle::VlogTalking => 320_000_i64,
                    AutoMontageStyle::Custom => 360_000_i64,
                };
                let max_allowed = (clip_dur_us / 2).min(prev_dur / 2);
                let clamped_tr = base_tr_us.min(max_allowed);
                if clamped_tr >= MIN_TRANSITION_DURATION_US {
                    clip.transition_in = Some(TransitionConfig::new(
                        tr_type,
                        TimeUs::from_micros(clamped_tr),
                    ));
                }
            }
        }

        cursor_us += clip_dur_us;
        prev_source_index = Some(seg.source_index);
        prev_clip_dur_us = Some(clip_dur_us);
        main_clips.push(clip);
    }

    if main_clips.is_empty() {
        return Err(AutoMontageError::EmptyMedia);
    }

    // Enforce exact magnetic contiguity invariant.
    let mut reflow_cursor = 0_i64;
    for clip in &mut main_clips {
        clip.timeline_start_us = TimeUs::from_micros(reflow_cursor);
        reflow_cursor += clip.timeline_duration_us().as_micros();
    }
    let total_duration_us = reflow_cursor;

    // Optional background music clip aligned to the generated montage length.
    let mut audio_clips = Vec::new();
    if let Some(track) = music {
        let dur_us = track.duration_us.min(total_duration_us);
        if dur_us >= HARD_MIN_CLIP_DURATION_US {
            let mut music_clip = Clip::new_audio(track.media_id, TimeUs::from_micros(dur_us));
            music_clip.timeline_start_us = TimeUs::ZERO;
            music_clip.audio.volume = 0.85;
            music_clip.audio.fade_in_us = TimeUs::from_micros((dur_us / 10).min(300_000));
            music_clip.audio.fade_out_us = TimeUs::from_micros((dur_us / 6).min(1_200_000));
            music_clip.audio.beat_markers = beat_markers_us
                .iter()
                .copied()
                .filter(|&t| (0..=dur_us).contains(&t))
                .map(TimeUs::from_micros)
                .collect();
            audio_clips.push(music_clip);
        }
    }

    // Optional timed subtitle text clips.
    let text_clips = if config.auto_subtitles {
        subtitles
            .map(|segs| build_subtitle_clips(segs, total_duration_us, config.style))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    check_cancelled(cancel)?;
    on_progress(AutoMontageProgress::new(
        AutoMontageStage::Complete,
        1.0,
        "Auto-montage ready",
    ));

    let clipped_beats: Vec<i64> = beat_markers_us
        .into_iter()
        .filter(|&t| (0..=total_duration_us).contains(&t))
        .collect();

    Ok(AutoMontagePlan {
        main_clips,
        audio_clips,
        text_clips,
        beat_markers_us: clipped_beats,
        used_onnx: scoring.used_onnx,
        seed: config.seed,
        total_duration_us,
    })
}

/// Applies an [`AutoMontagePlan`] to `project` as a single undoable command via [`CommandStack`].
pub fn apply_plan_to_project(
    project: &mut Project,
    stack: &mut CommandStack,
    plan: &AutoMontagePlan,
) -> Result<AutoMontageSummary, AutoMontageError> {
    let summary = AutoMontageSummary {
        clip_count: plan.main_clips.len(),
        audio_clip_count: plan.audio_clips.len(),
        subtitle_count: plan.text_clips.len(),
        total_duration_us: plan.total_duration_us,
        beat_count: plan.beat_markers_us.len(),
        used_onnx: plan.used_onnx,
        seed: plan.seed,
    };

    stack.execute(
        project,
        TimelineCommand::ApplyAutoMontage {
            main_clips: plan.main_clips.clone(),
            audio_clips: plan.audio_clips.clone(),
            text_clips: plan.text_clips.clone(),
        },
    )?;

    Ok(summary)
}
