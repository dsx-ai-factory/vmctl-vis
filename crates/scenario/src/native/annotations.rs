// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

pub(super) fn prepare(
    chapter: &crate::config::Chapter,
    directory: &Path,
    [width, height]: [u32; 2],
    step: usize,
) -> Result<String> {
    let band = (height / 12).max(72) / 2 * 2;
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    let margin = (width / 50) as f32;
    let mut text = String::new();
    for (label, value, size, y) in [
        ("title", &chapter.title, (height / 36).max(22), band / 6),
        (
            "subtitle",
            &chapter.subtitle,
            (height / 52).max(16),
            band * 3 / 5,
        ),
    ] {
        if value.is_empty() {
            continue;
        }
        let layout =
            super::slides::Text::layout(&ctx, value, size as f32, width as f32 - 2. * margin);
        ensure!(
            layout.lines.len() == 1,
            "chapter {label} does not fit; shorten it or use a slide"
        );
        text.push_str(&layout.svg(margin, y as f32, "#ffffff"));
    }
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{band}'>\
        <rect width='100%' height='100%' fill='#141a21'/>\
        <g font-family='Ubuntu'>{text}</g></svg>"
    );
    let bytes = super::slides::rasterize(&svg, width, band)?;
    fs::create_dir_all(directory.join("captions"))?;
    let path = format!("captions/step-{step}.png");
    fs::write(directory.join(&path), bytes)?;
    Ok(path)
}

pub(super) fn encode_timeout(duration: f64) -> Duration {
    // Long scenarios can spend several minutes waiting for external readiness.
    // Allow the export time to grow with the captured video on software encoders.
    Duration::from_secs_f64((duration * 2.0).max(90.0))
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
        for (name, text) in [
            ("title", &annotation.title),
            ("subtitle", &annotation.subtitle),
        ] {
            if text.is_empty() {
                continue;
            }
            let file = format!("annotations/{index}-{name}.txt");
            fs::write(directory.join(&file), text)?;
        }
        let caption = annotation
            .caption
            .as_ref()
            .context("chapter caption was not prepared")?;
        inputs.push(caption);
        filters.push(format!(
            "[scene{index}][{}:v]overlay=x=0:y=0:eof_action=repeat:enable='{enable}'[scene{next}]",
            inputs.len()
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
    let encode_timeout = encode_timeout(duration);
    loop {
        if let Some(status) = process.lock().unwrap().as_mut().unwrap().try_wait()? {
            ensure!(
                status.success(),
                "Video annotations failed; see annotations-encoder.log"
            );
            break;
        }
        ensure!(
            start.elapsed() < encode_timeout,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_layout_rejects_clipping_and_retains_literal_previews() {
        let directory = tempfile::tempdir().unwrap();
        let mut chapter: crate::config::Chapter = serde_json::from_value(serde_json::json!({
            "title":"Literal %{n} & <quotes>", "subtitle":"Host 1 → DPU 1 → ToR 1 → ToR 2 → Storage 2"
        })).unwrap();
        let preview = prepare(&chapter, directory.path(), [1280, 800], 1).unwrap();
        assert!(
            fs::read(directory.path().join(preview))
                .unwrap()
                .starts_with(b"\x89PNG")
        );
        chapter.title = "W".repeat(120);
        assert!(
            prepare(&chapter, directory.path(), [1280, 800], 2)
                .unwrap_err()
                .to_string()
                .contains("title does not fit")
        );
        chapter.title = "Results".into();
        chapter.subtitle = "W".repeat(240);
        assert!(
            prepare(&chapter, directory.path(), [1280, 800], 3)
                .unwrap_err()
                .to_string()
                .contains("subtitle does not fit")
        );
    }
}
