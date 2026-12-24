//! On-device AI auto-montage engine for Kadr Studio.
//!
//! Performs local visual/audio quality analysis, shot boundary detection,
//! beat-synced cutting via `engine_audio`, optional INT8 ONNX scoring with
//! automatic heuristic fallback, and atomic undoable timeline assembly via
//! `engine_timeline::TimelineCommand::ApplyAutoMontage`.

pub mod assembler;
pub mod config;
pub mod error;
pub mod features;
pub mod scorer;

pub use assembler::{
    apply_plan_to_project, list_presets, run_automontage, run_automontage_with_scorer,
    AutoMontagePlan, AutoMontageSummary,
};
pub use config::{
    AutoMontageConfig, AutoMontagePresetInfo, AutoMontageProgress, AutoMontageStage,
    AutoMontageStyle, FrameSample, MusicTrackInput, SourceMediaInput, SubtitleSegmentInput,
    DEFAULT_MAX_CLIP_DURATION_US, DEFAULT_MIN_CLIP_DURATION_US, HARD_MIN_CLIP_DURATION_US,
    MAX_ANALYSIS_HEIGHT, MAX_ANALYSIS_WIDTH,
};
pub use error::{AutoMontageError, AutoMontageResult};
pub use features::{
    analyze_music, compute_exposure_stats, compute_laplacian_sharpness, compute_motion_delta,
    compute_rms_envelope, compute_speech_ratio, detect_energy_drops, detect_shot_boundaries,
    exposure_quality_from_luma, extract_video_segments, is_shaky_motion, CandidateSegment,
    MusicAnalysis, BLACK_LUMA_THRESHOLD, BLUR_SHARPNESS_THRESHOLD, FEATURE_VECTOR_LEN,
    OVEREXPOSED_LUMA_THRESHOLD, SHAKE_MOTION_THRESHOLD, SHAKE_SHARPNESS_CEIL,
    SHOT_BOUNDARY_THRESHOLD, SILENCE_SPEECH_RATIO_THRESHOLD,
};
pub use scorer::{
    encode_model_input, HeuristicScorer, OnnxScorer, ScoredSegment, ScoringOutput, SegmentScorer,
    AUTOMONTAGE_MODEL_ID, MODEL_INPUT_DIM, STYLE_ONE_HOT_LEN,
};

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use engine_timeline::{AspectRatio, CanvasConfig, Clip, CommandStack, MediaId, Project, RationalFps, TimeUs};

    use super::*;

    fn make_checker_frame(timestamp_us: i64, w: u32, h: u32, lo: u8, hi: u8, tile: usize) -> FrameSample {
        let mut luma = vec![lo; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let on = ((x / tile) + (y / tile)).is_multiple_of(2);
                luma[y * w as usize + x] = if on { hi } else { lo };
            }
        }
        FrameSample {
            timestamp_us,
            width: w,
            height: h,
            luma_or_rgba: luma,
            is_rgba: false,
            subject_mask_score: Some(0.75),
        }
    }

    fn make_solid_frame(timestamp_us: i64, w: u32, h: u32, value: u8) -> FrameSample {
        FrameSample {
            timestamp_us,
            width: w,
            height: h,
            luma_or_rgba: vec![value; (w * h) as usize],
            is_rgba: false,
            subject_mask_score: Some(0.5),
        }
    }

    fn make_good_source(label: &str, duration_us: i64, tile: usize, phase_shift: u8) -> SourceMediaInput {
        let mut frames = Vec::new();
        let step_us = 400_000_i64;
        let mut t = 0_i64;
        let mut i = 0_u8;
        while t < duration_us {
            let drift = i % 6;
            let lo = 52_u8.saturating_add(phase_shift % 6).saturating_add(drift);
            let hi = 180_u8.saturating_add(phase_shift % 6).saturating_add(drift);
            frames.push(make_checker_frame(t, 64, 36, lo, hi, tile));
            t += step_us;
            i = i.wrapping_add(1);
        }
        SourceMediaInput {
            media_id: MediaId::new(),
            label: label.to_string(),
            duration_us,
            width: 1920,
            height: 1080,
            frames,
            audio_pcm: Vec::new(),
            sample_rate: 44_100,
            channels: 1,
        }
    }

    fn make_click_music(duration_secs: f32, bpm: f32) -> MusicTrackInput {
        let sr = 44_100_u32;
        let total = (sr as f32 * duration_secs) as usize;
        let mut pcm = vec![0.0_f32; total];
        let interval = ((60.0 / bpm) * sr as f32).round() as usize;
        let click_len = (0.014 * sr as f32).round() as usize;
        let mut pos = interval / 2;
        while pos + click_len < total {
            for i in 0..click_len {
                let env = (-6.0 * i as f32 / click_len as f32).exp();
                pcm[pos + i] = env * (TAU * 1100.0 * i as f32 / sr as f32).sin();
            }
            pos += interval;
        }
        MusicTrackInput {
            media_id: MediaId::new(),
            label: "beat_track".to_string(),
            duration_us: (duration_secs * 1_000_000.0) as i64,
            pcm,
            sample_rate: sr,
            channels: 1,
        }
    }

    #[test]
    fn rejects_black_overexposed_and_blurry_segments() {
        let black = SourceMediaInput {
            media_id: MediaId::new(),
            label: "black".to_string(),
            duration_us: 2_000_000,
            width: 64,
            height: 36,
            frames: vec![
                make_solid_frame(0, 64, 36, 4),
                make_solid_frame(1_000_000, 64, 36, 6),
            ],
            audio_pcm: Vec::new(),
            sample_rate: 44_100,
            channels: 1,
        };
        let over = SourceMediaInput {
            media_id: MediaId::new(),
            label: "over".to_string(),
            duration_us: 2_000_000,
            width: 64,
            height: 36,
            frames: vec![
                make_solid_frame(0, 64, 36, 250),
                make_solid_frame(1_000_000, 64, 36, 252),
            ],
            audio_pcm: Vec::new(),
            sample_rate: 44_100,
            channels: 1,
        };
        let blurry = SourceMediaInput {
            media_id: MediaId::new(),
            label: "blurry".to_string(),
            duration_us: 2_000_000,
            width: 64,
            height: 36,
            frames: vec![
                make_solid_frame(0, 64, 36, 128),
                make_solid_frame(1_000_000, 64, 36, 130),
            ],
            audio_pcm: Vec::new(),
            sample_rate: 44_100,
            channels: 1,
        };
        let good = make_good_source("good", 4_000_000, 4, 0);
        let good_id = good.media_id;

        let b_segs = extract_video_segments(&black, 0, false);
        assert!(!b_segs.is_empty() && b_segs.iter().all(|s| s.is_black && s.is_rejected));

        let o_segs = extract_video_segments(&over, 1, false);
        assert!(!o_segs.is_empty() && o_segs.iter().all(|s| s.is_overexposed && s.is_rejected));

        let bl_segs = extract_video_segments(&blurry, 2, false);
        assert!(!bl_segs.is_empty() && bl_segs.iter().all(|s| s.is_blurry && s.is_rejected));

        let cfg = AutoMontageConfig::for_style(AutoMontageStyle::DynamicReels, 3_000_000, 7);
        let cancel = AtomicBool::new(false);
        let plan = run_automontage(
            &cfg,
            &[black, over, blurry, good],
            None,
            None,
            &cancel,
            &mut |_| {},
        )
        .expect("plan should pick only good source");

        assert!(!plan.main_clips.is_empty());
        assert!(plan.main_clips.iter().all(|c| c.media_ref == Some(good_id)));
        assert!(!plan.used_onnx);
    }

    #[test]
    fn beat_aligned_cut_snapping_and_valid_transitions() {
        let s1 = make_good_source("clip1", 6_000_000, 4, 0);
        let s2 = make_good_source("clip2", 6_000_000, 6, 13);
        let s3 = make_good_source("clip3", 6_000_000, 3, 27);
        let music = make_click_music(8.0, 120.0);

        let mut cfg = AutoMontageConfig::for_style(AutoMontageStyle::BeatSync, 6_000_000, 123);
        cfg.transition_frequency = 1.0;
        cfg.auto_speed_ramp = false;
        let cancel = AtomicBool::new(false);

        let plan = run_automontage(
            &cfg,
            &[s1, s2, s3],
            Some(&music),
            None,
            &cancel,
            &mut |_| {},
        )
        .expect("beat-sync plan");

        assert!(plan.main_clips.len() >= 2);
        assert!(!plan.beat_markers_us.is_empty());
        assert_eq!(plan.audio_clips.len(), 1);

        // Verify all cuts snap tightly to beat markers and transitions <= min(curr/2, prev/2).
        for i in 0..plan.main_clips.len() {
            let clip = &plan.main_clips[i];
            let dur = clip.timeline_duration_us().as_micros();
            assert!(dur > 0);
            if i + 1 < plan.main_clips.len() {
                let end_us = clip.timeline_end_us().as_micros();
                let nearest_err = plan
                    .beat_markers_us
                    .iter()
                    .map(|&b| (b - end_us).abs())
                    .min()
                    .unwrap_or(i64::MAX);
                assert!(
                    nearest_err <= 80_000,
                    "cut boundary {end_us}us deviated {nearest_err}us from nearest beat"
                );
            }
            if let Some(tr) = clip.transition_in {
                let tr_us = tr.duration_us.as_micros();
                assert!(tr_us <= dur / 2, "transition {tr_us} > dur/2 ({})", dur / 2);
                if i > 0 {
                    let prev_dur = plan.main_clips[i - 1].timeline_duration_us().as_micros();
                    assert!(
                        tr_us <= prev_dur / 2,
                        "transition {tr_us} > prev_dur/2 ({})",
                        prev_dur / 2
                    );
                }
            }
        }
    }

    #[test]
    fn determinism_and_seed_variation() {
        let sources = vec![
            make_good_source("a", 5_000_000, 3, 0),
            make_good_source("b", 5_000_000, 5, 11),
            make_good_source("c", 5_000_000, 4, 21),
            make_good_source("d", 5_000_000, 7, 31),
        ];
        let cancel = AtomicBool::new(false);

        let mut cfg1 = AutoMontageConfig::for_style(AutoMontageStyle::DynamicReels, 6_000_000, 999);
        cfg1.transition_frequency = 0.7;
        let p1a = run_automontage(&cfg1, &sources, None, None, &cancel, &mut |_| {}).expect("p1a");
        let p1b = run_automontage(&cfg1, &sources, None, None, &cancel, &mut |_| {}).expect("p1b");

        assert_eq!(p1a.main_clips.len(), p1b.main_clips.len());
        assert_eq!(p1a.total_duration_us, p1b.total_duration_us);
        for (a, b) in p1a.main_clips.iter().zip(&p1b.main_clips) {
            assert_eq!(a.media_ref, b.media_ref);
            assert_eq!(a.source_in_us, b.source_in_us);
            assert_eq!(a.source_out_us, b.source_out_us);
            assert_eq!(a.transition_in, b.transition_in);
            assert_eq!(a.speed, b.speed);
        }

        let mut cfg2 = cfg1.clone();
        cfg2.seed = 1000;
        let p2 = run_automontage(&cfg2, &sources, None, None, &cancel, &mut |_| {}).expect("p2");

        let differs = p1a.main_clips.len() != p2.main_clips.len()
            || p1a.main_clips.iter().zip(&p2.main_clips).any(|(a, b)| {
                a.media_ref != b.media_ref
                    || a.source_in_us != b.source_in_us
                    || a.transition_in != b.transition_in
                    || a.speed != b.speed
            });
        assert!(differs, "seed + 1 should generate a distinct montage variant");
    }

    #[test]
    fn apply_plan_is_valid_editable_and_undo_redo_roundtrips() {
        let mut project = Project::new(
            "AutoMontage Test",
            CanvasConfig::with_aspect(AspectRatio::Portrait9x16, RationalFps::FPS_30),
        );
        let original_clip = Clip::new_video(MediaId::new(), TimeUs::from_secs_f64(2.5));
        let original_id = original_clip.id;
        project.main_track.clips.push(original_clip);
        project.reflow_main();

        let mut stack = CommandStack::default();
        let sources = vec![
            make_good_source("s1", 4_500_000, 4, 0),
            make_good_source("s2", 4_500_000, 5, 9),
        ];
        let subs = vec![
            SubtitleSegmentInput {
                start_us: 0,
                end_us: 1_500_000,
                text: "Привет, мир!".to_string(),
            },
            SubtitleSegmentInput {
                start_us: 1_600_000,
                end_us: 3_000_000,
                text: "Автомонтаж готов".to_string(),
            },
        ];
        let cfg = AutoMontageConfig::for_style(AutoMontageStyle::VlogTalking, 4_000_000, 55);
        let cancel = AtomicBool::new(false);
        let plan = run_automontage(&cfg, &sources, None, Some(&subs), &cancel, &mut |_| {})
            .expect("plan");

        let summary = apply_plan_to_project(&mut project, &mut stack, &plan).expect("apply");
        assert_eq!(summary.clip_count, project.main_track.clips.len());
        assert!(project.main_track.check_ripple_invariant());
        assert_eq!(summary.subtitle_count, 2);
        for clip in &project.main_track.clips {
            assert!(clip.validate().is_ok());
            assert!(clip.timeline_duration_us().as_micros() > 0);
        }

        // Undo restores the pre-montage timeline cleanly.
        assert!(stack.undo(&mut project).expect("undo"));
        assert_eq!(project.main_track.clips.len(), 1);
        assert_eq!(project.main_track.clips[0].id, original_id);

        // Redo re-applies the generated montage cleanly.
        assert!(stack.redo(&mut project).expect("redo"));
        assert_eq!(project.main_track.clips.len(), summary.clip_count);
        assert!(project.main_track.check_ripple_invariant());
    }

    #[test]
    fn cancel_mid_run_returns_cancelled() {
        let sources = vec![
            make_good_source("c1", 4_000_000, 4, 0),
            make_good_source("c2", 4_000_000, 4, 5),
        ];
        let cfg = AutoMontageConfig::for_style(AutoMontageStyle::DynamicReels, 4_000_000, 1);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_cb = Arc::clone(&cancel);

        let err = run_automontage(&cfg, &sources, None, None, &cancel, &mut |p| {
            if p.stage == AutoMontageStage::AnalyzingVideo {
                cancel_cb.store(true, Ordering::Relaxed);
            }
        })
        .expect_err("should cancel mid-run");

        assert!(matches!(err, AutoMontageError::Cancelled));
    }
}
