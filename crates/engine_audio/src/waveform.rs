//! Hierarchical waveform mipmap builder for instant multi-zoom timeline rendering.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::{validate_pcm, AudioError};
use crate::mixer::clamp_volume;

/// Minimum/maximum amplitude envelope stored for one waveform bucket.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaveformPeak {
    /// Minimum sample value within the bucket.
    pub min: f32,
    /// Maximum sample value within the bucket.
    pub max: f32,
}

impl WaveformPeak {
    /// Neutral silent peak `(0.0, 0.0)`.
    pub const ZERO: Self = Self { min: 0.0, max: 0.0 };

    /// Scales the peak by a clamped volume multiplier (`0.0..=2.0`).
    #[inline]
    pub fn scaled(self, volume: f32) -> Self {
        let v = clamp_volume(volume);
        Self {
            min: self.min * v,
            max: self.max * v,
        }
    }

    /// Combines two peaks into their enclosing `(min, max)` interval.
    #[inline]
    pub fn merge(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }
}

/// Three mipmap zoom levels matched to timeline zoom scales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MipLevel {
    /// High-detail view: 64 frames per bucket.
    Detail1px,
    /// Medium timeline zoom: 256 frames per bucket.
    Medium4px,
    /// Broad overview zoom: 1024 frames per bucket.
    Overview16px,
}

impl MipLevel {
    /// Number of audio frames collapsed into each peak bucket at this mip level.
    #[inline]
    pub const fn samples_per_bucket(self) -> usize {
        match self {
            Self::Detail1px => 64,
            Self::Medium4px => 256,
            Self::Overview16px => 1024,
        }
    }

    /// Chooses the best mip level for the current timeline horizontal zoom factor.
    #[inline]
    pub fn select_for_zoom(frames_per_pixel: f64) -> Self {
        if frames_per_pixel < 160.0 {
            Self::Detail1px
        } else if frames_per_pixel < 640.0 {
            Self::Medium4px
        } else {
            Self::Overview16px
        }
    }
}

/// Precomputed 3-level `(min, max)` peak mipmap for an audio clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaveformMipmap {
    sample_rate: u32,
    channels: usize,
    total_frames: usize,
    detail_64: Vec<WaveformPeak>,
    medium_256: Vec<WaveformPeak>,
    overview_1024: Vec<WaveformPeak>,
}

impl WaveformMipmap {
    /// Builds all three mipmap levels from interleaved `f32` PCM samples.
    pub fn build(samples: &[f32], channels: usize, sample_rate: u32) -> Result<Self, AudioError> {
        let total_frames = validate_pcm(samples, channels, sample_rate)?;
        if total_frames == 0 {
            return Ok(Self {
                sample_rate,
                channels,
                total_frames: 0,
                detail_64: Vec::new(),
                medium_256: Vec::new(),
                overview_1024: Vec::new(),
            });
        }

        let bucket_frames = MipLevel::Detail1px.samples_per_bucket();
        let bucket_samples = bucket_frames * channels;
        let detail_64: Vec<WaveformPeak> = if total_frames >= 65_536 {
            samples
                .par_chunks(bucket_samples)
                .map(chunk_peak)
                .collect()
        } else {
            samples.chunks(bucket_samples).map(chunk_peak).collect()
        };

        let medium_256 = downsample_4x(&detail_64);
        let overview_1024 = downsample_4x(&medium_256);

        Ok(Self {
            sample_rate,
            channels,
            total_frames,
            detail_64,
            medium_256,
            overview_1024,
        })
    }

    /// Sample rate of the source audio in Hertz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channel count of the source audio.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Total number of source audio frames represented.
    pub fn total_frames(&self) -> usize {
        self.total_frames
    }

    /// Returns the raw (unity-gain) peak array for the requested mip level.
    pub fn peaks(&self, level: MipLevel) -> &[WaveformPeak] {
        match level {
            MipLevel::Detail1px => &self.detail_64,
            MipLevel::Medium4px => &self.medium_256,
            MipLevel::Overview16px => &self.overview_1024,
        }
    }

    /// Queries volume-scaled peaks covering `[start_frame, end_frame)` at the given mip level.
    pub fn query_range(
        &self,
        level: MipLevel,
        start_frame: usize,
        end_frame: usize,
        volume: f32,
    ) -> Vec<WaveformPeak> {
        let src = self.peaks(level);
        if src.is_empty() || start_frame >= end_frame || start_frame >= self.total_frames {
            return Vec::new();
        }
        let bucket = level.samples_per_bucket();
        let b_start = (start_frame / bucket).min(src.len());
        let b_end = end_frame.div_ceil(bucket).min(src.len());
        let gain = clamp_volume(volume);
        src[b_start..b_end]
            .iter()
            .map(|p| WaveformPeak {
                min: p.min * gain,
                max: p.max * gain,
            })
            .collect()
    }

    /// Queries volume-scaled peaks for a timeline time range expressed in microseconds.
    pub fn query_time_range_us(
        &self,
        level: MipLevel,
        start_us: i64,
        end_us: i64,
        volume: f32,
    ) -> Vec<WaveformPeak> {
        if end_us <= start_us || end_us <= 0 {
            return Vec::new();
        }
        let sr = f64::from(self.sample_rate) / 1_000_000.0;
        let start_frame = (start_us.max(0) as f64 * sr).floor() as usize;
        let end_frame = (end_us as f64 * sr).ceil() as usize;
        self.query_range(level, start_frame, end_frame, volume)
    }
}

#[inline]
fn chunk_peak(chunk: &[f32]) -> WaveformPeak {
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &s in chunk {
        let v = if s.is_finite() { s } else { 0.0 };
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    if min_v.is_finite() && max_v.is_finite() {
        WaveformPeak {
            min: min_v,
            max: max_v,
        }
    } else {
        WaveformPeak::ZERO
    }
}

fn downsample_4x(peaks: &[WaveformPeak]) -> Vec<WaveformPeak> {
    peaks
        .chunks(4)
        .map(|group| {
            let mut acc = group[0];
            for &p in &group[1..] {
                acc = acc.merge(p);
            }
            acc
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mipmap_levels_and_volume_scaling() {
        let total_frames = 2048_usize;
        let samples: Vec<f32> = (0..total_frames)
            .map(|i| {
                let phase = i as f32 / 32.0;
                if i < 1024 {
                    0.5 * phase.sin()
                } else {
                    -0.8
                }
            })
            .collect();

        let mip = WaveformMipmap::build(&samples, 1, 48_000).unwrap();
        assert_eq!(mip.peaks(MipLevel::Detail1px).len(), 32);
        assert_eq!(mip.peaks(MipLevel::Medium4px).len(), 8);
        assert_eq!(mip.peaks(MipLevel::Overview16px).len(), 2);

        let ov = mip.peaks(MipLevel::Overview16px);
        assert!(ov[0].max <= 0.5001 && ov[0].min >= -0.5001);
        assert!((ov[1].min - (-0.8)).abs() < 1e-6);
        assert!((ov[1].max - (-0.8)).abs() < 1e-6);

        let scaled = mip.query_range(MipLevel::Overview16px, 1024, 2048, 2.0);
        assert_eq!(scaled.len(), 1);
        assert!((scaled[0].min - (-1.6)).abs() < 1e-5);

        assert_eq!(MipLevel::select_for_zoom(50.0), MipLevel::Detail1px);
        assert_eq!(MipLevel::select_for_zoom(300.0), MipLevel::Medium4px);
        assert_eq!(MipLevel::select_for_zoom(1200.0), MipLevel::Overview16px);
    }

    #[test]
    fn empty_input_produces_empty_mipmaps() {
        let mip = WaveformMipmap::build(&[], 2, 44_100).unwrap();
        assert_eq!(mip.total_frames(), 0);
        assert!(mip.peaks(MipLevel::Detail1px).is_empty());
        assert!(mip.query_range(MipLevel::Detail1px, 0, 100, 1.0).is_empty());
    }
}
