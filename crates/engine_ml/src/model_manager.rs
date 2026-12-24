use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use parking_lot::RwLock;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{MlError, MlResult};

const IO_BUF_SIZE: usize = 64 * 1024;
const PARTIAL_EXTENSION: &str = "part";

/// Supported on-demand ML model kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MlModelKind {
    WhisperTiny,
    WhisperBase,
    WhisperSmall,
    RvmMobileNetV3,
    SelfieSegmentation,
    AutoMontageScorer,
}

/// Metadata entry describing an on-demand downloadable ML model.
///
/// Weights are always stored inside the app cache directory, never bundled inside the binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MlModelSpec {
    pub id: String,
    pub name: String,
    pub kind: MlModelKind,
    pub filename: String,
    pub url: String,
    /// Optional expected lowercase SHA-256 hex digest (64 chars). When non-empty it is strictly verified.
    pub sha256: String,
    pub expected_bytes: u64,
    pub description_ru: String,
    pub description_en: String,
    pub min_ram_mb: u32,
}

/// Download progress update emitted during [`ModelManager::download_model`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub model_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub fraction: f32,
    pub resumed_from_bytes: u64,
}

/// Disk status for a single registered model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledModelInfo {
    pub id: String,
    pub kind: MlModelKind,
    pub path: PathBuf,
    pub bytes: u64,
    pub partial_bytes: u64,
    pub installed: bool,
}

/// Aggregate disk usage across all registered ML models in the cache directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStorageUsage {
    pub total_bytes: u64,
    pub installed_models: Vec<InstalledModelInfo>,
}

/// Returns the default registry of on-demand ML models for Kadr Studio.
pub fn default_model_registry() -> Vec<MlModelSpec> {
    vec![
        MlModelSpec {
            id: "whisper-tiny".to_string(),
            name: "Whisper Tiny".to_string(),
            kind: MlModelKind::WhisperTiny,
            filename: "ggml-tiny.bin".to_string(),
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 77_691_713,
            description_ru: "Быстрая модель субтитров (~75 МБ) для черновой расшифровки RU/EN."
                .to_string(),
            description_en: "Fast subtitle model (~75 MB) for quick RU/EN transcription."
                .to_string(),
            min_ram_mb: 384,
        },
        MlModelSpec {
            id: "whisper-base".to_string(),
            name: "Whisper Base".to_string(),
            kind: MlModelKind::WhisperBase,
            filename: "ggml-base.bin".to_string(),
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 147_951_465,
            description_ru:
                "Сбалансированная модель субтитров (~142 МБ) с улучшенной точностью RU/EN."
                    .to_string(),
            description_en: "Balanced subtitle model (~142 MB) with stronger RU/EN accuracy."
                .to_string(),
            min_ram_mb: 512,
        },
        MlModelSpec {
            id: "whisper-small".to_string(),
            name: "Whisper Small".to_string(),
            kind: MlModelKind::WhisperSmall,
            filename: "ggml-small.bin".to_string(),
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 487_601_967,
            description_ru:
                "Высокоточная модель субтитров (~466 МБ) для сложных записей и акцентов."
                    .to_string(),
            description_en:
                "High-accuracy subtitle model (~466 MB) for noisy speech and accents."
                    .to_string(),
            min_ram_mb: 1024,
        },
        MlModelSpec {
            id: "rvm-mobilenetv3".to_string(),
            name: "RVM Auto Cutout (MobileNetV3)".to_string(),
            kind: MlModelKind::RvmMobileNetV3,
            filename: "rvm_mobilenetv3_fp32.onnx".to_string(),
            url: "https://github.com/PeterL1n/RobustVideoMatting/releases/download/v1.0.0/rvm_mobilenetv3_fp32.onnx"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 15_129_238,
            description_ru:
                "Модель автоматического вырезания объекта с временной стабильностью (~15 МБ)."
                    .to_string(),
            description_en:
                "Temporally consistent video matting model for auto cutout (~15 MB)."
                    .to_string(),
            min_ram_mb: 512,
        },
        MlModelSpec {
            id: "selfie-segmentation".to_string(),
            name: "Selfie Segmentation".to_string(),
            kind: MlModelKind::SelfieSegmentation,
            filename: "selfie_segmentation.onnx".to_string(),
            url: "https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter/float16/latest/selfie_segmenter.tflite"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 4_194_304,
            description_ru:
                "Сверхлёгкая модель сегментации портретов (~4 МБ) для слабых устройств."
                    .to_string(),
            description_en:
                "Ultra-light portrait segmentation model (~4 MB) for low-end devices."
                    .to_string(),
            min_ram_mb: 256,
        },
        MlModelSpec {
            id: "automontage-scorer-int8".to_string(),
            name: "AutoMontage Scorer (INT8)".to_string(),
            kind: MlModelKind::AutoMontageScorer,
            filename: "automontage_scorer_int8.onnx".to_string(),
            url: "https://github.com/CilaNim/kadr-studio/releases/latest/download/automontage_scorer_int8.onnx"
                .to_string(),
            sha256: String::new(),
            expected_bytes: 8_388_608,
            description_ru:
                "Компактная INT8-модель оценки удачных фрагментов для ИИ-автомонтажа (~8 МБ)."
                    .to_string(),
            description_en:
                "Compact INT8 segment-scoring model for on-device AI auto-montage (~8 MB)."
                    .to_string(),
            min_ram_mb: 256,
        },
    ]
}

/// Computes the lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn compute_sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Computes the lowercase hex SHA-256 digest of a file using streaming reads.
pub fn compute_sha256_file(path: &Path) -> MlResult<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; IO_BUF_SIZE];
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn validate_safe_token(token: &str, label: &str) -> MlResult<()> {
    if token.is_empty() || token == "." || token == ".." {
        return Err(MlError::PathTraversal(format!("invalid {label}: '{token}'")));
    }
    if token.contains('/')
        || token.contains('\\')
        || token.contains(':')
        || token.contains('\0')
        || token.contains("..")
    {
        return Err(MlError::PathTraversal(format!(
            "unsafe characters in {label}: '{token}'"
        )));
    }
    let mut comps = Path::new(token).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(MlError::PathTraversal(format!(
            "{label} must be a single normal path segment: '{token}'"
        ))),
    }
}

fn reject_parent_dir_traversal(path: &Path) -> MlResult<()> {
    if path.as_os_str().is_empty() {
        return Err(MlError::PathTraversal("path must not be empty".to_string()));
    }
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(MlError::PathTraversal(format!(
                "parent directory traversal '..' is not allowed: {:?}",
                path
            )));
        }
    }
    Ok(())
}

fn validate_http_url(url: &str) -> MlResult<()> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err(MlError::InvalidParameter(format!(
            "model URL must use http:// or https:// scheme: '{url}'"
        )))
    }
}

fn parse_content_range_total(header_value: &str) -> Option<u64> {
    // Format: "bytes start-end/total" or "bytes */total"
    let slash = header_value.rfind('/')?;
    let total_part = header_value[slash + 1..].trim();
    if total_part == "*" {
        return None;
    }
    total_part.parse::<u64>().ok()
}

fn verify_sha256_expected(expected: &str, actual: &str) -> MlResult<()> {
    let trimmed = expected.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(MlError::InvalidParameter(format!(
            "expected SHA-256 must be 64 hex chars, got '{trimmed}'"
        )));
    }
    if actual != normalized {
        return Err(MlError::ChecksumMismatch {
            expected: normalized,
            actual: actual.to_string(),
        });
    }
    Ok(())
}

fn feed_existing_file_into_hasher(path: &Path, hasher: &mut Sha256) -> MlResult<u64> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
    let mut buf = vec![0u8; IO_BUF_SIZE];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total += read as u64;
    }
    Ok(total)
}

fn replace_file_atomic(src_part: &Path, dst_final: &Path) -> MlResult<()> {
    match fs::rename(src_part, dst_final) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            if dst_final.exists() {
                fs::remove_file(dst_final)?;
                fs::rename(src_part, dst_final)?;
                Ok(())
            } else {
                Err(MlError::Io(rename_err))
            }
        }
    }
}

/// Manages on-demand downloading, resuming, checksum verification, local import,
/// disk usage tracking, and deletion of ML weights inside the app cache directory.
pub struct ModelManager {
    cache_dir: PathBuf,
    registry: RwLock<BTreeMap<String, MlModelSpec>>,
    client: reqwest::Client,
}

impl ModelManager {
    /// Creates a new manager rooted at `cache_dir` using the default Kadr Studio model registry.
    pub fn new(cache_dir: impl Into<PathBuf>) -> MlResult<Self> {
        Self::with_registry(cache_dir, default_model_registry())
    }

    /// Creates a new manager rooted at `cache_dir` with a custom list of model specifications.
    pub fn with_registry(
        cache_dir: impl Into<PathBuf>,
        specs: Vec<MlModelSpec>,
    ) -> MlResult<Self> {
        let cache_dir = cache_dir.into();
        fs::create_dir_all(&cache_dir)?;

        let mut map = BTreeMap::new();
        for spec in specs {
            validate_safe_token(&spec.id, "model_id")?;
            validate_safe_token(&spec.filename, "filename")?;
            map.insert(spec.id.clone(), spec);
        }

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| MlError::Http(format!("failed to initialize HTTP client: {e}")))?;

        Ok(Self {
            cache_dir,
            registry: RwLock::new(map),
            client,
        })
    }

    /// Returns the cache directory holding downloaded weights and `.part` files.
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Returns all registered model specs sorted by model id.
    pub fn list_models(&self) -> Vec<MlModelSpec> {
        self.registry.read().values().cloned().collect()
    }

    /// Looks up a single model spec by id.
    pub fn get_spec(&self, model_id: &str) -> MlResult<MlModelSpec> {
        validate_safe_token(model_id, "model_id")?;
        self.registry
            .read()
            .get(model_id)
            .cloned()
            .ok_or_else(|| MlError::ModelNotFound(model_id.to_string()))
    }

    /// Registers or updates a model specification after validating path safety.
    pub fn register_spec(&self, spec: MlModelSpec) -> MlResult<()> {
        validate_safe_token(&spec.id, "model_id")?;
        validate_safe_token(&spec.filename, "filename")?;
        self.registry.write().insert(spec.id.clone(), spec);
        Ok(())
    }

    /// Computes the destination path for a registered model inside `cache_dir`.
    pub fn model_path(&self, model_id: &str) -> MlResult<PathBuf> {
        let spec = self.get_spec(model_id)?;
        Ok(self.cache_dir.join(&spec.filename))
    }

    /// Computes the resumable `.part` temporary path for a registered model.
    pub fn partial_path(&self, model_id: &str) -> MlResult<PathBuf> {
        let spec = self.get_spec(model_id)?;
        Ok(self
            .cache_dir
            .join(format!("{}.{PARTIAL_EXTENSION}", spec.filename)))
    }

    /// Returns the installed model path if present on disk, or [`MlError::ModelNotInstalled`].
    pub fn installed_model_path(&self, model_id: &str) -> MlResult<PathBuf> {
        let path = self.model_path(model_id)?;
        if path.is_file() {
            Ok(path)
        } else {
            Err(MlError::ModelNotInstalled(model_id.to_string()))
        }
    }

    /// Checks whether the model file is currently installed in `cache_dir`.
    pub fn is_installed(&self, model_id: &str) -> MlResult<bool> {
        Ok(self.model_path(model_id)?.is_file())
    }

    /// Returns the current byte length of an incomplete `.part` download (0 if absent).
    pub fn partial_size(&self, model_id: &str) -> MlResult<u64> {
        let part = self.partial_path(model_id)?;
        if part.is_file() {
            Ok(fs::metadata(part)?.len())
        } else {
            Ok(0)
        }
    }

    /// Removes any incomplete `.part` file for `model_id` and returns the freed bytes.
    pub fn discard_partial(&self, model_id: &str) -> MlResult<u64> {
        let part = self.partial_path(model_id)?;
        if part.is_file() {
            let len = fs::metadata(&part)?.len();
            fs::remove_file(&part)?;
            Ok(len)
        } else {
            Ok(0)
        }
    }

    /// Downloads a model asynchronously over HTTP/HTTPS with `Range` resume support (`.part`),
    /// streaming SHA-256 verification, safe cancellation (preserving `.part`), and atomic rename.
    pub async fn download_model<F>(
        &self,
        model_id: &str,
        cancel: Arc<AtomicBool>,
        mut on_progress: F,
    ) -> MlResult<PathBuf>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        let spec = self.get_spec(model_id)?;
        validate_http_url(&spec.url)?;
        fs::create_dir_all(&self.cache_dir)?;

        let final_path = self.cache_dir.join(&spec.filename);
        let part_path = self
            .cache_dir
            .join(format!("{}.{PARTIAL_EXTENSION}", spec.filename));

        if cancel.load(Ordering::Acquire) {
            return Err(MlError::Cancelled);
        }

        // Fast path: if already installed and passes checksum check, return immediately.
        if final_path.is_file() {
            let digest = compute_sha256_file(&final_path)?;
            if verify_sha256_expected(&spec.sha256, &digest).is_ok() {
                let bytes = fs::metadata(&final_path)?.len();
                on_progress(DownloadProgress {
                    model_id: spec.id.clone(),
                    downloaded_bytes: bytes,
                    total_bytes: bytes,
                    fraction: 1.0,
                    resumed_from_bytes: bytes,
                });
                return Ok(final_path);
            }
            tracing::warn!(model_id = %spec.id, "existing model failed checksum; re-downloading");
            fs::remove_file(&final_path)?;
        }

        let existing_bytes = if part_path.is_file() {
            fs::metadata(&part_path)?.len()
        } else {
            0
        };

        let mut request = self.client.get(&spec.url);
        if existing_bytes > 0 {
            request = request.header(RANGE, format!("bytes={existing_bytes}-"));
        }

        let response = request.send().await?;
        let status = response.status();

        // Handle 416 Range Not Satisfiable (often means .part already matches full remote file).
        if status == StatusCode::RANGE_NOT_SATISFIABLE && existing_bytes > 0 {
            let actual = compute_sha256_file(&part_path)?;
            match verify_sha256_expected(&spec.sha256, &actual) {
                Ok(()) => {
                    replace_file_atomic(&part_path, &final_path)?;
                    let bytes = fs::metadata(&final_path)?.len();
                    on_progress(DownloadProgress {
                        model_id: spec.id.clone(),
                        downloaded_bytes: bytes,
                        total_bytes: bytes,
                        fraction: 1.0,
                        resumed_from_bytes: existing_bytes,
                    });
                    return Ok(final_path);
                }
                Err(err) => {
                    let _ = fs::remove_file(&part_path);
                    return Err(err);
                }
            }
        }

        if status != StatusCode::OK && status != StatusCode::PARTIAL_CONTENT {
            return Err(MlError::Http(format!(
                "unexpected HTTP status {status} for model '{}'",
                spec.id
            )));
        }

        let is_resumed = status == StatusCode::PARTIAL_CONTENT && existing_bytes > 0;
        let resumed_from_bytes = if is_resumed { existing_bytes } else { 0 };

        let content_length = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let content_range_total = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total);

        let total_bytes = if is_resumed {
            content_range_total
                .or_else(|| content_length.map(|len| resumed_from_bytes + len))
                .unwrap_or(spec.expected_bytes)
        } else {
            content_length.unwrap_or(spec.expected_bytes)
        };

        let mut hasher = Sha256::new();
        let (mut file, mut downloaded_bytes) = if is_resumed {
            let hashed_prefix = feed_existing_file_into_hasher(&part_path, &mut hasher)?;
            let f = OpenOptions::new().create(true).append(true).open(&part_path)?;
            (f, hashed_prefix)
        } else {
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)?;
            (f, 0u64)
        };

        if total_bytes > 0 {
            on_progress(DownloadProgress {
                model_id: spec.id.clone(),
                downloaded_bytes,
                total_bytes,
                fraction: (downloaded_bytes as f32 / total_bytes as f32).clamp(0.0, 1.0),
                resumed_from_bytes,
            });
        }

        let mut stream = response.bytes_stream();
        while let Some(chunk_result) = stream.next().await {
            if cancel.load(Ordering::Acquire) {
                file.flush()?;
                file.sync_data()?;
                return Err(MlError::Cancelled);
            }

            let chunk = chunk_result?;
            if chunk.is_empty() {
                continue;
            }
            file.write_all(&chunk)?;
            hasher.update(&chunk);
            downloaded_bytes += chunk.len() as u64;

            let denom = total_bytes.max(downloaded_bytes).max(1);
            on_progress(DownloadProgress {
                model_id: spec.id.clone(),
                downloaded_bytes,
                total_bytes: total_bytes.max(downloaded_bytes),
                fraction: (downloaded_bytes as f32 / denom as f32).clamp(0.0, 1.0),
                resumed_from_bytes,
            });

            if cancel.load(Ordering::Acquire) {
                file.flush()?;
                file.sync_data()?;
                return Err(MlError::Cancelled);
            }
        }

        file.flush()?;
        file.sync_data()?;
        drop(file);

        let actual_sha256 = hex::encode(hasher.finalize());
        if let Err(err) = verify_sha256_expected(&spec.sha256, &actual_sha256) {
            let _ = fs::remove_file(&part_path);
            return Err(err);
        }

        replace_file_atomic(&part_path, &final_path)?;

        on_progress(DownloadProgress {
            model_id: spec.id.clone(),
            downloaded_bytes,
            total_bytes: downloaded_bytes,
            fraction: 1.0,
            resumed_from_bytes,
        });

        Ok(final_path)
    }

    /// Imports a local model file into `cache_dir` after rejecting path traversal
    /// and verifying its SHA-256 digest when specified.
    pub fn import_local_model(&self, src: &Path, model_id: &str) -> MlResult<PathBuf> {
        let spec = self.get_spec(model_id)?;
        reject_parent_dir_traversal(src)?;

        let canonical_src = fs::canonicalize(src)?;
        let metadata = fs::metadata(&canonical_src)?;
        if !metadata.is_file() {
            return Err(MlError::InvalidParameter(format!(
                "source model path is not a regular file: {:?}",
                src
            )));
        }

        let actual_sha256 = compute_sha256_file(&canonical_src)?;
        verify_sha256_expected(&spec.sha256, &actual_sha256)?;

        fs::create_dir_all(&self.cache_dir)?;
        let final_path = self.cache_dir.join(&spec.filename);
        let temp_path = self
            .cache_dir
            .join(format!("{}.import.{PARTIAL_EXTENSION}", spec.filename));

        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, File::open(&canonical_src)?);
        let mut writer = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp_path)?;
        let mut copy_hasher = Sha256::new();
        let mut buf = vec![0u8; IO_BUF_SIZE];
        loop {
            let read = reader.read(&mut buf)?;
            if read == 0 {
                break;
            }
            writer.write_all(&buf[..read])?;
            copy_hasher.update(&buf[..read]);
        }
        writer.flush()?;
        writer.sync_data()?;
        drop(writer);

        let copied_digest = hex::encode(copy_hasher.finalize());
        if copied_digest != actual_sha256 {
            let _ = fs::remove_file(&temp_path);
            return Err(MlError::ChecksumMismatch {
                expected: actual_sha256,
                actual: copied_digest,
            });
        }

        replace_file_atomic(&temp_path, &final_path)?;
        Ok(final_path)
    }

    /// Verifies the installed model file against its registered SHA-256 checksum.
    pub fn verify_installed_model(&self, model_id: &str) -> MlResult<bool> {
        let spec = self.get_spec(model_id)?;
        let path = self.cache_dir.join(&spec.filename);
        if !path.is_file() {
            return Err(MlError::ModelNotInstalled(model_id.to_string()));
        }
        let actual = compute_sha256_file(&path)?;
        match verify_sha256_expected(&spec.sha256, &actual) {
            Ok(()) => Ok(true),
            Err(MlError::ChecksumMismatch { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Reports exact disk usage per registered model and total bytes occupied in `cache_dir`.
    pub fn storage_usage(&self) -> MlResult<ModelStorageUsage> {
        let specs = self.list_models();
        let mut installed_models = Vec::with_capacity(specs.len());
        let mut total_bytes = 0u64;

        for spec in specs {
            let path = self.cache_dir.join(&spec.filename);
            let part = self
                .cache_dir
                .join(format!("{}.{PARTIAL_EXTENSION}", spec.filename));

            let (installed, bytes) = if path.is_file() {
                (true, fs::metadata(&path)?.len())
            } else {
                (false, 0)
            };
            let partial_bytes = if part.is_file() {
                fs::metadata(&part)?.len()
            } else {
                0
            };

            total_bytes += bytes + partial_bytes;
            installed_models.push(InstalledModelInfo {
                id: spec.id,
                kind: spec.kind,
                path,
                bytes,
                partial_bytes,
                installed,
            });
        }

        Ok(ModelStorageUsage {
            total_bytes,
            installed_models,
        })
    }

    /// Deletes both the installed weights file and any `.part` file for `model_id`,
    /// returning the exact number of bytes freed from disk.
    pub fn delete_model(&self, model_id: &str) -> MlResult<u64> {
        let spec = self.get_spec(model_id)?;
        let path = self.cache_dir.join(&spec.filename);
        let part = self
            .cache_dir
            .join(format!("{}.{PARTIAL_EXTENSION}", spec.filename));

        let mut freed = 0u64;
        if path.is_file() {
            freed += fs::metadata(&path)?.len();
            fs::remove_file(&path)?;
        }
        if part.is_file() {
            freed += fs::metadata(&part)?.len();
            fs::remove_file(&part)?;
        }
        Ok(freed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kadr_ml_mm_{tag}_{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    async fn spawn_range_server(payload: Vec<u8>, support_range: bool) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let payload = payload.clone();
                hits_bg.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut req_buf = vec![0u8; 4096];
                    let Ok(n) = socket.read(&mut req_buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let mut start = 0usize;
                    let mut has_range = false;
                    for line in req.lines() {
                        let lower = line.to_ascii_lowercase();
                        if let Some(rest) = lower.strip_prefix("range: bytes=") {
                            if let Some(s) = rest.split('-').next() {
                                if let Ok(parsed) = s.trim().parse::<usize>() {
                                    start = parsed;
                                    has_range = true;
                                }
                            }
                        }
                    }

                    if support_range && has_range && start < payload.len() {
                        let slice = &payload[start..];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            start,
                            payload.len() - 1,
                            payload.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        for chunk in slice.chunks(8192) {
                            if socket.write_all(chunk).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(2)).await;
                        }
                    } else if support_range && has_range && start >= payload.len() {
                        let header = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            payload.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            payload.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        for chunk in payload.chunks(8192) {
                            if socket.write_all(chunk).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(2)).await;
                        }
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });

        (format!("http://{addr}/model.bin"), hits)
    }

    #[test]
    fn default_registry_lists_all_six_models() {
        let reg = default_model_registry();
        let ids: Vec<&str> = reg.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "whisper-tiny",
                "whisper-base",
                "whisper-small",
                "rvm-mobilenetv3",
                "selfie-segmentation",
                "automontage-scorer-int8",
            ]
        );
        for spec in reg {
            assert!(spec.expected_bytes > 0);
            assert!(!spec.description_ru.is_empty());
            assert!(!spec.description_en.is_empty());
            assert!(spec.min_ram_mb > 0);
        }
    }

    #[test]
    fn automontage_scorer_registry_import_verify_and_delete() {
        let dir = temp_dir("automontage_scorer");
        let src_dir = temp_dir("automontage_scorer_src");
        let payload = b"synthetic-automontage-scorer-int8-onnx".to_vec();
        let expected_sha = compute_sha256_bytes(&payload);
        let src_file = src_dir.join("automontage_scorer_int8.onnx");
        fs::write(&src_file, &payload).expect("write src");

        let mgr = ModelManager::new(&dir).expect("mgr");
        let mut spec = mgr
            .get_spec("automontage-scorer-int8")
            .expect("automontage scorer in default registry");
        assert_eq!(spec.kind, MlModelKind::AutoMontageScorer);
        assert_eq!(spec.filename, "automontage_scorer_int8.onnx");
        assert_eq!(spec.expected_bytes, 8_388_608);
        assert_eq!(spec.min_ram_mb, 256);
        assert_eq!(
            spec.url,
            "https://github.com/CilaNim/kadr-studio/releases/latest/download/automontage_scorer_int8.onnx"
        );

        // Configure exact SHA-256 and confirm mismatch rejection first.
        spec.sha256 = "a".repeat(64);
        mgr.register_spec(spec.clone()).expect("register bad sha");
        let err = mgr
            .import_local_model(&src_file, "automontage-scorer-int8")
            .unwrap_err();
        assert!(matches!(err, MlError::ChecksumMismatch { .. }));
        assert!(!mgr.is_installed("automontage-scorer-int8").expect("check"));

        // Register valid SHA-256, import, verify, and delete cleanly.
        spec.sha256 = expected_sha;
        spec.expected_bytes = payload.len() as u64;
        mgr.register_spec(spec).expect("register valid sha");

        let installed = mgr
            .import_local_model(&src_file, "automontage-scorer-int8")
            .expect("import");
        assert!(installed.is_file());
        assert!(mgr
            .verify_installed_model("automontage-scorer-int8")
            .expect("verify"));

        let usage = mgr.storage_usage().expect("usage");
        assert_eq!(usage.total_bytes, payload.len() as u64);

        let freed = mgr
            .delete_model("automontage-scorer-int8")
            .expect("delete");
        assert_eq!(freed, payload.len() as u64);
        assert!(!mgr.is_installed("automontage-scorer-int8").expect("gone"));
        assert_eq!(mgr.storage_usage().expect("after").total_bytes, 0);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn path_traversal_rejected_in_registry_and_import() {
        let dir = temp_dir("traversal");
        let bad_spec = MlModelSpec {
            id: "../evil".to_string(),
            name: "Bad".to_string(),
            kind: MlModelKind::SelfieSegmentation,
            filename: "ok.onnx".to_string(),
            url: "https://example.com/ok.onnx".to_string(),
            sha256: String::new(),
            expected_bytes: 10,
            description_ru: "bad".to_string(),
            description_en: "bad".to_string(),
            min_ram_mb: 128,
        };
        assert!(matches!(
            ModelManager::with_registry(&dir, vec![bad_spec]),
            Err(MlError::PathTraversal(_))
        ));

        let bad_file = MlModelSpec {
            id: "bad-file".to_string(),
            name: "Bad".to_string(),
            kind: MlModelKind::SelfieSegmentation,
            filename: "../escape.onnx".to_string(),
            url: "https://example.com/ok.onnx".to_string(),
            sha256: String::new(),
            expected_bytes: 10,
            description_ru: "bad".to_string(),
            description_en: "bad".to_string(),
            min_ram_mb: 128,
        };
        assert!(matches!(
            ModelManager::with_registry(&dir, vec![bad_file]),
            Err(MlError::PathTraversal(_))
        ));

        let mgr = ModelManager::new(&dir).expect("mgr");
        let err = mgr
            .import_local_model(Path::new("../secret.bin"), "whisper-tiny")
            .unwrap_err();
        assert!(matches!(err, MlError::PathTraversal(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_verify_storage_and_delete_roundtrip() {
        let dir = temp_dir("import");
        let src_dir = temp_dir("import_src");
        let data = b"kadr-studio-ml-weights-payload".to_vec();
        let sha = compute_sha256_bytes(&data);
        let src_file = src_dir.join("test.onnx");
        fs::write(&src_file, &data).expect("write src");

        let spec = MlModelSpec {
            id: "test-model".to_string(),
            name: "Test".to_string(),
            kind: MlModelKind::SelfieSegmentation,
            filename: "test.onnx".to_string(),
            url: "https://example.com/test.onnx".to_string(),
            sha256: sha.clone(),
            expected_bytes: data.len() as u64,
            description_ru: "Тест".to_string(),
            description_en: "Test".to_string(),
            min_ram_mb: 128,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");
        let imported = mgr
            .import_local_model(&src_file, "test-model")
            .expect("import");
        assert!(imported.is_file());
        assert!(mgr.verify_installed_model("test-model").expect("verify"));

        // Write a stray .part file to confirm delete removes both and reports combined bytes.
        let part = mgr.partial_path("test-model").expect("part");
        fs::write(&part, b"12345").expect("write part");

        let usage = mgr.storage_usage().expect("usage");
        assert_eq!(usage.total_bytes, data.len() as u64 + 5);
        assert_eq!(usage.installed_models.len(), 1);
        assert!(usage.installed_models[0].installed);
        assert_eq!(usage.installed_models[0].bytes, data.len() as u64);
        assert_eq!(usage.installed_models[0].partial_bytes, 5);

        let freed = mgr.delete_model("test-model").expect("delete");
        assert_eq!(freed, data.len() as u64 + 5);
        assert!(!mgr.is_installed("test-model").expect("check"));
        assert_eq!(mgr.storage_usage().expect("usage after").total_bytes, 0);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn import_rejects_checksum_mismatch() {
        let dir = temp_dir("mismatch");
        let src_dir = temp_dir("mismatch_src");
        let src_file = src_dir.join("bad.onnx");
        fs::write(&src_file, b"corrupted").expect("write");

        let spec = MlModelSpec {
            id: "bad-check".to_string(),
            name: "Bad".to_string(),
            kind: MlModelKind::RvmMobileNetV3,
            filename: "bad.onnx".to_string(),
            url: "https://example.com/bad.onnx".to_string(),
            sha256: "0".repeat(64),
            expected_bytes: 9,
            description_ru: "bad".to_string(),
            description_en: "bad".to_string(),
            min_ram_mb: 128,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");
        let err = mgr.import_local_model(&src_file, "bad-check").unwrap_err();
        assert!(matches!(err, MlError::ChecksumMismatch { .. }));
        assert!(!mgr.is_installed("bad-check").expect("check"));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[tokio::test]
    async fn download_resumes_from_part_with_206_and_verifies_sha256() {
        let dir = temp_dir("resume_206");
        let payload: Vec<u8> = (0..65_536u32).map(|i| (i % 251) as u8).collect();
        let sha = compute_sha256_bytes(&payload);
        let (url, _hits) = spawn_range_server(payload.clone(), true).await;

        let spec = MlModelSpec {
            id: "resumable".to_string(),
            name: "Resumable".to_string(),
            kind: MlModelKind::WhisperTiny,
            filename: "resumable.bin".to_string(),
            url,
            sha256: sha,
            expected_bytes: payload.len() as u64,
            description_ru: "Тест".to_string(),
            description_en: "Test".to_string(),
            min_ram_mb: 256,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");

        // Pre-seed first 20,000 bytes as an interrupted .part download.
        let part = mgr.partial_path("resumable").expect("part");
        fs::write(&part, &payload[..20_000]).expect("seed part");

        let mut seen_resumed = 0u64;
        let mut last_fraction = 0.0f32;
        let cancel = Arc::new(AtomicBool::new(false));
        let path = mgr
            .download_model("resumable", cancel, |p| {
                seen_resumed = seen_resumed.max(p.resumed_from_bytes);
                last_fraction = p.fraction;
            })
            .await
            .expect("download");

        assert_eq!(seen_resumed, 20_000);
        assert!((last_fraction - 1.0).abs() < 1e-4);
        assert!(!part.exists());
        assert_eq!(fs::read(path).expect("read"), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn download_restarts_cleanly_on_200_ok_when_server_ignores_range() {
        let dir = temp_dir("restart_200");
        let payload: Vec<u8> = (0..32_768u32).map(|i| ((i * 7) % 256) as u8).collect();
        let sha = compute_sha256_bytes(&payload);
        let (url, _hits) = spawn_range_server(payload.clone(), false).await;

        let spec = MlModelSpec {
            id: "no-range".to_string(),
            name: "NoRange".to_string(),
            kind: MlModelKind::SelfieSegmentation,
            filename: "no_range.onnx".to_string(),
            url,
            sha256: sha,
            expected_bytes: payload.len() as u64,
            description_ru: "Тест".to_string(),
            description_en: "Test".to_string(),
            min_ram_mb: 256,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");
        let part = mgr.partial_path("no-range").expect("part");
        fs::write(&part, b"stale-bytes-to-overwrite").expect("seed");

        let mut max_resumed = 0u64;
        let path = mgr
            .download_model("no-range", Arc::new(AtomicBool::new(false)), |p| {
                max_resumed = max_resumed.max(p.resumed_from_bytes);
            })
            .await
            .expect("download");

        assert_eq!(max_resumed, 0);
        assert_eq!(fs::read(path).expect("read"), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn download_cancel_preserves_part_for_resume() {
        let dir = temp_dir("cancel");
        let payload: Vec<u8> = (0..65_536u32).map(|i| (i % 199) as u8).collect();
        let sha = compute_sha256_bytes(&payload);
        let (url, _hits) = spawn_range_server(payload.clone(), true).await;

        let spec = MlModelSpec {
            id: "cancel-me".to_string(),
            name: "CancelMe".to_string(),
            kind: MlModelKind::WhisperBase,
            filename: "cancel.bin".to_string(),
            url,
            sha256: sha,
            expected_bytes: payload.len() as u64,
            description_ru: "Тест".to_string(),
            description_en: "Test".to_string(),
            min_ram_mb: 256,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = Arc::clone(&cancel);

        let err = mgr
            .download_model("cancel-me", cancel, move |p| {
                if p.downloaded_bytes > 0 {
                    cancel_trigger.store(true, Ordering::Release);
                }
            })
            .await
            .unwrap_err();

        assert!(matches!(err, MlError::Cancelled));
        let saved = mgr.partial_size("cancel-me").expect("partial size");
        assert!(saved > 0 && saved < payload.len() as u64);

        // Resume to completion.
        let mut resumed_from = 0u64;
        let path = mgr
            .download_model("cancel-me", Arc::new(AtomicBool::new(false)), |p| {
                resumed_from = resumed_from.max(p.resumed_from_bytes);
            })
            .await
            .expect("resume");
        assert_eq!(resumed_from, saved);
        assert_eq!(fs::read(path).expect("read"), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn download_checksum_mismatch_removes_part() {
        let dir = temp_dir("dl_mismatch");
        let payload = vec![42u8; 16_384];
        let (url, _hits) = spawn_range_server(payload, true).await;

        let spec = MlModelSpec {
            id: "bad-dl".to_string(),
            name: "BadDL".to_string(),
            kind: MlModelKind::RvmMobileNetV3,
            filename: "bad_dl.onnx".to_string(),
            url,
            sha256: "f".repeat(64),
            expected_bytes: 16_384,
            description_ru: "bad".to_string(),
            description_en: "bad".to_string(),
            min_ram_mb: 128,
        };
        let mgr = ModelManager::with_registry(&dir, vec![spec]).expect("mgr");
        let err = mgr
            .download_model("bad-dl", Arc::new(AtomicBool::new(false)), |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, MlError::ChecksumMismatch { .. }));
        assert_eq!(mgr.partial_size("bad-dl").expect("part"), 0);
        assert!(!mgr.is_installed("bad-dl").expect("installed"));

        let _ = fs::remove_dir_all(&dir);
    }
}
