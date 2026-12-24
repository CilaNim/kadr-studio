use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{MlError, MlResult};

const WHISPER_SAMPLE_RATE_HZ: usize = 16_000;
const VAD_FRAME_SAMPLES: usize = 320; // 20 ms at 16 kHz
const VAD_FRAME_MS: u64 = 20;
const MIN_SPEECH_MS: u64 = 180;
const MIN_SILENCE_GAP_MS: u64 = 240;
const HANGOVER_FRAMES: usize = 4;

/// Whisper model size selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhisperModelSize {
    Tiny,
    Base,
    Small,
}

impl WhisperModelSize {
    /// Maps this size tier to its registry id in [`crate::ModelManager`].
    pub fn model_id(self) -> &'static str {
        match self {
            Self::Tiny => "whisper-tiny",
            Self::Base => "whisper-base",
            Self::Small => "whisper-small",
        }
    }
}

/// Transcription language selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhisperLanguage {
    Auto,
    Russian,
    English,
}

impl WhisperLanguage {
    /// Returns the ISO-639-1 code used by Whisper (`None` for automatic detection).
    pub fn as_whisper_code(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Russian => Some("ru"),
            Self::English => Some("en"),
        }
    }
}

/// Options controlling Whisper speech-to-text segmentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscribeOptions {
    pub model: WhisperModelSize,
    pub language: WhisperLanguage,
    pub max_chars_per_cue: usize,
    pub max_cue_duration_ms: u64,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            model: WhisperModelSize::Tiny,
            language: WhisperLanguage::Auto,
            max_chars_per_cue: 42,
            max_cue_duration_ms: 4_000,
        }
    }
}

/// Progress update emitted during background transcription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeProgress {
    pub fraction: f32,
    pub processed_ms: u64,
    pub total_ms: u64,
    pub stage: String,
}

/// Single editable subtitle cue produced by transcription or imported from `.srt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleSegment {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub style_preset_id: Option<String>,
}

/// Updates the text of the subtitle cue matching `index` (1-based SRT index).
pub fn update_segment_text(
    segments: &mut [SubtitleSegment],
    index: usize,
    new_text: impl Into<String>,
) -> MlResult<()> {
    let seg = segments
        .iter_mut()
        .find(|s| s.index == index)
        .ok_or_else(|| MlError::InvalidParameter(format!("subtitle index {index} not found")))?;
    seg.text = new_text.into().trim().to_string();
    Ok(())
}

/// Applies a single style preset id (or clears it with `None`) to every subtitle cue.
pub fn apply_style_to_all(segments: &mut [SubtitleSegment], style_preset_id: Option<String>) {
    for seg in segments {
        seg.style_preset_id = style_preset_id.clone();
    }
}

/// Formats milliseconds as an SRT timestamp (`HH:MM:SS,mmm`).
pub fn format_srt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

/// Parses an SRT timestamp (`HH:MM:SS,mmm`, also tolerating `.` as millisecond separator).
pub fn parse_srt_timestamp(input: &str) -> MlResult<u64> {
    let trimmed = input.trim();
    let (hms, ms_str) = trimmed
        .split_once(',')
        .or_else(|| trimmed.split_once('.'))
        .ok_or_else(|| {
            MlError::InvalidParameter(format!("invalid SRT timestamp separator: '{trimmed}'"))
        })?;

    let mut parts = hms.split(':');
    let hours: u64 = parts
        .next()
        .ok_or_else(|| MlError::InvalidParameter(format!("missing hours in '{trimmed}'")))?
        .trim()
        .parse()
        .map_err(|_| MlError::InvalidParameter(format!("invalid hours in '{trimmed}'")))?;
    let minutes: u64 = parts
        .next()
        .ok_or_else(|| MlError::InvalidParameter(format!("missing minutes in '{trimmed}'")))?
        .trim()
        .parse()
        .map_err(|_| MlError::InvalidParameter(format!("invalid minutes in '{trimmed}'")))?;
    let seconds: u64 = parts
        .next()
        .ok_or_else(|| MlError::InvalidParameter(format!("missing seconds in '{trimmed}'")))?
        .trim()
        .parse()
        .map_err(|_| MlError::InvalidParameter(format!("invalid seconds in '{trimmed}'")))?;
    if parts.next().is_some() || minutes >= 60 || seconds >= 60 {
        return Err(MlError::InvalidParameter(format!(
            "out-of-range SRT timestamp: '{trimmed}'"
        )));
    }
    let millis: u64 = ms_str
        .trim()
        .parse()
        .map_err(|_| MlError::InvalidParameter(format!("invalid milliseconds in '{trimmed}'")))?;
    if millis >= 1_000 {
        return Err(MlError::InvalidParameter(format!(
            "milliseconds must be < 1000 in '{trimmed}'"
        )));
    }

    Ok(hours * 3_600_000 + minutes * 60_000 + seconds * 1_000 + millis)
}

/// Parses UTF-8 `.srt` subtitle content (handles BOM, `\r\n`, multiline cues, RU/EN Unicode).
pub fn parse_srt(input: &str) -> MlResult<Vec<SubtitleSegment>> {
    let cleaned = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");

    let mut segments = Vec::new();
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }

        let (index, timing_line_idx) = if let Ok(parsed_idx) = lines[0].trim().parse::<usize>() {
            (parsed_idx, 1)
        } else {
            (segments.len() + 1, 0)
        };

        let timing_line = lines.get(timing_line_idx).ok_or_else(|| {
            MlError::InvalidParameter(format!("missing timing line in SRT block #{index}"))
        })?;

        let (start_str, end_str) = timing_line.split_once("-->").ok_or_else(|| {
            MlError::InvalidParameter(format!("invalid timing line in SRT block: '{timing_line}'"))
        })?;
        let start_ms = parse_srt_timestamp(start_str)?;
        let end_ms = parse_srt_timestamp(end_str)?;
        if end_ms < start_ms {
            return Err(MlError::InvalidParameter(format!(
                "SRT cue #{index} end_ms ({end_ms}) precedes start_ms ({start_ms})"
            )));
        }

        let text = lines[timing_line_idx + 1..].join("\n");
        segments.push(SubtitleSegment {
            index,
            start_ms,
            end_ms,
            text,
            style_preset_id: None,
        });
    }

    Ok(segments)
}

/// Serializes subtitle cues into standard UTF-8 `.srt` format.
pub fn serialize_srt(segments: &[SubtitleSegment]) -> String {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let idx = i + 1;
        out.push_str(&format!(
            "{idx}\n{} --> {}\n{}\n",
            format_srt_timestamp(seg.start_ms),
            format_srt_timestamp(seg.end_ms),
            seg.text
        ));
    }
    out
}

/// Reads and parses an `.srt` file from disk.
pub fn read_srt_file(path: &Path) -> MlResult<Vec<SubtitleSegment>> {
    let content = fs::read_to_string(path)?;
    parse_srt(&content)
}

/// Writes subtitle cues to an `.srt` file on disk.
pub fn write_srt_file(path: &Path, segments: &[SubtitleSegment]) -> MlResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let content = serialize_srt(segments);
    fs::write(path, content)?;
    Ok(())
}

/// Splits a long cue into word-bounded pieces respecting `max_chars` and `max_duration_ms`.
pub fn split_cue_text(
    text: &str,
    start_ms: u64,
    end_ms: u64,
    max_chars: usize,
    max_duration_ms: u64,
) -> Vec<(u64, u64, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let max_chars = max_chars.max(1);
    let max_duration_ms = max_duration_ms.max(1);
    let duration = end_ms.saturating_sub(start_ms).max(1);
    let char_len = trimmed.chars().count();
    if char_len <= max_chars && duration <= max_duration_ms {
        return vec![(start_ms, end_ms, trimmed.to_string())];
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    for word in words {
        let candidate_len = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if !current.is_empty() && candidate_len > max_chars {
            chunks.push(current);
            current = word.to_string();
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }

    // Ensure duration constraint is respected too.
    let min_time_parts = duration.div_ceil(max_duration_ms) as usize;
    if chunks.len() < min_time_parts && chunks.len() == 1 {
        let mut out = Vec::with_capacity(min_time_parts);
        let step = duration / min_time_parts as u64;
        for i in 0..min_time_parts {
            let cs = start_ms + i as u64 * step;
            let ce = if i + 1 == min_time_parts {
                end_ms
            } else {
                start_ms + (i as u64 + 1) * step
            };
            out.push((cs, ce, chunks[0].clone()));
        }
        return out;
    }

    let total_chars: usize = chunks.iter().map(|c| c.chars().count().max(1)).sum();
    let chunk_count = chunks.len();
    let mut cursor = start_ms;
    let mut out = Vec::with_capacity(chunk_count);
    for (i, chunk) in chunks.into_iter().enumerate() {
        let chunk_chars = chunk.chars().count().max(1);
        let chunk_end = if i + 1 == chunk_count || cursor >= end_ms {
            end_ms
        } else {
            let share = (duration as u128 * chunk_chars as u128) / total_chars.max(1) as u128;
            (cursor + (share as u64).max(1)).min(end_ms)
        };
        out.push((cursor, chunk_end, chunk));
        cursor = chunk_end;
    }
    if let Some(last) = out.last_mut() {
        last.1 = end_ms;
    }
    out
}

/// Speech-to-text engine wrapping `whisper-rs` when compiled with `--features whisper-native`
/// and a real pure-Rust energy/ZCR VAD segmenter otherwise.
#[derive(Debug, Default, Clone)]
pub struct WhisperEngine;

impl WhisperEngine {
    pub fn new() -> Self {
        Self
    }

    /// Returns `true` when compiled with native `whisper-rs` inference support.
    pub fn is_native_enabled() -> bool {
        cfg!(feature = "whisper-native")
    }

    /// Runs transcription asynchronously on a background blocking thread with progress
    /// updates and cooperative cancellation.
    pub async fn transcribe_pcm_f32_16k<F>(
        &self,
        pcm: Vec<f32>,
        options: TranscribeOptions,
        model_path: Option<PathBuf>,
        cancel: Arc<AtomicBool>,
        on_progress: F,
    ) -> MlResult<Vec<SubtitleSegment>>
    where
        F: FnMut(TranscribeProgress) + Send + 'static,
    {
        tokio::task::spawn_blocking(move || {
            Self::transcribe_pcm_f32_16k_sync(&pcm, &options, model_path.as_deref(), &cancel, on_progress)
        })
        .await
        .map_err(|e| MlError::Inference(format!("whisper worker task failed: {e}")))?
    }

    /// Synchronous transcription entry point for blocking worker threads and tests.
    pub fn transcribe_pcm_f32_16k_sync<F>(
        pcm: &[f32],
        options: &TranscribeOptions,
        model_path: Option<&Path>,
        cancel: &Arc<AtomicBool>,
        mut on_progress: F,
    ) -> MlResult<Vec<SubtitleSegment>>
    where
        F: FnMut(TranscribeProgress),
    {
        validate_options(options)?;
        if pcm.iter().any(|s| !s.is_finite()) {
            return Err(MlError::InvalidParameter(
                "PCM buffer contains non-finite samples".to_string(),
            ));
        }

        if cancel.load(Ordering::Acquire) {
            return Err(MlError::Cancelled);
        }

        let total_ms = (pcm.len() as u64 * 1_000) / WHISPER_SAMPLE_RATE_HZ as u64;
        if pcm.is_empty() {
            on_progress(TranscribeProgress {
                fraction: 1.0,
                processed_ms: 0,
                total_ms: 0,
                stage: "done".to_string(),
            });
            return Ok(Vec::new());
        }

        #[cfg(feature = "whisper-native")]
        {
            if let Some(path) = model_path {
                return run_whisper_native(pcm, options, path, cancel, &mut on_progress, total_ms);
            }
        }
        let _ = model_path;

        run_vad_fallback(pcm, options, cancel, &mut on_progress, total_ms)
    }
}

fn validate_options(options: &TranscribeOptions) -> MlResult<()> {
    if options.max_chars_per_cue == 0 {
        return Err(MlError::InvalidParameter(
            "max_chars_per_cue must be > 0".to_string(),
        ));
    }
    if options.max_cue_duration_ms == 0 {
        return Err(MlError::InvalidParameter(
            "max_cue_duration_ms must be > 0".to_string(),
        ));
    }
    Ok(())
}

fn frame_rms_and_zcr(frame: &[f32]) -> (f32, f32) {
    if frame.is_empty() {
        return (0.0, 0.0);
    }
    let mut energy = 0.0f64;
    let mut zero_crossings = 0usize;
    let mut prev = frame[0];
    for &sample in frame {
        let s = sample as f64;
        energy += s * s;
        if (sample >= 0.0 && prev < 0.0) || (sample < 0.0 && prev >= 0.0) {
            zero_crossings += 1;
        }
        prev = sample;
    }
    let rms = (energy / frame.len() as f64).sqrt() as f32;
    let zcr = zero_crossings as f32 / frame.len() as f32;
    (rms, zcr)
}

fn run_vad_fallback<F>(
    pcm: &[f32],
    options: &TranscribeOptions,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut F,
    total_ms: u64,
) -> MlResult<Vec<SubtitleSegment>>
where
    F: FnMut(TranscribeProgress),
{
    let num_frames = pcm.len().div_ceil(VAD_FRAME_SAMPLES);
    let mut energies = Vec::with_capacity(num_frames);
    let mut zcrs = Vec::with_capacity(num_frames);

    for (frame_idx, chunk) in pcm.chunks(VAD_FRAME_SAMPLES).enumerate() {
        if frame_idx.is_multiple_of(8) && cancel.load(Ordering::Acquire) {
            return Err(MlError::Cancelled);
        }
        let (rms, zcr) = frame_rms_and_zcr(chunk);
        energies.push(rms);
        zcrs.push(zcr);

        if frame_idx.is_multiple_of(16) || frame_idx + 1 == num_frames {
            let processed_ms = ((frame_idx + 1) as u64 * VAD_FRAME_MS).min(total_ms);
            let fraction = ((frame_idx + 1) as f32 / num_frames.max(1) as f32) * 0.8;
            on_progress(TranscribeProgress {
                fraction: fraction.clamp(0.0, 0.8),
                processed_ms,
                total_ms,
                stage: "analyzing_vad".to_string(),
            });
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Err(MlError::Cancelled);
    }

    // Adaptive noise floor from the 20th percentile energy.
    let mut sorted_e = energies.clone();
    sorted_e.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted_e[sorted_e.len() / 5];
    let energy_threshold = (noise_floor * 3.0).max(0.015);

    // Build speech mask using energy + speech-range ZCR with hangover smoothing.
    let mut raw_regions: Vec<(u64, u64)> = Vec::new();
    let mut in_speech = false;
    let mut region_start_frame = 0usize;
    let mut hangover = 0usize;

    for (i, (&rms, &zcr)) in energies.iter().zip(zcrs.iter()).enumerate() {
        let is_voiced = rms >= energy_threshold && (0.005..=0.45).contains(&zcr);

        if is_voiced {
            if !in_speech {
                in_speech = true;
                region_start_frame = i;
            }
            hangover = HANGOVER_FRAMES;
        } else if in_speech {
            if hangover > 0 {
                hangover -= 1;
            } else {
                let start_ms = region_start_frame as u64 * VAD_FRAME_MS;
                let end_ms = (i as u64 * VAD_FRAME_MS).min(total_ms);
                if end_ms.saturating_sub(start_ms) >= MIN_SPEECH_MS {
                    raw_regions.push((start_ms, end_ms));
                }
                in_speech = false;
            }
        }
    }
    if in_speech {
        let start_ms = region_start_frame as u64 * VAD_FRAME_MS;
        let end_ms = total_ms;
        if end_ms.saturating_sub(start_ms) >= MIN_SPEECH_MS {
            raw_regions.push((start_ms, end_ms));
        }
    }

    // Merge short silence gaps.
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (s, e) in raw_regions {
        if let Some(last) = merged.last_mut() {
            if s.saturating_sub(last.1) < MIN_SILENCE_GAP_MS {
                last.1 = e;
                continue;
            }
        }
        merged.push((s, e));
    }

    on_progress(TranscribeProgress {
        fraction: 0.9,
        processed_ms: total_ms,
        total_ms,
        stage: "segmenting".to_string(),
    });

    let mut segments = Vec::new();
    let label_prefix = match options.language {
        WhisperLanguage::Russian => "Фрагмент речи",
        WhisperLanguage::English | WhisperLanguage::Auto => "Speech segment",
    };

    let mut next_index = 1usize;
    for (region_idx, (start_ms, end_ms)) in merged.into_iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err(MlError::Cancelled);
        }
        let duration = end_ms.saturating_sub(start_ms);
        let parts = duration.div_ceil(options.max_cue_duration_ms).max(1);
        let step = duration / parts;
        for part in 0..parts {
            let ps = start_ms + part * step;
            let pe = if part + 1 == parts {
                end_ms
            } else {
                start_ms + (part + 1) * step
            };
            let text = if parts > 1 {
                format!("{label_prefix} {} ({}/{})", region_idx + 1, part + 1, parts)
            } else {
                format!("{label_prefix} {}", region_idx + 1)
            };
            for (cs, ce, cue_text) in split_cue_text(
                &text,
                ps,
                pe,
                options.max_chars_per_cue,
                options.max_cue_duration_ms,
            ) {
                segments.push(SubtitleSegment {
                    index: next_index,
                    start_ms: cs,
                    end_ms: ce,
                    text: cue_text,
                    style_preset_id: None,
                });
                next_index += 1;
            }
        }
    }

    on_progress(TranscribeProgress {
        fraction: 1.0,
        processed_ms: total_ms,
        total_ms,
        stage: "done".to_string(),
    });

    Ok(segments)
}

#[cfg(feature = "whisper-native")]
fn run_whisper_native<F>(
    pcm: &[f32],
    options: &TranscribeOptions,
    model_path: &Path,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut F,
    total_ms: u64,
) -> MlResult<Vec<SubtitleSegment>>
where
    F: FnMut(TranscribeProgress),
{
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    let path_str = model_path
        .to_str()
        .ok_or_else(|| MlError::InvalidParameter("non-UTF-8 model path".to_string()))?;
    let ctx = WhisperContext::new_with_params(path_str, WhisperContextParameters::default())
        .map_err(|e| MlError::Inference(format!("failed to load whisper model: {e}")))?;
    let mut state = ctx
        .create_state()
        .map_err(|e| MlError::Inference(format!("failed to create whisper state: {e}")))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(options.language.as_whisper_code());
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);

    let abort_flag = Arc::clone(cancel);
    params.set_abort_callback_safe(move || abort_flag.load(Ordering::Acquire));

    on_progress(TranscribeProgress {
        fraction: 0.05,
        processed_ms: 0,
        total_ms,
        stage: "inferencing".to_string(),
    });

    state
        .full(params, pcm)
        .map_err(|e| {
            if cancel.load(Ordering::Acquire) {
                MlError::Cancelled
            } else {
                MlError::Inference(format!("whisper inference failed: {e}"))
            }
        })?;

    if cancel.load(Ordering::Acquire) {
        return Err(MlError::Cancelled);
    }

    let n_segments = state
        .full_n_segments()
        .map_err(|e| MlError::Inference(format!("failed to read segment count: {e}")))?;

    let mut out = Vec::new();
    let mut next_index = 1usize;
    for i in 0..n_segments {
        let raw_text = state
            .full_get_segment_text(i)
            .map_err(|e| MlError::Inference(format!("failed to read segment {i} text: {e}")))?;
        let t0 = state
            .full_get_segment_t0(i)
            .map_err(|e| MlError::Inference(format!("failed to read segment {i} t0: {e}")))?;
        let t1 = state
            .full_get_segment_t1(i)
            .map_err(|e| MlError::Inference(format!("failed to read segment {i} t1: {e}")))?;
        let start_ms = (t0.max(0) as u64) * 10;
        let end_ms = (t1.max(0) as u64) * 10;
        for (cs, ce, cue_text) in split_cue_text(
            &raw_text,
            start_ms,
            end_ms.max(start_ms + 100),
            options.max_chars_per_cue,
            options.max_cue_duration_ms,
        ) {
            out.push(SubtitleSegment {
                index: next_index,
                start_ms: cs,
                end_ms: ce,
                text: cue_text,
                style_preset_id: None,
            });
            next_index += 1;
        }
    }

    on_progress(TranscribeProgress {
        fraction: 1.0,
        processed_ms: total_ms,
        total_ms,
        stage: "done".to_string(),
    });

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_test_audio_two_bursts() -> Vec<f32> {
        let total = WHISPER_SAMPLE_RATE_HZ * 3; // 3 seconds
        let mut pcm = vec![0.0f32; total];
        // Speech-like tone burst 1: 0.3s..1.0s (440 Hz + harmonic -> realistic ZCR ~0.055)
        for (i, sample) in pcm
            .iter_mut()
            .enumerate()
            .take(WHISPER_SAMPLE_RATE_HZ)
            .skip(WHISPER_SAMPLE_RATE_HZ * 3 / 10)
        {
            let t = i as f32 / WHISPER_SAMPLE_RATE_HZ as f32;
            *sample = 0.25 * (2.0 * PI * 440.0 * t).sin() + 0.1 * (2.0 * PI * 880.0 * t).sin();
        }
        // Burst 2: 1.8s..2.6s
        for (i, sample) in pcm
            .iter_mut()
            .enumerate()
            .take(WHISPER_SAMPLE_RATE_HZ * 26 / 10)
            .skip(WHISPER_SAMPLE_RATE_HZ * 18 / 10)
        {
            let t = i as f32 / WHISPER_SAMPLE_RATE_HZ as f32;
            *sample = 0.25 * (2.0 * PI * 330.0 * t).sin() + 0.08 * (2.0 * PI * 660.0 * t).sin();
        }
        pcm
    }

    #[tokio::test]
    async fn whisper_background_progress_and_vad_segmentation() {
        let engine = WhisperEngine::new();
        let pcm = make_test_audio_two_bursts();
        let options = TranscribeOptions {
            model: WhisperModelSize::Tiny,
            language: WhisperLanguage::Russian,
            max_chars_per_cue: 42,
            max_cue_duration_ms: 4_000,
        };
        let progress_events = Arc::new(parking_lot::Mutex::new(Vec::<f32>::new()));
        let pe = Arc::clone(&progress_events);

        let segments = engine
            .transcribe_pcm_f32_16k(
                pcm,
                options,
                None,
                Arc::new(AtomicBool::new(false)),
                move |p| {
                    pe.lock().push(p.fraction);
                },
            )
            .await
            .expect("transcribe");

        assert_eq!(segments.len(), 2);
        assert!(segments[0].start_ms >= 250 && segments[0].start_ms <= 360);
        assert!(segments[1].start_ms >= 1_750 && segments[1].start_ms <= 1_860);
        assert!(segments[0].text.contains("Фрагмент речи"));

        let events = progress_events.lock();
        assert!(events.len() >= 3);
        assert!((*events.last().expect("last") - 1.0).abs() < 1e-4);
    }

    #[tokio::test]
    async fn whisper_cancel_aborts_cleanly() {
        let engine = WhisperEngine::new();
        let pcm = make_test_audio_two_bursts();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = Arc::clone(&cancel);

        let err = engine
            .transcribe_pcm_f32_16k(
                pcm,
                TranscribeOptions::default(),
                None,
                cancel,
                move |p| {
                    if p.fraction > 0.0 {
                        cancel_trigger.store(true, Ordering::Release);
                    }
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, MlError::Cancelled));
    }

    #[test]
    fn inline_edit_and_style_apply_work() {
        let mut segs = vec![
            SubtitleSegment {
                index: 1,
                start_ms: 0,
                end_ms: 1_200,
                text: "Привет мир".to_string(),
                style_preset_id: None,
            },
            SubtitleSegment {
                index: 2,
                start_ms: 1_300,
                end_ms: 2_500,
                text: "Hello world".to_string(),
                style_preset_id: None,
            },
        ];

        update_segment_text(&mut segs, 1, "  Привет, Kadr Studio!  ").expect("edit");
        assert_eq!(segs[0].text, "Привет, Kadr Studio!");
        assert!(update_segment_text(&mut segs, 99, "missing").is_err());

        apply_style_to_all(&mut segs, Some("bold_yellow_stroke".to_string()));
        assert_eq!(
            segs[0].style_preset_id.as_deref(),
            Some("bold_yellow_stroke")
        );
        assert_eq!(
            segs[1].style_preset_id.as_deref(),
            Some("bold_yellow_stroke")
        );
    }

    #[test]
    fn srt_roundtrip_preserves_russian_and_english_unicode() {
        let original = vec![
            SubtitleSegment {
                index: 1,
                start_ms: 120,
                end_ms: 2_450,
                text: "Привет, мир!\nВторая строка субтитров".to_string(),
                style_preset_id: None,
            },
            SubtitleSegment {
                index: 2,
                start_ms: 3_000,
                end_ms: 65_789,
                text: "On-demand Whisper subtitles in Kadr Studio".to_string(),
                style_preset_id: None,
            },
        ];

        let srt = serialize_srt(&original);
        assert!(srt.contains("00:00:00,120 --> 00:00:02,450"));
        assert!(srt.contains("00:01:05,789"));

        let with_bom_crlf = format!("\u{feff}{}", srt.replace('\n', "\r\n"));
        let parsed = parse_srt(&with_bom_crlf).expect("parse");
        assert_eq!(parsed, original);

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let file = std::env::temp_dir().join(format!("kadr_srt_{nanos}.srt"));
        write_srt_file(&file, &original).expect("write");
        let loaded = read_srt_file(&file).expect("read");
        assert_eq!(loaded, original);
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn split_cue_text_handles_zero_limits_without_panicking() {
        let parts = split_cue_text("hello world", 0, 1_000, 0, 0);
        assert!(!parts.is_empty());
        assert_eq!(parts.first().map(|p| p.0), Some(0));
        assert_eq!(parts.last().map(|p| p.1), Some(1_000));
    }
}
