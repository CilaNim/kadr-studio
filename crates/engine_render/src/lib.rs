//! `engine_render` — Kadr Studio GPU (`wgpu` 24 / WGSL) and software reference renderer.
//!
//! All 7 WGSL shaders are embedded with `include_str!` and validated via `naga`.
//! Both interactive preview and final export share the exact same color math and
//! `Rgba16Float` intermediate representation.

pub mod curves;
pub mod error;
pub mod half;
pub mod hsl;
pub mod lifecycle;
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
pub use lifecycle::{
    pack_strided_rgba_for_wgpu, FrameHoldController, SurfaceErrorKind, SurfaceRecoveryAction,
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
    blend_channel, build_color_grade_uniform, build_color_grade_uniform_with_aspect,
    build_composite_uniform, build_mask_chroma_uniform, build_mask_chroma_uniform_with_cutout,
    build_sharpen_fx_uniform, build_text_overlay_uniform, build_transform_uniform,
    build_transition_composite_uniform, build_yuv_uniform, sanitize_f32, RenderGraph,
    RenderedFrame, SoftwareReferenceRenderer, INTERMEDIATE_FORMAT,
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
        let skin_out = grade_pixel_linear(skin_lin, [0.5, 0.5], 0, 0, 1.0, &grade, &curves, None);
        let blue_out = grade_pixel_linear(blue_lin, [0.5, 0.5], 0, 0, 1.0, &grade, &curves, None);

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
        let bright = RgbaImageF32::filled(16, 16, [0.75, 0.75, 0.75, 1.0]);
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

    #[test]
    fn default_zero_adjust_is_identity() {
        let grade = ColorGradeParams::default();
        let curves = RgbCurvesLut::default();
        let samples = [
            [0.0, 0.0, 0.0],
            [0.05, 0.12, 0.2],
            [0.18, 0.18, 0.18],
            [0.42, 0.65, 0.31],
            [0.85, 0.72, 0.91],
            [1.0, 1.0, 1.0],
        ];
        for &rgb in &samples {
            let out = grade_pixel_linear(rgb, [0.3, 0.7], 5, 9, 16.0 / 9.0, &grade, &curves, None);
            for ch in 0..3 {
                assert!(
                    (out[ch] - rgb[ch]).abs() < 1e-4,
                    "zero-adjust identity mismatch for {rgb:?}: out={out:?}"
                );
            }
        }
    }

    #[test]
    fn shadows_and_highlights_are_luma_selective() {
        let curves = RgbCurvesLut::default();
        let dark = [0.08, 0.08, 0.08];
        let bright = [0.85, 0.85, 0.85];

        let mut sh_grade = ColorGradeParams::default();
        sh_grade.adjust.shadows = 0.8;
        let dark_sh = grade_pixel_linear(dark, [0.5, 0.5], 0, 0, 1.0, &sh_grade, &curves, None);
        let bright_sh = grade_pixel_linear(bright, [0.5, 0.5], 0, 0, 1.0, &sh_grade, &curves, None);
        let dark_rel = (dark_sh[0] - dark[0]) / dark[0];
        let bright_rel = (bright_sh[0] - bright[0]) / bright[0];
        assert!(
            dark_rel > bright_rel + 0.15,
            "shadows should affect darks strongly: dark_rel={dark_rel}, bright_rel={bright_rel}"
        );

        let mut hi_grade = ColorGradeParams::default();
        hi_grade.adjust.highlights = -0.8;
        let dark_hi = grade_pixel_linear(dark, [0.5, 0.5], 0, 0, 1.0, &hi_grade, &curves, None);
        let bright_hi = grade_pixel_linear(bright, [0.5, 0.5], 0, 0, 1.0, &hi_grade, &curves, None);
        let dark_drop = (dark[0] - dark_hi[0]) / dark[0];
        let bright_drop = (bright[0] - bright_hi[0]) / bright[0];
        assert!(
            bright_drop > dark_drop + 0.15,
            "highlights should affect brights strongly: dark_drop={dark_drop}, bright_drop={bright_drop}"
        );
    }

    #[test]
    fn vignette_is_aspect_ratio_aware() {
        let curves = RgbCurvesLut::default();
        let mut grade = ColorGradeParams::default();
        grade.adjust.vignette = 0.9;
        let rgb = [0.5, 0.5, 0.5];

        // Pack aspect ratio into ColorGradeUniform.flags2[3] and verify 16-byte alignment.
        let u = build_color_grade_uniform_with_aspect(&grade, false, 17, 16.0 / 9.0);
        assert_eq!(std::mem::size_of::<params::ColorGradeUniform>() % 16, 0);
        assert!((u.flags2[3] - 16.0 / 9.0).abs() < 1e-4);

        // At horizontal side (0.1, 0.5), 16:9 darkens significantly more than 9:16.
        let wide_side =
            grade_pixel_linear(rgb, [0.1, 0.5], 0, 0, 16.0 / 9.0, &grade, &curves, None);
        let tall_side =
            grade_pixel_linear(rgb, [0.1, 0.5], 0, 0, 9.0 / 16.0, &grade, &curves, None);
        assert!(
            wide_side[0] < tall_side[0],
            "16:9 horizontal edge should darken more than 9:16: wide={}, tall={}",
            wide_side[0],
            tall_side[0]
        );
    }

    #[test]
    fn film_grain_is_clean_at_zero_midtone_weighted_and_deterministic() {
        let curves = RgbCurvesLut::default();
        let mid = [0.5, 0.5, 0.5];
        let black = [0.0, 0.0, 0.0];

        // Zero grain is strictly clean.
        let clean_grade = ColorGradeParams::default();
        let out_clean = grade_pixel_linear(mid, [0.5, 0.5], 11, 23, 1.0, &clean_grade, &curves, None);
        assert!((out_clean[0] - mid[0]).abs() < 1e-6);

        // Non-zero grain is deterministic for same frame_index and varies across frames.
        let mut grain_grade = ColorGradeParams {
            frame_index: 42,
            ..Default::default()
        };
        grain_grade.adjust.grain = 0.8;
        let g1 = grade_pixel_linear(mid, [0.5, 0.5], 11, 23, 1.0, &grain_grade, &curves, None);
        let g2 = grade_pixel_linear(mid, [0.5, 0.5], 11, 23, 1.0, &grain_grade, &curves, None);
        assert_eq!(g1, g2);

        grain_grade.frame_index = 43;
        let g3 = grade_pixel_linear(mid, [0.5, 0.5], 11, 23, 1.0, &grain_grade, &curves, None);
        assert_ne!(g1, g3);

        // Midtone grain amplitude strictly exceeds pure-black amplitude over a sample grid.
        let mut mid_var = 0.0f32;
        let mut blk_var = 0.0f32;
        for y in 0..8 {
            for x in 0..8 {
                let om = grade_pixel_linear(mid, [0.5, 0.5], x, y, 1.0, &grain_grade, &curves, None);
                let ob = grade_pixel_linear(black, [0.5, 0.5], x, y, 1.0, &grain_grade, &curves, None);
                mid_var += (om[0] - mid[0]).abs();
                blk_var += (ob[0] - black[0]).abs();
            }
        }
        assert!(
            mid_var > blk_var * 2.0,
            "midtone grain should exceed pure-black grain: mid_var={mid_var}, blk_var={blk_var}"
        );
    }

    #[test]
    fn curves_handle_duplicate_x_unsorted_points_nonfinite_and_fallback() {
        // Unsorted points with duplicate X should sort/dedup cleanly without div-by-zero.
        let unsorted_dup = [
            CurvePoint::new(1.0, 1.0),
            CurvePoint::new(0.5, 0.4),
            CurvePoint::new(0.5, 0.6),
            CurvePoint::new(0.0, 0.0),
        ];
        let spline = MonotoneSpline::from_points(&unsorted_dup).expect("valid after dedup");
        assert!((spline.evaluate(0.0) - 0.0).abs() < 1e-6);
        assert!((spline.evaluate(1.0) - 1.0).abs() < 1e-6);
        assert!((spline.evaluate(0.5) - 0.6).abs() < 1e-4);

        // Non-finite coords (NaN and Inf) must be rejected.
        assert!(MonotoneSpline::from_points(&[
            CurvePoint::new(f32::NAN, 0.0),
            CurvePoint::new(1.0, 1.0),
        ])
        .is_err());
        assert!(MonotoneSpline::from_points(&[
            CurvePoint::new(0.0, f32::INFINITY),
            CurvePoint::new(1.0, 1.0),
        ])
        .is_err());

        // Collapsed X points fall back cleanly to identity in bake_or_identity.
        let collapsed = RgbCurves {
            master: vec![CurvePoint::new(0.5, 0.2), CurvePoint::new(0.5, 0.8)],
            ..Default::default()
        };
        let lut = RgbCurvesLut::bake_or_identity(&collapsed);
        assert!(lut.is_identity);
        assert!((lut.sample_channel(0, 0.35) - 0.35).abs() < 1e-3);
    }

    // -----------------------------------------------------------------------
    // 7. Surface Lifecycle, Hold-Last-Valid-Frame, Sanitization & Stride Pack
    // -----------------------------------------------------------------------

    #[test]
    fn frame_hold_controller_holds_last_valid_and_survives_background_resume() {
        let mut ctrl = FrameHoldController::new(1080, 1920);
        assert!(ctrl.resolve_frame(None).is_none());

        let first = RgbaImageF32::filled(4, 4, [0.2, 0.5, 0.8, 1.0]);
        assert!(ctrl.resolve_frame(Some(first.clone())).is_some());
        assert!(!ctrl.needs_redraw);

        // Seeking / mode switch returning None holds last valid frame.
        let held = ctrl.resolve_frame(None).expect("held frame");
        assert_eq!(held.get(0, 0), first.get(0, 0));

        // Background pauses without dropping frame; resume rebinds & flags redraw.
        ctrl.on_background();
        assert!(ctrl.paused);
        assert!(ctrl.last_valid_frame.is_some());

        assert!(ctrl.on_resume(720, 1280));
        assert!(!ctrl.paused);
        assert_eq!((ctrl.surface_width, ctrl.surface_height), (720, 1280));
        assert!(ctrl.needs_redraw);
        assert_eq!(ctrl.resolve_frame(None).expect("still held").get(0, 0), first.get(0, 0));
    }

    #[test]
    fn frame_hold_controller_guards_zero_surface_and_maps_errors() {
        let mut ctrl = FrameHoldController::default();
        assert!(!ctrl.configure_surface(0, 0));
        assert!(!ctrl.configure_surface(1080, 0));
        assert_eq!(
            ctrl.handle_surface_error(SurfaceErrorKind::Lost),
            SurfaceRecoveryAction::LogAndHoldLastValid
        );

        assert!(ctrl.configure_surface(1280, 720));
        assert!(!ctrl.configure_surface(0, 720));
        assert_eq!((ctrl.surface_width, ctrl.surface_height), (1280, 720));

        assert_eq!(
            ctrl.handle_surface_error(SurfaceErrorKind::Outdated),
            SurfaceRecoveryAction::ReconfigureAndRetry {
                width: 1280,
                height: 720,
            }
        );
        assert_eq!(
            ctrl.handle_surface_error(SurfaceErrorKind::Timeout),
            SurfaceRecoveryAction::SkipFrameKeepLastValid
        );
        assert_eq!(
            ctrl.handle_surface_error(SurfaceErrorKind::OutOfMemory),
            SurfaceRecoveryAction::EvictCachesAndRetry
        );
        assert_eq!(
            ctrl.handle_surface_error(SurfaceErrorKind::Other("driver".into())),
            SurfaceRecoveryAction::LogAndHoldLastValid
        );
    }

    #[test]
    fn uniform_builders_sanitize_nan_and_inf() {
        let all_finite = |bytes: &[u8]| -> bool {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .all(|c| f32::from_le_bytes(*c).is_finite())
        };

        let tr = TransformParams {
            translate_x: f32::NAN,
            translate_y: f32::INFINITY,
            scale_x: f32::NEG_INFINITY,
            scale_y: f32::NAN,
            rotation_rad: f32::NAN,
            opacity: f32::INFINITY,
            crop: CropParams {
                left: f32::NAN,
                top: f32::NEG_INFINITY,
                right: f32::INFINITY,
                bottom: f32::NAN,
            },
            ..Default::default()
        };
        let u_tr = build_transform_uniform(1920, 1080, 1080, 1920, &tr, &CanvasBg::Solid([f32::NAN; 4]));
        assert!(all_finite(bytemuck::bytes_of(&u_tr)));

        let mut grade = ColorGradeParams {
            lut_intensity: f32::NAN,
            ..Default::default()
        };
        grade.adjust.exposure = f32::INFINITY;
        grade.adjust.vignette = f32::NAN;
        grade.hsl.channels[0].hue = f32::NEG_INFINITY;
        let u_cg = build_color_grade_uniform_with_aspect(&grade, true, 17, f32::NAN);
        assert!(all_finite(bytemuck::bytes_of(&u_cg)));

        let mask = MaskParams {
            center_x: f32::NAN,
            scale_x: f32::NEG_INFINITY,
            rotation_rad: f32::INFINITY,
            feather: f32::NAN,
            ..Default::default()
        };
        let chroma = ChromaKeyParams {
            enabled: true,
            key_color_srgb: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            intensity: f32::NAN,
            smooth: f32::INFINITY,
            spill: f32::NAN,
        };
        let cutout = CutoutRenderParams {
            enabled: true,
            feather: f32::NAN,
            expand: f32::INFINITY,
            invert: false,
        };
        let u_mc = build_mask_chroma_uniform_with_cutout(&mask, &chroma, &cutout, 0, 0);
        assert!(all_finite(bytemuck::bytes_of(&u_mc)));

        let fx = FxParams {
            fx_type: FxType::Blur,
            intensity: f32::NAN,
            speed: f32::INFINITY,
            time_sec: f32::NEG_INFINITY,
            frame_index: 1,
        };
        let u_fx = build_sharpen_fx_uniform(f32::NAN, &fx, 0, 0);
        assert!(all_finite(bytemuck::bytes_of(&u_fx)));

        let trans = TransitionParams {
            transition_type: TransitionType::Dissolve,
            progress: f32::NAN,
            direction_rad: f32::INFINITY,
        };
        let u_tc = build_transition_composite_uniform(true, BlendMode::Normal, &trans, f32::NAN, 0, 0);
        assert!(all_finite(bytemuck::bytes_of(&u_tc)));
    }

    #[test]
    fn pack_strided_rgba_aligns_to_256_bytes() {
        let width = 10u32; // 40 bytes/row
        let height = 3u32;
        let src_stride = 64usize; // padded source stride
        let mut src = vec![0xAAu8; src_stride * height as usize];
        for y in 0..height as usize {
            for x in 0..(width as usize * 4) {
                src[y * src_stride + x] = (y * 32 + x) as u8;
            }
        }

        let (packed, bpr) = pack_strided_rgba_for_wgpu(&src, width, height, src_stride)
            .expect("valid strided buffer");
        assert_eq!(bpr, 256);
        assert!(bpr.is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        assert_eq!(packed.len(), 256 * height as usize);

        for y in 0..height as usize {
            assert_eq!(
                &packed[y * 256..y * 256 + 40],
                &src[y * src_stride..y * src_stride + 40]
            );
            assert!(packed[y * 256 + 40..y * 256 + 256].iter().all(|&b| b == 0));
        }

        assert!(pack_strided_rgba_for_wgpu(&src, 0, height, src_stride).is_none());
        assert!(pack_strided_rgba_for_wgpu(&src, width, height, 20).is_none());
        assert!(pack_strided_rgba_for_wgpu(&src[..10], width, height, src_stride).is_none());
    }
}
