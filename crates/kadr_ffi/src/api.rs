//! Clean, serializable Dart / `flutter_rust_bridge`-ready API surface over [`EditorSession`].
//!
//! When the optional `frb` feature is disabled, every function remains callable as a normal
//! Rust API so `cargo test --workspace` runs cleanly without `flutter_rust_bridge_codegen`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine_audio::{
    BeatDensity, BeatMarker, CountdownState, MipLevel, SfxCatalogEntry, SfxPresetId, WaveformPeak,
};
use engine_automontage::{
    AutoMontageConfig, AutoMontagePresetInfo, AutoMontageProgress, AutoMontageSummary,
    MusicTrackInput, SourceMediaInput, SubtitleSegmentInput,
};
use engine_media::{
    AssetsManifest, BatchFontImportReport, ExportProgress, ExportSettings, FontEntry,
    MemoryPressure, ModelEntry, ModelStatus, ProxyStatus, ResolveMode, StickerEntry, SubtitleCue,
    TitleTemplate,
};
use engine_ml::{
    CutoutMaskFrame, CutoutProgress, DownloadProgress, MlModelSpec, ModelStorageUsage,
    SubtitleSegment, TranscribeOptions, TranscribeProgress,
};
use engine_render::{Histogram256, LutPresetInfo};
use engine_timeline::{
    AspectRatio, AudioTrackKind, BlendMode, CanvasBackground, CanvasConfig, ChromaKeyConfig,
    ClipId, ColorAdjust, ColorGrade, CutoutConfig, Easing, FxConfig, HslConfig, KeyframeProperty,
    KeyframeValue, MaskConfig, MediaId, OverlayTrackKind, ProjectTemplate, RationalFps, RgbCurves,
    SaveReport, SerializationFormat, SpeedConfig, SpeedPreset, StoragePreferences,
    TemplateSlotBinding, TextStyleConfig, TrackId, Transform, TransitionConfig, TransitionType,
    TrimEdge, VoiceChangerPreset,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::error::FfiError;
use crate::session::{
    EditorSession, MediaStatusEntry, MemoryTrimReport, PreviewFrameOutput, ProjectSummary,
    RecoveryLoadSummary, SessionConfig, UndoRedoState,
};

/// Handle wrapper suitable for FFI / Dart `flutter_rust_bridge` opaque objects.
#[derive(Clone)]
pub struct SessionHandle {
    inner: Arc<EditorSession>,
    last_error: Arc<RwLock<Option<String>>>,
}

impl SessionHandle {
    pub fn create(config: SessionConfig) -> Result<Self, String> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| EditorSession::new(config)))
        {
            Ok(Ok(session)) => Ok(Self {
                inner: Arc::new(session),
                last_error: Arc::new(RwLock::new(None)),
            }),
            Ok(Err(e)) => Err(err_msg(e)),
            Err(payload) => {
                let msg = format!("FFI panic in session_create: {}", panic_payload_message(payload));
                tracing::error!("[FFI] {msg}");
                Err(msg)
            }
        }
    }

    pub fn create_default() -> Result<Self, String> {
        Self::create(SessionConfig::default())
    }

    pub fn session(&self) -> &EditorSession {
        &self.inner
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.read().clone()
    }

    /// Executes an FFI operation behind `catch_unwind` so no Rust panic can unwind across FFI.
    pub fn run_guarded<T, F>(&self, op: &str, f: F) -> Result<T, String>
    where
        F: FnOnce() -> Result<T, FfiError>,
    {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(res) => self.map(res),
            Err(payload) => {
                let msg = format!("FFI panic in {op}: {}", panic_payload_message(payload));
                tracing::error!("[FFI] {msg}");
                *self.last_error.write() = Some(msg.clone());
                Err(msg)
            }
        }
    }

    fn map<T>(&self, res: Result<T, FfiError>) -> Result<T, String> {
        match res {
            Ok(v) => Ok(v),
            Err(e) => {
                let msg = e.to_string();
                *self.last_error.write() = Some(msg.clone());
                Err(msg)
            }
        }
    }
}

/// Serializable DTO for project creation requests from Dart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    pub aspect_ratio: AspectRatio,
    pub fps_num: u32,
    pub fps_den: u32,
}

/// Serializable DTO for export size estimates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExportEstimate {
    pub estimated_mb: f64,
    pub duration_us: i64,
}

/// Serializable model status descriptor for Dart UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfoDto {
    pub entry: ModelEntry,
    pub status: ModelStatus,
}

// ---------------------------------------------------------------------------
// Project Lifecycle
// ---------------------------------------------------------------------------

pub fn project_create(
    handle: &SessionHandle,
    req: CreateProjectRequest,
) -> Result<ProjectSummary, String> {
    handle.run_guarded("project_create", || {
        let fps = RationalFps::new(req.fps_num, req.fps_den)?;
        handle.inner.create_project(req.name, req.aspect_ratio, fps)
    })
}

pub fn project_summary(handle: &SessionHandle) -> ProjectSummary {
    handle.inner.project_summary()
}

pub fn project_save(
    handle: &SessionHandle,
    path: String,
    format: SerializationFormat,
) -> Result<(), String> {
    handle.run_guarded("project_save", || {
        handle.inner.save_project(Path::new(&path), format)
    })
}

pub fn project_load(
    handle: &SessionHandle,
    path: String,
    format: SerializationFormat,
) -> Result<ProjectSummary, String> {
    handle.run_guarded("project_load", || {
        handle.inner.load_project(Path::new(&path), format)
    })
}

pub fn project_recover(
    handle: &SessionHandle,
    path: String,
    format: SerializationFormat,
) -> Result<bool, String> {
    handle.run_guarded("project_recover", || {
        Ok(handle
            .inner
            .recover_project(Path::new(&path), format)?
            .is_some())
    })
}

pub fn project_has_recovery(handle: &SessionHandle, path: String) -> bool {
    handle.inner.has_recovery(Path::new(&path))
}

pub fn project_export_template(
    handle: &SessionHandle,
    name: String,
    description: String,
) -> ProjectTemplate {
    handle.inner.export_project_template(name, description)
}

pub fn project_instantiate_template(
    handle: &SessionHandle,
    template: ProjectTemplate,
    bindings: Vec<TemplateSlotBinding>,
) -> Result<ProjectSummary, String> {
    handle.run_guarded("project_instantiate_template", || handle.inner.load_from_template(&template, &bindings))
}

// ---------------------------------------------------------------------------
// Storage Preferences, Two-Tier Backup Save/Recovery & Media Status
// ---------------------------------------------------------------------------

pub fn storage_get_preferences(handle: &SessionHandle) -> StoragePreferences {
    handle.inner.storage_get_preferences()
}

pub fn storage_set_preferences(
    handle: &SessionHandle,
    prefs: StoragePreferences,
) -> Result<String, String> {
    let saved = handle.run_guarded("storage_set_preferences", || handle.inner.storage_set_preferences(prefs))?;
    Ok(saved.to_string_lossy().to_string())
}

pub fn project_save_with_backup(
    handle: &SessionHandle,
    project_dir: String,
    format: SerializationFormat,
    cover_bytes: Option<Vec<u8>>,
) -> Result<SaveReport, String> {
    handle.run_guarded("project_save_with_backup", || {
        handle.inner.project_save_with_backup(
            Path::new(&project_dir),
            format,
            cover_bytes.as_deref(),
        )
    })
}

pub fn project_load_with_recovery(
    handle: &SessionHandle,
    project_dir: String,
    format: SerializationFormat,
) -> Result<RecoveryLoadSummary, String> {
    handle.run_guarded("project_load_with_recovery", || {
        handle
            .inner
            .project_load_with_recovery(Path::new(&project_dir), format)
    })
}

pub fn project_check_media_status(
    handle: &SessionHandle,
    project_dir: String,
    refs: Vec<(Option<MediaId>, String)>,
) -> Vec<MediaStatusEntry> {
    handle
        .inner
        .project_check_media_status(Path::new(&project_dir), &refs)
}

pub fn preview_configure_surface(handle: &SessionHandle, width: u32, height: u32) -> bool {
    handle.inner.preview_configure_surface(width, height)
}

pub fn preview_set_lifecycle(
    handle: &SessionHandle,
    background: bool,
    width: u32,
    height: u32,
) -> bool {
    handle
        .inner
        .preview_set_lifecycle(background, width, height)
}

#[allow(clippy::too_many_arguments)]
pub fn preview_render_or_hold_last(
    handle: &SessionHandle,
    clip_id: ClipId,
    source_rgba8: Option<Vec<u8>>,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    bypass_color_grade: bool,
    frame_index: u32,
) -> Result<Option<PreviewFrameOutput>, String> {
    handle.run_guarded("preview_render_or_hold_last", || {
        handle.inner.preview_render_or_hold_last(
            clip_id,
            source_rgba8.as_deref(),
            src_w,
            src_h,
            dst_w,
            dst_h,
            bypass_color_grade,
            frame_index,
        )
    })
}

// ---------------------------------------------------------------------------
// Timeline Ops
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn timeline_add_main_clip(
    handle: &SessionHandle,
    media_id: MediaId,
    duration_us: i64,
    source_path: Option<String>,
    width: u32,
    height: u32,
    now_ms: u64,
) -> Result<ClipId, String> {
    let path_ref = source_path.as_deref().map(Path::new);
    handle.run_guarded("timeline_add_main_clip", || 
        handle
            .inner
            .add_main_video_clip(media_id, duration_us, path_ref, width, height, now_ms),
    )
}

pub fn timeline_add_overlay_track(
    handle: &SessionHandle,
    name: String,
    kind: OverlayTrackKind,
    z_index: i32,
) -> TrackId {
    handle.inner.ensure_overlay_track(name, kind, z_index)
}

pub fn timeline_add_audio_track(
    handle: &SessionHandle,
    name: String,
    kind: AudioTrackKind,
) -> TrackId {
    handle.inner.ensure_audio_track(name, kind)
}

pub fn timeline_split_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    at_timeline_us: i64,
    now_ms: u64,
) -> Result<ClipId, String> {
    handle.run_guarded("timeline_split_clip", || handle.inner.split_clip(clip_id, at_timeline_us, now_ms))
}

pub fn timeline_trim_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    edge: TrimEdge,
    new_timeline_edge_us: i64,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_trim_clip", || 
        handle
            .inner
            .trim_clip(clip_id, edge, new_timeline_edge_us, now_ms),
    )
}

pub fn timeline_slip_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    source_delta_us: i64,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_slip_clip", || handle.inner.slip_clip(clip_id, source_delta_us, now_ms))
}

pub fn timeline_delete_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_delete_clip", || handle.inner.delete_clip(clip_id, now_ms))
}

pub fn timeline_extract_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    target_overlay_track_id: TrackId,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_extract_clip", || 
        handle
            .inner
            .extract_clip_to_overlay(clip_id, target_overlay_track_id, now_ms),
    )
}

pub fn timeline_duplicate_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    now_ms: u64,
) -> Result<ClipId, String> {
    handle.run_guarded("timeline_duplicate_clip", || handle.inner.duplicate_clip(clip_id, now_ms))
}

pub fn timeline_replace_clip(
    handle: &SessionHandle,
    clip_id: ClipId,
    new_media_ref: MediaId,
    new_media_duration_us: Option<i64>,
    new_source_in_us: Option<i64>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_replace_clip", || handle.inner.replace_clip(
        clip_id,
        new_media_ref,
        new_media_duration_us,
        new_source_in_us,
        now_ms,
    ))
}

pub fn timeline_freeze_frame(
    handle: &SessionHandle,
    clip_id: ClipId,
    at_timeline_us: i64,
    now_ms: u64,
) -> Result<(ClipId, ClipId), String> {
    handle.run_guarded("timeline_freeze_frame", || handle.inner.freeze_frame(clip_id, at_timeline_us, now_ms))
}

pub fn timeline_toggle_reverse(
    handle: &SessionHandle,
    clip_id: ClipId,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_toggle_reverse", || handle.inner.toggle_reverse(clip_id, now_ms))
}

pub fn timeline_set_transform(
    handle: &SessionHandle,
    clip_id: ClipId,
    transform: Transform,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_set_transform", || handle.inner.set_transform(clip_id, transform, now_ms))
}

pub fn timeline_undo(handle: &SessionHandle, now_ms: u64) -> Result<bool, String> {
    handle.run_guarded("timeline_undo", || handle.inner.undo(now_ms))
}

pub fn timeline_redo(handle: &SessionHandle, now_ms: u64) -> Result<bool, String> {
    handle.run_guarded("timeline_redo", || handle.inner.redo(now_ms))
}

pub fn timeline_undo_redo_state(handle: &SessionHandle) -> UndoRedoState {
    handle.inner.undo_redo_state()
}

pub fn timeline_set_speed_regular(
    handle: &SessionHandle,
    clip_id: ClipId,
    rate: f64,
    keep_pitch: bool,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_set_speed_regular", || 
        handle
            .inner
            .set_speed_regular(clip_id, rate, keep_pitch, now_ms),
    )
}

pub fn timeline_set_speed_curve(
    handle: &SessionHandle,
    clip_id: ClipId,
    speed: SpeedConfig,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_set_speed_curve", || handle.inner.set_speed_curve(clip_id, speed, now_ms))
}

pub fn timeline_set_speed_preset(
    handle: &SessionHandle,
    clip_id: ClipId,
    preset: SpeedPreset,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_set_speed_preset", || handle.inner.set_speed_preset(clip_id, preset, now_ms))
}

#[allow(clippy::too_many_arguments)]
pub fn timeline_toggle_keyframe(
    handle: &SessionHandle,
    clip_id: ClipId,
    property: KeyframeProperty,
    local_us: i64,
    value: KeyframeValue,
    easing: Easing,
    tolerance_us: i64,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_toggle_keyframe", || handle.inner.toggle_keyframe(
        clip_id,
        property,
        local_us,
        value,
        easing,
        tolerance_us,
        now_ms,
    ))
}

pub fn timeline_set_keyframe(
    handle: &SessionHandle,
    clip_id: ClipId,
    property: KeyframeProperty,
    local_us: i64,
    value: KeyframeValue,
    easing: Easing,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_set_keyframe", || 
        handle
            .inner
            .set_keyframe(clip_id, property, local_us, value, easing, now_ms),
    )
}

pub fn canvas_set_aspect(
    handle: &SessionHandle,
    aspect_ratio: AspectRatio,
    fps: Option<RationalFps>,
    now_ms: u64,
) -> Result<CanvasConfig, String> {
    handle.run_guarded("canvas_set_aspect", || handle.inner.set_canvas_aspect(aspect_ratio, fps, now_ms))
}

pub fn canvas_set_background(handle: &SessionHandle, background: CanvasBackground, now_ms: u64) {
    handle.inner.set_canvas_background(background, now_ms);
}

pub fn media_resolve_path(
    handle: &SessionHandle,
    media_id: MediaId,
    mode: ResolveMode,
) -> Option<String> {
    handle
        .inner
        .resolve_media_path(media_id, mode)
        .map(|p| p.to_string_lossy().to_string())
}

pub fn media_proxy_status(handle: &SessionHandle, media_id: MediaId) -> Option<ProxyStatus> {
    handle.inner.proxy_status(media_id)
}

// ---------------------------------------------------------------------------
// Color, LUT, Masks, Chroma Key, Blend Modes, FX, Transitions
// ---------------------------------------------------------------------------

pub fn color_set_adjust(
    handle: &SessionHandle,
    clip_id: ClipId,
    adjust: ColorAdjust,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("color_set_adjust", || handle.inner.set_color_adjust(clip_id, adjust, now_ms))
}

pub fn color_set_rgb_curves(
    handle: &SessionHandle,
    clip_id: ClipId,
    curves: RgbCurves,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("color_set_rgb_curves", || handle.inner.set_rgb_curves(clip_id, curves, now_ms))
}

pub fn color_set_hsl(
    handle: &SessionHandle,
    clip_id: ClipId,
    hsl: HslConfig,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("color_set_hsl", || handle.inner.set_hsl(clip_id, hsl, now_ms))
}

pub fn color_apply_to_all_main(
    handle: &SessionHandle,
    color_grade: ColorGrade,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("color_apply_to_all_main", || handle.inner.apply_color_to_all_main(color_grade, now_ms))
}

pub fn color_list_builtin_luts(handle: &SessionHandle) -> Vec<LutPresetInfo> {
    handle.inner.list_builtin_luts()
}

pub fn color_apply_builtin_lut(
    handle: &SessionHandle,
    clip_id: ClipId,
    preset_id: String,
    intensity: f32,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("color_apply_builtin_lut", || 
        handle
            .inner
            .apply_builtin_lut(clip_id, &preset_id, intensity, now_ms),
    )
}

pub fn color_load_cube_lut(
    handle: &SessionHandle,
    clip_id: ClipId,
    cube_path: String,
    intensity: f32,
    now_ms: u64,
) -> Result<String, String> {
    handle.run_guarded("color_load_cube_lut", || 
        handle
            .inner
            .load_cube_lut(clip_id, Path::new(&cube_path), intensity, now_ms),
    )
}

pub fn color_last_histogram(handle: &SessionHandle) -> Histogram256 {
    handle.inner.last_histogram()
}

pub fn clip_set_mask(
    handle: &SessionHandle,
    clip_id: ClipId,
    mask: Option<MaskConfig>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_mask", || handle.inner.set_mask(clip_id, mask, now_ms))
}

pub fn clip_set_cutout(
    handle: &SessionHandle,
    clip_id: ClipId,
    cutout: CutoutConfig,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_cutout", || handle.inner.set_cutout(clip_id, cutout, now_ms))
}

pub fn clip_set_chroma_key(
    handle: &SessionHandle,
    clip_id: ClipId,
    chroma_key: Option<ChromaKeyConfig>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_chroma_key", || handle.inner.set_chroma_key(clip_id, chroma_key, now_ms))
}

pub fn clip_set_blend_mode(
    handle: &SessionHandle,
    clip_id: ClipId,
    blend_mode: BlendMode,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_blend_mode", || handle.inner.set_blend_mode(clip_id, blend_mode, now_ms))
}

pub fn clip_set_fx(
    handle: &SessionHandle,
    clip_id: ClipId,
    fx: Vec<FxConfig>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_fx", || handle.inner.set_fx(clip_id, fx, now_ms))
}

pub fn clip_set_transition_in(
    handle: &SessionHandle,
    clip_id: ClipId,
    transition: Option<TransitionConfig>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("clip_set_transition_in", || handle.inner.set_transition_in(clip_id, transition, now_ms))
}

pub fn timeline_apply_transition_to_all(
    handle: &SessionHandle,
    transition: Option<TransitionConfig>,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("timeline_apply_transition_to_all", || handle.inner.apply_transition_to_all(transition, now_ms))
}

// ---------------------------------------------------------------------------
// Audio Ops
// ---------------------------------------------------------------------------

pub fn audio_set_volume(
    handle: &SessionHandle,
    clip_id: ClipId,
    volume: f32,
    now_ms: u64,
) -> Result<f32, String> {
    handle.run_guarded("audio_set_volume", || handle.inner.set_audio_volume(clip_id, volume, now_ms))
}

pub fn audio_set_fade(
    handle: &SessionHandle,
    clip_id: ClipId,
    fade_in_us: i64,
    fade_out_us: i64,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("audio_set_fade", || 
        handle
            .inner
            .set_audio_fade(clip_id, fade_in_us, fade_out_us, now_ms),
    )
}

pub fn audio_extract_from_video(
    handle: &SessionHandle,
    clip_id: ClipId,
    target_audio_track_id: TrackId,
    now_ms: u64,
) -> Result<ClipId, String> {
    handle.run_guarded("audio_extract_from_video", || 
        handle
            .inner
            .extract_audio_from_video(clip_id, target_audio_track_id, now_ms),
    )
}

pub fn audio_add_manual_beat(
    handle: &SessionHandle,
    clip_id: ClipId,
    time_us: i64,
    strength: f32,
    now_ms: u64,
) -> Result<Vec<BeatMarker>, String> {
    handle.run_guarded("audio_add_manual_beat", || 
        handle
            .inner
            .add_manual_beat(clip_id, time_us, strength, now_ms),
    )
}

pub fn audio_detect_auto_beats(
    handle: &SessionHandle,
    clip_id: ClipId,
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
    density: BeatDensity,
    now_ms: u64,
) -> Result<Vec<BeatMarker>, String> {
    handle.run_guarded("audio_detect_auto_beats", || 
        handle
            .inner
            .detect_auto_beats(clip_id, &samples, channels, sample_rate, density, now_ms),
    )
}

pub fn audio_snap_to_beats(
    handle: &SessionHandle,
    clip_id: ClipId,
    time_us: i64,
    threshold_us: i64,
) -> Option<i64> {
    handle
        .inner
        .snap_time_to_beats(clip_id, time_us, threshold_us)
}

pub fn audio_set_denoise(
    handle: &SessionHandle,
    clip_id: ClipId,
    intensity: f32,
    now_ms: u64,
) -> Result<f32, String> {
    handle.run_guarded("audio_set_denoise", || handle.inner.set_audio_denoise(clip_id, intensity, now_ms))
}

pub fn audio_process_denoise(
    handle: &SessionHandle,
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
    intensity: f32,
) -> Result<Vec<f32>, String> {
    handle.run_guarded("audio_process_denoise", || 
        handle
            .inner
            .process_denoise(&samples, channels, sample_rate, intensity),
    )
}

pub fn audio_set_voice_changer(
    handle: &SessionHandle,
    clip_id: ClipId,
    preset: VoiceChangerPreset,
    now_ms: u64,
) -> Result<(), String> {
    handle.run_guarded("audio_set_voice_changer", || handle.inner.set_voice_changer(clip_id, preset, now_ms))
}

pub fn audio_process_voice_changer(
    handle: &SessionHandle,
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
    preset: VoiceChangerPreset,
) -> Result<Vec<f32>, String> {
    handle.run_guarded("audio_process_voice_changer", || 
        handle
            .inner
            .process_voice_changer(&samples, channels, sample_rate, preset),
    )
}

pub fn audio_voiceover_begin(handle: &SessionHandle) -> CountdownState {
    handle.inner.voiceover_begin_countdown()
}

pub fn audio_voiceover_tick(handle: &SessionHandle, delta_us: i64) -> CountdownState {
    handle.inner.voiceover_tick(delta_us)
}

pub fn audio_voiceover_push(handle: &SessionHandle, pcm: Vec<f32>) -> Result<(), String> {
    handle.run_guarded("audio_voiceover_push", || handle.inner.voiceover_push_samples(&pcm))
}

pub fn audio_voiceover_finish(handle: &SessionHandle, output_path: String) -> Result<i64, String> {
    handle.run_guarded("audio_voiceover_finish", || handle.inner.voiceover_finish_to_wav(Path::new(&output_path)))
}

pub fn audio_build_waveform(
    handle: &SessionHandle,
    media_id: MediaId,
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
) -> Result<usize, String> {
    handle.run_guarded("audio_build_waveform", || 
        handle
            .inner
            .build_waveform_mipmap(media_id, &samples, channels, sample_rate),
    )
}

pub fn audio_query_waveform(
    handle: &SessionHandle,
    media_id: MediaId,
    level: MipLevel,
    start_us: i64,
    end_us: i64,
    volume: f32,
) -> Vec<WaveformPeak> {
    handle
        .inner
        .query_waveform_peaks(media_id, level, start_us, end_us, volume)
}

// ---------------------------------------------------------------------------
// Text, Subtitles (.srt) & Model Manager
// ---------------------------------------------------------------------------

pub fn text_add_clip(
    handle: &SessionHandle,
    track_id: TrackId,
    style: TextStyleConfig,
    timeline_start_us: i64,
    duration_us: i64,
    now_ms: u64,
) -> Result<ClipId, String> {
    handle.run_guarded("text_add_clip", || 
        handle
            .inner
            .add_text_clip(track_id, style, timeline_start_us, duration_us, now_ms),
    )
}

pub fn subtitles_import_srt_str(
    handle: &SessionHandle,
    srt_text: String,
) -> Result<Vec<SubtitleCue>, String> {
    handle.run_guarded("subtitles_import_srt_str", || handle.inner.import_srt_str(&srt_text))
}

pub fn subtitles_import_srt_file(
    handle: &SessionHandle,
    path: String,
) -> Result<Vec<SubtitleCue>, String> {
    handle.run_guarded("subtitles_import_srt_file", || handle.inner.import_srt_file(Path::new(&path)))
}

pub fn subtitles_export_srt_str(handle: &SessionHandle, cues: Vec<SubtitleCue>) -> String {
    handle.inner.export_srt_str(&cues)
}

pub fn subtitles_export_srt_file(
    handle: &SessionHandle,
    path: String,
    cues: Vec<SubtitleCue>,
) -> Result<(), String> {
    handle.run_guarded("subtitles_export_srt_file", || handle.inner.export_srt_file(Path::new(&path), &cues))
}

pub fn models_list(handle: &SessionHandle) -> Vec<ModelInfoDto> {
    handle
        .inner
        .list_models()
        .into_iter()
        .map(|(entry, status)| ModelInfoDto { entry, status })
        .collect()
}

pub fn models_status(handle: &SessionHandle, model_id: String) -> Result<ModelStatus, String> {
    handle.run_guarded("models_status", || handle.inner.model_status(&model_id))
}

pub fn models_verify(
    handle: &SessionHandle,
    path: String,
    expected_sha256: String,
) -> Result<String, String> {
    handle.run_guarded("models_verify", || handle.inner.verify_model(Path::new(&path), &expected_sha256))
}

pub fn models_import_offline(
    handle: &SessionHandle,
    src_path: String,
    model_id: String,
) -> Result<String, String> {
    let dest = handle.run_guarded("models_import_offline", || 
        handle
            .inner
            .import_offline_model(Path::new(&src_path), &model_id),
    )?;
    Ok(dest.to_string_lossy().to_string())
}

// ---------------------------------------------------------------------------
// Preview, Export & Memory Pressure
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn preview_render_frame(
    handle: &SessionHandle,
    clip_id: ClipId,
    source_rgba8: Vec<u8>,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    bypass_color_grade: bool,
    frame_index: u32,
) -> Result<PreviewFrameOutput, String> {
    handle.run_guarded("preview_render_frame", || handle.inner.render_preview_frame(
        clip_id,
        &source_rgba8,
        src_w,
        src_h,
        dst_w,
        dst_h,
        bypass_color_grade,
        frame_index,
    ))
}

pub fn preview_composite_blend(
    handle: &SessionHandle,
    base_rgba8: Vec<u8>,
    top_rgba8: Vec<u8>,
    width: u32,
    height: u32,
    blend_mode: BlendMode,
    opacity: f32,
) -> Result<PreviewFrameOutput, String> {
    handle.run_guarded("preview_composite_blend", || handle.inner.composite_blend_preview(
        &base_rgba8,
        &top_rgba8,
        width,
        height,
        blend_mode,
        opacity,
    ))
}

pub fn preview_render_transition(
    handle: &SessionHandle,
    a_rgba8: Vec<u8>,
    b_rgba8: Vec<u8>,
    width: u32,
    height: u32,
    transition: TransitionType,
    progress: f32,
) -> Result<PreviewFrameOutput, String> {
    handle.run_guarded("preview_render_transition", || handle.inner.render_transition_preview(
        &a_rgba8,
        &b_rgba8,
        width,
        height,
        transition,
        progress,
    ))
}

pub fn export_estimate_size(handle: &SessionHandle, settings: ExportSettings) -> ExportEstimate {
    let duration_us = handle.inner.project_summary().duration_us;
    ExportEstimate {
        estimated_mb: handle.inner.estimate_export_size_mb(&settings),
        duration_us,
    }
}

pub fn export_progress(handle: &SessionHandle) -> ExportProgress {
    handle.inner.export_progress()
}

pub fn export_cancel(handle: &SessionHandle) {
    handle.inner.cancel_export();
}

pub fn on_trim_memory(handle: &SessionHandle, level: MemoryPressure) -> MemoryTrimReport {
    handle.inner.on_trim_memory(level)
}

// ---------------------------------------------------------------------------
// Procedural SFX, Content Library & Batch Font Importer
// ---------------------------------------------------------------------------

pub fn sfx_list_catalog(handle: &SessionHandle) -> Vec<SfxCatalogEntry> {
    handle.inner.list_sfx_catalog()
}

pub fn sfx_synthesize_pcm(handle: &SessionHandle, preset: SfxPresetId, sample_rate: u32) -> Vec<f32> {
    handle.inner.generate_sfx_pcm(preset, sample_rate)
}

pub fn sfx_synthesize_wav(
    handle: &SessionHandle,
    preset: SfxPresetId,
    sample_rate: u32,
) -> Result<Vec<u8>, String> {
    handle.run_guarded("sfx_synthesize_wav", || handle.inner.generate_sfx_wav(preset, sample_rate))
}

pub fn content_list_starter_fonts(handle: &SessionHandle) -> Vec<FontEntry> {
    handle.inner.list_starter_fonts()
}

pub fn content_import_fonts_batch(
    handle: &SessionHandle,
    input_paths: Vec<String>,
) -> Result<BatchFontImportReport, String> {
    let paths: Vec<PathBuf> = input_paths.into_iter().map(PathBuf::from).collect();
    handle.run_guarded("content_import_fonts_batch", || handle.inner.import_fonts_batch(&paths))
}

pub fn content_list_title_templates(handle: &SessionHandle) -> Vec<TitleTemplate> {
    handle.inner.list_title_templates()
}

pub fn content_list_stickers(handle: &SessionHandle) -> Vec<StickerEntry> {
    handle.inner.list_stickers()
}

pub fn content_parse_assets_manifest(
    handle: &SessionHandle,
    json: String,
) -> Result<AssetsManifest, String> {
    handle.run_guarded("content_parse_assets_manifest", || handle.inner.load_assets_manifest_json(&json))
}

pub fn content_verify_asset(
    handle: &SessionHandle,
    path: String,
    expected_sha256: String,
) -> Result<String, String> {
    handle.run_guarded("content_verify_asset", || 
        handle
            .inner
            .verify_asset_sha256(Path::new(&path), &expected_sha256),
    )
}

// ---------------------------------------------------------------------------
// On-Demand ML Model Manager, Whisper STT & Disk-Cached Auto Cutout
// ---------------------------------------------------------------------------

pub fn ml_list_models(handle: &SessionHandle) -> Vec<MlModelSpec> {
    handle.inner.ml_list_models()
}

pub fn ml_storage_usage(handle: &SessionHandle) -> Result<ModelStorageUsage, String> {
    handle.run_guarded("ml_storage_usage", || handle.inner.ml_storage_usage())
}

pub fn ml_import_local_model(
    handle: &SessionHandle,
    src_path: String,
    model_id: String,
) -> Result<String, String> {
    let dest = handle.run_guarded("ml_import_local_model", || 
        handle
            .inner
            .ml_import_local_model(Path::new(&src_path), &model_id),
    )?;
    Ok(dest.to_string_lossy().to_string())
}

pub fn ml_delete_model(handle: &SessionHandle, model_id: String) -> Result<u64, String> {
    handle.run_guarded("ml_delete_model", || handle.inner.ml_delete_model(&model_id))
}

pub async fn ml_download_model<F>(
    handle: &SessionHandle,
    model_id: String,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    on_progress: F,
) -> Result<String, String>
where
    F: FnMut(DownloadProgress) + Send,
{
    let path = handle.map(
        handle
            .inner
            .ml_download_model(&model_id, cancel, on_progress)
            .await,
    )?;
    Ok(path.to_string_lossy().to_string())
}

pub fn ml_whisper_transcribe_sync<F>(
    handle: &SessionHandle,
    pcm_16k: Vec<f32>,
    options: TranscribeOptions,
    model_id: Option<String>,
    on_progress: F,
) -> Result<Vec<SubtitleSegment>, String>
where
    F: FnMut(TranscribeProgress),
{
    handle.run_guarded("ml_whisper_transcribe_sync", || 
        handle
            .inner
            .ml_transcribe_sync(&pcm_16k, &options, model_id.as_deref(), on_progress),
    )
}

pub fn ml_whisper_cancel(handle: &SessionHandle) {
    handle.inner.ml_cancel_transcribe();
}

pub fn ml_whisper_edit_text(
    handle: &SessionHandle,
    mut segments: Vec<SubtitleSegment>,
    index: usize,
    new_text: String,
) -> Result<Vec<SubtitleSegment>, String> {
    handle.run_guarded("ml_whisper_edit_text", || 
        handle
            .inner
            .ml_edit_subtitle_text(&mut segments, index, new_text),
    )?;
    Ok(segments)
}

pub fn ml_whisper_apply_style(
    handle: &SessionHandle,
    mut segments: Vec<SubtitleSegment>,
    style_preset_id: Option<String>,
) -> Vec<SubtitleSegment> {
    handle
        .inner
        .ml_apply_subtitle_style(&mut segments, style_preset_id);
    segments
}

pub fn ml_whisper_parse_srt(
    handle: &SessionHandle,
    srt_text: String,
) -> Result<Vec<SubtitleSegment>, String> {
    handle.run_guarded("ml_whisper_parse_srt", || handle.inner.ml_parse_srt(&srt_text))
}

pub fn ml_whisper_serialize_srt(handle: &SessionHandle, segments: Vec<SubtitleSegment>) -> String {
    handle.inner.ml_serialize_srt(&segments)
}

#[allow(clippy::too_many_arguments)]
pub fn ml_cutout_process_clip<F>(
    handle: &SessionHandle,
    clip_id: ClipId,
    width: u32,
    height: u32,
    model_id: String,
    frames_rgba: Vec<Vec<u8>>,
    on_progress: F,
) -> Result<Vec<CutoutMaskFrame>, String>
where
    F: FnMut(CutoutProgress),
{
    let refs: Vec<&[u8]> = frames_rgba.iter().map(|v| v.as_slice()).collect();
    handle.run_guarded("ml_cutout_process_clip", || 
        handle
            .inner
            .ml_segment_clip_cutout(clip_id, width, height, &model_id, &refs, on_progress),
    )
}

pub fn ml_cutout_cancel(handle: &SessionHandle) {
    handle.inner.ml_cancel_cutout();
}

pub fn ml_cutout_cache_bytes(handle: &SessionHandle) -> Result<u64, String> {
    handle.run_guarded("ml_cutout_cache_bytes", || handle.inner.ml_cutout_cache_bytes())
}

pub fn ml_cutout_invalidate_clip(handle: &SessionHandle, clip_id: ClipId) -> Result<u64, String> {
    handle.run_guarded("ml_cutout_invalidate_clip", || handle.inner.ml_cutout_invalidate_clip(clip_id))
}

#[allow(clippy::too_many_arguments)]
pub fn ml_cutout_render_preview(
    handle: &SessionHandle,
    clip_id: ClipId,
    source_rgba8: Vec<u8>,
    src_w: u32,
    src_h: u32,
    cutout_alpha_r8: Vec<u8>,
    bypass_color_grade: bool,
    frame_index: u32,
) -> Result<PreviewFrameOutput, String> {
    handle.run_guarded("ml_cutout_render_preview", || handle.inner.ml_render_preview_with_cutout(
        clip_id,
        &source_rgba8,
        src_w,
        src_h,
        &cutout_alpha_r8,
        bypass_color_grade,
        frame_index,
    ))
}

// ---------------------------------------------------------------------------
// On-Device AI Auto-Montage
// ---------------------------------------------------------------------------

pub fn automontage_presets(handle: &SessionHandle) -> Vec<AutoMontagePresetInfo> {
    handle.inner.automontage_presets()
}

pub fn automontage_run<F>(
    handle: &SessionHandle,
    config: AutoMontageConfig,
    sources: Vec<SourceMediaInput>,
    music: Option<MusicTrackInput>,
    subtitles: Option<Vec<SubtitleSegmentInput>>,
    now_ms: u64,
    on_progress: F,
) -> Result<AutoMontageSummary, String>
where
    F: FnMut(AutoMontageProgress),
{
    handle.run_guarded("automontage_run", || {
        handle.inner.automontage_run(
            &config,
            &sources,
            music.as_ref(),
            subtitles.as_deref(),
            now_ms,
            on_progress,
        )
    })
}

pub fn automontage_reroll<F>(
    handle: &SessionHandle,
    now_ms: u64,
    on_progress: F,
) -> Result<AutoMontageSummary, String>
where
    F: FnMut(AutoMontageProgress),
{
    handle.run_guarded("automontage_reroll", || {
        handle.inner.automontage_reroll(now_ms, on_progress)
    })
}

pub fn automontage_cancel(handle: &SessionHandle) {
    handle.inner.automontage_cancel();
}

fn err_msg(e: FfiError) -> String {
    e.to_string()
}

fn panic_payload_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}
