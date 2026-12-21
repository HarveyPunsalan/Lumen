//! The one ffmpeg pass: Frame and narration onto the native MP4.

use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use tauri::{Emitter, Manager};

use crate::state::{CameraClip, MicrophoneClip, NativeSession};

pub(crate) fn ffmpeg_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    if let Ok(resources) = app.path().resource_dir() {
        let bundled = resources.join("ffmpeg");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .join("node_modules/ffmpeg-static/ffmpeg");
    dev.is_file().then_some(dev)
}

pub(crate) fn nonempty(path: &Path) -> bool {
    fs::metadata(path).map(|size| size.len() > 0).unwrap_or(false)
}

/// Draws the Frame and joins narration onto the finished recording, then
/// writes a constant 30fps timeline. This is the only step that runs ffmpeg.
/// A failure leaves the screen recording as it was, so neither an overlay nor
/// a microphone can lose a Session.
pub(crate) fn finish_media(
    app: &tauri::AppHandle,
    session: &NativeSession,
    camera: Option<&CameraClip>,
    microphone: Option<&MicrophoneClip>,
    duration_seconds: u64,
) -> Result<(), String> {
    let camera_ready = camera.filter(|clip| nonempty(&clip.path));
    let microphone_ready = microphone.filter(|clip| nonempty(&clip.path));

    let binary = ffmpeg_path(app).ok_or_else(|| {
        "ffmpeg is missing, so the recording could not be finished.".to_string()
    })?;
    let framed = session.folder.join("recording.media.mp4");

    let mut args: Vec<std::ffi::OsString> = vec![
        "-y".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        "-i".into(),
    ];
    args.push(session.output.clone().into_os_string());
    let mut next_input = 1u32;
    let camera_input = camera_ready.map(|clip| {
        args.push("-i".into());
        args.push(clip.path.clone().into_os_string());
        let index = next_input;
        next_input += 1;
        index
    });
    let microphone_input = microphone_ready.map(|clip| {
        args.push("-i".into());
        args.push(clip.path.clone().into_os_string());
        let index = next_input;
        next_input += 1;
        index
    });

    let filter = camera_input.map(|index| {
        // The same circle the old compositor drew: a fifth of the shorter
        // side, inset by four percent, with a thin dark ring.
        let shorter = session.record_width.min(session.record_height);
        let diameter = (((f64::from(shorter) * 0.2).round() as u32).max(2)) & !1;
        let margin = ((f64::from(shorter) * 0.04).round() as u32).max(2);
        let ring = ((f64::from(diameter) * 0.02).round() as u32).max(2);
        let outer = diameter + ring * 2;
        let inner = f64::from(diameter) / 2.0;
        let outer = f64::from(outer) / 2.0;
        let left = session.frame.corner == "top-left" || session.frame.corner == "bottom-left";
        let top = session.frame.corner == "top-left" || session.frame.corner == "top-right";
        let x = if left {
            margin
        } else {
            session.record_width.saturating_sub(margin + diameter)
        };
        let y = if top {
            margin
        } else {
            session.record_height.saturating_sub(margin + diameter)
        };
        format!(
            "[{index}:v]crop='min(iw,ih)':'min(iw,ih)',scale={diameter}:{diameter},\
             pad={side}:{side}:{ring}:{ring}:color=0x0a0a0a,format=rgba,\
             geq=r='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),r(X,Y),10)':\
             g='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),g(X,Y),10)':\
             b='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{inner}),b(X,Y),10)':\
             a='if(lte((X-W/2)*(X-W/2)+(Y-H/2)*(Y-H/2),{outer}),255,0)'[cam];\
             [0:v][cam]overlay={x}:{y}:shortest=1[v]",
            side = diameter + ring * 2,
            inner = inner * inner,
            outer = outer * outer,
            x = x.saturating_sub(ring),
            y = y.saturating_sub(ring),
        )
    });

    if let Some(filter) = filter.as_deref() {
        args.push("-filter_complex".into());
        args.push(filter.into());
        args.push("-map".into());
        args.push("[v]".into());
    } else {
        args.push("-map".into());
        args.push("0:v".into());
        // ScreenCaptureKit writes variable timestamps (33, 50, 83, 133ms).
        // Players step on that; a constant timeline plays the same frames with
        // a steady cadence.
        args.push("-vf".into());
        args.push("fps=30".into());
    }
    if let Some(index) = microphone_input {
        args.push("-map".into());
        args.push(format!("{index}:a").into());
        args.push("-c:a".into());
        args.push("aac".into());
        args.push("-b:a".into());
        args.push("160k".into());
    }
    args.push("-shortest".into());
    args.push("-movflags".into());
    args.push("+faststart".into());

    // ffmpeg reports its position on stdout as it encodes. Map that onto the
    // save bar from 10% at the start of the pass to 95% at the last frame;
    // only a finished rename earns 100%.
    let duration = duration_seconds.max(1) as f64;
    let mut shown = 0.1_f64;
    let mut attempt = |codec: &[&str]| -> bool {
        let mut command = std::process::Command::new(&binary);
        command.args(&args);
        command.args(codec);
        command.arg(&framed);
        let Ok(mut child) = command.stdout(std::process::Stdio::piped()).spawn() else {
            return false;
        };
        if let Some(stdout) = child.stdout.take() {
            for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(value) = line.strip_prefix("out_time_us=") else {
                    continue;
                };
                let seconds = value
                    .trim()
                    .parse::<f64>()
                    .map(|micros| (micros / 1_000_000.0).max(0.0))
                    .unwrap_or(0.0);
                let fraction: f64 = (0.1 + 0.85 * (seconds / duration).min(1.0)).min(0.95);
                if fraction > shown {
                    shown = fraction;
                    let _ = app.emit(
                        "export:progress",
                        serde_json::json!({ "fraction": fraction }),
                    );
                }
            }
        }
        child.wait().map(|status| status.success()).unwrap_or(false)
    };

    let done = if camera_input.is_some() {
        attempt(&[
            "-r",
            "30",
            "-c:v",
            "h264_videotoolbox",
            "-b:v",
            "16M",
            "-pix_fmt",
            "yuv420p",
        ]) || attempt(&[
            "-r",
            "30",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
        ])
    } else {
        attempt(&["-c:v", "h264_videotoolbox", "-b:v", "16M", "-pix_fmt", "yuv420p"])
            || attempt(&[
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
            ])
    };
    if !done {
        let _ = fs::remove_file(&framed);
        return Err("ffmpeg could not finish the recording.".to_string());
    }
    fs::rename(&framed, &session.output)
        .map_err(|error| format!("Could not publish the final recording: {error}"))?;
    if let Some(clip) = camera {
        let _ = fs::remove_file(&clip.path);
    }
    if let Some(clip) = microphone {
        let _ = fs::remove_file(&clip.path);
    }
    Ok(())
}
