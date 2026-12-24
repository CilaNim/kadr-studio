use engine_audio::{detect_beats, BeatDensity};
use engine_timeline::MediaId;
use serde::{Deserialize, Serialize};

use crate::config::{FrameSample, MusicTrackInput, SourceMediaInput};

/// Normalized average luma below which a frame is treated as black/blank.
pub const BLACK_LUMA_THRESHOLD: f32 = 0.045;

/// Normalized average luma above which a frame is treated as overexposed/blown out.
pub const OVEREXPOSED_LUMA_THRESHOLD: f32 = 0.955;

/// Minimum normalized Laplacian sharpness required to avoid blur rejection.
pub const BLUR_SHARPNESS_THRESHOLD: f32 = 0.04;

/// High frame-to-frame motion threshold used together with low sharpness for shake detection.
pub const SHAKE_MOTION_THRESHOLD: f32 = 0.72;

/// Sharpness ceiling below which extreme motion is flagged as handheld shake.
pub const SHAKE_SHARPNESS_CEIL: f32 = 0.25;

/// Shot boundary change score threshold.
pub const SHOT_BOUNDARY_THRESHOLD: f32 = 0.32;

/// Minimum speech ratio required when `trim_silence` is enabled on a clip with audio.
pub const SILENCE_SPEECH_RATIO_THRESHOLD: f32 = 0.08;

/// Maximum window length when subdividing long continuous shots (3.5 s).
pub const MAX_SEGMENT_WINDOW_US: i64 = 3_500_000;

/// Minimum valid segment span extracted from a source (150 ms).
pub const MIN_SEGMENT_WINDOW_US: i64 = 150_000;

/// Number of numeric segment features fed to scoring models.
pub const FEATURE_VECTOR_LEN: usize = 12;

/// Extracted visual/audio features for one candidate segment inside a source media asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateSegment {
    pub source_index: usize,
    pub media_id: MediaId,
    pub label: String,
    pub source_in_us: i64,
    pub source_out_us: i64,
    pub sharpness: f32,
    pub motion: f32,
    pub avg_luma: f32,
    pub exposure_quality: f32,
    pub shake_penalty: f32,
    pub subject_score: f32,
    pub speech_ratio: f32,
    pub is_black: bool,
    pub is_overexposed: bool,
    pub is_blurry: bool,
    pub is_shaky: bool,
    pub is_silent: bool,
    pub is_rejected: bool,
}

impl CandidateSegment {
    /// Duration of this candidate segment in microseconds.
    pub const fn duration_us(&self) -> i64 {
        if self.source_out_us > self.source_in_us {
            self.source_out_us - self.source_in_us
        } else {
            0
        }
    }

    /// Exports normalized numeric features in `[0.0, 1.0]` for ML/ONNX scoring.
    pub fn to_feature_vector(&self) -> [f32; FEATURE_VECTOR_LEN] {
        let dur_norm = (self.duration_us() as f32 / 6_000_000.0).clamp(0.0, 1.0);
        let luma_center_dist = (self.avg_luma - 0.5).abs() * 2.0;
        [
            self.sharpness.clamp(0.0, 1.0),
            self.motion.clamp(0.0, 1.0),
            self.avg_luma.clamp(0.0, 1.0),
            self.exposure_quality.clamp(0.0, 1.0),
            self.shake_penalty.clamp(0.0, 1.0),
            self.subject_score.clamp(0.0, 1.0),
            self.speech_ratio.clamp(0.0, 1.0),
            dur_norm,
            luma_center_dist.clamp(0.0, 1.0),
            if self.is_black || self.is_overexposed {
                1.0
            } else {
                0.0
            },
            if self.is_blurry || self.is_shaky {
                1.0
            } else {
                0.0
            },
            if self.is_silent { 1.0 } else { 0.0 },
        ]
    }
}

/// Extracted musical timing and energy structure for beat-synced assembly.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MusicAnalysis {
    pub beat_markers_us: Vec<i64>,
    pub beat_strengths: Vec<f32>,
    pub rms_envelope: Vec<f32>,
    pub window_duration_us: i64,
    pub energy_drops_us: Vec<i64>,
    pub estimated_bpm: f32,
}

/// Computes normalized Laplacian variance sharpness in `[0.0, 1.0]`.
///
/// Constant/blurred images score near `0.0`; crisp edges score significantly higher.
pub fn compute_laplacian_sharpness(luma: &[u8], w: u32, h: u32) -> f32 {
    let width = w as usize;
    let height = h as usize;
    if width < 3 || height < 3 || luma.len() < width.saturating_mul(height) {
        return 0.0;
    }

    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    let mut count = 0_u64;

    for y in 1..(height - 1) {
        let row = y * width;
        let row_up = (y - 1) * width;
        let row_dn = (y + 1) * width;
        for x in 1..(width - 1) {
            let center = f64::from(luma[row + x]);
            let lap = (f64::from(luma[row_up + x])
                + f64::from(luma[row_dn + x])
                + f64::from(luma[row + x - 1])
                + f64::from(luma[row + x + 1])
                - 4.0 * center)
                / 255.0;
            sum += lap;
            sum_sq += lap * lap;
            count += 1;
        }
    }

    if count == 0 {
        return 0.0;
    }
    let inv = 1.0 / count as f64;
    let mean = sum * inv;
    let variance = (sum_sq * inv - mean * mean).max(0.0);
    if !variance.is_finite() {
        return 0.0;
    }
    (variance / 0.12).clamp(0.0, 1.0) as f32
}

/// Computes mean normalized absolute luma delta between two frames in `[0.0, 1.0]`.
pub fn compute_motion_delta(prev_luma: &[u8], curr_luma: &[u8]) -> f32 {
    let len = prev_luma.len().min(curr_luma.len());
    if len == 0 {
        return 0.0;
    }
    let sum_diff: u64 = prev_luma[..len]
        .iter()
        .zip(&curr_luma[..len])
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    let avg = sum_diff as f64 / (len as f64 * 255.0);
    avg.clamp(0.0, 1.0) as f32
}

/// Detects excessive handheld shake from high motion paired with low frame sharpness.
pub fn is_shaky_motion(motion: f32, sharpness: f32) -> bool {
    motion > SHAKE_MOTION_THRESHOLD && sharpness < SHAKE_SHARPNESS_CEIL
}

/// Computes `(avg_luma, is_black, is_overexposed)` for a single-channel luma frame.
pub fn compute_exposure_stats(luma: &[u8]) -> (f32, bool, bool) {
    if luma.is_empty() {
        return (0.0, true, false);
    }
    let sum: u64 = luma.iter().map(|&v| u64::from(v)).sum();
    let avg = (sum as f64 / (luma.len() as f64 * 255.0)).clamp(0.0, 1.0) as f32;
    (
        avg,
        avg < BLACK_LUMA_THRESHOLD,
        avg > OVEREXPOSED_LUMA_THRESHOLD,
    )
}

/// Computes a smooth exposure quality score in `[0.0, 1.0]` centered around mid-gray.
pub fn exposure_quality_from_luma(avg_luma: f32) -> f32 {
    if !avg_luma.is_finite() {
        return 0.0;
    }
    let dist = (avg_luma.clamp(0.0, 1.0) - 0.5).abs();
    (1.0 - dist * 1.85).clamp(0.0, 1.0)
}

fn luma_histogram_16(luma: &[u8]) -> [f32; 16] {
    let mut bins = [0u32; 16];
    for &v in luma {
        let idx = (usize::from(v) >> 4).min(15);
        bins[idx] += 1;
    }
    let inv = if luma.is_empty() {
        0.0
    } else {
        1.0 / luma.len() as f32
    };
    let mut out = [0.0_f32; 16];
    for (dst, &count) in out.iter_mut().zip(&bins) {
        *dst = count as f32 * inv;
    }
    out
}

fn histogram_l1_distance(a: &[f32; 16], b: &[f32; 16]) -> f32 {
    let sum: f32 = a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum();
    (sum * 0.5).clamp(0.0, 1.0)
}

/// Detects shot boundary frame indices using frame-to-frame motion and 16-bin histogram shifts.
///
/// Returned indices are strictly increasing and refer to the first frame of each new shot.
pub fn detect_shot_boundaries(frames: &[FrameSample]) -> Vec<usize> {
    if frames.len() < 2 {
        return Vec::new();
    }

    let mut boundaries = Vec::new();
    let mut prev = frames[0].to_analysis_luma();
    let mut prev_hist = prev.as_ref().map(|(_, _, l)| luma_histogram_16(l));

    for (idx, frame) in frames.iter().enumerate().skip(1) {
        let curr = frame.to_analysis_luma();
        if let (Some((_, _, p_luma)), Some((_, _, c_luma))) = (prev.as_ref(), curr.as_ref()) {
            let delta = compute_motion_delta(p_luma, c_luma);
            let curr_hist = luma_histogram_16(c_luma);
            let hist_diff = prev_hist
                .as_ref()
                .map_or(0.0, |ph| histogram_l1_distance(ph, &curr_hist));
            let combined = 0.55 * delta + 0.45 * hist_diff;
            if combined >= SHOT_BOUNDARY_THRESHOLD || hist_diff >= 0.45 {
                boundaries.push(idx);
            }
            prev_hist = Some(curr_hist);
        } else {
            prev_hist = curr.as_ref().map(|(_, _, l)| luma_histogram_16(l));
        }
        prev = curr;
    }

    boundaries
}

/// Computes an RMS energy envelope over interleaved PCM audio in windows of `window_ms`.
pub fn compute_rms_envelope(
    pcm: &[f32],
    channels: usize,
    sample_rate: u32,
    window_ms: u32,
) -> Vec<f32> {
    if pcm.is_empty() || channels == 0 || sample_rate == 0 || window_ms == 0 {
        return Vec::new();
    }
    let total_frames = pcm.len() / channels;
    let win_frames =
        ((u64::from(sample_rate) * u64::from(window_ms)) / 1000).max(1) as usize;
    let num_windows = total_frames.div_ceil(win_frames);
    let mut out = Vec::with_capacity(num_windows);

    let inv_ch = 1.0 / channels as f64;
    for win_idx in 0..num_windows {
        let start_f = win_idx * win_frames;
        let end_f = (start_f + win_frames).min(total_frames);
        let frames_in_win = end_f - start_f;
        if frames_in_win == 0 {
            continue;
        }
        let mut sq_sum = 0.0_f64;
        for f in start_f..end_f {
            let base = f * channels;
            let mut mono = 0.0_f64;
            for &s in &pcm[base..base + channels] {
                if s.is_finite() {
                    mono += f64::from(s);
                }
            }
            mono *= inv_ch;
            sq_sum += mono * mono;
        }
        let rms = (sq_sum / frames_in_win as f64).sqrt();
        out.push(rms.clamp(0.0, 1.0) as f32);
    }
    out
}

/// Detects major energy drops (quiet buildup followed by sudden loudness peak) in microseconds.
pub fn detect_energy_drops(rms_envelope: &[f32], window_duration_us: i64) -> Vec<i64> {
    if rms_envelope.len() < 6 || window_duration_us <= 0 {
        return Vec::new();
    }

    let mut sorted = rms_envelope.to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let peak = sorted[sorted.len() - 1];
    if peak < 0.05 {
        return Vec::new();
    }

    let lookback = 4_usize;
    let min_gap_windows = (1_500_000_i64 / window_duration_us).max(2) as usize;
    let mut drops = Vec::new();
    let mut last_idx: Option<usize> = None;

    for i in lookback..rms_envelope.len() {
        let curr = rms_envelope[i];
        let prev_slice = &rms_envelope[i - lookback..i];
        let prev_mean = prev_slice.iter().sum::<f32>() / prev_slice.len() as f32;
        let next_ok = i + 1 >= rms_envelope.len() || curr >= rms_envelope[i + 1] * 0.85;
        let jump = curr - prev_mean;

        let is_drop = curr >= median * 1.35 && jump >= peak * 0.25 && next_ok;
        let spaced = last_idx.is_none_or(|li| i.saturating_sub(li) >= min_gap_windows);
        if is_drop && spaced {
            drops.push(i as i64 * window_duration_us);
            last_idx = Some(i);
        }
    }

    drops
}

/// Estimates the fraction of active speech frames in `[0.0, 1.0]` using RMS energy and ZCR.
pub fn compute_speech_ratio(pcm: &[f32], channels: usize, sample_rate: u32) -> f32 {
    if pcm.is_empty() || channels == 0 || sample_rate == 0 {
        return 0.0;
    }
    let total_frames = pcm.len() / channels;
    let win_frames = (u64::from(sample_rate) * 20 / 1000).max(16) as usize;
    let num_windows = total_frames / win_frames;
    if num_windows == 0 {
        return 0.0;
    }

    let inv_ch = 1.0 / channels as f64;
    let mut active_windows = 0_usize;

    for win_idx in 0..num_windows {
        let start_f = win_idx * win_frames;
        let mut sq_sum = 0.0_f64;
        let mut prev_sign = 0_i8;
        let mut crossings = 0_usize;

        for f in start_f..(start_f + win_frames) {
            let base = f * channels;
            let mut mono = 0.0_f64;
            for &s in &pcm[base..base + channels] {
                if s.is_finite() {
                    mono += f64::from(s);
                }
            }
            mono *= inv_ch;
            sq_sum += mono * mono;

            let sign = if mono >= 0.0 { 1_i8 } else { -1_i8 };
            if f > start_f && sign != prev_sign {
                crossings += 1;
            }
            prev_sign = sign;
        }

        let rms = (sq_sum / win_frames as f64).sqrt();
        let zcr = crossings as f64 / win_frames as f64;
        if rms >= 0.015 && (0.005..=0.45).contains(&zcr) {
            active_windows += 1;
        }
    }

    (active_windows as f32 / num_windows as f32).clamp(0.0, 1.0)
}

/// Analyzes background music using `engine_audio::detect_beats`, RMS envelope, and drop detection.
pub fn analyze_music(music: &MusicTrackInput, density: BeatDensity) -> MusicAnalysis {
    let channels = usize::from(music.channels.max(1));
    let sample_rate = music.sample_rate;
    if music.pcm.is_empty() || sample_rate == 0 || music.duration_us <= 0 {
        return MusicAnalysis::default();
    }

    let markers = detect_beats(&music.pcm, channels, sample_rate, density).unwrap_or_default();
    let beat_markers_us: Vec<i64> = markers
        .iter()
        .map(|m| m.time_us.clamp(0, music.duration_us))
        .collect();
    let beat_strengths: Vec<f32> = markers.iter().map(|m| m.strength).collect();

    let window_ms = 50_u32;
    let window_duration_us = i64::from(window_ms) * 1_000;
    let rms_envelope = compute_rms_envelope(&music.pcm, channels, sample_rate, window_ms);
    let energy_drops_us = detect_energy_drops(&rms_envelope, window_duration_us);

    let estimated_bpm = if beat_markers_us.len() >= 2 {
        let intervals: Vec<i64> = beat_markers_us
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&d| (250_000..=2_000_000).contains(&d))
            .collect();
        if intervals.is_empty() {
            120.0
        } else {
            let mean_us = intervals.iter().sum::<i64>() as f64 / intervals.len() as f64;
            (60_000_000.0 / mean_us).clamp(60.0, 200.0) as f32
        }
    } else {
        120.0
    };

    MusicAnalysis {
        beat_markers_us,
        beat_strengths,
        rms_envelope,
        window_duration_us,
        energy_drops_us,
        estimated_bpm,
    }
}

fn slice_audio_for_span(
    pcm: &[f32],
    channels: usize,
    sample_rate: u32,
    start_us: i64,
    end_us: i64,
) -> &[f32] {
    if pcm.is_empty() || channels == 0 || sample_rate == 0 || end_us <= start_us {
        return &[];
    }
    let total_frames = pcm.len() / channels;
    let sr = f64::from(sample_rate);
    let start_f = ((start_us.max(0) as f64 * sr) / 1_000_000.0).floor() as usize;
    let end_f = ((end_us.max(0) as f64 * sr) / 1_000_000.0).ceil() as usize;
    let lo = start_f.min(total_frames) * channels;
    let hi = end_f.min(total_frames) * channels;
    if hi <= lo {
        &[]
    } else {
        &pcm[lo..hi]
    }
}

/// Splits a source media item along shot boundaries and analysis windows, computing visual/audio
/// quality metrics and marking defective or silent segments as rejected.
pub fn extract_video_segments(
    source: &SourceMediaInput,
    source_index: usize,
    trim_silence: bool,
) -> Vec<CandidateSegment> {
    if source.duration_us <= 0 {
        return Vec::new();
    }

    let has_audio = !source.audio_pcm.is_empty() && source.sample_rate > 0 && source.channels > 0;
    let channels = usize::from(source.channels.max(1));

    // When no sampled frames were provided, emit time-windowed neutral segments.
    if source.frames.is_empty() {
        let mut out = Vec::new();
        let mut cursor = 0_i64;
        while cursor < source.duration_us {
            let next = (cursor + MAX_SEGMENT_WINDOW_US).min(source.duration_us);
            if next - cursor < MIN_SEGMENT_WINDOW_US && !out.is_empty() {
                break;
            }
            let speech_ratio = if has_audio {
                let slice = slice_audio_for_span(
                    &source.audio_pcm,
                    channels,
                    source.sample_rate,
                    cursor,
                    next,
                );
                compute_speech_ratio(slice, channels, source.sample_rate)
            } else {
                0.5
            };
            let is_silent = trim_silence && has_audio && speech_ratio < SILENCE_SPEECH_RATIO_THRESHOLD;
            out.push(CandidateSegment {
                source_index,
                media_id: source.media_id,
                label: source.label.clone(),
                source_in_us: cursor,
                source_out_us: next,
                sharpness: 0.55,
                motion: 0.35,
                avg_luma: 0.5,
                exposure_quality: 0.9,
                shake_penalty: 0.0,
                subject_score: 0.5,
                speech_ratio,
                is_black: false,
                is_overexposed: false,
                is_blurry: false,
                is_shaky: false,
                is_silent,
                is_rejected: is_silent,
            });
            cursor = next;
        }
        return out;
    }

    // Build sorted frame list paired with downsampled luma.
    type AnalyzedFrame = (i64, u32, u32, Vec<u8>, Option<f32>);
    let mut analyzed: Vec<AnalyzedFrame> = source
        .frames
        .iter()
        .filter_map(|f| {
            let (w, h, luma) = f.to_analysis_luma()?;
            Some((
                f.timestamp_us.clamp(0, source.duration_us),
                w,
                h,
                luma,
                f.subject_mask_score.map(|s| {
                    if s.is_finite() {
                        s.clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }),
            ))
        })
        .collect();
    if analyzed.is_empty() {
        return Vec::new();
    }
    analyzed.sort_by_key(|item| item.0);

    // Detect shot boundaries on already-downsampled frames.
    let mut shot_starts = vec![0_usize];
    for (idx, pair) in analyzed.windows(2).enumerate() {
        let p_luma = &pair[0].3;
        let c_luma = &pair[1].3;
        let delta = compute_motion_delta(p_luma, c_luma);
        let hist_diff =
            histogram_l1_distance(&luma_histogram_16(p_luma), &luma_histogram_16(c_luma));
        if 0.55 * delta + 0.45 * hist_diff >= SHOT_BOUNDARY_THRESHOLD || hist_diff >= 0.45 {
            shot_starts.push(idx + 1);
        }
    }

    let mut segments = Vec::new();
    for (s_pos, &start_idx) in shot_starts.iter().enumerate() {
        let end_idx = shot_starts
            .get(s_pos + 1)
            .copied()
            .unwrap_or(analyzed.len());
        if start_idx >= end_idx {
            continue;
        }

        let shot_in_us = if s_pos == 0 {
            0
        } else {
            analyzed[start_idx].0
        };
        let shot_out_us = if s_pos + 1 == shot_starts.len() {
            source.duration_us
        } else {
            analyzed[end_idx].0
        };

        if shot_out_us <= shot_in_us {
            continue;
        }

        let shot_slice = &analyzed[start_idx..end_idx];
        let span_us = shot_out_us - shot_in_us;
        let num_chunks = (span_us.max(1) as u64)
            .div_ceil(MAX_SEGMENT_WINDOW_US.max(1) as u64)
            .max(1) as i64;
        let chunk_dur_us = span_us / num_chunks;

        for c in 0..num_chunks {
            let seg_in = shot_in_us + c * chunk_dur_us;
            let seg_out = if c + 1 == num_chunks {
                shot_out_us
            } else {
                seg_in + chunk_dur_us
            };
            if seg_out - seg_in < MIN_SEGMENT_WINDOW_US && num_chunks > 1 {
                continue;
            }

            let mut chunk_frames: Vec<usize> = shot_slice
                .iter()
                .enumerate()
                .filter(|(_, item)| (seg_in..=seg_out).contains(&item.0))
                .map(|(local_i, _)| local_i)
                .collect();
            if chunk_frames.is_empty() {
                let fallback_i = ((c as usize * shot_slice.len()) / num_chunks as usize)
                    .min(shot_slice.len() - 1);
                chunk_frames.push(fallback_i);
            }

            let mut sharp_sum = 0.0_f32;
            let mut luma_sum = 0.0_f32;
            let mut motion_sum = 0.0_f32;
            let mut motion_count = 0_u32;
            let mut shaky_count = 0_u32;
            let mut black_count = 0_u32;
            let mut over_count = 0_u32;
            let mut subject_sum = 0.0_f32;
            let mut subject_count = 0_u32;

            let mut prev_luma: Option<&[u8]> = None;
            for &local_i in &chunk_frames {
                let (_, w, h, ref luma, subject_opt) = shot_slice[local_i];
                let sharp = compute_laplacian_sharpness(luma, w, h);
                let (avg_l, blk, ovr) = compute_exposure_stats(luma);
                sharp_sum += sharp;
                luma_sum += avg_l;
                if blk {
                    black_count += 1;
                }
                if ovr {
                    over_count += 1;
                }
                if let Some(sub) = subject_opt {
                    subject_sum += sub;
                    subject_count += 1;
                }
                if let Some(prev) = prev_luma {
                    let delta = compute_motion_delta(prev, luma);
                    motion_sum += delta;
                    motion_count += 1;
                    if is_shaky_motion(delta, sharp) {
                        shaky_count += 1;
                    }
                }
                prev_luma = Some(luma.as_slice());
            }

            let n = chunk_frames.len() as f32;
            let sharpness = (sharp_sum / n).clamp(0.0, 1.0);
            let avg_luma = (luma_sum / n).clamp(0.0, 1.0);
            let motion = if motion_count > 0 {
                (motion_sum / motion_count as f32).clamp(0.0, 1.0)
            } else {
                0.25
            };
            let shake_penalty = if motion_count > 0 {
                (shaky_count as f32 / motion_count as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let subject_score = if subject_count > 0 {
                (subject_sum / subject_count as f32).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let exposure_quality = exposure_quality_from_luma(avg_luma);

            let is_black = avg_luma < BLACK_LUMA_THRESHOLD || (black_count as f32 / n) >= 0.7;
            let is_overexposed =
                avg_luma > OVEREXPOSED_LUMA_THRESHOLD || (over_count as f32 / n) >= 0.7;
            let is_blurry = sharpness < BLUR_SHARPNESS_THRESHOLD;
            let is_shaky = shake_penalty >= 0.5;

            let speech_ratio = if has_audio {
                let slice = slice_audio_for_span(
                    &source.audio_pcm,
                    channels,
                    source.sample_rate,
                    seg_in,
                    seg_out,
                );
                compute_speech_ratio(slice, channels, source.sample_rate)
            } else {
                0.5
            };
            let is_silent =
                trim_silence && has_audio && speech_ratio < SILENCE_SPEECH_RATIO_THRESHOLD;
            let is_rejected = is_black || is_overexposed || is_blurry || is_shaky || is_silent;

            segments.push(CandidateSegment {
                source_index,
                media_id: source.media_id,
                label: source.label.clone(),
                source_in_us: seg_in,
                source_out_us: seg_out,
                sharpness,
                motion,
                avg_luma,
                exposure_quality,
                shake_penalty,
                subject_score,
                speech_ratio,
                is_black,
                is_overexposed,
                is_blurry,
                is_shaky,
                is_silent,
                is_rejected,
            });
        }
    }

    segments
}
