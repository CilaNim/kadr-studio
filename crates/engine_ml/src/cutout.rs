use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{MlError, MlResult};

const MAX_EXPAND_RADIUS_PX: usize = 8;
const MAX_FEATHER_RADIUS_PX: usize = 12;
const CACHE_SUBDIR: &str = "cutout_cache";
const MANIFEST_FILENAME: &str = "manifest.json";

/// Hardware acceleration provider selection for ONNX Runtime cutout inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionProvider {
    Auto,
    Cpu,
    Nnapi,
    CoreMl,
}

/// Non-destructive Auto Cutout mask controls.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CutoutParams {
    pub enabled: bool,
    /// Edge feather amount in `0.0..=1.0` (up to 12 px Gaussian-approx blur).
    pub feather: f32,
    /// Morphological mask expansion/contraction in `-1.0..=1.0` (up to ±8 px).
    pub expand: f32,
    /// When true, swaps foreground and background (`255 - alpha`).
    pub invert: bool,
}

impl Default for CutoutParams {
    fn default() -> Self {
        Self {
            enabled: false,
            feather: 0.1,
            expand: 0.0,
            invert: false,
        }
    }
}

impl CutoutParams {
    /// Clamps numeric fields to valid ranges (`feather` in `[0, 1]`, `expand` in `[-1, 1]`).
    pub fn clamped(self) -> Self {
        Self {
            enabled: self.enabled,
            feather: if self.feather.is_finite() {
                self.feather.clamp(0.0, 1.0)
            } else {
                0.0
            },
            expand: if self.expand.is_finite() {
                self.expand.clamp(-1.0, 1.0)
            } else {
                0.0
            },
            invert: self.invert,
        }
    }
}

/// Progress update emitted while processing a clip's cutout frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutoutProgress {
    pub fraction: f32,
    pub frame_index: usize,
    pub total_frames: usize,
    pub cached_hit: bool,
}

/// Single-channel 8-bit (`R8`) alpha mask frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutoutMaskFrame {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl CutoutMaskFrame {
    /// Creates a validated R8 mask frame ensuring `alpha.len() == width * height`.
    pub fn new(width: u32, height: u32, alpha: Vec<u8>) -> MlResult<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| MlError::InvalidParameter("mask dimensions overflow".to_string()))?;
        if alpha.len() != expected {
            return Err(MlError::InvalidParameter(format!(
                "mask length {} does not match {}x{} ({expected})",
                alpha.len(),
                width,
                height
            )));
        }
        Ok(Self {
            width,
            height,
            alpha,
        })
    }

    /// Counts pixels whose alpha value is greater than or equal to `threshold`.
    pub fn foreground_pixel_count(&self, threshold: u8) -> usize {
        self.alpha.iter().filter(|&&a| a >= threshold).count()
    }

    /// Returns mean alpha value in `[0.0, 255.0]`.
    pub fn mean_alpha(&self) -> f32 {
        if self.alpha.is_empty() {
            return 0.0;
        }
        let sum: u64 = self.alpha.iter().map(|&a| a as u64).sum();
        sum as f32 / self.alpha.len() as f32
    }
}

/// Metadata stored alongside cached `.r8` masks inside `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutoutCacheManifest {
    pub clip_id: String,
    pub segment_key: String,
    pub source_in_us: i64,
    pub source_out_us: i64,
    pub width: u32,
    pub height: u32,
    pub model_id: String,
    pub frame_count: usize,
}

/// Computes a deterministic cache key hash for a clip segment and model configuration.
pub fn segment_hash(
    clip_id: &str,
    source_in_us: i64,
    source_out_us: i64,
    width: u32,
    height: u32,
    model_id: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(clip_id.as_bytes());
    hasher.update(b"|");
    hasher.update(source_in_us.to_le_bytes());
    hasher.update(source_out_us.to_le_bytes());
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(b"|");
    hasher.update(model_id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    digest[..32].to_string()
}

fn validate_key(key: &str) -> MlResult<()> {
    if key.is_empty() || key == "." || key == ".." {
        return Err(MlError::PathTraversal(format!("invalid cache key: '{key}'")));
    }
    if key.contains('/') || key.contains('\\') || key.contains(':') || key.contains('\0') {
        return Err(MlError::PathTraversal(format!(
            "unsafe characters in cache key: '{key}'"
        )));
    }
    let mut comps = Path::new(key).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(MlError::PathTraversal(format!(
            "cache key must be a single path segment: '{key}'"
        ))),
    }
}

fn dir_size_bytes(path: &Path) -> MlResult<u64> {
    if !path.exists() {
        return Ok(0);
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_dir() {
            total += dir_size_bytes(&entry.path())?;
        } else if meta.is_file() {
            total += meta.len();
        }
    }
    Ok(total)
}

/// Persistent disk cache storing raw R8 alpha masks under `<cache_dir>/cutout_cache/<key>/`.
#[derive(Debug, Clone)]
pub struct CutoutDiskCache {
    root_dir: PathBuf,
}

impl CutoutDiskCache {
    /// Creates or opens a cutout disk cache under `<cache_dir>/cutout_cache`.
    pub fn new(cache_dir: impl Into<PathBuf>) -> MlResult<Self> {
        let root_dir = cache_dir.into().join(CACHE_SUBDIR);
        fs::create_dir_all(&root_dir)?;
        Ok(Self { root_dir })
    }

    /// Returns the root directory (`<cache_dir>/cutout_cache`).
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns the directory for a specific `segment_key`.
    pub fn key_dir(&self, key: &str) -> MlResult<PathBuf> {
        validate_key(key)?;
        Ok(self.root_dir.join(key))
    }

    fn frame_path(&self, key: &str, frame_index: usize) -> MlResult<PathBuf> {
        Ok(self.key_dir(key)?.join(format!("frame_{frame_index}.r8")))
    }

    /// Reads a cached raw R8 mask frame if present and matching expected dimensions.
    pub fn get_frame(
        &self,
        key: &str,
        frame_index: usize,
        expected_width: u32,
        expected_height: u32,
    ) -> MlResult<Option<CutoutMaskFrame>> {
        let path = self.frame_path(key, frame_index)?;
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(&path)?;
        let expected_len = (expected_width as usize)
            .checked_mul(expected_height as usize)
            .ok_or_else(|| MlError::InvalidParameter("mask dimensions overflow".to_string()))?;
        if bytes.len() != expected_len {
            tracing::warn!(
                key = %key,
                frame_index,
                actual = bytes.len(),
                expected = expected_len,
                "discarding mismatched cutout cache frame"
            );
            let _ = fs::remove_file(&path);
            return Ok(None);
        }
        Ok(Some(CutoutMaskFrame {
            width: expected_width,
            height: expected_height,
            alpha: bytes,
        }))
    }

    /// Atomically writes a raw R8 mask frame and updates `manifest.json`.
    pub fn put_frame(
        &self,
        key: &str,
        manifest: &CutoutCacheManifest,
        frame_index: usize,
        mask: &CutoutMaskFrame,
    ) -> MlResult<PathBuf> {
        let dir = self.key_dir(key)?;
        fs::create_dir_all(&dir)?;

        let final_path = dir.join(format!("frame_{frame_index}.r8"));
        let tmp_path = dir.join(format!("frame_{frame_index}.r8.tmp"));
        fs::write(&tmp_path, &mask.alpha)?;
        match fs::rename(&tmp_path, &final_path) {
            Ok(()) => {}
            Err(e) => {
                if final_path.exists() {
                    fs::remove_file(&final_path)?;
                    fs::rename(&tmp_path, &final_path)?;
                } else {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(MlError::Io(e));
                }
            }
        }

        let mut updated = manifest.clone();
        updated.segment_key = key.to_string();
        updated.frame_count = updated.frame_count.max(frame_index + 1);
        if let Some(existing) = self.read_manifest(key)? {
            updated.frame_count = updated.frame_count.max(existing.frame_count);
        }
        self.write_manifest(key, &updated)?;
        Ok(final_path)
    }

    /// Writes `manifest.json` for `key`.
    pub fn write_manifest(&self, key: &str, manifest: &CutoutCacheManifest) -> MlResult<()> {
        let dir = self.key_dir(key)?;
        fs::create_dir_all(&dir)?;
        let path = dir.join(MANIFEST_FILENAME);
        let tmp = dir.join("manifest.json.tmp");
        let bytes = serde_json::to_vec_pretty(manifest)?;
        fs::write(&tmp, bytes)?;
        match fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            Err(e) => {
                if path.exists() {
                    fs::remove_file(&path)?;
                    fs::rename(&tmp, &path)?;
                    Ok(())
                } else {
                    let _ = fs::remove_file(&tmp);
                    Err(MlError::Io(e))
                }
            }
        }
    }

    /// Reads `manifest.json` for `key`, if present.
    pub fn read_manifest(&self, key: &str) -> MlResult<Option<CutoutCacheManifest>> {
        let path = self.key_dir(key)?.join(MANIFEST_FILENAME);
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(path)?;
        let manifest: CutoutCacheManifest = serde_json::from_slice(&bytes)?;
        Ok(Some(manifest))
    }

    /// Invalidates all cached segment directories belonging to `clip_id`, returning freed bytes.
    pub fn invalidate_clip(&self, clip_id: &str) -> MlResult<u64> {
        if !self.root_dir.exists() {
            return Ok(0);
        }
        let mut freed = 0u64;
        for entry in fs::read_dir(&self.root_dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join(MANIFEST_FILENAME);
            if !manifest_path.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&manifest_path) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_slice::<CutoutCacheManifest>(&bytes) else {
                continue;
            };
            if manifest.clip_id == clip_id {
                freed += dir_size_bytes(&path)?;
                fs::remove_dir_all(&path)?;
            }
        }
        Ok(freed)
    }

    /// Deletes all cached cutout masks and returns freed bytes.
    pub fn clear_all(&self) -> MlResult<u64> {
        if !self.root_dir.exists() {
            return Ok(0);
        }
        let freed = dir_size_bytes(&self.root_dir)?;
        fs::remove_dir_all(&self.root_dir)?;
        fs::create_dir_all(&self.root_dir)?;
        Ok(freed)
    }

    /// Returns total disk usage of the cutout cache directory in bytes.
    pub fn disk_usage_bytes(&self) -> MlResult<u64> {
        dir_size_bytes(&self.root_dir)
    }
}

/// Applies real morphological `expand` (dilation/erosion), separable box-blur `feather`,
/// and `invert` post-processing to an R8 alpha mask.
///
/// When `params.enabled` is `false`, returns an unmodified clone of `mask`.
pub fn postprocess_alpha_mask(mask: &CutoutMaskFrame, params: &CutoutParams) -> CutoutMaskFrame {
    let p = params.clamped();
    if !p.enabled || mask.width == 0 || mask.height == 0 {
        return mask.clone();
    }

    let w = mask.width as usize;
    let h = mask.height as usize;
    let Some(expected) = w.checked_mul(h) else {
        return mask.clone();
    };
    if mask.alpha.len() < expected {
        return mask.clone();
    }
    let mut data = mask.alpha.clone();

    // 1. Morphological expand/contract (up to ±8 px separable structuring element).
    if p.expand.abs() > f32::EPSILON {
        let radius = (p.expand.abs() * MAX_EXPAND_RADIUS_PX as f32).round() as usize;
        if radius > 0 {
            data = morph_separable(&data, w, h, radius, p.expand > 0.0);
        } else {
            // Sub-pixel expand shift for very small slider values.
            let shift = (p.expand * 24.0).round() as i32;
            for a in &mut data {
                *a = (*a as i32 + shift).clamp(0, 255) as u8;
            }
        }
    }

    // 2. Separable 3-pass box blur (Gaussian approximation) up to 12 px radius.
    if p.feather > f32::EPSILON {
        let radius = (p.feather * MAX_FEATHER_RADIUS_PX as f32).round() as usize;
        if radius > 0 {
            // 3 passes approximate a Gaussian kernel smoothly without ringing.
            let pass_r = radius.div_ceil(2);
            for _ in 0..3 {
                data = box_blur_separable(&data, w, h, pass_r.max(1));
            }
        }
    }

    // 3. Optional inversion.
    if p.invert {
        for a in &mut data {
            *a = 255 - *a;
        }
    }

    CutoutMaskFrame {
        width: mask.width,
        height: mask.height,
        alpha: data,
    }
}

fn morph_separable(src: &[u8], w: usize, h: usize, radius: usize, dilate: bool) -> Vec<u8> {
    let mut horiz = vec![0u8; w * h];
    let mut out = vec![0u8; w * h];

    // Horizontal pass.
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let mut acc = src[row + x0];
            for &v in &src[row + x0 + 1..=row + x1] {
                acc = if dilate { acc.max(v) } else { acc.min(v) };
            }
            horiz[row + x] = acc;
        }
    }

    // Vertical pass.
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        for x in 0..w {
            let mut acc = horiz[y0 * w + x];
            for ky in (y0 + 1)..=y1 {
                let v = horiz[ky * w + x];
                acc = if dilate { acc.max(v) } else { acc.min(v) };
            }
            out[y * w + x] = acc;
        }
    }

    out
}

fn box_blur_separable(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let mut horiz = vec![0u8; w * h];
    let mut out = vec![0u8; w * h];

    // Horizontal pass with clamped edge bounds.
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let mut sum = 0u32;
            let count = (x1 - x0 + 1) as u32;
            for &v in &src[row + x0..=row + x1] {
                sum += v as u32;
            }
            horiz[row + x] = ((sum + count / 2) / count) as u8;
        }
    }

    // Vertical pass with clamped edge bounds.
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        let count = (y1 - y0 + 1) as u32;
        for x in 0..w {
            let mut sum = 0u32;
            for ky in y0..=y1 {
                sum += horiz[ky * w + x] as u32;
            }
            out[y * w + x] = ((sum + count / 2) / count) as u8;
        }
    }

    out
}

/// Auto Cutout engine wrapping ONNX Runtime (`ort`) when compiled with `--features ort-native`
/// and a deterministic border-color + edge-salience matte estimator otherwise.
pub struct AutoCutoutEngine {
    cache: CutoutDiskCache,
    provider: ExecutionProvider,
    inference_runs: AtomicUsize,
}

impl AutoCutoutEngine {
    /// Creates an Auto Cutout engine backed by a disk mask cache under `<cache_dir>/cutout_cache`.
    pub fn new(cache_dir: impl Into<PathBuf>, provider: ExecutionProvider) -> MlResult<Self> {
        let cache = CutoutDiskCache::new(cache_dir)?;
        Ok(Self {
            cache,
            provider,
            inference_runs: AtomicUsize::new(0),
        })
    }

    /// Returns the configured execution provider preference.
    pub fn provider(&self) -> ExecutionProvider {
        self.provider
    }

    /// Returns `true` when compiled with native ONNX Runtime (`ort`) inference support.
    pub fn is_native_enabled() -> bool {
        cfg!(feature = "ort-native")
    }

    /// Returns a reference to the persistent disk mask cache.
    pub fn cache(&self) -> &CutoutDiskCache {
        &self.cache
    }

    /// Returns the total number of non-cached frame inference executions performed by this instance.
    pub fn inference_count(&self) -> usize {
        self.inference_runs.load(Ordering::Acquire)
    }

    /// Segments a single RGBA8 frame into a raw (pre-postprocess) R8 alpha mask.
    pub fn segment_rgba_frame(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
        model_path: Option<&Path>,
    ) -> MlResult<CutoutMaskFrame> {
        let expected_rgba = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| MlError::InvalidParameter("RGBA buffer dimensions overflow".to_string()))?;
        if rgba.len() != expected_rgba {
            return Err(MlError::InvalidParameter(format!(
                "RGBA buffer length {} does not match {}x{}x4 ({expected_rgba})",
                rgba.len(),
                width,
                height
            )));
        }

        self.inference_runs.fetch_add(1, Ordering::AcqRel);

        #[cfg(feature = "ort-native")]
        {
            if let Some(path) = model_path {
                return run_ort_native(self.provider, width, height, rgba, path);
            }
        }
        let _ = model_path;

        Ok(fallback_salience_matte(width, height, rgba))
    }

    /// Processes a sequence of RGBA8 frames for a clip segment using the persistent disk cache.
    ///
    /// Raw masks are cached per frame so repeated playback, export, or adjustments to
    /// `feather` / `expand` / `invert` NEVER re-run inference.
    #[allow(clippy::too_many_arguments)]
    pub fn process_clip_frames<F>(
        &self,
        clip_id: &str,
        source_in_us: i64,
        source_out_us: i64,
        width: u32,
        height: u32,
        model_id: &str,
        model_path: Option<&Path>,
        frames_rgba: &[&[u8]],
        params: &CutoutParams,
        cancel: &Arc<AtomicBool>,
        mut on_progress: F,
    ) -> MlResult<Vec<CutoutMaskFrame>>
    where
        F: FnMut(CutoutProgress),
    {
        if source_out_us < source_in_us {
            return Err(MlError::InvalidParameter(format!(
                "source_out_us ({source_out_us}) must be >= source_in_us ({source_in_us})"
            )));
        }

        let key = segment_hash(clip_id, source_in_us, source_out_us, width, height, model_id);
        let manifest = CutoutCacheManifest {
            clip_id: clip_id.to_string(),
            segment_key: key.clone(),
            source_in_us,
            source_out_us,
            width,
            height,
            model_id: model_id.to_string(),
            frame_count: frames_rgba.len(),
        };

        let total = frames_rgba.len();
        let mut results = Vec::with_capacity(total);

        for (idx, frame_rgba) in frames_rgba.iter().enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err(MlError::Cancelled);
            }

            let (raw_mask, cached_hit) =
                if let Some(hit) = self.cache.get_frame(&key, idx, width, height)? {
                    (hit, true)
                } else {
                    let computed = self.segment_rgba_frame(width, height, frame_rgba, model_path)?;
                    self.cache.put_frame(&key, &manifest, idx, &computed)?;
                    (computed, false)
                };

            let processed = postprocess_alpha_mask(&raw_mask, params);
            results.push(processed);

            on_progress(CutoutProgress {
                fraction: (idx + 1) as f32 / total.max(1) as f32,
                frame_index: idx,
                total_frames: total,
                cached_hit,
            });
        }

        Ok(results)
    }
}

/// Pure-Rust border-color distance + Sobel edge salience matte estimator.
fn fallback_salience_matte(width: u32, height: u32, rgba: &[u8]) -> CutoutMaskFrame {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return CutoutMaskFrame {
            width,
            height,
            alpha: Vec::new(),
        };
    }

    // 1. Sample border pixels to model background color.
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut count = 0u64;
    for y in 0..h {
        for x in 0..w {
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                let p = (y * w + x) * 4;
                sum_r += rgba[p] as f64;
                sum_g += rgba[p + 1] as f64;
                sum_b += rgba[p + 2] as f64;
                count += 1;
            }
        }
    }
    let inv = 1.0 / count.max(1) as f64;
    let bg_r = (sum_r * inv) as f32;
    let bg_g = (sum_g * inv) as f32;
    let bg_b = (sum_b * inv) as f32;

    // 2. Precompute luminance for lightweight edge salience.
    let mut luma = vec![0.0f32; w * h];
    for (i, l) in luma.iter_mut().enumerate() {
        let p = i * 4;
        *l = 0.299 * rgba[p] as f32 + 0.587 * rgba[p + 1] as f32 + 0.114 * rgba[p + 2] as f32;
    }

    // 3. Combine perceptual color distance from border background + edge salience + gentle center prior.
    let mut alpha = vec![0u8; w * h];
    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;
    let max_dist = (cx * cx + cy * cy).sqrt().max(1.0);

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let p = idx * 4;
            let dr = rgba[p] as f32 - bg_r;
            let dg = rgba[p + 1] as f32 - bg_g;
            let db = rgba[p + 2] as f32 - bg_b;
            let color_dist = (0.30 * dr * dr + 0.59 * dg * dg + 0.11 * db * db).sqrt() / 255.0;

            let xl = x.saturating_sub(1);
            let xr = (x + 1).min(w - 1);
            let yt = y.saturating_sub(1);
            let yb = (y + 1).min(h - 1);
            let gx = luma[y * w + xr] - luma[y * w + xl];
            let gy = luma[yb * w + x] - luma[yt * w + x];
            let edge = ((gx * gx + gy * gy).sqrt() / 255.0).clamp(0.0, 1.0);

            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let norm_r = (dx * dx + dy * dy).sqrt() / max_dist;
            let center_prior = (1.0 - norm_r * 0.65).clamp(0.25, 1.0);

            let score = (color_dist * 3.8 + edge * 0.65) * center_prior;
            let mapped = ((score - 0.18) / 0.35).clamp(0.0, 1.0);
            alpha[idx] = (mapped * 255.0).round() as u8;
        }
    }

    let smoothed = box_blur_separable(&alpha, w, h, 1);
    CutoutMaskFrame {
        width,
        height,
        alpha: smoothed,
    }
}

#[cfg(feature = "ort-native")]
fn run_ort_native(
    provider: ExecutionProvider,
    width: u32,
    height: u32,
    rgba: &[u8],
    model_path: &Path,
) -> MlResult<CutoutMaskFrame> {
    use ort::{session::Session, value::Tensor};

    #[allow(unused_mut)]
    let mut builder = Session::builder()
        .map_err(|e| MlError::Inference(format!("failed to create ORT session builder: {e}")))?;

    // Register hardware acceleration execution provider when feature-enabled; CPU fallback is always active.
    match provider {
        #[cfg(feature = "ort-nnapi")]
        ExecutionProvider::Nnapi | ExecutionProvider::Auto => {
            builder = builder
                .with_execution_providers([ort::ep::NNAPI::default().build()])
                .map_err(|e| MlError::Inference(format!("failed to configure NNAPI EP: {e}")))?;
        }
        #[cfg(feature = "ort-coreml")]
        ExecutionProvider::CoreMl | ExecutionProvider::Auto => {
            builder = builder
                .with_execution_providers([ort::ep::CoreML::default().build()])
                .map_err(|e| MlError::Inference(format!("failed to configure CoreML EP: {e}")))?;
        }
        _ => {}
    }

    let mut session = builder
        .commit_from_file(model_path)
        .map_err(|e| MlError::Inference(format!("failed to load ONNX model: {e}")))?;

    let w = width as usize;
    let h = height as usize;
    let plane = w * h;
    let mut chw = vec![0.0f32; 3 * plane];
    for i in 0..plane {
        let p = i * 4;
        chw[i] = rgba[p] as f32 / 255.0;
        chw[plane + i] = rgba[p + 1] as f32 / 255.0;
        chw[2 * plane + i] = rgba[p + 2] as f32 / 255.0;
    }

    let input_tensor = Tensor::from_array(([1_usize, 3, h, w], chw.into_boxed_slice()))
        .map_err(|e| MlError::Inference(format!("failed to construct ORT input tensor: {e}")))?;

    let outputs = session
        .run(ort::inputs![input_tensor].map_err(|e| {
            MlError::Inference(format!("failed to bind ORT input tensors: {e}"))
        })?)
        .map_err(|e| MlError::Inference(format!("ORT inference failed: {e}")))?;

    if outputs.len() == 0 {
        return Err(MlError::Inference("ORT model returned zero outputs".to_string()));
    }

    let (_shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| MlError::Inference(format!("failed to extract alpha tensor: {e}")))?;

    let mut alpha = vec![0u8; plane];
    for (dst, &val) in alpha.iter_mut().zip(data.iter()) {
        *dst = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Ok(CutoutMaskFrame {
        width,
        height,
        alpha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kadr_ml_cutout_{tag}_{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn make_synthetic_subject_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let p = ((y * w + x) * 4) as usize;
                let inside = x >= w / 3 && x < (2 * w) / 3 && y >= h / 4 && y < (3 * h) / 4;
                if inside {
                    // Warm foreground subject.
                    rgba[p] = 235;
                    rgba[p + 1] = 80;
                    rgba[p + 2] = 60;
                } else {
                    // Green-ish uniform background.
                    rgba[p] = 25;
                    rgba[p + 1] = 175;
                    rgba[p + 2] = 45;
                }
                rgba[p + 3] = 255;
            }
        }
        rgba
    }

    fn make_square_mask(w: u32, h: u32, pad: u32) -> CutoutMaskFrame {
        let mut alpha = vec![0u8; (w * h) as usize];
        for y in pad..(h - pad) {
            for x in pad..(w - pad) {
                alpha[(y * w + x) as usize] = 255;
            }
        }
        CutoutMaskFrame {
            width: w,
            height: h,
            alpha,
        }
    }

    #[test]
    fn disk_cache_hits_skip_inference_completely() {
        let dir = temp_dir("cache_hit");
        let engine = AutoCutoutEngine::new(&dir, ExecutionProvider::Auto).expect("engine");
        let frame1 = make_synthetic_subject_rgba(32, 32);
        let frame2 = make_synthetic_subject_rgba(32, 32);
        let frames: Vec<&[u8]> = vec![&frame1, &frame2];
        let params = CutoutParams {
            enabled: true,
            feather: 0.1,
            expand: 0.0,
            invert: false,
        };
        let cancel = Arc::new(AtomicBool::new(false));

        let mut first_hits = Vec::new();
        let masks1 = engine
            .process_clip_frames(
                "clip-1",
                0,
                1_000_000,
                32,
                32,
                "rvm-mobilenetv3",
                None,
                &frames,
                &params,
                &cancel,
                |p| first_hits.push(p.cached_hit),
            )
            .expect("first pass");

        assert_eq!(masks1.len(), 2);
        assert_eq!(first_hits, vec![false, false]);
        assert_eq!(engine.inference_count(), 2);
        assert!(engine.cache().disk_usage_bytes().expect("usage") >= 32 * 32 * 2);

        // Subject center should have higher alpha than border background.
        assert!(masks1[0].alpha[16 * 32 + 16] > masks1[0].alpha[0]);

        // Second pass with different postprocess params must STILL hit cache and skip inference!
        let params2 = CutoutParams {
            enabled: true,
            feather: 0.3,
            expand: 0.25,
            invert: true,
        };
        let mut second_hits = Vec::new();
        let _masks2 = engine
            .process_clip_frames(
                "clip-1",
                0,
                1_000_000,
                32,
                32,
                "rvm-mobilenetv3",
                None,
                &frames,
                &params2,
                &cancel,
                |p| second_hits.push(p.cached_hit),
            )
            .expect("second pass");

        assert_eq!(second_hits, vec![true, true]);
        assert_eq!(engine.inference_count(), 2);

        let freed = engine.cache().invalidate_clip("clip-1").expect("invalidate");
        assert!(freed > 0);
        assert_eq!(engine.cache().disk_usage_bytes().expect("after"), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn expand_grows_and_contracts_mask_area() {
        let base = make_square_mask(48, 48, 16);
        let base_area = base.foreground_pixel_count(128);

        let dilated = postprocess_alpha_mask(
            &base,
            &CutoutParams {
                enabled: true,
                feather: 0.0,
                expand: 0.5,
                invert: false,
            },
        );
        let eroded = postprocess_alpha_mask(
            &base,
            &CutoutParams {
                enabled: true,
                feather: 0.0,
                expand: -0.5,
                invert: false,
            },
        );

        assert!(dilated.foreground_pixel_count(128) > base_area);
        assert!(eroded.foreground_pixel_count(128) < base_area);
    }

    #[test]
    fn feather_softens_hard_step_edge() {
        let base = make_square_mask(48, 48, 16);
        let hard_mid_values = base.alpha.iter().filter(|&&a| a > 0 && a < 255).count();
        assert_eq!(hard_mid_values, 0);

        let feathered = postprocess_alpha_mask(
            &base,
            &CutoutParams {
                enabled: true,
                feather: 0.6,
                expand: 0.0,
                invert: false,
            },
        );
        let soft_mid_values = feathered
            .alpha
            .iter()
            .filter(|&&a| a > 0 && a < 255)
            .count();
        assert!(soft_mid_values > 0);
    }

    #[test]
    fn invert_flips_zero_and_255() {
        let base = make_square_mask(16, 16, 4);
        let inverted = postprocess_alpha_mask(
            &base,
            &CutoutParams {
                enabled: true,
                feather: 0.0,
                expand: 0.0,
                invert: true,
            },
        );
        for (a, b) in base.alpha.iter().zip(inverted.alpha.iter()) {
            assert_eq!(*a + *b, 255);
        }
    }

    #[test]
    fn postprocess_short_alpha_buffer_does_not_panic() {
        let malformed = CutoutMaskFrame {
            width: 16,
            height: 16,
            alpha: vec![255; 4],
        };
        let out = postprocess_alpha_mask(
            &malformed,
            &CutoutParams {
                enabled: true,
                feather: 0.5,
                expand: 0.5,
                invert: true,
            },
        );
        assert_eq!(out, malformed);
    }
}
