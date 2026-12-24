use serde::{Deserialize, Serialize};

use crate::time::TimeUs;

/// 2D point / vector used for position and mask scale/center keyframes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Interpolation easing curve between two keyframes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// Applies the easing curve to normalized progress `t` in `[0.0, 1.0]`.
    #[inline]
    pub fn apply(self, t: f64) -> f64 {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else if t.is_sign_positive() && t.is_infinite() {
            1.0
        } else {
            0.0
        };
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t * t,
            Self::EaseOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Self::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - (u * u * u) / 2.0
                }
            }
        }
    }
}

/// Linearly interpolatable keyframe value.
pub trait Interpolate: Clone + PartialEq {
    fn lerp(&self, other: &Self, t: f64) -> Self;
}

impl Interpolate for f64 {
    #[inline]
    fn lerp(&self, other: &Self, t: f64) -> Self {
        self + (other - self) * t
    }
}

impl Interpolate for f32 {
    #[inline]
    fn lerp(&self, other: &Self, t: f64) -> Self {
        (*self as f64 + (*other as f64 - *self as f64) * t) as f32
    }
}

impl Interpolate for Vec2 {
    #[inline]
    fn lerp(&self, other: &Self, t: f64) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }
}

/// A single timed keyframe expressed in clip-local output microseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe<T> {
    pub time_us: TimeUs,
    pub value: T,
    pub easing: Easing,
}

impl<T> Keyframe<T> {
    pub fn new(time_us: TimeUs, value: T, easing: Easing) -> Self {
        Self {
            time_us: time_us.max_zero(),
            value,
            easing,
        }
    }
}

/// Sorted list of keyframes for a single animatable clip property.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframeTrack<T> {
    pub frames: Vec<Keyframe<T>>,
}

impl<T> Default for KeyframeTrack<T> {
    fn default() -> Self {
        Self { frames: Vec::new() }
    }
}

impl<T: Interpolate> KeyframeTrack<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Inserts or replaces a keyframe at the exact `time_us`, maintaining sorted order.
    pub fn set(&mut self, time_us: TimeUs, value: T, easing: Easing) {
        let time_us = time_us.max_zero();
        match self.frames.binary_search_by_key(&time_us, |k| k.time_us) {
            Ok(idx) => {
                self.frames[idx].value = value;
                self.frames[idx].easing = easing;
            }
            Err(idx) => {
                self.frames
                    .insert(idx, Keyframe::new(time_us, value, easing));
            }
        }
    }

    /// Removes the nearest keyframe within `tolerance_us`, returning it if removed.
    pub fn remove_near(&mut self, time_us: TimeUs, tolerance_us: TimeUs) -> Option<Keyframe<T>> {
        let tol = tolerance_us.0.abs();
        let idx = self.find_nearest_within(time_us, tol)?;
        Some(self.frames.remove(idx))
    }

    /// VN-style diamond toggle (`+◆` / `-◆`):
    /// - If a keyframe exists within `tolerance_us` of `time_us`, removes it and returns `false`.
    /// - Otherwise inserts a new keyframe with `value` and `easing` and returns `true`.
    pub fn toggle_at(
        &mut self,
        time_us: TimeUs,
        value: T,
        tolerance_us: TimeUs,
        easing: Easing,
    ) -> bool {
        if self.remove_near(time_us, tolerance_us).is_some() {
            false
        } else {
            self.set(time_us, value, easing);
            true
        }
    }

    /// Returns whether a keyframe exists within `tolerance_us` of `time_us`.
    pub fn has_at(&self, time_us: TimeUs, tolerance_us: TimeUs) -> bool {
        self.find_nearest_within(time_us, tolerance_us.0.abs())
            .is_some()
    }

    /// Sorts keyframes by `time_us`, clamps negative timestamps to `0`, and deduplicates
    /// identical timestamps (keeping the last frame's value/easing for each timestamp).
    pub fn normalize(&mut self) {
        for frame in &mut self.frames {
            frame.time_us = frame.time_us.max_zero();
        }
        self.frames.sort_by_key(|k| k.time_us);
        let mut deduped: Vec<Keyframe<T>> = Vec::with_capacity(self.frames.len());
        for frame in self.frames.drain(..) {
            if let Some(last) = deduped.last_mut() {
                if last.time_us == frame.time_us {
                    *last = frame;
                    continue;
                }
            }
            deduped.push(frame);
        }
        self.frames = deduped;
    }

    /// Evaluates the interpolated property value at clip-local `local_us`.
    /// Returns `None` if this track has no keyframes.
    ///
    /// Hardened against unsorted frames, duplicate timestamps, zero-span intervals,
    /// and non-finite interpolation factors (never panics or returns `NaN`).
    pub fn evaluate(&self, local_us: TimeUs) -> Option<T> {
        let first = self.frames.first()?;
        if self.frames.len() == 1 {
            return Some(first.value.clone());
        }

        let strictly_sorted = self.frames.windows(2).all(|w| w[0].time_us < w[1].time_us);
        if strictly_sorted {
            if local_us <= first.time_us {
                return Some(first.value.clone());
            }
            let last = self.frames.last()?;
            if local_us >= last.time_us {
                return Some(last.value.clone());
            }

            match self.frames.binary_search_by_key(&local_us, |k| k.time_us) {
                Ok(idx) => Some(self.frames[idx].value.clone()),
                Err(idx) => {
                    let a = &self.frames[idx - 1];
                    let b = &self.frames[idx];
                    Some(interpolate_pair(a, b, local_us))
                }
            }
        } else {
            // Unsorted or duplicate timestamps: locate tightest bracket without panicking.
            let mut min_frame = first;
            let mut max_frame = first;
            let mut best_before: Option<&Keyframe<T>> = None;
            let mut best_after: Option<&Keyframe<T>> = None;
            let mut exact: Option<&Keyframe<T>> = None;

            for k in &self.frames {
                if k.time_us <= min_frame.time_us {
                    min_frame = k;
                }
                if k.time_us >= max_frame.time_us {
                    max_frame = k;
                }
                if k.time_us == local_us {
                    // Last duplicate wins to match `set()` / `normalize()` semantics.
                    exact = Some(k);
                } else if k.time_us < local_us {
                    if best_before.is_none_or(|b| k.time_us >= b.time_us) {
                        best_before = Some(k);
                    }
                } else if best_after.is_none_or(|a| k.time_us <= a.time_us) {
                    best_after = Some(k);
                }
            }

            if let Some(hit) = exact {
                return Some(hit.value.clone());
            }
            match (best_before, best_after) {
                (Some(a), Some(b)) => Some(interpolate_pair(a, b, local_us)),
                (None, _) => Some(min_frame.value.clone()),
                (_, None) => Some(max_frame.value.clone()),
            }
        }
    }

    /// Splits this track at `local_us`, cleanly re-basing the right half to start at `0`.
    /// If keyframes span across `local_us`, an exact interpolated anchor keyframe is placed
    /// at the boundary in both halves so motion continuity is preserved.
    pub fn split_at(&self, local_us: TimeUs) -> (Self, Self) {
        if self.frames.is_empty() {
            return (Self::new(), Self::new());
        }

        let boundary = local_us.max_zero();
        let mut left = Vec::new();
        let mut right = Vec::new();

        let has_strict_before = self.frames.iter().any(|k| k.time_us < boundary);
        let has_strict_after = self.frames.iter().any(|k| k.time_us > boundary);
        let exact_at_boundary = self
            .frames
            .iter()
            .find(|k| k.time_us == boundary)
            .cloned();

        for k in &self.frames {
            if k.time_us < boundary {
                left.push(k.clone());
            } else if k.time_us > boundary {
                right.push(Keyframe {
                    time_us: k.time_us - boundary,
                    value: k.value.clone(),
                    easing: k.easing,
                });
            }
        }

        if let Some(exact) = exact_at_boundary {
            left.push(exact.clone());
            right.insert(
                0,
                Keyframe {
                    time_us: TimeUs::ZERO,
                    value: exact.value,
                    easing: exact.easing,
                },
            );
        } else if has_strict_before && has_strict_after {
            if let Some(val) = self.evaluate(boundary) {
                left.push(Keyframe::new(boundary, val.clone(), Easing::Linear));
                right.insert(0, Keyframe::new(TimeUs::ZERO, val, Easing::Linear));
            }
        }

        (Self { frames: left }, Self { frames: right })
    }

    /// Shifts all keyframe times by `delta_us`, clamping to `>= 0`.
    pub fn shift(&mut self, delta_us: TimeUs) {
        for k in &mut self.frames {
            k.time_us = (k.time_us + delta_us).max_zero();
        }
        self.frames.sort_by_key(|k| k.time_us);
    }

    fn find_nearest_within(&self, target: TimeUs, tol: i64) -> Option<usize> {
        let mut best: Option<(usize, i64)> = None;
        for (idx, k) in self.frames.iter().enumerate() {
            let dist = (k.time_us.0 - target.0).abs();
            if dist <= tol && best.is_none_or(|(_, d)| dist < d) {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }
}

#[inline]
fn interpolate_pair<T: Interpolate>(a: &Keyframe<T>, b: &Keyframe<T>, local_us: TimeUs) -> T {
    let span = b.time_us.0.saturating_sub(a.time_us.0);
    if span <= 0 {
        return b.value.clone();
    }
    let delta = local_us.0.saturating_sub(a.time_us.0);
    let raw_t = delta as f64 / span as f64;
    let linear_t = if raw_t.is_finite() {
        raw_t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let eased = a.easing.apply(linear_t);
    let eased_t = if eased.is_finite() {
        eased.clamp(0.0, 1.0)
    } else {
        0.0
    };
    a.value.lerp(&b.value, eased_t)
}

/// Complete animatable keyframe set for a clip.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipKeyframes {
    pub position: KeyframeTrack<Vec2>,
    pub scale: KeyframeTrack<f64>,
    pub rotation: KeyframeTrack<f64>,
    pub opacity: KeyframeTrack<f64>,
    pub volume: KeyframeTrack<f64>,
}

impl ClipKeyframes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.position.is_empty()
            && self.scale.is_empty()
            && self.rotation.is_empty()
            && self.opacity.is_empty()
            && self.volume.is_empty()
    }

    /// Splits all 5 keyframe tracks at clip-local output offset `local_us`.
    pub fn split_at(&self, local_us: TimeUs) -> (Self, Self) {
        let (pos_l, pos_r) = self.position.split_at(local_us);
        let (scl_l, scl_r) = self.scale.split_at(local_us);
        let (rot_l, rot_r) = self.rotation.split_at(local_us);
        let (opa_l, opa_r) = self.opacity.split_at(local_us);
        let (vol_l, vol_r) = self.volume.split_at(local_us);

        (
            Self {
                position: pos_l,
                scale: scl_l,
                rotation: rot_l,
                opacity: opa_l,
                volume: vol_l,
            },
            Self {
                position: pos_r,
                scale: scl_r,
                rotation: rot_r,
                opacity: opa_r,
                volume: vol_r,
            },
        )
    }

    /// Toggles a keyframe for the specified property at `local_us`.
    /// Returns `true` if a keyframe was added, `false` if an existing keyframe was removed.
    pub fn toggle_at(
        &mut self,
        property: KeyframeProperty,
        local_us: TimeUs,
        value: KeyframeValue,
        tolerance_us: TimeUs,
        easing: Easing,
    ) -> bool {
        match (property, value) {
            (KeyframeProperty::Position, KeyframeValue::Vec2(v)) => {
                self.position.toggle_at(local_us, v, tolerance_us, easing)
            }
            (KeyframeProperty::Scale, KeyframeValue::Scalar(v)) => {
                self.scale.toggle_at(local_us, v, tolerance_us, easing)
            }
            (KeyframeProperty::Rotation, KeyframeValue::Scalar(v)) => {
                self.rotation.toggle_at(local_us, v, tolerance_us, easing)
            }
            (KeyframeProperty::Opacity, KeyframeValue::Scalar(v)) => {
                self.opacity.toggle_at(local_us, v, tolerance_us, easing)
            }
            (KeyframeProperty::Volume, KeyframeValue::Scalar(v)) => {
                self.volume.toggle_at(local_us, v, tolerance_us, easing)
            }
            _ => false,
        }
    }
}

/// Identifies an animatable clip property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyframeProperty {
    Position,
    Scale,
    Rotation,
    Opacity,
    Volume,
}

/// Dynamically typed value corresponding to a [`KeyframeProperty`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum KeyframeValue {
    Vec2(Vec2),
    Scalar(f64),
}

impl KeyframeValue {
    pub fn matches(self, property: KeyframeProperty) -> bool {
        matches!(
            (property, self),
            (KeyframeProperty::Position, Self::Vec2(_))
                | (
                    KeyframeProperty::Scale
                        | KeyframeProperty::Rotation
                        | KeyframeProperty::Opacity
                        | KeyframeProperty::Volume,
                    Self::Scalar(_)
                )
        )
    }
}
