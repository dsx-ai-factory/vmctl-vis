// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Serialize the vector primitives used by the graph, retaining egui's clipping
//! and text positions. Unsupported primitives fail rather than silently vanish.
use anyhow::{Result, bail, ensure};
use eframe::egui::{
    Color32, Rect, Shape, Stroke, StrokeKind, Vec2,
    epaint::{ClippedShape, ColorMode},
};
use std::fmt::Write;

pub(super) fn render(size: Vec2, shapes: &[ClippedShape], background: Color32) -> Result<String> {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
        size.x, size.y, size.x, size.y
    );
    writeln!(
        out,
        "<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
        color(background)
    )
    .unwrap();
    let canvas = Rect::from_min_size(Default::default(), size);
    for (i, clipped) in shapes.iter().enumerate() {
        let clip = clipped.clip_rect.intersect(canvas);
        if !clip.is_positive() || matches!(clipped.shape, Shape::Noop) {
            continue;
        }
        writeln!(out, "<defs><clipPath id=\"c{i}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath></defs><g clip-path=\"url(#c{i})\">", clip.min.x, clip.min.y, clip.width(), clip.height()).unwrap();
        shape(&mut out, &clipped.shape)?;
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    Ok(out)
}

fn color(c: Color32) -> String {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    format!("#{r:02x}{g:02x}{b:02x}")
}
fn style(fill: Color32, stroke: Stroke) -> String {
    format!(
        "fill=\"{}\" fill-opacity=\"{}\" stroke=\"{}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"",
        color(fill),
        fill.a() as f32 / 255.0,
        color(stroke.color),
        stroke.color.a() as f32 / 255.0,
        stroke.width
    )
}
fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&apos;".into(),
            c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => "�".into(),
            c => c.to_string(),
        })
        .collect()
}
fn shape(out: &mut String, shape: &Shape) -> Result<()> {
    match shape {
        Shape::Noop => {}
        Shape::Vec(shapes) => {
            for s in shapes {
                self::shape(out, s)?;
            }
        }
        Shape::Circle(s) => {
            writeln!(
                out,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" {}/>",
                s.center.x,
                s.center.y,
                s.radius,
                style(s.fill, s.stroke)
            )
            .unwrap();
        }
        Shape::Ellipse(s) => {
            writeln!(
                out,
                "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" {}/>",
                s.center.x,
                s.center.y,
                s.radius.x,
                s.radius.y,
                style(s.fill, s.stroke)
            )
            .unwrap();
        }
        Shape::LineSegment { points, stroke } => {
            writeln!(
                out,
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" {}/>",
                points[0].x,
                points[0].y,
                points[1].x,
                points[1].y,
                style(Color32::TRANSPARENT, *stroke)
            )
            .unwrap();
        }
        Shape::Path(s) => {
            let ColorMode::Solid(c) = s.stroke.color else {
                bail!("SVG export does not support gradient paths");
            };
            let points = s
                .points
                .iter()
                .map(|p| format!("{},{}", p.x, p.y))
                .collect::<Vec<_>>()
                .join(" ");
            writeln!(
                out,
                "<{} points=\"{}\" {}/>",
                if s.closed { "polygon" } else { "polyline" },
                points,
                style(s.fill, Stroke::new(s.stroke.width, c))
            )
            .unwrap();
        }
        Shape::Rect(s) => {
            ensure!(
                s.brush.is_none() && s.blur_width == 0.0 && s.angle == 0.0,
                "unsupported textured, blurred, or rotated rectangle in SVG export"
            );
            let radius = s.corner_radius;
            ensure!(
                radius.nw == radius.ne && radius.nw == radius.sw && radius.nw == radius.se,
                "unsupported asymmetric corners in SVG export"
            );
            let offset = match s.stroke_kind {
                StrokeKind::Inside => -s.stroke.width / 2.0,
                StrokeKind::Middle => 0.0,
                StrokeKind::Outside => s.stroke.width / 2.0,
            };
            let r = s.rect.expand(offset);
            let radius = (f32::from(radius.nw) + offset).max(0.0);
            writeln!(
                out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" {}/>",
                r.min.x,
                r.min.y,
                r.width(),
                r.height(),
                radius,
                style(s.fill, s.stroke)
            )
            .unwrap();
        }
        Shape::Text(s) => {
            ensure!(
                s.angle == 0.0 && s.galley.job.sections.len() == 1,
                "unsupported rotated or multi-style text in SVG export"
            );
            let format = &s.galley.job.sections[0].format;
            let family = match format.font_id.family {
                eframe::egui::FontFamily::Monospace => "monospace",
                _ => "sans-serif",
            };
            let c = s
                .override_text_color
                .unwrap_or(if format.color == Color32::PLACEHOLDER {
                    s.fallback_color
                } else {
                    format.color
                });
            // Individual glyph positions retain the editor's kerning and alignment.
            writeln!(out, "<g fill=\"{}\" opacity=\"{}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\">", color(c), c.a() as f32 / 255.0 * s.opacity_factor, family, format.font_id.size, if family == "sans-serif" { 300 } else { 400 }).unwrap();
            for row in &s.galley.rows {
                for glyph in &row.glyphs {
                    if glyph.chr.is_whitespace() {
                        continue;
                    }
                    let p = s.pos + row.pos.to_vec2() + glyph.pos.to_vec2();
                    writeln!(
                        out,
                        "<text x=\"{}\" y=\"{}\">{}</text>",
                        p.x,
                        p.y,
                        escape(&glyph.chr.to_string())
                    )
                    .unwrap();
                }
            }
            out.push_str("</g>\n");
        }
        _ => bail!("unsupported drawing primitive in SVG export"),
    }
    Ok(())
}
