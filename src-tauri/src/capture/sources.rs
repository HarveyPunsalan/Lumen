//! Listing what Lumen can capture, and the still shown on each card.

use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::SCScreenshotManager;
use tauri::State;

use crate::capture::image::{image_data_url, image_is_blank};
use crate::model::Source;
use crate::state::{lock, AppState, SelectedSource};
use crate::util::even;

pub(crate) fn shareable_content() -> Result<SCShareableContent, String> {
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
pub(crate) fn is_recordable_window(window: &SCWindow) -> bool {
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

pub(crate) fn display_width(display: &SCDisplay) -> u32 {
    display.width().max(1)
}

pub(crate) fn display_height(display: &SCDisplay) -> u32 {
    display.height().max(1)
}

pub(crate) fn display_thumbnail(display: &SCDisplay) -> String {
    let width = display_width(display);
    let height = display_height(display);
    let thumb_width = 1280.0_f64.min(f64::from(width));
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

pub(crate) fn display_sources(content: &SCShareableContent) -> Vec<Source> {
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

pub(crate) fn window_sources(content: &SCShareableContent) -> Vec<Source> {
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

pub(crate) fn find_display(content: &SCShareableContent, id: u32) -> Option<SCDisplay> {
    content
        .displays()
        .into_iter()
        .find(|display| display.display_id() == id)
}

pub(crate) fn find_window(content: &SCShareableContent, id: u32, name: &str) -> Option<SCWindow> {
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

pub(crate) fn thumbnail_for(source_id: &str) -> Result<String, String> {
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
    let width = even(960.0_f64.min(frame.size.width));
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


#[tauri::command]
pub(crate) async fn list_sources() -> Result<Vec<Source>, String> {
    let content = shareable_content()?;
    let mut sources = display_sources(&content);
    sources.extend(window_sources(&content));
    Ok(sources)
}

#[tauri::command]
pub(crate) async fn refresh_screens() -> Result<Vec<Source>, String> {
    let content = shareable_content()?;
    Ok(display_sources(&content))
}

#[tauri::command]
pub(crate) async fn capture_thumbnail(source_id: String) -> Result<String, String> {
    thumbnail_for(&source_id)
}

#[tauri::command]
pub(crate) fn select_source(state: State<'_, AppState>, source_id: String, source_name: String) -> Result<(), String> {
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
pub(crate) fn clear_source(state: State<'_, AppState>) -> Result<(), String> {
    *lock(&state.selected, "source")? = None;
    Ok(())
}
