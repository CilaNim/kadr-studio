use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::codec::{AudioBuffer, SimpleMp4Muxer, VideoEncoder, VideoFrame};
use crate::error::{MediaError, MediaResult};

/// Export output resolution preset (zero watermarks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportResolution {
    P720,
    P1080,
    K2,
    K4,
}

impl ExportResolution {
    /// Standard 16:9 landscape dimensions for this preset.
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::K2 => (2560, 1440),
            Self::K4 => (3840, 2160),
        }
    }

    /// Computes even dimensions matching the requested aspect ratio (`aspect_w:aspect_h`)
    /// scaled so the short edge matches this preset (e.g. `1080x1920` for 9:16 `P1080`).
    pub fn dimensions_for_aspect(self, aspect_w: u32, aspect_h: u32) -> (u32, u32) {
        let short = self.dimensions().1 as f64;
        if aspect_w == 0 || aspect_h == 0 {
            return self.dimensions();
        }
        let (w, h) = if aspect_w >= aspect_h {
            let h = short;
            let w = short * (aspect_w as f64 / aspect_h as f64);
            (w, h)
        } else {
            let w = short;
            let h = short * (aspect_h as f64 / aspect_w as f64);
            (w, h)
        };
        let ew = ((w.round() as u32) & !1).max(2);
        let eh = ((h.round() as u32) & !1).max(2);
        (ew, eh)
    }
}

/// Export output frame rate preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFps {
    Fps24,
    Fps25,
    Fps30,
    Fps50,
    Fps60,
}

impl ExportFps {
    pub fn rational(self) -> (u32, u32) {
        match self {
            Self::Fps24 => (24, 1),
            Self::Fps25 => (25, 1),
            Self::Fps30 => (30, 1),
            Self::Fps50 => (50, 1),
            Self::Fps60 => (60, 1),
        }
    }

    pub fn as_f64(self) -> f64 {
        let (n, d) = self.rational();
        n as f64 / d as f64
    }
}

/// Output video codec selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodec {
    H264,
    H265,
}

impl VideoCodec {
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::H265 => "h265",
        }
    }

    /// Suggested default video bitrate in Mbps for the given resolution and frame rate.
    pub fn recommended_bitrate_mbps(self, resolution: ExportResolution, fps: ExportFps) -> f64 {
        let base_h264: f64 = match resolution {
            ExportResolution::P720 => 8.0,
            ExportResolution::P1080 => 16.0,
            ExportResolution::K2 => 28.0,
            ExportResolution::K4 => 50.0,
        };
        let fps_factor: f64 = if fps.as_f64() >= 50.0 { 1.4 } else { 1.0 };
        let codec_factor: f64 = match self {
            Self::H264 => 1.0,
            Self::H265 => 0.72,
        };
        ((base_h264 * fps_factor * codec_factor) * 10.0).round() / 10.0
    }
}

/// Export configuration (always watermark-free).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSettings {
    pub resolution: ExportResolution,
    pub fps: ExportFps,
    pub video_bitrate_mbps: f64,
    pub audio_bitrate_kbps: u32,
    pub codec: VideoCodec,
    pub output_path: PathBuf,
}

impl ExportSettings {
    pub fn new(
        resolution: ExportResolution,
        fps: ExportFps,
        codec: VideoCodec,
        output_path: impl Into<PathBuf>,
    ) -> Self {
        let video_bitrate_mbps = codec.recommended_bitrate_mbps(resolution, fps);
        Self {
            resolution,
            fps,
            video_bitrate_mbps,
            audio_bitrate_kbps: 192,
            codec,
            output_path: output_path.into(),
        }
    }

    /// Validates export settings before starting a job.
    pub fn validate(&self) -> MediaResult<()> {
        if !self.video_bitrate_mbps.is_finite() || self.video_bitrate_mbps <= 0.0 {
            return Err(MediaError::InvalidExportSettings(
                "video_bitrate_mbps must be finite and > 0".into(),
            ));
        }
        if self.output_path.as_os_str().is_empty() {
            return Err(MediaError::InvalidExportSettings(
                "output_path cannot be empty".into(),
            ));
        }
        let raw = self.output_path.to_string_lossy();
        if raw.contains('\0') {
            return Err(MediaError::InvalidExportSettings(
                "output_path contains null byte".into(),
            ));
        }
        Ok(())
    }
}

/// Estimates final MP4 size in megabytes (decimal MB, 1 MB = 1_000_000 bytes)
/// from video + audio bitrates plus 1.5% container overhead.
pub fn estimate_file_size_mb(settings: &ExportSettings, duration_us: i64) -> f64 {
    if duration_us <= 0 || !settings.video_bitrate_mbps.is_finite() || settings.video_bitrate_mbps <= 0.0 {
        return 0.0;
    }
    let duration_secs = duration_us as f64 / 1_000_000.0;
    let video_bits = settings.video_bitrate_mbps * 1_000_000.0 * duration_secs;
    let audio_bits = settings.audio_bitrate_kbps as f64 * 1_000.0 * duration_secs;
    let bytes_with_overhead = ((video_bits + audio_bits) / 8.0) * 1.015;
    bytes_with_overhead / 1_000_000.0
}

/// Stage reported inside [`ExportProgress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportStage {
    Preparing,
    RenderingFrames,
    Muxing,
    Finalizing,
    Completed,
    Cancelled,
    Failed,
}

/// Live export progress telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportProgress {
    pub fraction: f32,
    pub frames_done: u64,
    pub total_frames: u64,
    pub eta_secs: f32,
    pub stage: ExportStage,
}

/// Final summary returned when an [`ExportJob`] succeeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportReport {
    pub output_path: PathBuf,
    pub frames_written: u64,
    pub duration_us: i64,
    pub file_size_bytes: u64,
    pub elapsed_secs: f32,
}

/// Cancellable export job runner that writes to a `.part` temp file and safely cleans it up
/// on cancellation or failure.
pub struct ExportJob {
    settings: ExportSettings,
    duration_us: i64,
    cancel_token: Arc<AtomicBool>,
}

impl ExportJob {
    pub fn new(settings: ExportSettings, duration_us: i64, cancel_token: Arc<AtomicBool>) -> Self {
        Self {
            settings,
            duration_us,
            cancel_token,
        }
    }

    pub fn settings(&self) -> &ExportSettings {
        &self.settings
    }

    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_token)
    }

    /// Requests safe cancellation of this export job.
    pub fn cancel(&self) {
        self.cancel_token.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel_token.load(Ordering::Acquire)
    }

    /// Computes total frame count for the configured duration and FPS.
    pub fn total_frames(&self) -> u64 {
        if self.duration_us <= 0 {
            return 0;
        }
        let fps = self.settings.fps.as_f64();
        ((self.duration_us as f64 / 1_000_000.0) * fps)
            .ceil()
            .max(1.0) as u64
    }

    /// Returns the temporary partial output path used until final atomic rename.
    pub fn partial_output_path(&self) -> PathBuf {
        let mut s = self.settings.output_path.as_os_str().to_os_string();
        s.push(".part");
        PathBuf::from(s)
    }

    /// Runs the export job using a frame rendering closure and progress callback.
    ///
    /// Guarantees that any partial `.part` file is removed if cancelled or if an error occurs.
    pub fn run_with_callback<F, P>(
        &self,
        audio: Option<&AudioBuffer>,
        mut on_progress: P,
        mut render_frame: F,
    ) -> MediaResult<ExportReport>
    where
        F: FnMut(u64, i64) -> MediaResult<VideoFrame>,
        P: FnMut(ExportProgress),
    {
        self.settings.validate()?;
        if self.duration_us <= 0 {
            return Err(MediaError::InvalidExportSettings(
                "duration_us must be > 0".into(),
            ));
        }

        if let Some(parent) = self.settings.output_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let part_path = self.partial_output_path();
        let total_frames = self.total_frames();
        let (fps_num, fps_den) = self.settings.fps.rational();
        let (width, height) = self.settings.resolution.dimensions();
        let start_time = Instant::now();

        on_progress(ExportProgress {
            fraction: 0.0,
            frames_done: 0,
            total_frames,
            eta_secs: 0.0,
            stage: ExportStage::Preparing,
        });

        if self.is_cancelled() {
            remove_file_logged(&part_path, "export cancel (prepare)");
            on_progress(ExportProgress {
                fraction: 0.0,
                frames_done: 0,
                total_frames,
                eta_secs: 0.0,
                stage: ExportStage::Cancelled,
            });
            return Err(MediaError::Cancelled);
        }

        let mut muxer = SimpleMp4Muxer::create(
            &part_path,
            width,
            height,
            fps_num,
            fps_den,
            self.settings.codec.name(),
            audio.is_some(),
        )?;

        let frame_step_us = (1_000_000.0 * fps_den as f64 / fps_num as f64).round() as i64;
        for frame_idx in 0..total_frames {
            if self.is_cancelled() {
                drop(muxer);
                remove_file_logged(&part_path, "export cancel (render loop)");
                on_progress(ExportProgress {
                    fraction: frame_idx as f32 / total_frames.max(1) as f32,
                    frames_done: frame_idx,
                    total_frames,
                    eta_secs: 0.0,
                    stage: ExportStage::Cancelled,
                });
                return Err(MediaError::Cancelled);
            }

            let pts_us = (frame_idx as i64).saturating_mul(frame_step_us);
            let frame = match render_frame(frame_idx, pts_us) {
                Ok(f) => f,
                Err(err) => {
                    drop(muxer);
                    remove_file_logged(&part_path, "export render error");
                    on_progress(ExportProgress {
                        fraction: frame_idx as f32 / total_frames.max(1) as f32,
                        frames_done: frame_idx,
                        total_frames,
                        eta_secs: 0.0,
                        stage: ExportStage::Failed,
                    });
                    return Err(err);
                }
            };

            if let Err(err) = muxer.write_video_sample(&frame.data) {
                drop(muxer);
                remove_file_logged(&part_path, "export mux sample error");
                on_progress(ExportProgress {
                    fraction: frame_idx as f32 / total_frames.max(1) as f32,
                    frames_done: frame_idx,
                    total_frames,
                    eta_secs: 0.0,
                    stage: ExportStage::Failed,
                });
                return Err(err);
            }

            let done = frame_idx + 1;
            let elapsed = start_time.elapsed().as_secs_f32();
            let rate = if elapsed > 0.0 {
                done as f32 / elapsed
            } else {
                0.0
            };
            let remaining = total_frames.saturating_sub(done) as f32;
            let eta_secs = if rate > 0.0 { remaining / rate } else { 0.0 };

            on_progress(ExportProgress {
                fraction: (done as f32 / total_frames.max(1) as f32).min(0.95),
                frames_done: done,
                total_frames,
                eta_secs,
                stage: ExportStage::RenderingFrames,
            });
        }

        if let Some(audio_buf) = audio {
            on_progress(ExportProgress {
                fraction: 0.96,
                frames_done: total_frames,
                total_frames,
                eta_secs: 0.0,
                stage: ExportStage::Muxing,
            });
            if let Err(err) = muxer.write_audio_buffer(audio_buf) {
                drop(muxer);
                remove_file_logged(&part_path, "export mux audio error");
                return Err(err);
            }
        }

        if self.is_cancelled() {
            drop(muxer);
            remove_file_logged(&part_path, "export cancel (pre-finalize)");
            on_progress(ExportProgress {
                fraction: 0.97,
                frames_done: total_frames,
                total_frames,
                eta_secs: 0.0,
                stage: ExportStage::Cancelled,
            });
            return Err(MediaError::Cancelled);
        }

        on_progress(ExportProgress {
            fraction: 0.98,
            frames_done: total_frames,
            total_frames,
            eta_secs: 0.0,
            stage: ExportStage::Finalizing,
        });

        if let Err(err) = muxer.finish() {
            remove_file_logged(&part_path, "export finalize error");
            return Err(err);
        }

        if self.is_cancelled() {
            remove_file_logged(&part_path, "export cancel (post-finalize)");
            on_progress(ExportProgress {
                fraction: 0.99,
                frames_done: total_frames,
                total_frames,
                eta_secs: 0.0,
                stage: ExportStage::Cancelled,
            });
            return Err(MediaError::Cancelled);
        }

        fs::rename(&part_path, &self.settings.output_path)?;
        let file_size_bytes = fs::metadata(&self.settings.output_path)?.len();
        let elapsed_secs = start_time.elapsed().as_secs_f32();

        on_progress(ExportProgress {
            fraction: 1.0,
            frames_done: total_frames,
            total_frames,
            eta_secs: 0.0,
            stage: ExportStage::Completed,
        });

        Ok(ExportReport {
            output_path: self.settings.output_path.clone(),
            frames_written: total_frames,
            duration_us: self.duration_us,
            file_size_bytes,
            elapsed_secs,
        })
    }

    /// Runs the export job using a pluggable [`VideoEncoder`] (e.g. from `NativeCodecRegistry`).
    pub fn run_with_encoder<F, P>(
        &self,
        mut encoder: Box<dyn VideoEncoder>,
        audio: Option<&AudioBuffer>,
        mut on_progress: P,
        mut render_frame: F,
    ) -> MediaResult<ExportReport>
    where
        F: FnMut(u64, i64) -> MediaResult<VideoFrame>,
        P: FnMut(ExportProgress),
    {
        self.settings.validate()?;
        if self.duration_us <= 0 {
            return Err(MediaError::InvalidExportSettings(
                "duration_us must be > 0".into(),
            ));
        }

        let total_frames = self.total_frames();
        let (fps_num, fps_den) = self.settings.fps.rational();
        let frame_step_us = (1_000_000.0 * fps_den as f64 / fps_num as f64).round() as i64;
        let start_time = Instant::now();

        for frame_idx in 0..total_frames {
            if self.is_cancelled() {
                drop(encoder);
                remove_file_logged(&self.settings.output_path, "encoder export cancel (output)");
                remove_file_logged(&self.partial_output_path(), "encoder export cancel (part)");
                on_progress(ExportProgress {
                    fraction: frame_idx as f32 / total_frames.max(1) as f32,
                    frames_done: frame_idx,
                    total_frames,
                    eta_secs: 0.0,
                    stage: ExportStage::Cancelled,
                });
                return Err(MediaError::Cancelled);
            }

            let pts_us = (frame_idx as i64).saturating_mul(frame_step_us);
            let frame = render_frame(frame_idx, pts_us)?;
            encoder.encode_frame(&frame)?;

            let done = frame_idx + 1;
            let elapsed = start_time.elapsed().as_secs_f32();
            let rate = if elapsed > 0.0 {
                done as f32 / elapsed
            } else {
                0.0
            };
            let remaining = total_frames.saturating_sub(done) as f32;
            let eta_secs = if rate > 0.0 { remaining / rate } else { 0.0 };

            on_progress(ExportProgress {
                fraction: (done as f32 / total_frames.max(1) as f32).min(0.95),
                frames_done: done,
                total_frames,
                eta_secs,
                stage: ExportStage::RenderingFrames,
            });
        }

        if let Some(audio_buf) = audio {
            encoder.encode_audio(audio_buf)?;
        }
        encoder.finish()?;

        let file_size_bytes = fs::metadata(&self.settings.output_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let elapsed_secs = start_time.elapsed().as_secs_f32();

        on_progress(ExportProgress {
            fraction: 1.0,
            frames_done: total_frames,
            total_frames,
            eta_secs: 0.0,
            stage: ExportStage::Completed,
        });

        Ok(ExportReport {
            output_path: self.settings.output_path.clone(),
            frames_written: total_frames,
            duration_us: self.duration_us,
            file_size_bytes,
            elapsed_secs,
        })
    }

    /// Convenience wrapper streaming [`ExportProgress`] updates into a `tokio::sync::mpsc::Sender`.
    pub fn run_with_channel<F>(
        &self,
        audio: Option<&AudioBuffer>,
        tx: mpsc::Sender<ExportProgress>,
        render_frame: F,
    ) -> MediaResult<ExportReport>
    where
        F: FnMut(u64, i64) -> MediaResult<VideoFrame>,
    {
        self.run_with_callback(
            audio,
            |progress| {
                if let Err(err) = tx.try_send(progress) {
                    eprintln!("[MEDIA] Dropping export progress update: {err}");
                }
            },
            render_frame,
        )
    }
}

/// Checks if a partial output file exists for a destination path.
pub fn has_partial_file(output_path: &Path) -> bool {
    let mut s = output_path.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s).exists()
}

fn remove_file_logged(path: &Path, context: &str) {
    if let Err(err) = fs::remove_file(path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "[MEDIA] Failed to remove '{}' during {context}: {err}",
                path.display()
            );
        }
    }
}
