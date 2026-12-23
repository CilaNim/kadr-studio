//! Audio DSP processors: STFT spectral-subtraction denoise, 5 voice changer presets,
//! and voiceover countdown + PCM16 RIFF WAV recorder/writer.

use std::f64::consts::PI;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::error::{validate_pcm, AudioError};
use crate::mixer::{soft_clip_limit, US_PER_SEC};
use crate::timestretch::{catmull_rom_resample, wsola_stretch};

/// STFT window size used for spectral-subtraction denoising.
const DENOISE_FFT_SIZE: usize = 1024;
/// STFT hop size (75% overlap for exact Hann COLA).
const DENOISE_HOP_SIZE: usize = 256;

/// Configuration for STFT spectral-subtraction denoising.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DenoiseConfig {
    /// Denoise strength in `0.0..=1.0` (`0.0` bypasses processing).
    pub intensity: f32,
    /// FFT size used for noise profiling and spectral subtraction.
    pub fft_size: usize,
    /// Hop size between STFT frames (typically `fft_size / 4`).
    pub hop_size: usize,
}

impl DenoiseConfig {
    /// Standard denoise configuration with the requested `intensity` (`0.0..=1.0`).
    pub fn with_intensity(intensity: f32) -> Self {
        Self {
            intensity,
            fft_size: DENOISE_FFT_SIZE,
            hop_size: DENOISE_HOP_SIZE,
        }
    }
}

/// Reduces stationary background noise using noise-floor profile estimation,
/// STFT spectral subtraction with oversubtraction & spectral floor, and an adaptive noise gate.
pub fn denoise(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    intensity: f32,
) -> Result<Vec<f32>, AudioError> {
    denoise_with_config(
        samples,
        channels,
        sample_rate,
        DenoiseConfig::with_intensity(intensity),
    )
}

/// Denoises interleaved PCM audio using an explicit [`DenoiseConfig`].
pub fn denoise_with_config(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    config: DenoiseConfig,
) -> Result<Vec<f32>, AudioError> {
    let total_frames = validate_pcm(samples, channels, sample_rate)?;
    if !config.intensity.is_finite() || !(0.0..=1.0).contains(&config.intensity) {
        return Err(AudioError::invalid(
            "intensity",
            format!("must be finite and in 0.0..=1.0, got {}", config.intensity),
        ));
    }
    if config.fft_size < 32 || !config.fft_size.is_multiple_of(2) {
        return Err(AudioError::invalid(
            "fft_size",
            "must be an even integer >= 32",
        ));
    }
    if config.hop_size == 0 || config.hop_size > config.fft_size / 2 {
        return Err(AudioError::invalid(
            "hop_size",
            "must be in 1..=fft_size/2",
        ));
    }
    if total_frames < config.fft_size || config.intensity <= 1e-6 {
        return Ok(samples.to_vec());
    }

    let mut out = vec![0.0_f32; samples.len()];
    let mut channel_buf = vec![0.0_f32; total_frames];

    for ch in 0..channels {
        for (i, slot) in channel_buf.iter_mut().enumerate() {
            let s = samples[i * channels + ch];
            *slot = if s.is_finite() { s } else { 0.0 };
        }
        let cleaned = denoise_mono(&channel_buf, config);
        for (i, &v) in cleaned.iter().enumerate() {
            out[i * channels + ch] = if v.is_finite() { v } else { 0.0 };
        }
    }

    Ok(out)
}

/// Estimates a per-bin noise magnitude spectrum for a mono signal.
///
/// Uses the quietest frames when silence/noise gaps exist (preserving colored noise profiles).
/// When the signal has continuous energy (e.g. a sustained sine tone + broadband noise),
/// falls back to the 20th percentile per bin capped by `2x` the cross-bin median so narrowband
/// tonal content is preserved.
pub fn estimate_noise_profile(
    mono: &[f32],
    fft_size: usize,
    hop_size: usize,
) -> Vec<f32> {
    let num_bins = fft_size / 2 + 1;
    if mono.len() < fft_size {
        return vec![0.0_f32; num_bins];
    }

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let window = periodic_hann(fft_size);
    let mut buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];

    let num_frames = (mono.len() - fft_size) / hop_size + 1;
    let mut frame_mags: Vec<Vec<f32>> = Vec::with_capacity(num_frames);
    let mut frame_rms: Vec<(usize, f32)> = Vec::with_capacity(num_frames);

    for f_idx in 0..num_frames {
        let start = f_idx * hop_size;
        let mut energy = 0.0_f32;
        for i in 0..fft_size {
            let x = mono[start + i] * window[i];
            energy += x * x;
            buf[i] = Complex::new(x, 0.0);
        }
        fft.process(&mut buf);
        let mags: Vec<f32> = buf[..num_bins].iter().map(|c| c.norm()).collect();
        frame_mags.push(mags);
        frame_rms.push((f_idx, (energy / fft_size as f32).sqrt()));
    }

    let mut rms_sorted = frame_rms.clone();
    rms_sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let median_rms = rms_sorted[rms_sorted.len() / 2].1;
    let quiet_count = (rms_sorted.len() / 5).max(1);
    let quiet_max_rms = rms_sorted[quiet_count - 1].1;

    if median_rms > 1e-8 && quiet_max_rms < 0.65 * median_rms {
        // Noise-only gaps exist: average the quietest 20% frames per bin.
        let mut profile = vec![0.0_f32; num_bins];
        for &(f_idx, _) in &rms_sorted[..quiet_count] {
            for (bin, acc) in profile.iter_mut().enumerate() {
                *acc += frame_mags[f_idx][bin];
            }
        }
        let inv = 1.0 / quiet_count as f32;
        for v in &mut profile {
            *v *= inv;
        }
        profile
    } else {
        // Continuous signal: take the 20th percentile per bin, capped to protect narrowband tones.
        let mut col = Vec::with_capacity(num_frames);
        let mut profile = Vec::with_capacity(num_bins);
        let pct_idx = (num_frames / 5).min(num_frames - 1);
        for bin in 0..num_bins {
            col.clear();
            for fm in &frame_mags {
                col.push(fm[bin]);
            }
            let (_, val, _) = col.select_nth_unstable_by(pct_idx, |a, b| a.total_cmp(b));
            profile.push(*val);
        }
        let mut sorted_prof = profile.clone();
        let mid = sorted_prof.len() / 2;
        let (_, cross_median, _) = sorted_prof.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        let cap = *cross_median * 2.0;
        for v in &mut profile {
            if *v > cap {
                *v = cap;
            }
        }
        profile
    }
}

fn denoise_mono(mono: &[f32], config: DenoiseConfig) -> Vec<f32> {
    let fft_size = config.fft_size;
    let hop_size = config.hop_size;
    let intensity = config.intensity;
    let num_bins = fft_size / 2 + 1;

    let noise_profile = estimate_noise_profile(mono, fft_size, hop_size);
    let noise_rms =
        (noise_profile.iter().map(|&v| v * v).sum::<f32>() / num_bins as f32).sqrt();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let ifft = planner.plan_fft_inverse(fft_size);

    let window = periodic_hann(fft_size);
    let oversub = 1.0 + 3.0 * intensity;
    let spectral_floor = (0.25 * (1.0 - intensity)).max(0.01);
    let inv_fft_size = 1.0 / fft_size as f32;
    let gate_thresh = noise_rms * (1.0 + 0.5 * intensity);
    let gate_atten = 1.0 - 0.85 * intensity;

    let mut out = vec![0.0_f32; mono.len()];
    let mut norm = vec![0.0_f32; mono.len()];
    let mut buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];
    let mut prev_gain = vec![1.0_f32; num_bins];

    let mut pos = 0_usize;
    while pos < mono.len() {
        let copy = fft_size.min(mono.len() - pos);
        for i in 0..copy {
            buf[i] = Complex::new(mono[pos + i] * window[i], 0.0);
        }
        for slot in &mut buf[copy..fft_size] {
            *slot = Complex::new(0.0, 0.0);
        }

        fft.process(&mut buf);

        let mut cleaned_energy = 0.0_f32;
        for bin in 0..num_bins {
            let mag = buf[bin].norm();
            let raw_gain = if mag > 1e-12 {
                let subtracted = (mag - oversub * noise_profile[bin]).max(spectral_floor * mag);
                (subtracted / mag).clamp(spectral_floor, 1.0)
            } else {
                spectral_floor
            };
            // Mild temporal smoothing reduces musical noise artifacts.
            let gain = 0.35 * prev_gain[bin] + 0.65 * raw_gain;
            prev_gain[bin] = gain;

            let c = buf[bin] * gain;
            cleaned_energy += c.norm_sqr();
            buf[bin] = c;
            if bin > 0 && bin < fft_size / 2 {
                buf[fft_size - bin] = c.conj();
            }
        }

        // Adaptive noise gate for residual quiet frames.
        let frame_rms = (cleaned_energy / num_bins as f32).sqrt();
        let gate_gain = if gate_thresh > 1e-10 && frame_rms < gate_thresh {
            gate_atten
        } else {
            1.0
        };

        ifft.process(&mut buf);

        for i in 0..copy {
            let w = window[i];
            let s = buf[i].re * inv_fft_size * w * gate_gain;
            out[pos + i] += s;
            norm[pos + i] += w * w;
        }

        pos += hop_size;
    }

    for (o, &w_sq) in out.iter_mut().zip(norm.iter()) {
        if w_sq > 1e-6 {
            *o /= w_sq;
        } else {
            *o = 0.0;
        }
    }
    out
}

fn periodic_hann(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| (0.5 * (1.0 - (2.0 * PI * i as f64 / len as f64).cos())) as f32)
        .collect()
}

/// Real DSP voice changer presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoiceChangerPreset {
    /// Bypass (original voice unchanged).
    None,
    /// Pitch raised (+7 semitones ≈ 1.5x) while preserving original duration.
    Chipmunk,
    /// Pitch lowered (-5 semitones ≈ 0.74x) while preserving original duration.
    Deep,
    /// 120 Hz ring-modulated metallic robot voice.
    Robot,
    /// Feedback delay-line echo (220 ms delay, 45% feedback, 45% wet mix).
    Echo,
    /// Cascaded Butterworth biquad bandpass (300–3400 Hz) with mild saturation.
    Telephone,
}

/// Applies the requested [`VoiceChangerPreset`] to interleaved PCM audio.
pub fn apply_voice_changer(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    preset: VoiceChangerPreset,
) -> Result<Vec<f32>, AudioError> {
    let total_frames = validate_pcm(samples, channels, sample_rate)?;
    if total_frames == 0 || preset == VoiceChangerPreset::None {
        return Ok(samples.to_vec());
    }

    let out = match preset {
        VoiceChangerPreset::None => samples.to_vec(),
        VoiceChangerPreset::Chipmunk => pitch_shift_preserve_len(samples, channels, sample_rate, 1.5)?,
        VoiceChangerPreset::Deep => pitch_shift_preserve_len(samples, channels, sample_rate, 0.74)?,
        VoiceChangerPreset::Robot => apply_robot_ring_mod(samples, channels, sample_rate),
        VoiceChangerPreset::Echo => apply_echo_delay(samples, channels, sample_rate),
        VoiceChangerPreset::Telephone => apply_telephone_bandpass(samples, channels, sample_rate),
    };

    Ok(out
        .into_iter()
        .map(|s| if s.is_finite() { s } else { 0.0 })
        .collect())
}

fn pitch_shift_preserve_len(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    pitch_factor: f64,
) -> Result<Vec<f32>, AudioError> {
    // Step 1: varispeed resample shifts both pitch and speed by `pitch_factor`.
    let resampled = catmull_rom_resample(samples, channels, pitch_factor, sample_rate)?;
    // Step 2: WSOLA compensates speed by `1 / pitch_factor` to restore original duration.
    let mut shifted = wsola_stretch(&resampled, channels, 1.0 / pitch_factor, sample_rate, None)?;
    shifted.resize(samples.len(), 0.0);
    Ok(shifted)
}

fn apply_robot_ring_mod(samples: &[f32], channels: usize, sample_rate: u32) -> Vec<f32> {
    let carrier_hz = 120.0_f64;
    let total_frames = samples.len() / channels;
    let mut out = vec![0.0_f32; samples.len()];
    let sr = f64::from(sample_rate);
    for frame in 0..total_frames {
        let carrier = (2.0 * PI * carrier_hz * frame as f64 / sr).sin() as f32;
        let base = frame * channels;
        for ch in 0..channels {
            let x = sanitize(samples[base + ch]);
            let mod_sig = x * carrier;
            out[base + ch] = soft_clip_limit(0.85 * mod_sig + 0.15 * x);
        }
    }
    out
}

fn apply_echo_delay(samples: &[f32], channels: usize, sample_rate: u32) -> Vec<f32> {
    let delay_frames = ((f64::from(sample_rate) * 0.22).round() as usize).max(1);
    let feedback = 0.45_f32;
    let wet = 0.45_f32;
    let dry = 0.85_f32;

    let total_frames = samples.len() / channels;
    let mut delay_buf = vec![0.0_f32; delay_frames * channels];
    let mut write_idx = 0_usize;
    let mut out = vec![0.0_f32; samples.len()];

    for frame in 0..total_frames {
        let base = frame * channels;
        let d_base = write_idx * channels;
        for ch in 0..channels {
            let x = sanitize(samples[base + ch]);
            let delayed = delay_buf[d_base + ch];
            delay_buf[d_base + ch] = x + delayed * feedback;
            out[base + ch] = soft_clip_limit(dry * x + wet * delayed);
        }
        write_idx = (write_idx + 1) % delay_frames;
    }
    out
}

/// 2nd-order RBJ biquad filter state (Direct Form II Transposed).
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn highpass(sample_rate: u32, cutoff_hz: f64, q: f64) -> Self {
        let sr = f64::from(sample_rate);
        let fc = cutoff_hz.clamp(10.0, 0.45 * sr);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w0) * 0.5 / a0) as f32,
            b1: (-(1.0 + cos_w0) / a0) as f32,
            b2: ((1.0 + cos_w0) * 0.5 / a0) as f32,
            a1: (-2.0 * cos_w0 / a0) as f32,
            a2: ((1.0 - alpha) / a0) as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sample_rate: u32, cutoff_hz: f64, q: f64) -> Self {
        let sr = f64::from(sample_rate);
        let fc = cutoff_hz.clamp(20.0, 0.45 * sr);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w0) * 0.5 / a0) as f32,
            b1: ((1.0 - cos_w0) / a0) as f32,
            b2: ((1.0 - cos_w0) * 0.5 / a0) as f32,
            a1: (-2.0 * cos_w0 / a0) as f32,
            a2: ((1.0 - alpha) / a0) as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

fn apply_telephone_bandpass(samples: &[f32], channels: usize, sample_rate: u32) -> Vec<f32> {
    let butterworth_q = std::f64::consts::FRAC_1_SQRT_2;
    let mut hp_filters: Vec<Biquad> = (0..channels)
        .map(|_| Biquad::highpass(sample_rate, 300.0, butterworth_q))
        .collect();
    let mut lp_filters: Vec<Biquad> = (0..channels)
        .map(|_| Biquad::lowpass(sample_rate, 3400.0, butterworth_q))
        .collect();

    let drive = 1.8_f32;
    let sat_norm = 1.0 / drive.tanh();
    let total_frames = samples.len() / channels;
    let mut out = vec![0.0_f32; samples.len()];

    for frame in 0..total_frames {
        let base = frame * channels;
        for ch in 0..channels {
            let x = sanitize(samples[base + ch]);
            let band = lp_filters[ch].process(hp_filters[ch].process(x));
            out[base + ch] = ((band * drive).tanh() * sat_norm).clamp(-1.0, 1.0);
        }
    }
    out
}

/// State machine for the voiceover 3-2-1 countdown and recording lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CountdownState {
    /// Ready to start a countdown.
    Idle,
    /// Counting down (`3`, `2`, `1`).
    Counting(u8),
    /// Countdown finished; actively recording voiceover audio.
    Recording,
    /// Recording completed and stopped.
    Finished,
}

/// Deterministic `3-2-1` countdown state machine driven by elapsed microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountdownTimer {
    step_duration_us: i64,
    elapsed_us: i64,
    state: CountdownState,
}

impl Default for CountdownTimer {
    fn default() -> Self {
        Self::new(1_000_000)
    }
}

impl CountdownTimer {
    /// Creates a countdown timer with the specified duration per tick (default 1.0 s).
    pub fn new(step_duration_us: i64) -> Self {
        Self {
            step_duration_us: step_duration_us.max(1),
            elapsed_us: 0,
            state: CountdownState::Idle,
        }
    }

    /// Returns the current countdown state.
    pub fn state(&self) -> CountdownState {
        self.state
    }

    /// Starts the `3-2-1` countdown.
    pub fn start(&mut self) -> CountdownState {
        self.elapsed_us = 0;
        self.state = CountdownState::Counting(3);
        self.state
    }

    /// Advances the countdown by `delta_us` microseconds and returns the new state.
    pub fn advance(&mut self, delta_us: i64) -> CountdownState {
        if let CountdownState::Counting(_) = self.state {
            self.elapsed_us = self.elapsed_us.saturating_add(delta_us.max(0));
            let ticks = self.elapsed_us / self.step_duration_us;
            self.state = match ticks {
                0 => CountdownState::Counting(3),
                1 => CountdownState::Counting(2),
                2 => CountdownState::Counting(1),
                _ => CountdownState::Recording,
            };
        }
        self.state
    }

    /// Marks recording as finished.
    pub fn stop(&mut self) -> CountdownState {
        self.state = CountdownState::Finished;
        self.state
    }

    /// Cancels and resets the timer back to [`CountdownState::Idle`].
    pub fn reset(&mut self) {
        self.elapsed_us = 0;
        self.state = CountdownState::Idle;
    }
}

/// PCM `f32` voiceover recorder buffer with integrated countdown state machine and WAV export.
#[derive(Debug, Clone)]
pub struct VoiceoverRecorder {
    sample_rate: u32,
    channels: u16,
    samples: Vec<f32>,
    countdown: CountdownTimer,
}

impl VoiceoverRecorder {
    /// Creates a new mono (`1`) or stereo (`2`) voiceover recorder.
    pub fn new(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
        if sample_rate == 0 {
            return Err(AudioError::invalid("sample_rate", "must be greater than 0"));
        }
        if channels == 0 || channels > 2 {
            return Err(AudioError::invalid("channels", "must be 1 (mono) or 2 (stereo)"));
        }
        Ok(Self {
            sample_rate,
            channels,
            samples: Vec::new(),
            countdown: CountdownTimer::default(),
        })
    }

    /// Starts the `3-2-1` countdown and clears any previously recorded samples.
    pub fn begin_countdown(&mut self) -> CountdownState {
        self.samples.clear();
        self.countdown.start()
    }

    /// Advances the countdown state machine by `delta_us`.
    pub fn tick_countdown(&mut self, delta_us: i64) -> CountdownState {
        self.countdown.advance(delta_us)
    }

    /// Returns the current recording/countdown state.
    pub fn state(&self) -> CountdownState {
        self.countdown.state()
    }

    /// Stops recording and marks the state as [`CountdownState::Finished`].
    pub fn stop_recording(&mut self) -> CountdownState {
        self.countdown.stop()
    }

    /// Appends captured interleaved `f32` PCM samples to the recorder buffer.
    pub fn push_samples(&mut self, pcm: &[f32]) -> Result<(), AudioError> {
        validate_pcm(pcm, usize::from(self.channels), self.sample_rate)?;
        self.samples.extend(pcm.iter().map(|&s| sanitize(s)));
        Ok(())
    }

    /// Recorded interleaved PCM samples.
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Sample rate in Hertz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channel count (`1` or `2`).
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Total recorded duration in microseconds.
    pub fn duration_us(&self) -> i64 {
        let frames = self.samples.len() / usize::from(self.channels);
        ((frames as f64) * US_PER_SEC / f64::from(self.sample_rate)).round() as i64
    }

    /// Clears recorded PCM samples and resets the countdown state machine.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.countdown.reset();
    }

    /// Encodes the recorded buffer into a standard 16-bit PCM RIFF/WAVE byte vector.
    pub fn to_wav_bytes(&self) -> Result<Vec<u8>, AudioError> {
        encode_wav_pcm16(&self.samples, self.sample_rate, self.channels)
    }

    /// Writes the recorded buffer as a standard 16-bit PCM RIFF/WAVE file.
    pub fn write_wav_file(&self, path: &Path) -> Result<(), AudioError> {
        write_wav_pcm16(path, &self.samples, self.sample_rate, self.channels)
    }
}

/// Encodes interleaved `f32` PCM samples (`-1.0..=1.0`) into a standard 16-bit PCM RIFF/WAVE buffer.
pub fn encode_wav_pcm16(
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> Result<Vec<u8>, AudioError> {
    validate_pcm(samples, usize::from(channels), sample_rate)?;
    let data_bytes_u64 = (samples.len() as u64)
        .checked_mul(2)
        .ok_or(AudioError::WavTooLarge { bytes: u64::MAX })?;
    let riff_size_u64 = data_bytes_u64
        .checked_add(36)
        .ok_or(AudioError::WavTooLarge { bytes: data_bytes_u64 })?;
    if riff_size_u64 > u64::from(u32::MAX) {
        return Err(AudioError::WavTooLarge {
            bytes: data_bytes_u64,
        });
    }

    let data_bytes = data_bytes_u64 as u32;
    let riff_size = riff_size_u64 as u32;
    let block_align = channels.checked_mul(2).ok_or_else(|| {
        AudioError::invalid("channels", "block align overflow for 16-bit PCM WAV")
    })?;
    let byte_rate = sample_rate
        .checked_mul(u32::from(block_align))
        .ok_or_else(|| AudioError::invalid("sample_rate", "byte rate overflow for WAV header"))?;

    let mut bytes = Vec::with_capacity(44 + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes()); // PCM fmt chunk size
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // AudioFormat = 1 (uncompressed PCM)
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes()); // BitsPerSample
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = sanitize(s).clamp(-1.0, 1.0);
        let pcm_i16 = (clamped * 32_767.0).round() as i16;
        bytes.extend_from_slice(&pcm_i16.to_le_bytes());
    }

    Ok(bytes)
}

/// Writes interleaved `f32` PCM samples to `path` as a standard 16-bit PCM RIFF/WAVE file.
pub fn write_wav_pcm16(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> Result<(), AudioError> {
    let bytes = encode_wav_pcm16(samples, sample_rate, channels)?;
    let mut file = File::create(path)?;
    file.write_all(&bytes)?;
    file.flush()?;
    Ok(())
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

    fn lcg_noise(len: usize, amp: f32) -> Vec<f32> {
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let u = ((state >> 33) as f32) / ((1_u64 << 30) as f32); // 0..2
                (u - 1.0) * amp
            })
            .collect()
    }

    fn rms(slice: &[f32]) -> f32 {
        (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt()
    }

    #[test]
    fn denoise_reduces_stationary_noise_while_preserving_sine() {
        let sr = 16_000_u32;
        let len = sr as usize * 2; // 2 s
        let mut signal = lcg_noise(len, 0.08);
        // Add a strong 440 Hz sine wave in the second half (first half is pure noise floor).
        for (i, sample) in signal[sr as usize..].iter_mut().enumerate() {
            *sample += 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin();
        }

        let cleaned = denoise(&signal, 1, sr, 0.85).unwrap();
        assert_eq!(cleaned.len(), signal.len());
        assert!(cleaned.iter().all(|s| s.is_finite()));

        let noise_before = rms(&signal[2048..sr as usize - 2048]);
        let noise_after = rms(&cleaned[2048..sr as usize - 2048]);
        assert!(
            noise_after < noise_before * 0.35,
            "expected significant noise reduction: before={noise_before}, after={noise_after}"
        );

        let tone_before = rms(&signal[sr as usize + 2048..len - 2048]);
        let tone_after = rms(&cleaned[sr as usize + 2048..len - 2048]);
        assert!(
            tone_after > tone_before * 0.65,
            "expected sine tone energy preserved: before={tone_before}, after={tone_after}"
        );
    }

    #[test]
    fn denoise_continuous_sine_plus_noise_preserves_tone() {
        let sr = 16_000_u32;
        let len = sr as usize;
        let noise = lcg_noise(len, 0.06);
        let signal: Vec<f32> = noise
            .iter()
            .enumerate()
            .map(|(i, &n)| n + 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();

        let cleaned = denoise(&signal, 1, sr, 0.7).unwrap();
        let tone_before = rms(&signal[1024..len - 1024]);
        let tone_after = rms(&cleaned[1024..len - 1024]);
        assert!(
            tone_after > tone_before * 0.65,
            "continuous sine was over-attenuated: before={tone_before}, after={tone_after}"
        );
    }

    #[test]
    fn all_voice_changer_presets_produce_finite_non_silent_audio() {
        let sr = 24_000_u32;
        let len = sr as usize;
        let input: Vec<f32> = (0..len)
            .map(|i| 0.45 * (TAU * 500.0 * i as f32 / sr as f32).sin())
            .collect();

        let presets = [
            VoiceChangerPreset::None,
            VoiceChangerPreset::Chipmunk,
            VoiceChangerPreset::Deep,
            VoiceChangerPreset::Robot,
            VoiceChangerPreset::Echo,
            VoiceChangerPreset::Telephone,
        ];
        for preset in presets {
            let out = apply_voice_changer(&input, 1, sr, preset).unwrap();
            assert_eq!(out.len(), input.len(), "length mismatch for {preset:?}");
            assert!(
                out.iter().all(|s| s.is_finite()),
                "non-finite sample for {preset:?}"
            );
            let energy = rms(&out);
            assert!(
                energy > 0.05,
                "unexpectedly silent output for {preset:?} (rms={energy})"
            );
        }
    }

    #[test]
    fn voiceover_countdown_and_wav_writer_produce_valid_riff_header() {
        let mut rec = VoiceoverRecorder::new(48_000, 2).unwrap();
        assert_eq!(rec.state(), CountdownState::Idle);
        assert_eq!(rec.begin_countdown(), CountdownState::Counting(3));
        assert_eq!(rec.tick_countdown(1_000_000), CountdownState::Counting(2));
        assert_eq!(rec.tick_countdown(1_000_000), CountdownState::Counting(1));
        assert_eq!(rec.tick_countdown(1_000_000), CountdownState::Recording);

        let frames = 480_usize;
        let pcm: Vec<f32> = (0..frames * 2)
            .map(|i| 0.5 * (TAU * 440.0 * (i / 2) as f32 / 48_000.0).sin())
            .collect();
        rec.push_samples(&pcm).unwrap();
        assert_eq!(rec.stop_recording(), CountdownState::Finished);
        assert_eq!(rec.duration_us(), 10_000);

        let wav = rec.to_wav_bytes().unwrap();
        assert_eq!(wav.len(), 44 + pcm.len() * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]),
            (36 + pcm.len() * 2) as u32
        );
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes([wav[16], wav[17], wav[18], wav[19]]), 16);
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2); // Stereo
        assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 48_000);
        assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16-bit
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]),
            (pcm.len() * 2) as u32
        );
    }
}
