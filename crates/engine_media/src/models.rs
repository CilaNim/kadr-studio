use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use lru::LruCache;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::codec::{AudioBuffer, VideoFrame};
use crate::error::{MediaError, MediaResult};

/// Known on-demand Pro AI models (keeps mobile APK/IPA lightweight).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelId {
    WhisperTiny,
    WhisperBase,
    RvmMobileNetV3,
    Custom(String),
}

impl ModelId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::WhisperTiny => "whisper-tiny",
            Self::WhisperBase => "whisper-base",
            Self::RvmMobileNetV3 => "rvm-mobilenetv3.onnx",
            Self::Custom(name) => name.as_str(),
        }
    }

    pub fn from_id_str(id: &str) -> Self {
        match id.trim() {
            "whisper-tiny" => Self::WhisperTiny,
            "whisper-base" => Self::WhisperBase,
            "rvm-mobilenetv3.onnx" => Self::RvmMobileNetV3,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn default_filename(&self) -> String {
        match self {
            Self::WhisperTiny => "ggml-tiny.bin".to_string(),
            Self::WhisperBase => "ggml-base.bin".to_string(),
            Self::RvmMobileNetV3 => "rvm-mobilenetv3.onnx".to_string(),
            Self::Custom(name) => name.clone(),
        }
    }
}

/// Registry metadata for an on-demand AI model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: ModelId,
    pub display_name: String,
    pub filename: String,
    pub description: String,
    pub size_bytes: u64,
    pub expected_sha256: String,
    pub local_path: PathBuf,
    pub version: String,
}

/// Installation and verification status of a registered model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelStatus {
    NotInstalled,
    Installed { path: PathBuf, size_bytes: u64 },
    Corrupted { path: PathBuf, reason: String },
}

/// On-demand model manager with streaming SHA-256 verification and safe offline import.
pub struct ModelManager {
    models_dir: PathBuf,
    registry: HashMap<ModelId, ModelEntry>,
}

impl ModelManager {
    /// Creates a manager pre-populated with `whisper-tiny`, `whisper-base`, and `rvm-mobilenetv3.onnx`.
    pub fn new(models_dir: impl Into<PathBuf>) -> Self {
        let dir = models_dir.into();
        let mut registry = HashMap::new();

        registry.insert(
            ModelId::WhisperTiny,
            ModelEntry {
                id: ModelId::WhisperTiny,
                display_name: "Whisper Tiny".to_string(),
                filename: "ggml-tiny.bin".to_string(),
                description: "Fast multilingual speech-to-text model for Auto Subtitles."
                    .to_string(),
                size_bytes: 77_691_713,
                expected_sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"
                    .to_string(),
                local_path: dir.join("ggml-tiny.bin"),
                version: "1.0.0".to_string(),
            },
        );

        registry.insert(
            ModelId::WhisperBase,
            ModelEntry {
                id: ModelId::WhisperBase,
                display_name: "Whisper Base".to_string(),
                filename: "ggml-base.bin".to_string(),
                description:
                    "Balanced multilingual speech-to-text model with higher subtitle accuracy."
                        .to_string(),
                size_bytes: 147_951_465,
                expected_sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"
                    .to_string(),
                local_path: dir.join("ggml-base.bin"),
                version: "1.0.0".to_string(),
            },
        );

        registry.insert(
            ModelId::RvmMobileNetV3,
            ModelEntry {
                id: ModelId::RvmMobileNetV3,
                display_name: "RVM MobileNetV3".to_string(),
                filename: "rvm-mobilenetv3.onnx".to_string(),
                description: "Robust Video Matting ONNX model for real-time Auto Cutout."
                    .to_string(),
                size_bytes: 15_014_584,
                expected_sha256: "d4c05e8623d9594b72e96b67d7584ef4f94d851f71e5078f84d60c617f9c1be3"
                    .to_string(),
                local_path: dir.join("rvm-mobilenetv3.onnx"),
                version: "1.0.6".to_string(),
            },
        );

        Self {
            models_dir: dir,
            registry,
        }
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    /// Inserts or updates a model manifest entry (e.g. from a signed remote manifest update).
    pub fn register_entry(&mut self, mut entry: ModelEntry) {
        entry.local_path = self.models_dir.join(&entry.filename);
        self.registry.insert(entry.id.clone(), entry);
    }

    /// Retrieves a registered model entry.
    pub fn get_entry(&self, model_id: &ModelId) -> Option<&ModelEntry> {
        self.registry.get(model_id)
    }

    /// Lists all registered models paired with their current verification status.
    pub fn list_models(&self) -> Vec<(ModelEntry, ModelStatus)> {
        let mut items: Vec<_> = self
            .registry
            .values()
            .cloned()
            .map(|entry| {
                let status = self.check_entry_status(&entry);
                (entry, status)
            })
            .collect();
        items.sort_by(|a, b| a.0.id.as_str().cmp(b.0.id.as_str()));
        items
    }

    /// Checks whether a model is installed locally and matches its expected SHA-256 digest.
    pub fn status(&self, model_id: &ModelId) -> MediaResult<ModelStatus> {
        let entry = self
            .registry
            .get(model_id)
            .ok_or_else(|| MediaError::ModelNotFound(model_id.as_str().to_string()))?;
        Ok(self.check_entry_status(entry))
    }

    fn check_entry_status(&self, entry: &ModelEntry) -> ModelStatus {
        if !entry.local_path.exists() {
            return ModelStatus::NotInstalled;
        }
        let Ok(meta) = fs::metadata(&entry.local_path) else {
            return ModelStatus::Corrupted {
                path: entry.local_path.clone(),
                reason: "unable to read file metadata".to_string(),
            };
        };
        if !meta.is_file() {
            return ModelStatus::Corrupted {
                path: entry.local_path.clone(),
                reason: "path is not a regular file".to_string(),
            };
        }
        match verify_model_file(&entry.local_path, &entry.expected_sha256) {
            Ok(_) => ModelStatus::Installed {
                path: entry.local_path.clone(),
                size_bytes: meta.len(),
            },
            Err(err) => ModelStatus::Corrupted {
                path: entry.local_path.clone(),
                reason: err.to_string(),
            },
        }
    }

    /// Safely imports a model file from an offline user-selected path into `models_dir`.
    /// Rejects path traversal, non-file inputs, and SHA-256 mismatches before atomic install.
    pub fn import_offline_model(&self, src: &Path, model_id: &ModelId) -> MediaResult<PathBuf> {
        validate_safe_path(src)?;
        let entry = self
            .registry
            .get(model_id)
            .ok_or_else(|| MediaError::ModelNotFound(model_id.as_str().to_string()))?;

        validate_safe_filename(&entry.filename)?;

        let meta = fs::metadata(src)?;
        if !meta.is_file() {
            return Err(MediaError::InvalidPath(format!(
                "source model path is not a regular file: {}",
                src.display()
            )));
        }

        // Verify digest before copying into managed model directory.
        verify_model_file(src, &entry.expected_sha256)?;

        fs::create_dir_all(&self.models_dir)?;
        let dest = self.models_dir.join(&entry.filename);
        let tmp_dest = self.models_dir.join(format!("{}.tmp", entry.filename));

        if let Err(err) = copy_file_streaming(src, &tmp_dest) {
            if let Err(rm_err) = fs::remove_file(&tmp_dest) {
                if rm_err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "[MEDIA] Failed to clean temp model '{}': {rm_err}",
                        tmp_dest.display()
                    );
                }
            }
            return Err(err);
        }

        // Re-verify staged file to guard against concurrent mutation.
        if let Err(err) = verify_model_file(&tmp_dest, &entry.expected_sha256) {
            if let Err(rm_err) = fs::remove_file(&tmp_dest) {
                if rm_err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "[MEDIA] Failed to clean temp model '{}': {rm_err}",
                        tmp_dest.display()
                    );
                }
            }
            return Err(err);
        }

        fs::rename(&tmp_dest, &dest)?;
        Ok(dest)
    }

    /// Removes an installed model file if present. Returns `true` if a file was deleted.
    pub fn remove_model(&self, model_id: &ModelId) -> MediaResult<bool> {
        let entry = self
            .registry
            .get(model_id)
            .ok_or_else(|| MediaError::ModelNotFound(model_id.as_str().to_string()))?;
        if entry.local_path.exists() {
            fs::remove_file(&entry.local_path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Computes the lowercase hex SHA-256 digest of a file using streaming 64 KiB reads.
pub fn compute_sha256_file(path: &Path) -> MediaResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Computes the lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn compute_sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Verifies that `path` matches `expected_sha256` (case-insensitive 64-char hex).
pub fn verify_model_file(path: &Path, expected_sha256: &str) -> MediaResult<String> {
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(MediaError::InvalidFormat(
            "expected SHA-256 digest must be 64 hexadecimal characters".into(),
        ));
    }
    let actual = compute_sha256_file(path)?;
    if !constant_time_eq(actual.as_bytes(), expected.as_bytes()) {
        return Err(MediaError::ChecksumMismatch { expected, actual });
    }
    Ok(actual)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn validate_safe_path(path: &Path) -> MediaResult<()> {
    let raw = path.to_string_lossy();
    if raw.is_empty() || raw.contains('\0') {
        return Err(MediaError::InvalidPath("path is empty or contains null byte".into()));
    }
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(MediaError::InvalidPath(format!(
                "path traversal ('..') rejected: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn validate_safe_filename(name: &str) -> MediaResult<()> {
    if name.is_empty()
        || name.contains('\0')
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return Err(MediaError::InvalidPath(format!(
            "unsafe target model filename: '{name}'"
        )));
    }
    Ok(())
}

fn copy_file_streaming(src: &Path, dst: &Path) -> MediaResult<()> {
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = [0u8; 65_536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
    }
    writer.flush()?;
    Ok(())
}

/// Grayscale foreground alpha mask (`0` = background, `255` = foreground).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlphaMask {
    pub width: u32,
    pub height: u32,
    pub pts_us: i64,
    pub data: Vec<u8>,
}

impl AlphaMask {
    pub fn new(width: u32, height: u32, pts_us: i64, data: Vec<u8>) -> MediaResult<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| MediaError::InvalidFrame("alpha mask dimensions overflow".into()))?;
        if data.len() != expected {
            return Err(MediaError::InvalidFrame(format!(
                "expected {expected} alpha bytes, got {}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pts_us,
            data,
        })
    }

    /// Applies this alpha mask onto a matching `VideoFrame`, returning an `Rgba8` cutout frame.
    pub fn apply_to_frame(&self, frame: &VideoFrame) -> MediaResult<VideoFrame> {
        let mut rgba = frame.to_rgba8()?;
        if rgba.width != self.width || rgba.height != self.height {
            return Err(MediaError::InvalidFrame(
                "alpha mask dimensions do not match video frame".into(),
            ));
        }
        for (i, &alpha) in self.data.iter().enumerate() {
            rgba.data[i * 4 + 3] = alpha;
        }
        Ok(rgba)
    }
}

/// Trait implemented by Auto Cutout segmentation backends (ONNX RVM or fallback).
pub trait SegmentationBackend: Send + Sync {
    fn name(&self) -> &str;
    fn segment_frame(&self, frame: &VideoFrame) -> MediaResult<AlphaMask>;
}

/// Thread-safe LRU + optional disk persistence cache for Auto Cutout alpha masks.
pub struct MaskCache {
    lru: Mutex<LruCache<(String, i64), Arc<AlphaMask>>>,
    disk_dir: Option<PathBuf>,
}

impl MaskCache {
    pub fn new(max_entries: usize, disk_dir: Option<PathBuf>) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).unwrap_or(NonZeroUsize::MIN);
        Self {
            lru: Mutex::new(LruCache::new(cap)),
            disk_dir,
        }
    }

    pub fn get(&self, media_id: &str, pts_us: i64) -> Option<Arc<AlphaMask>> {
        let key = (media_id.to_string(), pts_us);
        if let Some(hit) = self.lru.lock().get(&key) {
            return Some(Arc::clone(hit));
        }
        let dir = self.disk_dir.as_ref()?;
        let path = Self::disk_path(dir, media_id, pts_us).ok()?;
        let bytes = fs::read(path).ok()?;
        let mask: AlphaMask = serde_json::from_slice(&bytes).ok()?;
        let arc = Arc::new(mask);
        self.lru.lock().put(key, Arc::clone(&arc));
        Some(arc)
    }

    pub fn insert(&self, media_id: &str, mask: AlphaMask) -> MediaResult<Arc<AlphaMask>> {
        let key = (media_id.to_string(), mask.pts_us);
        let arc = Arc::new(mask);
        if let Some(dir) = &self.disk_dir {
            fs::create_dir_all(dir)?;
            let path = Self::disk_path(dir, media_id, arc.pts_us)?;
            let encoded = serde_json::to_vec(&*arc)?;
            fs::write(path, encoded)?;
        }
        self.lru.lock().put(key, Arc::clone(&arc));
        Ok(arc)
    }

    pub fn clear(&self) {
        self.lru.lock().clear();
    }

    fn disk_path(dir: &Path, media_id: &str, pts_us: i64) -> MediaResult<PathBuf> {
        validate_safe_filename(media_id)?;
        Ok(dir.join(format!("{media_id}_{pts_us}.mask.json")))
    }
}

/// Edge-aware chroma/luma fallback segmenter usable without neural network weights.
///
/// Estimates background color from image border pixels, scores foreground distance in RGB+luma
/// space, boosts boundaries using gradient magnitude, and feathers transitions softly.
pub struct EdgeAwareFallbackSegmenter {
    pub chroma_threshold: f32,
    pub softness: f32,
}

impl Default for EdgeAwareFallbackSegmenter {
    fn default() -> Self {
        Self {
            chroma_threshold: 0.16,
            softness: 0.12,
        }
    }
}

impl SegmentationBackend for EdgeAwareFallbackSegmenter {
    fn name(&self) -> &str {
        "edge-aware-fallback"
    }

    fn segment_frame(&self, frame: &VideoFrame) -> MediaResult<AlphaMask> {
        let rgba = frame.to_rgba8()?;
        let w = rgba.width as usize;
        let h = rgba.height as usize;

        // Estimate average border background color.
        let mut bg = [0.0f32; 3];
        let mut count = 0.0f32;
        for x in 0..w {
            for y in [0usize, h.saturating_sub(1)] {
                let idx = (y * w + x) * 4;
                bg[0] += rgba.data[idx] as f32 / 255.0;
                bg[1] += rgba.data[idx + 1] as f32 / 255.0;
                bg[2] += rgba.data[idx + 2] as f32 / 255.0;
                count += 1.0;
            }
        }
        for y in 1..h.saturating_sub(1) {
            for x in [0usize, w.saturating_sub(1)] {
                let idx = (y * w + x) * 4;
                bg[0] += rgba.data[idx] as f32 / 255.0;
                bg[1] += rgba.data[idx + 1] as f32 / 255.0;
                bg[2] += rgba.data[idx + 2] as f32 / 255.0;
                count += 1.0;
            }
        }
        if count > 0.0 {
            bg[0] /= count;
            bg[1] /= count;
            bg[2] /= count;
        }
        let bg_luma = 0.2126 * bg[0] + 0.7152 * bg[1] + 0.0722 * bg[2];

        let mut luma = vec![0.0f32; w * h];
        for (px, dst) in rgba.data.as_chunks::<4>().0.iter().zip(luma.iter_mut()) {
            let r = px[0] as f32 / 255.0;
            let g = px[1] as f32 / 255.0;
            let b = px[2] as f32 / 255.0;
            *dst = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        }

        let mut alpha = vec![0u8; w * h];
        let low = self.chroma_threshold;
        let high = (self.chroma_threshold + self.softness.max(0.01)).max(low + 0.01);

        for y in 0..h {
            for x in 0..w {
                let p = y * w + x;
                let idx = p * 4;
                let r = rgba.data[idx] as f32 / 255.0;
                let g = rgba.data[idx + 1] as f32 / 255.0;
                let b = rgba.data[idx + 2] as f32 / 255.0;

                let dr = r - bg[0];
                let dg = g - bg[1];
                let db = b - bg[2];
                let color_dist = (dr * dr + dg * dg + db * db).sqrt() / 3.0f32.sqrt();
                let luma_dist = (luma[p] - bg_luma).abs();

                // Simple gradient magnitude for edge awareness
                let lx = if x + 1 < w {
                    (luma[y * w + x + 1] - luma[p]).abs()
                } else {
                    0.0
                };
                let ly = if y + 1 < h {
                    (luma[(y + 1) * w + x] - luma[p]).abs()
                } else {
                    0.0
                };
                let edge_boost = (lx + ly).min(0.25) * 0.5;

                let score = color_dist * 0.75 + luma_dist * 0.25 + edge_boost;
                let matte = smoothstep(low, high, score);
                alpha[p] = (matte.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }

        AlphaMask::new(rgba.width, rgba.height, rgba.pts_us, alpha)
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Word-level timed transcript token produced by a [`TranscriptionBackend`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptWord {
    pub text: String,
    pub start_us: i64,
    pub end_us: i64,
    pub confidence: f32,
}

/// A single SubRip (`.srt`) subtitle cue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub index: usize,
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

/// Trait implemented by Auto Subtitles transcription engines (e.g. Whisper).
pub trait TranscriptionBackend: Send + Sync {
    fn name(&self) -> &str;
    fn transcribe(
        &self,
        audio: &AudioBuffer,
        language: Option<&str>,
    ) -> MediaResult<Vec<TranscriptWord>>;
}

/// Splits timed words into readable subtitle cues respecting UTF-8 character count and max duration.
pub fn split_words_into_cues(
    words: &[TranscriptWord],
    max_chars_per_cue: usize,
    max_duration_us: i64,
) -> Vec<SubtitleCue> {
    let max_chars = max_chars_per_cue.max(1);
    let max_dur = max_duration_us.max(1);

    let mut cues = Vec::new();
    let mut current_words: Vec<&str> = Vec::new();
    let mut current_chars = 0usize;
    let mut cue_start = 0i64;
    let mut cue_end = 0i64;

    for word in words {
        let token = word.text.trim();
        if token.is_empty() {
            continue;
        }
        let token_chars = token.chars().count();

        if current_words.is_empty() {
            cue_start = word.start_us.max(0);
            cue_end = word.end_us.max(cue_start);
            current_words.push(token);
            current_chars = token_chars;
            continue;
        }

        let candidate_chars = current_chars + 1 + token_chars;
        let candidate_dur = word.end_us.max(cue_start).saturating_sub(cue_start);

        if candidate_chars > max_chars || candidate_dur > max_dur {
            cues.push(SubtitleCue {
                index: cues.len() + 1,
                start_us: cue_start,
                end_us: cue_end,
                text: current_words.join(" "),
            });
            current_words.clear();
            cue_start = word.start_us.max(0);
            cue_end = word.end_us.max(cue_start);
            current_words.push(token);
            current_chars = token_chars;
        } else {
            current_words.push(token);
            current_chars = candidate_chars;
            cue_end = word.end_us.max(cue_end);
        }
    }

    if !current_words.is_empty() {
        cues.push(SubtitleCue {
            index: cues.len() + 1,
            start_us: cue_start,
            end_us: cue_end,
            text: current_words.join(" "),
        });
    }

    cues
}

/// Formats microseconds as SubRip timestamp `HH:MM:SS,mmm`.
pub fn format_srt_timestamp(time_us: i64) -> String {
    let clamped_ms = (time_us.max(0) / 1_000) as u64;
    let millis = clamped_ms % 1_000;
    let total_secs = clamped_ms / 1_000;
    let secs = total_secs % 60;
    let total_mins = total_secs / 60;
    let mins = total_mins % 60;
    let hours = total_mins / 60;
    format!("{hours:02}:{mins:02}:{secs:02},{millis:03}")
}

/// Strictly parses a SubRip timestamp (`HH:MM:SS,mmm`) into microseconds.
pub fn parse_srt_timestamp(input: &str) -> MediaResult<i64> {
    let s = input.trim();
    let (hms, ms_str) = s.split_once(',').ok_or_else(|| MediaError::InvalidSrt {
        line: 0,
        reason: format!("timestamp '{s}' missing ',' millisecond separator"),
    })?;
    if ms_str.len() != 3 || !ms_str.chars().all(|c| c.is_ascii_digit()) {
        return Err(MediaError::InvalidSrt {
            line: 0,
            reason: format!("timestamp '{s}' has invalid milliseconds '{ms_str}'"),
        });
    }

    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.len() != 2 || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(MediaError::InvalidSrt {
            line: 0,
            reason: format!("timestamp '{s}' must match HH:MM:SS,mmm"),
        });
    }

    let hours: i64 = parts[0].parse().map_err(|_| MediaError::InvalidSrt {
        line: 0,
        reason: format!("invalid hours in '{s}'"),
    })?;
    let mins: i64 = parts[1].parse().map_err(|_| MediaError::InvalidSrt {
        line: 0,
        reason: format!("invalid minutes in '{s}'"),
    })?;
    let secs: i64 = parts[2].parse().map_err(|_| MediaError::InvalidSrt {
        line: 0,
        reason: format!("invalid seconds in '{s}'"),
    })?;
    let millis: i64 = ms_str.parse().map_err(|_| MediaError::InvalidSrt {
        line: 0,
        reason: format!("invalid millis in '{s}'"),
    })?;

    if mins >= 60 || secs >= 60 || millis >= 1000 {
        return Err(MediaError::InvalidSrt {
            line: 0,
            reason: format!("timestamp '{s}' component out of range"),
        });
    }

    Ok(((hours * 3_600 + mins * 60 + secs) * 1_000 + millis) * 1_000)
}

/// Parses a full SubRip (`.srt`) document supporting UTF-8 text, CRLF/LF, BOM, and multiline cues.
pub fn parse_srt(input: &str) -> MediaResult<Vec<SubtitleCue>> {
    let cleaned = input.strip_prefix('\u{feff}').unwrap_or(input);
    let lines: Vec<&str> = cleaned.lines().collect();
    let mut cues = Vec::new();
    let mut idx = 0usize;

    while idx < lines.len() {
        // Skip empty lines between cues.
        while idx < lines.len() && lines[idx].trim().is_empty() {
            idx += 1;
        }
        if idx >= lines.len() {
            break;
        }

        let cue_start_line = idx + 1;
        let index_str = lines[idx].trim();
        let cue_index: usize = index_str.parse().map_err(|_| MediaError::InvalidSrt {
            line: cue_start_line,
            reason: format!("expected numeric cue index, got '{index_str}'"),
        })?;
        idx += 1;

        if idx >= lines.len() {
            return Err(MediaError::InvalidSrt {
                line: cue_start_line,
                reason: "unexpected EOF after cue index".into(),
            });
        }

        let time_line_no = idx + 1;
        let time_line = lines[idx].trim();
        let (start_str, end_str) =
            time_line
                .split_once("-->")
                .ok_or_else(|| MediaError::InvalidSrt {
                    line: time_line_no,
                    reason: format!("expected '-->' timestamp separator, got '{time_line}'"),
                })?;

        let start_us = parse_srt_timestamp(start_str).map_err(|e| match e {
            MediaError::InvalidSrt { reason, .. } => MediaError::InvalidSrt {
                line: time_line_no,
                reason,
            },
            other => other,
        })?;
        let end_us = parse_srt_timestamp(end_str).map_err(|e| match e {
            MediaError::InvalidSrt { reason, .. } => MediaError::InvalidSrt {
                line: time_line_no,
                reason,
            },
            other => other,
        })?;

        if end_us < start_us {
            return Err(MediaError::InvalidSrt {
                line: time_line_no,
                reason: "cue end timestamp precedes start timestamp".into(),
            });
        }
        idx += 1;

        let mut text_lines = Vec::new();
        while idx < lines.len() && !lines[idx].trim().is_empty() {
            text_lines.push(lines[idx].trim_end_matches('\r'));
            idx += 1;
        }

        cues.push(SubtitleCue {
            index: cue_index,
            start_us,
            end_us,
            text: text_lines.join("\n"),
        });
    }

    Ok(cues)
}

/// Serializes subtitle cues into canonical SubRip (`.srt`) format with 1-based cue indices.
pub fn serialize_srt(cues: &[SubtitleCue]) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let start = format_srt_timestamp(cue.start_us);
        let end = format_srt_timestamp(cue.end_us);
        out.push_str(&format!("{}\n{} --> {}\n{}\n", i + 1, start, end, cue.text));
    }
    out
}

/// Reads and parses an `.srt` file from disk.
pub fn parse_srt_file(path: &Path) -> MediaResult<Vec<SubtitleCue>> {
    let content = fs::read_to_string(path)?;
    parse_srt(&content)
}

/// Serializes and writes cues to an `.srt` file on disk.
pub fn write_srt_file(path: &Path, cues: &[SubtitleCue]) -> MediaResult<()> {
    let content = serialize_srt(cues);
    fs::write(path, content)?;
    Ok(())
}
