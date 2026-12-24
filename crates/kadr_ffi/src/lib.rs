//! `kadr_ffi` — Thread-safe session facade and Dart / `flutter_rust_bridge`-ready API
//! coordinating `engine_timeline`, `engine_render`, `engine_audio`, and `engine_media`.

#![deny(unsafe_code)]

pub mod api;
pub mod error;
pub mod session;

pub use api::{
    audio_add_manual_beat, audio_build_waveform, audio_detect_auto_beats,
    audio_extract_from_video, audio_process_denoise, audio_process_voice_changer,
    audio_query_waveform, audio_set_denoise, audio_set_fade, audio_set_voice_changer,
    audio_set_volume, audio_snap_to_beats, audio_voiceover_begin, audio_voiceover_finish,
    audio_voiceover_push, audio_voiceover_tick, automontage_cancel, automontage_presets,
    automontage_reroll, automontage_run, canvas_set_aspect, canvas_set_background,
    clip_set_blend_mode, clip_set_chroma_key, clip_set_cutout, clip_set_fx, clip_set_mask,
    clip_set_transition_in, color_apply_builtin_lut, color_apply_to_all_main, color_last_histogram,
    color_list_builtin_luts, color_load_cube_lut, color_set_adjust, color_set_hsl,
    color_set_rgb_curves, content_import_fonts_batch, content_list_starter_fonts,
    content_list_stickers, content_list_title_templates, content_parse_assets_manifest,
    content_verify_asset, export_cancel, export_estimate_size, export_progress,
    media_proxy_status, media_resolve_path, ml_cutout_cache_bytes, ml_cutout_cancel,
    ml_cutout_invalidate_clip, ml_cutout_process_clip, ml_cutout_render_preview, ml_delete_model,
    ml_download_model, ml_import_local_model, ml_list_models, ml_storage_usage,
    ml_whisper_apply_style, ml_whisper_cancel, ml_whisper_edit_text, ml_whisper_parse_srt,
    ml_whisper_serialize_srt, ml_whisper_transcribe_sync, models_import_offline, models_list,
    models_status, models_verify, on_trim_memory, preview_composite_blend,
    preview_configure_surface, preview_render_frame, preview_render_or_hold_last,
    preview_render_transition, preview_set_lifecycle, project_check_media_status, project_create,
    project_export_template, project_has_recovery, project_instantiate_template, project_load,
    project_load_with_recovery, project_recover, project_save, project_save_with_backup,
    project_summary, sfx_list_catalog, sfx_synthesize_pcm, sfx_synthesize_wav,
    storage_get_preferences, storage_set_preferences, subtitles_export_srt_file,
    subtitles_export_srt_str, subtitles_import_srt_file, subtitles_import_srt_str, text_add_clip,
    timeline_add_audio_track, timeline_add_main_clip, timeline_add_overlay_track,
    timeline_apply_transition_to_all, timeline_delete_clip, timeline_duplicate_clip,
    timeline_extract_clip, timeline_freeze_frame, timeline_redo, timeline_replace_clip,
    timeline_set_keyframe, timeline_set_speed_curve, timeline_set_speed_preset,
    timeline_set_speed_regular, timeline_set_transform, timeline_slip_clip, timeline_split_clip,
    timeline_toggle_keyframe, timeline_toggle_reverse, timeline_trim_clip, timeline_undo,
    timeline_undo_redo_state, CreateProjectRequest, ExportEstimate, ModelInfoDto, SessionHandle,
};
pub use error::{FfiError, FfiResult};
pub use session::{
    EditorSession, MediaStatusEntry, MemoryTrimReport, PreviewFrameOutput, ProjectSummary,
    RecoveryLoadSummary, SessionConfig, UndoRedoState, DEFAULT_FRAME_CACHE_BYTES,
    DEFAULT_SAMPLE_RATE, DEFAULT_THUMBNAIL_CACHE_BYTES,
};

#[cfg(feature = "frb")]
pub mod frb_marker {
    //! Enabled when building with `--features frb` alongside `flutter_rust_bridge_codegen`.
    pub use flutter_rust_bridge;
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use engine_audio::{BeatDensity, CountdownState, MipLevel};
    use engine_media::{
        ExportFps, ExportResolution, ExportSettings, FrameKey, MemoryPressure, ResolveMode,
        VideoCodec, VideoFrame,
    };
    use engine_timeline::{
        AspectRatio, AudioTrackKind, BlendMode, ColorAdjust, MediaId, RationalFps,
        SerializationFormat, SpeedPreset, TemplateSlotBinding, TextStyleConfig, TransitionType,
        VoiceChangerPreset,
    };

    use super::*;

    fn test_session(tag: &str) -> (SessionHandle, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kadr_ffi_test_{tag}_{}", uuid::Uuid::new_v4()));
        let cfg = SessionConfig {
            proxy_dir: dir.join("proxies"),
            reverse_cache_dir: dir.join("reverse"),
            models_dir: dir.join("models"),
            user_fonts_dir: dir.join("fonts"),
            cutout_cache_dir: dir.join("cache"),
            ..SessionConfig::default()
        };
        let handle = SessionHandle::create(cfg).expect("session init");
        (handle, dir)
    }

    #[test]
    fn project_timeline_color_and_preview_end_to_end() {
        let (handle, dir) = test_session("e2e");

        let summary = project_create(
            &handle,
            CreateProjectRequest {
                name: "Promo".into(),
                aspect_ratio: AspectRatio::Portrait9x16,
                fps_num: 30,
                fps_den: 1,
            },
        )
        .unwrap();
        assert_eq!((summary.width, summary.height), (1080, 1920));

        // 4K source registers proxy pending while Export ALWAYS resolves original.
        let m1 = MediaId::new();
        let orig_path = dir.join("clip_4k.mov").to_string_lossy().to_string();
        let c1 = timeline_add_main_clip(
            &handle,
            m1,
            4_000_000,
            Some(orig_path.clone()),
            3840,
            2160,
            100,
        )
        .unwrap();
        assert_eq!(
            media_resolve_path(&handle, m1, ResolveMode::Export).as_deref(),
            Some(orig_path.as_str())
        );

        // Split + speed preset + undo/redo.
        let c2 = timeline_split_clip(&handle, c1, 2_000_000, 200).unwrap();
        assert_eq!(project_summary(&handle).main_clip_count, 2);
        timeline_set_speed_preset(&handle, c2, SpeedPreset::Hero, 300).unwrap();
        assert!(timeline_undo(&handle, 400).unwrap());
        assert!(timeline_redo(&handle, 500).unwrap());

        // Color adjust + builtin LUT + live preview frame + histogram.
        color_set_adjust(
            &handle,
            c1,
            ColorAdjust {
                exposure: 1.0,
                ..ColorAdjust::default()
            },
            600,
        )
        .unwrap();
        let luts = color_list_builtin_luts(&handle);
        assert!(!luts.is_empty());

        let src = [128u8, 128, 128, 255].repeat(4 * 4);
        let preview =
            preview_render_frame(&handle, c1, src, 4, 4, 4, 4, false, 0).expect("render frame");
        assert_eq!(preview.rgba8.len(), 4 * 4 * 4);
        assert!(preview.rgba8[0] > 128);
        assert!(color_last_histogram(&handle).max_bin() > 0);

        // Save, recover, and template roundtrip.
        let proj_file = dir.join("promo.kadr").to_string_lossy().to_string();
        project_save(&handle, proj_file.clone(), SerializationFormat::MsgPack).unwrap();
        project_load(&handle, proj_file, SerializationFormat::MsgPack).unwrap();

        let tpl = project_export_template(&handle, "Tpl".into(), "Desc".into());
        let instantiated =
            project_instantiate_template(&handle, tpl, Vec::<TemplateSlotBinding>::new()).unwrap();
        assert_eq!(instantiated.main_clip_count, 2);

        // Blend & transition previews execute cleanly.
        let a = [255u8, 0, 0, 255].repeat(4);
        let b = [0u8, 0, 255, 255].repeat(4);
        let blended =
            preview_composite_blend(&handle, a.clone(), b.clone(), 2, 2, BlendMode::Screen, 0.5)
                .unwrap();
        assert_eq!(blended.rgba8.len(), 16);
        let trans =
            preview_render_transition(&handle, a, b, 2, 2, TransitionType::Dissolve, 0.5).unwrap();
        assert_eq!(trans.rgba8.len(), 16);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_srt_models_and_trim_memory_work_together() {
        let (handle, dir) = test_session("audio_srt");
        let audio_track = timeline_add_audio_track(&handle, "Music".into(), AudioTrackKind::Music);
        let _ = audio_track;

        let m = MediaId::new();
        let clip_id = timeline_add_main_clip(&handle, m, 2_000_000, None, 1920, 1080, 10).unwrap();
        assert!((audio_set_volume(&handle, clip_id, 2.5, 20).unwrap() - 2.0).abs() < 1e-6);
        audio_set_fade(&handle, clip_id, 100_000, 200_000, 30).unwrap();
        audio_set_denoise(&handle, clip_id, 0.4, 40).unwrap();
        audio_set_voice_changer(&handle, clip_id, VoiceChangerPreset::Robot, 50).unwrap();

        let beats = audio_add_manual_beat(&handle, clip_id, 500_000, 0.9, 60).unwrap();
        assert_eq!(beats.len(), 1);
        assert_eq!(
            audio_snap_to_beats(&handle, clip_id, 520_000, 40_000),
            Some(500_000)
        );

        let pcm = vec![0.25f32; 4096];
        let _ = audio_build_waveform(&handle, m, pcm.clone(), 1, 48_000).unwrap();
        let peaks =
            audio_query_waveform(&handle, m, MipLevel::Detail1px, 0, 100_000, 1.5);
        assert!(!peaks.is_empty());

        let detected = audio_detect_auto_beats(&handle, clip_id, pcm.clone(), 1, 48_000, BeatDensity::Medium, 70)
            .unwrap();
        assert!(detected.len() <= 10);

        let vo_state = audio_voiceover_begin(&handle);
        assert_eq!(vo_state, CountdownState::Counting(3));
        assert_eq!(audio_voiceover_tick(&handle, 3_000_000), CountdownState::Recording);
        audio_voiceover_push(&handle, vec![0.1f32; 480]).unwrap();
        let wav_path = dir.join("vo.wav");
        let dur_us = audio_voiceover_finish(&handle, wav_path.to_string_lossy().to_string()).unwrap();
        assert!(dur_us > 0 && wav_path.exists());

        // SRT roundtrip
        let srt = "1\n00:00:00,500 --> 00:00:01,500\nПривет, Kadr!\n";
        let cues = subtitles_import_srt_str(&handle, srt.into()).unwrap();
        assert_eq!(cues.len(), 1);
        let serialized = subtitles_export_srt_str(&handle, cues);
        assert!(serialized.contains("Привет, Kadr!"));

        // Model registry lists all 3 default AI models.
        let models = models_list(&handle);
        assert!(models.len() >= 3);

        // Text clip helper
        let overlay =
            timeline_add_overlay_track(&handle, "Text".into(), engine_timeline::OverlayTrackKind::Text, 1);
        let _ = text_add_clip(&handle, overlay, TextStyleConfig::default(), 0, 1_000_000, 80)
            .unwrap();

        // Export size estimate + memory trim
        let out_mp4 = dir.join("out.mp4");
        let settings = ExportSettings::new(
            ExportResolution::K4,
            ExportFps::Fps60,
            VideoCodec::H265,
            &out_mp4,
        );
        assert!(export_estimate_size(&handle, settings).estimated_mb > 0.0);

        let frame = Arc::new(VideoFrame::new_rgba8(4, 4, 0, vec![0u8; 64]).unwrap());
        handle
            .session()
            .frame_cache()
            .insert(FrameKey::new("m", 0, engine_media::CacheTier::Preview), frame);
        let report = on_trim_memory(&handle, MemoryPressure::Critical);
        assert_eq!(report.frames_evicted, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_and_safe_export_cancellation_work() {
        let (handle, dir) = test_session("cancel");
        let cfg = canvas_set_aspect(
            &handle,
            AspectRatio::Landscape16x9,
            Some(RationalFps::FPS_60),
            10,
        )
        .unwrap();
        assert_eq!((cfg.width, cfg.height), (1920, 1080));

        let m = MediaId::new();
        let _ = timeline_add_main_clip(&handle, m, 500_000, None, 64, 64, 20).unwrap();

        let out_mp4 = dir.join("cancelled.mp4");
        let settings = ExportSettings::new(
            ExportResolution::P720,
            ExportFps::Fps24,
            VideoCodec::H264,
            &out_mp4,
        );
        let cancel_token = handle.session().export_cancel_token();
        let res = handle.session().start_export(settings, None, |idx, pts_us| {
            if idx == 1 {
                cancel_token.store(true, std::sync::atomic::Ordering::Release);
            }
            VideoFrame::new_rgba8(1280, 720, pts_us, vec![0u8; 1280 * 720 * 4])
        });
        assert!(res.is_err());
        assert!(!out_mp4.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn minimal_test_ttf(family: &str, style: &str) -> Vec<u8> {
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[40..42].copy_from_slice(&1000i16.to_be_bytes());
        head[42..44].copy_from_slice(&1000i16.to_be_bytes());

        let mut maxp = vec![0u8; 6];
        maxp[0..4].copy_from_slice(&0x0000_5000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&16u16.to_be_bytes());

        let fam_u16: Vec<u8> = family.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let sty_u16: Vec<u8> = style.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let mut name = Vec::new();
        name.extend_from_slice(&0u16.to_be_bytes());
        name.extend_from_slice(&2u16.to_be_bytes());
        name.extend_from_slice(&(6u16 + 24u16).to_be_bytes());
        for (id, offset, len) in [
            (1u16, 0u16, fam_u16.len() as u16),
            (2u16, fam_u16.len() as u16, sty_u16.len() as u16),
        ] {
            name.extend_from_slice(&3u16.to_be_bytes());
            name.extend_from_slice(&1u16.to_be_bytes());
            name.extend_from_slice(&0x0409u16.to_be_bytes());
            name.extend_from_slice(&id.to_be_bytes());
            name.extend_from_slice(&len.to_be_bytes());
            name.extend_from_slice(&offset.to_be_bytes());
        }
        name.extend_from_slice(&fam_u16);
        name.extend_from_slice(&sty_u16);

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&1u16.to_be_bytes());

        let mut tables: Vec<(&[u8; 4], Vec<u8>)> =
            vec![(b"head", head), (b"hhea", hhea), (b"maxp", maxp), (b"name", name)];
        tables.sort_by_key(|(tag, _)| **tag);

        let num_tables = tables.len() as u16;
        let search_range = (1u16 << (15 - num_tables.leading_zeros())) * 16;
        let entry_selector = (15 - num_tables.leading_zeros()) as u16;
        let range_shift = num_tables * 16 - search_range;

        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&num_tables.to_be_bytes());
        out.extend_from_slice(&search_range.to_be_bytes());
        out.extend_from_slice(&entry_selector.to_be_bytes());
        out.extend_from_slice(&range_shift.to_be_bytes());

        let mut data_offset = 12usize + tables.len() * 16;
        for (tag, data) in &tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(&(data_offset as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            data_offset += (data.len() + 3) & !3;
        }
        for (_, data) in &tables {
            out.extend_from_slice(data);
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
        }
        out
    }

    #[test]
    fn ml_cutout_disk_cache_render_batch_zip_fonts_and_sfx_work() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let (handle, dir) = test_session("upgrade");
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Expanded transitions (13 active) & FX (12 active) + ML cutout disk cache -> render.
        let m = MediaId::new();
        let c = timeline_add_main_clip(&handle, m, 2_000_000, None, 8, 8, 10).unwrap();
        clip_set_transition_in(
            &handle,
            c,
            Some(engine_timeline::TransitionConfig::new(
                TransitionType::RadialWipe,
                engine_timeline::TimeUs::from_millis(300),
            )),
            20,
        )
        .unwrap();
        clip_set_fx(
            &handle,
            c,
            vec![engine_timeline::FxConfig {
                kind: engine_timeline::FxType::Halation,
                intensity: 0.6,
                start_offset_us: engine_timeline::TimeUs::ZERO,
                duration_us: None,
            }],
            30,
        )
        .unwrap();
        clip_set_cutout(
            &handle,
            c,
            engine_timeline::CutoutConfig {
                enabled: true,
                feather: 0.2,
                expand: 0.1,
                invert: false,
            },
            40,
        )
        .unwrap();

        // Synthetic frame: dark green border, bright red center subject.
        let mut rgba = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let idx = (y * 8 + x) * 4;
                let inside = (2..6).contains(&x) && (2..6).contains(&y);
                if inside {
                    rgba[idx..idx + 4].copy_from_slice(&[240, 40, 40, 255]);
                } else {
                    rgba[idx..idx + 4].copy_from_slice(&[10, 180, 30, 255]);
                }
            }
        }
        let masks_pass1 = ml_cutout_process_clip(
            &handle,
            c,
            8,
            8,
            "rvm-mobilenetv3".into(),
            vec![rgba.clone()],
            |_| {},
        )
        .unwrap();
        assert_eq!(masks_pass1.len(), 1);
        assert_eq!(handle.session().ml_cutout_inference_count(), 1);
        assert!(ml_cutout_cache_bytes(&handle).unwrap() > 0);

        // Second pass hits disk cache (inference_count stays 1).
        let mut hit = false;
        let masks_pass2 = ml_cutout_process_clip(
            &handle,
            c,
            8,
            8,
            "rvm-mobilenetv3".into(),
            vec![rgba.clone()],
            |p| {
                if p.cached_hit {
                    hit = true;
                }
            },
        )
        .unwrap();
        assert!(hit);
        assert_eq!(handle.session().ml_cutout_inference_count(), 1);
        assert_eq!(masks_pass2[0].alpha.len(), 64);

        let rendered = ml_cutout_render_preview(
            &handle,
            c,
            rgba,
            8,
            8,
            masks_pass2[0].alpha.clone(),
            false,
            0,
        )
        .unwrap();
        assert_eq!(rendered.rgba8.len(), 8 * 8 * 4);

        // 2. Batch ZIP font import (with zip-slip rejection).
        let zip_path = dir.join("fonts_pack.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file("good/TestSans.ttf", opts).unwrap();
            zip.write_all(&minimal_test_ttf("TestSans", "Regular"))
                .unwrap();
            zip.start_file("../evil.ttf", opts).unwrap();
            zip.write_all(&minimal_test_ttf("Evil", "Regular")).unwrap();
            zip.finish().unwrap();
        }
        let report =
            content_import_fonts_batch(&handle, vec![zip_path.to_string_lossy().to_string()])
                .unwrap();
        assert_eq!(report.imported.len(), 1);
        assert_eq!(report.imported[0].family, "TestSans");
        assert!(!report.skipped.is_empty());

        // 3. Starter content catalogs & procedural SFX WAV synthesis.
        assert_eq!(content_list_starter_fonts(&handle).len(), 7);
        assert_eq!(content_list_title_templates(&handle).len(), 15);
        assert_eq!(content_list_stickers(&handle).len(), 12);

        let catalog = sfx_list_catalog(&handle);
        assert_eq!(catalog.len(), 8);
        for entry in catalog {
            let wav = sfx_synthesize_wav(&handle, entry.id, 48_000).unwrap();
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
        }

        // 4. ML model registry exposes all 6 on-demand models (incl. automontage-scorer-int8).
        assert_eq!(ml_list_models(&handle).len(), 6);
        assert_eq!(ml_storage_usage(&handle).unwrap().total_bytes, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn automontage_run_reroll_undo_redo_work() {
        use engine_automontage::{
            AutoMontageConfig, AutoMontageStyle, FrameSample, SourceMediaInput,
            SubtitleSegmentInput,
        };

        let (handle, dir) = test_session("automontage");
        assert_eq!(automontage_presets(&handle).len(), 5);

        // Seed an initial clip so undo rollback can be verified against pre-montage state.
        let orig_media = MediaId::new();
        let _ = timeline_add_main_clip(&handle, orig_media, 2_000_000, None, 1280, 720, 10)
            .unwrap();
        assert_eq!(project_summary(&handle).main_clip_count, 1);

        let make_frame = |ts: i64, tile: usize, lo: u8, hi: u8| -> FrameSample {
            let (w, h) = (32u32, 18u32);
            let mut luma = vec![lo; (w * h) as usize];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    if ((x / tile) + (y / tile)).is_multiple_of(2) {
                        luma[y * w as usize + x] = hi;
                    }
                }
            }
            FrameSample {
                timestamp_us: ts,
                width: w,
                height: h,
                luma_or_rgba: luma,
                is_rgba: false,
                subject_mask_score: Some(0.8),
            }
        };

        let sources = vec![
            SourceMediaInput {
                media_id: MediaId::new(),
                label: "Scene A".into(),
                duration_us: 6_000_000,
                width: 1920,
                height: 1080,
                frames: (0..12)
                    .map(|i| make_frame(i * 500_000, 2, 40, 210))
                    .collect(),
                audio_pcm: Vec::new(),
                sample_rate: 48_000,
                channels: 1,
            },
            SourceMediaInput {
                media_id: MediaId::new(),
                label: "Scene B".into(),
                duration_us: 6_000_000,
                width: 1920,
                height: 1080,
                frames: (0..12)
                    .map(|i| make_frame(i * 500_000, 3, 55, 220))
                    .collect(),
                audio_pcm: Vec::new(),
                sample_rate: 48_000,
                channels: 1,
            },
        ];

        let cfg = AutoMontageConfig::for_style(AutoMontageStyle::DynamicReels, 6_000_000, 100);
        let subs = vec![SubtitleSegmentInput {
            start_us: 0,
            end_us: 1_500_000,
            text: "Привет".into(),
        }];

        let mut progress_hits = 0usize;
        let run1 = automontage_run(&handle, cfg, sources, None, Some(subs), 100, |_| {
            progress_hits += 1;
        })
        .unwrap();
        assert!(progress_hits > 0);
        assert!(run1.clip_count > 0);
        assert!(run1.total_duration_us > 0);
        assert_eq!(run1.seed, 100);
        assert_eq!(
            project_summary(&handle).main_clip_count,
            run1.clip_count
        );

        let reroll = automontage_reroll(&handle, 200, |_| {}).unwrap();
        assert_eq!(reroll.seed, 101);
        assert!(reroll.clip_count > 0);

        // Undo restores run1, second undo restores original single clip.
        assert!(timeline_undo(&handle, 300).unwrap());
        assert_eq!(
            project_summary(&handle).main_clip_count,
            run1.clip_count
        );
        assert!(timeline_undo(&handle, 400).unwrap());
        assert_eq!(project_summary(&handle).main_clip_count, 1);

        // Redo re-applies run1 cleanly.
        assert!(timeline_redo(&handle, 500).unwrap());
        assert_eq!(
            project_summary(&handle).main_clip_count,
            run1.clip_count
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn storage_prefs_backup_recovery_missing_media_and_frame_hold_work() {
        use engine_timeline::{
            ExportDestinationMode, ExternalFolderTarget, ProjectStore, SaveDestinationMode,
            StoragePreferences,
        };

        let (handle, dir) = test_session("storage_hold");
        std::fs::create_dir_all(&dir).unwrap();

        // 1. StoragePreferences roundtrip (AppInternal -> ExternalFolder).
        let default_prefs = storage_get_preferences(&handle);
        assert!(!default_prefs.remember_project_choice);
        let new_prefs = StoragePreferences {
            project_mode: SaveDestinationMode::ExternalFolder(ExternalFolderTarget {
                uri_or_bookmark: "content://tree/demo".into(),
                display_name: "Movies/Kadr".into(),
            }),
            export_mode: ExportDestinationMode::ExternalFiles,
            remember_project_choice: true,
            remember_export_choice: true,
        };
        let saved_prefs_path = storage_set_preferences(&handle, new_prefs.clone()).unwrap();
        assert!(std::path::Path::new(&saved_prefs_path).is_file());
        assert_eq!(storage_get_preferences(&handle), new_prefs);

        // 2. Two-tier atomic save + `.bak` recovery after corrupting primary file.
        let m = MediaId::new();
        let clip_id = timeline_add_main_clip(&handle, m, 3_000_000, None, 16, 16, 10).unwrap();
        let proj_dir = dir.join("projects").join("p1");
        let report1 = project_save_with_backup(
            &handle,
            proj_dir.to_string_lossy().to_string(),
            SerializationFormat::Json,
            Some(vec![0xFF, 0xD8, 0xFF, 0xE0]),
        )
        .unwrap();
        assert!(report1.local_path.is_file());

        // Second save creates `.bak` from first valid file.
        let _ = project_save_with_backup(
            &handle,
            proj_dir.to_string_lossy().to_string(),
            SerializationFormat::Json,
            None,
        )
        .unwrap();
        let bak_path = ProjectStore::backup_file_path(&proj_dir, SerializationFormat::Json);
        assert!(bak_path.is_file());

        // Corrupt primary file -> recovery loads `.bak`.
        std::fs::write(&report1.local_path, b"{corrupt").unwrap();
        let recovered = project_load_with_recovery(
            &handle,
            proj_dir.to_string_lossy().to_string(),
            SerializationFormat::Json,
        )
        .unwrap();
        assert!(recovered.recovered_from_backup);
        assert_eq!(recovered.project.main_clip_count, 1);

        // 3. Missing-media detection (present vs missing + traversal rejected).
        let media_dir = ProjectStore::media_dir(&proj_dir);
        std::fs::create_dir_all(&media_dir).unwrap();
        std::fs::write(media_dir.join("ok.mp4"), b"demo").unwrap();
        let statuses = project_check_media_status(
            &handle,
            proj_dir.to_string_lossy().to_string(),
            vec![
                (Some(m), "media/ok.mp4".into()),
                (None, "media/missing.mp4".into()),
                (None, "../escape.mp4".into()),
            ],
        );
        assert_eq!(statuses.len(), 3);
        assert!(!statuses[0].missing);
        assert!(statuses[1].missing);
        assert!(statuses[2].missing);

        // 4. Surface 0x0 guard & lifecycle background/resume.
        assert!(preview_configure_surface(&handle, 1280, 720));
        assert!(!preview_configure_surface(&handle, 0, 720));
        assert!(!preview_configure_surface(&handle, 1280, 0));
        assert!(preview_set_lifecycle(&handle, true, 0, 0));
        assert!(preview_set_lifecycle(&handle, false, 1280, 720));

        // 5. Hold-Last-Valid-Frame preserves prior frame across None/seek.
        let src = [200u8, 100u8, 50u8, 255u8].repeat(4 * 4);
        let first =
            preview_render_or_hold_last(&handle, clip_id, Some(src), 4, 4, 4, 4, false, 0)
                .unwrap()
                .expect("first rendered frame");
        assert_eq!(first.rgba8.len(), 64);

        let held = preview_render_or_hold_last(&handle, clip_id, None, 4, 4, 4, 4, false, 1)
            .unwrap()
            .expect("held last valid frame");
        assert_eq!(held.rgba8, first.rgba8);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffi_panic_guard_nan_volume_and_project_switch_reset() {
        let (handle, dir) = test_session("panic_guard");

        // 1. Panic inside FFI boundary is caught and recorded instead of unwinding.
        let err = handle
            .run_guarded::<(), _>("synthetic_op", || {
                panic!("simulated internal failure");
            })
            .expect_err("panic must convert to Err");
        assert!(err.contains("synthetic_op"));
        assert!(handle
            .last_error()
            .unwrap_or_default()
            .contains("simulated internal failure"));

        // 2. NaN audio volume and denoise are sanitized instead of persisting NaN.
        let m = MediaId::new();
        let clip_id = timeline_add_main_clip(&handle, m, 1_000_000, None, 4, 4, 10).unwrap();
        let vol = audio_set_volume(&handle, clip_id, f32::NAN, 20).unwrap();
        assert!(vol.is_finite());
        assert!((vol - 1.0).abs() < 1e-6);
        let denoise = audio_set_denoise(&handle, clip_id, f32::NAN, 30).unwrap();
        assert!(denoise.is_finite());
        assert_eq!(denoise, 0.0);

        // 3. Rendering a frame then switching projects clears frame_hold and cancels tokens.
        let src = [128u8, 64u8, 32u8, 255u8].repeat(4 * 4);
        let _ = preview_render_or_hold_last(&handle, clip_id, Some(src), 4, 4, 4, 4, false, 0)
            .unwrap()
            .expect("initial frame");
        let _ = project_create(
            &handle,
            CreateProjectRequest {
                name: "Fresh".into(),
                aspect_ratio: AspectRatio::Landscape16x9,
                fps_num: 30,
                fps_den: 1,
            },
        )
        .unwrap();
        let new_clip = timeline_add_main_clip(&handle, MediaId::new(), 1_000_000, None, 4, 4, 40)
            .unwrap();
        let held_after_switch =
            preview_render_or_hold_last(&handle, new_clip, None, 4, 4, 4, 4, false, 1).unwrap();
        assert!(held_after_switch.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
