//! Unified `RenderGraph` (`wgpu` 24 multi-pass `Rgba16Float` GPU renderer) and
//! `SoftwareReferenceRenderer` (exact matching CPU fallback for headless CI & GPU-less export).

use std::f32::consts::PI;

use rayon::prelude::*;

use crate::curves::{compute_histogram_linear, RgbCurvesLut, CURVE_LUT_SIZE};
use crate::error::RenderError;
use crate::hsl::{grade_pixel_linear, linear_to_srgb, smoothstep, srgb_to_linear};
use crate::lut3d::Lut3D;
use crate::params::{
    BlendMode, CanvasBg, ChromaKeyParams, ColorGradeParams, ColorGradeUniform, ColorSpace,
    CutoutRenderParams, FxParams, FxType, Histogram256, MaskChromaUniform, MaskParams, MaskType,
    RgbaImageF32, SharpenFxUniform, TextOverlayParams, TextOverlayUniform, TransformParams,
    TransformUniform, TransitionCompositeUniform, TransitionParams, TransitionType, YuvFormat,
    YuvFrame, YuvUniform,
};
use crate::shaders::{
    COLOR_GRADE_WGSL, MASK_CHROMAKEY_WGSL, SHARPEN_FX_WGSL, TEXT_OVERLAY_WGSL,
    TRANSFORM_CROP_WGSL, TRANSITION_COMPOSITE_WGSL, YUV_TO_LINEAR_WGSL,
};
use crate::text::{render_text_overlay, FontFace};

/// Output of a rendered frame containing both linear RGBA pixels and its 256-bin histogram.
#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub image: RgbaImageF32,
    pub histogram: Histogram256,
}

/// CPU reference renderer implementing exact parity math with all 7 WGSL shaders.
pub struct SoftwareReferenceRenderer;

impl SoftwareReferenceRenderer {
    /// Decode a planar YUV (`NV12` / `I420`, `BT.709` / `BT.601`, full or limited range)
    /// frame into linear light `RgbaImageF32`.
    pub fn decode_yuv_to_linear(frame: &YuvFrame) -> Result<RgbaImageF32, RenderError> {
        let w = frame.width as usize;
        let h = frame.height as usize;
        if w == 0 || h == 0 {
            return Err(RenderError::InvalidBuffer("zero frame dimensions".into()));
        }
        let y_len = w
            .checked_mul(h)
            .ok_or_else(|| RenderError::InvalidBuffer("frame dimensions overflow".into()))?;
        if frame.y_plane.len() < y_len {
            return Err(RenderError::InvalidBuffer(format!(
                "Y plane too short: need {y_len}, got {}",
                frame.y_plane.len()
            )));
        }
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);
        let chroma_len = cw
            .checked_mul(ch)
            .ok_or_else(|| RenderError::InvalidBuffer("chroma dimensions overflow".into()))?;
        match frame.format {
            YuvFormat::Nv12 => {
                let uv_len = chroma_len.checked_mul(2).ok_or_else(|| {
                    RenderError::InvalidBuffer("NV12 UV plane dimensions overflow".into())
                })?;
                if frame.u_plane.len() < uv_len {
                    return Err(RenderError::InvalidBuffer("NV12 UV plane too short".into()));
                }
            }
            YuvFormat::I420 => {
                if frame.u_plane.len() < chroma_len || frame.v_plane.len() < chroma_len {
                    return Err(RenderError::InvalidBuffer("I420 U/V plane too short".into()));
                }
            }
        }

        let mut pixels = vec![[0.0f32; 4]; y_len];
        pixels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let cy = (y / 2).min(ch - 1);
            for (x, px) in row.iter_mut().enumerate() {
                let cx = (x / 2).min(cw - 1);
                let y_raw = frame.y_plane[y * w + x] as f32 / 255.0;
                let (u_raw, v_raw) = match frame.format {
                    YuvFormat::Nv12 => {
                        let idx = (cy * cw + cx) * 2;
                        (
                            frame.u_plane[idx] as f32 / 255.0,
                            frame.u_plane[idx + 1] as f32 / 255.0,
                        )
                    }
                    YuvFormat::I420 => {
                        let idx = cy * cw + cx;
                        (
                            frame.u_plane[idx] as f32 / 255.0,
                            frame.v_plane[idx] as f32 / 255.0,
                        )
                    }
                };

                let (yv, cb, cr) = if frame.full_range {
                    (y_raw, u_raw - 0.5, v_raw - 0.5)
                } else {
                    (
                        ((y_raw - 16.0 / 255.0) * (255.0 / 219.0)).clamp(0.0, 1.0),
                        (u_raw - 128.0 / 255.0) * (255.0 / 224.0),
                        (v_raw - 128.0 / 255.0) * (255.0 / 224.0),
                    )
                };

                let (r, g, b) = match frame.color_space {
                    ColorSpace::Bt709 => (
                        yv + 1.5748 * cr,
                        yv - 0.187_324 * cb - 0.468_124 * cr,
                        yv + 1.8556 * cb,
                    ),
                    ColorSpace::Bt601 => (
                        yv + 1.402 * cr,
                        yv - 0.344_136 * cb - 0.714_136 * cr,
                        yv + 1.772 * cb,
                    ),
                };

                *px = [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), 1.0];
            }
        });

        Ok(RgbaImageF32 {
            width: frame.width,
            height: frame.height,
            pixels,
        })
    }

    /// Apply TRS transform, rotation, mirror, flip, crop, aspect fit, and canvas background.
    pub fn apply_transform_crop(
        src: &RgbaImageF32,
        dst_w: u32,
        dst_h: u32,
        transform: &TransformParams,
        bg: &CanvasBg,
    ) -> RgbaImageF32 {
        let mut out = RgbaImageF32::new(dst_w, dst_h);
        if dst_w == 0 || dst_h == 0 || src.width == 0 || src.height == 0 {
            return out;
        }
        let u = build_transform_uniform(src.width, src.height, dst_w, dst_h, transform, bg);
        let src_aspect = u.meta[0].max(1e-4);
        let dst_aspect = u.meta[1].max(1e-4);
        let opacity = u.meta[2];
        let bg_mode = u.meta[3].round() as i32;

        out.pixels
            .par_chunks_mut(dst_w as usize)
            .enumerate()
            .for_each(|(py, row)| {
                let v = (py as f32 + 0.5) / dst_h as f32;
                for (px, dst_px) in row.iter_mut().enumerate() {
                    let ux = (px as f32 + 0.5) / dst_w as f32;
                    let bg_col = match bg_mode {
                        1 => {
                            let t = v.clamp(0.0, 1.0);
                            [
                                u.bg_color_a[0] * (1.0 - t) + u.bg_color_b[0] * t,
                                u.bg_color_a[1] * (1.0 - t) + u.bg_color_b[1] * t,
                                u.bg_color_a[2] * (1.0 - t) + u.bg_color_b[2] * t,
                                u.bg_color_a[3] * (1.0 - t) + u.bg_color_b[3] * t,
                            ]
                        }
                        2 => {
                            let mut acc = [0.0f32; 3];
                            for dy in -2i32..=2 {
                                for dx in -2i32..=2 {
                                    let s = src.sample_bilinear(
                                        (ux + dx as f32 * 0.012).clamp(0.0, 1.0),
                                        (v + dy as f32 * 0.012).clamp(0.0, 1.0),
                                    );
                                    acc[0] += s[0];
                                    acc[1] += s[1];
                                    acc[2] += s[2];
                                }
                            }
                            [acc[0] / 25.0, acc[1] / 25.0, acc[2] / 25.0, 1.0]
                        }
                        _ => u.bg_color_a,
                    };

                    let cx = (ux - 0.5 - u.translate_flags[0]) * dst_aspect;
                    let cy = v - 0.5 - u.translate_flags[1];
                    let lx = u.inv_mat[0] * cx + u.inv_mat[1] * cy;
                    let ly = u.inv_mat[2] * cx + u.inv_mat[3] * cy;

                    let su = (lx / src_aspect) * u.translate_flags[2] + 0.5;
                    let sv = ly * u.translate_flags[3] + 0.5;

                    if su < u.crop[0] || su > u.crop[2] || sv < u.crop[1] || sv > u.crop[3] {
                        *dst_px = bg_col;
                        continue;
                    }
                    let span_x = (u.crop[2] - u.crop[0]).max(1e-4);
                    let span_y = (u.crop[3] - u.crop[1]).max(1e-4);
                    let ru = (su - u.crop[0]) / span_x;
                    let rv = (sv - u.crop[1]) / span_y;
                    let fg = src.sample_bilinear(ru, rv);
                    let a = (fg[3] * opacity).clamp(0.0, 1.0);
                    *dst_px = [
                        bg_col[0] * (1.0 - a) + fg[0] * a,
                        bg_col[1] * (1.0 - a) + fg[1] * a,
                        bg_col[2] * (1.0 - a) + fg[2] * a,
                        bg_col[3].max(a),
                    ];
                }
            });

        out
    }

    /// Apply parametric SDF mask, YCbCr chroma key (with spill suppression), and optional
    /// Auto Cutout alpha mask in-place (neutral cutout post-processing).
    pub fn apply_mask_and_chromakey(
        img: &mut RgbaImageF32,
        mask: &MaskParams,
        chroma: &ChromaKeyParams,
        cutout_alpha: Option<&[f32]>,
    ) {
        let cutout = CutoutRenderParams {
            enabled: cutout_alpha.is_some(),
            feather: 0.0,
            expand: 0.0,
            invert: false,
        };
        Self::apply_mask_chromakey_cutout(img, mask, chroma, &cutout, cutout_alpha);
    }

    /// Apply parametric SDF mask, YCbCr chroma key, and Auto Cutout mask with
    /// GPU-parity feather, morphological expand/contract, and invert controls.
    pub fn apply_mask_chromakey_cutout(
        img: &mut RgbaImageF32,
        mask: &MaskParams,
        chroma: &ChromaKeyParams,
        cutout: &CutoutRenderParams,
        cutout_alpha: Option<&[f32]>,
    ) {
        let w = img.width as usize;
        let h = img.height as usize;
        if w == 0 || h == 0 || img.pixels.len() < w.saturating_mul(h) {
            return;
        }
        let cos_r = mask.rotation_rad.cos();
        let sin_r = mask.rotation_rad.sin();
        let key_yc = rgb_to_ycbcr_bt709(chroma.key_color_srgb);
        let thresh = chroma.intensity.max(0.001) * 0.65;
        let sm = chroma.smooth.max(0.001) * 0.35;
        let use_cutout = cutout.enabled && cutout_alpha.map(|a| a.len() >= w * h).unwrap_or(false);
        let cut_feather = cutout.feather.clamp(0.0, 1.0);
        let cut_expand = cutout.expand.clamp(-1.0, 1.0);
        let cut_step = (1.0 + cut_expand.abs() * 4.0).round().max(1.0) as isize;

        let sample_cut = |buf: &[f32], x: isize, y: isize| -> f32 {
            let cx = x.clamp(0, w.saturating_sub(1) as isize) as usize;
            let cy = y.clamp(0, h.saturating_sub(1) as isize) as usize;
            buf[cy * w + cx].clamp(0.0, 1.0)
        };

        img.pixels.par_chunks_mut(w).enumerate().for_each(|(py, row)| {
            let v = (py as f32 + 0.5) / h as f32;
            for (px, col) in row.iter_mut().enumerate() {
                let u = (px as f32 + 0.5) / w as f32;
                let mut a = col[3];

                if mask.mask_type != MaskType::None {
                    let dist = eval_mask_sdf(u, v, mask, cos_r, sin_r);
                    let feather = mask.feather.max(1e-4);
                    let mut mask_a = 1.0 - smoothstep(-feather, feather, dist);
                    if mask.invert {
                        mask_a = 1.0 - mask_a;
                    }
                    a *= mask_a;
                }

                if chroma.enabled {
                    let srgb = [
                        linear_to_srgb(col[0]),
                        linear_to_srgb(col[1]),
                        linear_to_srgb(col[2]),
                    ];
                    let px_yc = rgb_to_ycbcr_bt709(srgb);
                    let dist = (px_yc[1] - key_yc[1]).hypot(px_yc[2] - key_yc[2]);
                    let key_a = smoothstep(thresh, thresh + sm, dist);
                    a *= key_a;

                    if chroma.spill > 1e-4 {
                        let spill_f =
                            ((1.0 - smoothstep(thresh, thresh + sm * 2.5, dist)) * chroma.spill)
                                .clamp(0.0, 1.0);
                        let luma = 0.2126 * srgb[0] + 0.7152 * srgb[1] + 0.0722 * srgb[2];
                        let dr = srgb[0] * (1.0 - spill_f) + luma * spill_f;
                        let dg = srgb[1] * (1.0 - spill_f) + luma * spill_f;
                        let db = srgb[2] * (1.0 - spill_f) + luma * spill_f;
                        col[0] = srgb_to_linear(dr);
                        col[1] = srgb_to_linear(dg);
                        col[2] = srgb_to_linear(db);
                    }
                }

                if use_cutout {
                    if let Some(buf) = cutout_alpha {
                        let ix = px as isize;
                        let iy = py as isize;
                        let c = sample_cut(buf, ix, iy);
                        let n0 = sample_cut(buf, ix + cut_step, iy);
                        let n1 = sample_cut(buf, ix - cut_step, iy);
                        let n2 = sample_cut(buf, ix, iy + cut_step);
                        let n3 = sample_cut(buf, ix, iy - cut_step);
                        let dilated = c.max(n0).max(n1).max(n2).max(n3);
                        let eroded = c.min(n0).min(n1).min(n2).min(n3);
                        let morph = if cut_expand >= 0.0 { dilated } else { eroded };
                        let blend_t = (cut_expand.abs() * 1.25).clamp(0.0, 1.0);
                        let mut cut_a = c * (1.0 - blend_t) + morph * blend_t;

                        if cut_feather > 1e-4 {
                            let avg = (c * 2.0 + n0 + n1 + n2 + n3) / 6.0;
                            cut_a = cut_a * (1.0 - cut_feather) + avg * cut_feather;
                            let center_t = (0.5 - cut_expand * 0.25).clamp(0.05, 0.95);
                            let half_w = (cut_feather * 0.45).max(0.001);
                            cut_a = smoothstep(center_t - half_w, center_t + half_w, cut_a);
                        } else if cut_expand.abs() > 1e-4 {
                            let edge = (0.5 - cut_expand * 0.25).clamp(0.05, 0.95);
                            cut_a = smoothstep(edge - 0.04, edge + 0.04, cut_a);
                        }

                        if cutout.invert {
                            cut_a = 1.0 - cut_a;
                        }
                        a *= cut_a.clamp(0.0, 1.0);
                    }
                }

                col[3] = a.clamp(0.0, 1.0);
            }
        });
    }

    /// Apply full color grade (13 Adjust params + Curves + 8-ch HSL + optional 3D `.cube` LUT).
    pub fn apply_color_grade(
        img: &mut RgbaImageF32,
        grade: &ColorGradeParams,
        lut3d: Option<&Lut3D>,
    ) -> Result<(), RenderError> {
        if grade.bypass {
            return Ok(());
        }
        let w = img.width as usize;
        let h = img.height as usize;
        if w == 0 || h == 0 || img.pixels.len() < w.saturating_mul(h) {
            return Ok(());
        }
        let curves_lut = RgbCurvesLut::bake_or_identity(&grade.curves);
        let aspect_ratio = (img.width as f32 / img.height.max(1) as f32).clamp(0.25, 4.0);

        img.pixels.par_chunks_mut(w).enumerate().for_each(|(py, row)| {
            let v = (py as f32 + 0.5) / h as f32;
            for (px, col) in row.iter_mut().enumerate() {
                let u = (px as f32 + 0.5) / w as f32;
                let graded = grade_pixel_linear(
                    [col[0], col[1], col[2]],
                    [u, v],
                    px as u32,
                    py as u32,
                    aspect_ratio,
                    grade,
                    &curves_lut,
                    lut3d,
                );
                col[0] = graded[0];
                col[1] = graded[1];
                col[2] = graded[2];
            }
        });
        Ok(())
    }

    /// Apply Unsharp Mask and optional visual FX (matching `sharpen_fx.wgsl`).
    pub fn apply_sharpen_and_fx(src: &RgbaImageF32, sharpen: f32, fx: &FxParams) -> RgbaImageF32 {
        let w = src.width;
        let h = src.height;
        if w == 0 || h == 0 {
            return src.clone();
        }
        let inv_w = 1.0 / w as f32;
        let inv_h = 1.0 / h as f32;
        let sharpen = sanitize_f32(sharpen, 0.0).max(0.0);
        let intensity = sanitize_f32(fx.intensity, 0.0).clamp(0.0, 1.0);
        let t = sanitize_f32(fx.time_sec, 0.0) * sanitize_f32(fx.speed, 1.0).max(0.05);

        let sample_unsharp = |u: f32, v: f32| -> [f32; 4] {
            let c = src.sample_bilinear(u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
            if sharpen <= 1e-5 {
                return c;
            }
            let r = src.sample_bilinear((u + inv_w).clamp(0.0, 1.0), v.clamp(0.0, 1.0));
            let l = src.sample_bilinear((u - inv_w).clamp(0.0, 1.0), v.clamp(0.0, 1.0));
            let d = src.sample_bilinear(u.clamp(0.0, 1.0), (v + inv_h).clamp(0.0, 1.0));
            let up = src.sample_bilinear(u.clamp(0.0, 1.0), (v - inv_h).clamp(0.0, 1.0));
            let mut out = [0.0f32; 4];
            for ch in 0..3 {
                let blur = (r[ch] + l[ch] + d[ch] + up[ch]) * 0.25;
                out[ch] = (c[ch] + (c[ch] - blur) * sharpen * 1.8).max(0.0);
            }
            out[3] = c[3];
            out
        };

        let mut out = RgbaImageF32::new(w, h);
        out.pixels.par_chunks_mut(w as usize).enumerate().for_each(|(py, row)| {
            let v0 = (py as f32 + 0.5) * inv_h;
            for (px, dst) in row.iter_mut().enumerate() {
                let u0 = (px as f32 + 0.5) * inv_w;
                let (mut u, mut v) = (u0, v0);
                if fx.fx_type == FxType::ZoomPulse && intensity > 1e-4 {
                    let pulse = 1.0 + (t * 2.0 * PI).sin() * 0.14 * intensity;
                    u = (u - 0.5) / pulse + 0.5;
                    v = (v - 0.5) / pulse + 0.5;
                } else if fx.fx_type == FxType::Shake && intensity > 1e-4 {
                    let dx = (hash11((t * 24.0).floor()) - 0.5) * 0.05 * intensity;
                    let dy = (hash11((t * 24.0).floor() + 17.3) - 0.5) * 0.05 * intensity;
                    u += dx;
                    v += dy;
                }

                let mut col = sample_unsharp(u, v);
                if intensity > 1e-4 {
                    match fx.fx_type {
                        FxType::Glitch => {
                            let band = (v * 28.0).floor();
                            let trigger = if hash11(band + (t * 14.0).floor()) >= 0.65 {
                                1.0
                            } else {
                                0.0
                            };
                            let shift = (hash11(band * 3.1 + (t * 20.0).floor()) - 0.5)
                                * 0.08
                                * intensity
                                * trigger;
                            let split = 0.015 * intensity;
                            col[0] = src.sample_bilinear((u + shift + split).clamp(0.0, 1.0), v.clamp(0.0, 1.0))[0];
                            col[1] = src.sample_bilinear((u + shift).clamp(0.0, 1.0), v.clamp(0.0, 1.0))[1];
                            col[2] = src.sample_bilinear((u + shift - split).clamp(0.0, 1.0), v.clamp(0.0, 1.0))[2];
                        }
                        FxType::ChromaticAberration => {
                            let ox = (u - 0.5) * 0.025 * intensity;
                            let oy = (v - 0.5) * 0.025 * intensity;
                            col[0] = src.sample_bilinear((u + ox).clamp(0.0, 1.0), (v + oy).clamp(0.0, 1.0))[0];
                            col[2] = src.sample_bilinear((u - ox).clamp(0.0, 1.0), (v - oy).clamp(0.0, 1.0))[2];
                        }
                        FxType::Vhs => {
                            let wobble = (v * 180.0 + t * 18.0).sin() * 0.0025 * intensity;
                            let base = src.sample_bilinear((u + wobble).clamp(0.0, 1.0), v.clamp(0.0, 1.0));
                            let scan = 1.0 - 0.14 * intensity * (0.5 + 0.5 * (v * 720.0).sin());
                            let cr = src.sample_bilinear((u + wobble + 0.004 * intensity).clamp(0.0, 1.0), v.clamp(0.0, 1.0))[0];
                            let static_n = noise21(px as u32, py as u32, fx.frame_index) * 0.04 * intensity;
                            col[0] = ((base[0] * 0.5 + cr * 0.5) * scan + static_n).clamp(0.0, 1.0);
                            col[1] = (base[1] * scan + static_n).clamp(0.0, 1.0);
                            col[2] = (base[2] * scan + static_n).clamp(0.0, 1.0);
                        }
                        FxType::FilmGrain => {
                            let n = noise21(px as u32, py as u32, fx.frame_index) * 0.10 * intensity;
                            col[0] = (col[0] + n).clamp(0.0, 1.0);
                            col[1] = (col[1] + n).clamp(0.0, 1.0);
                            col[2] = (col[2] + n).clamp(0.0, 1.0);
                        }
                        FxType::Flash => {
                            let flash = (0.5 + 0.5 * (t * 2.0 * PI).cos()).powi(2) * intensity * 0.85;
                            col[0] = col[0] * (1.0 - flash) + flash;
                            col[1] = col[1] * (1.0 - flash) + flash;
                            col[2] = col[2] * (1.0 - flash) + flash;
                        }
                        FxType::Blur => {
                            let rad = intensity * 6.0;
                            let mut acc = [0.0f32; 3];
                            let mut wsum = 0.0f32;
                            for dy in -2i32..=2 {
                                for dx in -2i32..=2 {
                                    let wt = (-0.22 * (dx * dx + dy * dy) as f32).exp();
                                    let s = src.sample_bilinear(
                                        (u + dx as f32 * inv_w * rad).clamp(0.0, 1.0),
                                        (v + dy as f32 * inv_h * rad).clamp(0.0, 1.0),
                                    );
                                    acc[0] += s[0] * wt;
                                    acc[1] += s[1] * wt;
                                    acc[2] += s[2] * wt;
                                    wsum += wt;
                                }
                            }
                            col[0] = acc[0] / wsum;
                            col[1] = acc[1] / wsum;
                            col[2] = acc[2] / wsum;
                        }
                        FxType::Halation => {
                            let rad = 2.0 + intensity * 7.0;
                            let mut halo = [0.0f32; 3];
                            let mut wsum = 0.0f32;
                            for dy in -2i32..=2 {
                                for dx in -2i32..=2 {
                                    let s = src.sample_bilinear(
                                        (u + dx as f32 * inv_w * rad).clamp(0.0, 1.0),
                                        (v + dy as f32 * inv_h * rad).clamp(0.0, 1.0),
                                    );
                                    let luma = 0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2];
                                    let bright = (luma - 0.55).max(0.0);
                                    let wt = (-0.18 * (dx * dx + dy * dy) as f32).exp();
                                    halo[0] += s[0] * bright * wt;
                                    halo[1] += s[1] * bright * wt;
                                    halo[2] += s[2] * bright * wt;
                                    wsum += wt;
                                }
                            }
                            let norm = 1.0 / wsum.max(1e-4);
                            col[0] = (col[0] + halo[0] * norm * 1.45 * intensity * 1.8).clamp(0.0, 1.0);
                            col[1] = (col[1] + halo[1] * norm * 0.52 * intensity * 1.8).clamp(0.0, 1.0);
                            col[2] = (col[2] + halo[2] * norm * 0.18 * intensity * 1.8).clamp(0.0, 1.0);
                        }
                        FxType::PrismSplit => {
                            let ang = t * 0.9;
                            let step = 0.022 * intensity;
                            let r = src.sample_bilinear(
                                (u + ang.cos() * step).clamp(0.0, 1.0),
                                (v + ang.sin() * step).clamp(0.0, 1.0),
                            )[0];
                            let a2 = ang + 2.094_395_1;
                            let g = src.sample_bilinear(
                                (u + a2.cos() * step).clamp(0.0, 1.0),
                                (v + a2.sin() * step).clamp(0.0, 1.0),
                            )[1];
                            let a3 = ang + 4.188_790_2;
                            let b = src.sample_bilinear(
                                (u + a3.cos() * step).clamp(0.0, 1.0),
                                (v + a3.sin() * step).clamp(0.0, 1.0),
                            )[2];
                            col[0] = col[0] * 0.15 + r * 0.85;
                            col[1] = col[1] * 0.15 + g * 0.85;
                            col[2] = col[2] * 0.15 + b * 0.85;
                        }
                        FxType::VignettePulse => {
                            let pulse = 0.5 + 0.5 * (t * 2.0 * PI).sin();
                            let d = (u - 0.5).hypot(v - 0.5) * std::f32::consts::SQRT_2;
                            let vig = smoothstep(0.28, 1.0, d);
                            let gain = (1.0 - vig * intensity * (0.45 + 0.50 * pulse)).clamp(0.05, 1.0);
                            col[0] *= gain;
                            col[1] *= gain;
                            col[2] *= gain;
                        }
                        FxType::RetroScanlines => {
                            let scan = 1.0 - 0.28 * intensity * (0.5 + 0.5 * (v * 540.0).sin());
                            let grille = 1.0 - 0.12 * intensity * (0.5 + 0.5 * (u * 960.0).sin());
                            let bar_y = (t * 0.35).fract();
                            let bar = (-((v - bar_y) * 16.0).powi(2)).exp() * 0.14 * intensity;
                            let t_mix = intensity * 0.6;
                            let tr = 1.0 + 0.06 * t_mix;
                            let tg = 1.0 - 0.02 * t_mix;
                            let tb = 1.0 - 0.14 * t_mix;
                            col[0] = (col[0] * scan * grille * tr + bar).clamp(0.0, 1.0);
                            col[1] = (col[1] * scan * grille * tg + bar).clamp(0.0, 1.0);
                            col[2] = (col[2] * scan * grille * tb + bar).clamp(0.0, 1.0);
                        }
                        FxType::None | FxType::ZoomPulse | FxType::Shake => {}
                    }
                }
                *dst = col;
            }
        });
        out
    }

    /// Composite `top` over `base` using one of the 11 blend modes.
    pub fn composite_blend(
        base: &RgbaImageF32,
        top: &RgbaImageF32,
        mode: BlendMode,
        opacity: f32,
    ) -> RgbaImageF32 {
        let mut out = RgbaImageF32::new(base.width, base.height);
        let w = base.width as usize;
        let h = base.height as usize;
        if w == 0 || h == 0 {
            return out;
        }
        let op = sanitize_f32(opacity, 1.0).clamp(0.0, 1.0);
        out.pixels.par_chunks_mut(w).enumerate().for_each(|(py, row)| {
            let v = (py as f32 + 0.5) / h as f32;
            for (px, dst) in row.iter_mut().enumerate() {
                let u = (px as f32 + 0.5) / w as f32;
                let b = base.get(px as u32, py as u32);
                let t = top.sample_bilinear(u, v);
                let eff_a = (t[3] * op).clamp(0.0, 1.0);
                let r = blend_channel(b[0], t[0], mode);
                let g = blend_channel(b[1], t[1], mode);
                let bl = blend_channel(b[2], t[2], mode);
                *dst = [
                    b[0] * (1.0 - eff_a) + r * eff_a,
                    b[1] * (1.0 - eff_a) + g * eff_a,
                    b[2] * (1.0 - eff_a) + bl * eff_a,
                    eff_a + b[3] * (1.0 - eff_a),
                ];
            }
        });
        out
    }

    /// Render one of the 9 transitions between clip frame `a` and clip frame `b`.
    pub fn render_transition(
        a: &RgbaImageF32,
        b: &RgbaImageF32,
        transition: &TransitionParams,
    ) -> RgbaImageF32 {
        let w = a.width;
        let h = a.height;
        let mut out = RgbaImageF32::new(w, h);
        if w == 0 || h == 0 {
            return out;
        }
        let p = sanitize_f32(transition.progress, 0.0).clamp(0.0, 1.0);
        let dir_x = transition.direction_rad.cos();
        let dir_y = transition.direction_rad.sin();
        let inv_w = 1.0 / w.max(1) as f32;

        out.pixels.par_chunks_mut(w as usize).enumerate().for_each(|(py, row)| {
            let v = (py as f32 + 0.5) / h.max(1) as f32;
            for (px, dst) in row.iter_mut().enumerate() {
                let u = (px as f32 + 0.5) / w.max(1) as f32;
                let pa = a.sample_bilinear(u, v);
                let pb = b.sample_bilinear(u, v);
                *dst = match transition.transition_type {
                    TransitionType::None => {
                        if p < 0.5 { pa } else { pb }
                    }
                    TransitionType::Dissolve => lerp4(pa, pb, p),
                    TransitionType::BlackFade => {
                        if p < 0.5 {
                            let f = 1.0 - p * 2.0;
                            [pa[0] * f, pa[1] * f, pa[2] * f, 1.0]
                        } else {
                            let f = (p - 0.5) * 2.0;
                            [pb[0] * f, pb[1] * f, pb[2] * f, 1.0]
                        }
                    }
                    TransitionType::WhiteFade => {
                        if p < 0.5 {
                            let f = p * 2.0;
                            lerp4(pa, [1.0, 1.0, 1.0, 1.0], f)
                        } else {
                            let f = (p - 0.5) * 2.0;
                            lerp4([1.0, 1.0, 1.0, 1.0], pb, f)
                        }
                    }
                    TransitionType::ZoomIn => {
                        let sa = 1.0 + p * 0.85;
                        let sb = 0.55 + p * 0.45;
                        let ca = a.sample_bilinear((u - 0.5) / sa + 0.5, (v - 0.5) / sa + 0.5);
                        let cb = b.sample_bilinear((u - 0.5) / sb + 0.5, (v - 0.5) / sb + 0.5);
                        lerp4(ca, cb, smoothstep(0.2, 0.8, p))
                    }
                    TransitionType::ZoomOut => {
                        let sa = (1.0 - p * 0.45).max(0.1);
                        let sb = 1.85 - p * 0.85;
                        let ca = a.sample_bilinear((u - 0.5) / sa + 0.5, (v - 0.5) / sa + 0.5);
                        let cb = b.sample_bilinear((u - 0.5) / sb + 0.5, (v - 0.5) / sb + 0.5);
                        lerp4(ca, cb, smoothstep(0.2, 0.8, p))
                    }
                    TransitionType::Slide => {
                        let ub = u - dir_x * (1.0 - p);
                        let vb = v - dir_y * (1.0 - p);
                        if (0.0..=1.0).contains(&ub) && (0.0..=1.0).contains(&vb) {
                            b.sample_bilinear(ub, vb)
                        } else {
                            a.sample_bilinear(
                                (u + dir_x * p).clamp(0.0, 1.0),
                                (v + dir_y * p).clamp(0.0, 1.0),
                            )
                        }
                    }
                    TransitionType::Wipe => {
                        let proj = (u - 0.5) * dir_x + (v - 0.5) * dir_y + 0.5;
                        let edge = smoothstep(p - 0.04, p + 0.04, proj);
                        lerp4(pb, pa, edge)
                    }
                    TransitionType::Blur => {
                        let rad = (p * PI).sin() * 8.0;
                        let mut aa = [0.0f32; 3];
                        let mut bb = [0.0f32; 3];
                        for i in -2i32..=2 {
                            let su = (u + i as f32 * rad * inv_w).clamp(0.0, 1.0);
                            let sa = a.sample_bilinear(su, v);
                            let sb = b.sample_bilinear(su, v);
                            for c in 0..3 {
                                aa[c] += sa[c];
                                bb[c] += sb[c];
                            }
                        }
                        [
                            (aa[0] * (1.0 - p) + bb[0] * p) * 0.2,
                            (aa[1] * (1.0 - p) + bb[1] * p) * 0.2,
                            (aa[2] * (1.0 - p) + bb[2] * p) * 0.2,
                            1.0,
                        ]
                    }
                    TransitionType::Glitch => {
                        let amp = (p * PI).sin() * 0.055;
                        let band = (v * 24.0).floor();
                        let wave = (band * 17.3 + p * 45.0).sin() * amp;
                        let su = (u + wave).clamp(0.0, 1.0);
                        let ca = [
                            a.sample_bilinear((su + amp * 0.5).clamp(0.0, 1.0), v)[0],
                            a.sample_bilinear(su, v)[1],
                            a.sample_bilinear((su - amp * 0.5).clamp(0.0, 1.0), v)[2],
                        ];
                        let cb = [
                            b.sample_bilinear((su - amp * 0.5).clamp(0.0, 1.0), v)[0],
                            b.sample_bilinear(su, v)[1],
                            b.sample_bilinear((su + amp * 0.5).clamp(0.0, 1.0), v)[2],
                        ];
                        let mix_f = smoothstep(0.3, 0.7, p);
                        [
                            ca[0] * (1.0 - mix_f) + cb[0] * mix_f,
                            ca[1] * (1.0 - mix_f) + cb[1] * mix_f,
                            ca[2] * (1.0 - mix_f) + cb[2] * mix_f,
                            1.0,
                        ]
                    }
                    TransitionType::Shake => {
                        let env = (p * PI).sin();
                        let ox = (p * 62.0).sin() * 0.055 * env;
                        let oy = (p * 49.0).cos() * 0.055 * env;
                        let ca = a.sample_bilinear((u + ox).clamp(0.0, 1.0), (v + oy).clamp(0.0, 1.0));
                        let cb = b.sample_bilinear((u - ox).clamp(0.0, 1.0), (v - oy).clamp(0.0, 1.0));
                        lerp4(ca, cb, smoothstep(0.35, 0.65, p))
                    }
                    TransitionType::Spin => {
                        let env = (p * PI).sin();
                        let scale = 1.0 + env * 0.65;
                        let dx = (u - 0.5) / scale;
                        let dy = (v - 0.5) / scale;
                        let (sa, ca_r) = (p * PI).sin_cos();
                        let (sb, cb_r) = ((p - 1.0) * PI).sin_cos();
                        let ua = (dx * ca_r - dy * sa + 0.5).clamp(0.0, 1.0);
                        let va = (dx * sa + dy * ca_r + 0.5).clamp(0.0, 1.0);
                        let ub = (dx * cb_r - dy * sb + 0.5).clamp(0.0, 1.0);
                        let vb = (dx * sb + dy * cb_r + 0.5).clamp(0.0, 1.0);
                        lerp4(
                            a.sample_bilinear(ua, va),
                            b.sample_bilinear(ub, vb),
                            smoothstep(0.25, 0.75, p),
                        )
                    }
                    TransitionType::RadialWipe => {
                        let dx = u - 0.5;
                        let dy = v - 0.5;
                        let raw_ang = dx.atan2(-dy);
                        let norm_ang = if raw_ang < 0.0 {
                            raw_ang + 2.0 * PI
                        } else {
                            raw_ang
                        } / (2.0 * PI);
                        let edge = smoothstep(p - 0.03, p + 0.03, norm_ang);
                        lerp4(pb, pa, edge)
                    }
                    TransitionType::CrossZoom => {
                        let strength = (p * PI).sin() * 0.25;
                        let tcx = 0.5 - u;
                        let tcy = 0.5 - v;
                        let mut a_acc = [0.0f32; 3];
                        let mut b_acc = [0.0f32; 3];
                        let mut wsum = 0.0f32;
                        for i in 0..6 {
                            let f = i as f32 / 5.0;
                            let wt = 1.0 - f * 0.45;
                            let su = (u + tcx * f * strength).clamp(0.0, 1.0);
                            let sv = (v + tcy * f * strength).clamp(0.0, 1.0);
                            let sa = a.sample_bilinear(su, sv);
                            let sb = b.sample_bilinear(su, sv);
                            for c in 0..3 {
                                a_acc[c] += sa[c] * wt;
                                b_acc[c] += sb[c] * wt;
                            }
                            wsum += wt;
                        }
                        let mix_f = smoothstep(0.2, 0.8, p);
                        let inv_w = 1.0 / wsum.max(1e-4);
                        [
                            (a_acc[0] * (1.0 - mix_f) + b_acc[0] * mix_f) * inv_w,
                            (a_acc[1] * (1.0 - mix_f) + b_acc[1] * mix_f) * inv_w,
                            (a_acc[2] * (1.0 - mix_f) + b_acc[2] * mix_f) * inv_w,
                            1.0,
                        ]
                    }
                };
            }
        });
        out
    }

    /// Rasterize and alpha-composite a text overlay directly onto `base`.
    pub fn composite_text_overlay(
        base: &mut RgbaImageF32,
        text: &TextOverlayParams,
        font: &FontFace,
    ) {
        let overlay = render_text_overlay(base.width, base.height, text, font);
        for (dst, fg) in base.pixels.iter_mut().zip(overlay.pixels.iter()) {
            let a = fg[3].clamp(0.0, 1.0);
            if a > 1e-5 {
                dst[0] = dst[0] * (1.0 - a) + fg[0] * a;
                dst[1] = dst[1] * (1.0 - a) + fg[1] * a;
                dst[2] = dst[2] * (1.0 - a) + fg[2] * a;
                dst[3] = a + dst[3] * (1.0 - a);
            }
        }
    }

    /// Run the full reference render graph for a single main frame + optional LUT + text overlays.
    #[allow(clippy::too_many_arguments)]
    pub fn render_single_clip_frame(
        src: &RgbaImageF32,
        dst_w: u32,
        dst_h: u32,
        transform: &TransformParams,
        bg: &CanvasBg,
        mask: &MaskParams,
        chroma: &ChromaKeyParams,
        grade: &ColorGradeParams,
        lut3d: Option<&Lut3D>,
        fx: &FxParams,
        overlays: &[(TextOverlayParams, &FontFace)],
    ) -> Result<RenderedFrame, RenderError> {
        let mut frame = Self::apply_transform_crop(src, dst_w, dst_h, transform, bg);
        Self::apply_mask_and_chromakey(&mut frame, mask, chroma, None);
        Self::apply_color_grade(&mut frame, grade, lut3d)?;
        let mut frame = Self::apply_sharpen_and_fx(&frame, grade.adjust.sharpen, fx);
        for (txt, font) in overlays {
            Self::composite_text_overlay(&mut frame, txt, font);
        }
        let stride = (dst_w.saturating_mul(dst_h) / 16384).max(1) as usize;
        let histogram = compute_histogram_linear(&frame, stride);
        Ok(RenderedFrame {
            image: frame,
            histogram,
        })
    }
}

/// Evaluate a single channel blend mode matching `transition_composite.wgsl`.
#[inline]
pub fn blend_channel(base: f32, top: f32, mode: BlendMode) -> f32 {
    let b = base.clamp(0.0, 1.0);
    let t = top.clamp(0.0, 1.0);
    match mode {
        BlendMode::Normal => t,
        BlendMode::Darken => b.min(t),
        BlendMode::Multiply => b * t,
        BlendMode::ColorBurn => {
            if t <= 1e-5 {
                0.0
            } else {
                1.0 - ((1.0 - b) / t).min(1.0)
            }
        }
        BlendMode::Lighten => b.max(t),
        BlendMode::Screen => 1.0 - (1.0 - b) * (1.0 - t),
        BlendMode::Overlay => {
            if b < 0.5 {
                2.0 * b * t
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - t)
            }
        }
        BlendMode::SoftLight => {
            if t < 0.5 {
                2.0 * b * t + b * b * (1.0 - 2.0 * t)
            } else {
                b.max(0.0).sqrt() * (2.0 * t - 1.0) + 2.0 * b * (1.0 - t)
            }
        }
        BlendMode::HardLight => {
            if t < 0.5 {
                2.0 * b * t
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - t)
            }
        }
        BlendMode::Difference => (b - t).abs(),
        BlendMode::Exclusion => b + t - 2.0 * b * t,
    }
}

#[inline]
fn rgb_to_ycbcr_bt709(rgb: [f32; 3]) -> [f32; 3] {
    let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let cb = (rgb[2] - y) / 1.8556;
    let cr = (rgb[0] - y) / 1.5748;
    [y, cb, cr]
}

#[inline]
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] * (1.0 - t) + b[0] * t,
        a[1] * (1.0 - t) + b[1] * t,
        a[2] * (1.0 - t) + b[2] * t,
        a[3] * (1.0 - t) + b[3] * t,
    ]
}

#[inline]
fn hash11(p: f32) -> f32 {
    let mut x = (p * 0.1031).fract();
    if x < 0.0 {
        x += 1.0;
    }
    x *= x + 33.33;
    x *= x + x;
    let r = x.fract();
    if r < 0.0 { r + 1.0 } else { r }
}

#[inline]
fn noise21(x: u32, y: u32, frame_idx: u32) -> f32 {
    let mut n = x
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(y.wrapping_mul(0x85eb_ca6b))
        .wrapping_add(frame_idx.wrapping_mul(0xc2b2_ae35));
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    (n as f32 / u32::MAX as f32) * 2.0 - 1.0
}

#[inline]
fn eval_mask_sdf(u: f32, v: f32, mask: &MaskParams, cos_r: f32, sin_r: f32) -> f32 {
    let dx = u - mask.center_x;
    let dy = v - mask.center_y;
    let rx = cos_r * dx + sin_r * dy;
    let ry = -sin_r * dx + cos_r * dy;
    let sx = mask.scale_x.max(1e-4);
    let sy = mask.scale_y.max(1e-4);

    match mask.mask_type {
        MaskType::None => -1.0,
        MaskType::Linear => ry,
        MaskType::Mirror => ry.abs() - sy,
        MaskType::Radial => ((rx / sx).hypot(ry / sy) - 1.0) * sx.min(sy),
        MaskType::Rect => {
            let cr = mask.corner_radius.min(sx.min(sy));
            let qx = rx.abs() - sx + cr;
            let qy = ry.abs() - sy + cr;
            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - cr
        }
        MaskType::Heart => {
            let sc = sx.min(sy);
            let px = (rx / sc).abs();
            let py = -(ry / sc) + 0.5;
            if py + px > 1.0 {
                (px - 0.25).hypot(py - 0.75) * sc - std::f32::consts::SQRT_2 * 0.25 * sc
            } else {
                let da = px * px + (py - 1.0) * (py - 1.0);
                let m = 0.5 * (px + py).max(0.0);
                let db = (px - m) * (px - m) + (py - m) * (py - m);
                let sign = if px >= py { 1.0 } else { -1.0 };
                da.min(db).sqrt() * sign * sc
            }
        }
        MaskType::Star => {
            let sc = sx.min(sy);
            let k1 = (0.809_017_f32, -0.587_785_25_f32);
            let k2 = (-k1.0, k1.1);
            let mut px = (rx / sc).abs();
            let mut py = -(ry / sc);
            let d1 = (k1.0 * px + k1.1 * py).max(0.0);
            px -= 2.0 * d1 * k1.0;
            py -= 2.0 * d1 * k1.1;
            let d2 = (k2.0 * px + k2.1 * py).max(0.0);
            px -= 2.0 * d2 * k2.0;
            py -= 2.0 * d2 * k2.1;
            px = px.abs();
            py -= 0.85;
            let ba = (0.45 * -k1.1, 0.45 * k1.0 - 1.0);
            let h = ((px * ba.0 + py * ba.1) / (ba.0 * ba.0 + ba.1 * ba.1).max(1e-6)).clamp(0.0, 0.85);
            let dist = (px - ba.0 * h).hypot(py - ba.1 * h);
            let sign = if py * ba.0 - px * ba.1 >= 0.0 { 1.0 } else { -1.0 };
            dist * sign * sc
        }
    }
}

/// Replace non-finite floats (`NaN`, `±inf`) with `fallback` before uploading to GPU uniforms.
#[inline]
pub fn sanitize_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// Build the 16-byte aligned `TransformUniform` matching `transform_crop.wgsl`.
pub fn build_transform_uniform(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    transform: &TransformParams,
    bg: &CanvasBg,
) -> TransformUniform {
    let src_aspect = sanitize_f32(src_w as f32 / src_h.max(1) as f32, 1.0).max(1e-4);
    let dst_aspect = sanitize_f32(dst_w as f32 / dst_h.max(1) as f32, 1.0).max(1e-4);

    let fit_scale = match transform.fit_mode {
        1 => (dst_aspect / src_aspect).max(1.0), // cover
        2 => 1.0,                                // stretch handled below
        _ => (dst_aspect / src_aspect).min(1.0), // contain
    };

    let raw_sx = sanitize_f32(transform.scale_x, 1.0).max(1e-4);
    let raw_sy = sanitize_f32(transform.scale_y, 1.0).max(1e-4);
    let mut sx = raw_sx * fit_scale;
    let mut sy = raw_sy * fit_scale;
    if transform.fit_mode == 2 {
        sx = raw_sx * (dst_aspect / src_aspect);
        sy = raw_sy;
    }

    let rot = sanitize_f32(transform.rotation_rad, 0.0);
    let c = rot.cos();
    let s = rot.sin();
    let inv_mat = [
        sanitize_f32(c / sx, 1.0),
        sanitize_f32(s / sx, 0.0),
        sanitize_f32(-s / sy, 0.0),
        sanitize_f32(c / sy, 1.0),
    ];

    let sanitize_rgba = |col: [f32; 4], def_a: f32| -> [f32; 4] {
        [
            sanitize_f32(col[0], 0.0),
            sanitize_f32(col[1], 0.0),
            sanitize_f32(col[2], 0.0),
            sanitize_f32(col[3], def_a),
        ]
    };

    let (bg_mode, bg_a, bg_b) = match *bg {
        CanvasBg::Solid(col) => (0.0, sanitize_rgba(col, 1.0), [0.0; 4]),
        CanvasBg::Gradient { top, bottom } => {
            (1.0, sanitize_rgba(top, 1.0), sanitize_rgba(bottom, 1.0))
        }
        CanvasBg::BlurSource { .. } => (2.0, [0.0, 0.0, 0.0, 1.0], [0.0; 4]),
    };

    TransformUniform {
        inv_mat,
        translate_flags: [
            sanitize_f32(transform.translate_x, 0.0),
            sanitize_f32(transform.translate_y, 0.0),
            if transform.mirror_x { -1.0 } else { 1.0 },
            if transform.flip_y { -1.0 } else { 1.0 },
        ],
        crop: [
            sanitize_f32(transform.crop.left, 0.0).clamp(0.0, 1.0),
            sanitize_f32(transform.crop.top, 0.0).clamp(0.0, 1.0),
            sanitize_f32(transform.crop.right, 1.0).clamp(0.0, 1.0),
            sanitize_f32(transform.crop.bottom, 1.0).clamp(0.0, 1.0),
        ],
        meta: [
            src_aspect,
            dst_aspect,
            sanitize_f32(transform.opacity, 1.0).clamp(0.0, 1.0),
            bg_mode,
        ],
        bg_color_a: bg_a,
        bg_color_b: bg_b,
    }
}

/// Build the 16-byte aligned `ColorGradeUniform` matching `color_grade.wgsl` (default 1:1 aspect).
pub fn build_color_grade_uniform(
    grade: &ColorGradeParams,
    curves_enabled: bool,
    lut_size: usize,
) -> ColorGradeUniform {
    build_color_grade_uniform_with_aspect(grade, curves_enabled, lut_size, 1.0)
}

/// Build the 16-byte aligned `ColorGradeUniform` with explicit frame `aspect_ratio` (`width / height`).
pub fn build_color_grade_uniform_with_aspect(
    grade: &ColorGradeParams,
    curves_enabled: bool,
    lut_size: usize,
    aspect_ratio: f32,
) -> ColorGradeUniform {
    let mut hsl_hue = [[0.0f32; 4]; 2];
    let mut hsl_sat = [[0.0f32; 4]; 2];
    let mut hsl_lum = [[0.0f32; 4]; 2];
    for (i, ch) in grade.hsl.channels.iter().enumerate() {
        hsl_hue[i / 4][i % 4] = sanitize_f32(ch.hue, 0.0);
        hsl_sat[i / 4][i % 4] = sanitize_f32(ch.saturation, 0.0);
        hsl_lum[i / 4][i % 4] = sanitize_f32(ch.luminance, 0.0);
    }

    let aspect = sanitize_f32(aspect_ratio, 1.0).clamp(0.25, 4.0);

    ColorGradeUniform {
        adjust0: [
            sanitize_f32(grade.adjust.exposure, 0.0),
            sanitize_f32(grade.adjust.contrast, 0.0),
            sanitize_f32(grade.adjust.brightness, 0.0),
            sanitize_f32(grade.adjust.saturation, 0.0),
        ],
        adjust1: [
            sanitize_f32(grade.adjust.vibrance, 0.0),
            sanitize_f32(grade.adjust.temperature, 0.0),
            sanitize_f32(grade.adjust.tint, 0.0),
            sanitize_f32(grade.adjust.highlights, 0.0),
        ],
        adjust2: [
            sanitize_f32(grade.adjust.shadows, 0.0),
            sanitize_f32(grade.adjust.fade, 0.0),
            sanitize_f32(grade.adjust.vignette, 0.0),
            sanitize_f32(grade.adjust.grain, 0.0),
        ],
        flags: [
            sanitize_f32(grade.lut_intensity, 0.0).clamp(0.0, 1.0),
            if grade.lut_enabled { 1.0 } else { 0.0 },
            if grade.bypass { 1.0 } else { 0.0 },
            grade.frame_index as f32,
        ],
        flags2: [
            if curves_enabled { 1.0 } else { 0.0 },
            if grade.hsl.is_identity() { 0.0 } else { 1.0 },
            (lut_size.max(2)) as f32,
            aspect,
        ],
        hsl_hue,
        hsl_sat,
        hsl_lum,
    }
}

/// Build the 16-byte aligned `MaskChromaUniform` matching `mask_chromakey.wgsl` (neutral cutout params).
pub fn build_mask_chroma_uniform(
    mask: &MaskParams,
    chroma: &ChromaKeyParams,
    auto_cutout: bool,
) -> MaskChromaUniform {
    let cutout = CutoutRenderParams {
        enabled: auto_cutout,
        feather: 0.0,
        expand: 0.0,
        invert: false,
    };
    build_mask_chroma_uniform_with_cutout(mask, chroma, &cutout, 512, 512)
}

/// Build `MaskChromaUniform` with full Auto Cutout feather/expand/invert and mask dimensions.
pub fn build_mask_chroma_uniform_with_cutout(
    mask: &MaskParams,
    chroma: &ChromaKeyParams,
    cutout: &CutoutRenderParams,
    cutout_width: u32,
    cutout_height: u32,
) -> MaskChromaUniform {
    let rot = sanitize_f32(mask.rotation_rad, 0.0);
    MaskChromaUniform {
        mask_meta: [
            mask.mask_type as u32 as f32,
            if mask.invert { 1.0 } else { 0.0 },
            sanitize_f32(mask.feather, 0.05).clamp(0.0, 1.0),
            sanitize_f32(mask.corner_radius, 0.05).clamp(0.0, 1.0),
        ],
        mask_rect: [
            sanitize_f32(mask.center_x, 0.5),
            sanitize_f32(mask.center_y, 0.5),
            sanitize_f32(mask.scale_x, 0.4).max(1e-4),
            sanitize_f32(mask.scale_y, 0.4).max(1e-4),
        ],
        mask_rot: [
            rot.cos(),
            rot.sin(),
            1.0 / cutout_width.max(1) as f32,
            1.0 / cutout_height.max(1) as f32,
        ],
        chroma_color: [
            sanitize_f32(chroma.key_color_srgb[0], 0.0).clamp(0.0, 1.0),
            sanitize_f32(chroma.key_color_srgb[1], 1.0).clamp(0.0, 1.0),
            sanitize_f32(chroma.key_color_srgb[2], 0.0).clamp(0.0, 1.0),
            if chroma.enabled { 1.0 } else { 0.0 },
        ],
        chroma_params: [
            sanitize_f32(chroma.intensity, 0.25).clamp(0.0, 1.0),
            sanitize_f32(chroma.smooth, 0.1).clamp(0.0, 1.0),
            sanitize_f32(chroma.spill, 0.5).clamp(0.0, 1.0),
            0.0,
        ],
        cutout_params: [
            if cutout.enabled { 1.0 } else { 0.0 },
            sanitize_f32(cutout.feather, 0.0).clamp(0.0, 1.0),
            sanitize_f32(cutout.expand, 0.0).clamp(-1.0, 1.0),
            if cutout.invert { 1.0 } else { 0.0 },
        ],
    }
}

/// Build `YuvUniform` matching `yuv_to_linear.wgsl`.
pub fn build_yuv_uniform(frame: &YuvFrame) -> YuvUniform {
    YuvUniform {
        format: match frame.format {
            YuvFormat::Nv12 => 0,
            YuvFormat::I420 => 1,
        },
        color_space: match frame.color_space {
            ColorSpace::Bt709 => 0,
            ColorSpace::Bt601 => 1,
        },
        full_range: if frame.full_range { 1 } else { 0 },
        _pad: 0,
    }
}

/// Build `SharpenFxUniform` matching `sharpen_fx.wgsl`.
pub fn build_sharpen_fx_uniform(
    sharpen: f32,
    fx: &FxParams,
    width: u32,
    height: u32,
) -> SharpenFxUniform {
    SharpenFxUniform {
        params0: [
            sanitize_f32(sharpen, 0.0).clamp(0.0, 2.0),
            fx.fx_type as u32 as f32,
            sanitize_f32(fx.intensity, 0.0).clamp(0.0, 1.0),
            sanitize_f32(fx.speed, 1.0).max(0.05),
        ],
        params1: [
            sanitize_f32(fx.time_sec, 0.0),
            fx.frame_index as f32,
            1.0 / width.max(1) as f32,
            1.0 / height.max(1) as f32,
        ],
    }
}

/// Build `TransitionCompositeUniform` matching `transition_composite.wgsl`.
pub fn build_composite_uniform(
    is_transition: bool,
    blend_mode: BlendMode,
    transition: &TransitionParams,
    overlay_opacity: f32,
    width: u32,
    height: u32,
) -> TransitionCompositeUniform {
    TransitionCompositeUniform {
        params0: [
            if is_transition { 1.0 } else { 0.0 },
            blend_mode as u32 as f32,
            transition.transition_type as u32 as f32,
            sanitize_f32(transition.progress, 0.0).clamp(0.0, 1.0),
        ],
        params1: [
            sanitize_f32(transition.direction_rad, 0.0),
            sanitize_f32(overlay_opacity, 1.0).clamp(0.0, 1.0),
            1.0 / width.max(1) as f32,
            1.0 / height.max(1) as f32,
        ],
    }
}

/// Alias for [`build_composite_uniform`] matching uniform struct naming.
#[inline]
pub fn build_transition_composite_uniform(
    is_transition: bool,
    blend_mode: BlendMode,
    transition: &TransitionParams,
    overlay_opacity: f32,
    width: u32,
    height: u32,
) -> TransitionCompositeUniform {
    build_composite_uniform(is_transition, blend_mode, transition, overlay_opacity, width, height)
}

/// Build `TextOverlayUniform` matching `text_overlay.wgsl`.
pub fn build_text_overlay_uniform(
    opacity: f32,
    shadow_enabled: bool,
    offset_uv: [f32; 2],
    shadow_color: [f32; 4],
) -> TextOverlayUniform {
    TextOverlayUniform {
        params0: [
            sanitize_f32(opacity, 1.0).clamp(0.0, 1.0),
            if shadow_enabled { 1.0 } else { 0.0 },
            sanitize_f32(offset_uv[0], 0.0),
            sanitize_f32(offset_uv[1], 0.0),
        ],
        shadow_color: [
            sanitize_f32(shadow_color[0], 0.0),
            sanitize_f32(shadow_color[1], 0.0),
            sanitize_f32(shadow_color[2], 0.0),
            sanitize_f32(shadow_color[3], 1.0),
        ],
    }
}

// ---------------------------------------------------------------------------
// wgpu 24 GPU Multi-Pass RenderGraph (Rgba16Float intermediates)
// ---------------------------------------------------------------------------

/// Intermediate target texture format used uniformly for preview and export.
pub const INTERMEDIATE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Multi-pass GPU `RenderGraph` backed by `wgpu` 24 and all 7 embedded WGSL shaders.
pub struct RenderGraph {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    sampler_linear: wgpu::Sampler,
    yuv_pipeline: wgpu::RenderPipeline,
    transform_pipeline: wgpu::RenderPipeline,
    mask_chroma_pipeline: wgpu::RenderPipeline,
    color_grade_pipeline: wgpu::RenderPipeline,
    sharpen_fx_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    text_overlay_pipeline: wgpu::RenderPipeline,
    identity_curves_tex: wgpu::Texture,
    identity_lut3d_tex: wgpu::Texture,
}

impl RenderGraph {
    /// Attempt to initialize a headless `wgpu` device and compile all 7 render pipelines.
    ///
    /// Returns `Err(RenderError::NoGpuAdapter)` when running on CI hosts without GPU/software ICD.
    pub fn new_headless() -> Result<Self, RenderError> {
        let instance = wgpu::Instance::default();
        let adapter = poll_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            poll_future(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
        .ok_or(RenderError::NoGpuAdapter)?;

        let (device, queue) = poll_future(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("kadr_render_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| RenderError::GpuDevice(e.to_string()))?;

        Ok(Self::from_device(device, queue))
    }

    /// Build a `RenderGraph` on an existing `wgpu::Device` / `wgpu::Queue`.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kadr_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let yuv_pipeline = create_fullscreen_pipeline(&device, "yuv_to_linear", YUV_TO_LINEAR_WGSL);
        let transform_pipeline =
            create_fullscreen_pipeline(&device, "transform_crop", TRANSFORM_CROP_WGSL);
        let mask_chroma_pipeline =
            create_fullscreen_pipeline(&device, "mask_chromakey", MASK_CHROMAKEY_WGSL);
        let color_grade_pipeline =
            create_fullscreen_pipeline(&device, "color_grade", COLOR_GRADE_WGSL);
        let sharpen_fx_pipeline =
            create_fullscreen_pipeline(&device, "sharpen_fx", SHARPEN_FX_WGSL);
        let composite_pipeline =
            create_fullscreen_pipeline(&device, "transition_composite", TRANSITION_COMPOSITE_WGSL);
        let text_overlay_pipeline =
            create_fullscreen_pipeline(&device, "text_overlay", TEXT_OVERLAY_WGSL);

        let identity_curves = RgbCurvesLut::default();
        let identity_curves_tex = create_curves_texture(&device, &queue, &identity_curves);
        let identity_lut = Lut3D::generate_17("Identity 17", |rgb| rgb);
        let identity_lut3d_tex = create_lut3d_texture(&device, &queue, &identity_lut);

        Self {
            device,
            queue,
            sampler_linear,
            yuv_pipeline,
            transform_pipeline,
            mask_chroma_pipeline,
            color_grade_pipeline,
            sharpen_fx_pipeline,
            composite_pipeline,
            text_overlay_pipeline,
            identity_curves_tex,
            identity_lut3d_tex,
        }
    }

    /// Create an `Rgba16Float` intermediate render target texture.
    pub fn create_intermediate_texture(&self, label: &str, width: u32, height: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: INTERMEDIATE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    /// Run a single color-grade pass into a new `Rgba16Float` target texture (1:1 aspect fallback).
    pub fn pass_color_grade(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        grade: &ColorGradeParams,
        curves: Option<&RgbCurvesLut>,
        lut3d: Option<&Lut3D>,
    ) {
        self.pass_color_grade_with_aspect(encoder, src_view, dst_view, grade, curves, lut3d, 1.0);
    }

    /// Run a single color-grade pass with explicit frame `aspect_ratio` for elliptical vignette parity.
    #[allow(clippy::too_many_arguments)]
    pub fn pass_color_grade_with_aspect(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        grade: &ColorGradeParams,
        curves: Option<&RgbCurvesLut>,
        lut3d: Option<&Lut3D>,
        aspect_ratio: f32,
    ) {
        let custom_curves = curves.map(|c| create_curves_texture(&self.device, &self.queue, c));
        let custom_lut = lut3d.map(|l| create_lut3d_texture(&self.device, &self.queue, l));

        let curves_tex = custom_curves.as_ref().unwrap_or(&self.identity_curves_tex);
        let lut_tex = custom_lut.as_ref().unwrap_or(&self.identity_lut3d_tex);
        let curves_enabled = curves.map(|c| !c.is_identity).unwrap_or(false);
        let lut_size = lut3d.map(|l| l.size).unwrap_or(17);

        let uniform =
            build_color_grade_uniform_with_aspect(grade, curves_enabled, lut_size, aspect_ratio);
        let ubuf = create_uniform_buffer(&self.device, "color_grade_u", bytemuck::bytes_of(&uniform));

        let curves_view = curves_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("color_grade_bg"),
            layout: &self.color_grade_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&curves_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });

        run_fullscreen_pass(encoder, "color_grade_pass", &self.color_grade_pipeline, &bg, dst_view);
    }

    /// Run the YUV (`NV12`/`I420`) -> Linear RGB pass into an `Rgba16Float` target.
    pub fn pass_yuv_to_linear(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        y_view: &wgpu::TextureView,
        u_view: &wgpu::TextureView,
        v_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &YuvUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "yuv_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv_bg"),
            layout: &self.yuv_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(y_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(u_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(v_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 4, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "yuv_to_linear_pass", &self.yuv_pipeline, &bg, dst_view);
    }

    /// Run the TRS transform / rotate / mirror / flip / crop / canvas background pass.
    pub fn pass_transform_crop(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &TransformUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "transform_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("transform_bg"),
            layout: &self.transform_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 2, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "transform_crop_pass", &self.transform_pipeline, &bg, dst_view);
    }

    /// Run the SDF mask + YCbCr chroma key + optional auto-cutout alpha pass.
    pub fn pass_mask_chromakey(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        cutout_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &MaskChromaUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "mask_chroma_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mask_chroma_bg"),
            layout: &self.mask_chroma_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(cutout_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 3, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "mask_chromakey_pass", &self.mask_chroma_pipeline, &bg, dst_view);
    }

    /// Run the Unsharp Mask + visual FX pass.
    pub fn pass_sharpen_fx(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &SharpenFxUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "sharpen_fx_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sharpen_fx_bg"),
            layout: &self.sharpen_fx_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 2, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "sharpen_fx_pass", &self.sharpen_fx_pipeline, &bg, dst_view);
    }

    /// Run the transition / 11-mode blend compositor pass.
    pub fn pass_composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        a_view: &wgpu::TextureView,
        b_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &TransitionCompositeUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "composite_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite_bg"),
            layout: &self.composite_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 3, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "composite_pass", &self.composite_pipeline, &bg, dst_view);
    }

    /// Run the text/sticker overlay alpha compositing pass with optional drop shadow.
    pub fn pass_text_overlay(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        base_view: &wgpu::TextureView,
        overlay_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        uniform: &TextOverlayUniform,
    ) {
        let ubuf = create_uniform_buffer(&self.device, "text_overlay_u", bytemuck::bytes_of(uniform));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("text_overlay_bg"),
            layout: &self.text_overlay_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(base_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(overlay_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler_linear) },
                wgpu::BindGroupEntry { binding: 3, resource: ubuf.as_entire_binding() },
            ],
        });
        run_fullscreen_pass(encoder, "text_overlay_pass", &self.text_overlay_pipeline, &bg, dst_view);
    }

    /// Reference accessor ensuring every compiled pipeline stays live and inspectable.
    pub fn pipelines(&self) -> [&wgpu::RenderPipeline; 7] {
        [
            &self.yuv_pipeline,
            &self.transform_pipeline,
            &self.mask_chroma_pipeline,
            &self.color_grade_pipeline,
            &self.sharpen_fx_pipeline,
            &self.composite_pipeline,
            &self.text_overlay_pipeline,
        ]
    }
}

fn create_fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    wgsl_source: &str,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl_source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: INTERMEDIATE_FORMAT,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

fn run_fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
    target_view: &wgpu::TextureView,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target_view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

fn create_uniform_buffer(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let aligned_len = (bytes.len().max(16) + 15) & !15;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: aligned_len as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: true,
    });
    {
        let mut view = buf.slice(..).get_mapped_range_mut();
        view[..bytes.len()].copy_from_slice(bytes);
    }
    buf.unmap();
    buf
}

fn create_curves_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    curves: &RgbCurvesLut,
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: CURVE_LUT_SIZE as u32,
        height: 1,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kadr_curves_lut1d"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes = curves.to_rgba16f_bytes();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some((CURVE_LUT_SIZE * 8) as u32),
            rows_per_image: Some(1),
        },
        size,
    );
    tex
}

fn create_lut3d_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    lut: &Lut3D,
) -> wgpu::Texture {
    let dim = lut.size as u32;
    let size = wgpu::Extent3d {
        width: dim,
        height: dim,
        depth_or_array_layers: dim,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("kadr_lut3d"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes = lut.to_rgba16f_bytes();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(dim * 8),
            rows_per_image: Some(dim),
        },
        size,
    );
    tex
}

/// Minimal synchronous future executor for `wgpu` adapter/device initialization (no extra deps).
fn poll_future<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    fn noop(_: *const ()) {}
    fn clone(p: *const ()) -> RawWaker {
        RawWaker::new(p, &VTABLE)
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    let raw = RawWaker::new(std::ptr::null(), &VTABLE);
    let waker = unsafe { Waker::from_raw(raw) };
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(future);
    loop {
        if let Poll::Ready(val) = fut.as_mut().poll(&mut cx) {
            return val;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod zero_dim_tests {
    use super::*;

    #[test]
    fn zero_dimension_render_passes_do_not_panic() {
        let empty = RgbaImageF32::new(0, 0);
        let src = RgbaImageF32::new(4, 4);

        let rendered = SoftwareReferenceRenderer::render_single_clip_frame(
            &src,
            0,
            0,
            &TransformParams::default(),
            &CanvasBg::default(),
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &ColorGradeParams::default(),
            None,
            &FxParams::default(),
            &[],
        )
        .expect("0x0 render_single_clip_frame must not panic");
        assert_eq!(rendered.image.width, 0);
        assert_eq!(rendered.image.height, 0);

        let blended = SoftwareReferenceRenderer::composite_blend(
            &empty,
            &src,
            BlendMode::Normal,
            f32::NAN,
        );
        assert_eq!(blended.width, 0);

        let trans = SoftwareReferenceRenderer::render_transition(
            &empty,
            &empty,
            &TransitionParams {
                transition_type: TransitionType::Dissolve,
                progress: f32::NAN,
                direction_rad: 0.0,
            },
        );
        assert_eq!(trans.width, 0);

        let fx_out = SoftwareReferenceRenderer::apply_sharpen_and_fx(
            &src,
            f32::NAN,
            &FxParams {
                fx_type: FxType::Shake,
                intensity: f32::NAN,
                time_sec: f32::NAN,
                speed: f32::NAN,
                frame_index: 0,
            },
        );
        assert!(fx_out.pixels.iter().all(|p| p.iter().all(|c| c.is_finite())));
        assert!(src.sample_bilinear(f32::NAN, f32::INFINITY).iter().all(|c| c.is_finite()));
    }
}
