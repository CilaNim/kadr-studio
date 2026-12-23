//! Pitch-preserving time-stretch (**WSOLA**) and variable-pitch **Catmull-Rom** cubic resampler.
//!
//! Both algorithms support speed ratios in `0.1x..=8.0x`, where `2.0` plays twice as fast
//! (half the output duration) and `0.5` plays half as fast (twice the output duration).

use std::f64::consts::PI;

use crate::error::{validate_pcm, AudioError};

/// Minimum supported playback speed factor (`0.1x`).
pub const MIN_SPEED: f64 = 0.1;

/// Maximum supported playback speed factor (`8.0x`).
pub const MAX_SPEED: f64 = 8.0;

/// Configuration for audio time-stretching / speed scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeStretchConfig {
    /// Speed multiplier in `0.1..=8.0`. Values `> 1.0` shorten audio; `< 1.0` lengthen audio.
    pub speed: f64,
    /// When `true`, preserves pitch via WSOLA. When `false`, resamples via Catmull-Rom cubic.
    pub keep_pitch: bool,
    /// Optional explicit WSOLA window size in frames (must be even and `>= 32`).
    /// When `None`, a ~25 ms window is chosen from the sample rate.
    pub window_frames: Option<usize>,
}

impl TimeStretchConfig {
    /// Creates a pitch-preserving WSOLA configuration.
    pub fn pitch_preserved(speed: f64) -> Self {
        Self {
            speed,
            keep_pitch: true,
            window_frames: None,
        }
    }

    /// Creates a varispeed Catmull-Rom resampling configuration.
    pub fn varispeed(speed: f64) -> Self {
        Self {
            speed,
            keep_pitch: false,
            window_frames: None,
        }
    }
}

/// Time-stretches interleaved PCM audio according to `speed` (`0.1..=8.0`) and `keep_pitch`.
pub fn time_stretch(
    samples: &[f32],
    channels: usize,
    speed: f64,
    keep_pitch: bool,
    sample_rate: u32,
) -> Result<Vec<f32>, AudioError> {
    if keep_pitch {
        wsola_stretch(samples, channels, speed, sample_rate, None)
    } else {
        catmull_rom_resample(samples, channels, speed, sample_rate)
    }
}

/// Time-stretches interleaved PCM audio using [`TimeStretchConfig`].
pub fn time_stretch_with_config(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    config: TimeStretchConfig,
) -> Result<Vec<f32>, AudioError> {
    if config.keep_pitch {
        wsola_stretch(
            samples,
            channels,
            config.speed,
            sample_rate,
            config.window_frames,
        )
    } else {
        catmull_rom_resample(samples, channels, config.speed, sample_rate)
    }
}

/// Validates speed factor is finite and inside `0.1..=8.0`.
fn validate_speed(speed: f64) -> Result<f64, AudioError> {
    if !speed.is_finite() || !(MIN_SPEED..=MAX_SPEED).contains(&speed) {
        return Err(AudioError::invalid(
            "speed",
            format!("must be finite and in {MIN_SPEED}..={MAX_SPEED}, got {speed}"),
        ));
    }
    Ok(speed)
}

/// Pitch-preserving **WSOLA** (Waveform Similarity Overlap-Add) time-stretcher.
///
/// Multi-channel signals use a phase-locked mono cross-correlation metric so stereo
/// imaging stays coherent across overlap-add splices.
pub fn wsola_stretch(
    samples: &[f32],
    channels: usize,
    speed: f64,
    sample_rate: u32,
    window_frames_override: Option<usize>,
) -> Result<Vec<f32>, AudioError> {
    let input_frames = validate_pcm(samples, channels, sample_rate)?;
    let speed = validate_speed(speed)?;

    if input_frames == 0 {
        return Ok(Vec::new());
    }
    if (speed - 1.0).abs() < 1e-6 {
        return Ok(samples.to_vec());
    }

    let target_frames = ((input_frames as f64) / speed).round().max(1.0) as usize;

    let default_win = ((f64::from(sample_rate) * 0.025).round() as usize)
        .clamp(256, 2048);
    let mut win_len = match window_frames_override {
        Some(w) if w >= 32 => w,
        Some(w) => {
            return Err(AudioError::invalid(
                "window_frames",
                format!("must be at least 32, got {w}"),
            ));
        }
        None => default_win,
    };
    // Ensure even window size for exact 50% Hann overlap-add (COLAs to 1.0).
    if !win_len.is_multiple_of(2) {
        win_len += 1;
    }

    // Short buffers cannot form a full WSOLA window; fall back to clean cubic resampling.
    if input_frames < win_len || input_frames < 32 {
        let shrunk = (input_frames / 2) & !1;
        if shrunk < 32 {
            return catmull_rom_resample(samples, channels, speed, sample_rate);
        }
        win_len = shrunk;
    }

    let syn_hop = win_len / 2;
    let search_tol = (syn_hop / 2).max(16);

    // Periodic Hann window: w[i] + w[i + N/2] == 1.0 everywhere.
    let window: Vec<f32> = (0..win_len)
        .map(|i| (0.5 * (1.0 - (2.0 * PI * i as f64 / win_len as f64).cos())) as f32)
        .collect();

    // Mono downmix used only for phase-locked similarity search.
    let mono: Vec<f32> = if channels == 1 {
        samples.iter().map(|&s| sanitize(s)).collect()
    } else {
        let inv_ch = 1.0 / channels as f32;
        samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().map(|&s| sanitize(s)).sum::<f32>() * inv_ch)
            .collect()
    };

    let mut out = vec![0.0_f32; target_frames * channels];
    let mut norm = vec![0.0_f32; target_frames];

    let max_start = input_frames.saturating_sub(win_len);
    let mut out_pos = 0_usize;
    let mut prev_best_pos = 0_usize;
    let mut frame_index = 0_usize;

    while out_pos < target_frames {
        let nominal = ((out_pos as f64) * speed).round() as isize;
        let best_pos = if frame_index == 0 || max_start == 0 {
            (nominal.clamp(0, max_start as isize)) as usize
        } else {
            let ref_pos = prev_best_pos.saturating_add(syn_hop);
            if ref_pos + syn_hop <= input_frames {
                find_best_offset(&mono, ref_pos, nominal, search_tol, syn_hop, max_start)
            } else {
                (nominal.clamp(0, max_start as isize)) as usize
            }
        };

        let copy_frames = win_len.min(target_frames - out_pos);
        for i in 0..copy_frames {
            let w = window[i];
            let src_base = (best_pos + i) * channels;
            let dst_base = (out_pos + i) * channels;
            for ch in 0..channels {
                let s = sanitize(samples[src_base + ch]);
                out[dst_base + ch] += s * w;
            }
            norm[out_pos + i] += w;
        }

        prev_best_pos = best_pos;
        out_pos += syn_hop;
        frame_index += 1;
    }

    for (frame_idx, &w_sum) in norm.iter().enumerate() {
        let base = frame_idx * channels;
        if w_sum > 1e-6 {
            let inv = 1.0 / w_sum;
            for ch in 0..channels {
                let v = out[base + ch] * inv;
                out[base + ch] = sanitize(v);
            }
        } else {
            // Tail frames beyond the final window peak: fill nearest valid input sample.
            let src_idx = (((frame_idx as f64) * speed).round() as usize).min(input_frames - 1);
            let src_base = src_idx * channels;
            for ch in 0..channels {
                out[base + ch] = sanitize(samples[src_base + ch]);
            }
        }
    }

    Ok(out)
}

/// Finds the candidate starting offset minimizing phase discontinuity with the reference continuation.
fn find_best_offset(
    mono: &[f32],
    ref_pos: usize,
    nominal: isize,
    search_tol: usize,
    corr_len: usize,
    max_start: usize,
) -> usize {
    let lo = (nominal - search_tol as isize).max(0) as usize;
    let hi = ((nominal + search_tol as isize).max(0) as usize).min(max_start);
    if lo >= hi {
        return lo.min(max_start);
    }

    let ref_slice = &mono[ref_pos..ref_pos + corr_len];
    let ref_energy: f32 = ref_slice.iter().map(|&x| x * x).sum();
    if ref_energy <= 1e-12 {
        return (nominal.clamp(lo as isize, hi as isize)) as usize;
    }

    // Coarse search (stride 2) followed by single-sample refinement around the winner.
    let stride = 2_usize;
    let mut best_pos = lo;
    let mut best_score = f32::NEG_INFINITY;

    let mut cand = lo;
    while cand <= hi {
        let score = normalized_correlation(ref_slice, ref_energy, &mono[cand..cand + corr_len]);
        if score > best_score {
            best_score = score;
            best_pos = cand;
        }
        cand += stride;
    }

    let fine_lo = best_pos.saturating_sub(stride).max(lo);
    let fine_hi = best_pos.saturating_add(stride).min(hi);
    for c in fine_lo..=fine_hi {
        let score = normalized_correlation(ref_slice, ref_energy, &mono[c..c + corr_len]);
        if score > best_score {
            best_score = score;
            best_pos = c;
        }
    }

    best_pos
}

#[inline]
fn normalized_correlation(a: &[f32], a_energy: f32, b: &[f32]) -> f32 {
    let mut dot = 0.0_f32;
    let mut b_energy = 0.0_f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        b_energy += y * y;
    }
    let denom = (a_energy * b_energy).sqrt();
    if denom > 1e-12 {
        dot / denom
    } else {
        0.0
    }
}

/// Variable-pitch **Catmull-Rom** cubic spline resampler (`keep_pitch = false`).
pub fn catmull_rom_resample(
    samples: &[f32],
    channels: usize,
    speed: f64,
    sample_rate: u32,
) -> Result<Vec<f32>, AudioError> {
    let input_frames = validate_pcm(samples, channels, sample_rate)?;
    let speed = validate_speed(speed)?;

    if input_frames == 0 {
        return Ok(Vec::new());
    }
    if (speed - 1.0).abs() < 1e-6 {
        return Ok(samples.to_vec());
    }

    let target_frames = ((input_frames as f64) / speed).round().max(1.0) as usize;
    let mut out = vec![0.0_f32; target_frames * channels];
    let max_idx = (input_frames - 1) as isize;

    for out_idx in 0..target_frames {
        let src_pos = (out_idx as f64) * speed;
        let i1 = src_pos.floor() as isize;
        let t = (src_pos - i1 as f64) as f32;

        let idx0 = (i1 - 1).clamp(0, max_idx) as usize;
        let idx1 = i1.clamp(0, max_idx) as usize;
        let idx2 = (i1 + 1).clamp(0, max_idx) as usize;
        let idx3 = (i1 + 2).clamp(0, max_idx) as usize;

        let dst_base = out_idx * channels;
        for ch in 0..channels {
            let p0 = sanitize(samples[idx0 * channels + ch]);
            let p1 = sanitize(samples[idx1 * channels + ch]);
            let p2 = sanitize(samples[idx2 * channels + ch]);
            let p3 = sanitize(samples[idx3 * channels + ch]);
            out[dst_base + ch] = sanitize(catmull_rom(p0, p1, p2, p3, t));
        }
    }

    Ok(out)
}

#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

#[inline]
fn sanitize(s: f32) -> f32 {
    if s.is_finite() {
        s
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn sine_wave(sr: u32, secs: f32, freq: f32, channels: usize) -> Vec<f32> {
        let frames = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            let v = 0.5 * (TAU * freq * i as f32 / sr as f32).sin();
            for _ in 0..channels {
                out.push(v);
            }
        }
        out
    }

    #[test]
    fn reject_out_of_range_speed() {
        let pcm = sine_wave(44_100, 0.2, 440.0, 1);
        assert!(time_stretch(&pcm, 1, 0.05, true, 44_100).is_err());
        assert!(time_stretch(&pcm, 1, 9.0, true, 44_100).is_err());
        assert!(time_stretch(&pcm, 1, f64::NAN, false, 44_100).is_err());
    }

    #[test]
    fn wsola_half_and_double_speed_lengths_and_finiteness() {
        let sr = 44_100_u32;
        let pcm = sine_wave(sr, 0.5, 440.0, 2);
        let input_frames = pcm.len() / 2;

        let slow = time_stretch(&pcm, 2, 0.5, true, sr).unwrap();
        let slow_frames = slow.len() / 2;
        assert!((slow_frames as isize - (input_frames * 2) as isize).abs() <= 2);
        assert!(slow.iter().all(|s| s.is_finite()));

        let fast = time_stretch(&pcm, 2, 2.0, true, sr).unwrap();
        let fast_frames = fast.len() / 2;
        assert!((fast_frames as isize - (input_frames / 2) as isize).abs() <= 2);
        assert!(fast.iter().all(|s| s.is_finite()));

        // Verify energy is preserved in the stretched signal (not silent).
        let rms_slow = (slow.iter().map(|s| s * s).sum::<f32>() / slow.len() as f32).sqrt();
        let rms_fast = (fast.iter().map(|s| s * s).sum::<f32>() / fast.len() as f32).sqrt();
        assert!(rms_slow > 0.2 && rms_slow < 0.6);
        assert!(rms_fast > 0.2 && rms_fast < 0.6);
    }

    #[test]
    fn wsola_supports_extreme_bounds_without_nan() {
        let sr = 16_000_u32;
        let pcm = sine_wave(sr, 0.25, 330.0, 1);

        let slowest = wsola_stretch(&pcm, 1, MIN_SPEED, sr, None).unwrap();
        assert_eq!(slowest.len(), (pcm.len() as f64 / MIN_SPEED).round() as usize);
        assert!(slowest.iter().all(|s| s.is_finite()));

        let fastest = wsola_stretch(&pcm, 1, MAX_SPEED, sr, None).unwrap();
        assert_eq!(fastest.len(), (pcm.len() as f64 / MAX_SPEED).round() as usize);
        assert!(fastest.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn catmull_rom_resampler_shifts_length_accurately() {
        let sr = 48_000_u32;
        let pcm = sine_wave(sr, 0.2, 440.0, 1);
        let half = catmull_rom_resample(&pcm, 1, 2.0, sr).unwrap();
        let dbl = catmull_rom_resample(&pcm, 1, 0.5, sr).unwrap();
        assert_eq!(half.len(), pcm.len() / 2);
        assert_eq!(dbl.len(), pcm.len() * 2);
        assert!(half.iter().all(|s| s.is_finite()));
        assert!(dbl.iter().all(|s| s.is_finite()));
    }
}
