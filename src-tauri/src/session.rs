//! One Session: start the native recorder, collect the side clips, finish it.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use screencapturekit::prelude::*;
use screencapturekit::recording_output::{
    SCRecordingOutput, SCRecordingOutputCodec, SCRecordingOutputConfiguration,
    SCRecordingOutputFileType,
};
use screencapturekit::screenshot_manager::SCScreenshotManager;
use tauri::{Emitter, Manager, State};

use crate::capture::image::image_data_url;
use crate::capture::sources::{find_display, find_window, shareable_content};
use crate::capture::target::read_region;
use crate::export::finish_media;
use crate::model::{FrameSettings, Region, SegmentMeta, SessionMeta, SessionStarted};
use crate::permissions::{set_window_sharing, SharingGuard};
use crate::state::{lock, AppState, CameraClip, MicrophoneClip, NativeSession, SelectedSource};
use crate::util::{base64_decode, even, now_millis};

static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

#[tauri::command]
pub(crate) async fn begin_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    frame: Option<FrameSettings>,
    region: Option<Region>,
) -> Result<SessionStarted, String> {
    {
        let session = lock(&state.session, "recording")?;
        if session.is_some() {
            return Err("A recording is already in progress.".to_string());
        }
    }

    let selected = lock(&state.selected, "source")?
        .as_ref()
        .map(|source| SelectedSource {
            id: source.id.clone(),
            name: source.name.clone(),
        })
        .ok_or_else(|| "Pick something to record first.".to_string())?;

    let content = shareable_content()?;
    let (kind, id_text) = selected
        .id
        .split_once(':')
        .ok_or_else(|| "That Source is not recognised.".to_string())?;
    let id: u32 = id_text
        .parse()
        .map_err(|_| "That Source is not recognised.".to_string())?;

    let filter;
    let base_width_points;
    let base_height_points;
    let scale;

    if kind == "display" {
        let display = find_display(&content, id).ok_or("That Display is gone.")?;
        filter = SCContentFilter::create()
            .with_display(&display)
            .build()
            .map_err(|error| format!("Could not target that Display: {error}"))?;
        base_width_points = display.frame().size.width;
        base_height_points = display.frame().size.height;
        scale = f64::from(filter.point_pixel_scale()).max(1.0);
    } else if kind == "window" {
        let window = find_window(&content, id, &selected.name).ok_or("That Window is gone.")?;
        filter = SCContentFilter::create()
            .with_window(&window)
            .build()
            .map_err(|error| format!("Could not target that Window: {error}"))?;
        base_width_points = window.frame().size.width;
        base_height_points = window.frame().size.height;
        scale = f64::from(filter.point_pixel_scale()).max(1.0);
    } else {
        return Err("That Source is not recognised.".to_string());
    }

    let region = read_region(region);
    let (source_width, source_height, source_rect) = match region {
        Some(region) => (
            base_width_points * region.width,
            base_height_points * region.height,
            Some(CGRect::new(
                base_width_points * region.x,
                base_height_points * region.y,
                base_width_points * region.width,
                base_height_points * region.height,
            )),
        ),
        None => (base_width_points, base_height_points, None),
    };

    let record_width = even(source_width * scale);
    let record_height = even(source_height * scale);
    // Video only. System audio was deliberately cut, and SCRecordingOutput
    // cannot carry a microphone, so narration is recorded beside this file.
    let mut config = SCStreamConfiguration::new()
        .with_width(record_width)
        .with_height(record_height)
        .with_fps(30)
        .with_shows_cursor(true)
        .with_queue_depth(6)
        .with_captures_audio(false);
    if let Some(rect) = source_rect {
        config = config.with_source_rect(rect);
    }

    // Keep Lumen's own window out of the picture before the still and before
    // the first frame. The guard restores it if any step below fails.
    let guard = SharingGuard {
        window: app.get_webview_window("main"),
    };
    if let Some(window) = guard.window.as_ref() {
        let _ = set_window_sharing(window, 0);
    }

    // A still of the exact capture, before the stream starts. Scaled down so
    // the recording screen does not receive a 6K data URL.
    let preview_width = 1280.0_f64.min(f64::from(record_width));
    let preview_height = (preview_width * f64::from(record_height)
        / f64::from(record_width).max(1.0))
    .max(2.0);
    let mut preview_config = SCStreamConfiguration::new()
        .with_width(even(preview_width))
        .with_height(even(preview_height));
    if let Some(rect) = source_rect {
        preview_config = preview_config.with_source_rect(rect);
    }
    let preview = SCScreenshotManager::capture_image(&filter, &preview_config)
        .ok()
        .and_then(|image| image_data_url(&image).ok())
        .unwrap_or_default();

    let millis = now_millis();
    let sequence = SESSION_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let id = format!("{millis:013}_{sequence:04x}");
    let folder = state.library_root.join(&id);
    fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not create the recording folder: {error}"))?;

    let output = folder.join("recording.mp4");
    let recording_config = SCRecordingOutputConfiguration::new()
        .map_err(|error| format!("macOS cannot record to a file here: {error}"))?
        .with_output_url(&output)
        .map_err(|error| format!("That recording path is not valid: {error}"))?
        .with_video_codec(SCRecordingOutputCodec::H264)
        .with_output_file_type(SCRecordingOutputFileType::MP4);
    let recording = SCRecordingOutput::new(&recording_config)
        .ok_or_else(|| "macOS refused to create the recording output.".to_string())?;

    let stream = SCStream::new(&filter, &config)
        .map_err(|error| format!("Could not start the capture stream: {error}"))?;
    stream
        .add_recording_output(&recording)
        .map_err(|error| format!("Could not attach the recorder: {error}"))?;

    stream
        .start_capture()
        .map_err(|error| format!("macOS refused to start recording: {error}"))?;

    let session = NativeSession {
        id,
        folder: folder.clone(),
        output,
        started_at: millis,
        source_id: selected.id.clone(),
        source_name: selected.name.clone(),
        frame: frame.unwrap_or_default(),
        record_width,
        record_height,
        stream,
        recording,
    };
    *lock(&state.session, "recording")? = Some(session);
    std::mem::forget(guard);

    Ok(SessionStarted {
        folder: folder.to_string_lossy().to_string(),
        preview,
    })
}

#[tauri::command]
pub(crate) async fn begin_camera(state: State<'_, AppState>, extension: String) -> Result<(), String> {
    if !matches!(extension.as_str(), "mp4" | "webm" | "mov") {
        return Err("The camera format is not supported.".to_string());
    }
    let folder = lock(&state.session, "recording")?
        .as_ref()
        .map(|session| session.folder.clone())
        .ok_or_else(|| "Start the recording before the camera.".to_string())?;
    let path = folder.join(format!("camera.{extension}"));
    fs::write(&path, []).map_err(|error| format!("Could not open the camera file: {error}"))?;
    *lock(&state.camera, "camera")? = Some(CameraClip { path });
    Ok(())
}

#[tauri::command]
pub(crate) async fn write_camera_chunk(state: State<'_, AppState>, base64: String) -> Result<(), String> {
    let bytes = base64_decode(&base64)?;
    let path = lock(&state.camera, "camera")?
        .as_ref()
        .map(|clip| clip.path.clone())
        .ok_or_else(|| "The camera is not recording.".to_string())?;
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .map_err(|error| format!("Could not write the camera frame: {error}"))?;
    file.write_all(&bytes)
        .map_err(|error| format!("Could not write the camera frame: {error}"))
}

#[tauri::command]
pub(crate) async fn clear_camera(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(clip) = lock(&state.camera, "camera")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn begin_microphone(state: State<'_, AppState>, extension: String) -> Result<(), String> {
    if !matches!(extension.as_str(), "mp4" | "m4a" | "webm" | "mov") {
        return Err("The microphone format is not supported.".to_string());
    }
    let folder = lock(&state.session, "recording")?
        .as_ref()
        .map(|session| session.folder.clone())
        .ok_or_else(|| "Start the recording before the microphone.".to_string())?;
    let path = folder.join(format!("narration.{extension}"));
    fs::write(&path, []).map_err(|error| format!("Could not open the narration file: {error}"))?;
    *lock(&state.microphone, "microphone")? = Some(MicrophoneClip { path });
    Ok(())
}

#[tauri::command]
pub(crate) async fn write_microphone_chunk(state: State<'_, AppState>, base64: String) -> Result<(), String> {
    let bytes = base64_decode(&base64)?;
    let path = lock(&state.microphone, "microphone")?
        .as_ref()
        .map(|clip| clip.path.clone())
        .ok_or_else(|| "The microphone is not recording.".to_string())?;
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .map_err(|error| format!("Could not write the narration: {error}"))?;
    file.write_all(&bytes)
        .map_err(|error| format!("Could not write the narration: {error}"))
}

#[tauri::command]
pub(crate) async fn clear_microphone(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(clip) = lock(&state.microphone, "microphone")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    Ok(())
}

pub(crate) fn write_meta(session: &NativeSession, duration_seconds: u64) {
    let meta = SessionMeta {
        id: session.id.clone(),
        folder: session.folder.to_string_lossy().to_string(),
        started_at: session.started_at,
        duration_seconds,
        source_id: session.source_id.clone(),
        source_name: session.source_name.clone(),
        frame: session.frame.clone(),
        segments: vec![SegmentMeta {
            index: 1,
            file_name: "recording.mp4".to_string(),
            source_id: session.source_id.clone(),
            source_name: session.source_name.clone(),
            started_at: session.started_at,
        }],
    };
    if let Ok(text) = serde_json::to_string_pretty(&meta) {
        let _ = fs::write(session.folder.join("meta.json"), text);
    }
}

pub(crate) fn stop_native(
    app: Option<&tauri::AppHandle>,
    session: NativeSession,
    duration_seconds: u64,
    camera: Option<CameraClip>,
    microphone: Option<MicrophoneClip>,
) -> Result<PathBuf, String> {
    // Removing the only output stops the stream and waits for the file to be
    // finalized. The extra stop is harmless when the first call already did it.
    let removed = session.stream.remove_recording_output(&session.recording);
    let _ = session.stream.stop_capture();
    removed.map_err(|error| format!("Could not close the recording: {error}"))?;

    let size = fs::metadata(&session.output).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err("Nothing was recorded, so there is nothing to save.".to_string());
    }

    match app {
        Some(app) => {
            let _ = finish_media(app, &session, camera.as_ref(), microphone.as_ref());
        }
        None => {
            if let Some(clip) = camera {
                let _ = fs::remove_file(&clip.path);
            }
            if let Some(clip) = microphone {
                let _ = fs::remove_file(&clip.path);
            }
        }
    }

    write_meta(&session, duration_seconds);
    Ok(session.output)
}

#[tauri::command]
pub(crate) async fn finish_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    duration_seconds: u64,
) -> Result<String, String> {
    let session = lock(&state.session, "recording")?
        .take()
        .ok_or_else(|| "No recording is in progress.".to_string())?;
    if let Some(preview) = lock(&state.preview, "preview")?.take() {
        let _ = preview.stream.stop_capture();
    }
    let camera = lock(&state.camera, "camera")?.take();
    let microphone = lock(&state.microphone, "microphone")?.take();

    // The native write is quick; the Frame and narration join is the slow
    // part. Two honest steps are enough for the bar the renderer draws.
    let _ = app.emit("export:progress", serde_json::json!({ "fraction": 0.1 }));
    let stopped = stop_native(Some(&app), session, duration_seconds, camera, microphone);
    let _ = app.emit("export:progress", serde_json::json!({ "fraction": 1.0 }));

    if let Some(window) = app.get_webview_window("main") {
        let _ = set_window_sharing(&window, 2);
    }
    *lock(&state.selected, "source")? = None;

    stopped.map(|path| path.to_string_lossy().to_string())
}

/// A Session that failed before its first frame is thrown away, not saved.
#[tauri::command]
pub(crate) async fn cancel_session(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(preview) = lock(&state.preview, "preview")?.take() {
        let _ = preview.stream.stop_capture();
    }
    if let Some(session) = lock(&state.session, "recording")?.take() {
        let _ = session.stream.remove_recording_output(&session.recording);
        let _ = session.stream.stop_capture();
        let _ = fs::remove_dir_all(&session.folder);
    }
    if let Some(clip) = lock(&state.camera, "camera")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    if let Some(clip) = lock(&state.microphone, "microphone")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = set_window_sharing(&window, 2);
    }
    *lock(&state.selected, "source")? = None;
    Ok(())
}
