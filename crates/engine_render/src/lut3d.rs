//! Adobe `.cube` 3D LUT parser, trilinear evaluator, GPU packer, and built-in
//! procedural filter preset library.

use serde::{Deserialize, Serialize};

use crate::error::RenderError;
use crate::half::pack_rgba16f;

/// Supported cubic 3D LUT grid dimensions.
pub const SUPPORTED_LUT_SIZES: [usize; 3] = [17, 33, 65];

/// Category of built-in procedural filter presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LutCategory {
    Cinematic,
    Vintage,
    TealAndOrange,
    BwFilm,
    WarmPortrait,
    Moody,
}

/// Metadata for a built-in LUT preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LutPresetInfo {
    pub id: String,
    pub title: String,
    pub category: LutCategory,
}

/// Parsed 3D Look-Up Table stored in standard `.cube` ordering (R fastest, then G, then B).
#[derive(Debug, Clone, PartialEq)]
pub struct Lut3D {
    pub title: String,
    /// Edge length (`17`, `33`, or `65`).
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    /// Length is strictly `size * size * size`.
    pub data: Vec<[f32; 3]>,
}

impl Lut3D {
    /// Generate an identity 3D LUT of the requested supported size.
    pub fn identity(size: usize) -> Result<Self, RenderError> {
        if !SUPPORTED_LUT_SIZES.contains(&size) {
            return Err(RenderError::InvalidLut(format!(
                "unsupported LUT_3D_SIZE {size}; expected 17, 33, or 65"
            )));
        }
        let max_idx = (size - 1) as f32;
        let mut data = Vec::with_capacity(size * size * size);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    data.push([r as f32 / max_idx, g as f32 / max_idx, b as f32 / max_idx]);
                }
            }
        }
        Ok(Self {
            title: format!("Identity {size}"),
            size,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        })
    }

    /// Parse an Adobe `.cube` 3D LUT string with strict validation.
    pub fn parse_cube(source: &str) -> Result<Self, RenderError> {
        let mut title = String::from("Untitled LUT");
        let mut size: Option<usize> = None;
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];
        let mut data: Vec<[f32; 3]> = Vec::new();

        for (line_idx, raw_line) in source.lines().enumerate() {
            let line_no = line_idx + 1;
            // Strip inline comments starting with `#` and trim whitespace (handles CRLF too).
            let stripped = raw_line
                .split('#')
                .next()
                .unwrap_or("")
                .trim();
            if stripped.is_empty() {
                continue;
            }

            if let Some(rest) = strip_keyword(stripped, "TITLE") {
                let unquoted = rest.trim().trim_matches('"');
                title = unquoted.to_string();
                continue;
            }

            if let Some(rest) = strip_keyword(stripped, "LUT_3D_SIZE") {
                let parsed: usize = rest.trim().parse().map_err(|_| {
                    RenderError::InvalidLut(format!("line {line_no}: invalid LUT_3D_SIZE `{rest}`"))
                })?;
                if !SUPPORTED_LUT_SIZES.contains(&parsed) {
                    return Err(RenderError::InvalidLut(format!(
                        "line {line_no}: unsupported LUT_3D_SIZE {parsed}; expected 17, 33, or 65"
                    )));
                }
                if size.is_some() {
                    return Err(RenderError::InvalidLut(format!(
                        "line {line_no}: duplicate LUT_3D_SIZE directive"
                    )));
                }
                size = Some(parsed);
                data.reserve(parsed * parsed * parsed);
                continue;
            }

            if let Some(rest) = strip_keyword(stripped, "DOMAIN_MIN") {
                domain_min = parse_vec3(rest, line_no, "DOMAIN_MIN")?;
                continue;
            }

            if let Some(rest) = strip_keyword(stripped, "DOMAIN_MAX") {
                domain_max = parse_vec3(rest, line_no, "DOMAIN_MAX")?;
                continue;
            }

            if strip_keyword(stripped, "LUT_1D_SIZE").is_some()
                || strip_keyword(stripped, "LUT_1D_INPUT_RANGE").is_some()
            {
                return Err(RenderError::InvalidLut(format!(
                    "line {line_no}: 1D LUTs are not supported; provide a 3D .cube LUT"
                )));
            }

            // Data triplet line: R G B
            let mut parts = stripped.split_whitespace();
            let r_s = parts.next();
            let g_s = parts.next();
            let b_s = parts.next();
            if parts.next().is_some() {
                return Err(RenderError::InvalidLut(format!(
                    "line {line_no}: expected 3 floats per entry, got `{stripped}`"
                )));
            }
            let (Some(r_s), Some(g_s), Some(b_s)) = (r_s, g_s, b_s) else {
                return Err(RenderError::InvalidLut(format!(
                    "line {line_no}: expected 3 floats per entry, got `{stripped}`"
                )));
            };
            let r = parse_finite_f32(r_s, line_no)?;
            let g = parse_finite_f32(g_s, line_no)?;
            let b = parse_finite_f32(b_s, line_no)?;
            data.push([r, g, b]);
        }

        let size = size.ok_or_else(|| {
            RenderError::InvalidLut("missing required LUT_3D_SIZE directive".to_string())
        })?;

        for c in 0..3 {
            if domain_max[c] <= domain_min[c] {
                return Err(RenderError::InvalidLut(format!(
                    "invalid domain on axis {c}: min={} must be < max={}",
                    domain_min[c], domain_max[c]
                )));
            }
        }

        let expected = size * size * size;
        if data.len() != expected {
            return Err(RenderError::InvalidLut(format!(
                "expected {expected} RGB entries for size {size}^3, got {}",
                data.len()
            )));
        }

        Ok(Self {
            title,
            size,
            domain_min,
            domain_max,
            data,
        })
    }

    /// Evaluate the 3D LUT using trilinear interpolation.
    #[inline]
    pub fn sample_trilinear(&self, rgb: [f32; 3]) -> [f32; 3] {
        if self.size == 0 || self.data.is_empty() {
            return [0.0, 0.0, 0.0];
        }
        let max_idx = (self.size - 1) as f32;
        let mut coords = [0.0f32; 3];
        for c in 0..3 {
            let v = if rgb[c].is_finite() { rgb[c] } else { 0.0 };
            let span = (self.domain_max[c] - self.domain_min[c]).max(1e-6);
            let norm = ((v - self.domain_min[c]) / span).clamp(0.0, 1.0);
            coords[c] = norm * max_idx;
        }

        let r0 = (coords[0].floor() as usize).min(self.size - 1);
        let g0 = (coords[1].floor() as usize).min(self.size - 1);
        let b0 = (coords[2].floor() as usize).min(self.size - 1);
        let r1 = (r0 + 1).min(self.size - 1);
        let g1 = (g0 + 1).min(self.size - 1);
        let b1 = (b0 + 1).min(self.size - 1);

        let fr = coords[0] - r0 as f32;
        let fg = coords[1] - g0 as f32;
        let fb = coords[2] - b0 as f32;

        let c000 = self.at(r0, g0, b0);
        let c100 = self.at(r1, g0, b0);
        let c010 = self.at(r0, g1, b0);
        let c110 = self.at(r1, g1, b0);
        let c001 = self.at(r0, g0, b1);
        let c101 = self.at(r1, g0, b1);
        let c011 = self.at(r0, g1, b1);
        let c111 = self.at(r1, g1, b1);

        let mut out = [0.0f32; 3];
        for ch in 0..3 {
            let c00 = c000[ch] * (1.0 - fr) + c100[ch] * fr;
            let c10 = c010[ch] * (1.0 - fr) + c110[ch] * fr;
            let c01 = c001[ch] * (1.0 - fr) + c101[ch] * fr;
            let c11 = c011[ch] * (1.0 - fr) + c111[ch] * fr;
            let c0 = c00 * (1.0 - fg) + c10 * fg;
            let c1 = c01 * (1.0 - fg) + c11 * fg;
            out[ch] = c0 * (1.0 - fb) + c1 * fb;
        }
        out
    }

    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        let idx = b
            .saturating_mul(self.size)
            .saturating_add(g)
            .saturating_mul(self.size)
            .saturating_add(r);
        self.data.get(idx).copied().unwrap_or([0.0, 0.0, 0.0])
    }

    /// Pack into RGBA32F bytes (`size^3 * 16` bytes) for GPU upload.
    pub fn to_rgba32f_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.data.len() * 16);
        for &[r, g, b] in &self.data {
            bytes.extend_from_slice(&r.to_le_bytes());
            bytes.extend_from_slice(&g.to_le_bytes());
            bytes.extend_from_slice(&b.to_le_bytes());
            bytes.extend_from_slice(&1.0f32.to_le_bytes());
        }
        bytes
    }

    /// Pack into RGBA16F bytes (`size^3 * 8` bytes) for universally filterable `Rgba16Float` 3D textures.
    pub fn to_rgba16f_bytes(&self) -> Vec<u8> {
        let rgba: Vec<[f32; 4]> = self.data.iter().map(|&[r, g, b]| [r, g, b, 1.0]).collect();
        pack_rgba16f(&rgba)
    }

    /// Generate a procedural 17³ LUT from a color transform closure.
    pub fn generate_17<F>(title: impl Into<String>, mut f: F) -> Self
    where
        F: FnMut([f32; 3]) -> [f32; 3],
    {
        let size = 17usize;
        let max_idx = (size - 1) as f32;
        let mut data = Vec::with_capacity(size * size * size);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let mapped = f([r as f32 / max_idx, g as f32 / max_idx, b as f32 / max_idx]);
                    data.push([
                        mapped[0].clamp(0.0, 1.0),
                        mapped[1].clamp(0.0, 1.0),
                        mapped[2].clamp(0.0, 1.0),
                    ]);
                }
            }
        }
        Self {
            title: title.into(),
            size,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        }
    }
}

/// List all built-in procedural filter presets.
pub fn builtin_lut_presets() -> Vec<LutPresetInfo> {
    vec![
        LutPresetInfo {
            id: "cinematic_kodak".into(),
            title: "Kodak 2383".into(),
            category: LutCategory::Cinematic,
        },
        LutPresetInfo {
            id: "cinematic_noir".into(),
            title: "Cinema Noir".into(),
            category: LutCategory::Cinematic,
        },
        LutPresetInfo {
            id: "vintage_fade".into(),
            title: "Faded 70s".into(),
            category: LutCategory::Vintage,
        },
        LutPresetInfo {
            id: "vintage_polaroid".into(),
            title: "Instant Warm".into(),
            category: LutCategory::Vintage,
        },
        LutPresetInfo {
            id: "teal_orange_blockbuster".into(),
            title: "Teal & Orange".into(),
            category: LutCategory::TealAndOrange,
        },
        LutPresetInfo {
            id: "teal_orange_sunset".into(),
            title: "Cyber Sunset".into(),
            category: LutCategory::TealAndOrange,
        },
        LutPresetInfo {
            id: "bw_ilford".into(),
            title: "Silver HP5".into(),
            category: LutCategory::BwFilm,
        },
        LutPresetInfo {
            id: "bw_high_contrast".into(),
            title: "Mono Contrast".into(),
            category: LutCategory::BwFilm,
        },
        LutPresetInfo {
            id: "warm_portrait_golden".into(),
            title: "Golden Hour".into(),
            category: LutCategory::WarmPortrait,
        },
        LutPresetInfo {
            id: "warm_portrait_soft".into(),
            title: "Soft Peach".into(),
            category: LutCategory::WarmPortrait,
        },
        LutPresetInfo {
            id: "moody_forest".into(),
            title: "Dark Pine".into(),
            category: LutCategory::Moody,
        },
        LutPresetInfo {
            id: "moody_blue_hour".into(),
            title: "Blue Hour".into(),
            category: LutCategory::Moody,
        },
    ]
}

/// Generate a built-in 17³ `Lut3D` by preset ID. Returns `None` if unknown.
pub fn load_builtin_lut(preset_id: &str) -> Option<Lut3D> {
    let lut = match preset_id {
        "cinematic_kodak" => Lut3D::generate_17("Kodak 2383", |[r, g, b]| {
            let sr = s_curve(r, 1.18);
            let sg = s_curve(g, 1.15);
            let sb = s_curve(b, 1.12);
            let l = luma709(sr, sg, sb);
            // Warm highlights, subtle cool shadows.
            let shadow_w = (1.0 - l).powf(2.0);
            let high_w = l.powf(2.0);
            [
                sr * 0.99 + high_w * 0.045 - shadow_w * 0.015,
                sg * 0.985 + high_w * 0.015,
                sb * 0.97 + shadow_w * 0.035 - high_w * 0.02,
            ]
        }),
        "cinematic_noir" => Lut3D::generate_17("Cinema Noir", |[r, g, b]| {
            let l = luma709(r, g, b);
            let c = s_curve(l, 1.45) * 0.96 + 0.02;
            [c * 0.97, c * 0.99, c * 1.03]
        }),
        "vintage_fade" => Lut3D::generate_17("Faded 70s", |[r, g, b]| {
            let l = luma709(r, g, b);
            let desat = |v: f32| l * 0.22 + v * 0.78;
            [
                desat(r) * 0.88 + 0.095,
                desat(g) * 0.86 + 0.085,
                desat(b) * 0.78 + 0.075,
            ]
        }),
        "vintage_polaroid" => Lut3D::generate_17("Instant Warm", |[r, g, b]| {
            let l = luma709(r, g, b);
            let lift = |v: f32| v * 0.90 + 0.06;
            [
                lift(s_curve(r, 1.08)) + 0.045 * l,
                lift(s_curve(g, 1.05)) + 0.025 * (1.0 - l),
                lift(s_curve(b, 0.96)) * 0.92 + 0.02 * (1.0 - l),
            ]
        }),
        "teal_orange_blockbuster" => Lut3D::generate_17("Teal & Orange", |[r, g, b]| {
            let l = luma709(r, g, b);
            let shadow = (1.0 - l).clamp(0.0, 1.0);
            let high = l.clamp(0.0, 1.0);
            [
                s_curve(r, 1.16) + high * 0.08 - shadow * 0.07,
                s_curve(g, 1.12) + shadow * 0.02 + high * 0.015,
                s_curve(b, 1.14) + shadow * 0.11 - high * 0.09,
            ]
        }),
        "teal_orange_sunset" => Lut3D::generate_17("Cyber Sunset", |[r, g, b]| {
            let l = luma709(r, g, b);
            let shadow = (1.0 - l).powf(1.4);
            let high = l.powf(1.2);
            [
                s_curve(r, 1.2) + high * 0.10 - shadow * 0.06,
                s_curve(g, 1.1) - high * 0.015 + shadow * 0.035,
                s_curve(b, 1.18) + shadow * 0.12 - high * 0.04,
            ]
        }),
        "bw_ilford" => Lut3D::generate_17("Silver HP5", |[r, g, b]| {
            // Classic yellow-filtered B&W weighting favoring skin & sky separation.
            let l = (0.32 * r + 0.58 * g + 0.10 * b).clamp(0.0, 1.0);
            let c = s_curve(l, 1.18) * 0.94 + 0.035;
            [c, c, c]
        }),
        "bw_high_contrast" => Lut3D::generate_17("Mono Contrast", |[r, g, b]| {
            let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
            let c = s_curve(l, 1.65);
            [c, c, c]
        }),
        "warm_portrait_golden" => Lut3D::generate_17("Golden Hour", |[r, g, b]| {
            let l = luma709(r, g, b);
            [
                (r * 1.06 + 0.03 * l).powf(0.96),
                (g * 1.02 + 0.015 * l).powf(0.98),
                b * 0.91 + 0.02 * (1.0 - l),
            ]
        }),
        "warm_portrait_soft" => Lut3D::generate_17("Soft Peach", |[r, g, b]| {
            let l = luma709(r, g, b);
            [
                (r * 0.96 + 0.06 + 0.02 * l).powf(0.94),
                (g * 0.95 + 0.045).powf(0.96),
                (b * 0.91 + 0.05).powf(0.98),
            ]
        }),
        "moody_forest" => Lut3D::generate_17("Dark Pine", |[r, g, b]| {
            let l = luma709(r, g, b);
            let muted = |v: f32| l * 0.25 + v * 0.75;
            [
                s_curve(muted(r), 1.22) * 0.90 + 0.02,
                s_curve(muted(g), 1.18) * 0.96 + 0.025,
                s_curve(muted(b), 1.20) * 0.88 + 0.03,
            ]
        }),
        "moody_blue_hour" => Lut3D::generate_17("Blue Hour", |[r, g, b]| {
            let l = luma709(r, g, b);
            let shadow = 1.0 - l;
            [
                s_curve(r, 1.20) * 0.86 + shadow * 0.01,
                s_curve(g, 1.18) * 0.93 + shadow * 0.025,
                s_curve(b, 1.14) * 1.05 + shadow * 0.06,
            ]
        }),
        _ => return None,
    };
    Some(lut)
}

#[inline]
fn s_curve(v: f32, strength: f32) -> f32 {
    let x = v.clamp(0.0, 1.0);
    let centered = (x - 0.5) * 2.0;
    let shaped = centered.signum() * centered.abs().powf(1.0 / strength);
    (shaped * 0.5 + 0.5).clamp(0.0, 1.0)
}

#[inline]
fn luma709(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn strip_keyword<'a>(line: &'a str, kw: &str) -> Option<&'a str> {
    if line.len() < kw.len() {
        return None;
    }
    if !line.as_bytes()[..kw.len()].eq_ignore_ascii_case(kw.as_bytes()) {
        return None;
    }
    let rest = &line[kw.len()..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest)
    } else {
        None
    }
}

fn parse_vec3(rest: &str, line_no: usize, label: &str) -> Result<[f32; 3], RenderError> {
    let mut parts = rest.split_whitespace();
    let (Some(x), Some(y), Some(z)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(RenderError::InvalidLut(format!(
            "line {line_no}: {label} requires 3 floats"
        )));
    };
    if parts.next().is_some() {
        return Err(RenderError::InvalidLut(format!(
            "line {line_no}: {label} has extra tokens"
        )));
    }
    Ok([
        parse_finite_f32(x, line_no)?,
        parse_finite_f32(y, line_no)?,
        parse_finite_f32(z, line_no)?,
    ])
}

fn parse_finite_f32(token: &str, line_no: usize) -> Result<f32, RenderError> {
    let v: f32 = token.parse().map_err(|_| {
        RenderError::InvalidLut(format!("line {line_no}: invalid float `{token}`"))
    })?;
    if !v.is_finite() {
        return Err(RenderError::InvalidLut(format!(
            "line {line_no}: non-finite float `{token}`"
        )));
    }
    Ok(v)
}

#[cfg(test)]
mod lut_edge_tests {
    use super::*;

    #[test]
    fn trilinear_sample_handles_nan_and_empty_lut() {
        let id = Lut3D::identity(17).expect("identity 17");
        let out = id.sample_trilinear([f32::NAN, f32::INFINITY, f32::NEG_INFINITY]);
        assert!(out.iter().all(|c| c.is_finite()));

        let malformed = Lut3D {
            title: "empty".into(),
            size: 0,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
            data: Vec::new(),
        };
        assert_eq!(malformed.sample_trilinear([0.5, 0.5, 0.5]), [0.0, 0.0, 0.0]);
    }
}
