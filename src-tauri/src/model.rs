//! The shapes that cross the Tauri boundary.

use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Source {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) thumbnail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) display_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pixel_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pixel_height: Option<u32>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Region {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Deserialize, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameSettings {
    pub(crate) enabled: bool,
    pub(crate) corner: String,
    pub(crate) background: String,
}

impl Default for FrameSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            corner: "bottom-right".to_string(),
            background: "sharp".to_string(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionStarted {
    pub(crate) folder: String,
    /// A still of exactly what the recorder is capturing, for the recording
    /// screen. Empty when the still could not be taken.
    pub(crate) preview: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordingEntry {
    pub(crate) name: String,
    pub(crate) folder: String,
    pub(crate) started_at: u64,
    pub(crate) size_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PermissionReport {
    pub(crate) screen: String,
    pub(crate) microphone: String,
    pub(crate) camera: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SegmentMeta {
    pub(crate) index: u32,
    pub(crate) file_name: String,
    pub(crate) source_id: String,
    pub(crate) source_name: String,
    pub(crate) started_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionMeta {
    pub(crate) id: String,
    pub(crate) folder: String,
    pub(crate) started_at: u64,
    pub(crate) duration_seconds: u64,
    pub(crate) source_id: String,
    pub(crate) source_name: String,
    pub(crate) frame: FrameSettings,
    pub(crate) segments: Vec<SegmentMeta>,
}
