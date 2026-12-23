//! `engine_ml` — On-demand ML model manager (with HTTP Range resume, SHA-256 verification,
//! disk storage tracking, and deletion), Whisper speech-to-text subtitles (with `.srt` import/export
//! and inline editing), and Auto Cutout segmentation (with persistent R8 disk mask cache and
//! morphological expand/feather/invert post-processing).

pub mod cutout;
pub mod error;
pub mod model_manager;
pub mod whisper;

pub use cutout::{
    postprocess_alpha_mask, segment_hash, AutoCutoutEngine, CutoutCacheManifest, CutoutDiskCache,
    CutoutMaskFrame, CutoutParams, CutoutProgress, ExecutionProvider,
};
pub use error::{MlError, MlResult};
pub use model_manager::{
    compute_sha256_bytes, compute_sha256_file, default_model_registry, DownloadProgress,
    InstalledModelInfo, MlModelKind, MlModelSpec, ModelManager, ModelStorageUsage,
};
pub use whisper::{
    apply_style_to_all, format_srt_timestamp, parse_srt, parse_srt_timestamp, read_srt_file,
    serialize_srt, split_cue_text, update_segment_text, write_srt_file, SubtitleSegment,
    TranscribeOptions, TranscribeProgress, WhisperEngine, WhisperLanguage, WhisperModelSize,
};
