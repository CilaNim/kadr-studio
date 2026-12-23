//! Error types for the `engine_audio` crate.

use thiserror::Error;

/// Errors returned by audio transport, mixing, DSP, analysis, and encoding operations.
#[derive(Debug, Error)]
pub enum AudioError {
    /// A numeric or structural parameter was outside its valid domain.
    #[error("invalid audio parameter `{name}`: {reason}")]
    InvalidParameter {
        /// Parameter name.
        name: &'static str,
        /// Human-readable validation failure reason.
        reason: String,
    },

    /// An interleaved PCM sample buffer length is not divisible by the channel count.
    #[error("sample buffer length {len} is not divisible by channel count {channels}")]
    UnalignedBuffer {
        /// Actual sample count in the slice.
        len: usize,
        /// Interleaved channel count.
        channels: usize,
    },

    /// A caller-supplied output buffer is smaller than required.
    #[error("output buffer too small: expected at least {expected} samples, got {actual}")]
    BufferTooSmall {
        /// Minimum required sample count.
        expected: usize,
        /// Provided sample count.
        actual: usize,
    },

    /// WAV payload size exceeds the 32-bit RIFF chunk limit (~4 GiB).
    #[error("WAV data size {bytes} bytes exceeds the 4 GiB RIFF format limit")]
    WavTooLarge {
        /// Computed PCM payload byte length.
        bytes: u64,
    },

    /// An I/O error occurred while writing an audio file.
    #[error("audio I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl AudioError {
    /// Helper for constructing [`AudioError::InvalidParameter`].
    pub(crate) fn invalid(name: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidParameter {
            name,
            reason: reason.into(),
        }
    }
}

/// Validates channel count, sample rate, and interleaved buffer alignment.
pub(crate) fn validate_pcm(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Result<usize, AudioError> {
    if channels == 0 {
        return Err(AudioError::invalid("channels", "must be at least 1"));
    }
    if sample_rate == 0 {
        return Err(AudioError::invalid("sample_rate", "must be greater than 0"));
    }
    if !samples.len().is_multiple_of(channels) {
        return Err(AudioError::UnalignedBuffer {
            len: samples.len(),
            channels,
        });
    }
    Ok(samples.len() / channels)
}
