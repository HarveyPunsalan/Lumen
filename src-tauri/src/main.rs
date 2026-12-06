use screencapturekit::screenshot_manager::{CGImageExt, ImageFormat, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContent;
use screencapturekit::stream::configuration::SCStreamConfiguration;
use screencapturekit::stream::content_filter::SCContentFilter;
use serde::Serialize;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// The one still this proof writes. Overwritten on every capture.
fn capture_path() -> std::path::PathBuf {
    std::env::temp_dir().join("lumen-capture.png")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowInfo {
    id: u32,
    app: String,
    title: String,
    width: u32,
    height: u32,
    on_screen: bool,
}

#[tauri::command]
fn permission_granted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// Shows the macOS prompt if this app has never asked. Blocks until answered.
#[tauri::command]
fn request_permission() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

#[tauri::command]
fn open_screen_recording_settings() -> Result<(), String> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Every window on the Mac, including the ones on other Spaces.
#[tauri::command]
fn list_windows() -> Result<Vec<WindowInfo>, String> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(false)
        .with_exclude_desktop_windows(true)
        .get()
        .map_err(|error| format!("ScreenCaptureKit could not list windows: {error}"))?;

    let mut windows: Vec<WindowInfo> = content
        .windows()
        .into_iter()
        .filter_map(|window| {
            let title = window.title().unwrap_or_default();
            let frame = window.frame();
            let width = frame.size.width as u32;
            let height = frame.size.height as u32;
            if title.is_empty() || width == 0 || height == 0 {
                return None;
            }
            Some(WindowInfo {
                id: window.window_id(),
                app: window
                    .owning_application()
                    .map(|app| app.application_name())
                    .unwrap_or_default(),
                title,
                width,
                height,
                on_screen: window.is_on_screen(),
            })
        })
        .collect();

    windows.sort_by(|a, b| a.app.cmp(&b.app).then_with(|| a.title.cmp(&b.title)));
    Ok(windows)
}

/// Captures one window, on screen or not, to a PNG and returns its path.
#[tauri::command]
fn capture_window(window_id: u32) -> Result<String, String> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(false)
        .with_exclude_desktop_windows(true)
        .get()
        .map_err(|error| format!("ScreenCaptureKit could not list windows: {error}"))?;

    let window = content
        .windows()
        .into_iter()
        .find(|window| window.window_id() == window_id)
        .ok_or("That window is gone. List windows again.")?;

    // Frame is in points; asking for 2x keeps Retina captures sharp.
    let frame = window.frame();
    let width = ((frame.size.width * 2.0) as u32).max(1);
    let height = ((frame.size.height * 2.0) as u32).max(1);

    let filter = SCContentFilter::create()
        .with_window(&window)
        .build()
        .map_err(|error| format!("Could not target that window: {error}"))?;

    let config = SCStreamConfiguration::new()
        .with_width(width)
        .with_height(height);

    let image = SCScreenshotManager::capture_image(&filter, &config)
        .map_err(|error| format!("macOS refused the capture: {error}"))?;

    let path = capture_path();
    let path_text = path.to_string_lossy().to_string();
    image
        .save(&path_text, ImageFormat::Png)
        .map_err(|error| format!("Could not save the PNG: {error}"))?;

    Ok(path_text)
}

#[tauri::command]
fn open_capture() -> Result<(), String> {
    std::process::Command::new("open")
        .arg(capture_path())
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
fn relaunch() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
    std::process::exit(0);
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            permission_granted,
            request_permission,
            open_screen_recording_settings,
            list_windows,
            capture_window,
            open_capture,
            relaunch
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}
