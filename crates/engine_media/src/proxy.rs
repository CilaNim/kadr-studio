use std::collections::HashMap;
use std::path::{Path, PathBuf};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::codec::{SimpleMp4Muxer, VideoFrame};
use crate::error::{MediaError, MediaResult};

/// Purpose for which a media file path is being resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolveMode {
    /// Playback preview: prefers proxy if ready.
    Preview,
    /// Timeline scrubbing: prefers proxy if ready.
    Scrub,
    /// Final export: ALWAYS returns the original full-resolution source path.
    Export,
}

/// Target height preset for lightweight I-frame editing proxies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyResolution {
    P540,
    P720,
}

impl ProxyResolution {
    pub fn max_short_edge(self) -> u32 {
        match self {
            Self::P540 => 540,
            Self::P720 => 720,
        }
    }

    /// Computes aspect-preserving even `(width, height)` for the proxy target.
    pub fn target_dimensions(self, orig_width: u32, orig_height: u32) -> (u32, u32) {
        if orig_width == 0 || orig_height == 0 {
            return (0, 0);
        }
        let target_short = self.max_short_edge() as f64;
        let orig_short = orig_width.min(orig_height) as f64;
        if orig_short <= target_short {
            return (even_dim(orig_width), even_dim(orig_height));
        }
        let scale = target_short / orig_short;
        let w = even_dim((orig_width as f64 * scale).round() as u32);
        let h = even_dim((orig_height as f64 * scale).round() as u32);
        (w, h)
    }
}

fn even_dim(v: u32) -> u32 {
    let e = v & !1;
    e.max(2)
}

/// Policy deciding when sources are flagged for proxy generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyPolicy {
    /// Maximum short-edge dimension before triggering proxy generation (default: 1080).
    pub short_edge_threshold: u32,
    /// Maximum long-edge dimension before triggering proxy generation (default: 1920).
    pub long_edge_threshold: u32,
    /// Output resolution used for generated proxies.
    pub target_resolution: ProxyResolution,
}

impl Default for ProxyPolicy {
    fn default() -> Self {
        Self {
            short_edge_threshold: 1080,
            long_edge_threshold: 1920,
            target_resolution: ProxyResolution::P720,
        }
    }
}

impl ProxyPolicy {
    /// Returns `true` when source resolution strictly exceeds 1080p (handles landscape & portrait).
    pub fn needs_proxy(&self, width: u32, height: u32) -> bool {
        let short_edge = width.min(height);
        let long_edge = width.max(height);
        short_edge > self.short_edge_threshold || long_edge > self.long_edge_threshold
    }
}

/// Lifecycle state of an automatic editing proxy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProxyStatus {
    NotNeeded,
    Pending,
    Generating {
        progress: f32,
    },
    Ready {
        path: PathBuf,
        width: u32,
        height: u32,
    },
    Failed {
        reason: String,
    },
}

/// Metadata record tracked per registered media item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProxyRecord {
    pub media_id: String,
    pub original_path: PathBuf,
    pub original_width: u32,
    pub original_height: u32,
    pub status: ProxyStatus,
}

/// Automatic proxy manager ensuring > 1080p clips use 540p/720p proxies during editing
/// while exports ALWAYS resolve to the original full-resolution media path.
pub struct ProxyManager {
    proxy_dir: PathBuf,
    policy: ProxyPolicy,
    records: RwLock<HashMap<String, ProxyRecord>>,
}

impl ProxyManager {
    pub fn new(proxy_dir: impl Into<PathBuf>, policy: ProxyPolicy) -> Self {
        Self {
            proxy_dir: proxy_dir.into(),
            policy,
            records: RwLock::new(HashMap::new()),
        }
    }

    pub fn policy(&self) -> ProxyPolicy {
        self.policy
    }

    pub fn proxy_dir(&self) -> &Path {
        &self.proxy_dir
    }

    /// Returns `true` if a source with the given dimensions requires a proxy under the current policy.
    pub fn needs_proxy(&self, width: u32, height: u32) -> bool {
        self.policy.needs_proxy(width, height)
    }

    /// Registers a media source and automatically flags > 1080p files as `ProxyStatus::Pending`.
    pub fn register_source(
        &self,
        media_id: impl Into<String>,
        original_path: impl Into<PathBuf>,
        width: u32,
        height: u32,
    ) -> ProxyStatus {
        let id = media_id.into();
        let status = if self.policy.needs_proxy(width, height) {
            ProxyStatus::Pending
        } else {
            ProxyStatus::NotNeeded
        };
        let record = ProxyRecord {
            media_id: id.clone(),
            original_path: original_path.into(),
            original_width: width,
            original_height: height,
            status: status.clone(),
        };
        self.records.write().insert(id, record);
        status
    }

    /// Returns a snapshot of the proxy record for `media_id`.
    pub fn get_record(&self, media_id: &str) -> Option<ProxyRecord> {
        self.records.read().get(media_id).cloned()
    }

    /// Lists all media IDs currently waiting for proxy generation.
    pub fn pending_media_ids(&self) -> Vec<String> {
        self.records
            .read()
            .values()
            .filter(|r| matches!(r.status, ProxyStatus::Pending))
            .map(|r| r.media_id.clone())
            .collect()
    }

    /// Updates proxy generation progress clamped to `0.0..=1.0`.
    pub fn mark_generating(&self, media_id: &str, progress: f32) -> MediaResult<()> {
        let mut records = self.records.write();
        let rec = records
            .get_mut(media_id)
            .ok_or_else(|| MediaError::NotRegistered(media_id.to_string()))?;
        rec.status = ProxyStatus::Generating {
            progress: progress.clamp(0.0, 1.0),
        };
        Ok(())
    }

    /// Marks a proxy as ready with its file path and dimensions.
    pub fn mark_ready(
        &self,
        media_id: &str,
        proxy_path: impl Into<PathBuf>,
        width: u32,
        height: u32,
    ) -> MediaResult<()> {
        let mut records = self.records.write();
        let rec = records
            .get_mut(media_id)
            .ok_or_else(|| MediaError::NotRegistered(media_id.to_string()))?;
        rec.status = ProxyStatus::Ready {
            path: proxy_path.into(),
            width,
            height,
        };
        Ok(())
    }

    /// Marks proxy generation as failed.
    pub fn mark_failed(&self, media_id: &str, reason: impl Into<String>) -> MediaResult<()> {
        let mut records = self.records.write();
        let rec = records
            .get_mut(media_id)
            .ok_or_else(|| MediaError::NotRegistered(media_id.to_string()))?;
        rec.status = ProxyStatus::Failed {
            reason: reason.into(),
        };
        Ok(())
    }

    /// Generates a lightweight I-frame proxy MP4 container from supplied frames and marks it ready.
    pub fn generate_proxy_from_frames(
        &self,
        media_id: &str,
        frames: &[VideoFrame],
        fps_num: u32,
        fps_den: u32,
    ) -> MediaResult<PathBuf> {
        let (orig_w, orig_h) = {
            let records = self.records.read();
            let rec = records
                .get(media_id)
                .ok_or_else(|| MediaError::NotRegistered(media_id.to_string()))?;
            (rec.original_width, rec.original_height)
        };

        std::fs::create_dir_all(&self.proxy_dir)?;
        let safe_id = sanitize_id(media_id)?;
        let proxy_path = self.proxy_dir.join(format!("{safe_id}_proxy.mp4"));
        let (target_w, target_h) = self
            .policy
            .target_resolution
            .target_dimensions(orig_w.max(2), orig_h.max(2));

        let mut muxer = SimpleMp4Muxer::create(
            &proxy_path,
            target_w,
            target_h,
            fps_num.max(1),
            fps_den.max(1),
            "h264",
            false,
        )?;

        let total = frames.len().max(1) as f32;
        for (idx, frame) in frames.iter().enumerate() {
            let scaled = frame.downscale_rgba(target_w, target_h)?;
            muxer.write_video_sample(&scaled.data)?;
            if let Err(err) = self.mark_generating(media_id, (idx + 1) as f32 / total) {
                eprintln!("[MEDIA] Failed to update proxy progress for '{media_id}': {err}");
            }
        }
        muxer.finish()?;
        self.mark_ready(media_id, &proxy_path, target_w, target_h)?;
        Ok(proxy_path)
    }

    /// Resolves the path to read for `media_id` given the access `mode`.
    ///
    /// **Invariant**: `ResolveMode::Export` ALWAYS returns the original full-resolution source path.
    pub fn resolve_path(&self, media_id: &str, mode: ResolveMode) -> Option<PathBuf> {
        let records = self.records.read();
        let rec = records.get(media_id)?;
        match mode {
            ResolveMode::Export => Some(rec.original_path.clone()),
            ResolveMode::Preview | ResolveMode::Scrub => match &rec.status {
                ProxyStatus::Ready { path, .. } => Some(path.clone()),
                _ => Some(rec.original_path.clone()),
            },
        }
    }

    /// Removes a registered media record and optionally deletes its generated proxy file.
    pub fn remove(&self, media_id: &str, delete_proxy_file: bool) -> Option<ProxyRecord> {
        let rec = self.records.write().remove(media_id)?;
        if delete_proxy_file {
            if let ProxyStatus::Ready { ref path, .. } = rec.status {
                if let Err(err) = std::fs::remove_file(path) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        eprintln!(
                            "[MEDIA] Failed to remove proxy '{}': {err}",
                            path.display()
                        );
                    }
                }
            }
        }
        Some(rec)
    }
}

/// Lifecycle state of a frame-reversed proxy segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ReverseSegmentStatus {
    Pending,
    Generating {
        progress: f32,
    },
    Ready {
        path: PathBuf,
        frame_count: usize,
        duration_us: i64,
    },
    Failed {
        reason: String,
    },
}

/// Tracks reverse-clip segment generation progress (`0.0..=1.0`) and caches reversed proxy segments.
pub struct ReverseCacheManager {
    cache_dir: PathBuf,
    segments: RwLock<HashMap<String, ReverseSegmentStatus>>,
}

impl ReverseCacheManager {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            segments: RwLock::new(HashMap::new()),
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn begin_segment(&self, segment_id: impl Into<String>) {
        self.segments
            .write()
            .insert(segment_id.into(), ReverseSegmentStatus::Pending);
    }

    pub fn update_progress(&self, segment_id: &str, progress: f32) -> MediaResult<()> {
        let mut map = self.segments.write();
        let entry = map
            .get_mut(segment_id)
            .ok_or_else(|| MediaError::NotRegistered(segment_id.to_string()))?;
        *entry = ReverseSegmentStatus::Generating {
            progress: progress.clamp(0.0, 1.0),
        };
        Ok(())
    }

    pub fn complete_segment(
        &self,
        segment_id: &str,
        path: impl Into<PathBuf>,
        frame_count: usize,
        duration_us: i64,
    ) -> MediaResult<()> {
        let mut map = self.segments.write();
        let entry = map
            .get_mut(segment_id)
            .ok_or_else(|| MediaError::NotRegistered(segment_id.to_string()))?;
        *entry = ReverseSegmentStatus::Ready {
            path: path.into(),
            frame_count,
            duration_us,
        };
        Ok(())
    }

    pub fn fail_segment(&self, segment_id: &str, reason: impl Into<String>) -> MediaResult<()> {
        let mut map = self.segments.write();
        let entry = map
            .get_mut(segment_id)
            .ok_or_else(|| MediaError::NotRegistered(segment_id.to_string()))?;
        *entry = ReverseSegmentStatus::Failed {
            reason: reason.into(),
        };
        Ok(())
    }

    pub fn status(&self, segment_id: &str) -> Option<ReverseSegmentStatus> {
        self.segments.read().get(segment_id).cloned()
    }

    /// Reverses frame order, writes a valid reversed MP4 proxy segment, and tracks progress to `1.0`.
    pub fn reverse_and_store_frames(
        &self,
        segment_id: &str,
        frames: &[VideoFrame],
        fps_num: u32,
        fps_den: u32,
    ) -> MediaResult<PathBuf> {
        if frames.is_empty() {
            return Err(MediaError::InvalidFrame(
                "cannot reverse an empty frame slice".into(),
            ));
        }
        std::fs::create_dir_all(&self.cache_dir)?;
        let safe_id = sanitize_id(segment_id)?;
        let out_path = self.cache_dir.join(format!("{safe_id}_rev.mp4"));

        self.begin_segment(segment_id);
        let first = &frames[0];
        let mut muxer = SimpleMp4Muxer::create(
            &out_path,
            first.width,
            first.height,
            fps_num.max(1),
            fps_den.max(1),
            "h264",
            false,
        )?;

        let total = frames.len() as f32;
        let min_pts = frames.iter().map(|f| f.pts_us).min().unwrap_or(0);
        let max_pts = frames.iter().map(|f| f.pts_us).max().unwrap_or(0);
        let duration_us = max_pts.saturating_sub(min_pts);

        for (i, frame) in frames.iter().rev().enumerate() {
            muxer.write_video_sample(&frame.data)?;
            if let Err(err) = self.update_progress(segment_id, (i + 1) as f32 / total) {
                eprintln!("[MEDIA] Failed to update reverse progress for '{segment_id}': {err}");
            }
        }
        muxer.finish()?;
        self.complete_segment(segment_id, &out_path, frames.len(), duration_us)?;
        Ok(out_path)
    }

    pub fn remove_segment(&self, segment_id: &str) -> Option<ReverseSegmentStatus> {
        let status = self.segments.write().remove(segment_id)?;
        if let ReverseSegmentStatus::Ready { ref path, .. } = status {
            if let Err(err) = std::fs::remove_file(path) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!(
                        "[MEDIA] Failed to remove reverse segment '{}': {err}",
                        path.display()
                    );
                }
            }
        }
        Some(status)
    }

    pub fn clear_all(&self) {
        let mut map = self.segments.write();
        for status in map.values() {
            if let ReverseSegmentStatus::Ready { ref path, .. } = status {
                if let Err(err) = std::fs::remove_file(path) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        eprintln!(
                            "[MEDIA] Failed to remove reverse segment '{}': {err}",
                            path.display()
                        );
                    }
                }
            }
        }
        map.clear();
    }
}

fn sanitize_id(id: &str) -> MediaResult<String> {
    if id.is_empty() || id.contains('\0') || id.contains("..") || id.contains('/') || id.contains('\\') {
        return Err(MediaError::InvalidPath(format!(
            "unsafe media/segment identifier: '{id}'"
        )));
    }
    let clean: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok(clean)
}
