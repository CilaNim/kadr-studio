use std::fmt;
use std::ops::{Add, AddAssign, Sub, SubAssign};

use serde::{Deserialize, Serialize};

use crate::error::TimelineError;

/// Microseconds per second.
pub const MICROS_PER_SEC: i64 = 1_000_000;

/// Default freeze-frame duration (3.0 seconds).
pub const FREEZE_FRAME_DURATION_US: TimeUs = TimeUs(3 * MICROS_PER_SEC);

/// Signed timeline/source timestamp or duration in microseconds.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct TimeUs(pub i64);

impl TimeUs {
    pub const ZERO: Self = Self(0);

    #[inline]
    pub const fn from_micros(us: i64) -> Self {
        Self(us)
    }

    #[inline]
    pub const fn from_millis(ms: i64) -> Self {
        Self(ms * 1_000)
    }

    #[inline]
    pub fn from_secs_f64(secs: f64) -> Self {
        Self((secs * MICROS_PER_SEC as f64).round() as i64)
    }

    #[inline]
    pub const fn as_micros(self) -> i64 {
        self.0
    }

    #[inline]
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / MICROS_PER_SEC as f64
    }

    #[inline]
    pub fn clamp(self, min: Self, max: Self) -> Self {
        Self(self.0.clamp(min.0, max.0))
    }

    #[inline]
    pub fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    #[inline]
    pub fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    #[inline]
    pub fn max_zero(self) -> Self {
        Self(self.0.max(0))
    }

    /// Snaps this timestamp to the nearest frame boundary for the given FPS.
    pub fn snap_to_frame(self, fps: RationalFps) -> Self {
        fps.snap_to_nearest_frame(self)
    }

    /// Formats the timestamp as `MM:SS.ff` using the supplied frame rate.
    /// Negative timestamps are prefixed with `-`.
    pub fn format_timecode(self, fps: RationalFps) -> String {
        let negative = self.0 < 0;
        let abs_us = self.0.unsigned_abs() as i128;
        let frame_idx = ((abs_us * i128::from(fps.num))
            + (i128::from(MICROS_PER_SEC) * i128::from(fps.den) / 2))
            / (i128::from(MICROS_PER_SEC) * i128::from(fps.den));
        let fps_nominal = fps.nominal_int().max(1) as i128;

        let frames = frame_idx % fps_nominal;
        let total_secs = frame_idx / fps_nominal;
        let secs = total_secs % 60;
        let mins = total_secs / 60;

        if negative {
            format!("-{mins:02}:{secs:02}.{frames:02}")
        } else {
            format!("{mins:02}:{secs:02}.{frames:02}")
        }
    }

    /// Parses a `MM:SS.ff` timecode string using the supplied frame rate.
    pub fn parse_timecode(input: &str, fps: RationalFps) -> Option<Self> {
        let s = input.trim();
        let (negative, rest) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (mm_ss, ff_str) = rest.split_once('.')?;
        let (mm_str, ss_str) = mm_ss.split_once(':')?;
        let mins: i64 = mm_str.parse().ok()?;
        let secs: i64 = ss_str.parse().ok()?;
        let frames: i64 = ff_str.parse().ok()?;
        if mins < 0 || !(0..60).contains(&secs) || frames < 0 {
            return None;
        }
        let fps_nominal = i64::from(fps.nominal_int().max(1));
        if frames >= fps_nominal {
            return None;
        }
        let total_frames = (mins * 60 + secs) * fps_nominal + frames;
        let us = fps.frame_to_time(total_frames);
        Some(if negative { Self(-us.0) } else { us })
    }
}

impl fmt::Display for TimeUs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}us", self.0)
    }
}

impl Add for TimeUs {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for TimeUs {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

impl Sub for TimeUs {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl SubAssign for TimeUs {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0;
    }
}

/// Exact rational frame rate representation (`num / den`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RationalFps {
    pub num: u32,
    pub den: u32,
}

impl RationalFps {
    pub const FPS_24: Self = Self { num: 24, den: 1 };
    pub const FPS_25: Self = Self { num: 25, den: 1 };
    pub const FPS_29_97: Self = Self {
        num: 30_000,
        den: 1_001,
    };
    pub const FPS_30: Self = Self { num: 30, den: 1 };
    pub const FPS_50: Self = Self { num: 50, den: 1 };
    pub const FPS_59_94: Self = Self {
        num: 60_000,
        den: 1_001,
    };
    pub const FPS_60: Self = Self { num: 60, den: 1 };

    pub fn new(num: u32, den: u32) -> Result<Self, TimelineError> {
        if num == 0 || den == 0 {
            return Err(TimelineError::InvalidFps { num, den });
        }
        let g = gcd(num, den);
        Ok(Self {
            num: num / g,
            den: den / g,
        })
    }

    #[inline]
    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den.max(1))
    }

    /// Rounded nominal integer FPS (e.g. 29.97 -> 30, 59.94 -> 60).
    #[inline]
    pub fn nominal_int(self) -> u32 {
        self.as_f64().round().max(1.0) as u32
    }

    /// Duration of one frame in microseconds (rounded to nearest microsecond).
    pub fn frame_duration_us(self) -> TimeUs {
        let num = i128::from(self.num.max(1));
        let den = i128::from(self.den.max(1));
        let us = (i128::from(MICROS_PER_SEC) * den + num / 2) / num;
        TimeUs(us as i64)
    }

    /// Converts a frame index to microseconds (rounded to nearest microsecond).
    pub fn frame_to_time(self, frame: i64) -> TimeUs {
        let num = i128::from(self.num.max(1));
        let den = i128::from(self.den.max(1));
        let numer = i128::from(frame) * i128::from(MICROS_PER_SEC) * den;
        let us = if numer >= 0 {
            (numer + num / 2) / num
        } else {
            (numer - num / 2) / num
        };
        TimeUs(us as i64)
    }

    /// Converts a timestamp to the nearest frame index.
    pub fn time_to_frame(self, time: TimeUs) -> i64 {
        let num = i128::from(self.num.max(1));
        let den = i128::from(self.den.max(1));
        let denom = i128::from(MICROS_PER_SEC) * den;
        let numer = i128::from(time.0) * num;
        let frame = if numer >= 0 {
            (numer + denom / 2) / denom
        } else {
            (numer - denom / 2) / denom
        };
        frame as i64
    }

    /// Converts a timestamp to the frame index containing it (floor).
    pub fn time_to_frame_floor(self, time: TimeUs) -> i64 {
        let num = i128::from(self.num.max(1));
        let den = i128::from(self.den.max(1));
        let denom = i128::from(MICROS_PER_SEC) * den;
        let numer = i128::from(time.0) * num;
        numer.div_euclid(denom) as i64
    }

    /// Snaps a timestamp to the nearest frame boundary.
    pub fn snap_to_nearest_frame(self, time: TimeUs) -> TimeUs {
        self.frame_to_time(self.time_to_frame(time))
    }

    /// Snaps a timestamp down to the start of its containing frame.
    pub fn snap_to_floor_frame(self, time: TimeUs) -> TimeUs {
        self.frame_to_time(self.time_to_frame_floor(time))
    }
}

impl Default for RationalFps {
    fn default() -> Self {
        Self::FPS_30
    }
}

impl fmt::Display for RationalFps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{} fps", self.num)
        } else {
            write!(f, "{:.2} fps", self.as_f64())
        }
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}
