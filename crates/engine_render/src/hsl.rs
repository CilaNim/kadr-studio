//! Linear/sRGB transfer math, Bradford white balance, 8-channel selective HSL with
//! circular `smoothstep` feathering, vibrance with skin-tone protection, and primary grading.

use crate::curves::RgbCurvesLut;
use crate::lut3d::Lut3D;
use crate::params::{AdjustParams, ColorGradeParams, HslConfig};

/// Canonical hue centers in degrees for the 8 selective HSL channels:
/// Red(0°), Orange(30°), Yellow(60°), Green(120°), Aqua(180°), Blue(240°), Purple(275°), Magenta(320°).
pub const HSL_CENTERS_DEG: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 275.0, 320.0];

/// Exact IEC 61966-2-1 sRGB -> linear transfer.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact IEC 61966-2-1 linear -> sRGB transfer.
#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Rec.709 relative luminance from linear RGB.
#[inline]
pub fn rec709_luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// GLSL/WGSL `smoothstep(edge0, edge1, x)`.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-8 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Shortest signed angular distance between two hues in degrees `[-180, 180]`.
#[inline]
pub fn hue_distance_deg(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

/// Convert RGB (`[0, 1]`) to HSL where H is in `[0, 360)`, S and L are in `[0, 1]`.
#[inline]
pub fn rgb_to_hsl(rgb: [f32; 3]) -> [f32; 3] {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let l = 0.5 * (max_c + min_c);
    let d = max_c - min_c;
    if d < 1e-6 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 {
        d / (2.0 - max_c - min_c).max(1e-6)
    } else {
        d / (max_c + min_c).max(1e-6)
    };
    let h = if (max_c - r).abs() < 1e-6 {
        let seg = (g - b) / d;
        (if g < b { seg + 6.0 } else { seg }) * 60.0
    } else if (max_c - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    [h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0)]
}

/// Convert HSL (`H in [0, 360), S/L in [0, 1]`) back to RGB (`[0, 1]`).
#[inline]
pub fn hsl_to_rgb(hsl: [f32; 3]) -> [f32; 3] {
    let h = hsl[0].rem_euclid(360.0) / 360.0;
    let s = hsl[1].clamp(0.0, 1.0);
    let l = hsl[2].clamp(0.0, 1.0);
    if s < 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    [
        hue_to_rgb(p, q, h + 1.0 / 3.0),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0 / 3.0),
    ]
}

#[inline]
fn hue_to_rgb(p: f32, q: f32, t_raw: f32) -> f32 {
    let mut t = t_raw;
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

/// Compute the 8 overlapping `smoothstep` channel weights for a given hue in degrees.
///
/// Weights seamlessly wrap across `0°/360°` so skies and skin tones show zero banding.
#[inline]
pub fn hsl_sector_weights(hue_deg: f32) -> [f32; 8] {
    let mut w = [0.0f32; 8];
    for i in 0..8 {
        let prev = HSL_CENTERS_DEG[(i + 7) % 8];
        let curr = HSL_CENTERS_DEG[i];
        let next = HSL_CENTERS_DEG[(i + 1) % 8];
        let span_left = hue_distance_deg(curr, prev).abs().max(25.0);
        let span_right = hue_distance_deg(next, curr).abs().max(25.0);
        let d = hue_distance_deg(hue_deg, curr);
        w[i] = if d <= 0.0 {
            1.0 - smoothstep(0.0, span_left, -d)
        } else {
            1.0 - smoothstep(0.0, span_right, d)
        };
    }
    w
}

/// Apply 8-channel selective HSL grading in sRGB perceptual space with smooth feathering.
#[inline]
pub fn apply_hsl_8ch(srgb: [f32; 3], hsl_cfg: &HslConfig) -> [f32; 3] {
    if hsl_cfg.is_identity() {
        return srgb;
    }
    let [h, s, l] = rgb_to_hsl(srgb);
    // Avoid amplifying neutral greys.
    let sat_mask = smoothstep(0.0, 0.12, s);
    let weights = hsl_sector_weights(h);

    let mut dh = 0.0f32;
    let mut ds = 0.0f32;
    let mut dl = 0.0f32;
    for i in 0..8 {
        let ch = hsl_cfg.channels[i];
        dh += weights[i] * ch.hue * 30.0;
        ds += weights[i] * ch.saturation;
        dl += weights[i] * ch.luminance;
    }

    let h_out = (h + dh * sat_mask).rem_euclid(360.0);
    let s_out = (s * (1.0 + ds * sat_mask)).clamp(0.0, 1.0);
    let l_delta = dl * sat_mask * 0.35;
    let l_out = if l_delta >= 0.0 {
        l + (1.0 - l) * l_delta
    } else {
        l * (1.0 + l_delta)
    }
    .clamp(0.0, 1.0);

    hsl_to_rgb([h_out, s_out, l_out])
}

/// Apply Bradford chromatic adaptation temperature (`-1..1`) and tint (`-1..1`) in linear RGB.
#[inline]
pub fn apply_bradford_white_balance(rgb: [f32; 3], temperature: f32, tint: f32) -> [f32; 3] {
    if temperature.abs() < 1e-6 && tint.abs() < 1e-6 {
        return rgb;
    }
    // Linear sRGB (D65) -> LMS (Bradford cone response matrix).
    let l = 0.3139902 * rgb[0] + 0.6395129 * rgb[1] + 0.0464976 * rgb[2];
    let m = 0.1553724 * rgb[0] + 0.7578945 * rgb[1] + 0.0867014 * rgb[2];
    let s = 0.0177524 * rgb[0] + 0.1094421 * rgb[1] + 0.8725692 * rgb[2];

    let l_gain = 1.0 + temperature * 0.24 + tint * 0.08;
    let m_gain = 1.0 - tint * 0.16;
    let s_gain = 1.0 - temperature * 0.32 + tint * 0.08;

    let l2 = l * l_gain.max(0.2);
    let m2 = m * m_gain.max(0.2);
    let s2 = s * s_gain.max(0.2);

    // LMS -> Linear sRGB (inverse Bradford).
    [
        (5.4722121 * l2 - 4.641_96 * m2 + 0.1696371 * s2).max(0.0),
        (-1.1252419 * l2 + 2.293_171 * m2 - 0.1678952 * s2).max(0.0),
        (0.0298016 * l2 - 0.1931807 * m2 + 1.1636479 * s2).max(0.0),
    ]
}

/// Deterministic skin-tone protection factor in `[0, 1]` (`1.0` = strong skin hue around 20°–35°).
#[inline]
pub fn skin_tone_mask(srgb: [f32; 3]) -> f32 {
    let [h, s, l] = rgb_to_hsl(srgb);
    let dist = hue_distance_deg(h, 25.0).abs();
    let hue_w = 1.0 - smoothstep(12.0, 42.0, dist);
    let sat_w = smoothstep(0.10, 0.28, s) * (1.0 - smoothstep(0.68, 0.90, s));
    let luma_w = smoothstep(0.12, 0.28, l) * (1.0 - smoothstep(0.82, 0.96, l));
    (hue_w * sat_w * luma_w).clamp(0.0, 1.0)
}

/// Deterministic pseudo-random grain value in `[-1.0, 1.0]` seeded by pixel coord and frame index.
#[inline]
pub fn frame_grain_noise(x: u32, y: u32, frame_index: u32) -> f32 {
    let mut n = x
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(y.wrapping_mul(0x85eb_ca6b))
        .wrapping_add(frame_index.wrapping_mul(0xc2b2_ae35));
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846c_a68b);
    n ^= n >> 16;
    (n as f32 / u32::MAX as f32) * 2.0 - 1.0
}

/// Apply the 13 primary adjustments + Curves + 8-channel HSL + 3D LUT to one linear pixel.
#[allow(clippy::too_many_arguments)]
pub fn grade_pixel_linear(
    mut rgb: [f32; 3],
    uv: [f32; 2],
    px_x: u32,
    px_y: u32,
    aspect_ratio: f32,
    params: &ColorGradeParams,
    curves_lut: &RgbCurvesLut,
    lut3d: Option<&Lut3D>,
) -> [f32; 3] {
    if params.bypass {
        return rgb;
    }

    let a: &AdjustParams = &params.adjust;

    // 1. Bradford white balance (linear).
    rgb = apply_bradford_white_balance(rgb, a.temperature, a.tint);

    // 2. Exposure in EV stops (linear).
    if a.exposure.abs() > 1e-6 {
        let gain = 2.0f32.powf(a.exposure.clamp(-3.0, 3.0));
        rgb = [rgb[0] * gain, rgb[1] * gain, rgb[2] * gain];
    }

    // 3. S-curve contrast around 0.18 middle grey (linear).
    if a.contrast.abs() > 1e-6 {
        let k = (1.0 + a.contrast.clamp(-0.99, 1.0) * 1.1).max(0.15);
        for c in &mut rgb {
            let v = (*c).max(0.0);
            *c = (0.18 * (v / 0.18).max(1e-6).powf(k)).clamp(0.0, 4.0);
        }
    }

    // 4. Highlights & Shadows luma-masked recovery (Rec.709 linear luma).
    if a.highlights.abs() > 1e-6 || a.shadows.abs() > 1e-6 {
        let l = rec709_luma(rgb);
        let shadow_mask = 1.0 - smoothstep(0.0, 0.55, l);
        let high_mask = smoothstep(0.45, 1.0, l);
        let factor = (1.0 + a.shadows * 0.55 * shadow_mask + a.highlights * 0.55 * high_mask)
            .max(0.1);
        rgb = [rgb[0] * factor, rgb[1] * factor, rgb[2] * factor];
    }

    // 5. Midtone gamma brightness.
    if a.brightness.abs() > 1e-6 {
        let gamma = 2.0f32.powf(-a.brightness.clamp(-1.0, 1.0) * 0.75);
        for c in &mut rgb {
            *c = (*c).max(0.0).powf(gamma);
        }
    }

    // 6. Saturation & skin-tone-protected Vibrance.
    let srgb_for_skin = [
        linear_to_srgb(rgb[0]),
        linear_to_srgb(rgb[1]),
        linear_to_srgb(rgb[2]),
    ];
    let l = rec709_luma(rgb);
    if a.saturation.abs() > 1e-6 {
        let sat_mult = (1.0 + a.saturation).max(0.0);
        for c in &mut rgb {
            *c = (l + (*c - l) * sat_mult).max(0.0);
        }
    }
    if a.vibrance.abs() > 1e-6 {
        let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
        let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
        let chroma = (max_c - min_c).clamp(0.0, 1.0);
        let skin = skin_tone_mask(srgb_for_skin);
        let protect = 1.0 - skin * 0.75;
        let vib_amount = a.vibrance * (1.0 - chroma) * protect;
        let l2 = rec709_luma(rgb);
        for c in &mut rgb {
            *c = (l2 + (*c - l2) * (1.0 + vib_amount)).max(0.0);
        }
    }

    // 7. Convert to sRGB for perceptual Curves, 8-ch HSL, and 3D `.cube` LUT.
    let mut srgb = [
        linear_to_srgb(rgb[0]),
        linear_to_srgb(rgb[1]),
        linear_to_srgb(rgb[2]),
    ];

    srgb = curves_lut.apply_srgb(srgb);
    srgb = apply_hsl_8ch(srgb, &params.hsl);

    if params.lut_enabled && params.lut_intensity > 1e-6 {
        if let Some(lut) = lut3d {
            let mapped = lut.sample_trilinear(srgb);
            let t = params.lut_intensity.clamp(0.0, 1.0);
            for c in 0..3 {
                srgb[c] = srgb[c] * (1.0 - t) + mapped[c] * t;
            }
        }
    }

    // 8. Fade (film black lift in sRGB).
    if a.fade > 1e-6 {
        let lift = a.fade.clamp(0.0, 1.0) * 0.22;
        for c in &mut srgb {
            *c = lift + *c * (1.0 - lift * 0.75);
        }
    }

    // Back to linear for vignette & grain.
    let mut out = [
        srgb_to_linear(srgb[0]),
        srgb_to_linear(srgb[1]),
        srgb_to_linear(srgb[2]),
    ];

    // 9. Aspect-ratio-aware elliptical vignette.
    if a.vignette.abs() > 1e-6 {
        let aspect = if aspect_ratio.is_finite() {
            aspect_ratio.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let dx = (uv[0] - 0.5) * aspect;
        let dy = uv[1] - 0.5;
        let norm = (0.5 * (aspect * aspect + 1.0).sqrt()).max(1e-4);
        let dist = (dx * dx + dy * dy).sqrt() / norm;
        let vig = smoothstep(0.35, 1.05, dist);
        let gain = (1.0 - a.vignette * 0.85 * vig).clamp(0.0, 2.0);
        out = [out[0] * gain, out[1] * gain, out[2] * gain];
    }

    // 10. Deterministic midtone-blended frame-seeded film grain.
    if a.grain > 1e-6 {
        let mid_w = (1.0 - (2.0 * rec709_luma(out) - 1.0).abs()).clamp(0.15, 1.0);
        let noise = frame_grain_noise(px_x, px_y, params.frame_index) * a.grain * 0.06 * mid_w;
        for c in &mut out {
            *c += noise;
        }
    }

    [
        out[0].clamp(0.0, 1.0),
        out[1].clamp(0.0, 1.0),
        out[2].clamp(0.0, 1.0),
    ]
}
