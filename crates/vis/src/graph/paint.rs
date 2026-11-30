// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use crate::theme::{Palette, tint};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use vmctl_vis_core::NodeKind;

/// Small rounded elbows retain the orthogonal cable lanes without sharp joins.
pub(super) fn rounded_cable(points: &[Pos2], radius: f32) -> Vec<Pos2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut rounded = vec![points[0]];
    for triple in points.windows(3) {
        let [a, b, c] = [triple[0], triple[1], triple[2]];
        let incoming = b - a;
        let outgoing = c - b;
        let r = radius
            .min(incoming.length() / 2.0)
            .min(outgoing.length() / 2.0);
        if r < 0.1 || incoming.normalized().dot(outgoing.normalized()).abs() > 0.99 {
            rounded.push(b);
            continue;
        }
        let before = b - incoming.normalized() * r;
        let after = b + outgoing.normalized() * r;
        rounded.push(before);
        for i in 1..=5 {
            let t = i as f32 / 5.0;
            rounded.push(before.lerp(b, t).lerp(b.lerp(after, t), t));
        }
    }
    rounded.push(*points.last().unwrap());
    rounded
}

/// Clip after rounding so bends and joins inside the viewport stay identical.
/// New endpoints lie beyond the stroke/antialias fringe, outside the scissor.
pub(super) fn clipped_cable(points: &[Pos2], clip: Rect) -> Vec<Vec<Pos2>> {
    let mut paths: Vec<Vec<Pos2>> = Vec::new();
    let mut current = Vec::new();
    for segment in points.windows(2) {
        let a = segment[0];
        let b = segment[1];
        let delta = b - a;
        let mut start = 0.0_f32;
        let mut end = 1.0_f32;
        let mut visible = true;
        for (direction, distance) in [
            (-delta.x, a.x - clip.left()),
            (delta.x, clip.right() - a.x),
            (-delta.y, a.y - clip.top()),
            (delta.y, clip.bottom() - a.y),
        ] {
            if direction == 0.0 {
                if distance < 0.0 {
                    visible = false;
                    break;
                }
            } else {
                let fraction = distance / direction;
                if direction < 0.0 {
                    start = start.max(fraction);
                } else {
                    end = end.min(fraction);
                }
                if start > end {
                    visible = false;
                    break;
                }
            }
        }
        if !visible {
            if current.len() > 1 {
                paths.push(std::mem::take(&mut current));
            }
            continue;
        }
        let first = if start == 0.0 { a } else { a + delta * start };
        let last = if end == 1.0 { b } else { a + delta * end };
        if current.last().is_some_and(|point| *point != first) && current.len() > 1 {
            paths.push(std::mem::take(&mut current));
        }
        if current.is_empty() {
            current.push(first);
        }
        current.push(last);
    }
    if current.len() > 1 {
        paths.push(current);
    }
    paths
}

pub(super) fn draw_cable(
    p: &egui::Painter,
    points: Vec<Pos2>,
    stroke: Stroke,
    underlay: Option<Stroke>,
) {
    let margin = underlay
        .map_or(stroke.width, |underlay| underlay.width)
        .max(stroke.width)
        + 2.0 / p.pixels_per_point();
    let clip = p.clip_rect().expand(margin);
    let paths = if points.iter().all(|point| clip.contains(*point)) {
        vec![points]
    } else {
        clipped_cable(&points, clip)
    };
    if let Some(underlay) = underlay {
        for path in &paths {
            p.add(egui::Shape::line(path.clone(), underlay));
        }
    }
    for path in paths {
        p.add(egui::Shape::line(path, stroke));
    }
}

pub(super) fn short_kind(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Machine => "VM",
        NodeKind::Network => "Network",
        NodeKind::ExternalNetwork => "External network",
        NodeKind::Device => "Device",
        NodeKind::Volume => "Volume",
        NodeKind::Interface => "Host interface",
        NodeKind::Egress => "Egress",
        NodeKind::Image => "Image",
        NodeKind::Missing => "Missing reference",
    }
}
/// A docked device: a slot flush against its host, keyed into it by a tab.
pub(super) fn draw_docked_device(
    p: &egui::Painter,
    r: Rect,
    c: Color32,
    active: bool,
    alternate: bool,
    z: f32,
) {
    use egui::Shape;

    let colors = Palette::for_theme(p.ctx().theme());
    let base = if alternate {
        colors.raised
    } else {
        colors.canvas
    };
    let fill = if active { tint(base, c, 0.12) } else { base };
    let stroke = Stroke::new(if active { 2.0 } else { 1.0 }, c);
    // Keep the outline inside the slot, like the inside strokes of other cards.
    let body = r.shrink(stroke.width / 2.0);
    let radius = (3.0 * z).min(body.height() / 4.0);
    let y = body.center().y;
    let neck = (5.0 * z).min(body.height() * 0.18);
    let head = (8.0 * z).min(body.height() * 0.3);
    let tip = body.left() - 9.0 * z;
    let arc = |center: Pos2, quarter: f32| {
        (0..=2).map(move |i| {
            let angle = (quarter - 1.0 + i as f32 / 2.0) * std::f32::consts::FRAC_PI_2;
            center + radius * vec2(angle.cos(), angle.sin())
        })
    };
    // Clockwise from the top edge; the tab interrupts the left edge.
    let outline = arc(body.right_top() + vec2(-radius, radius), 0.0)
        .chain(arc(body.right_bottom() - vec2(radius, radius), 1.0))
        .chain(arc(body.left_bottom() + vec2(radius, -radius), 2.0))
        .chain([
            pos2(body.left(), y + neck),
            pos2(tip, y + head),
            pos2(tip, y - head),
            pos2(body.left(), y - neck),
        ])
        .chain(arc(body.left_top() + vec2(radius, radius), 3.0))
        .collect();
    p.extend([
        Shape::rect_filled(r, radius, fill),
        // Overlap the body so no seam shows where the tab meets it.
        Shape::convex_polygon(
            vec![
                pos2(body.left() + 1.0, y - neck),
                pos2(tip, y - head),
                pos2(tip, y + head),
                pos2(body.left() + 1.0, y + neck),
            ],
            fill,
            Stroke::NONE,
        ),
        Shape::closed_line(outline, stroke),
    ]);
}

/// A shared device: a bar across the machines that bind it. `feet` are the
/// spans where it reaches down to a machine, each with the machine's top,
/// and it is keyed into the machine by a tab there. A bar standing on its
/// machines has its lower edge raised between them, clear of whatever it
/// passes over; a bar lying on another keeps a straight lower edge.
pub(super) fn draw_bar(
    p: &egui::Painter,
    r: Rect,
    feet: &[(f32, f32, f32)],
    level: usize,
    c: Color32,
    active: bool,
    z: f32,
) {
    use egui::Shape;

    let colors = Palette::for_theme(p.ctx().theme());
    let base = if level % 2 == 1 {
        colors.raised
    } else {
        colors.canvas
    };
    let fill = if active { tint(base, c, 0.12) } else { base };
    let stroke = Stroke::new(if active { 2.0 } else { 1.0 }, c);
    // Keep the outline inside the bar, like the inside strokes of other cards.
    let inset = stroke.width / 2.0;
    let body = r.shrink(inset);
    let raised = if level == 0 {
        body.bottom() - (8.0 * z).min(body.height() * 0.3)
    } else {
        body.bottom()
    };
    let neck = (5.0 * z).min(body.height() * 0.18);
    let head = (8.0 * z).min(body.height() * 0.3);
    let reach = (9.0 * z).min(body.height() * 0.35);
    let mut shapes = vec![Shape::rect_filled(
        Rect::from_min_max(r.min, pos2(r.right(), raised + inset)),
        0.0,
        fill,
    )];
    // Clockwise from the top left; the lower edge runs right to left.
    let mut outline = vec![
        body.left_top(),
        body.right_top(),
        pos2(body.right(), raised),
    ];
    for &(left, right, bottom) in feet.iter().rev() {
        let (left, right) = (left.max(body.left()), right.min(body.right()));
        let bottom = bottom - inset;
        let tab = left + (28.0 * z).min((right - left) / 2.0);
        outline.extend([
            pos2(right, raised),
            pos2(right, bottom),
            pos2(tab + neck, bottom),
            pos2(tab + head, bottom + reach),
            pos2(tab - head, bottom + reach),
            pos2(tab - neck, bottom),
            pos2(left, bottom),
            pos2(left, raised),
        ]);
        shapes.extend([
            // Overlap the rail so no seam shows where the foot meets it.
            Shape::rect_filled(
                Rect::from_min_max(pos2(left, raised - 1.0), pos2(right, bottom + inset)),
                0.0,
                fill,
            ),
            Shape::convex_polygon(
                vec![
                    pos2(tab - neck, bottom - 1.0),
                    pos2(tab + neck, bottom - 1.0),
                    pos2(tab + head, bottom + reach),
                    pos2(tab - head, bottom + reach),
                ],
                fill,
                Stroke::NONE,
            ),
        ]);
    }
    outline.push(pos2(body.left(), raised));
    outline.dedup();
    shapes.push(Shape::closed_line(outline, stroke));
    p.extend(shapes);
}

pub(super) fn draw_node(p: &egui::Painter, r: Rect, k: NodeKind, c: Color32, active: bool, z: f32) {
    use egui::{Shape, epaint::RectShape};
    use std::iter::once;

    let colors = Palette::for_theme(p.ctx().theme());
    let fill = if active {
        tint(colors.panel, c, 0.08)
    } else {
        colors.panel
    };
    let stroke = Stroke::new(
        if active { 2.3 } else { 1.2 },
        c.gamma_multiply(if active { 1.0 } else { 0.85 }),
    );
    let rect = |bounds, radius, fill| {
        Shape::from(RectShape::new(
            bounds,
            radius,
            fill,
            stroke,
            StrokeKind::Inside,
        ))
    };
    let poly = |points| Shape::convex_polygon(points, fill, stroke);
    // Keep the original primitive order while acquiring egui's graphics state
    // once per card. Arrays and iterators avoid an extra allocation per card.
    match k {
        NodeKind::Network | NodeKind::ExternalNetwork => {
            let d = 20.0 * z;
            let body = poly(vec![
                r.left_center(),
                r.left_top() + vec2(d, 0.0),
                r.right_top() - vec2(d, 0.0),
                r.right_center(),
                r.right_bottom() - vec2(d, 0.0),
                r.left_bottom() + vec2(d, 0.0),
            ]);
            let external = (k == NodeKind::ExternalNetwork).then(|| {
                [
                    Shape::line_segment(
                        [
                            r.left_center() + vec2(7.0 * z, 0.0),
                            r.left_top() + vec2(24.0 * z, 7.0 * z),
                        ],
                        stroke,
                    ),
                    Shape::line_segment(
                        [
                            r.right_top() + vec2(-24.0 * z, 7.0 * z),
                            r.right_center() - vec2(7.0 * z, 0.0),
                        ],
                        stroke,
                    ),
                ]
            });
            let ports = (0..4).map(|i| {
                let q = r.center_top() + vec2((i as f32 - 1.5) * 13.0, 16.0) * z;
                Shape::rect_filled(Rect::from_center_size(q, vec2(7.0, 5.0) * z), 1.0, c)
            });
            p.extend(
                once(body)
                    .chain(external.into_iter().flatten())
                    .chain(ports),
            );
        }
        NodeKind::Device => {
            let inner = r.shrink2(vec2(9.0, 0.0) * z);
            let pins = (0..5).flat_map(|i| {
                let y = r.top() + 14.0 * z + i as f32 * (r.height() - 28.0 * z) / 4.0;
                [(r.left(), 9.0), (r.right(), -9.0)]
                    .map(|(x, dx)| Shape::line_segment([pos2(x, y), pos2(x + dx * z, y)], stroke))
            });
            p.extend(once(rect(inner, 3.0, fill)).chain(pins).chain(once(rect(
                Rect::from_center_size(r.center_top() + vec2(0.0, 17.0) * z, vec2(14.0, 12.0) * z),
                1.0,
                Color32::TRANSPARENT,
            ))));
        }
        NodeKind::Volume => {
            let body = Rect::from_min_max(
                r.left_top() + vec2(0.0, 12.0) * z,
                r.right_bottom() - vec2(0.0, 12.0) * z,
            );
            p.extend([
                Shape::ellipse_filled(
                    r.center_bottom() - vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    fill,
                ),
                Shape::ellipse_stroke(
                    r.center_bottom() - vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    stroke,
                ),
                // Cover the rear half of the base with the opaque body.
                Shape::rect_filled(body, 0.0, fill),
                Shape::line_segment([body.left_top(), body.left_bottom()], stroke),
                Shape::line_segment([body.right_top(), body.right_bottom()], stroke),
                Shape::ellipse_filled(
                    r.center_top() + vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    tint(fill, c, 0.08),
                ),
                Shape::ellipse_stroke(
                    r.center_top() + vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    stroke,
                ),
            ]);
        }
        NodeKind::Egress => {
            let body = r.shrink2(vec2(4.0, 8.0) * z);
            let a = r.center_top() + vec2(0.0, 15.0) * z;
            // Match Painter::arrow's geometry and ordering exactly.
            let origin = a + vec2(-15.0, 0.0) * z;
            let direction = vec2(30.0, 0.0) * z;
            let rotation = egui::emath::Rot2::from_angle(std::f32::consts::TAU / 10.0);
            let tip_length = direction.length() / 4.0;
            let tip = origin + direction;
            let direction = direction.normalized();
            p.extend([
                RectShape::new(
                    body,
                    egui::CornerRadius::same((28.0 * z).min(255.0) as u8),
                    fill,
                    stroke,
                    StrokeKind::Inside,
                )
                .into(),
                Shape::line_segment([origin, tip], stroke),
                Shape::line_segment([tip, tip - tip_length * (rotation * direction)], stroke),
                Shape::line_segment(
                    [tip, tip - tip_length * (rotation.inverse() * direction)],
                    stroke,
                ),
            ]);
        }
        NodeKind::Interface => {
            let d = 15.0 * z;
            let body = poly(vec![
                r.left_top(),
                r.right_top() - vec2(d, 0.0),
                r.right_center(),
                r.right_bottom() - vec2(d, 0.0),
                r.left_bottom(),
            ]);
            let bar = Shape::line_segment(
                [
                    r.center_top() + vec2(-17.0, 17.0) * z,
                    r.center_top() + vec2(17.0, 17.0) * z,
                ],
                stroke,
            );
            let pins = [-10.0, 0.0, 10.0].map(|x| {
                Shape::line_segment(
                    [
                        r.center_top() + vec2(x, 11.0) * z,
                        r.center_top() + vec2(x, 21.0) * z,
                    ],
                    stroke,
                )
            });
            p.extend([body, bar].into_iter().chain(pins));
        }
        NodeKind::Image => {
            p.extend([
                rect(r.translate(vec2(5.0, -5.0) * z), 2.0, fill),
                rect(r, 2.0, fill),
                Shape::line_segment(
                    [
                        r.center_top() + vec2(-18.0, 17.0) * z,
                        r.center_top() + vec2(18.0, 17.0) * z,
                    ],
                    stroke,
                ),
            ]);
        }
        _ => {
            let top = r.center_top() + vec2(0.0, 17.0) * z;
            if k == NodeKind::Missing {
                let text = p.fonts_mut(|fonts| {
                    Shape::text(
                        fonts,
                        top,
                        Align2::CENTER_CENTER,
                        "!",
                        FontId::monospace(17.0 * z),
                        c,
                    )
                });
                p.extend([rect(r, 5.0, fill), text]);
            } else {
                p.extend([
                    rect(r, 5.0, fill),
                    rect(
                        Rect::from_center_size(top, vec2(45.0, 12.0) * z),
                        2.0,
                        Color32::TRANSPARENT,
                    ),
                    Shape::circle_filled(top + vec2(15.0, 0.0) * z, 2.0 * z, c),
                    Shape::line_segment(
                        [top - vec2(16.0, 0.0) * z, top + vec2(5.0, 0.0) * z],
                        stroke,
                    ),
                ]);
            }
        }
    }
}

#[cfg(test)]
mod clipping_tests {
    use super::*;
    use resvg::tiny_skia;

    #[test]
    fn clipped_paths_preserve_visible_strokes_without_joining_reentries() {
        let clip = Rect::from_min_max(pos2(20.0, 20.0), pos2(236.0, 236.0));
        let cases = [
            vec![
                pos2(-900.0, 80.0),
                pos2(120.0, 80.0),
                pos2(120.0, 900.0),
                pos2(170.0, 900.0),
                pos2(170.0, 160.0),
                pos2(900.0, 160.0),
            ],
            vec![
                pos2(100.0, -900.0),
                pos2(100.0, 120.0),
                pos2(-900.0, 120.0),
                pos2(-900.0, 190.0),
                pos2(210.0, 190.0),
                pos2(210.0, -900.0),
            ],
            vec![
                pos2(-900.0, -900.0),
                pos2(100.0, 100.0),
                pos2(900.0, -900.0),
            ],
        ];
        for points in cases {
            for width in [1.4, 2.2, 5.0] {
                let points = rounded_cable(&points, 6.0);
                let paths = clipped_cable(&points, clip.expand(width + 2.0));
                assert!(!paths.is_empty());
                let render = |paths: &[Vec<Pos2>]| {
                    let mut pixmap = tiny_skia::Pixmap::new(256, 256).unwrap();
                    for points in paths {
                        let mut path = tiny_skia::PathBuilder::new();
                        path.move_to(points[0].x, points[0].y);
                        for point in &points[1..] {
                            path.line_to(point.x, point.y);
                        }
                        let mut paint = tiny_skia::Paint::default();
                        paint.set_color_rgba8(240, 100, 80, 255);
                        pixmap.stroke_path(
                            &path.finish().unwrap(),
                            &paint,
                            &tiny_skia::Stroke {
                                width,
                                ..Default::default()
                            },
                            tiny_skia::Transform::identity(),
                            None,
                        );
                    }
                    pixmap
                };
                let original = render(&[points]);
                let clipped = render(&paths);
                let mut error = 0_u64;
                for y in 20..236 {
                    for x in 20..236 {
                        let a = original.pixel(x, y).unwrap();
                        let b = clipped.pixel(x, y).unwrap();
                        error += u64::from(a.red().abs_diff(b.red()))
                            + u64::from(a.green().abs_diff(b.green()))
                            + u64::from(a.blue().abs_diff(b.blue()));
                    }
                }
                assert!(error < 256, "clipping changed visible pixels: {error}");
            }
        }
    }
}

#[cfg(test)]
mod batching_tests {
    use super::*;

    #[test]
    fn node_batches_preserve_layering_arrow_text_and_opacity() {
        let ctx = egui::Context::default();
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.set_theme(theme);
            for kind in [
                NodeKind::Machine,
                NodeKind::Volume,
                NodeKind::Egress,
                NodeKind::Missing,
            ] {
                for zoom in [0.006, 0.21, 1.0, 5.5] {
                    for active in [false, true] {
                        for opacity in [0.35, 1.0] {
                            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                                let bounds = Rect::from_min_size(pos2(80.25, 90.75), vec2(160.0, 80.0) * zoom);
                                let color = Palette::of(ui).node(kind);
                                let mut actual = ui.painter().clone().with_layer_id(egui::LayerId::new(
                                    egui::Order::Middle, egui::Id::new("batch"),
                                ));
                                actual.multiply_opacity(opacity);
                                let expected = actual.clone().with_layer_id(egui::LayerId::new(
                                    egui::Order::Middle, egui::Id::new("individual"),
                                ));
                                draw_node(&actual, bounds, kind, color, active, zoom);
                                individual_node(&expected, bounds, kind, color, active, zoom);
                                let mut actual_shapes = Vec::new();
                                let mut expected_shapes = Vec::new();
                                actual.for_each_shape(|shape| actual_shapes.push(shape.clone()));
                                expected.for_each_shape(|shape| expected_shapes.push(shape.clone()));
                                assert_eq!(actual_shapes, expected_shapes, "{theme:?} {kind:?} zoom={zoom} active={active} opacity={opacity}");
                            });
                            output.textures_delta.clear();
                        }
                    }
                }
            }
        }
    }

    // The original individual Painter calls retain the layer-sensitive volume
    // construction and egui's own arrow/text helpers as an independent oracle.
    fn individual_node(p: &egui::Painter, r: Rect, k: NodeKind, c: Color32, active: bool, z: f32) {
        let colors = Palette::for_theme(p.ctx().theme());
        let fill = if active {
            tint(colors.panel, c, 0.08)
        } else {
            colors.panel
        };
        let stroke = Stroke::new(
            if active { 2.3 } else { 1.2 },
            c.gamma_multiply(if active { 1.0 } else { 0.85 }),
        );
        match k {
            NodeKind::Volume => {
                let body = Rect::from_min_max(
                    r.left_top() + vec2(0.0, 12.0) * z,
                    r.right_bottom() - vec2(0.0, 12.0) * z,
                );
                p.add(egui::Shape::ellipse_filled(
                    r.center_bottom() - vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    fill,
                ));
                p.add(egui::Shape::ellipse_stroke(
                    r.center_bottom() - vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    stroke,
                ));
                // Cover the rear half of the base with the opaque body.
                p.rect_filled(body, 0.0, fill);
                p.line_segment([body.left_top(), body.left_bottom()], stroke);
                p.line_segment([body.right_top(), body.right_bottom()], stroke);
                p.add(egui::Shape::ellipse_filled(
                    r.center_top() + vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    tint(fill, c, 0.08),
                ));
                p.add(egui::Shape::ellipse_stroke(
                    r.center_top() + vec2(0.0, 12.0) * z,
                    vec2(r.width() / 2.0, 12.0 * z),
                    stroke,
                ));
            }
            NodeKind::Egress => {
                let body = r.shrink2(vec2(4.0, 8.0) * z);
                p.rect(
                    body,
                    egui::CornerRadius::same((28.0 * z).min(255.0) as u8),
                    fill,
                    stroke,
                    StrokeKind::Inside,
                );
                let a = r.center_top() + vec2(0.0, 15.0) * z;
                p.arrow(a + vec2(-15.0, 0.0) * z, vec2(30.0, 0.0) * z, stroke);
            }
            _ => {
                p.rect(r, 5.0, fill, stroke, StrokeKind::Inside);
                let top = r.center_top() + vec2(0.0, 17.0) * z;
                if k == NodeKind::Missing {
                    p.text(
                        top,
                        Align2::CENTER_CENTER,
                        "!",
                        FontId::monospace(17.0 * z),
                        c,
                    );
                } else {
                    p.rect(
                        Rect::from_center_size(top, vec2(45.0, 12.0) * z),
                        2.0,
                        Color32::TRANSPARENT,
                        stroke,
                        StrokeKind::Inside,
                    );
                    p.circle_filled(top + vec2(15.0, 0.0) * z, 2.0 * z, c);
                    p.line_segment(
                        [top - vec2(16.0, 0.0) * z, top + vec2(5.0, 0.0) * z],
                        stroke,
                    );
                }
            }
        }
    }
}
