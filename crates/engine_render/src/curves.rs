//! Fritsch-Carlson Monotone Cubic Hermite Spline for RGB tone curves and
//! real-time 256-bin RGB + Rec.709 luminance histogram computation.

use crate::error::RenderError;
use crate::half::pack_rgba16f;
use crate::params::{CurvePoint, Histogram256, RgbCurves, RgbaImageF32};

/// Minimum number of control points on a tone curve.
pub const MIN_CURVE_POINTS: usize = 2;
/// Maximum number of control points on a tone curve.
pub const MAX_CURVE_POINTS: usize = 16;
/// Number of samples baked into the 1D GPU curves LUT.
pub const CURVE_LUT_SIZE: usize = 256;

/// Monotone cubic Hermite interpolant using the Fritsch-Carlson algorithm.
///
/// Guarantees strict monotonicity on every monotonic segment with zero overshoot or ringing.
#[derive(Debug, Clone, PartialEq)]
pub struct MonotoneSpline {
    xs: Vec<f32>,
    ys: Vec<f32>,
    tangents: Vec<f32>,
}

impl MonotoneSpline {
    /// Build a Fritsch-Carlson monotone spline from `2..=16` control points in `[0, 1] x [0, 1]`.
    ///
    /// Points are sorted by `x`, clamped to `[0, 1]`, and strictly separated horizontally.
    pub fn from_points(points: &[CurvePoint]) -> Result<Self, RenderError> {
        if points.len() < MIN_CURVE_POINTS || points.len() > MAX_CURVE_POINTS {
            return Err(RenderError::InvalidCurve(format!(
                "expected {MIN_CURVE_POINTS}..={MAX_CURVE_POINTS} points, got {}",
                points.len()
            )));
        }

        for p in points {
            if !p.x.is_finite() || !p.y.is_finite() {
                return Err(RenderError::InvalidCurve(
                    "curve point contains non-finite coordinate".to_string(),
                ));
            }
        }

        let mut sorted: Vec<CurvePoint> = points
            .iter()
            .map(|p| CurvePoint {
                x: p.x.clamp(0.0, 1.0),
                y: p.y.clamp(0.0, 1.0),
            })
            .collect();

        sorted.sort_by(|a, b| a.x.total_cmp(&b.x));

        // Deduplicate near-identical x values (keep the latest value on collision).
        let mut xs: Vec<f32> = Vec::with_capacity(sorted.len());
        let mut ys: Vec<f32> = Vec::with_capacity(sorted.len());
        for p in sorted {
            if let Some(&last_x) = xs.last() {
                if (p.x - last_x).abs() < 1e-5 {
                    if let Some(last_y) = ys.last_mut() {
                        *last_y = p.y;
                    }
                    continue;
                }
            }
            xs.push(p.x);
            ys.push(p.y);
        }

        if xs.len() < 2 {
            return Err(RenderError::InvalidCurve(
                "at least 2 distinct x coordinates are required".to_string(),
            ));
        }

        let n = xs.len();
        let mut h = Vec::with_capacity(n - 1);
        let mut delta = Vec::with_capacity(n - 1);
        for i in 0..(n - 1) {
            let dx = xs[i + 1] - xs[i];
            let dy = ys[i + 1] - ys[i];
            h.push(dx);
            delta.push(dy / dx);
        }

        // Initial tangents: finite differences at endpoints, weighted harmonic/average inside.
        let mut m = vec![0.0f32; n];
        m[0] = delta[0];
        m[n - 1] = delta[n - 2];

        for i in 1..(n - 1) {
            let d0 = delta[i - 1];
            let d1 = delta[i];
            if d0 == 0.0 || d1 == 0.0 || d0.signum() != d1.signum() {
                m[i] = 0.0;
            } else {
                // Fritsch-Butland weighted harmonic mean preserves monotonicity cleanly.
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                m[i] = (w1 + w2) / (w1 / d0 + w2 / d1);
            }
        }

        // Fritsch-Carlson overshoot clamping pass: alpha^2 + beta^2 <= 9.
        for i in 0..(n - 1) {
            let d = delta[i];
            if d.abs() < 1e-12 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
                continue;
            }
            let alpha = m[i] / d;
            let beta = m[i + 1] / d;
            let norm_sq = alpha * alpha + beta * beta;
            if norm_sq > 9.0 {
                let tau = 3.0 / norm_sq.sqrt();
                m[i] = tau * alpha * d;
                m[i + 1] = tau * beta * d;
            }
        }

        Ok(Self {
            xs,
            ys,
            tangents: m,
        })
    }

    /// Evaluate the spline at `x`, clamping outside `[xs.first(), xs.last()]` and clamping output to `[0, 1]`.
    #[inline]
    pub fn evaluate(&self, x: f32) -> f32 {
        let x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else if x.is_sign_positive() && x.is_infinite() {
            1.0
        } else {
            0.0
        };
        let n = self.xs.len();
        if n == 0 {
            return x;
        }
        if x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }

        // Binary search for interval [xs[i], xs[i + 1]].
        let mut lo = 0usize;
        let mut hi = n - 1;
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if self.xs[mid] <= x {
                lo = mid;
            } else {
                hi = mid;
            }
        }

        let dx = self.xs[hi] - self.xs[lo];
        let t = (x - self.xs[lo]) / dx;
        let t2 = t * t;
        let t3 = t2 * t;

        // Cubic Hermite basis functions.
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;

        let val = h00 * self.ys[lo]
            + h10 * dx * self.tangents[lo]
            + h01 * self.ys[hi]
            + h11 * dx * self.tangents[hi];

        val.clamp(0.0, 1.0)
    }

    /// Returns true if the curve matches the identity line `y = x` within `1e-4`.
    pub fn is_identity(&self) -> bool {
        if self.xs.len() == 2
            && self.xs[0].abs() < 1e-5
            && (self.xs[1] - 1.0).abs() < 1e-5
            && self.ys[0].abs() < 1e-5
            && (self.ys[1] - 1.0).abs() < 1e-5
        {
            return true;
        }
        for i in 0..=16 {
            let x = i as f32 / 16.0;
            if (self.evaluate(x) - x).abs() > 1e-4 {
                return false;
            }
        }
        true
    }
}

/// Baked 1D RGB curves LUT containing all 4 channels: `[Master, Red, Green, Blue]`.
#[derive(Debug, Clone)]
pub struct RgbCurvesLut {
    /// Raw float entries: `[master, red, green, blue]`.
    pub entries: [[f32; 4]; CURVE_LUT_SIZE],
    /// True if all 4 channels match identity `y = x`.
    pub is_identity: bool,
}

impl Default for RgbCurvesLut {
    fn default() -> Self {
        let mut entries = [[0.0f32; 4]; CURVE_LUT_SIZE];
        for (i, slot) in entries.iter_mut().enumerate() {
            let x = i as f32 / (CURVE_LUT_SIZE - 1) as f32;
            *slot = [x, x, x, x];
        }
        Self {
            entries,
            is_identity: true,
        }
    }
}

impl RgbCurvesLut {
    /// Bake an `RgbCurves` definition into a 256-entry 4-channel LUT.
    pub fn bake(curves: &RgbCurves) -> Result<Self, RenderError> {
        let master = MonotoneSpline::from_points(&curves.master)?;
        let red = MonotoneSpline::from_points(&curves.red)?;
        let green = MonotoneSpline::from_points(&curves.green)?;
        let blue = MonotoneSpline::from_points(&curves.blue)?;

        let is_identity = master.is_identity()
            && red.is_identity()
            && green.is_identity()
            && blue.is_identity();

        let mut entries = [[0.0f32; 4]; CURVE_LUT_SIZE];
        for (i, slot) in entries.iter_mut().enumerate() {
            let x = i as f32 / (CURVE_LUT_SIZE - 1) as f32;
            *slot = [
                master.evaluate(x),
                red.evaluate(x),
                green.evaluate(x),
                blue.evaluate(x),
            ];
        }
        Ok(Self {
            entries,
            is_identity,
        })
    }

    /// Bake curves into a 256-entry LUT, falling back to identity if points momentarily
    /// collapse or become invalid during interactive UI drags.
    pub fn bake_or_identity(curves: &RgbCurves) -> Self {
        Self::bake(curves).unwrap_or_default()
    }

    /// Pack into RGBA16F bytes (`256 * 8 = 2048` bytes) for uploading as a `256x1` `Rgba16Float` texture.
    pub fn to_rgba16f_bytes(&self) -> Vec<u8> {
        pack_rgba16f(&self.entries)
    }

    /// Linearly sample one channel (`0=master, 1=red, 2=green, 3=blue`) at `x` in `[0, 1]`.
    #[inline]
    pub fn sample_channel(&self, channel: usize, x: f32) -> f32 {
        if channel >= 4 {
            return if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
        }
        let clamped_x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else if x.is_sign_positive() && x.is_infinite() {
            1.0
        } else {
            0.0
        };
        let pos = clamped_x * (CURVE_LUT_SIZE - 1) as f32;
        let i0 = (pos.floor() as usize).min(CURVE_LUT_SIZE - 1);
        let i1 = (i0 + 1).min(CURVE_LUT_SIZE - 1);
        let t = pos - i0 as f32;
        self.entries[i0][channel] * (1.0 - t) + self.entries[i1][channel] * t
    }

    /// Apply Master followed by individual R/G/B curves to an sRGB-encoded triplet `[r, g, b]`.
    #[inline]
    pub fn apply_srgb(&self, rgb: [f32; 3]) -> [f32; 3] {
        if self.is_identity {
            return rgb;
        }
        let mr = self.sample_channel(0, rgb[0]);
        let mg = self.sample_channel(0, rgb[1]);
        let mb = self.sample_channel(0, rgb[2]);
        [
            self.sample_channel(1, mr),
            self.sample_channel(2, mg),
            self.sample_channel(3, mb),
        ]
    }
}

/// Compute a 256-bin RGB + Rec.709 Luma histogram from an 8-bit sRGB RGBA image buffer.
///
/// `stride` allows downsampling (e.g., `stride = 2` reads every 2nd pixel) for real-time UI updates.
pub fn compute_histogram_rgba8(rgba: &[u8], stride: usize) -> Histogram256 {
    let mut hist = Histogram256::default();
    let step = stride.max(1) * 4;
    let mut idx = 0usize;
    while idx + 3 < rgba.len() {
        let r = rgba[idx];
        let g = rgba[idx + 1];
        let b = rgba[idx + 2];
        let luma = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32)
            .round()
            .clamp(0.0, 255.0) as u8;
        hist.r[r as usize] += 1;
        hist.g[g as usize] += 1;
        hist.b[b as usize] += 1;
        hist.luma[luma as usize] += 1;
        idx += step;
    }
    hist
}

/// Compute a 256-bin RGB + Rec.709 Luma histogram from a linear `RgbaImageF32` (converted to sRGB bins).
pub fn compute_histogram_linear(img: &RgbaImageF32, stride: usize) -> Histogram256 {
    let mut hist = Histogram256::default();
    let step = stride.max(1);
    let mut idx = 0usize;
    while idx < img.pixels.len() {
        let px = img.pixels[idx];
        let sr = (crate::hsl::linear_to_srgb(px[0].clamp(0.0, 1.0)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as usize;
        let sg = (crate::hsl::linear_to_srgb(px[1].clamp(0.0, 1.0)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as usize;
        let sb = (crate::hsl::linear_to_srgb(px[2].clamp(0.0, 1.0)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as usize;
        let luma = (0.2126 * sr as f32 + 0.7152 * sg as f32 + 0.0722 * sb as f32)
            .round()
            .clamp(0.0, 255.0) as usize;
        hist.r[sr] += 1;
        hist.g[sg] += 1;
        hist.b[sb] += 1;
        hist.luma[luma] += 1;
        idx += step;
    }
    hist
}

#[cfg(test)]
mod edge_case_tests {
    use super::*;

    #[test]
    fn spline_and_lut_handle_nan_and_out_of_bounds_channel() {
        let spline = MonotoneSpline::from_points(&[
            CurvePoint::new(0.0, 0.0),
            CurvePoint::new(0.5, 0.4),
            CurvePoint::new(0.5, 0.6),
            CurvePoint::new(1.0, 1.0),
        ])
        .expect("duplicate x should deduplicate cleanly");

        let v_nan = spline.evaluate(f32::NAN);
        assert!(v_nan.is_finite());
        assert_eq!(v_nan, 0.0);
        assert_eq!(spline.evaluate(f32::INFINITY), 1.0);
        assert_eq!(spline.evaluate(f32::NEG_INFINITY), 0.0);

        let lut = RgbCurvesLut::default();
        assert!(lut.sample_channel(0, f32::NAN).is_finite());
        assert_eq!(lut.sample_channel(99, 0.5), 0.5);
        assert_eq!(lut.sample_channel(99, f32::NAN), 0.0);
    }
}
