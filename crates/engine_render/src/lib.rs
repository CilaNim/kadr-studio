//! `engine_render` — Kadr Studio GPU (`wgpu` 24 / WGSL) and software reference renderer.
//!
//! All 7 WGSL shaders are embedded with `include_str!` and validated via `naga`.
//! Both interactive preview and final export share the exact same color math and
//! `Rgba16Float` intermediate representation.

pub mod curves;
pub mod error;
pub mod half;
pub mod hsl;
pub mod lut3d;
pub mod params;
pub mod pipeline;
pub mod shaders;
pub mod text;

// Convenient top-level re-exports
pub use curves::{
    compute_histogram_linear, compute_histogram_rgba8, MonotoneSpline, RgbCurvesLut,
    CURVE_LUT_SIZE, MAX_CURVE_POINTS, MIN_CURVE_POINTS,
};
pub use error::RenderError;
pub use half::{f16_to_f32, f32_to_f16, pack_rgba16f};
pub use hsl::{
    apply_bradford_white_balance, apply_hsl_8ch, frame_grain_noise, grade_pixel_linear,
    hsl_sector_weights, hsl_to_rgb, hue_distance_deg, linear_to_srgb, rec709_luma, rgb_to_hsl,
    skin_tone_mask, smoothstep, srgb_to_linear, HSL_CENTERS_DEG,
};
pub use lut3d::{builtin_lut_presets, load_builtin_lut, Lut3D, LutCategory, LutPresetInfo};
pub use params::{
    AdjustParams, BlendMode, CanvasBg, ChromaKeyParams, ColorGradeParams, ColorSpace, CropParams,
    CurvePoint, CutoutRenderParams, FxParams, FxType, Histogram256, HslChannelParams, HslConfig,
    MaskParams, MaskType, RgbCurves, RgbaImageF32, TextAnimation, TextBgPill, TextFill,
    TextOverlayParams, TextShadow, TextStroke, TransformParams, TransitionParams, TransitionType,
    YuvFormat, YuvFrame,
};
pub use pipeline::{
    blend_channel, build_color_grade_uniform, build_composite_uniform, build_mask_chroma_uniform,
    build_mask_chroma_uniform_with_cutout, build_sharpen_fx_uniform, build_text_overlay_uniform,
    build_transform_uniform, build_yuv_uniform, RenderGraph, RenderedFrame,
    SoftwareReferenceRenderer, INTERMEDIATE_FORMAT,
};
pub use shaders::{validate_all_shaders, validate_shader, ALL_SHADERS};
pub use text::{evaluate_text_animation, render_text_overlay, FontFace, TextAnimState};

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // 1. WGSL Shader Validation Tests (naga)
    // -----------------------------------------------------------------------

    #[test]
    fn all_embedded_wgsl_shaders_parse_and_validate() {
        for (name, src) in ALL_SHADERS {
            let res = validate_shader(name, src);
            assert!(
                res.is_ok(),
                "WGSL shader `{name}` failed validation: {:?}",
                res.err()
            );
        }
        assert!(validate_all_shaders().is_ok());
    }

    // -----------------------------------------------------------------------
    // 2. IEEE-754 Half-Float Tests
    // -----------------------------------------------------------------------

    #[test]
    fn half_float_roundtrip_accuracy() {
        let samples = [0.0f32, -0.0, 0.5, 1.0, -1.0, 0.18, 0.3333, 65504.0, 0.0001];
        for &s in &samples {
            let h = f32_to_f16(s);
            let back = f16_to_f32(h);
            assert!(
                (back - s).abs() <= s.abs().max(1.0) * 1e-3,
                "f16 roundtrip failed for {s}: got {back}"
            );
        }
    }

    // -----------------------------------------------------------------------
    // 3. Fritsch-Carlson Monotone Cubic Hermite Spline & Histogram Tests
    // -----------------------------------------------------------------------

    #[test]
    fn fritsch_carlson_monotonicity_no_overshoot() {
        // Steep step-like monotonic points that break naive Catmull-Rom splines.
        let pts = [
            CurvePoint::new(0.0, 0.0),
            CurvePoint::new(0.25, 0.02),
            CurvePoint::new(0.30, 0.90),
            CurvePoint::new(0.80, 0.95),
            CurvePoint::new(1.0, 1.0),
        ];
        let spline = MonotoneSpline::from_points(&pts).expect("valid points");

        let mut prev = -1.0f32;
        for i in 0..=200 {
            let x = i as f32 / 200.0;
            let y = spline.evaluate(x);
            assert!(
                (0.0..=1.0).contains(&y),
                "spline out of bounds at x={x}: y={y}"
            );
            assert!(
                y + 1e-5 >= prev,
                "monotonicity violated at x={x}: prev={prev}, y={y}"
            );
            prev = y;
        }
    }

    #[test]
    fn curves_validation_and_baking() {
        assert!(MonotoneSpline::from_points(&[CurvePoint::new(0.0, 0.0)]).is_err());
        let too_many: Vec<CurvePoint> = (0..17)
            .map(|i| CurvePoint::new(i as f32 / 16.0, i as f32 / 16.0))
            .collect();
        assert!(MonotoneSpline::from_points(&too_many).is_err());

        let lut = RgbCurvesLut::bake(&RgbCurves::default()).expect("identity curve");
        assert!(lut.is_identity);
        assert_eq!(lut.to_rgba16f_bytes().len(), CURVE_LUT_SIZE * 8);
        assert!((lut.sample_channel(0, 0.5) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn histogram_computes_exact_rgb_and_luma_bins() {
        // 4 pixels: pure red, pure green, pure blue, pure white
        let rgba: [u8; 16] = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let h = compute_histogram_rgba8(&rgba, 1);
        assert_eq!(h.r[255], 2);
        assert_eq!(h.r[0], 2);
        assert_eq!(h.g[255], 2);
        assert_eq!(h.b[255], 2);
        assert_eq!(h.luma[255], 1);
        assert_eq!(h.luma[54], 1); // 0.2126 * 255 ≈ 54
        assert_eq!(h.luma[182], 1); // 0.7152 * 255 ≈ 182
        assert_eq!(h.luma[18], 1); // 0.0722 * 255 ≈ 18
    }

    // -----------------------------------------------------------------------
    // 4. Adobe `.cube` 3D LUT Parser & Preset Tests
    // -----------------------------------------------------------------------

    fn build_identity_cube_string(size: usize) -> String {
        let mut s = format!("# Test LUT\nTITLE \"Identity {size}\"\nLUT_3D_SIZE {size}\n");
        let m = (size - 1) as f32;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    s.push_str(&format!("{:.6} {:.6} {:.6}\n", r as f32 / m, g as f32 / m, b as f32 / m));
                }
            }
        }
        s
    }

    #[test]
    fn cube_parser_supports_17_33_65() {
        for size in [17usize, 33, 65] {
            let cube = build_identity_cube_string(size);
            let lut = Lut3D::parse_cube(&cube).expect("valid cube");
            assert_eq!(lut.size, size);
            assert_eq!(lut.data.len(), size * size * size);
            let sampled = lut.sample_trilinear([0.37, 0.61, 0.83]);
            assert!((sampled[0] - 0.37).abs() < 1e-4);
            assert!((sampled[1] - 0.61).abs() < 1e-4);
            assert!((sampled[2] - 0.83).abs() < 1e-4);
        }
    }

    #[test]
    fn cube_parser_rejects_malformed_inputs() {
        assert!(Lut3D::parse_cube("TITLE \"No Size\"\n0 0 0\n").is_err());
        assert!(Lut3D::parse_cube("LUT_3D_SIZE 16\n").is_err());
        assert!(Lut3D::parse_cube("LUT_3D_SIZE 17\n0 0 0\n").is_err());
        assert!(Lut3D::parse_cube("LUT_1D_SIZE 256\n").is_err());
        assert!(Lut3D::parse_cube("LUT_3D_SIZE 17\nDOMAIN_MIN 1 0 0\nDOMAIN_MAX 0 1 1\n").is_err());
    }

    #[test]
    fn builtin_lut_presets_all_load_valid_17_cubes() {
        let presets = builtin_lut_presets();
        assert!(presets.len() >= 12);
        for info in presets {
            let lut = load_builtin_lut(&info.id).expect("preset must load");
            assert_eq!(lut.size, 17);
            assert_eq!(lut.to_rgba16f_bytes().len(), 17 * 17 * 17 * 8);
            assert_eq!(lut.to_rgba32f_bytes().len(), 17 * 17 * 17 * 16);
        }
    }

    // -----------------------------------------------------------------------
    // 5. HSL Smoothstep Wrap Continuity & Skin-Tone Protection
    // -----------------------------------------------------------------------

    #[test]
    fn hsl_sector_weights_wrap_smoothly_across_zero() {
        let w_359 = hsl_sector_weights(359.0);
        let w_0 = hsl_sector_weights(0.0);
        let w_1 = hsl_sector_weights(1.0);
        assert!((w_0[0] - 1.0).abs() < 1e-4);
        assert!((w_359[0] - w_1[0]).abs() < 0.05);
        assert!(w_359[0] > 0.99 && w_1[0] > 0.99);
    }

    #[test]
    fn vibrance_protects_skin_tones() {
        let skin = [0.76, 0.56, 0.44];
        let blue = [0.25, 0.45, 0.72];
        assert!(skin_tone_mask(skin) > 0.5);
        assert!(skin_tone_mask(blue) < 0.05);

        let mut grade = ColorGradeParams::default();
        grade.adjust.vibrance = 1.0;
        let curves = RgbCurvesLut::default();

        let skin_lin = [srgb_to_linear(skin[0]), srgb_to_linear(skin[1]), srgb_to_linear(skin[2])];
        let blue_lin = [srgb_to_linear(blue[0]), srgb_to_linear(blue[1]), srgb_to_linear(blue[2])];
        let skin_out = grade_pixel_linear(skin_lin, [0.5, 0.5], 0, 0, &grade, &curves, None);
        let blue_out = grade_pixel_linear(blue_lin, [0.5, 0.5], 0, 0, &grade, &curves, None);

        let skin_shift = (skin_out[0] - skin_lin[0]).abs() + (skin_out[2] - skin_lin[2]).abs();
        let blue_shift = (blue_out[0] - blue_lin[0]).abs() + (blue_out[2] - blue_lin[2]).abs();
        assert!(
            skin_shift < blue_shift,
            "skin should shift less than blue sky: skin={skin_shift}, blue={blue_shift}"
        );
    }

    // -----------------------------------------------------------------------
    // 6. End-to-End SoftwareReferenceRenderer Tests
    // -----------------------------------------------------------------------

    #[test]
    fn exposure_and_bypass_behave_accurately() {
        let mut img = RgbaImageF32::filled(8, 8, [0.25, 0.25, 0.25, 1.0]);
        let mut grade = ColorGradeParams::default();
        grade.adjust.exposure = 1.0; // +1 EV doubles linear light

        SoftwareReferenceRenderer::apply_color_grade(&mut img, &grade, None).unwrap();
        assert!((img.get(0, 0)[0] - 0.5).abs() < 1e-3);

        // Bypass leaves original pixels untouched.
        let mut img2 = RgbaImageF32::filled(8, 8, [0.25, 0.25, 0.25, 1.0]);
        grade.bypass = true;
        SoftwareReferenceRenderer::apply_color_grade(&mut img2, &grade, None).unwrap();
        assert!((img2.get(0, 0)[0] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn mask_and_chromakey_remove_expected_pixels() {
        let mut img = RgbaImageF32::filled(16, 16, [0.0, 1.0, 0.0, 1.0]); // pure green
        let mask = MaskParams {
            mask_type: MaskType::Radial,
            center_x: 0.5,
            center_y: 0.5,
            scale_x: 0.3,
            scale_y: 0.3,
            feather: 0.02,
            ..Default::default()
        };
        let chroma = ChromaKeyParams::default();
        SoftwareReferenceRenderer::apply_mask_and_chromakey(&mut img, &mask, &chroma, None);
        assert!(img.get(8, 8)[3] > 0.9); // inside circle
        assert!(img.get(0, 0)[3] < 0.05); // outside circle

        // Enable chroma key against green background.
        let chroma_on = ChromaKeyParams {
            enabled: true,
            key_color_srgb: [0.0, 1.0, 0.0],
            intensity: 0.25,
            smooth: 0.1,
            spill: 0.5,
        };
        let mut green = RgbaImageF32::filled(8, 8, [0.0, 1.0, 0.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_and_chromakey(
            &mut green,
            &MaskParams::default(),
            &chroma_on,
            None,
        );
        assert!(green.get(4, 4)[3] < 0.05);
    }

    #[test]
    fn all_11_blend_modes_stay_bounded() {
        let modes = [
            BlendMode::Normal,
            BlendMode::Darken,
            BlendMode::Multiply,
            BlendMode::ColorBurn,
            BlendMode::Lighten,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::Difference,
            BlendMode::Exclusion,
        ];
        for mode in modes {
            for b in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    let out = blend_channel(b, t, mode);
                    assert!(
                        out.is_finite() && (0.0..=1.0).contains(&out),
                        "blend {mode:?}({b}, {t}) = {out}"
                    );
                }
            }
        }
        assert!((blend_channel(0.5, 0.5, BlendMode::Multiply) - 0.25).abs() < 1e-6);
        assert!((blend_channel(0.5, 0.5, BlendMode::Screen) - 0.75).abs() < 1e-6);
        assert!((blend_channel(0.8, 0.2, BlendMode::Difference) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn transitions_interpolate_between_a_and_b() {
        let a = RgbaImageF32::filled(8, 8, [1.0, 0.0, 0.0, 1.0]);
        let b = RgbaImageF32::filled(8, 8, [0.0, 0.0, 1.0, 1.0]);

        let dissolve = SoftwareReferenceRenderer::render_transition(
            &a,
            &b,
            &TransitionParams {
                transition_type: TransitionType::Dissolve,
                progress: 0.5,
                direction_rad: 0.0,
            },
        );
        let mid = dissolve.get(4, 4);
        assert!((mid[0] - 0.5).abs() < 1e-4 && (mid[2] - 0.5).abs() < 1e-4);

        let black = SoftwareReferenceRenderer::render_transition(
            &a,
            &b,
            &TransitionParams {
                transition_type: TransitionType::BlackFade,
                progress: 0.5,
                direction_rad: 0.0,
            },
        );
        assert!(black.get(4, 4)[0] < 1e-4 && black.get(4, 4)[2] < 1e-4);
    }

    #[test]
    fn text_overlay_renders_cyrillic_and_animations() {
        let font = FontFace::fallback();
        let params = TextOverlayParams {
            text: String::from("КАДР 4K"),
            font_size_px: 21.0,
            background: Some(TextBgPill {
                color: [0.05, 0.05, 0.05, 0.8],
                padding_x: 8.0,
                padding_y: 4.0,
                corner_radius: 4.0,
            }),
            stroke: Some(TextStroke {
                color: [0.0, 0.0, 0.0, 1.0],
                width_px: 1.0,
            }),
            anim_in: TextAnimation::Typewriter,
            anim_in_duration_sec: 1.0,
            local_time_sec: 0.5,
            ..Default::default()
        };
        let anim = evaluate_text_animation(&params);
        assert!(anim.visible_chars > 0 && anim.visible_chars < params.text.chars().count());

        let img = render_text_overlay(160, 64, &params, &font);
        let non_empty = img.pixels.iter().filter(|p| p[3] > 0.1).count();
        assert!(non_empty > 50, "expected rendered glyphs and pill pixels");
    }

    #[test]
    fn uniform_structs_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<params::YuvUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::TransformUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::MaskChromaUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::ColorGradeUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::SharpenFxUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::TransitionCompositeUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::TextOverlayUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<params::MaskChromaUniform>(), 96);
    }

    #[test]
    fn auto_cutout_feather_expand_invert_behave_accurately() {
        // 16x16 mask with a centered 6x6 opaque square (x in 5..11, y in 5..11)
        let mut mask = vec![0.0f32; 16 * 16];
        for y in 5..11 {
            for x in 5..11 {
                mask[y * 16 + x] = 1.0;
            }
        }
        let sum_alpha = |img: &RgbaImageF32| -> f32 { img.pixels.iter().map(|p| p[3]).sum() };

        let mut neutral = RgbaImageF32::filled(16, 16, [1.0, 1.0, 1.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut neutral,
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &CutoutRenderParams {
                enabled: true,
                feather: 0.0,
                expand: 0.0,
                invert: false,
            },
            Some(&mask),
        );
        let base_area = sum_alpha(&neutral);
        assert!((base_area - 36.0).abs() < 1e-3);

        // Expand > 0 grows opaque area
        let mut expanded = RgbaImageF32::filled(16, 16, [1.0, 1.0, 1.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut expanded,
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &CutoutRenderParams {
                enabled: true,
                feather: 0.0,
                expand: 0.5,
                invert: false,
            },
            Some(&mask),
        );
        assert!(sum_alpha(&expanded) > base_area);

        // Expand < 0 shrinks opaque area
        let mut eroded = RgbaImageF32::filled(16, 16, [1.0, 1.0, 1.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut eroded,
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &CutoutRenderParams {
                enabled: true,
                feather: 0.0,
                expand: -0.5,
                invert: false,
            },
            Some(&mask),
        );
        assert!(sum_alpha(&eroded) < base_area);

        // Feather softens edge into intermediate values (0 < a < 1)
        let mut feathered = RgbaImageF32::filled(16, 16, [1.0, 1.0, 1.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut feathered,
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &CutoutRenderParams {
                enabled: true,
                feather: 0.8,
                expand: 0.0,
                invert: false,
            },
            Some(&mask),
        );
        let soft_px = feathered
            .pixels
            .iter()
            .filter(|p| p[3] > 0.05 && p[3] < 0.95)
            .count();
        assert!(soft_px > 0, "expected feathered intermediate alpha pixels");

        // Invert flips 0 <-> 1
        let mut inverted = RgbaImageF32::filled(16, 16, [1.0, 1.0, 1.0, 1.0]);
        SoftwareReferenceRenderer::apply_mask_chromakey_cutout(
            &mut inverted,
            &MaskParams::default(),
            &ChromaKeyParams::default(),
            &CutoutRenderParams {
                enabled: true,
                feather: 0.0,
                expand: 0.0,
                invert: true,
            },
            Some(&mask),
        );
        assert!((sum_alpha(&inverted) - (256.0 - 36.0)).abs() < 1e-3);
    }

    #[test]
    fn all_13_transitions_and_12_fx_render_finitely() {
        let a = RgbaImageF32::filled(16, 16, [0.9, 0.2, 0.1, 1.0]);
        let b = RgbaImageF32::filled(16, 16, [0.1, 0.4, 0.9, 1.0]);

        let transitions = [
            TransitionType::Dissolve,
            TransitionType::BlackFade,
            TransitionType::WhiteFade,
            TransitionType::ZoomIn,
            TransitionType::ZoomOut,
            TransitionType::Slide,
            TransitionType::Wipe,
            TransitionType::Blur,
            TransitionType::Glitch,
            TransitionType::Shake,
            TransitionType::Spin,
            TransitionType::RadialWipe,
            TransitionType::CrossZoom,
        ];
        for tt in transitions {
            let out = SoftwareReferenceRenderer::render_transition(
                &a,
                &b,
                &TransitionParams {
                    transition_type: tt,
                    progress: 0.5,
                    direction_rad: 0.0,
                },
            );
            assert!(
                out.pixels.iter().all(|p| p.iter().all(|c| c.is_finite())),
                "non-finite output for transition {tt:?}"
            );
        }

        // RadialWipe at 0.5 should show B on right half and A on left half.
        let rw = SoftwareReferenceRenderer::render_transition(
            &a,
            &b,
            &TransitionParams {
                transition_type: TransitionType::RadialWipe,
                progress: 0.5,
                direction_rad: 0.0,
            },
        );
        assert!(rw.get(12, 8)[2] > rw.get(4, 8)[2], "RadialWipe clock sweep mismatch");

        let fx_list = [
            FxType::Glitch,
            FxType::ChromaticAberration,
            FxType::Vhs,
            FxType::FilmGrain,
            FxType::Flash,
            FxType::Blur,
            FxType::ZoomPulse,
            FxType::Shake,
            FxType::Halation,
            FxType::PrismSplit,
            FxType::VignettePulse,
            FxType::RetroScanlines,
        ];
        for fx_type in fx_list {
            let out = SoftwareReferenceRenderer::apply_sharpen_and_fx(
                &a,
                0.2,
                &FxParams {
                    fx_type,
                    intensity: 0.7,
                    speed: 1.0,
                    time_sec: 0.25,
                    frame_index: 7,
                },
            );
            assert!(
                out.pixels.iter().all(|p| p.iter().all(|c| c.is_finite())),
                "non-finite output for FX {fx_type:?}"
            );
        }

        // Halation must brighten bright warm highlights.
        let bright = RgbaImageF32::filled(16, 16, [0.95, 0.95, 0.95, 1.0]);
        let hal = SoftwareReferenceRenderer::apply_sharpen_and_fx(
            &bright,
            0.0,
            &FxParams {
                fx_type: FxType::Halation,
                intensity: 0.8,
                ..Default::default()
            },
        );
        assert!(hal.get(8, 8)[0] > hal.get(8, 8)[2], "Halation should glow warm red/orange");
    }
}
