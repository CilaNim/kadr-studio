//! Real-time lock-free SPSC audio transport built on [`ringbuf::HeapRb`].
//!
//! [`AudioRingConsumer::render_block`] and [`AudioRingConsumer::render_block_with_gain`]
//! perform zero heap allocations and acquire zero locks, making them safe for
//! real-time audio callbacks (Oboe / AVAudioEngine / CoreAudio).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::error::AudioError;
use crate::mixer::soft_clip_limit;

/// Configuration for a lock-free SPSC audio ring buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioRingConfig {
    /// Buffer capacity measured in interleaved audio frames.
    pub capacity_frames: usize,
    /// Number of interleaved channels (e.g. `1` for mono, `2` for stereo).
    pub channels: usize,
    /// Sample rate in Hertz.
    pub sample_rate: u32,
}

impl AudioRingConfig {
    /// Creates a stereo configuration with the given frame capacity and sample rate.
    pub fn stereo(capacity_frames: usize, sample_rate: u32) -> Self {
        Self {
            capacity_frames,
            channels: 2,
            sample_rate,
        }
    }

    /// Total capacity in interleaved `f32` samples.
    pub fn capacity_samples(&self) -> Result<usize, AudioError> {
        if self.capacity_frames == 0 {
            return Err(AudioError::invalid(
                "capacity_frames",
                "must be greater than 0",
            ));
        }
        if self.channels == 0 {
            return Err(AudioError::invalid("channels", "must be greater than 0"));
        }
        if self.sample_rate == 0 {
            return Err(AudioError::invalid("sample_rate", "must be greater than 0"));
        }
        self.capacity_frames
            .checked_mul(self.channels)
            .ok_or_else(|| AudioError::invalid("capacity_frames", "sample capacity overflow"))
    }
}

/// Producer endpoint owned by the audio mixer / decode worker thread.
pub struct AudioRingProducer {
    inner: HeapProd<f32>,
    channels: usize,
    sample_rate: u32,
    overruns: Arc<AtomicU64>,
}

/// Consumer endpoint owned by the real-time audio output callback thread.
pub struct AudioRingConsumer {
    inner: HeapCons<f32>,
    channels: usize,
    sample_rate: u32,
    underruns: Arc<AtomicU64>,
}

/// Creates a lock-free SPSC audio ring buffer split into producer and consumer endpoints.
pub fn audio_ring_channel(
    config: AudioRingConfig,
) -> Result<(AudioRingProducer, AudioRingConsumer), AudioError> {
    let cap_samples = config.capacity_samples()?;
    let rb = HeapRb::<f32>::new(cap_samples);
    let (prod, cons) = rb.split();
    let overruns = Arc::new(AtomicU64::new(0));
    let underruns = Arc::new(AtomicU64::new(0));

    let producer = AudioRingProducer {
        inner: prod,
        channels: config.channels,
        sample_rate: config.sample_rate,
        overruns,
    };
    let consumer = AudioRingConsumer {
        inner: cons,
        channels: config.channels,
        sample_rate: config.sample_rate,
        underruns,
    };
    Ok((producer, consumer))
}

impl AudioRingProducer {
    /// Channel count configured for this transport.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate in Hertz configured for this transport.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Total capacity in interleaved `f32` samples.
    pub fn capacity_samples(&self) -> usize {
        self.inner.capacity().get()
    }

    /// Number of free interleaved `f32` sample slots currently available for writing.
    pub fn vacant_samples(&self) -> usize {
        self.inner.vacant_len()
    }

    /// Number of interleaved `f32` samples currently buffered.
    pub fn occupied_samples(&self) -> usize {
        self.inner.occupied_len()
    }

    /// Total number of push calls that could not fit all provided samples.
    pub fn overrun_count(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    /// Pushes as many interleaved samples as fit without blocking or allocating.
    ///
    /// Returns the number of samples actually written. Increments the overrun counter
    /// if the buffer could not accept the entire slice.
    pub fn push_samples(&mut self, samples: &[f32]) -> usize {
        let pushed = self.inner.push_slice(samples);
        if pushed < samples.len() {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
        pushed
    }

    /// Pushes complete interleaved frames only (never splits a stereo frame across calls).
    ///
    /// Returns the number of complete frames written.
    pub fn push_frames(&mut self, samples: &[f32]) -> usize {
        let available_frames = (self.inner.vacant_len() / self.channels).min(samples.len() / self.channels);
        if available_frames == 0 {
            if samples.len() >= self.channels {
                self.overruns.fetch_add(1, Ordering::Relaxed);
            }
            return 0;
        }
        let sample_count = available_frames * self.channels;
        let pushed = self.inner.push_slice(&samples[..sample_count]);
        if sample_count < samples.len() {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
        pushed / self.channels
    }

    /// Pushes a single sample if space is available.
    pub fn try_push_sample(&mut self, sample: f32) -> bool {
        let ok = self.inner.try_push(sample).is_ok();
        if !ok {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// Pushes a single stereo frame `[left, right]` atomically if two sample slots are free.
    ///
    /// Returns `false` if this ring buffer is not stereo or lacks space for both samples.
    pub fn push_stereo_frame(&mut self, left: f32, right: f32) -> bool {
        if self.channels != 2 || self.inner.vacant_len() < 2 {
            self.overruns.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        self.inner.push_slice(&[left, right]) == 2
    }
}

impl AudioRingConsumer {
    /// Channel count configured for this transport.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate in Hertz configured for this transport.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Total capacity in interleaved `f32` samples.
    pub fn capacity_samples(&self) -> usize {
        self.inner.capacity().get()
    }

    /// Number of interleaved `f32` samples currently ready to read.
    pub fn occupied_samples(&self) -> usize {
        self.inner.occupied_len()
    }

    /// Number of complete interleaved frames currently ready to read.
    pub fn occupied_frames(&self) -> usize {
        self.inner.occupied_len() / self.channels
    }

    /// Returns `true` when no samples are buffered.
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Total number of `render_block` calls that experienced an underrun.
    pub fn underrun_count(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    /// Discards all currently buffered samples without blocking or allocating.
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    /// Pops available interleaved samples into `out` without zero-filling the tail.
    ///
    /// Returns the number of samples actually read.
    pub fn pop_samples(&mut self, out: &mut [f32]) -> usize {
        self.inner.pop_slice(out)
    }

    /// Pops a single sample if one is buffered.
    pub fn try_pop_sample(&mut self) -> Option<f32> {
        self.inner.try_pop()
    }

    /// Real-time audio callback entry point: fills `output` with buffered interleaved PCM.
    ///
    /// Zero heap allocations and zero locks. Any trailing samples that cannot be served
    /// due to buffer underrun are zero-filled and increment [`Self::underrun_count`].
    ///
    /// Returns the number of valid samples popped from the ring buffer before zero-padding.
    #[inline]
    pub fn render_block(&mut self, output: &mut [f32]) -> usize {
        let popped = self.inner.pop_slice(output);
        if popped < output.len() {
            output[popped..].fill(0.0);
            self.underruns.fetch_add(1, Ordering::Relaxed);
        }
        popped
    }

    /// Real-time render variant applying master gain and optional soft-clip limiting in-place.
    ///
    /// Zero heap allocations and zero locks.
    #[inline]
    pub fn render_block_with_gain(
        &mut self,
        output: &mut [f32],
        gain: f32,
        apply_limiter: bool,
    ) -> usize {
        let popped = self.render_block(output);
        let safe_gain = if gain.is_finite() {
            gain.max(0.0)
        } else {
            0.0
        };
        if apply_limiter {
            for sample in &mut output[..popped] {
                *sample = soft_clip_limit(*sample * safe_gain);
            }
        } else {
            for sample in &mut output[..popped] {
                let scaled = *sample * safe_gain;
                *sample = if scaled.is_finite() { scaled } else { 0.0 };
            }
        }
        popped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn reject_invalid_ring_config() {
        assert!(audio_ring_channel(AudioRingConfig::stereo(0, 48_000)).is_err());
        assert!(audio_ring_channel(AudioRingConfig {
            capacity_frames: 64,
            channels: 0,
            sample_rate: 48_000,
        })
        .is_err());
        assert!(audio_ring_channel(AudioRingConfig::stereo(64, 0)).is_err());
    }

    #[test]
    fn push_pop_and_underrun_zero_fill() {
        let (mut prod, mut cons) = audio_ring_channel(AudioRingConfig::stereo(4, 48_000)).unwrap();
        assert_eq!(prod.capacity_samples(), 8);
        assert!(cons.is_empty());

        let input = [0.25_f32, -0.25, 0.5, -0.5, 0.75, -0.75];
        assert_eq!(prod.push_samples(&input), 6);
        assert_eq!(cons.occupied_samples(), 6);
        assert_eq!(cons.occupied_frames(), 3);

        // Request 4 frames (8 samples): last frame must be zero-filled.
        let mut out = [99.0_f32; 8];
        let popped = cons.render_block(&mut out);
        assert_eq!(popped, 6);
        assert_eq!(&out[..6], &input);
        assert_eq!(&out[6..], &[0.0, 0.0]);
        assert_eq!(cons.underrun_count(), 1);
    }

    #[test]
    fn overrun_and_frame_aligned_push() {
        let (mut prod, mut cons) = audio_ring_channel(AudioRingConfig::stereo(2, 44_100)).unwrap();
        assert!(prod.push_stereo_frame(0.1, 0.2));
        assert_eq!(prod.vacant_samples(), 2);

        // 2 frames cannot both fit; only 1 complete frame should be pushed.
        let pushed_frames = prod.push_frames(&[0.3, 0.4, 0.5, 0.6]);
        assert_eq!(pushed_frames, 1);
        assert_eq!(prod.overrun_count(), 1);
        assert_eq!(cons.occupied_frames(), 2);
        assert!(!prod.push_stereo_frame(0.7, 0.8));

        cons.clear();
        assert!(cons.is_empty());
    }

    #[test]
    fn render_block_with_gain_limits_output() {
        let (mut prod, mut cons) = audio_ring_channel(AudioRingConfig::stereo(4, 48_000)).unwrap();
        prod.push_samples(&[1.0, -1.0, 2.0, -2.0]);
        let mut out = [0.0_f32; 4];
        let popped = cons.render_block_with_gain(&mut out, 2.0, true);
        assert_eq!(popped, 4);
        for s in out {
            assert!(s.is_finite());
            assert!(s.abs() <= 1.0);
        }
        assert!(out[0] > 0.9);
        assert!(out[1] < -0.9);
    }

    #[test]
    fn spsc_cross_thread_integrity() {
        let total_samples = 16_384_usize;
        let (mut prod, mut cons) =
            audio_ring_channel(AudioRingConfig::stereo(1024, 48_000)).unwrap();

        let producer_handle = thread::spawn(move || {
            let mut sent = 0_usize;
            let mut chunk = [0.0_f32; 128];
            while sent < total_samples {
                let n = (total_samples - sent).min(chunk.len());
                for (i, slot) in chunk[..n].iter_mut().enumerate() {
                    *slot = (sent + i) as f32;
                }
                let mut offset = 0;
                while offset < n {
                    let pushed = prod.push_samples(&chunk[offset..n]);
                    offset += pushed;
                    if pushed == 0 {
                        thread::yield_now();
                    }
                }
                sent += n;
            }
        });

        let mut received = Vec::with_capacity(total_samples);
        let mut block = [0.0_f32; 96];
        while received.len() < total_samples {
            let popped = cons.pop_samples(&mut block);
            if popped > 0 {
                received.extend_from_slice(&block[..popped]);
            } else {
                thread::yield_now();
            }
        }

        producer_handle.join().unwrap();
        assert_eq!(received.len(), total_samples);
        for (i, &val) in received.iter().enumerate() {
            assert_eq!(val, i as f32);
        }
    }
}
