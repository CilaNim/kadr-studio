//! Multi-track stereo audio mixer with volume boost (0–200%), soft-clip limiter,
//! independent fade envelopes, keyframe gain automation (ducking), and audio extraction.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::error::AudioError;

/// Maximum permitted clip/track volume multiplier (200%, ≈ +6.02 dB).
pub const MAX_VOLUME: f32 = 2.0;

/// Soft-clip limiter knee threshold: `-1 dBFS = 10^(-1/20) ≈ 0.8912509`.
pub const SOFT_CLIP_THRESHOLD: f32 = 0.891_250_9;

/// Microseconds per second.
pub const US_PER_SEC: f64 = 1_000_000.0;

/// Logical category of an audio track on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioTrackKind {
    /// Background music bed.
    Music,
    /// Sound effects.
    Sfx,
    /// Audio extracted from a video clip onto an independent synced track.
    Extracted,
    /// Recorded voiceover narration.
    Voiceover,
}

/// Interpolation curve applied between two consecutive [`AudioKeyframe`] entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AudioEasing {
    /// Constant rate interpolation.
    #[default]
    Linear,
    /// Slow start, accelerating toward the next keyframe.
    EaseIn,
    /// Fast start, decelerating into the next keyframe.
    EaseOut,
    /// Smooth cubic ease-in/ease-out (Hermite smoothstep).
    EaseInOut,
}

impl AudioEasing {
    /// Evaluates the normalized easing curve at `t` clamped to `[0.0, 1.0]`.
    #[inline]
    pub fn evaluate(self, t: f32) -> f32 {
        let u = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else if t.is_sign_positive() && t.is_infinite() {
            1.0
        } else {
            0.0
        };
        match self {
            Self::Linear => u,
            Self::EaseIn => u * u,
            Self::EaseOut => {
                let inv = 1.0 - u;
                1.0 - inv * inv
            }
            Self::EaseInOut => u * u * (3.0 - 2.0 * u),
        }
    }
}

/// A gain automation keyframe expressed in clip-local microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioKeyframe {
    /// Time offset relative to the start of the clip in microseconds.
    pub time_us: i64,
    /// Gain multiplier (`0.0..=2.0`).
    pub value: f32,
    /// Easing curve used when interpolating from this keyframe to the next.
    pub easing: AudioEasing,
}

impl AudioKeyframe {
    /// Creates a new clamped audio gain keyframe.
    pub fn new(time_us: i64, value: f32, easing: AudioEasing) -> Self {
        Self {
            time_us: time_us.max(0),
            value: clamp_volume(value),
            easing,
        }
    }
}

/// Serializable metadata for an audio clip placed on a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioClipConfig {
    /// Unique clip identifier.
    pub id: String,
    /// Source media asset identifier.
    pub media_ref: String,
    /// Start position on the timeline in microseconds.
    pub timeline_start_us: i64,
    /// Active duration on the timeline in microseconds.
    pub duration_us: i64,
    /// Source media start offset in microseconds.
    pub source_offset_us: i64,
    /// Clip volume multiplier (`0.0..=2.0`).
    pub volume: f32,
    /// When `true`, this clip contributes silence.
    pub muted: bool,
    /// Independent fade-in envelope length in microseconds (`0..=duration_us`).
    pub fade_in_us: i64,
    /// Independent fade-out envelope length in microseconds (`0..=duration_us`).
    pub fade_out_us: i64,
    /// Stereo balance pan (`-1.0` = hard left, `0.0` = center, `1.0` = hard right).
    pub pan: f32,
    /// Gain automation keyframes (used for smooth audio ducking).
    pub keyframes: Vec<AudioKeyframe>,
}

impl AudioClipConfig {
    /// Validates and normalizes gain/fade/pan bounds in place.
    pub fn normalize(&mut self) {
        self.duration_us = self.duration_us.max(0);
        self.source_offset_us = self.source_offset_us.max(0);
        self.volume = clamp_volume(self.volume);
        self.fade_in_us = self.fade_in_us.clamp(0, self.duration_us);
        self.fade_out_us = self.fade_out_us.clamp(0, self.duration_us);
        self.pan = if self.pan.is_finite() {
            self.pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        for kf in &mut self.keyframes {
            kf.value = clamp_volume(kf.value);
            kf.time_us = kf.time_us.max(0);
        }
        self.keyframes.sort_by_key(|k| k.time_us);
    }

    /// Exclusive timeline end position in microseconds.
    #[inline]
    pub fn timeline_end_us(&self) -> i64 {
        self.timeline_start_us.saturating_add(self.duration_us)
    }

    /// Computes total clip gain envelope (volume × fade × keyframe automation) at `local_us`.
    #[inline]
    pub fn gain_at(&self, local_us: i64) -> f32 {
        if self.muted || local_us < 0 || local_us >= self.duration_us {
            return 0.0;
        }
        let fade = evaluate_fade_gain(local_us, self.duration_us, self.fade_in_us, self.fade_out_us);
        let kf = evaluate_keyframes(&self.keyframes, local_us, 1.0);
        clamp_volume(self.volume) * fade * kf
    }
}

/// An audio clip combining serializable metadata with decoded interleaved PCM samples.
#[derive(Debug, Clone)]
pub struct AudioClip {
    /// Clip placement, gain, fade, and automation settings.
    pub config: AudioClipConfig,
    /// Interleaved `f32` PCM sample data.
    pub samples: Vec<f32>,
    /// Channel count (`1` for mono, `2` for stereo).
    pub channels: usize,
    /// Sample rate of `samples` in Hertz.
    pub sample_rate: u32,
}

impl AudioClip {
    /// Constructs a validated [`AudioClip`], normalizing clip parameters and keyframe ordering.
    pub fn new(
        mut config: AudioClipConfig,
        samples: Vec<f32>,
        channels: usize,
        sample_rate: u32,
    ) -> Result<Self, AudioError> {
        crate::error::validate_pcm(&samples, channels, sample_rate)?;
        config.normalize();
        Ok(Self {
            config,
            samples,
            channels,
            sample_rate,
        })
    }

    /// Inserts or updates a gain keyframe at `time_us`, keeping the list sorted.
    pub fn set_keyframe(&mut self, keyframe: AudioKeyframe) {
        let kf = AudioKeyframe::new(keyframe.time_us, keyframe.value, keyframe.easing);
        if let Some(existing) = self
            .config
            .keyframes
            .iter_mut()
            .find(|k| k.time_us == kf.time_us)
        {
            *existing = kf;
        } else {
            self.config.keyframes.push(kf);
            self.config.keyframes.sort_by_key(|k| k.time_us);
        }
    }

    /// Removes the keyframe closest to `time_us` within `tolerance_us`.
    pub fn remove_keyframe_near(&mut self, time_us: i64, tolerance_us: i64) -> Option<AudioKeyframe> {
        if tolerance_us < 0 {
            return None;
        }
        let tol = i128::from(tolerance_us);
        let target = i128::from(time_us);
        let (idx, dist) = self
            .config
            .keyframes
            .iter()
            .enumerate()
            .map(|(i, k)| (i, (i128::from(k.time_us) - target).abs()))
            .min_by_key(|&(_, d)| d)?;
        if dist <= tol {
            Some(self.config.keyframes.remove(idx))
        } else {
            None
        }
    }

    /// Samples a single stereo `(left, right)` frame at the clip-local timeline offset.
    #[inline]
    fn sample_stereo(&self, local_us: i64) -> (f32, f32) {
        let src_us = self.config.source_offset_us.saturating_add(local_us);
        if src_us < 0 || self.channels == 0 || self.samples.is_empty() {
            return (0.0, 0.0);
        }
        let total_frames = self.samples.len() / self.channels;
        if total_frames == 0 {
            return (0.0, 0.0);
        }
        let frame_f = (src_us as f64) * (f64::from(self.sample_rate) / US_PER_SEC);
        if frame_f < 0.0 || frame_f >= total_frames as f64 {
            return (0.0, 0.0);
        }
        let idx0 = frame_f.floor() as usize;
        let idx1 = (idx0 + 1).min(total_frames - 1);
        let frac = (frame_f - idx0 as f64) as f32;

        let base0 = idx0 * self.channels;
        let base1 = idx1 * self.channels;

        let (l0, r0) = if self.channels == 1 {
            let m = self.samples[base0];
            (m, m)
        } else {
            (self.samples[base0], self.samples[base0 + 1])
        };
        let (l1, r1) = if self.channels == 1 {
            let m = self.samples[base1];
            (m, m)
        } else {
            (self.samples[base1], self.samples[base1 + 1])
        };

        let left = sanitize_sample(l0 + (l1 - l0) * frac);
        let right = sanitize_sample(r0 + (r1 - r0) * frac);

        let pan = self.config.pan;
        let pan_l = if pan > 0.0 { 1.0 - pan } else { 1.0 };
        let pan_r = if pan < 0.0 { 1.0 + pan } else { 1.0 };
        (left * pan_l, right * pan_r)
    }
}

/// A single audio track containing any number of non-overlapping or overlapping clips.
#[derive(Debug, Clone)]
pub struct AudioTrack {
    /// Unique track identifier.
    pub id: String,
    /// Display name for the timeline header.
    pub name: String,
    /// Track category.
    pub kind: AudioTrackKind,
    /// Track fader multiplier (`0.0..=2.0`).
    pub volume: f32,
    /// When `true`, this track is muted.
    pub muted: bool,
    /// When any track in a mixer has `solo == true`, only soloed non-muted tracks play.
    pub solo: bool,
    /// Clips assigned to this track.
    pub clips: Vec<AudioClip>,
}

impl AudioTrack {
    /// Creates an empty track with unity volume (`1.0`).
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: AudioTrackKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            volume: 1.0,
            muted: false,
            solo: false,
            clips: Vec::new(),
        }
    }

    /// Sets track volume clamped to `0.0..=2.0`.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = clamp_volume(volume);
    }

    /// Appends a clip to this track.
    pub fn add_clip(&mut self, clip: AudioClip) {
        self.clips.push(clip);
    }

    /// Mixes this track's contribution (un-limited) into `out_interleaved_stereo`.
    fn accumulate_into(
        &self,
        start_time_us: i64,
        num_frames: usize,
        sample_rate: u32,
        gain_scale: f32,
        out_interleaved_stereo: &mut [f32],
    ) {
        let track_gain = clamp_volume(self.volume) * gain_scale;
        if track_gain == 0.0 || self.clips.is_empty() {
            return;
        }
        let inv_sr_us = US_PER_SEC / f64::from(sample_rate);
        let block_end_us = start_time_us.saturating_add((num_frames as f64 * inv_sr_us).ceil() as i64);

        for clip in &self.clips {
            if clip.config.muted || clip.config.duration_us <= 0 {
                continue;
            }
            let clip_start = clip.config.timeline_start_us;
            let clip_end = clip.config.timeline_end_us();
            if clip_end <= start_time_us || clip_start >= block_end_us {
                continue;
            }

            let first_frame = if clip_start <= start_time_us {
                0
            } else {
                (((clip_start - start_time_us) as f64) / inv_sr_us)
                    .floor()
                    .max(0.0) as usize
            };
            let last_frame = (((clip_end - start_time_us) as f64) / inv_sr_us)
                .ceil()
                .max(0.0) as usize;
            let end_frame = last_frame.min(num_frames);

            for frame_idx in first_frame..end_frame {
                let t_us = start_time_us.saturating_add((frame_idx as f64 * inv_sr_us).round() as i64);
                let local_us = t_us.saturating_sub(clip_start);
                if local_us < 0 || local_us >= clip.config.duration_us {
                    continue;
                }
                let env = clip.config.gain_at(local_us) * track_gain;
                if env == 0.0 {
                    continue;
                }
                let (l, r) = clip.sample_stereo(local_us);
                let dst = frame_idx * 2;
                out_interleaved_stereo[dst] += l * env;
                out_interleaved_stereo[dst + 1] += r * env;
            }
        }
    }
}

/// Serializable specification returned by [`extract_audio_track`] when separating audio from video.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedAudioSpec {
    /// Identifier assigned to the new independent audio track.
    pub track_id: String,
    /// Identifier assigned to the new extracted audio clip.
    pub clip_id: String,
    /// Identifier of the source video clip whose audio was muted.
    pub source_video_clip_id: String,
    /// Media asset reference matching the source video.
    pub media_ref: String,
    /// Track category (always [`AudioTrackKind::Extracted`]).
    pub kind: AudioTrackKind,
    /// Synced start position on the timeline in microseconds.
    pub timeline_start_us: i64,
    /// Source media in-point in microseconds.
    pub source_in_us: i64,
    /// Source media out-point in microseconds.
    pub source_out_us: i64,
    /// Active duration on the timeline in microseconds.
    pub duration_us: i64,
    /// Initial volume copied from the source video clip (`0.0..=2.0`).
    pub volume: f32,
    /// Initial fade-in duration copied from the source video clip.
    pub fade_in_us: i64,
    /// Initial fade-out duration copied from the source video clip.
    pub fade_out_us: i64,
    /// Confirmation flag indicating the source video clip audio has been muted.
    pub source_muted: bool,
}

/// Input descriptor for [`extract_audio_track`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoAudioSource {
    /// Source video clip identifier.
    pub video_clip_id: String,
    /// Media asset reference.
    pub media_ref: String,
    /// Timeline start position in microseconds.
    pub timeline_start_us: i64,
    /// Source media in-point in microseconds.
    pub source_in_us: i64,
    /// Source media out-point in microseconds.
    pub source_out_us: i64,
    /// Current source video audio volume (`0.0..=2.0`).
    pub volume: f32,
    /// Current source video fade-in duration in microseconds.
    pub fade_in_us: i64,
    /// Current source video fade-out duration in microseconds.
    pub fade_out_us: i64,
}

/// Creates a synced independent [`ExtractedAudioSpec`] and mutes the source video clip.
pub fn extract_audio_track(
    source: &VideoAudioSource,
    source_muted_flag: &mut bool,
) -> Result<ExtractedAudioSpec, AudioError> {
    let duration_us = source
        .source_out_us
        .checked_sub(source.source_in_us)
        .ok_or_else(|| AudioError::invalid("source_out_us", "timestamp subtraction overflow"))?;
    if duration_us <= 0 {
        return Err(AudioError::invalid(
            "source_out_us",
            "must be strictly greater than source_in_us",
        ));
    }
    if source.video_clip_id.is_empty() {
        return Err(AudioError::invalid("video_clip_id", "must not be empty"));
    }

    *source_muted_flag = true;
    Ok(ExtractedAudioSpec {
        track_id: format!("extracted-track-{}", source.video_clip_id),
        clip_id: format!("extracted-clip-{}", source.video_clip_id),
        source_video_clip_id: source.video_clip_id.clone(),
        media_ref: source.media_ref.clone(),
        kind: AudioTrackKind::Extracted,
        timeline_start_us: source.timeline_start_us,
        source_in_us: source.source_in_us,
        source_out_us: source.source_out_us,
        duration_us,
        volume: clamp_volume(source.volume),
        fade_in_us: source.fade_in_us.clamp(0, duration_us),
        fade_out_us: source.fade_out_us.clamp(0, duration_us),
        source_muted: true,
    })
}

/// Multi-track stereo mixer supporting unlimited tracks, 0–200% gain, and soft-clip limiting.
#[derive(Debug, Clone)]
pub struct MultiTrackMixer {
    sample_rate: u32,
    master_volume: f32,
    tracks: Vec<AudioTrack>,
}

impl MultiTrackMixer {
    /// Creates a new empty mixer for the requested output sample rate.
    pub fn new(sample_rate: u32) -> Result<Self, AudioError> {
        if sample_rate == 0 {
            return Err(AudioError::invalid("sample_rate", "must be greater than 0"));
        }
        Ok(Self {
            sample_rate,
            master_volume: 1.0,
            tracks: Vec::new(),
        })
    }

    /// Output sample rate in Hertz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Current master bus volume multiplier (`0.0..=2.0`).
    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    /// Sets master bus volume clamped to `0.0..=2.0`.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = clamp_volume(volume);
    }

    /// Appends a track to the mixer.
    pub fn add_track(&mut self, track: AudioTrack) {
        self.tracks.push(track);
    }

    /// Removes and returns a track by its identifier.
    pub fn remove_track(&mut self, track_id: &str) -> Option<AudioTrack> {
        let pos = self.tracks.iter().position(|t| t.id == track_id)?;
        Some(self.tracks.remove(pos))
    }

    /// Returns a read-only slice of all tracks.
    pub fn tracks(&self) -> &[AudioTrack] {
        &self.tracks
    }

    /// Returns a mutable slice of all tracks.
    pub fn tracks_mut(&mut self) -> &mut [AudioTrack] {
        &mut self.tracks
    }

    /// Mixes `[start_time_us, start_time_us + num_frames / sample_rate)` into an interleaved
    /// stereo buffer (`out_interleaved_stereo.len() >= num_frames * 2`).
    ///
    /// Performs zero heap allocations and guarantees every sample is finite and within `[-1.0, 1.0]`
    /// via the `-1 dBFS` `tanh` soft-clip limiter.
    pub fn mix_block(
        &self,
        start_time_us: i64,
        num_frames: usize,
        out_interleaved_stereo: &mut [f32],
    ) -> Result<(), AudioError> {
        let needed = num_frames
            .checked_mul(2)
            .ok_or_else(|| AudioError::invalid("num_frames", "stereo sample count overflow"))?;
        if out_interleaved_stereo.len() < needed {
            return Err(AudioError::BufferTooSmall {
                expected: needed,
                actual: out_interleaved_stereo.len(),
            });
        }
        let buf = &mut out_interleaved_stereo[..needed];
        buf.fill(0.0);

        let any_solo = self.tracks.iter().any(|t| t.solo);
        for track in &self.tracks {
            if track.muted || (any_solo && !track.solo) {
                continue;
            }
            track.accumulate_into(
                start_time_us,
                num_frames,
                self.sample_rate,
                self.master_volume,
                buf,
            );
        }

        for sample in buf.iter_mut() {
            *sample = soft_clip_limit(*sample);
        }
        Ok(())
    }

    /// Offline stereo render for `[start_time_us, start_time_us + duration_us)`.
    ///
    /// Uses `rayon` parallel per-track mixing when mixing many tracks over longer regions.
    pub fn mix_range(&self, start_time_us: i64, duration_us: i64) -> Result<Vec<f32>, AudioError> {
        if duration_us < 0 {
            return Err(AudioError::invalid("duration_us", "must be non-negative"));
        }
        if duration_us == 0 {
            return Ok(Vec::new());
        }
        let num_frames = ((duration_us as f64) * (f64::from(self.sample_rate) / US_PER_SEC))
            .round()
            .max(1.0) as usize;
        let needed = num_frames
            .checked_mul(2)
            .ok_or_else(|| AudioError::invalid("duration_us", "output buffer size overflow"))?;

        let any_solo = self.tracks.iter().any(|t| t.solo);
        let active: Vec<&AudioTrack> = self
            .tracks
            .iter()
            .filter(|t| !t.muted && (!any_solo || t.solo))
            .collect();

        if active.len() >= 4 && num_frames >= 4_096 {
            let sr = self.sample_rate;
            let master = self.master_volume;
            let mut sum = active
                .par_iter()
                .map(|track| {
                    let mut local = vec![0.0_f32; needed];
                    track.accumulate_into(start_time_us, num_frames, sr, master, &mut local);
                    local
                })
                .reduce(
                    || vec![0.0_f32; needed],
                    |mut acc, part| {
                        for (a, p) in acc.iter_mut().zip(part.iter()) {
                            *a += *p;
                        }
                        acc
                    },
                );
            for s in &mut sum {
                *s = soft_clip_limit(*s);
            }
            Ok(sum)
        } else {
            let mut out = vec![0.0_f32; needed];
            self.mix_block(start_time_us, num_frames, &mut out)?;
            Ok(out)
        }
    }
}

/// Clamps volume multipliers to `0.0..=2.0`, turning NaN/negative values into `0.0`.
#[inline]
pub fn clamp_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, MAX_VOLUME)
    } else {
        0.0
    }
}

/// Smooth soft-clip limiter with a `tanh` knee above `-1 dBFS` (`~0.89125`).
///
/// Signals inside `[-0.89125, 0.89125]` pass through untouched. Signals above the knee
/// compress smoothly and C1-continuously toward `±1.0`, guaranteeing output never clips.
#[inline]
pub fn soft_clip_limit(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let abs = sample.abs();
    if abs <= SOFT_CLIP_THRESHOLD {
        return sample;
    }
    let headroom = 1.0 - SOFT_CLIP_THRESHOLD;
    let compressed = SOFT_CLIP_THRESHOLD + headroom * ((abs - SOFT_CLIP_THRESHOLD) / headroom).tanh();
    compressed.copysign(sample).clamp(-1.0, 1.0)
}

/// Evaluates the combined linear FadeIn / FadeOut envelope in `[0.0, 1.0]`.
#[inline]
pub fn evaluate_fade_gain(
    local_us: i64,
    duration_us: i64,
    fade_in_us: i64,
    fade_out_us: i64,
) -> f32 {
    if duration_us <= 0 || local_us < 0 || local_us > duration_us {
        return 0.0;
    }
    let fi = fade_in_us.clamp(0, duration_us);
    let fo = fade_out_us.clamp(0, duration_us);

    let in_gain = if fi > 0 && local_us < fi {
        (local_us as f64 / fi as f64) as f32
    } else {
        1.0
    };
    let out_start = duration_us - fo;
    let out_gain = if fo > 0 && local_us > out_start {
        ((duration_us - local_us) as f64 / fo as f64) as f32
    } else {
        1.0
    };
    (in_gain * out_gain).clamp(0.0, 1.0)
}

/// Evaluates gain automation keyframes at `local_us`.
///
/// Keyframes are expected sorted by `time_us`, though out-of-order slices are handled safely.
/// Outside the keyframe range, the boundary keyframe value is held.
#[inline]
pub fn evaluate_keyframes(keyframes: &[AudioKeyframe], local_us: i64, default_gain: f32) -> f32 {
    if keyframes.is_empty() {
        return clamp_volume(default_gain);
    }
    if keyframes.len() == 1 {
        return clamp_volume(keyframes[0].value);
    }

    let mut prev: Option<&AudioKeyframe> = None;
    let mut next: Option<&AudioKeyframe> = None;

    for kf in keyframes {
        if kf.time_us <= local_us
            && match prev {
                None => true,
                Some(p) => kf.time_us >= p.time_us,
            }
        {
            prev = Some(kf);
        }
        if kf.time_us >= local_us
            && match next {
                None => true,
                Some(n) => kf.time_us < n.time_us,
            }
        {
            next = Some(kf);
        }
    }

    match (prev, next) {
        (None, Some(n)) => clamp_volume(n.value),
        (Some(p), None) => clamp_volume(p.value),
        (Some(p), Some(n)) if p.time_us == n.time_us => clamp_volume(p.value),
        (Some(p), Some(n)) => {
            let span = (i128::from(n.time_us) - i128::from(p.time_us)) as f64;
            let elapsed = (i128::from(local_us) - i128::from(p.time_us)) as f64;
            let t = (elapsed / span).clamp(0.0, 1.0) as f32;
            let eased = p.easing.evaluate(t);
            clamp_volume(p.value + (n.value - p.value) * eased)
        }
        (None, None) => clamp_volume(default_gain),
    }
}

#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() {
        s
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_limiter_is_transparent_below_knee_and_caps_above() {
        assert_eq!(soft_clip_limit(0.0), 0.0);
        assert_eq!(soft_clip_limit(0.5), 0.5);
        assert_eq!(soft_clip_limit(-0.85), -0.85);
        assert_eq!(soft_clip_limit(f32::NAN), 0.0);
        assert_eq!(soft_clip_limit(f32::INFINITY), 0.0);

        for &x in &[0.95_f32, 1.5, 4.0, 20.0, -0.95, -2.0, -50.0] {
            let y = soft_clip_limit(x);
            assert!(y.is_finite());
            assert!(y.abs() <= 1.0, "expected |{y}| <= 1.0 for input {x}");
            assert_eq!(y.signum(), x.signum());
        }
        // Monotonicity check across the knee.
        let mut prev = -1.0_f32;
        for step in -200..=200 {
            let y = soft_clip_limit(step as f32 * 0.02);
            assert!(y >= prev);
            prev = y;
        }
    }

    #[test]
    fn mixing_multiple_200_percent_tracks_never_clips() {
        let sr = 48_000_u32;
        let frames = 256_usize;
        let samples: Vec<f32> = vec![0.9_f32; frames * 2];

        let mut mixer = MultiTrackMixer::new(sr).unwrap();
        for i in 0..4 {
            let mut track = AudioTrack::new(format!("t{i}"), format!("Track {i}"), AudioTrackKind::Music);
            track.set_volume(2.0);
            let cfg = AudioClipConfig {
                id: format!("c{i}"),
                media_ref: "loud.wav".into(),
                timeline_start_us: 0,
                duration_us: 1_000_000,
                source_offset_us: 0,
                volume: 2.0,
                muted: false,
                fade_in_us: 0,
                fade_out_us: 0,
                pan: 0.0,
                keyframes: Vec::new(),
            };
            track.add_clip(AudioClip::new(cfg, samples.clone(), 2, sr).unwrap());
            mixer.add_track(track);
        }

        let mut out = vec![0.0_f32; frames * 2];
        mixer.mix_block(0, frames, &mut out).unwrap();
        for s in out {
            assert!(s.is_finite());
            assert!(s.abs() <= 1.0);
            assert!(s > 0.99);
        }
    }

    #[test]
    fn fade_in_out_and_keyframe_ducking_envelopes_are_exact() {
        // Duration 1.0s, fade-in 0.2s, fade-out 0.2s
        let dur = 1_000_000;
        assert!((evaluate_fade_gain(0, dur, 200_000, 200_000) - 0.0).abs() < 1e-6);
        assert!((evaluate_fade_gain(100_000, dur, 200_000, 200_000) - 0.5).abs() < 1e-5);
        assert!((evaluate_fade_gain(200_000, dur, 200_000, 200_000) - 1.0).abs() < 1e-6);
        assert!((evaluate_fade_gain(500_000, dur, 200_000, 200_000) - 1.0).abs() < 1e-6);
        assert!((evaluate_fade_gain(900_000, dur, 200_000, 200_000) - 0.5).abs() < 1e-5);
        assert!((evaluate_fade_gain(1_000_000, dur, 200_000, 200_000) - 0.0).abs() < 1e-6);

        // Ducking envelope: 1.0 -> 0.2 (linear) -> 0.2 -> 1.0 (ease in-out)
        let kfs = vec![
            AudioKeyframe::new(0, 1.0, AudioEasing::Linear),
            AudioKeyframe::new(200_000, 0.2, AudioEasing::Linear),
            AudioKeyframe::new(600_000, 0.2, AudioEasing::EaseInOut),
            AudioKeyframe::new(1_000_000, 1.0, AudioEasing::Linear),
        ];
        assert!((evaluate_keyframes(&kfs, 0, 1.0) - 1.0).abs() < 1e-6);
        assert!((evaluate_keyframes(&kfs, 100_000, 1.0) - 0.6).abs() < 1e-5);
        assert!((evaluate_keyframes(&kfs, 200_000, 1.0) - 0.2).abs() < 1e-5);
        assert!((evaluate_keyframes(&kfs, 400_000, 1.0) - 0.2).abs() < 1e-5);
        assert!((evaluate_keyframes(&kfs, 800_000, 1.0) - 0.6).abs() < 1e-5);
        assert!((evaluate_keyframes(&kfs, 700_000, 1.0) - (0.2 + 0.8 * AudioEasing::EaseInOut.evaluate(0.25))).abs() < 1e-5);
        assert!((evaluate_keyframes(&kfs, 1_500_000, 1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn extract_audio_track_syncs_metadata_and_mutes_source() {
        let src = VideoAudioSource {
            video_clip_id: "vid-42".into(),
            media_ref: "clip.mp4".into(),
            timeline_start_us: 1_500_000,
            source_in_us: 250_000,
            source_out_us: 3_250_000,
            volume: 1.4,
            fade_in_us: 100_000,
            fade_out_us: 200_000,
        };
        let mut muted = false;
        let extracted = extract_audio_track(&src, &mut muted).unwrap();
        assert!(muted);
        assert!(extracted.source_muted);
        assert_eq!(extracted.kind, AudioTrackKind::Extracted);
        assert_eq!(extracted.timeline_start_us, 1_500_000);
        assert_eq!(extracted.duration_us, 3_000_000);
        assert!((extracted.volume - 1.4).abs() < 1e-6);
    }
}
