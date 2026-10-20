//! Video-only annotations. Wall-clock cue times are captured by the runner;
//! FFmpeg composites them after capture, independently of encoder queue lag.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs::{self, File},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize)]
pub(super) struct Annotation {
    pub start: f64,
    pub title: String,
    pub subtitle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn composite(
    ffmpeg: &Path,
    directory: &Path,
    [width, height]: [u32; 2],
    fps: u32,
    duration: f64,
    annotations: &[Annotation],
    process: &Arc<Mutex<Option<Child>>>,
) -> Result<()> {
    let band = (height / 12).max(72) / 2 * 2;
    let title_size = (height / 36).max(22);
    let subtitle_size = (height / 52).max(16);
    // Reserve a band above the app rather than obscuring its controls or proof.
    let has_chapters = annotations.iter().any(|cue| cue.image.is_none());
    let mut filters = if !has_chapters {
        vec!["[0:v]null[scene0]".into()]
    } else {
        vec![format!(
            "[0:v]scale={width}:{}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:{band}:color=0x141A21[scene0]",
            height - band
        )]
    };
    let mut inputs = Vec::new();
    fs::create_dir(directory.join("annotations"))?;
    for (index, annotation) in annotations.iter().enumerate() {
        let end = annotations
            .get(index + 1)
            .map_or(duration, |next| next.start);
        let enable = format!("gte(t,{:.6})*lt(t,{end:.6})", annotation.start);
        let next = index + 1;
        if let Some(image) = &annotation.image {
            inputs.push(image);
            filters.push(format!(
                "[{}:v]scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=0x101820,format=rgb24[slide{index}]",
                inputs.len()
            ));
            filters.push(format!(
                "[scene{index}][slide{index}]overlay=eof_action=repeat:enable='{enable}'[scene{next}]"
            ));
            continue;
        }
        let mut text_filters = Vec::new();
        for (name, text, font_size, y) in [
            ("title", &annotation.title, title_size, band / 6),
            (
                "subtitle",
                &annotation.subtitle,
                subtitle_size,
                band * 3 / 5,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            let file = format!("annotations/{index}-{name}.txt");
            fs::write(directory.join(&file), text)?;
            // Paths are generated ASCII names. The user text never enters a
            // filter expression, shell, or drawtext expansion.
            text_filters.push(format!(
                "drawtext=font=DejaVu Sans:textfile={file}:expansion=none:fontsize={font_size}:fontcolor=white:x={}:y={y}:enable='{enable}'",
                width / 50
            ));
        }
        filters.push(format!(
            "[scene{index}]{}[scene{next}]",
            text_filters.join(",")
        ));
    }
    filters.push(format!("[scene{}]null[out]", annotations.len()));
    fs::write(directory.join("annotations.ffmpeg"), filters.join(";\n"))?;
    let ffmpeg = if ffmpeg.components().count() > 1 {
        ffmpeg.canonicalize()?
    } else {
        ffmpeg.into()
    };
    let mut command = Command::new(ffmpeg);
    command.current_dir(directory).args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-i",
        "video.mp4",
    ]);
    for image in inputs {
        command.args(["-i", image]);
    }
    let child = command
        .args([
            "-an",
            "-filter_complex_script",
            "annotations.ffmpeg",
            "-map",
            "[out]",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-r",
            &fps.to_string(),
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "video.annotated.mp4",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(directory.join("annotations-encoder.log"))?)
        .spawn()
        .context("Cannot start video annotation encoder")?;
    *process.lock().unwrap() = Some(child);
    let start = Instant::now();
    loop {
        if let Some(status) = process.lock().unwrap().as_mut().unwrap().try_wait()? {
            ensure!(
                status.success(),
                "Video annotations failed; see annotations-encoder.log"
            );
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(90),
            "Video annotation encoding timed out"
        );
        thread::sleep(Duration::from_millis(25));
    }
    fs::rename(
        directory.join("video.annotated.mp4"),
        directory.join("video.mp4"),
    )?;
    Ok(())
}
