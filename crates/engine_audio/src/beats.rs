//! FFT-based Auto-Beats detector, manual beat marker management, and magnetic beat snapping.
//!
//! Pipeline:
//! 1. 1024-sample Hann window, hop 256 (STFT via `rustfft`).
//! 2. Positive Spectral Flux onset novelty envelope.
//! 3. Adaptive moving-median threshold.
//! 4. Descending-strength Non-Maximum Suppression (NMS) peak picking with 3 density presets
//!    guaranteeing `High.len() >= Medium.len() >= Low.len()`.

use std::f64::consts::PI;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::error::{validate_pcm, AudioError};
use crate::mixer::US_PER_SEC;

/// Default STFT window size for beat detection.
pub const DEFAULT_BEAT_FFT_SIZE: usize = 1024;

/// Default STFT hop size for beat detection.
pub const DEFAULT_BEAT_HOP_SIZE: usize = 256;

/// Sensitivity preset controlling onset threshold and minimum spacing between detected beats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BeatDensity {
    /// Only strong, widely spaced downbeats and primary hits.
    Low,
    /// Balanced detection matching typical musical rhythm.
    Medium,
    /// Sensitive detection capturing subdivisions and subtle transients.
    High,
}

impl BeatDensity {
    /// Returns `(mean_multiplier, global_peak_fraction, min_spacing_secs)` for this preset.
    ///
    /// Spacings satisfy `Low == 2 * Medium == 4 * High`, ensuring strictly more permissive
    /// detection as density increases.
    #[inline]
    const fn params(self) -> (f32, f32, f64) {
        match self {
            Self::Low => (1.6, 0.35, 0.44),
            Self::Medium => (0.9, 0.18, 0.22),
            Self::High => (0.4, 0.08, 0.11),
        }
    }
}

/// A beat marker placed on the timeline (either auto-detected or user-authored).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BeatMarker {
    /// Timestamp relative to clip/track start in microseconds.
    pub time_us: i64,
    /// Normalized onset strength in `0.0..=1.0`.
    pub strength: f32,
    /// `true` for user-placed manual markers, `false` for FFT-detected markers.
    pub is_manual: bool,
}

impl BeatMarker {
    /// Constructs a new beat marker with clamped strength.
    pub fn new(time_us: i64, strength: f32, is_manual: bool) -> Self {
        let s = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            time_us: time_us.max(0),
            strength: s,
            is_manual,
        }
    }
}

/// Configuration for the STFT Auto-Beats detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeatDetectorConfig {
    /// FFT window length in samples (default `1024`).
    pub fft_size: usize,
    /// Hop length between consecutive STFT frames in samples (default `256`).
    pub hop_size: usize,
    /// Half-width of the moving-median adaptive threshold window in frames (default `16`).
    pub median_radius_frames: usize,
}

impl Default for BeatDetectorConfig {
    fn default() -> Self {
        Self {
            fft_size: DEFAULT_BEAT_FFT_SIZE,
            hop_size: DEFAULT_BEAT_HOP_SIZE,
            median_radius_frames: 16,
        }
    }
}

/// Detects beats in interleaved PCM audio using the default 1024/256 STFT configuration.
pub fn detect_beats(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    density: BeatDensity,
) -> Result<Vec<BeatMarker>, AudioError> {
    detect_beats_with_config(
        samples,
        channels,
        sample_rate,
        density,
        BeatDetectorConfig::default(),
    )
}

/// Detects beats using a custom [`BeatDetectorConfig`].
pub fn detect_beats_with_config(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    density: BeatDensity,
    config: BeatDetectorConfig,
) -> Result<Vec<BeatMarker>, AudioError> {
    let total_frames = validate_pcm(samples, channels, sample_rate)?;
    if config.fft_size < 16 {
        return Err(AudioError::invalid("fft_size", "must be at least 16"));
    }
    if config.hop_size == 0 || config.hop_size > config.fft_size {
        return Err(AudioError::invalid(
            "hop_size",
            "must be in 1..=fft_size",
        ));
    }
    if total_frames < config.fft_size {
        return Ok(Vec::new());
    }

    let mono = downmix_mono(samples, channels);
    let flux = compute_spectral_flux(&mono, config.fft_size, config.hop_size);
    if flux.is_empty() {
        return Ok(Vec::new());
    }

    let max_flux = flux.iter().copied().fold(0.0_f32, f32::max);
    if max_flux <= 1e-6 || !max_flux.is_finite() {
        return Ok(Vec::new());
    }
    let mean_flux = flux.iter().sum::<f32>() / flux.len() as f32;
    let medians = moving_median(&flux, config.median_radius_frames);

    let (k_mean, frac_max, min_spacing_secs) = density.params();
    let min_spacing_frames =
        ((min_spacing_secs * f64::from(sample_rate)) / config.hop_size as f64)
            .round()
            .max(1.0) as usize;
    let global_floor = max_flux * frac_max;

    // Collect local maxima exceeding the adaptive moving-median threshold.
    let mut candidates: Vec<(usize, f32)> = Vec::new();
    for t in 0..flux.len() {
        let v = flux[t];
        let thresh = (medians[t] + k_mean * mean_flux).max(global_floor);
        if v < thresh {
            continue;
        }
        let left = if t == 0 { 0.0 } else { flux[t - 1] };
        let right = if t + 1 >= flux.len() {
            0.0
        } else {
            flux[t + 1]
        };
        if v > left && v >= right {
            candidates.push((t, v));
        }
    }

    // Descending-strength greedy NMS keeps stronger beats over weaker neighbors.
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut accepted: Vec<(usize, f32)> = Vec::new();
    for (frame_idx, val) in candidates {
        let too_close = accepted
            .iter()
            .any(|&(other, _)| frame_idx.abs_diff(other) < min_spacing_frames);
        if !too_close {
            accepted.push((frame_idx, val));
        }
    }

    accepted.sort_by_key(|&(frame_idx, _)| frame_idx);

    let sr_f = f64::from(sample_rate);
    let markers = accepted
        .into_iter()
        .map(|(frame_idx, val)| {
            // Peak positive spectral flux of an impulse entering a Hann window aligns near 5/8 of the window.
            let sample_pos = if frame_idx == 0 {
                0
            } else {
                (frame_idx * config.hop_size + (config.fft_size * 5) / 8).min(total_frames)
            };
            let time_us = ((sample_pos as f64) * US_PER_SEC / sr_f).round() as i64;
            BeatMarker::new(time_us, val / max_flux, false)
        })
        .collect();

    Ok(markers)
}

/// Computes the half-wave rectified (positive) spectral flux envelope.
fn compute_spectral_flux(mono: &[f32], fft_size: usize, hop_size: usize) -> Vec<f32> {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let num_bins = fft_size / 2 + 1;

    let window: Vec<f32> = (0..fft_size)
        .map(|i| (0.5 * (1.0 - (2.0 * PI * i as f64 / fft_size as f64).cos())) as f32)
        .collect();

    let mut fft_buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];
    let mut prev_mag = vec![0.0_f32; num_bins];
    let num_frames = (mono.len() - fft_size) / hop_size + 1;
    let mut flux = Vec::with_capacity(num_frames);

    for frame_idx in 0..num_frames {
        let start = frame_idx * hop_size;
        for i in 0..fft_size {
            fft_buf[i] = Complex::new(mono[start + i] * window[i], 0.0);
        }
        fft.process(&mut fft_buf);

        let mut frame_flux = 0.0_f32;
        for (k, prev) in prev_mag.iter_mut().enumerate() {
            let mag = fft_buf[k].norm();
            let diff = mag - *prev;
            if diff > 0.0 {
                frame_flux += diff;
            }
            *prev = mag;
        }
        flux.push(if frame_flux.is_finite() {
            frame_flux
        } else {
            0.0
        });
    }

    flux
}

/// Computes a moving median with window `[i - radius, i + radius]`.
fn moving_median(values: &[f32], radius: usize) -> Vec<f32> {
    let n = values.len();
    let mut out = Vec::with_capacity(n);
    let mut scratch = Vec::with_capacity(radius * 2 + 1);

    for i in 0..n {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius + 1).min(n);
        scratch.clear();
        scratch.extend_from_slice(&values[lo..hi]);
        let mid = scratch.len() / 2;
        let (_, med, _) = scratch.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        out.push(*med);
    }
    out
}

fn downmix_mono(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels == 1 {
        return samples
            .iter()
            .map(|&s| if s.is_finite() { s } else { 0.0 })
            .collect();
    }
    let inv = 1.0 / channels as f32;
    samples
        .chunks_exact(channels)
        .map(|frame| {
            let sum: f32 = frame
                .iter()
                .map(|&s| if s.is_finite() { s } else { 0.0 })
                .sum();
            sum * inv
        })
        .collect()
}

/// Ordered collection managing both auto-detected and manual beat markers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BeatMarkerList {
    markers: Vec<BeatMarker>,
}

impl BeatMarkerList {
    /// Creates an empty beat marker list.
    pub fn new() -> Self {
        Self {
            markers: Vec::new(),
        }
    }

    /// Creates a beat marker list from an existing vector, sorting by timestamp.
    pub fn from_markers(mut markers: Vec<BeatMarker>) -> Self {
        markers.sort_by_key(|m| m.time_us);
        Self { markers }
    }

    /// Returns all markers sorted chronologically.
    pub fn markers(&self) -> &[BeatMarker] {
        &self.markers
    }

    /// Adds a manual beat marker while preserving sorted order.
    pub fn add_manual(&mut self, time_us: i64, strength: f32) {
        let marker = BeatMarker::new(time_us, strength, true);
        let pos = self
            .markers
            .partition_point(|m| m.time_us < marker.time_us);
        self.markers.insert(pos, marker);
    }

    /// Removes the beat marker closest to `time_us` within `tolerance_us`.
    pub fn remove_near(&mut self, time_us: i64, tolerance_us: i64) -> Option<BeatMarker> {
        if tolerance_us < 0 {
            return None;
        }
        let target = i128::from(time_us);
        let tol = i128::from(tolerance_us);
        let (idx, dist) = self
            .markers
            .iter()
            .enumerate()
            .map(|(i, m)| (i, (i128::from(m.time_us) - target).abs()))
            .min_by_key(|&(_, d)| d)?;
        if dist <= tol {
            Some(self.markers.remove(idx))
        } else {
            None
        }
    }

    /// Replaces auto-detected markers while preserving all manual markers.
    pub fn replace_auto(&mut self, auto_markers: Vec<BeatMarker>) {
        self.markers.retain(|m| m.is_manual);
        for mut m in auto_markers {
            m.is_manual = false;
            self.markers.push(m);
        }
        self.markers.sort_by_key(|m| m.time_us);
    }

    /// Clears only auto-detected markers.
    pub fn clear_auto(&mut self) {
        self.markers.retain(|m| m.is_manual);
    }

    /// Clears only manual markers.
    pub fn clear_manual(&mut self) {
        self.markers.retain(|m| !m.is_manual);
    }

    /// Clears all markers.
    pub fn clear_all(&mut self) {
        self.markers.clear();
    }

    /// Snaps `time_us` to the nearest marker within `threshold_us`.
    pub fn snap(&self, time_us: i64, threshold_us: i64) -> Option<i64> {
        snap_to_beat(time_us, &self.markers, threshold_us)
    }
}

/// Magnetic snapping helper: returns the timestamp of the closest beat marker within
/// `threshold_us` of `time_us`, or `None` if no marker is close enough.
pub fn snap_to_beat(time_us: i64, markers: &[BeatMarker], threshold_us: i64) -> Option<i64> {
    if threshold_us < 0 || markers.is_empty() {
        return None;
    }
    let target = i128::from(time_us);
    let tol = i128::from(threshold_us);
    markers
        .iter()
        .map(|m| (m.time_us, (i128::from(m.time_us) - target).abs()))
        .filter(|&(_, dist)| dist <= tol)
        .min_by_key(|&(_, dist)| dist)
        .map(|(t, _)| t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn click_track_120_bpm(sr: u32, secs: f32) -> (Vec<f32>, Vec<i64>) {
        let total = (sr as f32 * secs) as usize;
        let mut pcm = vec![0.0_f32; total];
        let mut expected_us = Vec::new();
        let beat_interval = (sr as f64 * 0.5).round() as usize; // 120 BPM = 500 ms
        let click_len = (sr as f64 * 0.012).round() as usize;

        let mut pos = (sr as f64 * 0.25).round() as usize;
        while pos + click_len < total {
            expected_us.push(((pos as f64) * US_PER_SEC / f64::from(sr)).round() as i64);
            for i in 0..click_len {
                let env = (-6.0 * i as f32 / click_len as f32).exp();
                pcm[pos + i] = env * (TAU * 1200.0 * i as f32 / sr as f32).sin();
            }
            pos += beat_interval;
        }
        (pcm, expected_us)
    }

    #[test]
    fn auto_beats_detects_120_bpm_click_track_within_25ms() {
        let sr = 44_100_u32;
        let (pcm, expected_us) = click_track_120_bpm(sr, 4.0);
        let detected = detect_beats(&pcm, 1, sr, BeatDensity::Medium).unwrap();

        assert_eq!(
            detected.len(),
            expected_us.len(),
            "expected {} beats, got {}: {detected:?}",
            expected_us.len(),
            detected.len()
        );
        for (beat, &exp) in detected.iter().zip(expected_us.iter()) {
            let err_us = (beat.time_us - exp).abs();
            assert!(
                err_us <= 25_000,
                "beat error {err_us} us exceeds ±25 ms tolerance (got {}, expected {exp})",
                beat.time_us
            );
            assert!(!beat.is_manual);
        }
    }

    #[test]
    fn density_ordering_high_ge_medium_ge_low() {
        let sr = 44_100_u32;
        let total = sr as usize * 4;
        let mut pcm = vec![0.0_f32; total];
        // Mix strong downbeats (1.0), medium offbeats (0.55), and subtle ticks (0.22).
        for step in 0..32_usize {
            let pos = sr as usize / 8 + step * (sr as usize / 8); // 125 ms grid
            if pos + 200 >= total {
                break;
            }
            let amp = if step.is_multiple_of(4) {
                1.0
            } else if step.is_multiple_of(2) {
                0.55
            } else {
                0.22
            };
            for i in 0..200 {
                let env = (-5.0 * i as f32 / 200.0).exp();
                pcm[pos + i] = amp * env * (TAU * 1000.0 * i as f32 / sr as f32).sin();
            }
        }

        let low = detect_beats(&pcm, 1, sr, BeatDensity::Low).unwrap();
        let med = detect_beats(&pcm, 1, sr, BeatDensity::Medium).unwrap();
        let high = detect_beats(&pcm, 1, sr, BeatDensity::High).unwrap();

        assert!(high.len() >= med.len());
        assert!(med.len() >= low.len());
        assert!(!low.is_empty());
        assert!(high.len() > low.len());
    }

    #[test]
    fn manual_markers_and_magnetic_snap() {
        let mut list = BeatMarkerList::new();
        list.add_manual(1_000_000, 1.0);
        list.add_manual(500_000, 0.8);
        list.replace_auto(vec![BeatMarker::new(1_500_000, 0.6, false)]);

        assert_eq!(list.markers().len(), 3);
        assert_eq!(list.snap(515_000, 30_000), Some(500_000));
        assert_eq!(list.snap(700_000, 30_000), None);
        assert_eq!(list.snap(1_490_000, 20_000), Some(1_500_000));
        assert_eq!(snap_to_beat(500_000, list.markers(), -1), None);

        list.clear_auto();
        assert_eq!(list.markers().len(), 2);
        assert!(list.remove_near(505_000, 10_000).is_some());
        assert_eq!(list.markers().len(), 1);
    }
}
