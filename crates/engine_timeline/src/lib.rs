//! Core non-destructive timeline model, speed curves, keyframes, undo/redo commands,
//! and atomic autosave/template persistence for Kadr Studio.

pub mod autosave;
pub mod commands;
pub mod error;
pub mod keyframes;
pub mod model;
pub mod speed;
pub mod storage;
pub mod time;

pub use autosave::{
    autosave_path_for, backup_path_for, discard_recovery, export_template, from_json_bytes,
    from_json_str, from_msgpack_bytes, has_recovery_file, instantiate_template, load_for_recovery,
    load_project, save_autosave_atomic, save_project_atomic, template_from_json,
    template_from_msgpack, template_to_json, template_to_msgpack, to_json_bytes, to_json_string,
    to_msgpack_bytes, write_atomic, write_atomic_with_backup, AutosaveScheduler, ProjectTemplate,
    RecoveryLoad, SerializationFormat, TemplateSlotBinding, DEFAULT_AUTOSAVE_INTERVAL_MS,
};
pub use commands::{
    CommandStack, TimelineCommand, TrimEdge, DEFAULT_UNDO_DEPTH, MIN_UNDO_DEPTH,
};
pub use error::TimelineError;
pub use keyframes::{
    ClipKeyframes, Easing, Interpolate, Keyframe, KeyframeProperty, KeyframeTrack, KeyframeValue,
    Vec2,
};
pub use model::{
    AspectRatio, AudioClipConfig, AudioTrack, AudioTrackKind, BlendMode, CanvasBackground,
    CanvasConfig, ChromaKeyConfig, Clip, ClipId, ClipKind, ColorAdjust, ColorGrade, CropRect,
    CurvePoint, CutoutConfig, FitMode, FxConfig, FxType, HslAdjustment, HslChannel, HslConfig,
    LutConfig,
    MainTrack, MaskConfig, MaskShape, MediaId, OverlayTrack, OverlayTrackKind, Project, RgbCurves,
    TemplateSlot, TextAnimation, TextAnimationType, TextBackground, TextGradient, TextShadow,
    TextStroke, TextStyleConfig, TrackId, TrackLocation, Transform, TransitionConfig,
    TransitionType, VoiceChangerPreset, MAX_AUDIO_VOLUME, MAX_RGB_CURVE_POINTS, MIN_AUDIO_VOLUME,
    PROJECT_SCHEMA_VERSION,
};
pub use speed::{
    SpeedConfig, SpeedControlPoint, SpeedPreset, MAX_CURVE_POINTS, MAX_SPEED, MIN_CURVE_POINTS,
    MIN_SPEED, SPEED_STEP,
};
pub use storage::{
    ExportDestinationMode, ExternalFolderTarget, PickerOutcome, ProjectStore, ResolvedMediaPath,
    SaveDestinationMode, SaveReport, StoragePicker, StoragePreferences, MEDIA_DIR_NAME,
    PROJECTS_DIR_NAME, PROJECT_COVER_FILENAME, STORAGE_PREFS_FILENAME,
};
pub use time::{RationalFps, TimeUs, FREEZE_FRAME_DURATION_US, MICROS_PER_SEC};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_project() -> Project {
        Project::new(
            "Test Project",
            CanvasConfig::with_aspect(AspectRatio::Portrait9x16, RationalFps::FPS_30),
        )
    }

    fn secs(s: f64) -> TimeUs {
        TimeUs::from_secs_f64(s)
    }

    #[test]
    fn timecode_snap_and_format_roundtrip() {
        let fps = RationalFps::FPS_30;
        let t = TimeUs::from_micros(12_410_000);
        let snapped = t.snap_to_frame(fps);
        let frame = fps.time_to_frame(snapped);
        assert_eq!(frame, 372);
        let tc = snapped.format_timecode(fps);
        assert_eq!(tc, "00:12.12");
        let parsed = TimeUs::parse_timecode(&tc, fps).expect("valid timecode");
        assert_eq!(parsed, snapped);

        let neg = TimeUs::from_secs_f64(-2.5);
        assert_eq!(neg.format_timecode(fps), "-00:02.15");
    }

    #[test]
    fn speed_regular_step_and_duration() {
        assert!((SpeedConfig::step_rate(1.0, 1) - 1.05).abs() < 1e-9);
        assert!((SpeedConfig::step_rate(0.1, -5) - MIN_SPEED).abs() < 1e-9);
        assert!((SpeedConfig::step_rate(7.95, 5) - MAX_SPEED).abs() < 1e-9);

        let half = SpeedConfig::regular(0.5, true).expect("valid");
        assert_eq!(half.output_duration_us(secs(4.0)), secs(8.0));
        let fast = SpeedConfig::regular(2.0, false).expect("valid");
        assert_eq!(fast.output_duration_us(secs(4.0)), secs(2.0));
        assert!(SpeedConfig::regular(0.05, true).is_err());
        assert!(SpeedConfig::regular(9.0, true).is_err());
    }

    #[test]
    fn bezier_speed_integration_and_inverse_accuracy() {
        let src_dur = secs(10.0);
        for preset in [
            SpeedPreset::Montage,
            SpeedPreset::Hero,
            SpeedPreset::Bullet,
            SpeedPreset::JumpCut,
            SpeedPreset::FlashIn,
            SpeedPreset::FlashOut,
        ] {
            let curve = SpeedConfig::from_preset(preset);
            let out_dur = curve.output_duration_us(src_dur);
            assert!(out_dur.0 > 0);

            // Check that curve speed never leaves [MIN_SPEED, MAX_SPEED].
            for i in 0..=100 {
                let u = i as f64 / 100.0;
                let v = curve.speed_at(u);
                assert!(
                    (MIN_SPEED..=MAX_SPEED).contains(&v),
                    "preset {preset:?} out of bounds at u={u}: v={v}"
                );
            }

            // Verify forward -> inverse roundtrip accuracy (< 5 microseconds on a 10s clip).
            for i in 0..=20 {
                let src_off = TimeUs((src_dur.0 * i) / 20);
                let out_off = curve.source_to_output_us(src_off, src_dur);
                let back_src = curve.output_to_source_us(out_off, src_dur);
                let err = (back_src.0 - src_off.0).abs();
                assert!(
                    err <= 5,
                    "preset {preset:?} roundtrip err={err}us at src_off={src_off}"
                );
            }
        }

        // Cross-check quadrature against dense midpoint Riemann sum for Hero curve.
        let hero = SpeedConfig::from_preset(SpeedPreset::Hero);
        let gl_integral = hero.integrate_inverse_speed(1.0);
        let n = 20_000;
        let mut riemann = 0.0_f64;
        for i in 0..n {
            let u = (i as f64 + 0.5) / n as f64;
            riemann += (1.0 / hero.speed_at(u)) / n as f64;
        }
        assert!(
            (gl_integral - riemann).abs() < 1e-5,
            "GL16={gl_integral} vs Riemann={riemann}"
        );
    }

    #[test]
    fn speed_curve_split_preserves_total_duration() {
        let src_dur = secs(8.0);
        let curve = SpeedConfig::from_preset(SpeedPreset::Bullet);
        let total_out = curve.output_duration_us(src_dur);

        let f = 0.37;
        let left_src = TimeUs((src_dur.0 as f64 * f).round() as i64);
        let right_src = src_dur - left_src;

        let (left_curve, right_curve) = curve.split_at_fraction(f);
        let split_sum = left_curve.output_duration_us(left_src)
            + right_curve.output_duration_us(right_src);

        // Allow small tolerance because re-fitting tangents at the split node slightly changes slope.
        let rel_err = (split_sum.0 - total_out.0).abs() as f64 / total_out.0 as f64;
        assert!(
            rel_err < 0.03,
            "total={total_out}, split_sum={split_sum}, rel_err={rel_err}"
        );
    }

    #[test]
    fn keyframes_toggle_evaluate_and_split() {
        let mut track = KeyframeTrack::<f64>::new();
        assert!(track.toggle_at(secs(0.0), 1.0, TimeUs::from_millis(20), Easing::Linear));
        assert!(track.toggle_at(secs(4.0), 2.0, TimeUs::from_millis(20), Easing::Linear));
        assert_eq!(track.len(), 2);
        assert!((track.evaluate(secs(2.0)).expect("val") - 1.5).abs() < 1e-6);

        let (left, right) = track.split_at(secs(2.0));
        assert_eq!(left.len(), 2);
        assert_eq!(right.len(), 2);
        assert!((left.evaluate(secs(2.0)).expect("left end") - 1.5).abs() < 1e-6);
        assert!((right.evaluate(secs(0.0)).expect("right start") - 1.5).abs() < 1e-6);
        assert!((right.evaluate(secs(2.0)).expect("right end") - 2.0).abs() < 1e-6);

        // Toggle off existing keyframe within tolerance.
        assert!(!track.toggle_at(secs(4.01), 9.0, TimeUs::from_millis(20), Easing::Linear));
        assert_eq!(track.len(), 1);
    }

    #[test]
    fn main_track_ripple_invariants() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let c1 = Clip::new_video(MediaId::new(), secs(3.0));
        let c2 = Clip::new_video(MediaId::new(), secs(5.0));
        let c3 = Clip::new_video(MediaId::new(), secs(2.0));
        let id2 = c2.id;
        let id3 = c3.id;

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c1 })
            .unwrap();
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c2 })
            .unwrap();
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c3 })
            .unwrap();
        assert!(proj.main_track.check_ripple_invariant());
        assert_eq!(proj.main_track.total_duration_us(), secs(10.0));

        // Delete middle clip -> magnetic ripple closes the gap.
        stack
            .execute(&mut proj, TimelineCommand::DeleteClip { clip_id: id2 })
            .unwrap();
        assert!(proj.main_track.check_ripple_invariant());
        assert_eq!(proj.main_track.total_duration_us(), secs(5.0));
        assert_eq!(proj.main_track.clips[1].timeline_start_us, secs(3.0));

        // Reorder last clip to front.
        stack
            .execute(
                &mut proj,
                TimelineCommand::ReorderMainClip {
                    clip_id: id3,
                    to_index: 0,
                },
            )
            .unwrap();
        assert!(proj.main_track.check_ripple_invariant());
        assert_eq!(proj.main_track.clips[0].id, id3);
        assert_eq!(proj.main_track.clips[1].timeline_start_us, secs(2.0));

        // Undo reorder + delete.
        assert!(stack.undo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips[1].id, id3);
        assert!(proj.main_track.check_ripple_invariant());

        assert!(stack.undo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips.len(), 3);
        assert_eq!(proj.main_track.total_duration_us(), secs(10.0));
        assert!(proj.main_track.check_ripple_invariant());
    }

    #[test]
    fn split_preserves_keyframes_and_speed_curve() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let mut clip = Clip::new_video(MediaId::new(), secs(6.0));
        clip.speed = SpeedConfig::from_preset(SpeedPreset::Montage);
        let orig_dur = clip.timeline_duration_us();
        let split_at = TimeUs(orig_dur.0 / 2);
        clip.keyframes.opacity.set(TimeUs::ZERO, 0.0, Easing::Linear);
        clip.keyframes.opacity.set(orig_dur, 1.0, Easing::Linear);
        clip.audio.beat_markers = vec![TimeUs(orig_dur.0 / 4), TimeUs((orig_dur.0 * 3) / 4)];
        let orig_id = clip.id;
        let right_id = ClipId::new();

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();
        stack
            .execute(
                &mut proj,
                TimelineCommand::SplitClip {
                    clip_id: orig_id,
                    at_timeline_us: split_at,
                    new_clip_id: right_id,
                },
            )
            .unwrap();

        assert_eq!(proj.main_track.clips.len(), 2);
        assert!(proj.main_track.check_ripple_invariant());

        let left = &proj.main_track.clips[0];
        let right = &proj.main_track.clips[1];
        assert_eq!(left.audio.beat_markers.len(), 1);
        assert_eq!(right.audio.beat_markers.len(), 1);
        assert!(right.audio.beat_markers[0] > TimeUs::ZERO);

        let left_end_opa = left
            .keyframes
            .opacity
            .evaluate(split_at)
            .expect("left opacity");
        let right_start_opa = right
            .keyframes
            .opacity
            .evaluate(TimeUs::ZERO)
            .expect("right opacity");
        assert!((left_end_opa - 0.5).abs() < 0.01);
        assert!((right_start_opa - 0.5).abs() < 0.01);

        // Undo restores original single clip intact.
        stack.undo(&mut proj).unwrap();
        assert_eq!(proj.main_track.clips.len(), 1);
        assert_eq!(proj.main_track.clips[0].timeline_duration_us(), orig_dur);
    }

    #[test]
    fn replace_clip_preserves_grade_speed_mask_and_keyframes() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let mut clip = Clip::new_video(MediaId::new(), secs(4.0));
        clip.speed = SpeedConfig::regular(1.5, true).unwrap();
        clip.color_grade.adjust.exposure = 0.75;
        clip.color_grade.adjust.contrast = 0.3;
        clip.mask = Some(MaskConfig {
            shape: MaskShape::Heart,
            invert: true,
            feather: 0.2,
            ..MaskConfig::default()
        });
        clip.keyframes.scale.set(TimeUs::ZERO, 1.0, Easing::EaseInOut);
        clip.keyframes.scale.set(secs(2.0), 1.4, Easing::Linear);

        let orig_dur = clip.timeline_duration_us();
        let orig_grade = clip.color_grade.clone();
        let orig_speed = clip.speed.clone();
        let orig_mask = clip.mask;
        let orig_kf = clip.keyframes.clone();
        let clip_id = clip.id;
        let new_media = MediaId::new();

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();
        stack
            .execute(
                &mut proj,
                TimelineCommand::ReplaceClip {
                    clip_id,
                    new_media_ref: new_media,
                    new_media_duration_us: Some(secs(10.0)),
                    new_source_in_us: Some(secs(1.0)),
                },
            )
            .unwrap();

        let updated = &proj.main_track.clips[0];
        assert_eq!(updated.media_ref, Some(new_media));
        assert_eq!(updated.timeline_duration_us(), orig_dur);
        assert_eq!(updated.color_grade, orig_grade);
        assert_eq!(updated.speed, orig_speed);
        assert_eq!(updated.mask, orig_mask);
        assert_eq!(updated.keyframes, orig_kf);
    }

    #[test]
    fn freeze_frame_inserts_3s_static_clip() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let clip = Clip::new_video(MediaId::new(), secs(5.0));
        let orig_id = clip.id;
        let freeze_id = ClipId::new();
        let tail_id = ClipId::new();

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();
        stack
            .execute(
                &mut proj,
                TimelineCommand::FreezeFrame {
                    clip_id: orig_id,
                    at_timeline_us: secs(2.0),
                    freeze_clip_id: freeze_id,
                    tail_clip_id: tail_id,
                },
            )
            .unwrap();

        assert_eq!(proj.main_track.clips.len(), 3);
        assert!(proj.main_track.check_ripple_invariant());
        let frozen = &proj.main_track.clips[1];
        assert_eq!(frozen.id, freeze_id);
        assert!(frozen.frozen);
        assert!(frozen.audio.muted);
        assert_eq!(frozen.timeline_duration_us(), FREEZE_FRAME_DURATION_US);
        assert_eq!(proj.main_track.total_duration_us(), secs(8.0));

        stack.undo(&mut proj).unwrap();
        assert_eq!(proj.main_track.clips.len(), 1);
        assert_eq!(proj.main_track.total_duration_us(), secs(5.0));
    }

    #[test]
    fn undo_redo_120_step_roundtrip() {
        let mut proj = sample_project();
        let stack = CommandStack::new(50); // must clamp up to MIN_UNDO_DEPTH (100)
        assert_eq!(stack.max_depth(), MIN_UNDO_DEPTH);

        let mut stack = CommandStack::new(150);
        let clip = Clip::new_video(MediaId::new(), secs(10.0));
        let cid = clip.id;
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();

        let mut snapshots = Vec::with_capacity(120);
        for i in 1..=120 {
            let tr = Transform {
                position_x: i as f64 * 0.005,
                ..Transform::default()
            };
            stack
                .execute(
                    &mut proj,
                    TimelineCommand::SetTransform {
                        clip_id: cid,
                        transform: tr,
                    },
                )
                .unwrap();
            snapshots.push(tr.position_x);
        }

        assert_eq!(stack.undo_len(), 121);
        let final_pos = proj.main_track.clips[0].transform.position_x;
        assert!((final_pos - snapshots[119]).abs() < 1e-9);

        // Undo all 120 transform steps.
        for _ in 0..120 {
            assert!(stack.undo(&mut proj).unwrap());
        }
        assert!(proj.main_track.clips[0].transform.position_x.abs() < 1e-9);
        assert_eq!(stack.redo_len(), 120);

        // Redo all 120 transform steps.
        for _ in 0..120 {
            assert!(stack.redo(&mut proj).unwrap());
        }
        assert!((proj.main_track.clips[0].transform.position_x - final_pos).abs() < 1e-9);
        assert_eq!(stack.redo_len(), 0);
    }

    #[test]
    fn autosave_recovery_and_template_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kadr_timeline_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let project_path = dir.join("demo.kadr");

        let mut proj = sample_project();
        proj.modified_at_epoch_ms = 1_000;
        let mut clip = Clip::new_video(MediaId::new(), secs(4.0));
        clip.color_grade.adjust.saturation = 0.4;
        clip.template_slot = Some(TemplateSlot {
            slot_id: "hero_shot".to_string(),
            label: "Hero Clip".to_string(),
            expected_duration_us: secs(4.0),
            accepts_video: true,
            accepts_photo: true,
            required: true,
        });
        proj.main_track.clips.push(clip);
        proj.reflow_main();

        // Save base project (MsgPack).
        save_project_atomic(&proj, &project_path, SerializationFormat::MsgPack).unwrap();

        // Autosave scheduler check (5s interval).
        let mut sched = AutosaveScheduler::default();
        assert!(!sched.should_save(10_000));
        sched.mark_dirty(10_000);
        assert!(!sched.should_save(14_999));
        assert!(sched.should_save(15_000));

        // Write newer autosave.
        let mut dirty_proj = proj.clone();
        dirty_proj.name = "Recovered Name".to_string();
        dirty_proj.modified_at_epoch_ms = 6_000;
        save_autosave_atomic(&dirty_proj, &project_path, SerializationFormat::MsgPack).unwrap();
        sched.record_saved(15_000);
        assert!(has_recovery_file(&project_path));

        let loaded = load_for_recovery(&project_path, SerializationFormat::MsgPack)
            .unwrap()
            .expect("project loaded");
        assert!(loaded.recovered_from_autosave);
        assert_eq!(loaded.project.name, "Recovered Name");

        // Template export/import preserving grade & duration with replaceable slot.
        let tpl = export_template(&proj, "Reel Template", "Demo template");
        assert_eq!(tpl.slots.len(), 1);
        assert!(tpl.project.main_track.clips[0].media_ref.is_none());
        let tpl_json = template_to_json(&tpl).unwrap();
        let tpl_parsed = template_from_json(&tpl_json).unwrap();

        let new_media = MediaId::new();
        let instantiated = instantiate_template(
            &tpl_parsed,
            &[TemplateSlotBinding {
                slot_id: "hero_shot".to_string(),
                media_ref: new_media,
                source_in_us: Some(TimeUs::ZERO),
                media_duration_us: Some(secs(9.0)),
            }],
        )
        .unwrap();
        assert_eq!(instantiated.main_track.clips[0].media_ref, Some(new_media));
        assert_eq!(
            instantiated.main_track.clips[0].timeline_duration_us(),
            secs(4.0)
        );
        assert!(
            (instantiated.main_track.clips[0].color_grade.adjust.saturation - 0.4).abs() < 1e-6
        );

        // Missing required slot fails cleanly.
        assert!(instantiate_template(&tpl_parsed, &[]).is_err());

        // Cleanup temporary directory.
        discard_recovery(&project_path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_clip_and_extract_audio_and_apply_transitions() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let c1 = Clip::new_video(MediaId::new(), secs(3.0));
        let c2 = Clip::new_video(MediaId::new(), secs(4.0));
        let id1 = c1.id;
        let id2 = c2.id;
        let ov_track = TrackId::new();
        let aud_track = TrackId::new();
        let aud_clip = ClipId::new();

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c1 })
            .unwrap();
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c2 })
            .unwrap();

        // Apply transition to all main clips (index 1+).
        let tr = TransitionConfig::new(TransitionType::Dissolve, TimeUs::from_millis(500));
        stack
            .execute(
                &mut proj,
                TimelineCommand::ApplyTransitionToAll {
                    transition: Some(tr),
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips[0].transition_in, None);
        assert_eq!(proj.main_track.clips[1].transition_in, Some(tr));

        // Extract audio from clip 1.
        stack
            .execute(
                &mut proj,
                TimelineCommand::ExtractAudioFromVideo {
                    clip_id: id1,
                    target_audio_track_id: aud_track,
                    new_audio_clip_id: aud_clip,
                },
            )
            .unwrap();
        assert!(proj.main_track.clips[0].audio.muted);
        assert_eq!(proj.audio_tracks.len(), 1);
        assert_eq!(proj.audio_tracks[0].clips[0].id, aud_clip);

        // Extract clip 2 to overlay track.
        stack
            .execute(
                &mut proj,
                TimelineCommand::ExtractClip {
                    clip_id: id2,
                    target_overlay_track_id: ov_track,
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips.len(), 1);
        assert_eq!(proj.overlay_tracks.len(), 1);
        assert_eq!(proj.overlay_tracks[0].clips[0].timeline_start_us, secs(3.0));

        // Undo both extractions.
        stack.undo(&mut proj).unwrap();
        assert_eq!(proj.main_track.clips.len(), 2);
        assert!(proj.overlay_tracks.is_empty());

        stack.undo(&mut proj).unwrap();
        assert!(!proj.main_track.clips[0].audio.muted);
        assert!(proj.audio_tracks.is_empty());
    }

    #[test]
    fn set_cutout_undo_redo_and_clamping() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let clip = Clip::new_video(MediaId::new(), secs(4.0));
        let cid = clip.id;
        assert_eq!(clip.cutout, CutoutConfig::default());
        assert!(!clip.cutout.enabled);

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();

        let requested = CutoutConfig {
            enabled: true,
            feather: 1.8,
            expand: -2.5,
            invert: true,
        };
        stack
            .execute(
                &mut proj,
                TimelineCommand::SetCutout {
                    clip_id: cid,
                    cutout: requested,
                },
            )
            .unwrap();

        let updated = proj.main_track.clips[0].cutout;
        assert!(updated.enabled);
        assert!((updated.feather - 1.0).abs() < 1e-6);
        assert!((updated.expand - (-1.0)).abs() < 1e-6);
        assert!(updated.invert);

        assert!(stack.undo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips[0].cutout, CutoutConfig::default());

        assert!(stack.redo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips[0].cutout, updated);
    }

    #[test]
    fn legacy_clip_json_without_cutout_deserializes_with_default() {
        let clip = Clip::new_video(MediaId::new(), secs(3.0));
        let mut value = serde_json::to_value(&clip).expect("serialize clip");
        let obj = value.as_object_mut().expect("clip json object");
        assert!(obj.remove("cutout").is_some());

        let legacy_json = serde_json::to_string(&value).expect("legacy json");
        let restored: Clip = serde_json::from_str(&legacy_json).expect("deserialize legacy clip");
        assert_eq!(restored.cutout, CutoutConfig::default());
        assert!(!restored.cutout.enabled);
        assert!((restored.cutout.feather - 0.1).abs() < 1e-6);
        assert!(restored.cutout.expand.abs() < 1e-6);
        assert!(!restored.cutout.invert);
    }

    #[test]
    fn transition_and_fx_expanded_variants_roundtrip() {
        assert_eq!(TransitionType::ACTIVE_ALL.len(), 13);
        assert_eq!(FxType::ACTIVE_ALL.len(), 12);

        for tr in TransitionType::ACTIVE_ALL {
            let json = serde_json::to_string(&tr).expect("serialize transition");
            let back: TransitionType = serde_json::from_str(&json).expect("deserialize transition");
            assert_eq!(back, tr);
        }

        // Legacy GlitchShake variant remains deserializable.
        let legacy_tr: TransitionType =
            serde_json::from_str("\"GlitchShake\"").expect("legacy GlitchShake");
        assert_eq!(legacy_tr, TransitionType::GlitchShake);

        for fx in FxType::ACTIVE_ALL {
            let json = serde_json::to_string(&fx).expect("serialize fx");
            let back: FxType = serde_json::from_str(&json).expect("deserialize fx");
            assert_eq!(back, fx);
        }
    }

    #[test]
    fn keyframes_evaluate_edge_cases_and_normalize() {
        let mut track = KeyframeTrack::<f64>::new();
        // 0 keys -> None.
        assert_eq!(track.evaluate(secs(1.0)), None);

        // 1 key -> constant everywhere.
        track.set(secs(2.0), 42.0, Easing::EaseInOut);
        assert_eq!(track.evaluate(secs(0.0)), Some(42.0));
        assert_eq!(track.evaluate(secs(2.0)), Some(42.0));
        assert_eq!(track.evaluate(secs(9.0)), Some(42.0));

        // Directly inject unsorted + duplicate timestamps to verify hardened evaluate().
        track.frames = vec![
            Keyframe::new(secs(4.0), 10.0, Easing::Linear),
            Keyframe::new(secs(0.0), 0.0, Easing::Linear),
            Keyframe::new(secs(2.0), 2.0, Easing::Linear),
            Keyframe::new(secs(2.0), 6.0, Easing::Linear),
        ];
        assert_eq!(track.evaluate(TimeUs(-500_000)), Some(0.0));
        assert_eq!(track.evaluate(secs(2.0)), Some(6.0)); // last duplicate wins
        assert_eq!(track.evaluate(secs(10.0)), Some(10.0));
        let mid = track.evaluate(secs(3.0)).expect("interpolated value");
        assert!(mid.is_finite());
        assert!((mid - 8.0).abs() < 1e-6);

        // Normalize sorts and deduplicates keeping the last entry per timestamp.
        track.normalize();
        assert_eq!(track.len(), 3);
        assert_eq!(track.frames[0].time_us, secs(0.0));
        assert_eq!(track.frames[1].time_us, secs(2.0));
        assert!((track.frames[1].value - 6.0).abs() < 1e-6);
        assert_eq!(track.frames[2].time_us, secs(4.0));
        assert!((track.evaluate(secs(1.0)).expect("val") - 3.0).abs() < 1e-6);
    }

    #[test]
    fn apply_automontage_single_undo_redo_restores_all_tracks() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        // Seed existing main clip + non-text overlay sticker (must survive ApplyAutoMontage).
        let orig_main = Clip::new_video(MediaId::new(), secs(4.0));
        let orig_main_id = orig_main.id;
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: orig_main })
            .unwrap();

        let mut sticker_track = OverlayTrack::new("Stickers", OverlayTrackKind::Sticker, 1);
        let sticker_clip = Clip::new_with_kind(ClipKind::Sticker, None, secs(2.0));
        let sticker_id = sticker_clip.id;
        sticker_track.clips.push(sticker_clip);
        proj.overlay_tracks.push(sticker_track);

        // Apply auto-montage when no audio or text track exists yet.
        let m1 = Clip::new_video(MediaId::new(), secs(2.0));
        let m2 = Clip::new_video(MediaId::new(), secs(3.0));
        let m1_id = m1.id;
        let a1 = Clip::new_audio(MediaId::new(), secs(5.0));
        let a1_id = a1.id;
        let t1 = Clip::new_text(
            TextStyleConfig {
                text: "Hello".to_string(),
                ..TextStyleConfig::default()
            },
            secs(2.0),
        );
        let t1_id = t1.id;

        stack
            .execute(
                &mut proj,
                TimelineCommand::ApplyAutoMontage {
                    main_clips: vec![m1, m2],
                    audio_clips: vec![a1],
                    text_clips: vec![t1],
                },
            )
            .unwrap();

        assert_eq!(proj.main_track.clips.len(), 2);
        assert_eq!(proj.main_track.clips[0].id, m1_id);
        assert!(proj.main_track.check_ripple_invariant());
        assert_eq!(proj.main_track.total_duration_us(), secs(5.0));
        assert_eq!(proj.audio_tracks.len(), 1);
        assert_eq!(proj.audio_tracks[0].clips[0].id, a1_id);
        // Sticker overlay track preserved alongside newly created text track.
        assert_eq!(proj.overlay_tracks.len(), 2);
        assert_eq!(proj.overlay_tracks[0].clips[0].id, sticker_id);
        assert_eq!(proj.overlay_tracks[1].kind, OverlayTrackKind::Text);
        assert_eq!(proj.overlay_tracks[1].clips[0].id, t1_id);

        // Single undo restores pre-montage state completely.
        assert!(stack.undo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips.len(), 1);
        assert_eq!(proj.main_track.clips[0].id, orig_main_id);
        assert!(proj.audio_tracks.is_empty());
        assert_eq!(proj.overlay_tracks.len(), 1);
        assert_eq!(proj.overlay_tracks[0].clips[0].id, sticker_id);

        // Single redo re-applies the montage cleanly.
        assert!(stack.redo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips.len(), 2);
        assert_eq!(proj.main_track.clips[0].id, m1_id);
        assert_eq!(proj.audio_tracks.len(), 1);
        assert_eq!(proj.audio_tracks[0].clips[0].id, a1_id);
        assert_eq!(proj.overlay_tracks.len(), 2);
        assert_eq!(proj.overlay_tracks[1].clips[0].id, t1_id);
    }

    #[test]
    fn short_clip_transition_clamping_and_effective_duration() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let c0 = Clip::new_video(MediaId::new(), secs(5.0));
        let c1 = Clip::new_video(MediaId::new(), TimeUs::from_millis(400));
        let c2 = Clip::new_video(MediaId::new(), secs(2.0));

        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c0 })
            .unwrap();
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c1 })
            .unwrap();
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: c2 })
            .unwrap();

        let requested = TransitionConfig::new(TransitionType::Dissolve, secs(1.0));
        stack
            .execute(
                &mut proj,
                TimelineCommand::ApplyTransitionToAll {
                    transition: Some(requested),
                },
            )
            .unwrap();

        // c0 has no transition_in; c1 clamped to c1/2 = 200ms; c2 clamped to min(c2/2, c1/2) = 200ms.
        assert_eq!(proj.main_track.clips[0].transition_in, None);
        assert_eq!(
            proj.main_track.clips[1].transition_in.unwrap().duration_us,
            TimeUs::from_millis(200)
        );
        assert_eq!(
            proj.main_track.clips[2].transition_in.unwrap().duration_us,
            TimeUs::from_millis(200)
        );

        // Verify Clip::effective_transition_in_us directly for oversized and None transitions.
        let mut clip = Clip::new_video(MediaId::new(), TimeUs::from_millis(600));
        assert_eq!(clip.effective_transition_in_us(Some(secs(2.0))), TimeUs::ZERO);
        clip.transition_in = Some(TransitionConfig::new(TransitionType::None, secs(1.0)));
        assert_eq!(clip.effective_transition_in_us(Some(secs(2.0))), TimeUs::ZERO);
        clip.transition_in = Some(TransitionConfig::new(TransitionType::CrossZoom, secs(5.0)));
        assert_eq!(
            clip.effective_transition_in_us(Some(TimeUs::from_millis(300))),
            TimeUs::from_millis(150)
        );

        // Undo and redo preserve exact per-clip clamped values.
        assert!(stack.undo(&mut proj).unwrap());
        assert_eq!(proj.main_track.clips[1].transition_in, None);
        assert!(stack.redo(&mut proj).unwrap());
        assert_eq!(
            proj.main_track.clips[1].transition_in.unwrap().duration_us,
            TimeUs::from_millis(200)
        );
    }

    #[test]
    fn speed_curve_nan_and_negative_guards() {
        let src_dur = secs(5.0);
        for bad_rate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -3.5] {
            let speed = SpeedConfig::Regular {
                rate: bad_rate,
                keep_pitch: true,
            };
            assert!(speed.speed_at(f64::NAN).is_finite());
            assert!(speed.speed_at(0.5) >= MIN_SPEED);
            assert!(speed.integrate_inverse_speed(f64::NAN).abs() < 1e-12);
            let dur = speed.output_duration_us(src_dur);
            assert!(dur.0 > 0);
            assert!(speed.source_to_output_us(secs(2.0), src_dur).0 >= 0);
            let back = speed.output_to_source_us(secs(1.0), src_dur);
            assert!((0..=src_dur.0).contains(&back.0));
        }

        let corrupted_curve = SpeedConfig::Curve {
            points: vec![
                SpeedControlPoint {
                    u: 0.0,
                    speed: f64::NAN,
                },
                SpeedControlPoint {
                    u: 0.5,
                    speed: -2.0,
                },
                SpeedControlPoint {
                    u: 1.0,
                    speed: 0.0,
                },
            ],
            preset: None,
        };
        assert!(corrupted_curve.speed_at(0.25).is_finite());
        assert!(corrupted_curve.speed_at(f64::NAN).is_finite());
        let integral = corrupted_curve.integrate_inverse_speed(1.0);
        assert!(integral.is_finite() && integral >= 0.0);
        let dur = corrupted_curve.output_duration_us(src_dur);
        assert!(dur.0 > 0);
        let mapped = corrupted_curve.output_to_source_us(TimeUs(dur.0 / 2), src_dur);
        assert!((0..=src_dur.0).contains(&mapped.0));
    }

    #[test]
    fn trim_slip_replace_respect_source_bounds() {
        let mut proj = sample_project();
        let mut stack = CommandStack::default();

        let media_a = MediaId::new();
        proj.media_durations.insert(media_a, secs(10.0));
        let mut clip = Clip::new_video(media_a, secs(4.0));
        clip.source_in_us = secs(2.0);
        clip.source_out_us = secs(6.0);
        let cid = clip.id;
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip })
            .unwrap();

        // Slip past start and end clamps strictly inside 0..=10s.
        stack
            .execute(
                &mut proj,
                TimelineCommand::SlipClip {
                    clip_id: cid,
                    source_delta_us: secs(-20.0),
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips[0].source_in_us, secs(0.0));
        assert_eq!(proj.main_track.clips[0].source_out_us, secs(4.0));

        stack
            .execute(
                &mut proj,
                TimelineCommand::SlipClip {
                    clip_id: cid,
                    source_delta_us: secs(20.0),
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips[0].source_in_us, secs(6.0));
        assert_eq!(proj.main_track.clips[0].source_out_us, secs(10.0));

        // Trim end beyond media duration clamps at media duration.
        stack
            .execute(
                &mut proj,
                TimelineCommand::TrimClip {
                    clip_id: cid,
                    edge: TrimEdge::End,
                    new_timeline_edge_us: secs(20.0),
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips[0].source_out_us, secs(10.0));

        // Replace with shorter 2.5s video keeps strictly within 0..=2.5s.
        let media_short = MediaId::new();
        stack
            .execute(
                &mut proj,
                TimelineCommand::ReplaceClip {
                    clip_id: cid,
                    new_media_ref: media_short,
                    new_media_duration_us: Some(secs(2.5)),
                    new_source_in_us: Some(secs(1.0)),
                },
            )
            .unwrap();
        assert_eq!(proj.main_track.clips[0].source_in_us, secs(0.0));
        assert_eq!(proj.main_track.clips[0].source_out_us, secs(2.5));

        // Undo restores previous 6..10s clip.
        stack.undo(&mut proj).unwrap();
        assert_eq!(proj.main_track.clips[0].source_in_us, secs(6.0));
        assert_eq!(proj.main_track.clips[0].source_out_us, secs(10.0));

        // TrimStart on an ultra-short clip (< 1ms) must never panic.
        let tiny = Clip::new_video(MediaId::new(), TimeUs(500));
        let tiny_id = tiny.id;
        stack
            .execute(&mut proj, TimelineCommand::AddMainClip { clip: tiny })
            .unwrap();
        stack
            .execute(
                &mut proj,
                TimelineCommand::TrimClip {
                    clip_id: tiny_id,
                    edge: TrimEdge::Start,
                    new_timeline_edge_us: secs(99.0),
                },
            )
            .unwrap();
        assert!(proj.main_track.clips[1].source_in_us <= proj.main_track.clips[1].source_out_us);
    }

    struct MockStoragePicker {
        folder_outcome: PickerOutcome<ExternalFolderTarget>,
        doc_outcome: PickerOutcome<String>,
        sync_error: Option<String>,
    }

    impl StoragePicker for MockStoragePicker {
        fn pick_project_folder(&self) -> PickerOutcome<ExternalFolderTarget> {
            self.folder_outcome.clone()
        }

        fn pick_export_document(
            &self,
            _suggested_name: &str,
            _mime_type: &str,
        ) -> PickerOutcome<String> {
            self.doc_outcome.clone()
        }

        fn export_project_copy(
            &self,
            _local_project_dir: &std::path::Path,
            _target: &ExternalFolderTarget,
        ) -> Result<(), TimelineError> {
            match &self.sync_error {
                Some(msg) => Err(TimelineError::Io(msg.clone())),
                None => Ok(()),
            }
        }

        fn export_video_to_gallery(
            &self,
            _local_video: &std::path::Path,
            _album_name: &str,
        ) -> Result<String, TimelineError> {
            Ok("gallery://video/1".to_string())
        }

        fn export_video_to_files(
            &self,
            _local_video: &std::path::Path,
            _suggested_name: &str,
        ) -> PickerOutcome<String> {
            self.doc_outcome.clone()
        }
    }

    #[test]
    fn atomic_backup_save_and_corrupt_main_recovery() {
        let dir = std::env::temp_dir().join(format!("kadr_bak_test_{}", uuid::Uuid::new_v4()));
        let proj_dir = ProjectStore::project_dir(&dir, "proj-123");
        let prefs = StoragePreferences::default();

        let mut p1 = sample_project();
        p1.name = "Version 1".to_string();
        p1.modified_at_epoch_ms = 1_000;
        let report1 = ProjectStore::save_project_two_tier(
            &p1,
            &proj_dir,
            SerializationFormat::Json,
            Some(b"cover-v1"),
            &prefs,
            None,
        )
        .expect("save v1");
        assert!(report1.local_path.is_file());
        assert!(!report1.external_synced);
        assert!(report1.cover_warning.is_none());

        // Second save rotates v1 into .bak.
        let mut p2 = p1.clone();
        p2.name = "Version 2".to_string();
        p2.modified_at_epoch_ms = 2_000;
        ProjectStore::save_project_two_tier(
            &p2,
            &proj_dir,
            SerializationFormat::Json,
            None,
            &prefs,
            None,
        )
        .expect("save v2");

        let bak_path = ProjectStore::backup_file_path(&proj_dir, SerializationFormat::Json);
        assert!(bak_path.is_file());

        // Corrupt primary project file -> load falls back cleanly to .bak (v1).
        std::fs::write(&report1.local_path, b"{not valid json").expect("corrupt main");
        let (recovered, from_bak) =
            ProjectStore::load_project_with_bak_fallback(&proj_dir, SerializationFormat::Json)
                .expect("recover from bak");
        assert!(from_bak);
        assert_eq!(recovered.name, "Version 1");

        // load_for_recovery also falls back cleanly to .bak when main is corrupt and no autosave exists.
        let rec = load_for_recovery(&report1.local_path, SerializationFormat::Json)
            .expect("load_for_recovery")
            .expect("recovered state");
        assert!(rec.recovered_from_autosave);
        assert_eq!(rec.project.name, "Version 1");

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn save_project_two_tier_cover_failure_is_non_fatal() {
        let dir = std::env::temp_dir().join(format!("kadr_cover_test_{}", uuid::Uuid::new_v4()));
        let proj_dir = ProjectStore::project_dir(&dir, "proj-cover");
        let cover_path = ProjectStore::cover_file_path(&proj_dir);
        // Place a directory where cover.jpg belongs so rename fails deterministically.
        std::fs::create_dir_all(&cover_path).expect("create blocking dir");

        let proj = sample_project();
        let report = ProjectStore::save_project_two_tier(
            &proj,
            &proj_dir,
            SerializationFormat::MsgPack,
            Some(b"fake-jpeg"),
            &StoragePreferences::default(),
            None,
        )
        .expect("project save must succeed despite cover failure");
        assert!(report.local_path.is_file());
        assert!(report.cover_warning.is_some());

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn storage_preferences_roundtrip_app_internal_and_external_folder() {
        let dir = std::env::temp_dir().join(format!("kadr_prefs_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");

        let defaults = StoragePreferences::load(&dir);
        assert_eq!(defaults.project_mode, SaveDestinationMode::AppInternal);
        assert_eq!(defaults.export_mode, ExportDestinationMode::GalleryPhotos);
        assert!(!defaults.remember_project_choice);

        let internal_prefs = StoragePreferences {
            project_mode: SaveDestinationMode::AppInternal,
            export_mode: ExportDestinationMode::GalleryPhotos,
            remember_project_choice: true,
            remember_export_choice: true,
        };
        let path = internal_prefs.save(&dir).expect("save internal prefs");
        assert_eq!(StoragePreferences::load(&dir), internal_prefs);

        let external_prefs = StoragePreferences {
            project_mode: SaveDestinationMode::ExternalFolder(ExternalFolderTarget {
                uri_or_bookmark: "content://tree/primary%3AKadrProjects".to_string(),
                display_name: "KadrProjects".to_string(),
            }),
            export_mode: ExportDestinationMode::ExternalFiles,
            remember_project_choice: true,
            remember_export_choice: false,
        };
        external_prefs.save(&dir).expect("save external prefs");
        assert_eq!(StoragePreferences::load(&dir), external_prefs);

        // Corrupt current prefs file -> recovers previous internal_prefs from .bak.
        std::fs::write(&path, b"corrupt-json").expect("corrupt prefs");
        assert_eq!(StoragePreferences::load(&dir), internal_prefs);

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn storage_picker_cancelled_unavailable_and_sync_failure_non_fatal() {
        let dir = std::env::temp_dir().join(format!("kadr_picker_test_{}", uuid::Uuid::new_v4()));
        let proj_dir = ProjectStore::project_dir(&dir, "proj-ext");

        let cancelled_picker = MockStoragePicker {
            folder_outcome: PickerOutcome::Cancelled,
            doc_outcome: PickerOutcome::Cancelled,
            sync_error: Some("SAF permission revoked".to_string()),
        };
        assert_eq!(
            cancelled_picker.pick_project_folder(),
            PickerOutcome::Cancelled
        );
        assert_eq!(
            cancelled_picker.pick_export_document("clip.mp4", "video/mp4"),
            PickerOutcome::Cancelled
        );

        let unavailable_picker = MockStoragePicker {
            folder_outcome: PickerOutcome::Unavailable("no picker".to_string()),
            doc_outcome: PickerOutcome::Unavailable("no picker".to_string()),
            sync_error: None,
        };
        assert!(matches!(
            unavailable_picker.pick_project_folder(),
            PickerOutcome::Unavailable(_)
        ));
        assert!(matches!(
            unavailable_picker.export_video_to_files(&proj_dir.join("out.mp4"), "out.mp4"),
            PickerOutcome::Unavailable(_)
        ));

        let ext_prefs = StoragePreferences {
            project_mode: SaveDestinationMode::ExternalFolder(ExternalFolderTarget {
                uri_or_bookmark: "bookmark-xyz".to_string(),
                display_name: "SDCard".to_string(),
            }),
            export_mode: ExportDestinationMode::ExternalFiles,
            remember_project_choice: true,
            remember_export_choice: true,
        };
        let proj = sample_project();
        let report = ProjectStore::save_project_two_tier(
            &proj,
            &proj_dir,
            SerializationFormat::Json,
            None,
            &ext_prefs,
            Some(&cancelled_picker),
        )
        .expect("external sync failure must not abort local save");
        assert!(report.local_path.is_file());
        assert!(!report.external_synced);
        assert!(report.external_warning.is_some());

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn project_store_relative_media_import_resolve_and_missing_detection() {
        let dir = std::env::temp_dir().join(format!("kadr_media_test_{}", uuid::Uuid::new_v4()));
        let src_file = dir.join("source.MP4");
        std::fs::create_dir_all(&dir).expect("create temp root");
        std::fs::write(&src_file, b"mp4-sample-bytes").expect("write source");

        let proj_dir = ProjectStore::project_dir(&dir, "../escape/proj-42");
        assert!(proj_dir.ends_with("escapeproj-42"));

        let rel = ProjectStore::import_media_to_project(&src_file, &proj_dir, "asset_01")
            .expect("import media");
        assert_eq!(rel, "media/asset_01.mp4");

        let resolved = ProjectStore::resolve_media_path(&proj_dir, &rel);
        match resolved {
            ResolvedMediaPath::Available(p) => assert!(p.is_file()),
            ResolvedMediaPath::Missing { .. } => panic!("expected available media path"),
        }

        // Deleted file resolves to Missing.
        assert!(matches!(
            ProjectStore::resolve_media_path(&proj_dir, "media/deleted_clip.mp4"),
            ResolvedMediaPath::Missing { .. }
        ));

        // Traversal attempt resolves to Missing.
        assert!(matches!(
            ProjectStore::resolve_media_path(&proj_dir, "../secret.txt"),
            ResolvedMediaPath::Missing { .. }
        ));

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
