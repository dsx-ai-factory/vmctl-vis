// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Prepare portable, full-frame slide assets before any scenario action runs.
use super::super::config::Slide;
use anyhow::{Context, Result, bail, ensure};
use egui::{Color32, FontId};
use resvg::{tiny_skia, usvg};
use std::{fs, io::Cursor, path::Path};

pub(super) fn prepare(
    slide: &Slide,
    base: &Path,
    directory: &Path,
    size: [u32; 2],
    step: usize,
) -> Result<String> {
    let bytes = if let Some(image) = &slide.image {
        let path = base.join(image);
        ensure!(
            fs::metadata(&path)
                .with_context(|| format!("cannot read slide PNG: {image}"))?
                .len()
                <= 16 * 1024 * 1024,
            "slide PNG exceeds 16 MiB: {image}"
        );
        let bytes = fs::read(&path).with_context(|| format!("cannot read slide PNG: {image}"))?;
        let mut reader = png::Decoder::new(Cursor::new(&bytes))
            .read_info()
            .with_context(|| format!("invalid slide PNG: {image}"))?;
        let info = reader.info();
        ensure!(
            info.animation_control.is_none()
                && u64::from(info.width) * u64::from(info.height) <= 16_000_000,
            "slide requires a static PNG up to 16 megapixels: {image}"
        );
        let mut pixels = vec![
            0;
            reader
                .output_buffer_size()
                .context("slide PNG is too large")?
        ];
        reader
            .next_frame(&mut pixels)
            .with_context(|| format!("cannot decode slide PNG: {image}"))?;
        bytes
    } else {
        render(slide, size)?
    };
    fs::create_dir_all(directory.join("slides"))?;
    let file = format!("slides/step-{step}.png");
    fs::write(directory.join(&file), bytes)?;
    Ok(file)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub(super) struct Text {
    pub lines: Vec<String>,
    size: f32,
}
impl Text {
    pub fn layout(ctx: &egui::Context, text: &str, size: f32, width: f32) -> Self {
        let galley = ctx.fonts_mut(|fonts| {
            fonts.layout(
                text.trim_end().replace('\t', "    "),
                FontId::proportional(size),
                Color32::WHITE,
                width,
            )
        });
        Self {
            lines: galley.rows.iter().map(|row| row.text()).collect(),
            size,
        }
    }
    fn height(&self) -> f32 {
        self.lines.len() as f32 * self.size * 1.35
    }
    pub fn svg(&self, x: f32, y: f32, color: &str) -> String {
        self.lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                format!(
                    "<text x='{x}' y='{}' font-size='{}' fill='{color}' xml:space='preserve'>{}</text>",
                    y + self.size + index as f32 * self.size * 1.35,
                    self.size,
                    escape(line)
                )
            })
            .collect()
    }
}

fn render(slide: &Slide, [width, height]: [u32; 2]) -> Result<Vec<u8>> {
    let ctx = egui::Context::default();
    // Initialize the same bundled fonts used for wrapping and SVG rasterization.
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    let margin = width.min(height) as f32 * 0.09;
    let available = width as f32 - margin * 2.;
    let title = Text::layout(
        &ctx,
        slide.title.as_deref().unwrap_or_default(),
        height as f32 / 20.,
        available,
    );
    let title_y = margin + height as f32 * 0.035;
    let body_y = title_y + title.height() + height as f32 * 0.045;
    let mut body_size = height as f32 / 32.;
    let body = loop {
        let body = Text::layout(&ctx, &slide.body, body_size, available);
        if body_y + body.height() <= height as f32 - margin {
            break body;
        }
        body_size -= 1.;
        if body_size < height as f32 / 48. {
            bail!("slide text does not fit; shorten it or split it across slides");
        }
    };
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}'>
        <rect width='100%' height='100%' fill='#101820'/>
        <rect x='{margin}' y='{margin}' width='{}' height='{}' fill='#68d8c5'/>
        <g font-family='Ubuntu'>{}{}</g></svg>",
        height as f32 * 0.08,
        height as f32 * 0.005,
        title.svg(margin, title_y, "#f4f7fa"),
        body.svg(margin, body_y, "#dce5ed"),
    );
    rasterize(&svg, width, height)
}

pub(super) fn rasterize(svg: &str, width: u32, height: u32) -> Result<Vec<u8>> {
    let mut options = usvg::Options::default();
    for font in egui::FontDefinitions::default().font_data.values() {
        options.fontdb_mut().load_font_data(font.font.to_vec());
    }
    options.fontdb_mut().set_sans_serif_family("Ubuntu");
    let tree = usvg::Tree::from_str(svg, &options).context("cannot render presentation text")?;
    let mut pixmap =
        tiny_skia::Pixmap::new(width, height).context("cannot allocate slide image")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().context("cannot encode slide PNG")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_that_cannot_fit_fails_instead_of_clipping_or_becoming_unreadable() {
        let slide = serde_json::from_value(json!({
            "title": "Intro",
            "body": "One line\n".repeat(80),
        }))
        .unwrap();
        assert!(
            render(&slide, [1280, 800])
                .unwrap_err()
                .to_string()
                .contains("split")
        );
    }

    #[test]
    fn image_assets_are_validated_and_retained_under_generated_paths() {
        let temp = tempfile::tempdir().unwrap();
        let slide = serde_json::from_value(json!({"image": "custom '[slide].png"})).unwrap();
        let path = temp.path().join("custom '[slide].png");
        let output = temp.path().join("run");
        fs::create_dir(&output).unwrap();
        assert!(prepare(&slide, temp.path(), &output, [1280, 800], 1).is_err());
        fs::write(&path, b"not an image").unwrap();
        assert!(prepare(&slide, temp.path(), &output, [1280, 800], 1).is_err());
        let text = serde_json::from_value(json!({"title": "Literal <text> & %{n}"})).unwrap();
        let png = render(&text, [1280, 800]).unwrap();
        fs::write(&path, &png).unwrap();
        let retained = prepare(&slide, temp.path(), &output, [1280, 800], 1).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(fs::read(output.join(retained)).unwrap(), png);
    }
}
