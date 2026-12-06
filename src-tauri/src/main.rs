use screencapturekit::shareable_content::SCShareableContent;
use serde::Serialize;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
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
            relaunch
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}
