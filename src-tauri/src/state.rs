//! Lumen's runtime state. Data only; behaviour lives in the feature modules.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use screencapturekit::prelude::*;
use screencapturekit::recording_output::SCRecordingOutput;

use crate::model::FrameSettings;

pub(crate) struct SelectedSource {
    pub(crate) id: String,
    pub(crate) name: String,
}

pub(crate) struct NativeSession {
    pub(crate) id: String,
    pub(crate) folder: PathBuf,
    pub(crate) output: PathBuf,
    pub(crate) started_at: u64,
    pub(crate) source_id: String,
    pub(crate) source_name: String,
    pub(crate) frame: FrameSettings,
    pub(crate) record_width: u32,
    pub(crate) record_height: u32,
    pub(crate) stream: SCStream,
    pub(crate) recording: SCRecordingOutput,
}

pub(crate) struct CameraClip {
    pub(crate) path: PathBuf,
}

pub(crate) struct MicrophoneClip {
    pub(crate) path: PathBuf,
}

/// The live picture. Before a recording it is its own small stream; during one
/// it is repeated one-shot stills, so the recorder's stream keeps a single
/// output and ScreenCaptureKit never has to feed a second consumer.
pub(crate) enum PreviewStream {
    Stream(SCStream),
    Stills(Arc<AtomicBool>),
}

impl PreviewStream {
    pub(crate) fn stop(&self) {
        match self {
            Self::Stream(stream) => {
                let _ = stream.stop_capture();
            }
            Self::Stills(halt) => halt.store(true, Ordering::Relaxed),
        }
    }
}

pub(crate) struct AppState {
    pub(crate) library_root: PathBuf,
    pub(crate) selected: Mutex<Option<SelectedSource>>,
    pub(crate) session: Mutex<Option<NativeSession>>,
    pub(crate) preview: Mutex<Option<PreviewStream>>,
    pub(crate) camera: Mutex<Option<CameraClip>>,
    pub(crate) microphone: Mutex<Option<MicrophoneClip>>,
}

pub(crate) fn lock<'a, T>(value: &'a Mutex<T>, label: &str) -> Result<std::sync::MutexGuard<'a, T>, String> {
    value
        .lock()
        .map_err(|_| format!("Lumen's {label} state was poisoned. Restart the app."))
}
