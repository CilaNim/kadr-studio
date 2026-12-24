use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::autosave::{
    backup_path_for, load_project, to_json_bytes, to_msgpack_bytes, write_atomic,
    write_atomic_with_backup, SerializationFormat,
};
use crate::error::TimelineError;
use crate::model::Project;

pub const STORAGE_PREFS_FILENAME: &str = "storage_prefs.json";
pub const PROJECTS_DIR_NAME: &str = "projects";
pub const MEDIA_DIR_NAME: &str = "media";
pub const PROJECT_COVER_FILENAME: &str = "cover.jpg";

/// Persistent handle to a user-selected external folder
/// (Android SAF tree URI or iOS security-scoped minimal bookmark encoded as string).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalFolderTarget {
    pub uri_or_bookmark: String,
    pub display_name: String,
}

/// Destination strategy for saving projects.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveDestinationMode {
    #[default]
    AppInternal,
    ExternalFolder(ExternalFolderTarget),
}

/// Destination strategy for saving exported videos.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportDestinationMode {
    #[default]
    GalleryPhotos,
    ExternalFiles,
}

/// User-configured storage preferences persisted atomically at `<app_data_dir>/storage_prefs.json`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoragePreferences {
    pub project_mode: SaveDestinationMode,
    pub export_mode: ExportDestinationMode,
    pub remember_project_choice: bool,
    pub remember_export_choice: bool,
}

impl StoragePreferences {
    /// Returns `<app_data_dir>/storage_prefs.json`.
    pub fn prefs_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join(STORAGE_PREFS_FILENAME)
    }

    /// Loads preferences from `<app_data_dir>/storage_prefs.json` with `.bak` fallback.
    /// Falls back to defaults if missing or unreadable (logging `[SAVE]` on error).
    pub fn load(app_data_dir: &Path) -> Self {
        let path = Self::prefs_path(app_data_dir);
        if path.exists() {
            match fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<Self>(&bytes) {
                    Ok(prefs) => return prefs,
                    Err(e) => {
                        eprintln!(
                            "[SAVE] corrupt storage prefs at '{}': {e}; trying backup",
                            path.display()
                        );
                    }
                },
                Err(e) => {
                    eprintln!(
                        "[SAVE] failed to read storage prefs at '{}': {e}; trying backup",
                        path.display()
                    );
                }
            }
        }

        let bak_path = backup_path_for(&path);
        if bak_path.exists() {
            match fs::read(&bak_path) {
                Ok(bytes) => match serde_json::from_slice::<Self>(&bytes) {
                    Ok(prefs) => {
                        eprintln!(
                            "[SAVE] recovered storage prefs from backup '{}'",
                            bak_path.display()
                        );
                        return prefs;
                    }
                    Err(e) => {
                        eprintln!(
                            "[SAVE] corrupt storage prefs backup at '{}': {e}",
                            bak_path.display()
                        );
                    }
                },
                Err(e) => {
                    eprintln!(
                        "[SAVE] failed to read storage prefs backup at '{}': {e}",
                        bak_path.display()
                    );
                }
            }
        }

        Self::default()
    }

    /// Persists preferences atomically with `.bak` rotation.
    pub fn save(&self, app_data_dir: &Path) -> Result<PathBuf, TimelineError> {
        let path = Self::prefs_path(app_data_dir);
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| TimelineError::Serialization(e.to_string()))?;
        write_atomic_with_backup(&path, &bytes)?;
        Ok(path)
    }
}

/// Outcome returned by platform folder/document picker calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerOutcome<T> {
    Selected(T),
    Cancelled,
    Unavailable(String),
}

/// Platform storage picker abstraction (implemented by Android SAF / iOS DocumentPicker bridges).
pub trait StoragePicker {
    fn pick_project_folder(&self) -> PickerOutcome<ExternalFolderTarget>;
    fn pick_export_document(&self, suggested_name: &str, mime_type: &str) -> PickerOutcome<String>;
    fn export_project_copy(
        &self,
        local_project_dir: &Path,
        target: &ExternalFolderTarget,
    ) -> Result<(), TimelineError>;
    fn export_video_to_gallery(
        &self,
        local_video: &Path,
        album_name: &str,
    ) -> Result<String, TimelineError>;
    fn export_video_to_files(
        &self,
        local_video: &Path,
        suggested_name: &str,
    ) -> PickerOutcome<String>;
}

/// Result of resolving a clip's stored media reference relative to its project directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolvedMediaPath {
    Available(PathBuf),
    Missing {
        expected_path: PathBuf,
        relative_ref: String,
    },
}

/// Outcome summary of a two-tier save operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveReport {
    pub local_path: PathBuf,
    pub external_synced: bool,
    pub external_warning: Option<String>,
    pub cover_warning: Option<String>,
}

/// Stateless path and persistence helpers for `<app_data_dir>/projects/<project_id>/`.
pub struct ProjectStore;

impl ProjectStore {
    /// Returns `<app_data_dir>/projects/<safe_project_id>/`.
    pub fn project_dir(app_data_dir: &Path, project_id: &str) -> PathBuf {
        let safe_id = sanitize_path_component(project_id);
        app_data_dir.join(PROJECTS_DIR_NAME).join(safe_id)
    }

    /// Returns `<project_dir>/media/`.
    pub fn media_dir(project_dir: &Path) -> PathBuf {
        project_dir.join(MEDIA_DIR_NAME)
    }

    /// Returns the main project document path (`project.kadr` for MsgPack, `project.json` for JSON).
    pub fn project_file_path(project_dir: &Path, format: SerializationFormat) -> PathBuf {
        let name = match format {
            SerializationFormat::MsgPack => "project.kadr",
            SerializationFormat::Json => "project.json",
        };
        project_dir.join(name)
    }

    /// Returns the sibling `.bak` path for the main project document.
    pub fn backup_file_path(project_dir: &Path, format: SerializationFormat) -> PathBuf {
        backup_path_for(&Self::project_file_path(project_dir, format))
    }

    /// Returns `<project_dir>/cover.jpg`.
    pub fn cover_file_path(project_dir: &Path) -> PathBuf {
        project_dir.join(PROJECT_COVER_FILENAME)
    }

    /// Copies an external media file into `<project_dir>/media/<asset_id>.<ext>` atomically
    /// and returns the portable relative path `"media/<asset_id>.<ext>"`.
    pub fn import_media_to_project(
        src: &Path,
        project_dir: &Path,
        asset_id: &str,
    ) -> Result<String, TimelineError> {
        let safe_asset = sanitize_path_component(asset_id);
        if safe_asset.is_empty() {
            return Err(TimelineError::Io(
                "invalid empty media asset identifier".to_string(),
            ));
        }
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "bin".to_string());

        let media_dir = Self::media_dir(project_dir);
        fs::create_dir_all(&media_dir).map_err(|e| TimelineError::Io(e.to_string()))?;

        let file_name = format!("{safe_asset}.{ext}");
        let dest_path = media_dir.join(&file_name);
        let tmp_path = media_dir.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

        let copy_result = (|| -> Result<(), TimelineError> {
            fs::copy(src, &tmp_path).map_err(|e| TimelineError::Io(e.to_string()))?;
            let file = File::open(&tmp_path).map_err(|e| TimelineError::Io(e.to_string()))?;
            file.sync_all()
                .map_err(|e| TimelineError::Io(e.to_string()))?;
            drop(file);
            fs::rename(&tmp_path, &dest_path).map_err(|e| TimelineError::Io(e.to_string()))?;
            Ok(())
        })();

        if let Err(err) = copy_result {
            if let Err(rm_err) = fs::remove_file(&tmp_path) {
                eprintln!(
                    "[MEDIA] failed to remove temp media file '{}': {rm_err}",
                    tmp_path.display()
                );
            }
            return Err(err);
        }

        Ok(format!("{MEDIA_DIR_NAME}/{file_name}"))
    }

    /// Resolves a stored media reference relative to `project_dir`.
    /// Rejects path-traversal segments (`..`) by reporting them as `Missing`.
    pub fn resolve_media_path(project_dir: &Path, stored_ref: &str) -> ResolvedMediaPath {
        let trimmed = stored_ref.trim();
        if trimmed.is_empty() {
            return ResolvedMediaPath::Missing {
                expected_path: project_dir.to_path_buf(),
                relative_ref: String::new(),
            };
        }

        let normalized = trimmed.replace('\\', "/");
        let candidate = Path::new(&normalized);

        if candidate.is_absolute() {
            if candidate.is_file() {
                return ResolvedMediaPath::Available(candidate.to_path_buf());
            }
            return ResolvedMediaPath::Missing {
                expected_path: candidate.to_path_buf(),
                relative_ref: trimmed.to_string(),
            };
        }

        let has_unsafe = candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)));
        let expected_path = project_dir.join(candidate);
        if has_unsafe {
            eprintln!(
                "[MEDIA] rejected unsafe relative media reference '{trimmed}'"
            );
            return ResolvedMediaPath::Missing {
                expected_path,
                relative_ref: trimmed.to_string(),
            };
        }

        if expected_path.is_file() {
            ResolvedMediaPath::Available(expected_path)
        } else {
            ResolvedMediaPath::Missing {
                expected_path,
                relative_ref: trimmed.to_string(),
            }
        }
    }

    /// Saves a project atomically with `.bak` rotation inside `project_dir`, optionally writes
    /// `cover.jpg` (non-fatal on error), and optionally syncs a copy to a user-chosen external
    /// folder (non-fatal on error, logging `[PICKER]` and returning `Ok(SaveReport)`).
    pub fn save_project_two_tier(
        project: &Project,
        project_dir: &Path,
        format: SerializationFormat,
        cover_bytes: Option<&[u8]>,
        prefs: &StoragePreferences,
        picker: Option<&dyn StoragePicker>,
    ) -> Result<SaveReport, TimelineError> {
        let local_path = Self::project_file_path(project_dir, format);
        let bytes = match format {
            SerializationFormat::MsgPack => to_msgpack_bytes(project)?,
            SerializationFormat::Json => to_json_bytes(project)?,
        };
        write_atomic_with_backup(&local_path, &bytes)?;

        let mut cover_warning = None;
        if let Some(cover) = cover_bytes {
            let cover_path = Self::cover_file_path(project_dir);
            if let Err(err) = write_atomic(&cover_path, cover) {
                eprintln!(
                    "[SAVE] cover write failed for '{}': {err}",
                    cover_path.display()
                );
                cover_warning = Some(err.to_string());
            }
        }

        let mut external_synced = false;
        let mut external_warning = None;
        if let SaveDestinationMode::ExternalFolder(ref target) = prefs.project_mode {
            match picker {
                Some(p) => match p.export_project_copy(project_dir, target) {
                    Ok(()) => {
                        external_synced = true;
                    }
                    Err(err) => {
                        eprintln!(
                            "[PICKER] external project sync failed for '{}': {err}",
                            target.display_name
                        );
                        external_warning = Some(err.to_string());
                    }
                },
                None => {
                    let msg = format!(
                        "external folder '{}' configured but storage picker is unavailable",
                        target.display_name
                    );
                    eprintln!("[PICKER] {msg}");
                    external_warning = Some(msg);
                }
            }
        }

        Ok(SaveReport {
            local_path,
            external_synced,
            external_warning,
            cover_warning,
        })
    }

    /// Loads the project from `project_dir`, falling back to the `.bak` file if the primary
    /// file is corrupt or unreadable. Returns `(project, recovered_from_backup)`.
    pub fn load_project_with_bak_fallback(
        project_dir: &Path,
        format: SerializationFormat,
    ) -> Result<(Project, bool), TimelineError> {
        let main_path = Self::project_file_path(project_dir, format);
        let bak_path = Self::backup_file_path(project_dir, format);

        match load_project(&main_path, format) {
            Ok(project) => Ok((project, false)),
            Err(main_err) => {
                eprintln!(
                    "[SAVE] primary project load failed for '{}': {main_err}; trying backup",
                    main_path.display()
                );
                if bak_path.exists() {
                    match load_project(&bak_path, format) {
                        Ok(project) => {
                            eprintln!(
                                "[SAVE] recovered project from backup '{}'",
                                bak_path.display()
                            );
                            return Ok((project, true));
                        }
                        Err(bak_err) => {
                            eprintln!(
                                "[SAVE] backup project load failed for '{}': {bak_err}",
                                bak_path.display()
                            );
                        }
                    }
                }
                Err(main_err)
            }
        }
    }
}

fn sanitize_path_component(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}
