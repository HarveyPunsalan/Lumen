//! Turning a captured image into something the renderer can display.

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use screencapturekit::screenshot_manager::{CGImageExt, ImageFormat};

use crate::util::base64;

pub(crate) static THUMBNAIL_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(crate) fn image_data_url(image: &screencapturekit::CGImage) -> Result<String, String> {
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
pub(crate) fn image_is_blank(image: &screencapturekit::CGImage) -> bool {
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
