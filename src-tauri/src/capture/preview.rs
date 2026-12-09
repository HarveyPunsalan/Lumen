//! The small live stream behind the picked Source. Before a recording it is
//! its own stream; during one it rides the recorder's stream, so the Display
//! is captured only once.

use std::sync::atomic::{AtomicU64, Ordering};

use screencapturekit::prelude::*;
use tauri::{Emitter, State};

use crate::capture::image::image_data_url_scaled;
use crate::capture::target::resolve;
use crate::model::Region;
use crate::state::{lock, AppState, PreviewStream};
use crate::util::{even, now_millis};

pub(crate) struct PreviewHandler {
    app: tauri::AppHandle,
    source_id: String,
    max_width: u32,
    min_interval_ms: u64,
    last_sent: AtomicU64,
}

impl PreviewHandler {
    pub(crate) fn new(
        app: tauri::AppHandle,
        source_id: String,
        max_width: u32,
        min_interval_ms: u64,
    ) -> Self {
        Self {
            app,
            source_id,
            max_width,
            min_interval_ms,
            last_sent: AtomicU64::new(0),
        }
    }
}

impl SCStreamOutputTrait for PreviewHandler {
    fn did_output_sample_buffer(&self, sample: CMSampleBuffer, of_type: SCStreamOutputType) {
        if of_type != SCStreamOutputType::Screen {
            return;
        }
        // On the recorder stream every frame arrives here. Throttle before
        // touching the image so the preview cannot slow the recording.
        if self.min_interval_ms > 0 {
            let now = now_millis();
            if now.saturating_sub(self.last_sent.load(Ordering::Relaxed)) < self.min_interval_ms {
                return;
            }
            self.last_sent.store(now, Ordering::Relaxed);
        }
        let Ok(image) = sample.cg_image() else {
            return;
        };
        let Ok(frame) = image_data_url_scaled(&image, self.max_width) else {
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

    let target = resolve(&source_id, &source_name, region)?;
    let preview_width = 960.0_f64.min(f64::from(target.record_width));
    let preview_height = (preview_width * f64::from(target.record_height)
        / f64::from(target.record_width).max(1.0))
    .max(2.0);

    let mut config = SCStreamConfiguration::new()
        .with_width(even(preview_width))
        .with_height(even(preview_height))
        .with_fps(10)
        .with_shows_cursor(true)
        .with_queue_depth(3)
        .with_captures_audio(false);
    if let Some(rect) = target.source_rect {
        config = config.with_source_rect(rect);
    }

    let mut stream = SCStream::new(&target.filter, &config)
        .map_err(|error| format!("Could not start the preview: {error}"))?;
    stream
        .add_output_handler(
            PreviewHandler::new(app, source_id.clone(), 960, 0),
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
