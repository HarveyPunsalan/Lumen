#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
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
            relaunch
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}
