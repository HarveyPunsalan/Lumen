//! The Library folder: listing, playback paths, and deletion.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use tauri::State;

use crate::model::RecordingEntry;
use crate::state::AppState;

pub(crate) fn inside_library(root: &Path, folder: &str) -> Result<PathBuf, String> {
    let mut parts = Path::new(folder).components();
    let valid = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    if !valid {
        return Err("That Recording folder is not valid.".to_string());
    }
    let root = root
        .canonicalize()
        .map_err(|error| format!("The Library is not readable: {error}"))?;
    let target = root.join(folder).join("recording.mp4");
    let resolved = target
        .canonicalize()
        .map_err(|_| "That Recording no longer exists.".to_string())?;
    if !resolved.starts_with(&root) {
        return Err("Refusing to touch a path outside the Library.".to_string());
    }
    Ok(resolved)
}

#[tauri::command]
pub(crate) async fn list_recordings(state: State<'_, AppState>) -> Result<Vec<RecordingEntry>, String> {
    let root = &state.library_root;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return Ok(Vec::new()),
    };

    let mut found = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().to_string();
        let Ok(file) = inside_library(root, &folder) else {
            continue;
        };
        let Ok(metadata) = fs::metadata(&file) else {
            continue;
        };
        let started_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0);
        found.push(RecordingEntry {
            name: folder.clone(),
            folder,
            started_at,
            size_bytes: metadata.len(),
        });
    }

    found.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    Ok(found)
}

#[tauri::command]
pub(crate) async fn library_playback_url(state: State<'_, AppState>, folder: String) -> Result<String, String> {
    inside_library(&state.library_root, &folder).map(|path| path.to_string_lossy().to_string())
}

#[tauri::command]
pub(crate) async fn delete_recording(state: State<'_, AppState>, folder: String) -> Result<(), String> {
    let file = inside_library(&state.library_root, &folder)?;
    let directory = file
        .parent()
        .ok_or_else(|| "That Recording folder is not valid.".to_string())?
        .to_path_buf();
    fs::remove_dir_all(&directory)
        .map_err(|error| format!("Could not delete the Recording: {error}"))
}
