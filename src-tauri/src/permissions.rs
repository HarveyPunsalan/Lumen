//! What macOS lets Lumen see, and staying out of its own picture.

use std::sync::mpsc;
use std::time::Duration;

use crate::model::PermissionReport;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

pub(crate) fn set_window_sharing(window: &tauri::WebviewWindow, sharing: usize) -> Result<(), String> {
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
pub(crate) struct SharingGuard {
    pub(crate) window: Option<tauri::WebviewWindow>,
}

impl Drop for SharingGuard {
    fn drop(&mut self) {
        if let Some(window) = &self.window {
            let _ = set_window_sharing(window, 2);
        }
    }
}

pub(crate) fn media_status(media_type: &str) -> String {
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

pub(crate) fn screen_status() -> String {
    // Preflight only. Enumerating here would make macOS show its Screen
    // Recording prompt on every launch, before the user asked for anything.
    if unsafe { CGPreflightScreenCaptureAccess() } {
        "granted".to_string()
    } else {
        "denied".to_string()
    }
}

#[tauri::command]
pub(crate) async fn get_permissions() -> PermissionReport {
    PermissionReport {
        screen: screen_status(),
        microphone: media_status("soun"),
        camera: media_status("vide"),
    }
}

/// Adds Lumen to the Screen Recording list and shows the macOS prompt the
/// first time. Later calls only report the current state.
#[tauri::command]
pub(crate) async fn request_screen_permission() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

#[tauri::command]
pub(crate) fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

pub(crate) fn open_settings(url: &str) -> Result<(), String> {
    std::process::Command::new("open")
        .arg(url)
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub(crate) fn open_screen_recording_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
}

#[tauri::command]
pub(crate) fn open_microphone_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
}

#[tauri::command]
pub(crate) fn open_camera_settings() -> Result<(), String> {
    open_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera")
}
