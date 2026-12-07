//! Lumen's backend. ScreenCaptureKit for capture, the filesystem for the
//! Library, and nothing else.

mod capture;
mod export;
mod library;
mod model;
mod permissions;
mod session;
mod state;
mod util;

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use tauri::Manager;

use crate::state::AppState;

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
                            let _ = session::stop_native(None, session, 0, camera, microphone);
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            permissions::get_permissions,
            permissions::request_screen_permission,
            permissions::quit_app,
            permissions::open_screen_recording_settings,
            permissions::open_microphone_settings,
            permissions::open_camera_settings,
            capture::sources::list_sources,
            capture::sources::refresh_screens,
            capture::sources::capture_thumbnail,
            capture::sources::select_source,
            capture::sources::clear_source,
            capture::preview::begin_preview,
            capture::preview::end_preview,
            session::begin_session,
            session::begin_camera,
            session::write_camera_chunk,
            session::clear_camera,
            session::begin_microphone,
            session::write_microphone_chunk,
            session::clear_microphone,
            session::finish_session,
            session::cancel_session,
            library::list_recordings,
            library::library_playback_url,
            library::delete_recording
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Lumen");
}

fn main() {
    run();
}
