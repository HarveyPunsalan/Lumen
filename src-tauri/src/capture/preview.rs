//! The small live stream behind the Window card the user clicked.

use screencapturekit::prelude::*;
use tauri::{Emitter, State};

use crate::capture::image::image_data_url;
use crate::capture::sources::{find_display, find_window, shareable_content};
use crate::capture::target::read_region;
use crate::model::Region;
use crate::state::{lock, AppState, PreviewStream};
use crate::util::even;

pub(crate) struct PreviewHandler {
    pub(crate) app: tauri::AppHandle,
    pub(crate) source_id: String,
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

#[tauri::command]
pub(crate) async fn begin_preview(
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
pub(crate) fn end_preview(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(preview) = lock(&state.preview, "preview")?.take() {
        let _ = preview.stream.stop_capture();
    }
    Ok(())
}
