//! The small live stream behind the picked Source. Before a recording it is
//! its own stream; during one it rides the recorder's stream, so the Display
//! is captured only once.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::SCScreenshotManager;
use tauri::{Emitter, State};

use crate::capture::image::{image_data_url, image_data_url_scaled};
use crate::capture::target::{resolve, CaptureTarget};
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
        previous.stop();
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

    *preview = Some(PreviewStream::Stream(stream));
    Ok(())
}

#[tauri::command]
pub(crate) fn end_preview(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(preview) = lock(&state.preview, "preview")?.take() {
        preview.stop();
    }
    Ok(())
}

/// The live picture during a recording. The recorder's stream carries exactly
/// one output; the preview is repeated one-shot stills sized for the panel, so
/// no preview work sits between ScreenCaptureKit and the MP4.
pub(crate) fn start_stills(
    app: tauri::AppHandle,
    target: CaptureTarget,
    source_id: String,
    halt: Arc<AtomicBool>,
) {
    let width = 640.0_f64.min(f64::from(target.record_width));
    let height = (width * f64::from(target.record_height)
        / f64::from(target.record_width).max(1.0))
    .max(2.0);
    let mut config = SCStreamConfiguration::new()
        .with_width(even(width))
        .with_height(even(height));
    if let Some(rect) = target.source_rect {
        config = config.with_source_rect(rect);
    }

    std::thread::spawn(move || {
        let budget = std::time::Duration::from_millis(125);
        while !halt.load(Ordering::Relaxed) {
            let started = std::time::Instant::now();
            if let Ok(image) = SCScreenshotManager::capture_image(&target.filter, &config) {
                if let Ok(frame) = image_data_url(&image) {
                    let _ = app.emit(
                        "preview:frame",
                        serde_json::json!({ "id": source_id, "image": frame }),
                    );
                }
            }
            // Pad the rest of the frame budget, so a slow shot cannot build a
            // backlog of stale pictures.
            if let Some(rest) = budget.checked_sub(started.elapsed()) {
                std::thread::sleep(rest);
            }
        }
    });
}
