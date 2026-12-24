use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use engine_audio::{
    apply_voice_changer as audio_apply_voice_changer, denoise as audio_denoise,
    detect_beats as audio_detect_beats, sfx_catalog as audio_sfx_catalog,
    snap_to_beat as audio_snap_to_beat, synthesize_sfx_pcm, synthesize_sfx_wav, BeatDensity,
    BeatMarker, BeatMarkerList, CountdownState, MipLevel, SfxCatalogEntry, SfxPresetId,
    VoiceChangerPreset as AudioVoiceChanger, VoiceoverRecorder, WaveformMipmap, WaveformPeak,
};
use engine_automontage::{
    apply_plan_to_project, list_presets as automontage_list_presets, run_automontage,
    AutoMontageConfig, AutoMontagePresetInfo, AutoMontageProgress, AutoMontageSummary,
    MusicTrackInput, SourceMediaInput, SubtitleSegmentInput,
};
use engine_media::{
    estimate_file_size_mb, import_fonts_batch, parse_assets_manifest, parse_srt, parse_srt_file,
    serialize_srt, starter_font_catalog, starter_sticker_catalog, starter_title_templates,
    verify_downloaded_asset, verify_model_file, write_srt_file, AssetsManifest, AudioBuffer,
    BatchFontImportReport, DecoderPool, ExportJob, ExportProgress, ExportReport, ExportSettings,
    ExportStage, FontEntry, FrameCache, MemoryPressure, ModelEntry, ModelId,
    ModelManager as MediaModelManager, ModelStatus, ProxyManager, ProxyPolicy, ProxyStatus,
    ResolveMode, ReverseCacheManager, SeekCoalescer, StickerEntry, SubtitleCue, ThumbnailCache,
    TitleTemplate, VideoFrame, DEFAULT_MAX_HW_DECODERS,
};
use engine_ml::{
    apply_style_to_all as ml_apply_style_to_all, parse_srt as ml_parse_srt,
    serialize_srt as ml_serialize_srt, update_segment_text as ml_update_segment_text,
    AutoCutoutEngine, CutoutMaskFrame, CutoutParams as MlCutoutParams, CutoutProgress,
    DownloadProgress, ExecutionProvider, MlModelSpec, ModelManager as MlModelManager,
    ModelStorageUsage, SubtitleSegment, TranscribeOptions, TranscribeProgress, WhisperEngine,
};
use engine_render::{
    builtin_lut_presets, compute_histogram_linear, load_builtin_lut, AdjustParams,
    BlendMode as RenderBlendMode, CanvasBg as RenderCanvasBg, ChromaKeyParams, ColorGradeParams,
    CropParams, CurvePoint as RenderCurvePoint, CutoutRenderParams, FontFace,
    FrameHoldController, FxParams, FxType as RenderFxType, Histogram256, HslChannelParams,
    HslConfig as RenderHslConfig, Lut3D, LutPresetInfo, MaskParams, MaskType as RenderMaskType,
    RgbCurves as RenderRgbCurves, RgbaImageF32, SoftwareReferenceRenderer,
    TextAnimation as RenderTextAnim, TextBgPill, TextFill, TextOverlayParams,
    TextShadow as RenderTextShadow, TextStroke as RenderTextStroke, TransformParams,
    TransitionParams, TransitionType as RenderTransitionType,
};
use engine_timeline::{
    autosave_path_for, discard_recovery, export_template, has_recovery_file, instantiate_template,
    load_for_recovery, load_project, save_autosave_atomic, save_project_atomic,
    AspectRatio, AudioTrack, AudioTrackKind, AutosaveScheduler, BlendMode, CanvasBackground,
    CanvasConfig, ChromaKeyConfig, Clip, ClipId, ColorAdjust, ColorGrade, CommandStack, CropRect,
    CurvePoint, CutoutConfig, Easing, FitMode, FxConfig, FxType, HslConfig, KeyframeProperty,
    KeyframeValue, LutConfig, MaskConfig, MaskShape, MediaId, OverlayTrack, OverlayTrackKind,
    Project, ProjectStore, ProjectTemplate, RationalFps, RecoveryLoad, ResolvedMediaPath,
    RgbCurves, SaveReport, SerializationFormat, SpeedConfig, SpeedPreset, StoragePreferences,
    TemplateSlotBinding, TextAnimationType, TextStyleConfig, TimeUs, TimelineCommand, TrackId,
    Transform, TransitionConfig, TransitionType, TrimEdge, VoiceChangerPreset,
    DEFAULT_AUTOSAVE_INTERVAL_MS, DEFAULT_UNDO_DEPTH,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{FfiError, FfiResult};

/// Default frame cache memory budget (128 MiB).
pub const DEFAULT_FRAME_CACHE_BYTES: usize = 128 * 1024 * 1024;
/// Default thumbnail cache memory budget (32 MiB).
pub const DEFAULT_THUMBNAIL_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Default sample rate for voiceover recording and audio DSP.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
/// Maximum number of parsed 3D LUTs retained in memory at once.
const MAX_LUT_CACHE_ENTRIES: usize = 32;
/// Maximum number of waveform mipmaps retained in memory at once.
const MAX_WAVEFORM_CACHE_ENTRIES: usize = 64;

/// Configuration used to initialize an [`EditorSession`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionConfig {
    pub frame_cache_bytes: usize,
    pub thumbnail_cache_bytes: usize,
    pub proxy_dir: PathBuf,
    pub reverse_cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub user_fonts_dir: PathBuf,
    pub cutout_cache_dir: PathBuf,
    pub autosave_interval_ms: u64,
    pub undo_depth: usize,
    pub sample_rate: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        let base = std::env::temp_dir().join("kadr-studio");
        Self {
            frame_cache_bytes: DEFAULT_FRAME_CACHE_BYTES,
            thumbnail_cache_bytes: DEFAULT_THUMBNAIL_CACHE_BYTES,
            proxy_dir: base.join("proxies"),
            reverse_cache_dir: base.join("reverse"),
            models_dir: base.join("models"),
            user_fonts_dir: base.join("fonts"),
            cutout_cache_dir: base.join("cache"),
            autosave_interval_ms: DEFAULT_AUTOSAVE_INTERVAL_MS,
            undo_depth: DEFAULT_UNDO_DEPTH,
            sample_rate: DEFAULT_SAMPLE_RATE,
        }
    }
}

/// Output produced when rendering a preview frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewFrameOutput {
    pub width: u32,
    pub height: u32,
    /// Interleaved sRGB RGBA8 pixels (`width * height * 4`).
    pub rgba8: Vec<u8>,
    /// Live 256-bin R/G/B + Rec.709 Luma histogram.
    pub histogram: Histogram256,
}

/// Report returned by `on_trim_memory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryTrimReport {
    pub pressure: MemoryPressure,
    pub frames_evicted: usize,
    pub thumbnails_evicted: usize,
    pub luts_cleared: usize,
}

/// Serializable snapshot of current undo/redo availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoRedoState {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_len: usize,
    pub redo_len: usize,
}

/// Serializable project summary returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: Uuid,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_us: i64,
    pub main_clip_count: usize,
    pub overlay_track_count: usize,
    pub audio_track_count: usize,
}

/// Status of a referenced media asset checked inside the project directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaStatusEntry {
    pub media_id: Option<MediaId>,
    pub stored_ref: String,
    pub expected_path: PathBuf,
    pub missing: bool,
}

/// Output returned when loading a project with automatic `.bak` fallback recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLoadSummary {
    pub project: ProjectSummary,
    pub recovered_from_backup: bool,
}

/// Thread-safe editor session coordinating all Kadr Studio Rust engines.
pub struct EditorSession {
    project: Arc<RwLock<Project>>,
    commands: Arc<RwLock<CommandStack>>,
    autosave: Arc<RwLock<AutosaveScheduler>>,
    project_path: Arc<RwLock<Option<PathBuf>>>,
    app_data_dir: PathBuf,
    storage_prefs: Arc<RwLock<StoragePreferences>>,
    frame_hold: Arc<RwLock<FrameHoldController>>,
    seek_coalescer: Arc<SeekCoalescer>,
    decoder_pool: Arc<DecoderPool>,
    frame_cache: FrameCache,
    thumbnail_cache: ThumbnailCache,
    proxy_manager: Arc<ProxyManager>,
    reverse_cache: Arc<ReverseCacheManager>,
    model_manager: Arc<RwLock<MediaModelManager>>,
    ml_models: Arc<MlModelManager>,
    cutout_engine: Arc<AutoCutoutEngine>,
    cutout_cancel: Arc<AtomicBool>,
    whisper_cancel: Arc<AtomicBool>,
    automontage_cancel: Arc<AtomicBool>,
    automontage_last_seed: AtomicU64,
    automontage_last_request: Arc<RwLock<Option<CachedAutoMontageRequest>>>,
    user_fonts_dir: PathBuf,
    lut_cache: Arc<RwLock<HashMap<String, Lut3D>>>,
    waveforms: Arc<RwLock<HashMap<MediaId, WaveformMipmap>>>,
    beat_lists: Arc<RwLock<HashMap<ClipId, BeatMarkerList>>>,
    voiceover: Arc<RwLock<VoiceoverRecorder>>,
    default_font: Arc<FontFace>,
    export_cancel: Arc<AtomicBool>,
    export_running: Arc<AtomicBool>,
    export_progress: Arc<RwLock<ExportProgress>>,
    last_histogram: Arc<RwLock<Histogram256>>,
    sample_rate: u32,
}

impl EditorSession {
    /// Creates a new session with a blank default 9:16 30fps project.
    pub fn new(config: SessionConfig) -> FfiResult<Self> {
        let project = Project::new("Untitled", CanvasConfig::default());
        let voiceover = VoiceoverRecorder::new(config.sample_rate.max(8_000), 1)?;
        let initial_progress = ExportProgress {
            fraction: 0.0,
            frames_done: 0,
            total_frames: 0,
            eta_secs: 0.0,
            stage: ExportStage::Preparing,
        };

        let app_data_dir = config
            .models_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| config.models_dir.clone());
        let storage_prefs = StoragePreferences::load(&app_data_dir);
        let ml_models = Arc::new(MlModelManager::new(&config.models_dir)?);
        let cutout_engine = Arc::new(AutoCutoutEngine::new(
            &config.cutout_cache_dir,
            ExecutionProvider::Auto,
        )?);

        Ok(Self {
            project: Arc::new(RwLock::new(project)),
            commands: Arc::new(RwLock::new(CommandStack::new(config.undo_depth))),
            autosave: Arc::new(RwLock::new(AutosaveScheduler::new(
                config.autosave_interval_ms,
            ))),
            project_path: Arc::new(RwLock::new(None)),
            app_data_dir,
            storage_prefs: Arc::new(RwLock::new(storage_prefs)),
            frame_hold: Arc::new(RwLock::new(FrameHoldController::new(1080, 1920))),
            seek_coalescer: Arc::new(SeekCoalescer::new()),
            decoder_pool: Arc::new(DecoderPool::new(DEFAULT_MAX_HW_DECODERS)),
            frame_cache: FrameCache::new(config.frame_cache_bytes),
            thumbnail_cache: ThumbnailCache::new(config.thumbnail_cache_bytes),
            proxy_manager: Arc::new(ProxyManager::new(
                config.proxy_dir,
                ProxyPolicy::default(),
            )),
            reverse_cache: Arc::new(ReverseCacheManager::new(config.reverse_cache_dir)),
            model_manager: Arc::new(RwLock::new(MediaModelManager::new(config.models_dir))),
            ml_models,
            cutout_engine,
            cutout_cancel: Arc::new(AtomicBool::new(false)),
            whisper_cancel: Arc::new(AtomicBool::new(false)),
            automontage_cancel: Arc::new(AtomicBool::new(false)),
            automontage_last_seed: AtomicU64::new(0),
            automontage_last_request: Arc::new(RwLock::new(None)),
            user_fonts_dir: config.user_fonts_dir,
            lut_cache: Arc::new(RwLock::new(HashMap::new())),
            waveforms: Arc::new(RwLock::new(HashMap::new())),
            beat_lists: Arc::new(RwLock::new(HashMap::new())),
            voiceover: Arc::new(RwLock::new(voiceover)),
            default_font: Arc::new(FontFace::fallback()),
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_running: Arc::new(AtomicBool::new(false)),
            export_progress: Arc::new(RwLock::new(initial_progress)),
            last_histogram: Arc::new(RwLock::new(Histogram256::default())),
            sample_rate: config.sample_rate.max(8_000),
        })
    }

    pub fn with_defaults() -> FfiResult<Self> {
        Self::new(SessionConfig::default())
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn proxy_manager(&self) -> Arc<ProxyManager> {
        Arc::clone(&self.proxy_manager)
    }

    pub fn reverse_cache(&self) -> Arc<ReverseCacheManager> {
        Arc::clone(&self.reverse_cache)
    }

    pub fn export_cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.export_cancel)
    }

    fn mark_dirty(&self, now_ms: u64) {
        self.project.write().modified_at_epoch_ms = now_ms;
        self.autosave.write().mark_dirty(now_ms);
    }

    /// Cancels in-flight background operations and clears per-project volatile caches.
    fn reset_project_runtime_state(&self) {
        self.cutout_cancel.store(true, Ordering::Release);
        self.whisper_cancel.store(true, Ordering::Release);
        self.automontage_cancel.store(true, Ordering::Release);
        self.export_cancel.store(true, Ordering::Release);
        self.commands.write().clear();
        self.beat_lists.write().clear();
        self.waveforms.write().clear();
        *self.automontage_last_request.write() = None;
        self.frame_hold.write().clear_last_frame();
    }

    // -----------------------------------------------------------------------
    // Project Lifecycle, Persistence, Recovery & Templates
    // -----------------------------------------------------------------------

    pub fn create_project(
        &self,
        name: impl Into<String>,
        aspect_ratio: AspectRatio,
        fps: RationalFps,
    ) -> FfiResult<ProjectSummary> {
        let canvas = CanvasConfig::with_aspect(aspect_ratio, fps);
        canvas.validate()?;
        let proj = Project::new(name, canvas);
        let summary = summarize_project(&proj);
        *self.project.write() = proj;
        *self.project_path.write() = None;
        self.reset_project_runtime_state();
        Ok(summary)
    }

    pub fn get_project(&self) -> Project {
        self.project.read().clone()
    }

    pub fn project_summary(&self) -> ProjectSummary {
        summarize_project(&self.project.read())
    }

    pub fn save_project(&self, path: &Path, format: SerializationFormat) -> FfiResult<()> {
        let proj = self.project.read().clone();
        save_project_atomic(&proj, path, format)?;
        *self.project_path.write() = Some(path.to_path_buf());
        if let Err(err) = discard_recovery(path) {
            tracing::warn!(
                "[SAVE] failed to discard recovery file for {}: {err}",
                path.display()
            );
        }
        self.autosave.write().record_saved(proj.modified_at_epoch_ms);
        Ok(())
    }

    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    pub fn storage_get_preferences(&self) -> StoragePreferences {
        self.storage_prefs.read().clone()
    }

    pub fn storage_set_preferences(&self, prefs: StoragePreferences) -> FfiResult<PathBuf> {
        let saved_path = prefs.save(&self.app_data_dir)?;
        *self.storage_prefs.write() = prefs;
        Ok(saved_path)
    }

    pub fn project_save_with_backup(
        &self,
        project_dir: &Path,
        format: SerializationFormat,
        cover_bytes: Option<&[u8]>,
    ) -> FfiResult<SaveReport> {
        let proj = self.project.read().clone();
        let prefs = self.storage_prefs.read().clone();
        let report = ProjectStore::save_project_two_tier(
            &proj,
            project_dir,
            format,
            cover_bytes,
            &prefs,
            None,
        )?;
        *self.project_path.write() = Some(report.local_path.clone());
        self.autosave.write().record_saved(proj.modified_at_epoch_ms);
        Ok(report)
    }

    pub fn project_load_with_recovery(
        &self,
        project_dir: &Path,
        format: SerializationFormat,
    ) -> FfiResult<RecoveryLoadSummary> {
        let (proj, recovered_from_backup) =
            ProjectStore::load_project_with_bak_fallback(project_dir, format)?;
        if recovered_from_backup {
            tracing::warn!(
                "[SAVE] recovered project from backup in {}",
                project_dir.display()
            );
        }
        let summary = summarize_project(&proj);
        let main_path = ProjectStore::project_file_path(project_dir, format);
        *self.project.write() = proj;
        *self.project_path.write() = Some(main_path);
        self.reset_project_runtime_state();
        Ok(RecoveryLoadSummary {
            project: summary,
            recovered_from_backup,
        })
    }

    pub fn project_check_media_status(
        &self,
        project_dir: &Path,
        refs: &[(Option<MediaId>, String)],
    ) -> Vec<MediaStatusEntry> {
        refs.iter()
            .map(|(media_id, stored_ref)| match ProjectStore::resolve_media_path(project_dir, stored_ref) {
                ResolvedMediaPath::Available(path) => MediaStatusEntry {
                    media_id: *media_id,
                    stored_ref: stored_ref.clone(),
                    expected_path: path,
                    missing: false,
                },
                ResolvedMediaPath::Missing {
                    expected_path,
                    relative_ref,
                } => {
                    tracing::warn!("[MEDIA] missing project media asset: {relative_ref}");
                    MediaStatusEntry {
                        media_id: *media_id,
                        stored_ref: relative_ref,
                        expected_path,
                        missing: true,
                    }
                }
            })
            .collect()
    }

    pub fn preview_configure_surface(&self, width: u32, height: u32) -> bool {
        let ok = self.frame_hold.write().configure_surface(width, height);
        if !ok {
            tracing::warn!("[WGPU] ignored invalid surface configure {width}x{height}");
        }
        ok
    }

    pub fn preview_set_lifecycle(&self, background: bool, width: u32, height: u32) -> bool {
        let mut hold = self.frame_hold.write();
        if background {
            hold.on_background();
            true
        } else {
            hold.on_resume(width, height)
        }
    }

    pub fn seek_coalescer(&self) -> &SeekCoalescer {
        &self.seek_coalescer
    }

    pub fn decoder_pool(&self) -> &DecoderPool {
        &self.decoder_pool
    }

    #[allow(clippy::too_many_arguments)]
    pub fn preview_render_or_hold_last(
        &self,
        clip_id: ClipId,
        source_rgba8: Option<&[u8]>,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        bypass_color_grade: bool,
        frame_index: u32,
    ) -> FfiResult<Option<PreviewFrameOutput>> {
        let decoded = if let Some(bytes) = source_rgba8 {
            let rendered = self.render_preview_frame_linear(
                clip_id,
                bytes,
                src_w,
                src_h,
                dst_w,
                dst_h,
                bypass_color_grade,
                frame_index,
            )?;
            Some(rendered)
        } else {
            None
        };

        let mut hold = self.frame_hold.write();
        let Some(img) = hold.resolve_frame(decoded) else {
            tracing::debug!("[WGPU] no decoded or cached frame available for clip {clip_id}");
            return Ok(None);
        };
        let histogram = compute_histogram_linear(img, 1);
        *self.last_histogram.write() = histogram.clone();
        Ok(Some(PreviewFrameOutput {
            width: img.width,
            height: img.height,
            rgba8: img.to_rgba8_srgb(),
            histogram,
        }))
    }

    pub fn load_project(&self, path: &Path, format: SerializationFormat) -> FfiResult<ProjectSummary> {
        let proj = load_project(path, format)?;
        let summary = summarize_project(&proj);
        *self.project.write() = proj;
        *self.project_path.write() = Some(path.to_path_buf());
        self.reset_project_runtime_state();
        Ok(summary)
    }

    pub fn maybe_autosave(&self, now_ms: u64, format: SerializationFormat) -> FfiResult<Option<PathBuf>> {
        let path = match self.project_path.read().clone() {
            Some(p) => p,
            None => return Ok(None),
        };
        if !self.autosave.read().should_save(now_ms) {
            return Ok(None);
        }
        let proj = self.project.read().clone();
        match save_autosave_atomic(&proj, &path, format) {
            Ok(saved_path) => {
                self.autosave.write().record_saved(now_ms);
                Ok(Some(saved_path))
            }
            Err(err) => {
                self.autosave.write().record_failed(now_ms);
                Err(err.into())
            }
        }
    }

    pub fn has_recovery(&self, path: &Path) -> bool {
        has_recovery_file(path)
    }

    pub fn recovery_path(&self, path: &Path) -> PathBuf {
        autosave_path_for(path)
    }

    pub fn recover_project(
        &self,
        path: &Path,
        format: SerializationFormat,
    ) -> FfiResult<Option<RecoveryLoad>> {
        let loaded = load_for_recovery(path, format)?;
        if let Some(ref recovery) = loaded {
            *self.project.write() = recovery.project.clone();
            *self.project_path.write() = Some(path.to_path_buf());
            self.reset_project_runtime_state();
        }
        Ok(loaded)
    }

    pub fn export_project_template(
        &self,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> ProjectTemplate {
        export_template(&self.project.read(), name, description)
    }

    pub fn load_from_template(
        &self,
        template: &ProjectTemplate,
        bindings: &[TemplateSlotBinding],
    ) -> FfiResult<ProjectSummary> {
        let proj = instantiate_template(template, bindings)?;
        let summary = summarize_project(&proj);
        *self.project.write() = proj;
        *self.project_path.write() = None;
        self.reset_project_runtime_state();
        Ok(summary)
    }

    // -----------------------------------------------------------------------
    // Timeline Ops, Undo/Redo, Speed, Keyframes, Canvas
    // -----------------------------------------------------------------------

    pub fn execute_command(&self, cmd: TimelineCommand, now_ms: u64) -> FfiResult<UndoRedoState> {
        {
            let mut proj = self.project.write();
            self.commands.write().execute(&mut proj, cmd)?;
            proj.modified_at_epoch_ms = now_ms;
        }
        self.autosave.write().mark_dirty(now_ms);
        Ok(self.undo_redo_state_locked())
    }

    pub fn undo(&self, now_ms: u64) -> FfiResult<bool> {
        let changed = {
            let mut proj = self.project.write();
            let changed = self.commands.write().undo(&mut proj)?;
            if changed {
                proj.modified_at_epoch_ms = now_ms;
            }
            changed
        };
        if changed {
            self.autosave.write().mark_dirty(now_ms);
        }
        Ok(changed)
    }

    pub fn redo(&self, now_ms: u64) -> FfiResult<bool> {
        let changed = {
            let mut proj = self.project.write();
            let changed = self.commands.write().redo(&mut proj)?;
            if changed {
                proj.modified_at_epoch_ms = now_ms;
            }
            changed
        };
        if changed {
            self.autosave.write().mark_dirty(now_ms);
        }
        Ok(changed)
    }

    pub fn undo_redo_state(&self) -> UndoRedoState {
        self.undo_redo_state_locked()
    }

    fn undo_redo_state_locked(&self) -> UndoRedoState {
        let stack = self.commands.read();
        UndoRedoState {
            can_undo: stack.can_undo(),
            can_redo: stack.can_redo(),
            undo_len: stack.undo_len(),
            redo_len: stack.redo_len(),
        }
    }

    pub fn add_main_video_clip(
        &self,
        media_id: MediaId,
        duration_us: i64,
        source_path: Option<&Path>,
        width: u32,
        height: u32,
        now_ms: u64,
    ) -> FfiResult<ClipId> {
        let clip = Clip::new_video(media_id, TimeUs::from_micros(duration_us));
        let clip_id = clip.id;
        if let Some(path) = source_path {
            let status = self
                .proxy_manager
                .register_source(media_id.to_string(), path, width, height);
            tracing::debug!("[MEDIA] registered proxy source {media_id}: {status:?}");
        }
        self.project
            .write()
            .media_durations
            .insert(media_id, TimeUs::from_micros(duration_us));
        self.execute_command(TimelineCommand::AddMainClip { clip }, now_ms)?;
        Ok(clip_id)
    }

    pub fn resolve_media_path(&self, media_id: MediaId, mode: ResolveMode) -> Option<PathBuf> {
        self.proxy_manager
            .resolve_path(&media_id.to_string(), mode)
    }

    pub fn proxy_status(&self, media_id: MediaId) -> Option<ProxyStatus> {
        self.proxy_manager
            .get_record(&media_id.to_string())
            .map(|r| r.status)
    }

    pub fn ensure_overlay_track(
        &self,
        name: impl Into<String>,
        kind: OverlayTrackKind,
        z_index: i32,
    ) -> TrackId {
        let track = OverlayTrack::new(name, kind, z_index);
        let id = track.id;
        self.project.write().overlay_tracks.push(track);
        id
    }

    pub fn ensure_audio_track(&self, name: impl Into<String>, kind: AudioTrackKind) -> TrackId {
        let track = AudioTrack::new(name, kind);
        let id = track.id;
        self.project.write().audio_tracks.push(track);
        id
    }

    pub fn split_clip(&self, clip_id: ClipId, at_timeline_us: i64, now_ms: u64) -> FfiResult<ClipId> {
        let new_clip_id = ClipId::new();
        self.execute_command(
            TimelineCommand::SplitClip {
                clip_id,
                at_timeline_us: TimeUs::from_micros(at_timeline_us),
                new_clip_id,
            },
            now_ms,
        )?;
        Ok(new_clip_id)
    }

    pub fn trim_clip(
        &self,
        clip_id: ClipId,
        edge: TrimEdge,
        new_timeline_edge_us: i64,
        now_ms: u64,
    ) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::TrimClip {
                clip_id,
                edge,
                new_timeline_edge_us: TimeUs::from_micros(new_timeline_edge_us),
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn slip_clip(&self, clip_id: ClipId, source_delta_us: i64, now_ms: u64) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::SlipClip {
                clip_id,
                source_delta_us: TimeUs::from_micros(source_delta_us),
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn delete_clip(&self, clip_id: ClipId, now_ms: u64) -> FfiResult<()> {
        self.execute_command(TimelineCommand::DeleteClip { clip_id }, now_ms)?;
        Ok(())
    }

    pub fn extract_clip_to_overlay(
        &self,
        clip_id: ClipId,
        target_overlay_track_id: TrackId,
        now_ms: u64,
    ) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::ExtractClip {
                clip_id,
                target_overlay_track_id,
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn duplicate_clip(&self, clip_id: ClipId, now_ms: u64) -> FfiResult<ClipId> {
        let new_clip_id = ClipId::new();
        self.execute_command(
            TimelineCommand::DuplicateClip {
                clip_id,
                new_clip_id,
            },
            now_ms,
        )?;
        Ok(new_clip_id)
    }

    pub fn replace_clip(
        &self,
        clip_id: ClipId,
        new_media_ref: MediaId,
        new_media_duration_us: Option<i64>,
        new_source_in_us: Option<i64>,
        now_ms: u64,
    ) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::ReplaceClip {
                clip_id,
                new_media_ref,
                new_media_duration_us: new_media_duration_us.map(TimeUs::from_micros),
                new_source_in_us: new_source_in_us.map(TimeUs::from_micros),
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn freeze_frame(
        &self,
        clip_id: ClipId,
        at_timeline_us: i64,
        now_ms: u64,
    ) -> FfiResult<(ClipId, ClipId)> {
        let freeze_clip_id = ClipId::new();
        let tail_clip_id = ClipId::new();
        self.execute_command(
            TimelineCommand::FreezeFrame {
                clip_id,
                at_timeline_us: TimeUs::from_micros(at_timeline_us),
                freeze_clip_id,
                tail_clip_id,
            },
            now_ms,
        )?;
        Ok((freeze_clip_id, tail_clip_id))
    }

    pub fn toggle_reverse(&self, clip_id: ClipId, now_ms: u64) -> FfiResult<()> {
        self.execute_command(TimelineCommand::ToggleReverse { clip_id }, now_ms)?;
        Ok(())
    }

    pub fn set_transform(&self, clip_id: ClipId, transform: Transform, now_ms: u64) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::SetTransform { clip_id, transform },
            now_ms,
        )?;
        Ok(())
    }

    pub fn set_speed_regular(
        &self,
        clip_id: ClipId,
        rate: f64,
        keep_pitch: bool,
        now_ms: u64,
    ) -> FfiResult<()> {
        let speed = SpeedConfig::regular(rate, keep_pitch)?;
        self.execute_command(TimelineCommand::SetSpeed { clip_id, speed }, now_ms)?;
        Ok(())
    }

    pub fn set_speed_curve(&self, clip_id: ClipId, speed: SpeedConfig, now_ms: u64) -> FfiResult<()> {
        self.execute_command(TimelineCommand::SetSpeed { clip_id, speed }, now_ms)?;
        Ok(())
    }

    pub fn set_speed_preset(
        &self,
        clip_id: ClipId,
        preset: SpeedPreset,
        now_ms: u64,
    ) -> FfiResult<()> {
        let speed = SpeedConfig::from_preset(preset);
        self.execute_command(TimelineCommand::SetSpeed { clip_id, speed }, now_ms)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn toggle_keyframe(
        &self,
        clip_id: ClipId,
        property: KeyframeProperty,
        local_us: i64,
        value: KeyframeValue,
        easing: Easing,
        tolerance_us: i64,
        now_ms: u64,
    ) -> FfiResult<()> {
        self.execute_command(
            TimelineCommand::ToggleKeyframe {
                clip_id,
                property,
                local_us: TimeUs::from_micros(local_us),
                value,
                easing,
                tolerance_us: TimeUs::from_micros(tolerance_us),
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn set_keyframe(
        &self,
        clip_id: ClipId,
        property: KeyframeProperty,
        local_us: i64,
        value: KeyframeValue,
        easing: Easing,
        now_ms: u64,
    ) -> FfiResult<()> {
        if !value.matches(property) {
            return Err(FfiError::InvalidInput(format!(
                "keyframe value does not match property {property:?}"
            )));
        }
        let t = TimeUs::from_micros(local_us);
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        match (property, value) {
            (KeyframeProperty::Position, KeyframeValue::Vec2(v)) => {
                clip.keyframes.position.set(t, v, easing);
            }
            (KeyframeProperty::Scale, KeyframeValue::Scalar(v)) => {
                clip.keyframes.scale.set(t, v, easing);
            }
            (KeyframeProperty::Rotation, KeyframeValue::Scalar(v)) => {
                clip.keyframes.rotation.set(t, v, easing);
            }
            (KeyframeProperty::Opacity, KeyframeValue::Scalar(v)) => {
                clip.keyframes.opacity.set(t, v, easing);
            }
            (KeyframeProperty::Volume, KeyframeValue::Scalar(v)) => {
                clip.keyframes.volume.set(t, v, easing);
            }
            _ => {
                return Err(FfiError::InvalidInput(
                    "incompatible keyframe property and value".into(),
                ));
            }
        }
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_canvas_aspect(
        &self,
        aspect_ratio: AspectRatio,
        fps: Option<RationalFps>,
        now_ms: u64,
    ) -> FfiResult<CanvasConfig> {
        let mut proj = self.project.write();
        let (width, height) = aspect_ratio.default_dimensions();
        proj.canvas.aspect_ratio = aspect_ratio;
        proj.canvas.width = width;
        proj.canvas.height = height;
        if let Some(new_fps) = fps {
            new_fps.validate_or_err()?;
            proj.canvas.fps = new_fps;
        }
        proj.canvas.validate()?;
        let cfg = proj.canvas.clone();
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(cfg)
    }

    pub fn set_canvas_background(&self, background: CanvasBackground, now_ms: u64) {
        self.project.write().canvas.background = background;
        self.mark_dirty(now_ms);
    }

    // -----------------------------------------------------------------------
    // Color, LUT, Masks, Chroma Key, Blend Modes, FX, Transitions
    // -----------------------------------------------------------------------

    pub fn set_color_adjust(
        &self,
        clip_id: ClipId,
        adjust: ColorAdjust,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut grade = self.get_clip_color_grade(clip_id)?;
        grade.adjust = adjust.clamped();
        self.execute_command(
            TimelineCommand::SetColorGrade {
                clip_id,
                color_grade: grade,
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn set_rgb_curves(
        &self,
        clip_id: ClipId,
        curves: RgbCurves,
        now_ms: u64,
    ) -> FfiResult<()> {
        curves.validate()?;
        let mut grade = self.get_clip_color_grade(clip_id)?;
        grade.curves = curves;
        self.execute_command(
            TimelineCommand::SetColorGrade {
                clip_id,
                color_grade: grade,
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn set_hsl(&self, clip_id: ClipId, hsl: HslConfig, now_ms: u64) -> FfiResult<()> {
        let mut grade = self.get_clip_color_grade(clip_id)?;
        grade.hsl = hsl;
        self.execute_command(
            TimelineCommand::SetColorGrade {
                clip_id,
                color_grade: grade,
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn apply_color_to_all_main(&self, color_grade: ColorGrade, now_ms: u64) -> FfiResult<()> {
        color_grade.curves.validate()?;
        self.execute_command(
            TimelineCommand::ApplyColorToAllMain { color_grade },
            now_ms,
        )?;
        Ok(())
    }

    pub fn list_builtin_luts(&self) -> Vec<LutPresetInfo> {
        builtin_lut_presets()
    }

    pub fn apply_builtin_lut(
        &self,
        clip_id: ClipId,
        preset_id: &str,
        intensity: f32,
        now_ms: u64,
    ) -> FfiResult<()> {
        let lut = load_builtin_lut(preset_id)
            .ok_or_else(|| FfiError::NotFound(format!("built-in LUT '{preset_id}'")))?;
        {
            let mut cache = self.lut_cache.write();
            if cache.len() >= MAX_LUT_CACHE_ENTRIES && !cache.contains_key(preset_id) {
                cache.clear();
            }
            cache.insert(preset_id.to_string(), lut);
        }
        let mut grade = self.get_clip_color_grade(clip_id)?;
        grade.lut = Some(LutConfig {
            lut_id: Some(preset_id.to_string()),
            path: None,
            intensity: sanitize_f32_clamped(intensity, 0.0, 1.0, 1.0),
        });
        self.execute_command(
            TimelineCommand::SetColorGrade {
                clip_id,
                color_grade: grade,
            },
            now_ms,
        )?;
        Ok(())
    }

    pub fn load_cube_lut(
        &self,
        clip_id: ClipId,
        cube_path: &Path,
        intensity: f32,
        now_ms: u64,
    ) -> FfiResult<String> {
        let text = std::fs::read_to_string(cube_path).map_err(|e| FfiError::Io(e.to_string()))?;
        let lut = Lut3D::parse_cube(&text)?;
        let key = cube_path.to_string_lossy().to_string();
        {
            let mut cache = self.lut_cache.write();
            if cache.len() >= MAX_LUT_CACHE_ENTRIES && !cache.contains_key(&key) {
                cache.clear();
            }
            cache.insert(key.clone(), lut);
        }
        let mut grade = self.get_clip_color_grade(clip_id)?;
        grade.lut = Some(LutConfig {
            lut_id: Some(key.clone()),
            path: Some(key.clone()),
            intensity: sanitize_f32_clamped(intensity, 0.0, 1.0, 1.0),
        });
        self.execute_command(
            TimelineCommand::SetColorGrade {
                clip_id,
                color_grade: grade,
            },
            now_ms,
        )?;
        Ok(key)
    }

    pub fn set_mask(&self, clip_id: ClipId, mask: Option<MaskConfig>, now_ms: u64) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.mask = mask;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_cutout(&self, clip_id: ClipId, cutout: CutoutConfig, now_ms: u64) -> FfiResult<()> {
        self.execute_command(TimelineCommand::SetCutout { clip_id, cutout }, now_ms)?;
        Ok(())
    }

    pub fn set_chroma_key(
        &self,
        clip_id: ClipId,
        chroma_key: Option<ChromaKeyConfig>,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.chroma_key = chroma_key;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_blend_mode(
        &self,
        clip_id: ClipId,
        blend_mode: BlendMode,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.blend_mode = blend_mode;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_fx(&self, clip_id: ClipId, fx: Vec<FxConfig>, now_ms: u64) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.fx = fx;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_transition_in(
        &self,
        clip_id: ClipId,
        transition: Option<TransitionConfig>,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.transition_in = transition;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn apply_transition_to_all(
        &self,
        transition: Option<TransitionConfig>,
        now_ms: u64,
    ) -> FfiResult<()> {
        self.execute_command(TimelineCommand::ApplyTransitionToAll { transition }, now_ms)?;
        Ok(())
    }

    pub fn last_histogram(&self) -> Histogram256 {
        self.last_histogram.read().clone()
    }

    fn get_clip_color_grade(&self, clip_id: ClipId) -> FfiResult<ColorGrade> {
        let proj = self.project.read();
        let (clip, _) = proj
            .find_clip(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        Ok(clip.color_grade.clone())
    }

    // -----------------------------------------------------------------------
    // Audio Ops (Volume 0–200%, Fade, Extract, Beats, Denoise, Voice Changer, Voiceover, Waveform)
    // -----------------------------------------------------------------------

    pub fn set_audio_volume(&self, clip_id: ClipId, volume: f32, now_ms: u64) -> FfiResult<f32> {
        let clamped = sanitize_f32_clamped(volume, 0.0, 2.0, 1.0);
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.audio.volume = clamped;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(clamped)
    }

    pub fn set_audio_fade(
        &self,
        clip_id: ClipId,
        fade_in_us: i64,
        fade_out_us: i64,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.audio.fade_in_us = TimeUs::from_micros(fade_in_us.max(0));
        clip.audio.fade_out_us = TimeUs::from_micros(fade_out_us.max(0));
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn extract_audio_from_video(
        &self,
        clip_id: ClipId,
        target_audio_track_id: TrackId,
        now_ms: u64,
    ) -> FfiResult<ClipId> {
        let new_audio_clip_id = ClipId::new();
        self.execute_command(
            TimelineCommand::ExtractAudioFromVideo {
                clip_id,
                target_audio_track_id,
                new_audio_clip_id,
            },
            now_ms,
        )?;
        Ok(new_audio_clip_id)
    }

    pub fn add_manual_beat(
        &self,
        clip_id: ClipId,
        time_us: i64,
        strength: f32,
        now_ms: u64,
    ) -> FfiResult<Vec<BeatMarker>> {
        let mut lists = self.beat_lists.write();
        let list = lists.entry(clip_id).or_default();
        list.add_manual(time_us, strength);
        let markers = list.markers().to_vec();
        drop(lists);
        self.sync_clip_beat_markers(clip_id, &markers, now_ms)?;
        Ok(markers)
    }

    pub fn detect_auto_beats(
        &self,
        clip_id: ClipId,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        density: BeatDensity,
        now_ms: u64,
    ) -> FfiResult<Vec<BeatMarker>> {
        let detected = audio_detect_beats(samples, channels, sample_rate, density)?;
        let mut lists = self.beat_lists.write();
        let list = lists.entry(clip_id).or_default();
        list.replace_auto(detected);
        let markers = list.markers().to_vec();
        drop(lists);
        self.sync_clip_beat_markers(clip_id, &markers, now_ms)?;
        Ok(markers)
    }

    pub fn snap_time_to_beats(
        &self,
        clip_id: ClipId,
        time_us: i64,
        threshold_us: i64,
    ) -> Option<i64> {
        let lists = self.beat_lists.read();
        let list = lists.get(&clip_id)?;
        audio_snap_to_beat(time_us, list.markers(), threshold_us)
    }

    fn sync_clip_beat_markers(
        &self,
        clip_id: ClipId,
        markers: &[BeatMarker],
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.audio.beat_markers = markers.iter().map(|m| TimeUs::from_micros(m.time_us)).collect();
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn set_audio_denoise(
        &self,
        clip_id: ClipId,
        intensity: f32,
        now_ms: u64,
    ) -> FfiResult<f32> {
        let clamped = sanitize_f32_clamped(intensity, 0.0, 1.0, 0.0);
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.audio.denoise = clamped;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(clamped)
    }

    pub fn process_denoise(
        &self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        intensity: f32,
    ) -> FfiResult<Vec<f32>> {
        Ok(audio_denoise(samples, channels, sample_rate, intensity)?)
    }

    pub fn set_voice_changer(
        &self,
        clip_id: ClipId,
        preset: VoiceChangerPreset,
        now_ms: u64,
    ) -> FfiResult<()> {
        let mut proj = self.project.write();
        let (clip, _) = proj
            .find_clip_mut(clip_id)
            .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
        clip.audio.voice_changer = preset;
        drop(proj);
        self.mark_dirty(now_ms);
        Ok(())
    }

    pub fn process_voice_changer(
        &self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        preset: VoiceChangerPreset,
    ) -> FfiResult<Vec<f32>> {
        Ok(audio_apply_voice_changer(
            samples,
            channels,
            sample_rate,
            to_audio_voice_changer(preset),
        )?)
    }

    pub fn voiceover_begin_countdown(&self) -> CountdownState {
        self.voiceover.write().begin_countdown()
    }

    pub fn voiceover_tick(&self, delta_us: i64) -> CountdownState {
        self.voiceover.write().tick_countdown(delta_us)
    }

    pub fn voiceover_push_samples(&self, pcm: &[f32]) -> FfiResult<()> {
        Ok(self.voiceover.write().push_samples(pcm)?)
    }

    pub fn voiceover_finish_to_wav(&self, output_path: &Path) -> FfiResult<i64> {
        let mut rec = self.voiceover.write();
        let state = rec.stop_recording();
        tracing::debug!("[MEDIA] voiceover recording stopped: {state:?}");
        rec.write_wav_file(output_path)?;
        Ok(rec.duration_us())
    }

    pub fn build_waveform_mipmap(
        &self,
        media_id: MediaId,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
    ) -> FfiResult<usize> {
        let mip = WaveformMipmap::build(samples, channels, sample_rate)?;
        let count = mip.peaks(MipLevel::Detail1px).len();
        let mut waveforms = self.waveforms.write();
        if waveforms.len() >= MAX_WAVEFORM_CACHE_ENTRIES && !waveforms.contains_key(&media_id) {
            waveforms.clear();
        }
        waveforms.insert(media_id, mip);
        Ok(count)
    }

    pub fn query_waveform_peaks(
        &self,
        media_id: MediaId,
        level: MipLevel,
        start_us: i64,
        end_us: i64,
        volume: f32,
    ) -> Vec<WaveformPeak> {
        self.waveforms
            .read()
            .get(&media_id)
            .map(|m| m.query_time_range_us(level, start_us, end_us, volume))
            .unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // Procedural SFX, Content Library & Batch Font Importer
    // -----------------------------------------------------------------------

    pub fn list_sfx_catalog(&self) -> Vec<SfxCatalogEntry> {
        audio_sfx_catalog()
    }

    pub fn generate_sfx_pcm(&self, preset: SfxPresetId, sample_rate: u32) -> Vec<f32> {
        synthesize_sfx_pcm(preset, sample_rate)
    }

    pub fn generate_sfx_wav(&self, preset: SfxPresetId, sample_rate: u32) -> FfiResult<Vec<u8>> {
        Ok(synthesize_sfx_wav(preset, sample_rate)?)
    }

    pub fn list_starter_fonts(&self) -> Vec<FontEntry> {
        starter_font_catalog()
    }

    pub fn import_fonts_batch(&self, input_paths: &[PathBuf]) -> FfiResult<BatchFontImportReport> {
        Ok(import_fonts_batch(input_paths, &self.user_fonts_dir)?)
    }

    pub fn list_title_templates(&self) -> Vec<TitleTemplate> {
        starter_title_templates()
    }

    pub fn list_stickers(&self) -> Vec<StickerEntry> {
        starter_sticker_catalog()
    }

    pub fn load_assets_manifest_json(&self, json: &str) -> FfiResult<AssetsManifest> {
        Ok(parse_assets_manifest(json)?)
    }

    pub fn verify_asset_sha256(&self, path: &Path, expected_sha256: &str) -> FfiResult<String> {
        Ok(verify_downloaded_asset(path, expected_sha256)?)
    }

    // -----------------------------------------------------------------------
    // On-Demand ML Model Manager, Whisper STT & Disk-Cached Auto Cutout
    // -----------------------------------------------------------------------

    pub fn ml_list_models(&self) -> Vec<MlModelSpec> {
        self.ml_models.list_models()
    }

    pub fn ml_storage_usage(&self) -> FfiResult<ModelStorageUsage> {
        Ok(self.ml_models.storage_usage()?)
    }

    pub fn ml_import_local_model(&self, src_path: &Path, model_id: &str) -> FfiResult<PathBuf> {
        Ok(self.ml_models.import_local_model(src_path, model_id)?)
    }

    pub fn ml_delete_model(&self, model_id: &str) -> FfiResult<u64> {
        Ok(self.ml_models.delete_model(model_id)?)
    }

    pub async fn ml_download_model<F>(
        &self,
        model_id: &str,
        cancel: Arc<AtomicBool>,
        on_progress: F,
    ) -> FfiResult<PathBuf>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        Ok(self
            .ml_models
            .download_model(model_id, cancel, on_progress)
            .await?)
    }

    pub fn ml_transcribe_sync<F>(
        &self,
        pcm_16k: &[f32],
        options: &TranscribeOptions,
        model_id: Option<&str>,
        on_progress: F,
    ) -> FfiResult<Vec<SubtitleSegment>>
    where
        F: FnMut(TranscribeProgress),
    {
        self.whisper_cancel.store(false, Ordering::Release);
        let model_path = model_id.and_then(|id| self.ml_models.installed_model_path(id).ok());
        Ok(WhisperEngine::transcribe_pcm_f32_16k_sync(
            pcm_16k,
            options,
            model_path.as_deref(),
            &self.whisper_cancel,
            on_progress,
        )?)
    }

    pub fn ml_cancel_transcribe(&self) {
        self.whisper_cancel.store(true, Ordering::Release);
    }

    pub fn ml_edit_subtitle_text(
        &self,
        segments: &mut [SubtitleSegment],
        index: usize,
        new_text: String,
    ) -> FfiResult<()> {
        Ok(ml_update_segment_text(segments, index, new_text)?)
    }

    pub fn ml_apply_subtitle_style(
        &self,
        segments: &mut [SubtitleSegment],
        style_preset_id: Option<String>,
    ) {
        ml_apply_style_to_all(segments, style_preset_id);
    }

    pub fn ml_parse_srt(&self, srt_text: &str) -> FfiResult<Vec<SubtitleSegment>> {
        Ok(ml_parse_srt(srt_text)?)
    }

    pub fn ml_serialize_srt(&self, segments: &[SubtitleSegment]) -> String {
        ml_serialize_srt(segments)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ml_segment_clip_cutout<F>(
        &self,
        clip_id: ClipId,
        width: u32,
        height: u32,
        model_id: &str,
        frames_rgba: &[&[u8]],
        on_progress: F,
    ) -> FfiResult<Vec<CutoutMaskFrame>>
    where
        F: FnMut(CutoutProgress),
    {
        let (src_in, src_out, cutout_cfg) = {
            let proj = self.project.read();
            let (clip, _) = proj
                .find_clip(clip_id)
                .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
            (clip.source_in_us.0, clip.source_out_us.0, clip.cutout)
        };
        self.cutout_cancel.store(false, Ordering::Release);
        let model_path = self.ml_models.installed_model_path(model_id).ok();
        let params = to_ml_cutout_params(&cutout_cfg);
        Ok(self.cutout_engine.process_clip_frames(
            &clip_id.to_string(),
            src_in,
            src_out,
            width,
            height,
            model_id,
            model_path.as_deref(),
            frames_rgba,
            &params,
            &self.cutout_cancel,
            on_progress,
        )?)
    }

    pub fn ml_cancel_cutout(&self) {
        self.cutout_cancel.store(true, Ordering::Release);
    }

    pub fn ml_cutout_cache_bytes(&self) -> FfiResult<u64> {
        Ok(self.cutout_engine.cache().disk_usage_bytes()?)
    }

    pub fn ml_cutout_invalidate_clip(&self, clip_id: ClipId) -> FfiResult<u64> {
        Ok(self
            .cutout_engine
            .cache()
            .invalidate_clip(&clip_id.to_string())?)
    }

    pub fn ml_cutout_inference_count(&self) -> usize {
        self.cutout_engine.inference_count()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ml_render_preview_with_cutout(
        &self,
        clip_id: ClipId,
        source_rgba8: &[u8],
        src_w: u32,
        src_h: u32,
        cutout_alpha_r8: &[u8],
        bypass_color_grade: bool,
        frame_index: u32,
    ) -> FfiResult<PreviewFrameOutput> {
        let mut frame = RgbaImageF32::from_rgba8_srgb(src_w, src_h, source_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("source RGBA8 length mismatch".into()))?;
        let (clip, bg) = {
            let proj = self.project.read();
            let (clip, _) = proj
                .find_clip(clip_id)
                .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
            (clip.clone(), proj.canvas.background.clone())
        };
        let transform = to_render_transform(&clip.transform, &clip.crop, clip.fit_mode);
        let render_bg = to_render_canvas_bg(&bg);
        frame = SoftwareReferenceRenderer::apply_transform_crop(
            &frame, src_w, src_h, &transform, &render_bg,
        );
        let mask = to_render_mask(clip.mask.as_ref());
        let chroma = to_render_chroma(clip.chroma_key.as_ref());
        let cutout = to_render_cutout(&clip.cutout);
        let alpha_f32: Vec<f32> = cutout_alpha_r8.iter().map(|&a| a as f32 / 255.0).collect();
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut frame,
            &mask,
            &chroma,
            &cutout,
            Some(&alpha_f32),
        );
        let lut_guard = self.lut_cache.read();
        let lut_ref = clip
            .color_grade
            .lut
            .as_ref()
            .and_then(|cfg| cfg.lut_id.as_deref())
            .and_then(|id| lut_guard.get(id));
        let grade = to_render_grade(&clip.color_grade, bypass_color_grade, frame_index);
        SoftwareReferenceRenderer::apply_color_grade(&mut frame, &grade, lut_ref)?;
        let histogram = compute_histogram_linear(&frame, 1);
        *self.last_histogram.write() = histogram.clone();
        Ok(PreviewFrameOutput {
            width: frame.width,
            height: frame.height,
            rgba8: frame.to_rgba8_srgb(),
            histogram,
        })
    }

    // -----------------------------------------------------------------------
    // On-Device AI Auto-Montage
    // -----------------------------------------------------------------------

    pub fn automontage_presets(&self) -> Vec<AutoMontagePresetInfo> {
        automontage_list_presets()
    }

    pub fn automontage_run<F>(
        &self,
        config: &AutoMontageConfig,
        sources: &[SourceMediaInput],
        music: Option<&MusicTrackInput>,
        subtitles: Option<&[SubtitleSegmentInput]>,
        now_ms: u64,
        mut on_progress: F,
    ) -> FfiResult<AutoMontageSummary>
    where
        F: FnMut(AutoMontageProgress),
    {
        self.automontage_cancel.store(false, Ordering::Release);
        let plan = run_automontage(
            config,
            sources,
            music,
            subtitles,
            &self.automontage_cancel,
            &mut on_progress,
        )?;
        self.automontage_last_seed
            .store(plan.seed, Ordering::Release);
        *self.automontage_last_request.write() = Some(CachedAutoMontageRequest {
            config: config.clone(),
            sources: sources.to_vec(),
            music: music.cloned(),
            subtitles: subtitles.map(<[SubtitleSegmentInput]>::to_vec),
        });
        let mut proj = self.project.write();
        let mut stack = self.commands.write();
        let summary = apply_plan_to_project(&mut proj, &mut stack, &plan)?;
        proj.modified_at_epoch_ms = now_ms;
        drop(stack);
        drop(proj);
        self.autosave.write().mark_dirty(now_ms);
        Ok(summary)
    }

    pub fn automontage_reroll<F>(
        &self,
        now_ms: u64,
        on_progress: F,
    ) -> FfiResult<AutoMontageSummary>
    where
        F: FnMut(AutoMontageProgress),
    {
        let mut req = self
            .automontage_last_request
            .read()
            .clone()
            .ok_or_else(|| FfiError::NotFound("no previous auto-montage run to reroll".into()))?;
        let next_seed = self
            .automontage_last_seed
            .load(Ordering::Acquire)
            .wrapping_add(1);
        req.config.seed = next_seed;
        self.automontage_run(
            &req.config,
            &req.sources,
            req.music.as_ref(),
            req.subtitles.as_deref(),
            now_ms,
            on_progress,
        )
    }

    pub fn automontage_cancel(&self) {
        self.automontage_cancel.store(true, Ordering::Release);
    }

    // -----------------------------------------------------------------------
    // Text, Subtitles (.srt) & On-Demand AI Model Manager
    // -----------------------------------------------------------------------

    pub fn add_text_clip(
        &self,
        track_id: TrackId,
        style: TextStyleConfig,
        timeline_start_us: i64,
        duration_us: i64,
        now_ms: u64,
    ) -> FfiResult<ClipId> {
        let mut clip = Clip::new_text(style, TimeUs::from_micros(duration_us));
        clip.timeline_start_us = TimeUs::from_micros(timeline_start_us.max(0));
        let id = clip.id;
        self.execute_command(TimelineCommand::AddOverlayClip { track_id, clip }, now_ms)?;
        Ok(id)
    }

    pub fn import_srt_str(&self, srt_text: &str) -> FfiResult<Vec<SubtitleCue>> {
        Ok(parse_srt(srt_text)?)
    }

    pub fn import_srt_file(&self, path: &Path) -> FfiResult<Vec<SubtitleCue>> {
        Ok(parse_srt_file(path)?)
    }

    pub fn export_srt_str(&self, cues: &[SubtitleCue]) -> String {
        serialize_srt(cues)
    }

    pub fn export_srt_file(&self, path: &Path, cues: &[SubtitleCue]) -> FfiResult<()> {
        Ok(write_srt_file(path, cues)?)
    }

    pub fn list_models(&self) -> Vec<(ModelEntry, ModelStatus)> {
        self.model_manager.read().list_models()
    }

    pub fn model_status(&self, model_id: &str) -> FfiResult<ModelStatus> {
        let id = ModelId::from_id_str(model_id);
        Ok(self.model_manager.read().status(&id)?)
    }

    pub fn verify_model(&self, path: &Path, expected_sha256: &str) -> FfiResult<String> {
        Ok(verify_model_file(path, expected_sha256)?)
    }

    pub fn import_offline_model(&self, src_path: &Path, model_id: &str) -> FfiResult<PathBuf> {
        let id = ModelId::from_id_str(model_id);
        Ok(self.model_manager.read().import_offline_model(src_path, &id)?)
    }

    // -----------------------------------------------------------------------
    // Preview Render -> RGBA8 + Live Histogram
    // -----------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn render_preview_frame_linear(
        &self,
        clip_id: ClipId,
        source_rgba8: &[u8],
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        bypass_color_grade: bool,
        frame_index: u32,
    ) -> FfiResult<RgbaImageF32> {
        let src = RgbaImageF32::from_rgba8_srgb(src_w, src_h, source_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("source RGBA8 length mismatch".into()))?;

        let (clip, bg) = {
            let proj = self.project.read();
            let (clip, _) = proj
                .find_clip(clip_id)
                .ok_or_else(|| FfiError::NotFound(format!("clip {clip_id}")))?;
            (clip.clone(), proj.canvas.background.clone())
        };

        let lut_guard = self.lut_cache.read();
        let lut_ref = clip
            .color_grade
            .lut
            .as_ref()
            .and_then(|cfg| cfg.lut_id.as_deref())
            .and_then(|id| lut_guard.get(id));

        let transform = to_render_transform(&clip.transform, &clip.crop, clip.fit_mode);
        let render_bg = to_render_canvas_bg(&bg);
        let mask = to_render_mask(clip.mask.as_ref());
        let chroma = to_render_chroma(clip.chroma_key.as_ref());
        let grade = to_render_grade(&clip.color_grade, bypass_color_grade, frame_index);
        let fx = clip
            .fx
            .first()
            .map(|f| to_render_fx(f, 0.0, frame_index))
            .unwrap_or_default();

        let rendered = SoftwareReferenceRenderer::render_single_clip_frame(
            &src,
            dst_w,
            dst_h,
            &transform,
            &render_bg,
            &mask,
            &chroma,
            &grade,
            lut_ref,
            &fx,
            &[],
        )?;

        *self.last_histogram.write() = rendered.histogram;
        Ok(rendered.image)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_preview_frame(
        &self,
        clip_id: ClipId,
        source_rgba8: &[u8],
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        bypass_color_grade: bool,
        frame_index: u32,
    ) -> FfiResult<PreviewFrameOutput> {
        let img = self.render_preview_frame_linear(
            clip_id,
            source_rgba8,
            src_w,
            src_h,
            dst_w,
            dst_h,
            bypass_color_grade,
            frame_index,
        )?;
        let histogram = self.last_histogram.read().clone();
        Ok(PreviewFrameOutput {
            width: img.width,
            height: img.height,
            rgba8: img.to_rgba8_srgb(),
            histogram,
        })
    }

    pub fn render_text_preview(
        &self,
        dst_w: u32,
        dst_h: u32,
        style: &TextStyleConfig,
        local_time_sec: f32,
        clip_duration_sec: f32,
    ) -> PreviewFrameOutput {
        let mut img = RgbaImageF32::new(dst_w, dst_h);
        let params = to_render_text_overlay(style, local_time_sec, clip_duration_sec);
        SoftwareReferenceRenderer::composite_text_overlay(&mut img, &params, &self.default_font);
        let histogram = compute_histogram_linear(&img, 1);
        *self.last_histogram.write() = histogram.clone();
        PreviewFrameOutput {
            width: dst_w,
            height: dst_h,
            rgba8: img.to_rgba8_srgb(),
            histogram,
        }
    }

    pub fn composite_blend_preview(
        &self,
        base_rgba8: &[u8],
        top_rgba8: &[u8],
        width: u32,
        height: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) -> FfiResult<PreviewFrameOutput> {
        let base = RgbaImageF32::from_rgba8_srgb(width, height, base_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("base RGBA8 length mismatch".into()))?;
        let top = RgbaImageF32::from_rgba8_srgb(width, height, top_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("top RGBA8 length mismatch".into()))?;
        let out = SoftwareReferenceRenderer::composite_blend(
            &base,
            &top,
            to_render_blend(blend_mode),
            opacity,
        );
        let histogram = compute_histogram_linear(&out, 1);
        Ok(PreviewFrameOutput {
            width,
            height,
            rgba8: out.to_rgba8_srgb(),
            histogram,
        })
    }

    pub fn render_transition_preview(
        &self,
        a_rgba8: &[u8],
        b_rgba8: &[u8],
        width: u32,
        height: u32,
        transition: TransitionType,
        progress: f32,
    ) -> FfiResult<PreviewFrameOutput> {
        let a = RgbaImageF32::from_rgba8_srgb(width, height, a_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("frame A RGBA8 length mismatch".into()))?;
        let b = RgbaImageF32::from_rgba8_srgb(width, height, b_rgba8)
            .ok_or_else(|| FfiError::InvalidInput("frame B RGBA8 length mismatch".into()))?;
        let params = to_render_transition(transition, progress);
        let out = SoftwareReferenceRenderer::render_transition(&a, &b, &params);
        let histogram = compute_histogram_linear(&out, 1);
        Ok(PreviewFrameOutput {
            width,
            height,
            rgba8: out.to_rgba8_srgb(),
            histogram,
        })
    }

    // -----------------------------------------------------------------------
    // Export (Start, Progress, Cancel, Size Estimate)
    // -----------------------------------------------------------------------

    pub fn estimate_export_size_mb(&self, settings: &ExportSettings) -> f64 {
        let dur_us = self.project.read().total_duration_us().0;
        estimate_file_size_mb(settings, dur_us)
    }

    pub fn export_progress(&self) -> ExportProgress {
        self.export_progress.read().clone()
    }

    pub fn cancel_export(&self) {
        self.export_cancel.store(true, Ordering::Release);
    }

    pub fn start_export<F>(
        &self,
        settings: ExportSettings,
        audio: Option<&AudioBuffer>,
        render_frame: F,
    ) -> FfiResult<ExportReport>
    where
        F: FnMut(u64, i64) -> engine_media::MediaResult<VideoFrame>,
    {
        if self
            .export_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(FfiError::ExportAlreadyRunning);
        }
        let _running_guard = ExportRunningGuard(&self.export_running);

        self.export_cancel.store(false, Ordering::Release);
        let duration_us = self.project.read().total_duration_us().0.max(1);
        let job = ExportJob::new(settings, duration_us, Arc::clone(&self.export_cancel));
        let progress_slot = Arc::clone(&self.export_progress);

        let result = job.run_with_callback(
            audio,
            |progress| {
                *progress_slot.write() = progress;
            },
            render_frame,
        );

        Ok(result?)
    }

    // -----------------------------------------------------------------------
    // Memory Pressure Hook (Android onTrimMemory / iOS didReceiveMemoryWarning)
    // -----------------------------------------------------------------------

    pub fn on_trim_memory(&self, level: MemoryPressure) -> MemoryTrimReport {
        let frames_evicted = self.frame_cache.trim_memory(level);
        let thumbnails_evicted = self.thumbnail_cache.trim_memory(level);
        let luts_cleared = match level {
            MemoryPressure::Critical => {
                let mut luts = self.lut_cache.write();
                let count = luts.len();
                luts.clear();
                drop(luts);
                self.waveforms.write().clear();
                self.beat_lists.write().clear();
                *self.automontage_last_request.write() = None;
                tracing::info!(
                    "[MEDIA] critical memory trim: frames={frames_evicted}, thumbs={thumbnails_evicted}, luts={count}"
                );
                count
            }
            MemoryPressure::Moderate => {
                tracing::info!(
                    "[MEDIA] moderate memory trim: frames={frames_evicted}, thumbs={thumbnails_evicted}"
                );
                0
            }
            MemoryPressure::Normal => 0,
        };

        MemoryTrimReport {
            pressure: level,
            frames_evicted,
            thumbnails_evicted,
            luts_cleared,
        }
    }

    pub fn frame_cache(&self) -> &FrameCache {
        &self.frame_cache
    }

    pub fn thumbnail_cache(&self) -> &ThumbnailCache {
        &self.thumbnail_cache
    }
}

// ---------------------------------------------------------------------------
// Internal helpers & DTO conversions
// ---------------------------------------------------------------------------

struct ExportRunningGuard<'a>(&'a AtomicBool);

impl Drop for ExportRunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[inline]
fn sanitize_f32_clamped(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

trait RationalFpsExt {
    fn validate_or_err(&self) -> FfiResult<()>;
}

#[derive(Clone)]
struct CachedAutoMontageRequest {
    config: AutoMontageConfig,
    sources: Vec<SourceMediaInput>,
    music: Option<MusicTrackInput>,
    subtitles: Option<Vec<SubtitleSegmentInput>>,
}

impl RationalFpsExt for RationalFps {
    fn validate_or_err(&self) -> FfiResult<()> {
        RationalFps::new(self.num, self.den)?;
        Ok(())
    }
}

fn summarize_project(proj: &Project) -> ProjectSummary {
    ProjectSummary {
        id: proj.id,
        name: proj.name.clone(),
        width: proj.canvas.width,
        height: proj.canvas.height,
        fps_num: proj.canvas.fps.num,
        fps_den: proj.canvas.fps.den,
        duration_us: proj.total_duration_us().0,
        main_clip_count: proj.main_track.clips.len(),
        overlay_track_count: proj.overlay_tracks.len(),
        audio_track_count: proj.audio_tracks.len(),
    }
}

pub(crate) fn to_render_transform(
    t: &Transform,
    c: &CropRect,
    fit: FitMode,
) -> TransformParams {
    TransformParams {
        translate_x: t.position_x as f32,
        translate_y: t.position_y as f32,
        scale_x: t.scale as f32,
        scale_y: t.scale as f32,
        rotation_rad: (t.rotation_deg as f32).to_radians(),
        mirror_x: t.flip_h,
        flip_y: t.flip_v,
        opacity: t.opacity as f32,
        crop: CropParams {
            left: c.left.clamp(0.0, 1.0) as f32,
            top: c.top.clamp(0.0, 1.0) as f32,
            right: (1.0 - c.right.clamp(0.0, 1.0)) as f32,
            bottom: (1.0 - c.bottom.clamp(0.0, 1.0)) as f32,
        },
        fit_mode: match fit {
            FitMode::Fit => 0,
            FitMode::Fill => 1,
            FitMode::Stretch => 2,
        },
    }
}

pub(crate) fn to_render_canvas_bg(bg: &CanvasBackground) -> RenderCanvasBg {
    match bg {
        CanvasBackground::Color { rgba } => RenderCanvasBg::Solid(*rgba),
        CanvasBackground::Gradient {
            start_rgba,
            end_rgba,
            ..
        } => RenderCanvasBg::Gradient {
            top: *start_rgba,
            bottom: *end_rgba,
        },
        CanvasBackground::BlurSource { sigma } => RenderCanvasBg::BlurSource { radius: *sigma },
        CanvasBackground::Image { .. } => RenderCanvasBg::Solid([0.0, 0.0, 0.0, 1.0]),
    }
}

pub(crate) fn to_render_mask(mask: Option<&MaskConfig>) -> MaskParams {
    let Some(m) = mask else {
        return MaskParams::default();
    };
    MaskParams {
        mask_type: match m.shape {
            MaskShape::Linear => RenderMaskType::Linear,
            MaskShape::Mirror => RenderMaskType::Mirror,
            MaskShape::Radial => RenderMaskType::Radial,
            MaskShape::Rectangle => RenderMaskType::Rect,
            MaskShape::Heart => RenderMaskType::Heart,
            MaskShape::Star => RenderMaskType::Star,
        },
        center_x: m.center.x as f32,
        center_y: m.center.y as f32,
        scale_x: m.scale.x as f32,
        scale_y: m.scale.y as f32,
        rotation_rad: (m.rotation_deg as f32).to_radians(),
        feather: m.feather as f32,
        corner_radius: 0.05,
        invert: m.invert,
    }
}

pub(crate) fn to_render_chroma(chroma: Option<&ChromaKeyConfig>) -> ChromaKeyParams {
    let Some(c) = chroma else {
        return ChromaKeyParams::default();
    };
    ChromaKeyParams {
        enabled: c.enabled,
        key_color_srgb: c.key_color,
        intensity: c.intensity,
        smooth: c.smooth,
        spill: c.spill,
    }
}

pub(crate) fn to_render_grade(
    grade: &ColorGrade,
    bypass: bool,
    frame_index: u32,
) -> ColorGradeParams {
    let map_pts = |pts: &[CurvePoint]| -> Vec<RenderCurvePoint> {
        pts.iter().map(|p| RenderCurvePoint::new(p.x, p.y)).collect()
    };
    let mut hsl_channels = [HslChannelParams::default(); 8];
    for (dst, src) in hsl_channels.iter_mut().zip(grade.hsl.channels.iter()) {
        *dst = HslChannelParams {
            hue: src.hue,
            saturation: src.saturation,
            luminance: src.luminance,
        };
    }

    ColorGradeParams {
        adjust: AdjustParams {
            exposure: grade.adjust.exposure,
            contrast: grade.adjust.contrast,
            brightness: grade.adjust.brightness,
            saturation: grade.adjust.saturation,
            vibrance: grade.adjust.vibrance,
            temperature: grade.adjust.temperature,
            tint: grade.adjust.tint,
            highlights: grade.adjust.highlights,
            shadows: grade.adjust.shadows,
            fade: grade.adjust.fade,
            sharpen: grade.adjust.sharpen,
            vignette: grade.adjust.vignette,
            grain: grade.adjust.grain,
        },
        curves: RenderRgbCurves {
            master: map_pts(&grade.curves.master),
            red: map_pts(&grade.curves.red),
            green: map_pts(&grade.curves.green),
            blue: map_pts(&grade.curves.blue),
        },
        hsl: RenderHslConfig {
            channels: hsl_channels,
        },
        lut_intensity: grade
            .lut
            .as_ref()
            .map(|l| l.intensity.clamp(0.0, 1.0))
            .unwrap_or(0.0),
        lut_enabled: grade.lut.is_some(),
        bypass: bypass || !grade.enabled,
        frame_index,
    }
}

pub(crate) fn to_render_blend(mode: BlendMode) -> RenderBlendMode {
    match mode {
        BlendMode::Normal => RenderBlendMode::Normal,
        BlendMode::Darken => RenderBlendMode::Darken,
        BlendMode::Multiply => RenderBlendMode::Multiply,
        BlendMode::ColorBurn => RenderBlendMode::ColorBurn,
        BlendMode::Lighten => RenderBlendMode::Lighten,
        BlendMode::Screen => RenderBlendMode::Screen,
        BlendMode::Overlay => RenderBlendMode::Overlay,
        BlendMode::SoftLight => RenderBlendMode::SoftLight,
        BlendMode::HardLight => RenderBlendMode::HardLight,
        BlendMode::Difference => RenderBlendMode::Difference,
        BlendMode::Exclusion => RenderBlendMode::Exclusion,
    }
}

pub(crate) fn to_render_fx(fx: &FxConfig, time_sec: f32, frame_index: u32) -> FxParams {
    FxParams {
        fx_type: match fx.kind {
            FxType::None => RenderFxType::None,
            FxType::Glitch => RenderFxType::Glitch,
            FxType::ChromaticAberration => RenderFxType::ChromaticAberration,
            FxType::Vhs => RenderFxType::Vhs,
            FxType::FilmGrain => RenderFxType::FilmGrain,
            FxType::Flash => RenderFxType::Flash,
            FxType::Blur => RenderFxType::Blur,
            FxType::ZoomPulse => RenderFxType::ZoomPulse,
            FxType::Shake => RenderFxType::Shake,
            FxType::Halation => RenderFxType::Halation,
            FxType::PrismSplit => RenderFxType::PrismSplit,
            FxType::VignettePulse => RenderFxType::VignettePulse,
            FxType::RetroScanlines => RenderFxType::RetroScanlines,
        },
        intensity: fx.intensity.clamp(0.0, 1.0),
        speed: 1.0,
        time_sec,
        frame_index,
    }
}

pub(crate) fn to_render_transition(kind: TransitionType, progress: f32) -> TransitionParams {
    TransitionParams {
        transition_type: match kind {
            TransitionType::None => RenderTransitionType::None,
            TransitionType::Dissolve => RenderTransitionType::Dissolve,
            TransitionType::BlackFade => RenderTransitionType::BlackFade,
            TransitionType::WhiteFade => RenderTransitionType::WhiteFade,
            TransitionType::ZoomIn => RenderTransitionType::ZoomIn,
            TransitionType::ZoomOut => RenderTransitionType::ZoomOut,
            TransitionType::Slide => RenderTransitionType::Slide,
            TransitionType::Wipe => RenderTransitionType::Wipe,
            TransitionType::Blur => RenderTransitionType::Blur,
            TransitionType::Glitch | TransitionType::GlitchShake => RenderTransitionType::Glitch,
            TransitionType::Shake => RenderTransitionType::Shake,
            TransitionType::Spin => RenderTransitionType::Spin,
            TransitionType::RadialWipe => RenderTransitionType::RadialWipe,
            TransitionType::CrossZoom => RenderTransitionType::CrossZoom,
        },
        progress: progress.clamp(0.0, 1.0),
        direction_rad: 0.0,
    }
}

pub(crate) fn to_render_cutout(cutout: &CutoutConfig) -> CutoutRenderParams {
    CutoutRenderParams {
        enabled: cutout.enabled,
        feather: cutout.feather.clamp(0.0, 1.0),
        expand: cutout.expand.clamp(-1.0, 1.0),
        invert: cutout.invert,
    }
}

pub(crate) fn to_ml_cutout_params(cutout: &CutoutConfig) -> MlCutoutParams {
    MlCutoutParams {
        enabled: cutout.enabled,
        feather: cutout.feather,
        expand: cutout.expand,
        invert: cutout.invert,
    }
    .clamped()
}

pub(crate) fn to_render_text_overlay(
    style: &TextStyleConfig,
    local_time_sec: f32,
    clip_duration_sec: f32,
) -> TextOverlayParams {
    let map_anim = |a: TextAnimationType| match a {
        TextAnimationType::None => RenderTextAnim::None,
        TextAnimationType::Fade => RenderTextAnim::Fade,
        TextAnimationType::Slide => RenderTextAnim::SlideUp,
        TextAnimationType::Pop => RenderTextAnim::Pop,
        TextAnimationType::Typewriter => RenderTextAnim::Typewriter,
        TextAnimationType::Bounce => RenderTextAnim::Bounce,
        TextAnimationType::Pulse => RenderTextAnim::Pulse,
    };
    let fill = match style.gradient {
        Some(g) => TextFill::LinearGradient {
            start: g.start_rgba,
            end: g.end_rgba,
            angle_rad: g.angle_deg.to_radians(),
        },
        None => TextFill::Solid(style.color),
    };
    TextOverlayParams {
        text: style.text.clone(),
        font_size_px: style.font_size,
        letter_spacing_px: style.letter_spacing,
        line_height_mult: style.line_height,
        fill,
        stroke: style.stroke.map(|s| RenderTextStroke {
            color: s.color,
            width_px: s.width,
        }),
        shadow: style.shadow.map(|s| RenderTextShadow {
            color: s.color,
            offset_x: s.offset_x,
            offset_y: s.offset_y,
            blur_px: s.blur,
        }),
        background: style.background.map(|b| TextBgPill {
            color: b.color,
            padding_x: b.padding_x,
            padding_y: b.padding_y,
            corner_radius: b.corner_radius,
        }),
        opacity: 1.0,
        center_x: 0.5,
        center_y: 0.5,
        anim_in: map_anim(style.animation_in.kind),
        anim_out: map_anim(style.animation_out.kind),
        anim_loop: map_anim(style.animation_loop.kind),
        anim_in_duration_sec: style.animation_in.duration_us.as_secs_f64() as f32,
        anim_out_duration_sec: style.animation_out.duration_us.as_secs_f64() as f32,
        clip_duration_sec,
        local_time_sec,
    }
}

pub(crate) fn to_audio_voice_changer(preset: VoiceChangerPreset) -> AudioVoiceChanger {
    match preset {
        VoiceChangerPreset::None => AudioVoiceChanger::None,
        VoiceChangerPreset::Chipmunk => AudioVoiceChanger::Chipmunk,
        VoiceChangerPreset::Deep => AudioVoiceChanger::Deep,
        VoiceChangerPreset::Robot => AudioVoiceChanger::Robot,
        VoiceChangerPreset::Echo => AudioVoiceChanger::Echo,
        VoiceChangerPreset::Telephone => AudioVoiceChanger::Telephone,
    }
}
