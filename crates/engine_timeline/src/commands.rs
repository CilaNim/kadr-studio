use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::error::TimelineError;
use crate::keyframes::{ClipKeyframes, Easing, Keyframe, KeyframeProperty, KeyframeValue};
use crate::model::{
    AudioTrack, AudioTrackKind, Clip, ClipId, ClipKind, ColorGrade, CutoutConfig, MediaId,
    OverlayTrack, OverlayTrackKind, Project, TrackId, TrackLocation, Transform, TransitionConfig,
};
use crate::speed::SpeedConfig;
use crate::time::{TimeUs, FREEZE_FRAME_DURATION_US};

/// Minimum guaranteed undo/redo stack depth.
pub const MIN_UNDO_DEPTH: usize = 100;

/// Default undo/redo stack depth.
pub const DEFAULT_UNDO_DEPTH: usize = 200;

/// Minimum allowed duration for a non-empty clip (1 ms).
const MIN_CLIP_DURATION_US: TimeUs = TimeUs(1_000);

/// Which edge of a clip is being trimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrimEdge {
    Start,
    End,
}

/// High-level reversible timeline editing commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TimelineCommand {
    AddMainClip {
        clip: Clip,
    },
    InsertMainClip {
        index: usize,
        clip: Clip,
    },
    ReorderMainClip {
        clip_id: ClipId,
        to_index: usize,
    },
    AddOverlayClip {
        track_id: TrackId,
        clip: Clip,
    },
    AddAudioClip {
        track_id: TrackId,
        clip: Clip,
    },
    SplitClip {
        clip_id: ClipId,
        at_timeline_us: TimeUs,
        new_clip_id: ClipId,
    },
    TrimClip {
        clip_id: ClipId,
        edge: TrimEdge,
        new_timeline_edge_us: TimeUs,
    },
    SlipClip {
        clip_id: ClipId,
        source_delta_us: TimeUs,
    },
    DeleteClip {
        clip_id: ClipId,
    },
    ExtractClip {
        clip_id: ClipId,
        target_overlay_track_id: TrackId,
    },
    DuplicateClip {
        clip_id: ClipId,
        new_clip_id: ClipId,
    },
    ReplaceClip {
        clip_id: ClipId,
        new_media_ref: MediaId,
        new_media_duration_us: Option<TimeUs>,
        new_source_in_us: Option<TimeUs>,
    },
    FreezeFrame {
        clip_id: ClipId,
        at_timeline_us: TimeUs,
        freeze_clip_id: ClipId,
        tail_clip_id: ClipId,
    },
    ToggleReverse {
        clip_id: ClipId,
    },
    SetTransform {
        clip_id: ClipId,
        transform: Transform,
    },
    SetSpeed {
        clip_id: ClipId,
        speed: SpeedConfig,
    },
    SetColorGrade {
        clip_id: ClipId,
        color_grade: ColorGrade,
    },
    SetCutout {
        clip_id: ClipId,
        cutout: CutoutConfig,
    },
    ApplyColorToAllMain {
        color_grade: ColorGrade,
    },
    ToggleKeyframe {
        clip_id: ClipId,
        property: KeyframeProperty,
        local_us: TimeUs,
        value: KeyframeValue,
        easing: Easing,
        tolerance_us: TimeUs,
    },
    ExtractAudioFromVideo {
        clip_id: ClipId,
        target_audio_track_id: TrackId,
        new_audio_clip_id: ClipId,
    },
    ApplyTransitionToAll {
        transition: Option<TransitionConfig>,
    },
    ApplyAutoMontage {
        main_clips: Vec<Clip>,
        audio_clips: Vec<Clip>,
        text_clips: Vec<Clip>,
    },
}

/// Compact track container identifier (independent of transient Vec indices).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackRef {
    Main,
    Overlay(TrackId),
    Audio(TrackId),
}

impl From<TrackLocation> for TrackRef {
    fn from(loc: TrackLocation) -> Self {
        match loc {
            TrackLocation::Main(_) => Self::Main,
            TrackLocation::Overlay { track_id, .. } => Self::Overlay(track_id),
            TrackLocation::Audio { track_id, .. } => Self::Audio(track_id),
        }
    }
}

/// Snapshot of a single keyframe entry before/after a toggle operation.
#[derive(Debug, Clone, PartialEq)]
enum KeyframeSnapshot {
    Position(Keyframe<crate::keyframes::Vec2>),
    Scale(Keyframe<f64>),
    Rotation(Keyframe<f64>),
    Opacity(Keyframe<f64>),
    Volume(Keyframe<f64>),
}

/// Compact reversible diff stored inside [`CommandStack`].
/// Never clones the full [`Project`].
#[derive(Debug, Clone)]
enum CommandDiff {
    InsertClip {
        track: TrackRef,
        index: usize,
        clip: Clip,
        created_overlay_track: Option<(usize, OverlayTrack)>,
    },
    RemoveClip {
        track: TrackRef,
        index: usize,
        clip: Clip,
    },
    ReorderMain {
        from_index: usize,
        to_index: usize,
    },
    ReplaceClipSlots {
        track: TrackRef,
        index: usize,
        old_clips: Vec<Clip>,
        new_clips: Vec<Clip>,
    },
    UpdateTiming {
        track: TrackRef,
        clip_id: ClipId,
        old_start: TimeUs,
        old_in: TimeUs,
        old_out: TimeUs,
        old_keyframes: ClipKeyframes,
        new_start: TimeUs,
        new_in: TimeUs,
        new_out: TimeUs,
        new_keyframes: ClipKeyframes,
    },
    ExtractToOverlay {
        main_index: usize,
        overlay_track_id: TrackId,
        overlay_clip_index: usize,
        created_track: Option<OverlayTrack>,
        original_start_us: TimeUs,
    },
    ReplaceMedia {
        clip_id: ClipId,
        old_media_ref: Option<MediaId>,
        old_source_in: TimeUs,
        old_source_out: TimeUs,
        old_media_entry: Option<(MediaId, Option<TimeUs>)>,
        new_media_ref: MediaId,
        new_source_in: TimeUs,
        new_source_out: TimeUs,
        new_media_entry: Option<(MediaId, TimeUs)>,
    },
    ToggleReverse {
        clip_id: ClipId,
    },
    SetTransform {
        clip_id: ClipId,
        old: Transform,
        new: Transform,
    },
    SetSpeed {
        clip_id: ClipId,
        old: SpeedConfig,
        new: SpeedConfig,
    },
    SetColorGrade {
        clip_id: ClipId,
        old: ColorGrade,
        new: ColorGrade,
    },
    SetCutout {
        clip_id: ClipId,
        old: CutoutConfig,
        new: CutoutConfig,
    },
    ApplyColorAllMain {
        old_grades: Vec<(ClipId, ColorGrade)>,
        new_grade: ColorGrade,
    },
    ToggleKeyframe {
        clip_id: ClipId,
        property: KeyframeProperty,
        added: Option<KeyframeSnapshot>,
        removed: Option<KeyframeSnapshot>,
    },
    ExtractAudio {
        video_clip_id: ClipId,
        old_video_muted: bool,
        audio_track_id: TrackId,
        audio_clip: Clip,
        audio_clip_index: usize,
        created_track: Option<AudioTrack>,
    },
    ApplyTransitionAllMain {
        old_transitions: Vec<(ClipId, Option<TransitionConfig>)>,
        new_transitions: Vec<(ClipId, Option<TransitionConfig>)>,
    },
    ApplyAutoMontage {
        old_main_clips: Vec<Clip>,
        old_audio_tracks: Vec<(TrackId, Vec<Clip>)>,
        old_text_tracks: Vec<(TrackId, Vec<Clip>)>,
        created_audio_track: Option<AudioTrack>,
        created_text_track: Option<OverlayTrack>,
        target_audio_track_id: Option<TrackId>,
        target_text_track_id: Option<TrackId>,
        new_main_clips: Vec<Clip>,
        new_audio_clips: Vec<Clip>,
        new_text_clips: Vec<Clip>,
    },
}

/// Bounded undo/redo stack holding compact reversible diffs.
#[derive(Debug, Clone)]
pub struct CommandStack {
    undo_stack: VecDeque<CommandDiff>,
    redo_stack: Vec<CommandDiff>,
    max_depth: usize,
}

impl Default for CommandStack {
    fn default() -> Self {
        Self::new(DEFAULT_UNDO_DEPTH)
    }
}

impl CommandStack {
    /// Creates a new command stack with capacity clamped to at least [`MIN_UNDO_DEPTH`] (100).
    pub fn new(max_depth: usize) -> Self {
        let clamped = max_depth.max(MIN_UNDO_DEPTH);
        Self {
            undo_stack: VecDeque::with_capacity(clamped.min(256)),
            redo_stack: Vec::new(),
            max_depth: clamped,
        }
    }

    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Executes a command against `project`, pushing its compact reversible diff onto the undo stack.
    pub fn execute(
        &mut self,
        project: &mut Project,
        cmd: TimelineCommand,
    ) -> Result<(), TimelineError> {
        let diff = apply_command(project, cmd)?;
        self.redo_stack.clear();
        if self.undo_stack.len() >= self.max_depth {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(diff);
        Ok(())
    }

    /// Undoes the most recent command. Returns `true` if a command was undone.
    pub fn undo(&mut self, project: &mut Project) -> Result<bool, TimelineError> {
        let Some(diff) = self.undo_stack.pop_back() else {
            return Ok(false);
        };
        revert_diff(project, &diff)?;
        self.redo_stack.push(diff);
        Ok(true)
    }

    /// Re-applies the most recently undone command. Returns `true` if a command was redone.
    pub fn redo(&mut self, project: &mut Project) -> Result<bool, TimelineError> {
        let Some(diff) = self.redo_stack.pop() else {
            return Ok(false);
        };
        reapply_diff(project, &diff)?;
        if self.undo_stack.len() >= self.max_depth {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(diff);
        Ok(true)
    }
}

fn apply_command(project: &mut Project, cmd: TimelineCommand) -> Result<CommandDiff, TimelineError> {
    match cmd {
        TimelineCommand::AddMainClip { clip } => {
            clip.validate()?;
            let index = project.main_track.clips.len();
            project.main_track.clips.push(clip.clone());
            project.main_track.ripple_reflow();
            Ok(CommandDiff::InsertClip {
                track: TrackRef::Main,
                index,
                clip: project.main_track.clips[index].clone(),
                created_overlay_track: None,
            })
        }

        TimelineCommand::InsertMainClip { index, clip } => {
            clip.validate()?;
            let len = project.main_track.clips.len();
            if index > len {
                return Err(TimelineError::IndexOutOfBounds { index, len });
            }
            project.main_track.clips.insert(index, clip);
            project.main_track.ripple_reflow();
            Ok(CommandDiff::InsertClip {
                track: TrackRef::Main,
                index,
                clip: project.main_track.clips[index].clone(),
                created_overlay_track: None,
            })
        }

        TimelineCommand::ReorderMainClip { clip_id, to_index } => {
            let from_index = project
                .main_track
                .find_clip_index(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let len = project.main_track.clips.len();
            if to_index >= len {
                return Err(TimelineError::IndexOutOfBounds {
                    index: to_index,
                    len,
                });
            }
            let clip = project.main_track.clips.remove(from_index);
            project.main_track.clips.insert(to_index, clip);
            project.main_track.ripple_reflow();
            Ok(CommandDiff::ReorderMain {
                from_index,
                to_index,
            })
        }

        TimelineCommand::AddOverlayClip { track_id, clip } => {
            clip.validate()?;
            let track = project
                .overlay_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or(TimelineError::TrackNotFound(track_id))?;
            let index = track.clips.len();
            track.clips.push(clip.clone());
            Ok(CommandDiff::InsertClip {
                track: TrackRef::Overlay(track_id),
                index,
                clip,
                created_overlay_track: None,
            })
        }

        TimelineCommand::AddAudioClip { track_id, clip } => {
            clip.validate()?;
            let track = project
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or(TimelineError::TrackNotFound(track_id))?;
            let index = track.clips.len();
            track.clips.push(clip.clone());
            Ok(CommandDiff::InsertClip {
                track: TrackRef::Audio(track_id),
                index,
                clip,
                created_overlay_track: None,
            })
        }

        TimelineCommand::SplitClip {
            clip_id,
            at_timeline_us,
            new_clip_id,
        } => {
            let (orig, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let orig_clip = orig.clone();
            let start = orig_clip.timeline_start_us;
            let end = orig_clip.timeline_end_us();
            if at_timeline_us <= start || at_timeline_us >= end {
                return Err(TimelineError::InvalidSplitPosition {
                    clip_id,
                    at_us: at_timeline_us,
                    start_us: start,
                    end_us: end,
                });
            }

            let (left, right) = split_clip_pair(&orig_clip, at_timeline_us, new_clip_id);
            let (track, index) = track_and_index(loc);
            replace_clip_slots(project, track, index, 1, vec![left.clone(), right.clone()])?;
            Ok(CommandDiff::ReplaceClipSlots {
                track,
                index,
                old_clips: vec![orig_clip],
                new_clips: vec![left, right],
            })
        }

        TimelineCommand::TrimClip {
            clip_id,
            edge,
            new_timeline_edge_us,
        } => {
            let (clip_ref, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let media_limit = clip_ref
                .media_ref
                .and_then(|m| project.media_durations.get(&m).copied());
            let old_start = clip_ref.timeline_start_us;
            let old_in = clip_ref.source_in_us;
            let old_out = clip_ref.source_out_us;
            let old_kf = clip_ref.keyframes.clone();
            let src_dur = clip_ref.source_duration_us();
            let cur_dur = clip_ref.timeline_duration_us();
            let cur_end = old_start + cur_dur;

            let mut new_start = old_start;
            let mut new_in = old_in;
            let mut new_out = old_out;
            let mut new_kf = old_kf.clone();

            match edge {
                TrimEdge::Start => {
                    let max_start = (cur_end - MIN_CLIP_DURATION_US).max_zero();
                    let clamped_edge = new_timeline_edge_us.clamp(TimeUs::ZERO, max_start);
                    let delta_out = clamped_edge - old_start;
                    let delta_src = if clip_ref.frozen {
                        delta_out
                    } else {
                        clip_ref
                            .speed
                            .output_to_source_us(delta_out.max_zero(), src_dur)
                    };

                    if delta_out >= TimeUs::ZERO {
                        // Trimming inward (shortening from the start).
                        let min_span = MIN_CLIP_DURATION_US.min(src_dur.max_zero());
                        if clip_ref.reversed {
                            new_out = (old_out - delta_src).max(old_in + min_span);
                        } else {
                            new_in = (old_in + delta_src).min(old_out - min_span);
                        }
                        let (_, right_kf) = old_kf.split_at(delta_out);
                        new_kf = right_kf;
                        if !matches!(loc, TrackLocation::Main(_)) {
                            new_start = clamped_edge;
                        }
                    } else {
                        // Extending outward (revealing earlier source material).
                        let extend_out = old_start - clamped_edge;
                        let extend_src = if clip_ref.frozen {
                            extend_out
                        } else {
                            clip_ref
                                .speed
                                .output_to_source_us(extend_out, src_dur)
                        };
                        let actual_extend_src = if clip_ref.reversed {
                            let max_ext = media_limit.map_or(extend_src, |lim| (lim - old_out).max_zero());
                            extend_src.min(max_ext)
                        } else {
                            extend_src.min(old_in.max_zero())
                        };
                        if clip_ref.reversed {
                            new_out = old_out + actual_extend_src;
                        } else {
                            new_in = old_in - actual_extend_src;
                        }
                        let shift_out = if clip_ref.frozen {
                            actual_extend_src
                        } else {
                            clip_ref
                                .speed
                                .source_to_output_us(actual_extend_src, src_dur)
                        };
                        shift_all_keyframes(&mut new_kf, shift_out);
                        if !matches!(loc, TrackLocation::Main(_)) {
                            new_start = (old_start - shift_out).max_zero();
                        }
                    }
                }
                TrimEdge::End => {
                    let min_end = old_start + MIN_CLIP_DURATION_US;
                    let clamped_edge = new_timeline_edge_us.max(min_end);
                    let new_out_dur = clamped_edge - old_start;
                    if new_out_dur <= cur_dur {
                        let keep_src = if clip_ref.frozen {
                            new_out_dur
                        } else {
                            clip_ref.speed.output_to_source_us(new_out_dur, src_dur)
                        };
                        if clip_ref.reversed {
                            new_in = (old_out - keep_src).min(old_out - MIN_CLIP_DURATION_US);
                        } else {
                            new_out = (old_in + keep_src).max(old_in + MIN_CLIP_DURATION_US);
                        }
                        let (left_kf, _) = old_kf.split_at(new_out_dur);
                        new_kf = left_kf;
                    } else {
                        let extra_out = new_out_dur - cur_dur;
                        let extra_src = if clip_ref.frozen {
                            extra_out
                        } else {
                            clip_ref.speed.output_to_source_us(extra_out, src_dur)
                        };
                        if clip_ref.reversed {
                            let max_ext = old_in.max_zero();
                            new_in = old_in - extra_src.min(max_ext);
                        } else {
                            let max_ext = media_limit.map_or(extra_src, |lim| (lim - old_out).max_zero());
                            new_out = old_out + extra_src.min(max_ext);
                        }
                    }
                }
            }

            let track = TrackRef::from(loc);
            let (clip_mut, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            clip_mut.timeline_start_us = new_start;
            clip_mut.source_in_us = new_in;
            clip_mut.source_out_us = new_out;
            clip_mut.keyframes = new_kf.clone();
            if track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }

            Ok(CommandDiff::UpdateTiming {
                track,
                clip_id,
                old_start,
                old_in,
                old_out,
                old_keyframes: old_kf,
                new_start,
                new_in,
                new_out,
                new_keyframes: new_kf,
            })
        }

        TimelineCommand::SlipClip {
            clip_id,
            source_delta_us,
        } => {
            let (clip_ref, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let media_limit = clip_ref
                .media_ref
                .and_then(|m| project.media_durations.get(&m).copied());
            let old_start = clip_ref.timeline_start_us;
            let old_in = clip_ref.source_in_us;
            let old_out = clip_ref.source_out_us;
            let span = old_out - old_in;

            let min_delta = (-old_in.0).min(0);
            let max_delta = media_limit.map_or(i64::MAX, |lim| (lim.0 - old_out.0).max(0));
            let clamped_delta = TimeUs(source_delta_us.0.clamp(min_delta, max_delta));
            let new_in = old_in + clamped_delta;
            let new_out = new_in + span;
            let kf = clip_ref.keyframes.clone();

            let (clip_mut, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            clip_mut.source_in_us = new_in;
            clip_mut.source_out_us = new_out;

            Ok(CommandDiff::UpdateTiming {
                track: TrackRef::from(loc),
                clip_id,
                old_start,
                old_in,
                old_out,
                old_keyframes: kf.clone(),
                new_start: old_start,
                new_in,
                new_out,
                new_keyframes: kf,
            })
        }

        TimelineCommand::DeleteClip { clip_id } => {
            let (_, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let (track, index) = track_and_index(loc);
            let removed = remove_clip_at(project, track, index)?;
            if track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(CommandDiff::RemoveClip {
                track,
                index,
                clip: removed,
            })
        }

        TimelineCommand::ExtractClip {
            clip_id,
            target_overlay_track_id,
        } => {
            let main_index = project
                .main_track
                .find_clip_index(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let mut clip = project.main_track.clips.remove(main_index);
            let original_start_us = clip.timeline_start_us;
            project.main_track.ripple_reflow();

            let created_track = if project
                .overlay_tracks
                .iter()
                .any(|t| t.id == target_overlay_track_id)
            {
                None
            } else {
                let kind = match clip.kind {
                    ClipKind::Photo => OverlayTrackKind::Photo,
                    ClipKind::Gif => OverlayTrackKind::Gif,
                    ClipKind::Sticker => OverlayTrackKind::Sticker,
                    ClipKind::Text => OverlayTrackKind::Text,
                    _ => OverlayTrackKind::Video,
                };
                let next_z = project
                    .overlay_tracks
                    .iter()
                    .map(|t| t.z_index)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let mut track = OverlayTrack::new("Overlay", kind, next_z);
                track.id = target_overlay_track_id;
                project.overlay_tracks.push(track.clone());
                Some(track)
            };

            let target = project
                .overlay_tracks
                .iter_mut()
                .find(|t| t.id == target_overlay_track_id)
                .ok_or(TimelineError::TrackNotFound(target_overlay_track_id))?;
            clip.timeline_start_us = original_start_us;
            let overlay_clip_index = target.clips.len();
            target.clips.push(clip);

            Ok(CommandDiff::ExtractToOverlay {
                main_index,
                overlay_track_id: target_overlay_track_id,
                overlay_clip_index,
                created_track,
                original_start_us,
            })
        }

        TimelineCommand::DuplicateClip {
            clip_id,
            new_clip_id,
        } => {
            let (orig, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let mut copy = orig.clone();
            copy.id = new_clip_id;
            let (track, index) = track_and_index(loc);
            let insert_idx = index + 1;
            if track != TrackRef::Main {
                copy.timeline_start_us = orig.timeline_end_us();
            }
            insert_clip_at(project, track, insert_idx, copy.clone())?;
            if track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(CommandDiff::InsertClip {
                track,
                index: insert_idx,
                clip: copy,
                created_overlay_track: None,
            })
        }

        TimelineCommand::ReplaceClip {
            clip_id,
            new_media_ref,
            new_media_duration_us,
            new_source_in_us,
        } => {
            let (clip_ref, _) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let old_media_ref = clip_ref.media_ref;
            let old_source_in = clip_ref.source_in_us;
            let old_source_out = clip_ref.source_out_us;
            let clip_kind = clip_ref.kind;
            let clip_frozen = clip_ref.frozen;
            let preserved_span = (old_source_out - old_source_in).max_zero();

            // Preserve duration, speed, color_grade, mask, chroma_key, keyframes, transform, fx, transitions.
            let mut new_source_in = new_source_in_us.unwrap_or(old_source_in).max_zero();
            let mut new_source_out = new_source_in + preserved_span;
            if let Some(media_dur) = new_media_duration_us {
                let media_dur = media_dur.max_zero();
                if media_dur.0 > 0 && clip_kind != ClipKind::Photo && !clip_frozen {
                    if media_dur >= preserved_span {
                        // Shift window earlier if needed so both duration and 0..=media_dur hold.
                        if new_source_out > media_dur {
                            new_source_in = (media_dur - preserved_span).max_zero();
                            new_source_out = new_source_in + preserved_span;
                        }
                    } else {
                        // Replacement media is shorter than slot: keep strictly within 0..=media_dur.
                        new_source_in = TimeUs::ZERO;
                        new_source_out = media_dur;
                    }
                }
            }

            let old_media_entry = new_media_duration_us.map(|_| {
                (
                    new_media_ref,
                    project.media_durations.get(&new_media_ref).copied(),
                )
            });
            let new_media_entry = new_media_duration_us.map(|d| (new_media_ref, d));

            let (clip_mut, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            clip_mut.media_ref = Some(new_media_ref);
            clip_mut.source_in_us = new_source_in;
            clip_mut.source_out_us = new_source_out;
            if let Some((mid, dur)) = new_media_entry {
                project.media_durations.insert(mid, dur);
            }

            Ok(CommandDiff::ReplaceMedia {
                clip_id,
                old_media_ref,
                old_source_in,
                old_source_out,
                old_media_entry,
                new_media_ref,
                new_source_in,
                new_source_out,
                new_media_entry,
            })
        }

        TimelineCommand::FreezeFrame {
            clip_id,
            at_timeline_us,
            freeze_clip_id,
            tail_clip_id,
        } => {
            let (orig, loc) = project
                .find_clip(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let orig_clip = orig.clone();
            let start = orig_clip.timeline_start_us;
            let end = orig_clip.timeline_end_us();
            if at_timeline_us < start || at_timeline_us > end {
                return Err(TimelineError::InvalidSplitPosition {
                    clip_id,
                    at_us: at_timeline_us,
                    start_us: start,
                    end_us: end,
                });
            }

            let (track, index) = track_and_index(loc);
            let local_out = at_timeline_us - start;
            let src_dur = orig_clip.source_duration_us();
            let src_offset = if orig_clip.frozen {
                local_out
            } else {
                orig_clip.speed.output_to_source_us(local_out, src_dur)
            };
            let freeze_src_us = if orig_clip.reversed {
                (orig_clip.source_out_us - src_offset)
                    .clamp(orig_clip.source_in_us, orig_clip.source_out_us)
            } else {
                (orig_clip.source_in_us + src_offset)
                    .clamp(orig_clip.source_in_us, orig_clip.source_out_us)
            };

            let mut freeze_clip = orig_clip.clone();
            freeze_clip.id = freeze_clip_id;
            freeze_clip.timeline_start_us = at_timeline_us;
            freeze_clip.source_in_us = freeze_src_us;
            freeze_clip.source_out_us = freeze_src_us + FREEZE_FRAME_DURATION_US;
            freeze_clip.speed = SpeedConfig::default();
            freeze_clip.reversed = false;
            freeze_clip.frozen = true;
            freeze_clip.keyframes = ClipKeyframes::default();
            freeze_clip.audio.muted = true;
            freeze_clip.audio.beat_markers.clear();
            freeze_clip.transition_in = None;
            freeze_clip.transition_out = None;

            let new_clips = if at_timeline_us == start {
                let mut shifted = orig_clip.clone();
                shifted.timeline_start_us = start + FREEZE_FRAME_DURATION_US;
                vec![freeze_clip, shifted]
            } else if at_timeline_us == end {
                vec![orig_clip.clone(), freeze_clip]
            } else {
                let (left, mut right) = split_clip_pair(&orig_clip, at_timeline_us, tail_clip_id);
                right.timeline_start_us = at_timeline_us + FREEZE_FRAME_DURATION_US;
                vec![left, freeze_clip, right]
            };

            replace_clip_slots(project, track, index, 1, new_clips.clone())?;
            Ok(CommandDiff::ReplaceClipSlots {
                track,
                index,
                old_clips: vec![orig_clip],
                new_clips,
            })
        }

        TimelineCommand::ToggleReverse { clip_id } => {
            let (clip, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            clip.reversed = !clip.reversed;
            Ok(CommandDiff::ToggleReverse { clip_id })
        }

        TimelineCommand::SetTransform { clip_id, transform } => {
            let (clip, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let old = clip.transform;
            clip.transform = transform;
            Ok(CommandDiff::SetTransform {
                clip_id,
                old,
                new: transform,
            })
        }

        TimelineCommand::SetSpeed { clip_id, speed } => {
            // Validate speed config before mutating.
            match &speed {
                SpeedConfig::Regular { rate, keep_pitch } => {
                    SpeedConfig::regular(*rate, *keep_pitch)?;
                }
                SpeedConfig::Curve { points, preset } => {
                    SpeedConfig::curve(points.clone(), *preset)?;
                }
            }
            let (clip, loc) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let old = clip.speed.clone();
            clip.speed = speed.clone();
            if matches!(loc, TrackLocation::Main(_)) {
                project.main_track.ripple_reflow();
            }
            Ok(CommandDiff::SetSpeed {
                clip_id,
                old,
                new: speed,
            })
        }

        TimelineCommand::SetColorGrade {
            clip_id,
            color_grade,
        } => {
            color_grade.curves.validate()?;
            let (clip, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let old = clip.color_grade.clone();
            clip.color_grade = color_grade.clone();
            Ok(CommandDiff::SetColorGrade {
                clip_id,
                old,
                new: color_grade,
            })
        }

        TimelineCommand::SetCutout { clip_id, cutout } => {
            let new = cutout.clamped();
            let (clip, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let old = clip.cutout;
            clip.cutout = new;
            Ok(CommandDiff::SetCutout { clip_id, old, new })
        }

        TimelineCommand::ApplyColorToAllMain { color_grade } => {
            color_grade.curves.validate()?;
            let mut old_grades = Vec::with_capacity(project.main_track.clips.len());
            for clip in &mut project.main_track.clips {
                old_grades.push((clip.id, clip.color_grade.clone()));
                clip.color_grade = color_grade.clone();
            }
            Ok(CommandDiff::ApplyColorAllMain {
                old_grades,
                new_grade: color_grade,
            })
        }

        TimelineCommand::ToggleKeyframe {
            clip_id,
            property,
            local_us,
            value,
            easing,
            tolerance_us,
        } => {
            if !value.matches(property) {
                return Err(TimelineError::UnsupportedOperation(
                    "keyframe value type does not match property".to_string(),
                ));
            }
            let (clip, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            let (added, removed) =
                toggle_keyframe_with_snapshot(&mut clip.keyframes, property, local_us, value, tolerance_us, easing);
            Ok(CommandDiff::ToggleKeyframe {
                clip_id,
                property,
                added,
                removed,
            })
        }

        TimelineCommand::ExtractAudioFromVideo {
            clip_id,
            target_audio_track_id,
            new_audio_clip_id,
        } => {
            let (video, _) = project
                .find_clip_mut(clip_id)
                .ok_or(TimelineError::ClipNotFound(clip_id))?;
            if video.kind != ClipKind::Video {
                return Err(TimelineError::UnsupportedOperation(
                    "ExtractAudioFromVideo requires a Video clip".to_string(),
                ));
            }
            let old_video_muted = video.audio.muted;
            let media_ref = video.media_ref;
            let start = video.timeline_start_us;
            let src_in = video.source_in_us;
            let src_out = video.source_out_us;
            let speed = video.speed.clone();
            let reversed = video.reversed;
            let audio_cfg = video.audio.clone();
            let vol_kf = video.keyframes.volume.clone();
            video.audio.muted = true;

            let mut audio_clip =
                Clip::new_with_kind(ClipKind::Audio, media_ref, (src_out - src_in).max_zero());
            audio_clip.id = new_audio_clip_id;
            audio_clip.timeline_start_us = start;
            audio_clip.source_in_us = src_in;
            audio_clip.source_out_us = src_out;
            audio_clip.speed = speed;
            audio_clip.reversed = reversed;
            audio_clip.audio = audio_cfg;
            audio_clip.audio.muted = false;
            audio_clip.keyframes.volume = vol_kf;

            let created_track = if project
                .audio_tracks
                .iter()
                .any(|t| t.id == target_audio_track_id)
            {
                None
            } else {
                let mut track = AudioTrack::new("Extracted Audio", AudioTrackKind::Extracted);
                track.id = target_audio_track_id;
                project.audio_tracks.push(track.clone());
                Some(track)
            };

            let track = project
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == target_audio_track_id)
                .ok_or(TimelineError::TrackNotFound(target_audio_track_id))?;
            let audio_clip_index = track.clips.len();
            track.clips.push(audio_clip.clone());

            Ok(CommandDiff::ExtractAudio {
                video_clip_id: clip_id,
                old_video_muted,
                audio_track_id: target_audio_track_id,
                audio_clip,
                audio_clip_index,
                created_track,
            })
        }

        TimelineCommand::ApplyTransitionToAll { transition } => {
            let mut old_transitions = Vec::with_capacity(project.main_track.clips.len());
            let mut new_transitions = Vec::with_capacity(project.main_track.clips.len());
            let mut prev_dur: Option<TimeUs> = None;
            for (idx, clip) in project.main_track.clips.iter_mut().enumerate() {
                let curr_dur = clip.timeline_duration_us();
                if idx > 0 {
                    old_transitions.push((clip.id, clip.transition_in));
                    let clamped_tr = transition.map(|mut tr| {
                        let prev_half = TimeUs(prev_dur.unwrap_or(curr_dur).0.max(0) / 2);
                        let curr_half = TimeUs(curr_dur.0.max(0) / 2);
                        let max_dur = curr_half.min(prev_half);
                        tr.duration_us = tr.duration_us.clamp(TimeUs::ZERO, max_dur);
                        tr
                    });
                    clip.transition_in = clamped_tr;
                    new_transitions.push((clip.id, clamped_tr));
                }
                prev_dur = Some(curr_dur);
            }
            Ok(CommandDiff::ApplyTransitionAllMain {
                old_transitions,
                new_transitions,
            })
        }

        TimelineCommand::ApplyAutoMontage {
            main_clips,
            audio_clips,
            text_clips,
        } => {
            for clip in main_clips
                .iter()
                .chain(audio_clips.iter())
                .chain(text_clips.iter())
            {
                clip.validate()?;
            }

            let old_main_clips = std::mem::replace(&mut project.main_track.clips, main_clips);
            project.main_track.ripple_reflow();
            let new_main_clips = project.main_track.clips.clone();

            let mut old_audio_tracks = Vec::with_capacity(project.audio_tracks.len());
            for track in &mut project.audio_tracks {
                old_audio_tracks.push((track.id, std::mem::take(&mut track.clips)));
            }
            let mut created_audio_track = None;
            let target_audio_track_id = if !audio_clips.is_empty() {
                if let Some(track) = project.audio_tracks.first_mut() {
                    track.clips = audio_clips.clone();
                    Some(track.id)
                } else {
                    let mut track = AudioTrack::new("Auto-Montage Audio", AudioTrackKind::Music);
                    track.clips = audio_clips.clone();
                    let tid = track.id;
                    created_audio_track = Some(track.clone());
                    project.audio_tracks.push(track);
                    Some(tid)
                }
            } else {
                None
            };

            let mut old_text_tracks = Vec::new();
            for track in &mut project.overlay_tracks {
                if track.kind == OverlayTrackKind::Text {
                    old_text_tracks.push((track.id, std::mem::take(&mut track.clips)));
                }
            }
            let mut created_text_track = None;
            let target_text_track_id = if !text_clips.is_empty() {
                if let Some(track) = project
                    .overlay_tracks
                    .iter_mut()
                    .find(|t| t.kind == OverlayTrackKind::Text)
                {
                    track.clips = text_clips.clone();
                    Some(track.id)
                } else {
                    let next_z = project
                        .overlay_tracks
                        .iter()
                        .map(|t| t.z_index)
                        .max()
                        .unwrap_or(0)
                        + 1;
                    let mut track =
                        OverlayTrack::new("Auto-Montage Subtitles", OverlayTrackKind::Text, next_z);
                    track.clips = text_clips.clone();
                    let tid = track.id;
                    created_text_track = Some(track.clone());
                    project.overlay_tracks.push(track);
                    Some(tid)
                }
            } else {
                None
            };

            Ok(CommandDiff::ApplyAutoMontage {
                old_main_clips,
                old_audio_tracks,
                old_text_tracks,
                created_audio_track,
                created_text_track,
                target_audio_track_id,
                target_text_track_id,
                new_main_clips,
                new_audio_clips: audio_clips,
                new_text_clips: text_clips,
            })
        }
    }
}

fn revert_diff(project: &mut Project, diff: &CommandDiff) -> Result<(), TimelineError> {
    match diff {
        CommandDiff::InsertClip {
            track,
            index,
            created_overlay_track,
            ..
        } => {
            remove_clip_at(project, *track, *index)?;
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            if let Some((_, ot)) = created_overlay_track {
                project.overlay_tracks.retain(|t| t.id != ot.id);
            }
            Ok(())
        }
        CommandDiff::RemoveClip { track, index, clip } => {
            insert_clip_at(project, *track, *index, clip.clone())?;
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::ReorderMain {
            from_index,
            to_index,
        } => {
            let clip = project.main_track.clips.remove(*to_index);
            project.main_track.clips.insert(*from_index, clip);
            project.main_track.ripple_reflow();
            Ok(())
        }
        CommandDiff::ReplaceClipSlots {
            track,
            index,
            old_clips,
            new_clips,
        } => {
            replace_clip_slots(project, *track, *index, new_clips.len(), old_clips.clone())?;
            Ok(())
        }
        CommandDiff::UpdateTiming {
            track,
            clip_id,
            old_start,
            old_in,
            old_out,
            old_keyframes,
            ..
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.timeline_start_us = *old_start;
            clip.source_in_us = *old_in;
            clip.source_out_us = *old_out;
            clip.keyframes = old_keyframes.clone();
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::ExtractToOverlay {
            main_index,
            overlay_track_id,
            overlay_clip_index,
            created_track,
            original_start_us,
            ..
        } => {
            let track = project
                .overlay_tracks
                .iter_mut()
                .find(|t| t.id == *overlay_track_id)
                .ok_or(TimelineError::TrackNotFound(*overlay_track_id))?;
            let mut clip = track.clips.remove(*overlay_clip_index);
            clip.timeline_start_us = *original_start_us;
            if let Some(created) = created_track {
                project.overlay_tracks.retain(|t| t.id != created.id);
            }
            project.main_track.clips.insert(*main_index, clip);
            project.main_track.ripple_reflow();
            Ok(())
        }
        CommandDiff::ReplaceMedia {
            clip_id,
            old_media_ref,
            old_source_in,
            old_source_out,
            old_media_entry,
            ..
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.media_ref = *old_media_ref;
            clip.source_in_us = *old_source_in;
            clip.source_out_us = *old_source_out;
            if let Some((mid, prev_dur)) = old_media_entry {
                match prev_dur {
                    Some(d) => {
                        project.media_durations.insert(*mid, *d);
                    }
                    None => {
                        project.media_durations.remove(mid);
                    }
                }
            }
            Ok(())
        }
        CommandDiff::ToggleReverse { clip_id } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.reversed = !clip.reversed;
            Ok(())
        }
        CommandDiff::SetTransform { clip_id, old, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.transform = *old;
            Ok(())
        }
        CommandDiff::SetSpeed { clip_id, old, .. } => {
            let (clip, loc) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.speed = old.clone();
            if matches!(loc, TrackLocation::Main(_)) {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::SetColorGrade { clip_id, old, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.color_grade = old.clone();
            Ok(())
        }
        CommandDiff::SetCutout { clip_id, old, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.cutout = *old;
            Ok(())
        }
        CommandDiff::ApplyColorAllMain { old_grades, .. } => {
            for (cid, grade) in old_grades {
                if let Some(idx) = project.main_track.find_clip_index(*cid) {
                    project.main_track.clips[idx].color_grade = grade.clone();
                }
            }
            Ok(())
        }
        CommandDiff::ToggleKeyframe {
            clip_id,
            property,
            added,
            removed,
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            if let Some(snap) = added {
                remove_snapshot(&mut clip.keyframes, *property, snap);
            }
            if let Some(snap) = removed {
                insert_snapshot(&mut clip.keyframes, snap.clone());
            }
            Ok(())
        }
        CommandDiff::ExtractAudio {
            video_clip_id,
            old_video_muted,
            audio_track_id,
            audio_clip_index,
            created_track,
            ..
        } => {
            let track = project
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == *audio_track_id)
                .ok_or(TimelineError::TrackNotFound(*audio_track_id))?;
            track.clips.remove(*audio_clip_index);
            if let Some(created) = created_track {
                project.audio_tracks.retain(|t| t.id != created.id);
            }
            let (video, _) = project
                .find_clip_mut(*video_clip_id)
                .ok_or(TimelineError::ClipNotFound(*video_clip_id))?;
            video.audio.muted = *old_video_muted;
            Ok(())
        }
        CommandDiff::ApplyTransitionAllMain {
            old_transitions, ..
        } => {
            for (cid, tr) in old_transitions {
                if let Some(idx) = project.main_track.find_clip_index(*cid) {
                    project.main_track.clips[idx].transition_in = *tr;
                }
            }
            Ok(())
        }
        CommandDiff::ApplyAutoMontage {
            old_main_clips,
            old_audio_tracks,
            old_text_tracks,
            created_audio_track,
            created_text_track,
            ..
        } => {
            project.main_track.clips = old_main_clips.clone();
            project.main_track.ripple_reflow();

            if let Some(created) = created_audio_track {
                project.audio_tracks.retain(|t| t.id != created.id);
            }
            for (tid, prev_clips) in old_audio_tracks {
                if let Some(track) = project.audio_tracks.iter_mut().find(|t| t.id == *tid) {
                    track.clips = prev_clips.clone();
                }
            }

            if let Some(created) = created_text_track {
                project.overlay_tracks.retain(|t| t.id != created.id);
            }
            for (tid, prev_clips) in old_text_tracks {
                if let Some(track) = project.overlay_tracks.iter_mut().find(|t| t.id == *tid) {
                    track.clips = prev_clips.clone();
                }
            }
            Ok(())
        }
    }
}

fn reapply_diff(project: &mut Project, diff: &CommandDiff) -> Result<(), TimelineError> {
    match diff {
        CommandDiff::InsertClip {
            track,
            index,
            clip,
            created_overlay_track,
        } => {
            if let Some((t_idx, ot)) = created_overlay_track {
                project.overlay_tracks.insert(*t_idx, ot.clone());
            }
            insert_clip_at(project, *track, *index, clip.clone())?;
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::RemoveClip { track, index, .. } => {
            remove_clip_at(project, *track, *index)?;
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::ReorderMain {
            from_index,
            to_index,
        } => {
            let clip = project.main_track.clips.remove(*from_index);
            project.main_track.clips.insert(*to_index, clip);
            project.main_track.ripple_reflow();
            Ok(())
        }
        CommandDiff::ReplaceClipSlots {
            track,
            index,
            old_clips,
            new_clips,
        } => {
            replace_clip_slots(project, *track, *index, old_clips.len(), new_clips.clone())?;
            Ok(())
        }
        CommandDiff::UpdateTiming {
            track,
            clip_id,
            new_start,
            new_in,
            new_out,
            new_keyframes,
            ..
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.timeline_start_us = *new_start;
            clip.source_in_us = *new_in;
            clip.source_out_us = *new_out;
            clip.keyframes = new_keyframes.clone();
            if *track == TrackRef::Main {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::ExtractToOverlay {
            main_index,
            overlay_track_id,
            overlay_clip_index,
            created_track,
            original_start_us,
            ..
        } => {
            let mut clip = project.main_track.clips.remove(*main_index);
            clip.timeline_start_us = *original_start_us;
            project.main_track.ripple_reflow();
            if let Some(created) = created_track {
                project.overlay_tracks.push(created.clone());
            }
            let track = project
                .overlay_tracks
                .iter_mut()
                .find(|t| t.id == *overlay_track_id)
                .ok_or(TimelineError::TrackNotFound(*overlay_track_id))?;
            track.clips.insert(*overlay_clip_index, clip);
            Ok(())
        }
        CommandDiff::ReplaceMedia {
            clip_id,
            new_media_ref,
            new_source_in,
            new_source_out,
            new_media_entry,
            ..
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.media_ref = Some(*new_media_ref);
            clip.source_in_us = *new_source_in;
            clip.source_out_us = *new_source_out;
            if let Some((mid, dur)) = new_media_entry {
                project.media_durations.insert(*mid, *dur);
            }
            Ok(())
        }
        CommandDiff::ToggleReverse { clip_id } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.reversed = !clip.reversed;
            Ok(())
        }
        CommandDiff::SetTransform { clip_id, new, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.transform = *new;
            Ok(())
        }
        CommandDiff::SetSpeed { clip_id, new, .. } => {
            let (clip, loc) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.speed = new.clone();
            if matches!(loc, TrackLocation::Main(_)) {
                project.main_track.ripple_reflow();
            }
            Ok(())
        }
        CommandDiff::SetColorGrade { clip_id, new, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.color_grade = new.clone();
            Ok(())
        }
        CommandDiff::SetCutout { clip_id, new, .. } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            clip.cutout = *new;
            Ok(())
        }
        CommandDiff::ApplyColorAllMain {
            old_grades,
            new_grade,
        } => {
            for (cid, _) in old_grades {
                if let Some(idx) = project.main_track.find_clip_index(*cid) {
                    project.main_track.clips[idx].color_grade = new_grade.clone();
                }
            }
            Ok(())
        }
        CommandDiff::ToggleKeyframe {
            clip_id,
            property,
            added,
            removed,
        } => {
            let (clip, _) = project
                .find_clip_mut(*clip_id)
                .ok_or(TimelineError::ClipNotFound(*clip_id))?;
            if let Some(snap) = removed {
                remove_snapshot(&mut clip.keyframes, *property, snap);
            }
            if let Some(snap) = added {
                insert_snapshot(&mut clip.keyframes, snap.clone());
            }
            Ok(())
        }
        CommandDiff::ExtractAudio {
            video_clip_id,
            audio_track_id,
            audio_clip,
            audio_clip_index,
            created_track,
            ..
        } => {
            let (video, _) = project
                .find_clip_mut(*video_clip_id)
                .ok_or(TimelineError::ClipNotFound(*video_clip_id))?;
            video.audio.muted = true;
            if let Some(created) = created_track {
                project.audio_tracks.push(created.clone());
            }
            let track = project
                .audio_tracks
                .iter_mut()
                .find(|t| t.id == *audio_track_id)
                .ok_or(TimelineError::TrackNotFound(*audio_track_id))?;
            track.clips.insert(*audio_clip_index, audio_clip.clone());
            Ok(())
        }
        CommandDiff::ApplyTransitionAllMain {
            new_transitions, ..
        } => {
            for (cid, tr) in new_transitions {
                if let Some(idx) = project.main_track.find_clip_index(*cid) {
                    project.main_track.clips[idx].transition_in = *tr;
                }
            }
            Ok(())
        }
        CommandDiff::ApplyAutoMontage {
            created_audio_track,
            created_text_track,
            target_audio_track_id,
            target_text_track_id,
            new_main_clips,
            new_audio_clips,
            new_text_clips,
            ..
        } => {
            project.main_track.clips = new_main_clips.clone();
            project.main_track.ripple_reflow();

            for track in &mut project.audio_tracks {
                track.clips.clear();
            }
            if let Some(created) = created_audio_track {
                if !project.audio_tracks.iter().any(|t| t.id == created.id) {
                    project.audio_tracks.push(created.clone());
                }
            }
            if let Some(tid) = target_audio_track_id {
                if let Some(track) = project.audio_tracks.iter_mut().find(|t| t.id == *tid) {
                    track.clips = new_audio_clips.clone();
                }
            }

            for track in &mut project.overlay_tracks {
                if track.kind == OverlayTrackKind::Text {
                    track.clips.clear();
                }
            }
            if let Some(created) = created_text_track {
                if !project.overlay_tracks.iter().any(|t| t.id == created.id) {
                    project.overlay_tracks.push(created.clone());
                }
            }
            if let Some(tid) = target_text_track_id {
                if let Some(track) = project.overlay_tracks.iter_mut().find(|t| t.id == *tid) {
                    track.clips = new_text_clips.clone();
                }
            }
            Ok(())
        }
    }
}

fn track_and_index(loc: TrackLocation) -> (TrackRef, usize) {
    match loc {
        TrackLocation::Main(i) => (TrackRef::Main, i),
        TrackLocation::Overlay {
            track_id, clip_idx, ..
        } => (TrackRef::Overlay(track_id), clip_idx),
        TrackLocation::Audio {
            track_id, clip_idx, ..
        } => (TrackRef::Audio(track_id), clip_idx),
    }
}

fn get_track_clips_mut(
    project: &mut Project,
    track: TrackRef,
) -> Result<&mut Vec<Clip>, TimelineError> {
    match track {
        TrackRef::Main => Ok(&mut project.main_track.clips),
        TrackRef::Overlay(tid) => project
            .overlay_tracks
            .iter_mut()
            .find(|t| t.id == tid)
            .map(|t| &mut t.clips)
            .ok_or(TimelineError::TrackNotFound(tid)),
        TrackRef::Audio(tid) => project
            .audio_tracks
            .iter_mut()
            .find(|t| t.id == tid)
            .map(|t| &mut t.clips)
            .ok_or(TimelineError::TrackNotFound(tid)),
    }
}

fn insert_clip_at(
    project: &mut Project,
    track: TrackRef,
    index: usize,
    clip: Clip,
) -> Result<(), TimelineError> {
    let clips = get_track_clips_mut(project, track)?;
    let clamped = index.min(clips.len());
    clips.insert(clamped, clip);
    Ok(())
}

fn remove_clip_at(
    project: &mut Project,
    track: TrackRef,
    index: usize,
) -> Result<Clip, TimelineError> {
    let clips = get_track_clips_mut(project, track)?;
    if index >= clips.len() {
        return Err(TimelineError::IndexOutOfBounds {
            index,
            len: clips.len(),
        });
    }
    Ok(clips.remove(index))
}

fn replace_clip_slots(
    project: &mut Project,
    track: TrackRef,
    index: usize,
    remove_count: usize,
    replacements: Vec<Clip>,
) -> Result<(), TimelineError> {
    let clips = get_track_clips_mut(project, track)?;
    let end = (index + remove_count).min(clips.len());
    clips.splice(index..end, replacements);
    if track == TrackRef::Main {
        project.main_track.ripple_reflow();
    }
    Ok(())
}

/// Splits a clip into `(left, right)` at `at_timeline_us`, preserving exact speed curve
/// segments, local keyframes, beat markers, fades, transitions, and FX intervals.
fn split_clip_pair(orig: &Clip, at_timeline_us: TimeUs, right_id: ClipId) -> (Clip, Clip) {
    let left_output_us = (at_timeline_us - orig.timeline_start_us).max_zero();
    let src_dur = orig.source_duration_us();

    let (split_src_offset, frac) = if orig.frozen || src_dur.0 <= 0 {
        let off = left_output_us.clamp(TimeUs::ZERO, src_dur);
        let f = if src_dur.0 > 0 {
            off.0 as f64 / src_dur.0 as f64
        } else {
            0.5
        };
        (off, f)
    } else {
        let off = orig.speed.output_to_source_us(left_output_us, src_dur);
        let f = (off.0 as f64 / src_dur.0 as f64).clamp(1e-6, 1.0 - 1e-6);
        (off, f)
    };

    let (left_speed, right_speed) = if orig.frozen {
        (SpeedConfig::default(), SpeedConfig::default())
    } else {
        orig.speed.split_at_fraction(frac)
    };

    let (left_kf, right_kf) = orig.keyframes.split_at(left_output_us);

    let (left_beats, right_beats): (Vec<TimeUs>, Vec<TimeUs>) = {
        let mut lb = Vec::new();
        let mut rb = Vec::new();
        for &m in &orig.audio.beat_markers {
            if m < left_output_us {
                lb.push(m);
            } else {
                rb.push(m - left_output_us);
            }
        }
        (lb, rb)
    };

    let mut left_fx = Vec::new();
    let mut right_fx = Vec::new();
    for fx in &orig.fx {
        let fx_start = fx.start_offset_us;
        let fx_end = fx
            .duration_us
            .map(|d| fx_start + d)
            .unwrap_or_else(|| orig.timeline_duration_us());
        if fx_start < left_output_us {
            let clipped_dur = fx.duration_us.map(|_| fx_end.min(left_output_us) - fx_start);
            left_fx.push(crate::model::FxConfig {
                kind: fx.kind,
                intensity: fx.intensity,
                start_offset_us: fx_start,
                duration_us: clipped_dur,
            });
        }
        if fx_end > left_output_us {
            let new_start = (fx_start - left_output_us).max_zero();
            let clipped_dur = fx
                .duration_us
                .map(|_| fx_end - fx_start.max(left_output_us));
            right_fx.push(crate::model::FxConfig {
                kind: fx.kind,
                intensity: fx.intensity,
                start_offset_us: new_start,
                duration_us: clipped_dur,
            });
        }
    }

    let mut left = orig.clone();
    let mut right = orig.clone();
    right.id = right_id;

    if orig.reversed {
        let boundary = orig.source_out_us - split_src_offset;
        left.source_in_us = boundary;
        left.source_out_us = orig.source_out_us;
        right.source_in_us = orig.source_in_us;
        right.source_out_us = boundary;
    } else {
        let boundary = orig.source_in_us + split_src_offset;
        left.source_in_us = orig.source_in_us;
        left.source_out_us = boundary;
        right.source_in_us = boundary;
        right.source_out_us = orig.source_out_us;
    }

    left.speed = left_speed;
    right.speed = right_speed;

    left.timeline_start_us = orig.timeline_start_us;
    right.timeline_start_us = orig.timeline_start_us + left.timeline_duration_us();

    left.keyframes = left_kf;
    right.keyframes = right_kf;

    // Fade-in stays on left; fade-out stays on right.
    left.audio.fade_out_us = TimeUs::ZERO;
    left.audio.beat_markers = left_beats;
    right.audio.fade_in_us = TimeUs::ZERO;
    right.audio.beat_markers = right_beats;

    // Transition-in stays on left; transition-out stays on right.
    left.transition_out = None;
    right.transition_in = None;

    left.fx = left_fx;
    right.fx = right_fx;

    (left, right)
}

fn shift_all_keyframes(kf: &mut ClipKeyframes, delta: TimeUs) {
    kf.position.shift(delta);
    kf.scale.shift(delta);
    kf.rotation.shift(delta);
    kf.opacity.shift(delta);
    kf.volume.shift(delta);
}

fn toggle_keyframe_with_snapshot(
    kf: &mut ClipKeyframes,
    property: KeyframeProperty,
    local_us: TimeUs,
    value: KeyframeValue,
    tolerance_us: TimeUs,
    easing: Easing,
) -> (Option<KeyframeSnapshot>, Option<KeyframeSnapshot>) {
    match (property, value) {
        (KeyframeProperty::Position, KeyframeValue::Vec2(v)) => {
            if let Some(removed) = kf.position.remove_near(local_us, tolerance_us) {
                (None, Some(KeyframeSnapshot::Position(removed)))
            } else {
                let frame = Keyframe::new(local_us, v, easing);
                kf.position.set(frame.time_us, frame.value, frame.easing);
                (Some(KeyframeSnapshot::Position(frame)), None)
            }
        }
        (KeyframeProperty::Scale, KeyframeValue::Scalar(v)) => {
            if let Some(removed) = kf.scale.remove_near(local_us, tolerance_us) {
                (None, Some(KeyframeSnapshot::Scale(removed)))
            } else {
                let frame = Keyframe::new(local_us, v, easing);
                kf.scale.set(frame.time_us, frame.value, frame.easing);
                (Some(KeyframeSnapshot::Scale(frame)), None)
            }
        }
        (KeyframeProperty::Rotation, KeyframeValue::Scalar(v)) => {
            if let Some(removed) = kf.rotation.remove_near(local_us, tolerance_us) {
                (None, Some(KeyframeSnapshot::Rotation(removed)))
            } else {
                let frame = Keyframe::new(local_us, v, easing);
                kf.rotation.set(frame.time_us, frame.value, frame.easing);
                (Some(KeyframeSnapshot::Rotation(frame)), None)
            }
        }
        (KeyframeProperty::Opacity, KeyframeValue::Scalar(v)) => {
            if let Some(removed) = kf.opacity.remove_near(local_us, tolerance_us) {
                (None, Some(KeyframeSnapshot::Opacity(removed)))
            } else {
                let frame = Keyframe::new(local_us, v, easing);
                kf.opacity.set(frame.time_us, frame.value, frame.easing);
                (Some(KeyframeSnapshot::Opacity(frame)), None)
            }
        }
        (KeyframeProperty::Volume, KeyframeValue::Scalar(v)) => {
            if let Some(removed) = kf.volume.remove_near(local_us, tolerance_us) {
                (None, Some(KeyframeSnapshot::Volume(removed)))
            } else {
                let frame = Keyframe::new(local_us, v, easing);
                kf.volume.set(frame.time_us, frame.value, frame.easing);
                (Some(KeyframeSnapshot::Volume(frame)), None)
            }
        }
        _ => (None, None),
    }
}

fn remove_snapshot(kf: &mut ClipKeyframes, property: KeyframeProperty, snap: &KeyframeSnapshot) {
    match (property, snap) {
        (KeyframeProperty::Position, KeyframeSnapshot::Position(f)) => {
            kf.position.remove_near(f.time_us, TimeUs::ZERO);
        }
        (KeyframeProperty::Scale, KeyframeSnapshot::Scale(f)) => {
            kf.scale.remove_near(f.time_us, TimeUs::ZERO);
        }
        (KeyframeProperty::Rotation, KeyframeSnapshot::Rotation(f)) => {
            kf.rotation.remove_near(f.time_us, TimeUs::ZERO);
        }
        (KeyframeProperty::Opacity, KeyframeSnapshot::Opacity(f)) => {
            kf.opacity.remove_near(f.time_us, TimeUs::ZERO);
        }
        (KeyframeProperty::Volume, KeyframeSnapshot::Volume(f)) => {
            kf.volume.remove_near(f.time_us, TimeUs::ZERO);
        }
        _ => {}
    }
}

fn insert_snapshot(kf: &mut ClipKeyframes, snap: KeyframeSnapshot) {
    match snap {
        KeyframeSnapshot::Position(f) => kf.position.set(f.time_us, f.value, f.easing),
        KeyframeSnapshot::Scale(f) => kf.scale.set(f.time_us, f.value, f.easing),
        KeyframeSnapshot::Rotation(f) => kf.rotation.set(f.time_us, f.value, f.easing),
        KeyframeSnapshot::Opacity(f) => kf.opacity.set(f.time_us, f.value, f.easing),
        KeyframeSnapshot::Volume(f) => kf.volume.set(f.time_us, f.value, f.easing),
    }
}
