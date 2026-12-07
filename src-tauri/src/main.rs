//! Lumen's backend. ScreenCaptureKit for capture, the filesystem for the
//! Library, and nothing else.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use screencapturekit::cg::CGRect;
use screencapturekit::prelude::*;
use screencapturekit::recording_output::{
    SCRecordingOutput, SCRecordingOutputCodec, SCRecordingOutputConfiguration,
    SCRecordingOutputFileType,
};
use screencapturekit::screenshot_manager::{CGImageExt, ImageFormat, SCScreenshotManager};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

/// Only used to give every thumbnail its own temp file.
static THUMBNAIL_SEQUENCE: AtomicU64 = AtomicU64::new(1);
static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Shapes the renderer already knows
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    id: String,
    name: String,
    kind: String,
    thumbnail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixel_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixel_height: Option<u32>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
struct Region {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameSettings {
    enabled: bool,
    corner: String,
    background: String,
}

impl Default for FrameSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            corner: "bottom-right".to_string(),
            background: "sharp".to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionStarted {
    folder: String,
    /// A still of exactly what the recorder is capturing, for the recording
    /// screen. Empty when the still could not be taken.
    preview: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordingEntry {
    name: String,
    folder: String,
    started_at: u64,
    size_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionReport {
    screen: String,
    microphone: String,
    camera: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentMeta {
    index: u32,
    file_name: String,
    source_id: String,
    source_name: String,
    started_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionMeta {
    id: String,
    folder: String,
    started_at: u64,
    duration_seconds: u64,
    source_id: String,
    source_name: String,
    frame: FrameSettings,
    segments: Vec<SegmentMeta>,
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

struct SelectedSource {
    id: String,
    name: String,
}

struct NativeSession {
    id: String,
    folder: PathBuf,
    output: PathBuf,
    started_at: u64,
    source_id: String,
    source_name: String,
    frame: FrameSettings,
    record_width: u32,
    record_height: u32,
    stream: SCStream,
    recording: SCRecordingOutput,
}

struct CameraClip {
    path: PathBuf,
}

struct MicrophoneClip {
    path: PathBuf,
}

/// One small stream that feeds the live picture in the picker. It is separate
/// from the recorder, so a preview failure can never touch the MP4.
struct PreviewStream {
    stream: SCStream,
}

struct PreviewHandler {
    app: tauri::AppHandle,
    source_id: String,
}

impl SCStreamOutputTrait for PreviewHandler {
    fn did_output_sample_buffer(&self, sample: CMSampleBuffer, of_type: SCStreamOutputType) {
        if of_type != SCStreamOutputType::Screen {
            return;
        }
        let Ok(image) = sample.cg_image() else {
            return;
        };
        let Ok(frame) = image_data_url(&image) else {
            return;
        };
        let _ = self.app.emit(
            "preview:frame",
            serde_json::json!({ "id": self.source_id, "image": frame }),
        );
    }
}

struct AppState {
    library_root: PathBuf,
    selected: Mutex<Option<SelectedSource>>,
    session: Mutex<Option<NativeSession>>,
    preview: Mutex<Option<PreviewStream>>,
    camera: Mutex<Option<CameraClip>>,
    microphone: Mutex<Option<MicrophoneClip>>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn lock<'a, T>(value: &'a Mutex<T>, label: &str) -> Result<std::sync::MutexGuard<'a, T>, String> {
    value
        .lock()
        .map_err(|_| format!("Lumen's {label} state was poisoned. Restart the app."))
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let packed = (a << 16) | (b << 8) | c;
        out.push(ALPHABET[((packed >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((packed >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[((packed >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(packed & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' => continue,
            _ => return Err("The camera chunk was not valid base64.".to_string()),
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// The still is written to a temp file because the capture library exposes
/// encoding through `save`, not through an in-memory JPEG encoder.
fn image_data_url(image: &screencapturekit::CGImage) -> Result<String, String> {
    let sequence = THUMBNAIL_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "lumen-still-{}-{sequence}.jpg",
        std::process::id()
    ));
    let path_text = path.to_string_lossy().to_string();
    image
        .save(&path_text, ImageFormat::Jpeg(0.72))
        .map_err(|error| format!("Could not encode the still: {error}"))?;
    let bytes = fs::read(&path).map_err(|error| format!("Could not read the still: {error}"))?;
    let _ = fs::remove_file(&path);
    Ok(format!("data:image/jpeg;base64,{}", base64(&bytes)))
}

/// macOS returns a solid black image for a window it cannot photograph, such as
/// one fullscreen on another Space. Treat that as "no still" so the picker shows
/// the app name instead of a broken black tile.
fn image_is_blank(image: &screencapturekit::CGImage) -> bool {
    let Ok(data) = image.rgba_data() else {
        return false;
    };
    // Sampling every 97th pixel is enough to tell a real dark window from the
    // solid black macOS returns for a window it could not see.
    let mut seen = 0;
    for pixel in data.chunks_exact(4 * 97) {
        seen += 1;
        if pixel[0] > 12 || pixel[1] > 12 || pixel[2] > 12 {
            return false;
        }
    }
    seen > 0
}

fn even(value: f64) -> u32 {
    let rounded = value.round().max(2.0) as u32;
    rounded - (rounded % 2)
}

fn shareable_content() -> Result<SCShareableContent, String> {
    // Every window, including other Spaces and fullscreen apps. Asking for
    // on-screen only hid exactly the apps the user was trying to pick.
    SCShareableContent::create()
        .with_on_screen_windows_only(false)
        .with_exclude_desktop_windows(true)
        .get()
        .map_err(|error| {
            format!(
                "ScreenCaptureKit could not list what is on screen. \
                 Check Screen Recording access for Lumen: {error}"
            )
        })
}

/// Menus, the Dock, the window server, and our own window are not things a
/// person means to record. Only normal application windows at layer zero,
/// whether they are on this Space, another Space, or minimized.
fn is_recordable_window(window: &SCWindow) -> bool {
    if window.window_layer() != 0 {
        return false;
    }
    let title = window.title().unwrap_or_default();
    let frame = window.frame();
    if title.trim().is_empty() || frame.size.width < 80.0 || frame.size.height < 60.0 {
        return false;
    }
    let Some(app) = window.owning_application() else {
        return false;
    };
    let name = app.application_name().to_lowercase();
    let bundle = app.bundle_identifier().to_lowercase();
    if bundle == "cloud.lumen.app" || name == "lumen" {
        return false;
    }
    !matches!(
        name.as_str(),
        "window server"
            | "dock"
            | "control center"
            | "notification center"
            | "systemuiserver"
            | "loginwindow"
            | "spotlight"
            | "universal control"
            | "screencaptureui"
            | "wallpaper"
    )
}

fn display_width(display: &SCDisplay) -> u32 {
    display.width().max(1)
}

fn display_height(display: &SCDisplay) -> u32 {
    display.height().max(1)
}

fn display_thumbnail(display: &SCDisplay) -> String {
    let width = display_width(display);
    let height = display_height(display);
    let thumb_width = 640.0_f64.min(f64::from(width));
    let thumb_height = (thumb_width * f64::from(height) / f64::from(width)).max(2.0);
    let filter = match SCContentFilter::create().with_display(display).build() {
        Ok(filter) => filter,
        Err(_) => return String::new(),
    };
    let config = SCStreamConfiguration::new()
        .with_width(even(thumb_width))
        .with_height(even(thumb_height));
    match SCScreenshotManager::capture_image(&filter, &config) {
        Ok(image) => image_data_url(&image).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn display_sources(content: &SCShareableContent) -> Vec<Source> {
    content
        .displays()
        .iter()
        .enumerate()
        .map(|(index, display)| Source {
            id: format!("display:{}", display.display_id()),
            name: format!("Display {}", index + 1),
            kind: "screen".to_string(),
            thumbnail: display_thumbnail(display),
            display_id: Some(display.display_id().to_string()),
            pixel_width: Some(display_width(display)),
            pixel_height: Some(display_height(display)),
        })
        .collect()
}

fn window_sources(content: &SCShareableContent) -> Vec<Source> {
    let mut windows: Vec<Source> = content
        .windows()
        .into_iter()
        .filter(is_recordable_window)
        .map(|window| {
            let app = window
                .owning_application()
                .map(|application| application.application_name())
                .unwrap_or_default();
            let title = window.title().unwrap_or_default();
            let name = if app.is_empty() || title.starts_with(&app) {
                title
            } else {
                format!("{app} — {title}")
            };
            let frame = window.frame();
            Source {
                id: format!("window:{}", window.window_id()),
                name,
                kind: "window".to_string(),
                // Windows arrive without a still so the picker is instant. The
                // renderer asks for each tile's picture in the background.
                thumbnail: String::new(),
                display_id: None,
                pixel_width: Some(frame.size.width.round().max(1.0) as u32),
                pixel_height: Some(frame.size.height.round().max(1.0) as u32),
            }
        })
        .collect();
    windows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    windows
}

fn find_display(content: &SCShareableContent, id: u32) -> Option<SCDisplay> {
    content
        .displays()
        .into_iter()
        .find(|display| display.display_id() == id)
}

fn find_window(content: &SCShareableContent, id: u32, name: &str) -> Option<SCWindow> {
    let windows = content.windows();
    windows
        .iter()
        .find(|window| window.window_id() == id)
        .cloned()
        .or_else(|| {
            // macOS can recycle ids between the list and the click. The name
            // is the second key, the same fallback Electron used.
            windows
                .iter()
                .find(|window| {
                    let app = window
                        .owning_application()
                        .map(|application| application.application_name())
                        .unwrap_or_default();
                    let title = window.title().unwrap_or_default();
                    name == title || name == format!("{app} — {title}")
                })
                .cloned()
        })
}

fn thumbnail_for(source_id: &str) -> Result<String, String> {
    let content = shareable_content()?;
    let (kind, id_text) = source_id
        .split_once(':')
        .ok_or_else(|| "That Source is not recognised.".to_string())?;
    let id: u32 = id_text
        .parse()
        .map_err(|_| "That Source is not recognised.".to_string())?;

    if kind == "display" {
        let display = find_display(&content, id).ok_or("That Display is gone.")?;
        return Ok(display_thumbnail(&display));
    }
    if kind != "window" {
        return Err("That Source is not recognised.".to_string());
    }

    let window = find_window(&content, id, "").ok_or("That Window is gone.")?;
    let frame = window.frame();
    let width = even(480.0_f64.min(frame.size.width));
    let height = even(width as f64 * frame.size.height / frame.size.width.max(1.0));
    let filter = SCContentFilter::create()
        .with_window(&window)
        .build()
        .map_err(|error| format!("Could not target that Window: {error}"))?;
    let config = SCStreamConfiguration::new()
        .with_width(width)
        .with_height(height);
    let image = SCScreenshotManager::capture_image(&filter, &config)
        .map_err(|error| format!("macOS refused the capture: {error}"))?;
    if image_is_blank(&image) {
        return Ok(String::new());
    }
    image_data_url(&image)
}

fn set_window_sharing(window: &tauri::WebviewWindow, sharing: usize) -> Result<(), String> {
    let pointer = window.ns_window().map_err(|error| error.to_string())? as usize;
    let (done, wait) = mpsc::channel();
    window
        .run_on_main_thread(move || {
            unsafe {
                let object = pointer as *mut objc2::runtime::AnyObject;
                let _: () = objc2::msg_send![object, setSharingType: sharing];
            }
            let _ = done.send(());
        })
        .map_err(|error| error.to_string())?;
    // The window must be hidden before the stream starts, not one frame later.
    let _ = wait.recv_timeout(Duration::from_millis(800));
    Ok(())
}

/// Hides Lumen while a Session runs, and puts it back if the Session fails to
/// start. `mem::forget` keeps it hidden for a Session that did start.
struct SharingGuard {
    window: Option<tauri::WebviewWindow>,
}

impl Drop for SharingGuard {
    fn drop(&mut self) {
        if let Some(window) = &self.window {
            let _ = set_window_sharing(window, 2);
        }
    }
}

// ---------------------------------------------------------------------------
// Permissions and settings
// ---------------------------------------------------------------------------

fn media_status(media_type: &str) -> String {
    let Some(class) = objc2::runtime::AnyClass::get(c"AVCaptureDevice") else {
        return "not-determined".to_string();
    };
    let media = objc2_foundation::NSString::from_str(media_type);
    let status: isize = unsafe {
        objc2::msg_send![class, authorizationStatusForMediaType: &*media]
    };
    match status {
        3 => "granted".to_string(),
        2 => "denied".to_string(),
        1 => "restricted".to_string(),
        _ => "not-determined".to_string(),
    }
}

fn screen_status() -> String {
    // Preflight only. Enumerating here would make macOS show its Screen
    // Recording prompt on every launch, before the user asked for anything.
    if unsafe { CGPreflightScreenCaptureAccess() } {
        "granted".to_string()
    } else {
        "denied".to_string()
    }
}

#[tauri::command]
async fn get_permissions() -> PermissionReport {
    PermissionReport {
        screen: screen_status(),
        microphone: media_status("soun"),
        camera: media_status("vide"),
    }
}

/// Adds Lumen to the Screen Recording list and shows the macOS prompt the
/// first time. Later calls only report the current state.
#[tauri::command]
async fn request_screen_permission() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

fn open_settings(url: &str) -> Result<(), String> {
    std::process::Command::new("open")
        .arg(url)
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_screen_recording_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
}

#[tauri::command]
fn open_microphone_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
}

#[tauri::command]
fn open_camera_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera")
}

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

#[tauri::command]
async fn list_sources() -> Result<Vec<Source>, String> {
    let content = shareable_content()?;
    let mut sources = display_sources(&content);
    sources.extend(window_sources(&content));
    Ok(sources)
}

#[tauri::command]
async fn refresh_screens() -> Result<Vec<Source>, String> {
    let content = shareable_content()?;
    Ok(display_sources(&content))
}

#[tauri::command]
async fn capture_thumbnail(source_id: String) -> Result<String, String> {
    thumbnail_for(&source_id)
}

#[tauri::command]
fn select_source(state: State<'_, AppState>, source_id: String, source_name: String) -> Result<(), String> {
    if !source_id.starts_with("display:") && !source_id.starts_with("window:") {
        return Err("That Source is not recognised.".to_string());
    }
    *lock(&state.selected, "source")? = Some(SelectedSource {
        id: source_id,
        name: source_name,
    });
    Ok(())
}

#[tauri::command]
fn clear_source(state: State<'_, AppState>) -> Result<(), String> {
    *lock(&state.selected, "source")? = None;
    Ok(())
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

fn read_region(region: Option<Region>) -> Option<Region> {
    let region = region?;
    let x = region.x.clamp(0.0, 1.0);
    let y = region.y.clamp(0.0, 1.0);
    let width = region.width.clamp(0.0, 1.0 - x);
    let height = region.height.clamp(0.0, 1.0 - y);
    if width < 0.01 || height < 0.01 {
        return None;
    }
    Some(Region {
        x,
        y,
        width,
        height,
    })
}

/// Starts the small live stream for the Source the user picked. One stream at a
/// time: a new pick stops the old one. The recorder is not involved, so a
/// preview failure can never touch the MP4.
#[tauri::command]
async fn begin_preview(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    source_id: String,
    source_name: String,
    region: Option<Region>,
) -> Result<(), String> {
    let mut preview = lock(&state.preview, "preview")?;
    if let Some(previous) = preview.take() {
        let _ = previous.stream.stop_capture();
    }

    let content = shareable_content()?;
    let (kind, id_text) = source_id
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
        let window = find_window(&content, id, &source_name).ok_or("That Window is gone.")?;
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
    let preview_width = 960.0_f64.min(f64::from(record_width));
    let preview_height = (preview_width * f64::from(record_height)
        / f64::from(record_width).max(1.0))
    .max(2.0);

    let mut config = SCStreamConfiguration::new()
        .with_width(even(preview_width))
        .with_height(even(preview_height))
        .with_fps(10)
        .with_shows_cursor(true)
        .with_queue_depth(3)
        .with_captures_audio(false);
    if let Some(rect) = source_rect {
        config = config.with_source_rect(rect);
    }

    let mut stream = SCStream::new(&filter, &config)
        .map_err(|error| format!("Could not start the preview: {error}"))?;
    stream
        .add_output_handler(
            PreviewHandler {
                app,
                source_id: source_id.clone(),
            },
            SCStreamOutputType::Screen,
        )
        .map_err(|error| format!("Could not watch the preview: {error}"))?;
    stream
        .start_capture()
        .map_err(|error| format!("Could not start the preview: {error}"))?;

    *preview = Some(PreviewStream { stream });
    Ok(())
}

#[tauri::command]
fn end_preview(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(preview) = lock(&state.preview, "preview")?.take() {
        let _ = preview.stream.stop_capture();
    }
    Ok(())
}

#[tauri::command]
async fn begin_session(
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
async fn begin_camera(state: State<'_, AppState>, extension: String) -> Result<(), String> {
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
async fn write_camera_chunk(state: State<'_, AppState>, base64: String) -> Result<(), String> {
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
async fn clear_camera(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(clip) = lock(&state.camera, "camera")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    Ok(())
}

#[tauri::command]
async fn begin_microphone(state: State<'_, AppState>, extension: String) -> Result<(), String> {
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
async fn write_microphone_chunk(state: State<'_, AppState>, base64: String) -> Result<(), String> {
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
async fn clear_microphone(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(clip) = lock(&state.microphone, "microphone")?.take() {
        let _ = fs::remove_file(clip.path);
    }
    Ok(())
}

fn ffmpeg_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    if let Ok(resources) = app.path().resource_dir() {
        let bundled = resources.join("ffmpeg");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .join("node_modules/ffmpeg-static/ffmpeg");
    dev.is_file().then_some(dev)
}

fn nonempty(path: &Path) -> bool {
    fs::metadata(path).map(|size| size.len() > 0).unwrap_or(false)
}

/// Draws the Frame and joins narration onto the finished recording. This is
/// the only step that runs ffmpeg. A failure leaves the screen recording as it
/// was, so neither an overlay nor a microphone can lose a Session.
fn finish_media(
    app: &tauri::AppHandle,
    session: &NativeSession,
    camera: Option<&CameraClip>,
    microphone: Option<&MicrophoneClip>,
) -> Result<(), String> {
    let camera_ready = camera.filter(|clip| nonempty(&clip.path));
    let microphone_ready = microphone.filter(|clip| nonempty(&clip.path));
    if camera_ready.is_none() && microphone_ready.is_none() {
        if let Some(clip) = camera {
            let _ = fs::remove_file(&clip.path);
        }
        if let Some(clip) = microphone {
            let _ = fs::remove_file(&clip.path);
        }
        return Ok(());
    }

    let binary = ffmpeg_path(app).ok_or_else(|| {
        "ffmpeg is missing, so the Frame and narration could not be added.".to_string()
    })?;
    let framed = session.folder.join("recording.media.mp4");

    let mut args: Vec<std::ffi::OsString> = vec!["-y".into(), "-i".into()];
    args.push(session.output.clone().into_os_string());
    let mut next_input = 1u32;
    let camera_input = camera_ready.map(|clip| {
        args.push("-i".into());
        args.push(clip.path.clone().into_os_string());
        let index = next_input;
        next_input += 1;
        index
    });
    let microphone_input = microphone_ready.map(|clip| {
        args.push("-i".into());
        args.push(clip.path.clone().into_os_string());
        let index = next_input;
        next_input += 1;
        index
    });

    let filter = camera_input.map(|index| {
        // The same circle the old compositor drew: a fifth of the shorter
        // side, inset by four percent, with a thin dark ring.
        let shorter = session.record_width.min(session.record_height);
        let diameter = (((f64::from(shorter) * 0.2).round() as u32).max(2)) & !1;
        let margin = ((f64::from(shorter) * 0.04).round() as u32).max(2);
        let ring = ((f64::from(diameter) * 0.02).round() as u32).max(2);
        let outer = diameter + ring * 2;
        let inner = f64::from(diameter) / 2.0;
        let outer = f64::from(outer) / 2.0;
        let left = session.frame.corner == "top-left" || session.frame.corner == "bottom-left";
        let top = session.frame.corner == "top-left" || session.frame.corner == "top-right";
        let x = if left {
            margin
        } else {
            session.record_width.saturating_sub(margin + diameter)
        };
        let y = if top {
            margin
        } else {
            session.record_height.saturating_sub(margin + diameter)
        };
        format!(
            "[{index}:v]crop='min(iw,ih)':'min(iw,ih)',scale={diameter}:{diameter},\
             pad={side}:{side}:{ring}:{ring}:color=0x0a0a0a,format=rgba,\
             geq=r='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),r(X,Y),10)':\
             g='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),g(X,Y),10)':\
             b='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),b(X,Y),10)':\
             a='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{outer}),255,0)'[cam];\
             [0:v][cam]overlay={x}:{y}:shortest=1[v]",
            side = diameter + ring * 2,
            inner = inner * inner,
            outer = outer * outer,
            x = x.saturating_sub(ring),
            y = y.saturating_sub(ring),
        )
    });

    if let Some(filter) = filter.as_deref() {
        args.push("-filter_complex".into());
        args.push(filter.into());
        args.push("-map".into());
        args.push("[v]".into());
    } else {
        args.push("-map".into());
        args.push("0:v".into());
    }
    if let Some(index) = microphone_input {
        args.push("-map".into());
        args.push(format!("{index}:a").into());
        args.push("-c:a".into());
        args.push("aac".into());
        args.push("-b:a".into());
        args.push("160k".into());
    }
    args.push("-shortest".into());
    args.push("-movflags".into());
    args.push("+faststart".into());

    let attempt = |codec: &[&str]| -> bool {
        let mut command = std::process::Command::new(&binary);
        command.args(&args);
        command.args(codec);
        command.arg(&framed);
        command.status().map(|status| status.success()).unwrap_or(false)
    };

    let done = if camera_input.is_some() {
        attempt(&["-c:v", "h264_videotoolbox", "-b:v", "8M", "-pix_fmt", "yuv420p"])
            || attempt(&[
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
            ])
    } else {
        attempt(&["-c:v", "copy"])
    };
    if !done {
        let _ = fs::remove_file(&framed);
        return Err("ffmpeg could not add the Frame or narration.".to_string());
    }
    fs::rename(&framed, &session.output)
        .map_err(|error| format!("Could not publish the final recording: {error}"))?;
    if let Some(clip) = camera {
        let _ = fs::remove_file(&clip.path);
    }
    if let Some(clip) = microphone {
        let _ = fs::remove_file(&clip.path);
    }
    Ok(())
}

fn write_meta(session: &NativeSession, duration_seconds: u64) {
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

fn stop_native(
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
async fn finish_session(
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
async fn cancel_session(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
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

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

fn inside_library(root: &Path, folder: &str) -> Result<PathBuf, String> {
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
async fn list_recordings(state: State<'_, AppState>) -> Result<Vec<RecordingEntry>, String> {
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
async fn library_playback_url(state: State<'_, AppState>, folder: String) -> Result<String, String> {
    inside_library(&state.library_root, &folder).map(|path| path.to_string_lossy().to_string())
}

#[tauri::command]
async fn delete_recording(state: State<'_, AppState>, folder: String) -> Result<(), String> {
    let file = inside_library(&state.library_root, &folder)?;
    let directory = file
        .parent()
        .ok_or_else(|| "That Recording folder is not valid.".to_string())?
        .to_path_buf();
    fs::remove_dir_all(&directory)
        .map_err(|error| format!("Could not delete the Recording: {error}"))
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let resolver = app.path();
            let base = resolver
                .video_dir()
                .or_else(|_| resolver.home_dir())
                .unwrap_or_else(|_| PathBuf::from("."));
            let library_root = base.join("Lumen");
            let _ = fs::create_dir_all(&library_root);

            app.manage(AppState {
                library_root,
                selected: Mutex::new(None),
                session: Mutex::new(None),
                preview: Mutex::new(None),
                camera: Mutex::new(None),
                microphone: Mutex::new(None),
            });

            // A close in the middle of a Session still finalizes the file.
            let handle = app.handle().clone();
            if let Some(window) = app.get_webview_window("main") {
                window.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                        let state = handle.state::<AppState>();
                        let open = match state.session.lock() {
                            Ok(mut guard) => guard.take(),
                            Err(_) => None,
                        };
                        if let Some(preview) =
                            state.preview.lock().ok().and_then(|mut guard| guard.take())
                        {
                            let _ = preview.stream.stop_capture();
                        }
                        let camera = state.camera.lock().ok().and_then(|mut guard| guard.take());
                        let microphone = state
                            .microphone
                            .lock()
                            .ok()
                            .and_then(|mut guard| guard.take());
                        if let Some(session) = open {
                            let _ = stop_native(None, session, 0, camera, microphone);
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_permissions,
            request_screen_permission,
            quit_app,
            open_screen_recording_settings,
            open_microphone_settings,
            open_camera_settings,
            list_sources,
            refresh_screens,
            capture_thumbnail,
            select_source,
            clear_source,
            begin_preview,
            end_preview,
            begin_session,
            begin_camera,
            write_camera_chunk,
            clear_camera,
            begin_microphone,
            write_microphone_chunk,
            clear_microphone,
            finish_session,
            cancel_session,
            list_recordings,
            library_playback_url,
            delete_recording
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}

fn main() {
    run();
}
