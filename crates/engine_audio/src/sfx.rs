//! Procedural DSP sound-effects (SFX) synthesizer with zero external audio files.
//!
//! Generates 8 crisp, peak-normalized (≤ -1 dBFS) foley and transition sound effects
//! suitable for direct timeline placement or 16-bit PCM WAV export via [`encode_wav_pcm16`].

use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::dsp::encode_wav_pcm16;
use crate::error::AudioError;

/// Default sample rate used by [`sfx_catalog`].
pub const DEFAULT_SFX_SAMPLE_RATE: u32 = 48_000;

/// Safe target peak amplitude strictly below `-1 dBFS` (~0.89125).
const SFX_TARGET_PEAK: f32 = 0.88;

/// Built-in procedural sound effect presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SfxPresetId {
    /// Swept bandpass noise whoosh for cuts and whip-pans.
    Whoosh,
    /// Punchy pitch-dropped bubble/UI pop.
    Pop,
    /// Crisp mechanical transient click.
    Click,
    /// Dual-curtain mechanical camera shutter with spring resonance.
    CameraShutter,
    /// Sub-bass 110 Hz → 35 Hz exponential drop with soft saturation.
    BassDrop,
    /// Ascending harmonic tension riser with filtered air sweep.
    Riser,
    /// Bright FM bell chime with natural metallic overtones.
    Ding,
    /// Bitcrushed FM digital glitch zap.
    GlitchZap,
}

impl SfxPresetId {
    /// Ordered slice containing all 8 procedural SFX presets.
    pub const ALL: [Self; 8] = [
        Self::Whoosh,
        Self::Pop,
        Self::Click,
        Self::CameraShutter,
        Self::BassDrop,
        Self::Riser,
        Self::Ding,
        Self::GlitchZap,
    ];

    /// Expected synthesis duration in milliseconds.
    #[inline]
    pub const fn duration_ms(self) -> u32 {
        match self {
            Self::Whoosh => 450,
            Self::Pop => 120,
            Self::Click => 45,
            Self::CameraShutter => 180,
            Self::BassDrop => 900,
            Self::Riser => 1500,
            Self::Ding => 800,
            Self::GlitchZap => 260,
        }
    }

    /// English display name.
    #[inline]
    pub const fn name_en(self) -> &'static str {
        match self {
            Self::Whoosh => "Whoosh",
            Self::Pop => "Pop",
            Self::Click => "Click",
            Self::CameraShutter => "Camera Shutter",
            Self::BassDrop => "Bass Drop",
            Self::Riser => "Riser",
            Self::Ding => "Ding",
            Self::GlitchZap => "Glitch Zap",
        }
    }

    /// Russian display name.
    #[inline]
    pub const fn name_ru(self) -> &'static str {
        match self {
            Self::Whoosh => "Свист (Whoosh)",
            Self::Pop => "Хлопок (Pop)",
            Self::Click => "Щелчок",
            Self::CameraShutter => "Затвор камеры",
            Self::BassDrop => "Бас-дроп",
            Self::Riser => "Нарастание (Riser)",
            Self::Ding => "Звоночек (Ding)",
            Self::GlitchZap => "Глитч-импульс",
        }
    }

    /// Logical category label.
    #[inline]
    pub const fn category(self) -> &'static str {
        match self {
            Self::Whoosh | Self::Riser | Self::BassDrop => "Transitions",
            Self::Pop | Self::Click | Self::Ding => "UI & Accents",
            Self::CameraShutter => "Foley",
            Self::GlitchZap => "Digital FX",
        }
    }
}

/// Catalog metadata describing a built-in procedural sound effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SfxCatalogEntry {
    /// Preset identifier.
    pub id: SfxPresetId,
    /// English display name.
    pub name_en: String,
    /// Russian display name.
    pub name_ru: String,
    /// Grouping category.
    pub category: String,
    /// Rendered clip duration in milliseconds.
    pub duration_ms: u32,
    /// Nominal sample rate in Hertz.
    pub sample_rate: u32,
}

/// Returns metadata for all 8 built-in procedural SFX presets at 48 kHz.
pub fn sfx_catalog() -> Vec<SfxCatalogEntry> {
    sfx_catalog_for_sample_rate(DEFAULT_SFX_SAMPLE_RATE)
}

/// Returns metadata for all 8 built-in procedural SFX presets at `sample_rate`.
pub fn sfx_catalog_for_sample_rate(sample_rate: u32) -> Vec<SfxCatalogEntry> {
    SfxPresetId::ALL
        .iter()
        .copied()
        .map(|id| SfxCatalogEntry {
            id,
            name_en: id.name_en().to_string(),
            name_ru: id.name_ru().to_string(),
            category: id.category().to_string(),
            duration_ms: id.duration_ms(),
            sample_rate,
        })
        .collect()
}

/// Synthesizes mono `f32` PCM samples for `id` at `sample_rate`, peak-normalized below `-1 dBFS`.
///
/// Returns an empty vector if `sample_rate == 0`.
pub fn synthesize_sfx_pcm(id: SfxPresetId, sample_rate: u32) -> Vec<f32> {
    if sample_rate == 0 {
        return Vec::new();
    }
    let num_samples = ((u64::from(id.duration_ms()) * u64::from(sample_rate)) / 1000).max(1) as usize;
    let sr = f64::from(sample_rate);

    let samples_f64 = match id {
        SfxPresetId::Whoosh => synth_whoosh(num_samples, sr),
        SfxPresetId::Pop => synth_pop(num_samples, sr),
        SfxPresetId::Click => synth_click(num_samples, sr),
        SfxPresetId::CameraShutter => synth_camera_shutter(num_samples, sr),
        SfxPresetId::BassDrop => synth_bass_drop(num_samples, sr),
        SfxPresetId::Riser => synth_riser(num_samples, sr),
        SfxPresetId::Ding => synth_ding(num_samples, sr),
        SfxPresetId::GlitchZap => synth_glitch_zap(num_samples, sr),
    };

    let mut samples: Vec<f32> = samples_f64.into_iter().map(|s| s as f32).collect();
    let fade_samples = match id {
        SfxPresetId::Click
        | SfxPresetId::Pop
        | SfxPresetId::CameraShutter
        | SfxPresetId::GlitchZap
        | SfxPresetId::Ding => (sample_rate / 4000).max(2) as usize,
        SfxPresetId::Whoosh | SfxPresetId::BassDrop | SfxPresetId::Riser => {
            (sample_rate / 250).max(8) as usize
        }
    };
    apply_edge_fades(&mut samples, fade_samples);
    normalize_peak(&mut samples, SFX_TARGET_PEAK);
    samples
}

/// Synthesizes `id` at `sample_rate` and encodes it as a mono 16-bit PCM RIFF/WAVE buffer.
pub fn synthesize_sfx_wav(id: SfxPresetId, sample_rate: u32) -> Result<Vec<u8>, AudioError> {
    if sample_rate == 0 {
        return Err(AudioError::invalid("sample_rate", "must be greater than 0"));
    }
    let pcm = synthesize_sfx_pcm(id, sample_rate);
    encode_wav_pcm16(&pcm, sample_rate, 1)
}

/// Deterministic xorshift64 pseudo-random noise in `[-1.0, 1.0]`.
struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    fn next_bipolar(&mut self) -> f64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        // Scale top 53 bits cleanly into [-1.0, 1.0].
        let unit = (x >> 11) as f64 / ((1_u64 << 53) as f64);
        unit * 2.0 - 1.0
    }
}

/// Chamberlin state-variable filter (stable bandpass/highpass/lowpass sweep).
struct SvfFilter {
    low: f64,
    band: f64,
}

impl SvfFilter {
    const fn new() -> Self {
        Self {
            low: 0.0,
            band: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f64, cutoff_hz: f64, q: f64, sr: f64) -> (f64, f64, f64) {
        let fc = cutoff_hz.clamp(20.0, 0.4 * sr);
        // Clamp frequency coefficient `f` for unconditional numerical stability.
        let f = (2.0 * (PI * fc / sr).sin()).clamp(0.0001, 1.2);
        let damp = (1.0 / q.max(0.5)).clamp(0.05, 2.0);
        let high = input - self.low - damp * self.band;
        self.band += f * high;
        self.low += f * self.band;
        // Soft guard against runaway resonance at extreme low sample rates.
        if !self.low.is_finite() || !self.band.is_finite() {
            self.low = 0.0;
            self.band = 0.0;
            return (0.0, 0.0, 0.0);
        }
        (self.low, self.band, high)
    }
}

/// Swept bandpass white noise with bell-shaped air envelope.
fn synth_whoosh(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x5748_4F4F_5348_0001);
    let mut svf = SvfFilter::new();
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let u = i as f64 / len as f64;
        // Asymmetric attack/release swoop peaking near 42% of clip length.
        let env = (PI * u.powf(0.75)).sin().powf(1.8);
        let cutoff = 180.0 * (22.0_f64).powf((u * 1.15).min(1.0) * (1.0 - 0.35 * (u - 0.55).max(0.0)));
        let noise = rng.next_bipolar();
        let (_, bp, _) = svf.process(noise, cutoff, 2.6, sr);
        out.push(bp * env);
    }
    out
}

/// Fast downward pitch-swept sine pop with a short transient snap.
fn synth_pop(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x504F_505F_5346_5802);
    let mut phase = 0.0_f64;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr;
        let u = i as f64 / len as f64;
        let freq = 220.0 + 980.0 * (-t * 48.0).exp();
        phase += TAU * freq / sr;
        let body = phase.sin() * (1.0 - (-t * 400.0).exp()) * (-u * 7.5).exp();
        let transient = rng.next_bipolar() * (-t * 550.0).exp() * 0.25;
        out.push(body + transient);
    }
    out
}

/// Short crisp impulse with highpass damped metallic resonance.
fn synth_click(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x434C_4943_4B5F_0003);
    let mut svf = SvfFilter::new();
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr;
        let impulse = if i < 2 { 1.0 } else { 0.0 };
        let noise = rng.next_bipolar() * (-t * 260.0).exp();
        let (_, _, hp) = svf.process(noise + impulse, 2800.0, 3.2, sr);
        let tick = (TAU * 3600.0 * t).sin() * (-t * 190.0).exp() * 0.55;
        out.push(hp * 0.8 + tick);
    }
    out
}

/// Mechanical dual-click shutter curtains plus short damped spring burst.
fn synth_camera_shutter(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x5348_5554_5445_5204);
    let mut svf_a = SvfFilter::new();
    let mut svf_b = SvfFilter::new();
    let second_curtain_t = 0.058_f64;
    let spring_t = 0.092_f64;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr;
        let raw_noise = rng.next_bipolar();

        // First curtain snap
        let e1 = (-t * 240.0).exp();
        let (_, bp1, hp1) = svf_a.process(raw_noise * e1, 2400.0, 2.2, sr);
        let body1 = (TAU * 190.0 * t).sin() * (-t * 140.0).exp() * 0.45;

        // Second curtain snap
        let dt2 = t - second_curtain_t;
        let second = if dt2 >= 0.0 {
            let e2 = (-dt2 * 220.0).exp();
            let (_, bp2, hp2) = svf_b.process(raw_noise * e2, 1850.0, 2.4, sr);
            let body2 = (TAU * 155.0 * dt2).sin() * (-dt2 * 130.0).exp() * 0.5;
            0.75 * (bp2 + 0.5 * hp2) + body2
        } else {
            0.0
        };

        // Subtle shutter spring bounce
        let dt3 = t - spring_t;
        let spring = if dt3 >= 0.0 {
            (TAU * 920.0 * dt3).sin() * (-dt3 * 55.0).exp() * 0.14
        } else {
            0.0
        };

        out.push(0.85 * (bp1 + 0.5 * hp1) + body1 + second + spring);
    }
    out
}

/// Sub-bass 110 Hz → 35 Hz exponential pitch drop with soft `tanh` saturation.
fn synth_bass_drop(len: usize, sr: f64) -> Vec<f64> {
    let mut phase = 0.0_f64;
    let mut rng = DeterministicRng::new(0x4241_5353_4452_4F05);
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr;
        let u = i as f64 / len as f64;
        // Exponential slide from 110 Hz down toward 35 Hz.
        let freq = 35.0 + 75.0 * (-t * 4.8).exp();
        phase += TAU * freq / sr;
        let sub = phase.sin() + 0.25 * (2.0 * phase).sin() * (-u * 2.5).exp();
        let punch = rng.next_bipolar() * (-t * 180.0).exp() * 0.2;
        let attack = (1.0 - (-t * 160.0).exp()).clamp(0.0, 1.0);
        let decay = (-u * 3.1).exp();
        let driven = (sub * 1.45 + punch).tanh() * attack * decay;
        out.push(driven);
    }
    out
}

/// Ascending harmonic tension riser blended with an upward-swept noise shimmer.
fn synth_riser(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x5249_5345_525F_0006);
    let mut svf = SvfFilter::new();
    let mut p1 = 0.0_f64;
    let mut p2 = 0.0_f64;
    let mut p3 = 0.0_f64;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let u = i as f64 / len as f64;
        let curve = u * u;
        let base_hz = 110.0 * (8.0_f64).powf(curve);
        p1 += TAU * base_hz / sr;
        p2 += TAU * (base_hz * 1.498) / sr; // slightly warm fifth
        p3 += TAU * (base_hz * 2.003) / sr; // slight shimmer detune

        let tonal = 0.45 * p1.sin() + 0.28 * p2.sin() + 0.22 * p3.sin();
        let cutoff = 280.0 * (18.0_f64).powf(curve);
        let (_, bp, _) = svf.process(rng.next_bipolar(), cutoff, 3.0, sr);
        // Build steeply and stop sharply just before the tail edge fade.
        let env = u.powf(2.2);
        out.push((0.62 * tonal + 0.55 * bp) * env);
    }
    out
}

/// Bright FM bell chime using inharmonic modulator ratio for glassy overtones.
fn synth_ding(len: usize, sr: f64) -> Vec<f64> {
    let carrier_hz = 1318.5_f64; // E6
    let mod_hz = carrier_hz * 2.756;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f64 / sr;
        let mod_index = 2.4 * (-t * 14.0).exp();
        let modulator = (TAU * mod_hz * t).sin() * mod_index;
        let fundamental = (TAU * carrier_hz * t + modulator).sin() * (-t * 4.4).exp();
        let overtone = (TAU * carrier_hz * 2.0 * t).sin() * (-t * 8.2).exp() * 0.28;
        let shimmer = (TAU * carrier_hz * 3.01 * t).sin() * (-t * 13.0).exp() * 0.12;
        let attack = 1.0 - (-t * 600.0).exp();
        out.push((fundamental + overtone + shimmer) * attack);
    }
    out
}

/// Bitcrushed FM burst producing a crisp digital glitch zap.
fn synth_glitch_zap(len: usize, sr: f64) -> Vec<f64> {
    let mut rng = DeterministicRng::new(0x474C_4954_4348_0008);
    let mut phase = 0.0_f64;
    let mut out = Vec::with_capacity(len);
    let hold_samples = (sr / 4800.0).round().max(1.0) as usize;
    let mut held = 0.0_f64;
    let steps = 8.0_f64; // 4-bit-ish stair-stepped quantization

    for i in 0..len {
        let t = i as f64 / sr;
        let u = i as f64 / len as f64;
        if i.is_multiple_of(hold_samples) {
            let sweep = 260.0 + 2200.0 * (1.0 - u).powf(2.0);
            let fm = (TAU * 95.0 * t).sin() * 640.0;
            phase += TAU * (sweep + fm).max(60.0) * hold_samples as f64 / sr;
            let raw = (phase.sin() + 0.35 * rng.next_bipolar()).clamp(-1.0, 1.0);
            // Bitcrush amplitude quantization.
            held = (raw * steps).round() / steps;
        }
        // Rapid stutter gate envelope.
        let gate = if (u * 11.0).fract() < 0.72 { 1.0 } else { 0.18 };
        let env = (1.0 - (-t * 500.0).exp()) * (-u * 3.8).exp() * gate;
        out.push(held * env);
    }
    out
}

/// Applies short linear fade-in and fade-out ramps to prevent boundary clicks.
fn apply_edge_fades(samples: &mut [f32], fade_len: usize) {
    let len = samples.len();
    let f = fade_len.min(len / 2);
    if f == 0 {
        return;
    }
    for (i, s) in samples[..f].iter_mut().enumerate() {
        *s *= i as f32 / f as f32;
    }
    for (i, s) in samples[len - f..].iter_mut().enumerate() {
        *s *= (f - 1 - i) as f32 / f as f32;
    }
}

/// Sanitizes non-finite values and normalizes peak amplitude to `target_peak`.
fn normalize_peak(samples: &mut [f32], target_peak: f32) {
    let mut peak = 0.0_f32;
    for s in samples.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        }
        let a = s.abs();
        if a > peak {
            peak = a;
        }
    }
    if peak > 1e-9 {
        let gain = target_peak / peak;
        for s in samples.iter_mut() {
            *s = (*s * gain).clamp(-target_peak, target_peak);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_all_eight_bilingual_presets() {
        let catalog = sfx_catalog();
        assert_eq!(catalog.len(), 8);
        for (entry, &expected_id) in catalog.iter().zip(SfxPresetId::ALL.iter()) {
            assert_eq!(entry.id, expected_id);
            assert!(!entry.name_en.is_empty());
            assert!(!entry.name_ru.is_empty());
            assert!(!entry.category.is_empty());
            assert_eq!(entry.duration_ms, expected_id.duration_ms());
            assert_eq!(entry.sample_rate, DEFAULT_SFX_SAMPLE_RATE);
        }
    }

    #[test]
    fn all_eight_presets_synthesize_valid_finite_non_silent_pcm_below_limit() {
        let sr = 48_000_u32;
        for &preset in &SfxPresetId::ALL {
            let pcm = synthesize_sfx_pcm(preset, sr);
            let expected_len = (u64::from(preset.duration_ms()) * u64::from(sr) / 1000) as usize;
            assert_eq!(pcm.len(), expected_len, "duration mismatch for {preset:?}");
            assert!(
                pcm.iter().all(|s| s.is_finite()),
                "non-finite sample in {preset:?}"
            );

            let peak = pcm.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
            assert!(
                peak > 0.5 && peak <= 0.95,
                "unexpected peak {peak} for {preset:?} (expected 0.5 < peak <= 0.95)"
            );
            let rms = (pcm.iter().map(|&s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
            assert!(rms > 0.05, "unexpectedly quiet SFX {preset:?} (rms={rms})");
        }
    }

    #[test]
    fn all_eight_presets_produce_valid_riff_wave_headers() {
        let sr = 44_100_u32;
        for &preset in &SfxPresetId::ALL {
            let wav = synthesize_sfx_wav(preset, sr).unwrap();
            let expected_samples = (u64::from(preset.duration_ms()) * u64::from(sr) / 1000) as usize;
            let expected_data_bytes = expected_samples * 2;
            assert_eq!(wav.len(), 44 + expected_data_bytes);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(
                u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]),
                (36 + expected_data_bytes) as u32
            );
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM
            assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1); // Mono
            assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), sr);
            assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16-bit
            assert_eq!(&wav[36..40], b"data");
            assert_eq!(
                u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]),
                expected_data_bytes as u32
            );
        }
    }

    #[test]
    fn zero_sample_rate_is_handled_safely() {
        assert!(synthesize_sfx_pcm(SfxPresetId::Whoosh, 0).is_empty());
        assert!(synthesize_sfx_wav(SfxPresetId::Whoosh, 0).is_err());
    }
}
