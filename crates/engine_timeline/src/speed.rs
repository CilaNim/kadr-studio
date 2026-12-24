use serde::{Deserialize, Serialize};

use crate::error::TimelineError;
use crate::time::TimeUs;

pub const MIN_SPEED: f64 = 0.1;
pub const MAX_SPEED: f64 = 8.0;
pub const SPEED_STEP: f64 = 0.05;
pub const MIN_CURVE_POINTS: usize = 2;
pub const MAX_CURVE_POINTS: usize = 12;

/// 16-point Gauss-Legendre nodes on `[-1, 1]`.
const GL16_NODES: [f64; 16] = [
    -0.9894009349916499,
    -0.9445750230732326,
    -0.8656312023878318,
    -0.755_404_408_355_003,
    -0.6178762444026438,
    -0.4580167776572274,
    -0.2816035507792589,
    -0.09501250983763744,
    0.09501250983763744,
    0.2816035507792589,
    0.4580167776572274,
    0.6178762444026438,
    0.755_404_408_355_003,
    0.8656312023878318,
    0.9445750230732326,
    0.9894009349916499,
];

/// 16-point Gauss-Legendre weights on `[-1, 1]`.
const GL16_WEIGHTS: [f64; 16] = [
    0.027152459411754096,
    0.062253523938647894,
    0.09515851168249279,
    0.12462897125553388,
    0.14959598881657673,
    0.16915651939500254,
    0.18260341504492358,
    0.1894506104550685,
    0.1894506104550685,
    0.18260341504492358,
    0.16915651939500254,
    0.14959598881657673,
    0.12462897125553388,
    0.09515851168249279,
    0.062253523938647894,
    0.027152459411754096,
];

/// Built-in VN-style speed curve presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpeedPreset {
    Montage,
    Hero,
    Bullet,
    JumpCut,
    FlashIn,
    FlashOut,
}

impl SpeedPreset {
    /// Returns the normalized control points `(u, speed)` for this preset.
    pub fn control_points(self) -> Vec<SpeedControlPoint> {
        let pairs: &[(f64, f64)] = match self {
            Self::Montage => &[
                (0.0, 0.9),
                (0.25, 2.0),
                (0.5, 0.5),
                (0.75, 2.2),
                (1.0, 1.0),
            ],
            Self::Hero => &[
                (0.0, 1.0),
                (0.25, 4.0),
                (0.45, 0.4),
                (0.65, 0.4),
                (0.85, 4.0),
                (1.0, 1.0),
            ],
            Self::Bullet => &[
                (0.0, 5.0),
                (0.25, 3.5),
                (0.5, 0.3),
                (0.75, 3.5),
                (1.0, 5.0),
            ],
            Self::JumpCut => &[
                (0.0, 0.8),
                (0.2, 4.5),
                (0.4, 0.7),
                (0.6, 4.5),
                (0.8, 0.7),
                (1.0, 1.0),
            ],
            Self::FlashIn => &[(0.0, 6.0), (0.3, 2.5), (0.65, 1.0), (1.0, 1.0)],
            Self::FlashOut => &[(0.0, 1.0), (0.35, 1.0), (0.7, 2.5), (1.0, 6.0)],
        };
        pairs
            .iter()
            .map(|&(u, speed)| SpeedControlPoint { u, speed })
            .collect()
    }
}

/// Control point on a variable speed curve.
/// `u` is normalized source position in `[0.0, 1.0]`, `speed` is multiplier in `[0.1, 8.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedControlPoint {
    pub u: f64,
    pub speed: f64,
}

impl SpeedControlPoint {
    pub fn new(u: f64, speed: f64) -> Self {
        Self {
            u: u.clamp(0.0, 1.0),
            speed: speed.clamp(MIN_SPEED, MAX_SPEED),
        }
    }
}

/// Clip speed configuration: either constant rate or smooth Bezier/Hermite speed curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SpeedConfig {
    Regular {
        rate: f64,
        keep_pitch: bool,
    },
    Curve {
        points: Vec<SpeedControlPoint>,
        preset: Option<SpeedPreset>,
    },
}

impl Default for SpeedConfig {
    fn default() -> Self {
        Self::Regular {
            rate: 1.0,
            keep_pitch: true,
        }
    }
}

impl SpeedConfig {
    /// Creates a regular constant-speed configuration with clamped rate.
    pub fn regular(rate: f64, keep_pitch: bool) -> Result<Self, TimelineError> {
        if !rate.is_finite() || !(MIN_SPEED..=MAX_SPEED).contains(&rate) {
            return Err(TimelineError::InvalidSpeed(rate));
        }
        Ok(Self::Regular { rate, keep_pitch })
    }

    /// Snaps a regular speed rate to the nearest `0.05` step within `[0.1, 8.0]`.
    pub fn snap_rate_step(rate: f64) -> f64 {
        let clamped = rate.clamp(MIN_SPEED, MAX_SPEED);
        let stepped = (clamped / SPEED_STEP).round() * SPEED_STEP;
        // Round to 2 decimal places to eliminate IEEE-754 representation drift (e.g. 1.1500000000000001).
        (stepped * 100.0).round() / 100.0
    }

    /// Adjusts a regular speed rate by `delta_steps` increments of `0.05`.
    pub fn step_rate(rate: f64, delta_steps: i32) -> f64 {
        let next = Self::snap_rate_step(rate) + f64::from(delta_steps) * SPEED_STEP;
        Self::snap_rate_step(next)
    }

    /// Creates a validated speed curve from control points.
    pub fn curve(
        points: Vec<SpeedControlPoint>,
        preset: Option<SpeedPreset>,
    ) -> Result<Self, TimelineError> {
        let normalized = validate_and_sort_points(points)?;
        Ok(Self::Curve {
            points: normalized,
            preset,
        })
    }

    /// Creates a speed curve from a built-in preset.
    pub fn from_preset(preset: SpeedPreset) -> Self {
        Self::Curve {
            points: preset.control_points(),
            preset: Some(preset),
        }
    }

    /// Returns whether this speed configuration is neutral (1.0x constant).
    pub fn is_unity(&self) -> bool {
        match self {
            Self::Regular { rate, .. } => (*rate - 1.0).abs() < 1e-6,
            Self::Curve { points, .. } => points.iter().all(|p| (p.speed - 1.0).abs() < 1e-6),
        }
    }

    /// Evaluates instantaneous speed `v(u)` at normalized position `u` in `[0.0, 1.0]`.
    /// Guarded against `NaN`, non-finite values, and zero/negative speeds.
    pub fn speed_at(&self, u: f64) -> f64 {
        let u = if u.is_finite() {
            u.clamp(0.0, 1.0)
        } else if u.is_sign_positive() && u.is_infinite() {
            1.0
        } else {
            0.0
        };
        match self {
            Self::Regular { rate, .. } => sanitize_speed(*rate),
            Self::Curve { points, .. } => {
                if points.is_empty() {
                    return 1.0;
                }
                if points.len() == 1 {
                    return sanitize_speed(points[0].speed);
                }
                let tangents = compute_fritsch_carlson_tangents(points);
                eval_curve_with_tangents(points, &tangents, u)
            }
        }
    }

    /// Computes normalized integral `I(u) = ∫_0^u (1 / v(s)) ds` using 16-point Gauss-Legendre
    /// quadrature per curve segment.
    ///
    /// Multiply by `source_duration_us` to get output time offset in microseconds.
    /// Guarded against `NaN`, non-finite values, and zero/negative speeds.
    pub fn integrate_inverse_speed(&self, u_end: f64) -> f64 {
        if u_end.is_nan() || u_end <= 0.0 {
            return 0.0;
        }
        let u_end = u_end.clamp(0.0, 1.0);
        match self {
            Self::Regular { rate, .. } => u_end / sanitize_speed(*rate),
            Self::Curve { points, .. } => {
                if points.len() < 2 {
                    let rate = points.first().map_or(1.0, |p| sanitize_speed(p.speed));
                    return u_end / rate;
                }
                let tangents = compute_fritsch_carlson_tangents(points);
                let result = integrate_with_tangents(points, &tangents, u_end);
                if result.is_finite() && result >= 0.0 {
                    result
                } else {
                    u_end
                }
            }
        }
    }

    /// Exact output duration in microseconds for a given source span.
    /// Always returns a non-negative finite duration (falling back to `source_duration_us` if
    /// curve parameters are corrupted/non-finite).
    pub fn output_duration_us(&self, source_duration_us: TimeUs) -> TimeUs {
        if source_duration_us.0 <= 0 {
            return TimeUs::ZERO;
        }
        let factor = self.integrate_inverse_speed(1.0);
        if !factor.is_finite() || factor <= 0.0 {
            return source_duration_us;
        }
        let raw = source_duration_us.0 as f64 * factor;
        if !raw.is_finite() || raw <= 0.0 {
            return source_duration_us;
        }
        TimeUs(raw.round().clamp(1.0, (i64::MAX / 2) as f64) as i64)
    }

    /// Forward mapping: `source_offset_us -> output_offset_us`.
    pub fn source_to_output_us(&self, source_offset_us: TimeUs, source_duration_us: TimeUs) -> TimeUs {
        if source_duration_us.0 <= 0 || source_offset_us.0 <= 0 {
            return TimeUs::ZERO;
        }
        if source_offset_us >= source_duration_us {
            return self.output_duration_us(source_duration_us);
        }
        let u = source_offset_us.0 as f64 / source_duration_us.0 as f64;
        let integral = self.integrate_inverse_speed(u);
        let raw = source_duration_us.0 as f64 * integral;
        if !raw.is_finite() || raw <= 0.0 {
            return TimeUs::ZERO;
        }
        TimeUs(raw.round().clamp(0.0, (i64::MAX / 2) as f64) as i64)
    }

    /// Inverse mapping: `output_offset_us -> source_offset_us`.
    /// Uses bracketed binary search followed by Newton-Raphson refinement to achieve sub-microsecond accuracy.
    pub fn output_to_source_us(&self, output_offset_us: TimeUs, source_duration_us: TimeUs) -> TimeUs {
        if source_duration_us.0 <= 0 || output_offset_us.0 <= 0 {
            return TimeUs::ZERO;
        }
        let total_out = self.output_duration_us(source_duration_us);
        if output_offset_us >= total_out {
            return source_duration_us;
        }

        match self {
            Self::Regular { rate, .. } => {
                let src = output_offset_us.0 as f64 * sanitize_speed(*rate);
                if !src.is_finite() {
                    return source_duration_us;
                }
                TimeUs((src.round() as i64).clamp(0, source_duration_us.0))
            }
            Self::Curve { points, .. } => {
                if points.len() < 2 {
                    let rate = points.first().map_or(1.0, |p| sanitize_speed(p.speed));
                    let src = output_offset_us.0 as f64 * rate;
                    if !src.is_finite() {
                        return source_duration_us;
                    }
                    return TimeUs((src.round() as i64).clamp(0, source_duration_us.0));
                }
                let target_integral = output_offset_us.0 as f64 / source_duration_us.0 as f64;
                let tangents = compute_fritsch_carlson_tangents(points);

                // Binary search to locate a tight bracket [lo, hi].
                let mut lo = 0.0_f64;
                let mut hi = 1.0_f64;
                for _ in 0..32 {
                    let mid = 0.5 * (lo + hi);
                    let val = integrate_with_tangents(points, &tangents, mid);
                    if val < target_integral {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }

                // Newton-Raphson refinement inside [lo, hi] using dI/du = 1 / v(u).
                let mut u = 0.5 * (lo + hi);
                for _ in 0..8 {
                    let err = integrate_with_tangents(points, &tangents, u) - target_integral;
                    if err.abs() < 1e-12 {
                        break;
                    }
                    let v = eval_curve_with_tangents(points, &tangents, u);
                    // I'(u) = 1/v(u), so Newton step is u - err * v(u).
                    let candidate = u - err * v;
                    if candidate > lo && candidate < hi {
                        u = candidate;
                    } else {
                        u = 0.5 * (lo + hi);
                    }
                    if err < 0.0 {
                        lo = u;
                    } else {
                        hi = u;
                    }
                }

                let src = (u * source_duration_us.0 as f64).round() as i64;
                TimeUs(src.clamp(0, source_duration_us.0))
            }
        }
    }

    /// Splits this speed config at normalized source fraction `f` in `(0.0, 1.0)`.
    /// Both halves preserve the exact speed curve profile over their respective spans.
    pub fn split_at_fraction(&self, f: f64) -> (Self, Self) {
        let f = f.clamp(1e-6, 1.0 - 1e-6);
        match self {
            Self::Regular { .. } => (self.clone(), self.clone()),
            Self::Curve { points, .. } => {
                if points.len() < 2 {
                    return (self.clone(), self.clone());
                }
                let tangents = compute_fritsch_carlson_tangents(points);
                let v_split = eval_curve_with_tangents(points, &tangents, f);

                let mut left = Vec::with_capacity(points.len() + 1);
                let mut right = Vec::with_capacity(points.len() + 1);

                for p in points {
                    if p.u < f - 1e-9 {
                        left.push(SpeedControlPoint::new(p.u / f, p.speed));
                    } else if p.u > f + 1e-9 {
                        right.push(SpeedControlPoint::new((p.u - f) / (1.0 - f), p.speed));
                    }
                }

                left.push(SpeedControlPoint::new(1.0, v_split));
                right.insert(0, SpeedControlPoint::new(0.0, v_split));

                let left = ensure_curve_limits(left, points, &tangents, 0.0, f);
                let right = ensure_curve_limits(right, points, &tangents, f, 1.0);

                (
                    Self::Curve {
                        points: left,
                        preset: None,
                    },
                    Self::Curve {
                        points: right,
                        preset: None,
                    },
                )
            }
        }
    }
}

fn validate_and_sort_points(
    mut points: Vec<SpeedControlPoint>,
) -> Result<Vec<SpeedControlPoint>, TimelineError> {
    if points.len() < MIN_CURVE_POINTS || points.len() > MAX_CURVE_POINTS {
        return Err(TimelineError::InvalidSpeedCurve(format!(
            "expected {MIN_CURVE_POINTS}..={MAX_CURVE_POINTS} control points, got {}",
            points.len()
        )));
    }
    for p in &points {
        if !p.u.is_finite() || !p.speed.is_finite() {
            return Err(TimelineError::InvalidSpeedCurve(
                "control points must be finite".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&p.u) {
            return Err(TimelineError::InvalidSpeedCurve(format!(
                "point u={} out of range 0.0..=1.0",
                p.u
            )));
        }
        if !(MIN_SPEED..=MAX_SPEED).contains(&p.speed) {
            return Err(TimelineError::InvalidSpeedCurve(format!(
                "point speed={} out of range {MIN_SPEED}..={MAX_SPEED}",
                p.speed
            )));
        }
    }

    points.sort_by(|a, b| a.u.total_cmp(&b.u));

    // Reject duplicate u coordinates (would cause division by zero in spline slopes).
    for pair in points.windows(2) {
        if (pair[1].u - pair[0].u).abs() < 1e-6 {
            return Err(TimelineError::InvalidSpeedCurve(
                "control points must have strictly increasing u positions".to_string(),
            ));
        }
    }

    // Ensure curve spans full [0.0, 1.0] interval.
    if points[0].u > 0.0 {
        points[0].u = 0.0;
    }
    if let Some(last) = points.last_mut() {
        if last.u < 1.0 {
            last.u = 1.0;
        }
    }
    Ok(points)
}

fn ensure_curve_limits(
    mut segment: Vec<SpeedControlPoint>,
    orig_points: &[SpeedControlPoint],
    orig_tangents: &[f64],
    u_start: f64,
    u_end: f64,
) -> Vec<SpeedControlPoint> {
    if segment.len() >= MIN_CURVE_POINTS && segment.len() <= MAX_CURVE_POINTS {
        // Ensure exact endpoints at 0.0 and 1.0.
        if let Some(first) = segment.first_mut() {
            first.u = 0.0;
        }
        if let Some(last) = segment.last_mut() {
            last.u = 1.0;
        }
        return segment;
    }

    // Fallback: resample uniformly across [u_start, u_end] respecting [MIN_CURVE_POINTS, MAX_CURVE_POINTS].
    let count = segment.len().clamp(MIN_CURVE_POINTS, MAX_CURVE_POINTS);
    let span = (u_end - u_start).max(1e-9);
    (0..count)
        .map(|i| {
            let local_u = i as f64 / (count - 1) as f64;
            let orig_u = u_start + local_u * span;
            let speed = eval_curve_with_tangents(orig_points, orig_tangents, orig_u);
            SpeedControlPoint::new(local_u, speed)
        })
        .collect()
}

#[inline]
fn sanitize_speed(speed: f64) -> f64 {
    if !speed.is_finite() || speed <= 0.0 {
        1.0
    } else {
        speed.clamp(MIN_SPEED, MAX_SPEED)
    }
}

/// Computes Fritsch-Carlson monotone-preserving cubic Hermite tangents.
/// Guarantees zero overshoot beyond adjacent control-point values, keeping `v(u)` smooth and bounded.
fn compute_fritsch_carlson_tangents(points: &[SpeedControlPoint]) -> Vec<f64> {
    let n = points.len();
    if n < 2 {
        return vec![0.0; n];
    }

    let mut h = vec![0.0_f64; n - 1];
    let mut delta = vec![0.0_f64; n - 1];
    for i in 0..n - 1 {
        let u0 = if points[i].u.is_finite() {
            points[i].u
        } else {
            0.0
        };
        let u1 = if points[i + 1].u.is_finite() {
            points[i + 1].u
        } else {
            1.0
        };
        let s0 = sanitize_speed(points[i].speed);
        let s1 = sanitize_speed(points[i + 1].speed);
        h[i] = (u1 - u0).max(1e-9);
        let d = (s1 - s0) / h[i];
        delta[i] = if d.is_finite() { d } else { 0.0 };
    }

    let mut m = vec![0.0_f64; n];
    m[0] = delta[0];
    m[n - 1] = delta[n - 2];

    for i in 1..n - 1 {
        if delta[i - 1] * delta[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            // Weighted harmonic mean preserves local monotonicity (Fritsch-Butland).
            let w1 = 2.0 * h[i] + h[i - 1];
            let w2 = h[i] + 2.0 * h[i - 1];
            let val = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
            m[i] = if val.is_finite() { val } else { 0.0 };
        }
    }

    // Clamp endpoint tangents to prevent overshoot on steep first/last segments.
    for i in 0..n - 1 {
        if delta[i].abs() < 1e-12 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
        } else {
            let alpha = m[i] / delta[i];
            let beta = m[i + 1] / delta[i];
            let s = alpha * alpha + beta * beta;
            if s > 9.0 && s.is_finite() {
                let tau = 3.0 / s.sqrt();
                m[i] = tau * alpha * delta[i];
                m[i + 1] = tau * beta * delta[i];
            } else if !s.is_finite() {
                m[i] = 0.0;
                m[i + 1] = 0.0;
            }
        }
    }

    m
}

/// Evaluates cubic Hermite spline (equivalent to cubic Bezier with handles `p0 + h*m0/3`, `p1 - h*m1/3`).
fn eval_curve_with_tangents(points: &[SpeedControlPoint], tangents: &[f64], u: f64) -> f64 {
    let n = points.len();
    if n == 0 || !u.is_finite() {
        return 1.0;
    }
    let u0 = if points[0].u.is_finite() {
        points[0].u
    } else {
        0.0
    };
    let u_last = if points[n - 1].u.is_finite() {
        points[n - 1].u
    } else {
        1.0
    };
    if u <= u0 {
        return sanitize_speed(points[0].speed);
    }
    if u >= u_last {
        return sanitize_speed(points[n - 1].speed);
    }

    // Find segment containing u.
    let mut seg = 0;
    for i in 0..n - 1 {
        if u >= points[i].u && u <= points[i + 1].u {
            seg = i;
            break;
        }
    }

    let p0 = points[seg];
    let p1 = points[seg + 1];
    let s0 = sanitize_speed(p0.speed);
    let s1 = sanitize_speed(p1.speed);
    let h = (p1.u - p0.u).max(1e-9);
    let t = if h.is_finite() {
        ((u - p0.u) / h).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let t2 = t * t;
    let t3 = t2 * t;

    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;

    let m0 = if tangents[seg].is_finite() {
        tangents[seg]
    } else {
        0.0
    };
    let m1 = if tangents[seg + 1].is_finite() {
        tangents[seg + 1]
    } else {
        0.0
    };

    let val = h00 * s0 + h10 * h * m0 + h01 * s1 + h11 * h * m1;
    sanitize_speed(val)
}

/// Exact 16-point Gauss-Legendre quadrature of `∫_0^{u_end} 1 / v(u) du` piecewise across segments.
fn integrate_with_tangents(points: &[SpeedControlPoint], tangents: &[f64], u_end: f64) -> f64 {
    let mut sum = 0.0_f64;
    for i in 0..points.len() - 1 {
        let a = points[i].u;
        if !a.is_finite() || a >= u_end {
            if a >= u_end {
                break;
            }
            continue;
        }
        let b_raw = points[i + 1].u;
        if !b_raw.is_finite() {
            continue;
        }
        let b = b_raw.min(u_end);
        if b <= a {
            continue;
        }
        let half = 0.5 * (b - a);
        let mid = 0.5 * (a + b);

        let mut seg_sum = 0.0_f64;
        for (&node, &weight) in GL16_NODES.iter().zip(GL16_WEIGHTS.iter()) {
            let u = mid + half * node;
            let v = sanitize_speed(eval_curve_with_tangents(points, tangents, u));
            seg_sum += weight / v;
        }
        let contrib = half * seg_sum;
        if contrib.is_finite() && contrib > 0.0 {
            sum += contrib;
        }
    }
    if sum.is_finite() && sum >= 0.0 {
        sum
    } else {
        u_end.clamp(0.0, 1.0)
    }
}
