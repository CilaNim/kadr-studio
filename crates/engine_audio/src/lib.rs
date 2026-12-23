//! Real-time and offline audio engine for Kadr Studio.
//!
//! Provides:
//! - Lock-free SPSC ring-buffer transport ([`ring`])
//! - Multi-track stereo mixer with 0–200% volume, `-1 dBFS` soft-clip limiter,
//!   fades, keyframe ducking, and video audio extraction ([`mixer`])
//! - Pitch-preserving WSOLA time-stretch and Catmull-Rom resampler ([`timestretch`])
//! - 3-level `(min, max)` waveform mipmap builder ([`waveform`])
//! - FFT Auto-Beats detector, manual markers, and magnetic beat snapping ([`beats`])
//! - STFT denoise, 5 voice changer presets, and voiceover 3-2-1 WAV recorder ([`dsp`])
//! - 8 procedural DSP sound-effect presets with WAV export ([`sfx`])

#![deny(unsafe_code)]

pub mod beats;
pub mod dsp;
pub mod error;
pub mod mixer;
pub mod ring;
pub mod sfx;
pub mod timestretch;
pub mod waveform;

pub use beats::{
    detect_beats, detect_beats_with_config, snap_to_beat, BeatDensity, BeatDetectorConfig,
    BeatMarker, BeatMarkerList, DEFAULT_BEAT_FFT_SIZE, DEFAULT_BEAT_HOP_SIZE,
};
pub use dsp::{
    apply_voice_changer, denoise, denoise_with_config, encode_wav_pcm16, estimate_noise_profile,
    write_wav_pcm16, CountdownState, CountdownTimer, DenoiseConfig, VoiceChangerPreset,
    VoiceoverRecorder,
};
pub use error::AudioError;
pub use mixer::{
    clamp_volume, evaluate_fade_gain, evaluate_keyframes, extract_audio_track, soft_clip_limit,
    AudioClip, AudioClipConfig, AudioEasing, AudioKeyframe, AudioTrack, AudioTrackKind,
    ExtractedAudioSpec, MultiTrackMixer, VideoAudioSource, MAX_VOLUME, SOFT_CLIP_THRESHOLD,
};
pub use ring::{audio_ring_channel, AudioRingConfig, AudioRingConsumer, AudioRingProducer};
pub use sfx::{
    sfx_catalog, sfx_catalog_for_sample_rate, synthesize_sfx_pcm, synthesize_sfx_wav,
    SfxCatalogEntry, SfxPresetId, DEFAULT_SFX_SAMPLE_RATE,
};
pub use timestretch::{
    catmull_rom_resample, time_stretch, time_stretch_with_config, wsola_stretch,
    TimeStretchConfig, MAX_SPEED, MIN_SPEED,
};
pub use waveform::{MipLevel, WaveformMipmap, WaveformPeak};
