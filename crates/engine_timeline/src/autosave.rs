use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::TimelineError;
use crate::model::{MediaId, Project, TemplateSlot, PROJECT_SCHEMA_VERSION};
use crate::time::TimeUs;

/// Default dirty-save debounce interval (5 seconds).
pub const DEFAULT_AUTOSAVE_INTERVAL_MS: u64 = 5_000;

/// Supported project persistence formats.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SerializationFormat {
    #[default]
    MsgPack,
    Json,
}

/// Serializes a [`Project`] to compact binary MessagePack bytes.
pub fn to_msgpack_bytes(project: &Project) -> Result<Vec<u8>, TimelineError> {
    rmp_serde::to_vec_named(project).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Deserializes a [`Project`] from MessagePack bytes.
pub fn from_msgpack_bytes(bytes: &[u8]) -> Result<Project, TimelineError> {
    rmp_serde::from_slice(bytes).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Serializes a [`Project`] to pretty JSON string.
pub fn to_json_string(project: &Project) -> Result<String, TimelineError> {
    serde_json::to_string_pretty(project).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Serializes a [`Project`] to JSON bytes.
pub fn to_json_bytes(project: &Project) -> Result<Vec<u8>, TimelineError> {
    serde_json::to_vec(project).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Deserializes a [`Project`] from JSON bytes.
pub fn from_json_bytes(bytes: &[u8]) -> Result<Project, TimelineError> {
    serde_json::from_slice(bytes).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Deserializes a [`Project`] from a JSON string.
pub fn from_json_str(s: &str) -> Result<Project, TimelineError> {
    serde_json::from_str(s).map_err(|e| TimelineError::Serialization(e.to_string()))
}

/// Writes `bytes` atomically to `target_path` by writing to a sibling temporary file,
/// flushing to disk with `sync_all()`, and renaming over the destination.
pub fn write_atomic(target_path: &Path, bytes: &[u8]) -> Result<(), TimelineError> {
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| TimelineError::Io(e.to_string()))?;
        }
    }

    let tmp_name = format!(
        ".{}.{}.tmp",
        target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project"),
        Uuid::new_v4()
    );
    let tmp_path = target_path.with_file_name(tmp_name);

    let write_result = (|| -> Result<(), TimelineError> {
        let mut file = File::create(&tmp_path).map_err(|e| TimelineError::Io(e.to_string()))?;
        file.write_all(bytes)
            .map_err(|e| TimelineError::Io(e.to_string()))?;
        file.sync_all()
            .map_err(|e| TimelineError::Io(e.to_string()))?;
        drop(file);
        fs::rename(&tmp_path, target_path).map_err(|e| TimelineError::Io(e.to_string()))?;
        Ok(())
    })();

    if write_result.is_err() {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!(
                "[SAVE] failed to remove temp file '{}': {rm_err}",
                tmp_path.display()
            );
        }
    }

    write_result
}

/// Returns the sibling `.bak` path for a file.
pub fn backup_path_for(target_path: &Path) -> PathBuf {
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project");
    target_path.with_file_name(format!("{file_name}.bak"))
}

/// Writes `bytes` atomically with backup rotation:
/// `tmp -> sync_all() -> (existing file -> .bak via atomic tmp+rename) -> rename(tmp -> target)`.
pub fn write_atomic_with_backup(target_path: &Path, bytes: &[u8]) -> Result<(), TimelineError> {
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| TimelineError::Io(e.to_string()))?;
        }
    }

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project");
    let tmp_path = target_path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

    let write_tmp = (|| -> Result<(), TimelineError> {
        let mut file = File::create(&tmp_path).map_err(|e| TimelineError::Io(e.to_string()))?;
        file.write_all(bytes)
            .map_err(|e| TimelineError::Io(e.to_string()))?;
        file.sync_all()
            .map_err(|e| TimelineError::Io(e.to_string()))?;
        Ok(())
    })();

    if let Err(err) = write_tmp {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!(
                "[SAVE] failed to remove temp file '{}': {rm_err}",
                tmp_path.display()
            );
        }
        return Err(err);
    }

    if target_path.exists() {
        let bak_path = backup_path_for(target_path);
        let bak_tmp = target_path.with_file_name(format!(".{file_name}.{}.bak.tmp", Uuid::new_v4()));
        let bak_result = (|| -> Result<(), TimelineError> {
            fs::copy(target_path, &bak_tmp).map_err(|e| TimelineError::Io(e.to_string()))?;
            let bak_file = File::open(&bak_tmp).map_err(|e| TimelineError::Io(e.to_string()))?;
            bak_file
                .sync_all()
                .map_err(|e| TimelineError::Io(e.to_string()))?;
            drop(bak_file);
            fs::rename(&bak_tmp, &bak_path).map_err(|e| TimelineError::Io(e.to_string()))?;
            Ok(())
        })();
        if let Err(bak_err) = bak_result {
            eprintln!(
                "[SAVE] failed to rotate backup '{}': {bak_err}",
                bak_path.display()
            );
            if let Err(rm_err) = fs::remove_file(&bak_tmp) {
                eprintln!(
                    "[SAVE] failed to remove temp backup file '{}': {rm_err}",
                    bak_tmp.display()
                );
            }
        }
    }

    if let Err(err) = fs::rename(&tmp_path, target_path) {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!(
                "[SAVE] failed to remove temp file '{}': {rm_err}",
                tmp_path.display()
            );
        }
        return Err(TimelineError::Io(err.to_string()));
    }

    Ok(())
}

/// Saves a project atomically using the chosen format.
pub fn save_project_atomic(
    project: &Project,
    path: &Path,
    format: SerializationFormat,
) -> Result<(), TimelineError> {
    let bytes = match format {
        SerializationFormat::MsgPack => to_msgpack_bytes(project)?,
        SerializationFormat::Json => to_json_bytes(project)?,
    };
    write_atomic(path, &bytes)
}

/// Loads a project from disk using the chosen format.
pub fn load_project(path: &Path, format: SerializationFormat) -> Result<Project, TimelineError> {
    let bytes = fs::read(path).map_err(|e| TimelineError::Io(e.to_string()))?;
    match format {
        SerializationFormat::MsgPack => from_msgpack_bytes(&bytes),
        SerializationFormat::Json => from_json_bytes(&bytes),
    }
}

/// Returns the sibling `.autosave` path for a project file.
pub fn autosave_path_for(project_path: &Path) -> PathBuf {
    let file_name = project_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project");
    project_path.with_file_name(format!("{file_name}.autosave"))
}

/// Writes an atomic autosave snapshot alongside `project_path`.
pub fn save_autosave_atomic(
    project: &Project,
    project_path: &Path,
    format: SerializationFormat,
) -> Result<PathBuf, TimelineError> {
    let path = autosave_path_for(project_path);
    save_project_atomic(project, &path, format)?;
    Ok(path)
}

/// Deletes any stale autosave file after a clean save or user discard.
pub fn discard_recovery(project_path: &Path) -> Result<(), TimelineError> {
    let path = autosave_path_for(project_path);
    if path.exists() {
        fs::remove_file(path).map_err(|e| TimelineError::Io(e.to_string()))?;
    }
    Ok(())
}

/// Returns whether a recovery autosave file exists for `project_path`.
pub fn has_recovery_file(project_path: &Path) -> bool {
    autosave_path_for(project_path).exists()
}

/// Result of attempting to load a project with crash recovery.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryLoad {
    pub project: Project,
    pub recovered_from_autosave: bool,
}

/// Loads a project with automatic crash recovery:
/// - If a valid autosave exists and is newer than (or equal to) the main file, or if the main
///   file is missing/corrupt, returns the autosave with `recovered_from_autosave = true`.
/// - If both main and autosave are missing or corrupt, falls back to `.bak` returning
///   `recovered_from_autosave = true`.
/// - If the autosave is corrupted, gracefully falls back to the main project file (or `.bak`).
pub fn load_for_recovery(
    project_path: &Path,
    format: SerializationFormat,
) -> Result<Option<RecoveryLoad>, TimelineError> {
    let autosave_path = autosave_path_for(project_path);
    let bak_path = backup_path_for(project_path);

    let main_project = if project_path.exists() {
        match load_project(project_path, format) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!(
                    "[SAVE] main project corrupt/unreadable at '{}': {e}; checking recovery files",
                    project_path.display()
                );
                None
            }
        }
    } else {
        None
    };

    let autosave_project = if autosave_path.exists() {
        match load_project(&autosave_path, format) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!(
                    "[SAVE] autosave corrupt/unreadable at '{}': {e}",
                    autosave_path.display()
                );
                None
            }
        }
    } else {
        None
    };

    match (main_project, autosave_project) {
        (Some(main), Some(auto)) => {
            if auto.modified_at_epoch_ms >= main.modified_at_epoch_ms {
                Ok(Some(RecoveryLoad {
                    project: auto,
                    recovered_from_autosave: true,
                }))
            } else {
                Ok(Some(RecoveryLoad {
                    project: main,
                    recovered_from_autosave: false,
                }))
            }
        }
        (None, Some(auto)) => Ok(Some(RecoveryLoad {
            project: auto,
            recovered_from_autosave: true,
        })),
        (Some(main), None) => Ok(Some(RecoveryLoad {
            project: main,
            recovered_from_autosave: false,
        })),
        (None, None) => {
            if bak_path.exists() {
                match load_project(&bak_path, format) {
                    Ok(bak) => {
                        eprintln!(
                            "[SAVE] recovered project from backup '{}'",
                            bak_path.display()
                        );
                        return Ok(Some(RecoveryLoad {
                            project: bak,
                            recovered_from_autosave: true,
                        }));
                    }
                    Err(e) => {
                        eprintln!(
                            "[SAVE] backup corrupt/unreadable at '{}': {e}",
                            bak_path.display()
                        );
                    }
                }
            }
            Ok(None)
        }
    }
}

/// Stateful 5-second dirty-interval autosave scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutosaveScheduler {
    interval_ms: u64,
    dirty: bool,
    dirty_since_ms: Option<u64>,
    last_saved_ms: Option<u64>,
    consecutive_failures: u32,
}

impl Default for AutosaveScheduler {
    fn default() -> Self {
        Self::new(DEFAULT_AUTOSAVE_INTERVAL_MS)
    }
}

impl AutosaveScheduler {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            interval_ms: interval_ms.max(100),
            dirty: false,
            dirty_since_ms: None,
            last_saved_ms: None,
            consecutive_failures: 0,
        }
    }

    pub fn interval_ms(&self) -> u64 {
        self.interval_ms
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn last_saved_ms(&self) -> Option<u64> {
        self.last_saved_ms
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    /// Marks the project as modified at `now_ms`.
    pub fn mark_dirty(&mut self, now_ms: u64) {
        if !self.dirty {
            self.dirty_since_ms = Some(now_ms);
        }
        self.dirty = true;
    }

    /// Returns `true` when there are unsaved changes and at least `interval_ms` has elapsed
    /// since the first unsaved edit (or last save).
    pub fn should_save(&self, now_ms: u64) -> bool {
        if !self.dirty {
            return false;
        }
        let anchor = self.dirty_since_ms.unwrap_or(now_ms);
        now_ms.saturating_sub(anchor) >= self.interval_ms
    }

    /// Records a successful save, clearing the dirty flag.
    pub fn record_saved(&mut self, now_ms: u64) {
        self.dirty = false;
        self.dirty_since_ms = None;
        self.last_saved_ms = Some(now_ms);
        self.consecutive_failures = 0;
    }

    /// Records a failed save attempt while keeping the dirty flag active for retry.
    pub fn record_failed(&mut self, now_ms: u64) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.dirty_since_ms = Some(now_ms);
    }
}

/// Reusable VN-style project template with declared replaceable clip slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectTemplate {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub version: u32,
    pub slots: Vec<TemplateSlot>,
    /// Prototype project with slot clips stripped of private source `MediaId`s.
    pub project: Project,
}

/// Maps a template slot ID to a user-selected media asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSlotBinding {
    pub slot_id: String,
    pub media_ref: MediaId,
    pub source_in_us: Option<TimeUs>,
    pub media_duration_us: Option<TimeUs>,
}

/// Exports a [`Project`] into a reusable [`ProjectTemplate`].
/// Any clip carrying `template_slot` has its private `media_ref` cleared while keeping its
/// exact duration, speed curve, color grade, masks, keyframes, transitions, and FX intact.
pub fn export_template(
    project: &Project,
    name: impl Into<String>,
    description: impl Into<String>,
) -> ProjectTemplate {
    let mut proto = project.clone();
    proto.id = Uuid::new_v4();
    proto.media_durations.clear();

    let mut slots = Vec::new();
    let mut strip_slots = |clips: &mut [crate::model::Clip]| {
        for clip in clips {
            if let Some(slot) = &clip.template_slot {
                if !slots.iter().any(|s: &TemplateSlot| s.slot_id == slot.slot_id) {
                    slots.push(slot.clone());
                }
                clip.media_ref = None;
            }
        }
    };

    strip_slots(&mut proto.main_track.clips);
    for track in &mut proto.overlay_tracks {
        strip_slots(&mut track.clips);
    }
    for track in &mut proto.audio_tracks {
        strip_slots(&mut track.clips);
    }

    ProjectTemplate {
        id: Uuid::new_v4(),
        name: name.into(),
        description: description.into(),
        version: PROJECT_SCHEMA_VERSION,
        slots,
        project: proto,
    }
}

/// Instantiates a fresh [`Project`] from a [`ProjectTemplate`] by filling replaceable slots.
/// Missing required slots return [`TimelineError::Template`].
pub fn instantiate_template(
    template: &ProjectTemplate,
    bindings: &[TemplateSlotBinding],
) -> Result<Project, TimelineError> {
    for slot in &template.slots {
        if slot.required && !bindings.iter().any(|b| b.slot_id == slot.slot_id) {
            return Err(TimelineError::Template(format!(
                "missing required slot '{}'",
                slot.slot_id
            )));
        }
    }

    let mut project = template.project.clone();
    project.id = Uuid::new_v4();
    project.name = template.name.clone();

    let apply_bindings = |clips: &mut [crate::model::Clip],
                          media_durations: &mut std::collections::BTreeMap<MediaId, TimeUs>| {
        for clip in clips {
            if let Some(slot) = &clip.template_slot {
                if let Some(binding) = bindings.iter().find(|b| b.slot_id == slot.slot_id) {
                    let preserved_span = clip.source_out_us - clip.source_in_us;
                    let new_in = binding.source_in_us.unwrap_or(TimeUs::ZERO).max_zero();
                    clip.media_ref = Some(binding.media_ref);
                    clip.source_in_us = new_in;
                    clip.source_out_us = new_in + preserved_span;
                    if let Some(dur) = binding.media_duration_us {
                        media_durations.insert(binding.media_ref, dur);
                    }
                }
            }
        }
    };

    apply_bindings(&mut project.main_track.clips, &mut project.media_durations);
    for track in &mut project.overlay_tracks {
        apply_bindings(&mut track.clips, &mut project.media_durations);
    }
    for track in &mut project.audio_tracks {
        apply_bindings(&mut track.clips, &mut project.media_durations);
    }

    project.reflow_main();
    Ok(project)
}

pub fn template_to_json(template: &ProjectTemplate) -> Result<String, TimelineError> {
    serde_json::to_string_pretty(template).map_err(|e| TimelineError::Serialization(e.to_string()))
}

pub fn template_from_json(json: &str) -> Result<ProjectTemplate, TimelineError> {
    serde_json::from_str(json).map_err(|e| TimelineError::Serialization(e.to_string()))
}

pub fn template_to_msgpack(template: &ProjectTemplate) -> Result<Vec<u8>, TimelineError> {
    rmp_serde::to_vec_named(template).map_err(|e| TimelineError::Serialization(e.to_string()))
}

pub fn template_from_msgpack(bytes: &[u8]) -> Result<ProjectTemplate, TimelineError> {
    rmp_serde::from_slice(bytes).map_err(|e| TimelineError::Serialization(e.to_string()))
}
