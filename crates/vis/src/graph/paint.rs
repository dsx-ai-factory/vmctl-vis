use crate::theme::{Palette, tint};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use vmctl_viz_core::NodeKind;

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
pub(super) fn draw_node(p: &egui::Painter, r: Rect, k: NodeKind, c: Color32, active: bool, z: f32) {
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
    let poly = |points: Vec<Pos2>| {
        p.add(egui::Shape::convex_polygon(points, fill, stroke));
    };
    match k {
        NodeKind::Network | NodeKind::ExternalNetwork => {
            let d = 20.0 * z;
            poly(vec![
                r.left_center(),
                r.left_top() + vec2(d, 0.0),
                r.right_top() - vec2(d, 0.0),
                r.right_center(),
                r.right_bottom() - vec2(d, 0.0),
                r.left_bottom() + vec2(d, 0.0),
            ]);
            if k == NodeKind::ExternalNetwork {
                p.line_segment(
                    [
                        r.left_center() + vec2(7.0 * z, 0.0),
                        r.left_top() + vec2(24.0 * z, 7.0 * z),
                    ],
                    stroke,
                );
                p.line_segment(
                    [
                        r.right_top() + vec2(-24.0 * z, 7.0 * z),
                        r.right_center() - vec2(7.0 * z, 0.0),
                    ],
                    stroke,
                );
            }
            for i in 0..4 {
                let q = r.center_top() + vec2((i as f32 - 1.5) * 13.0, 16.0) * z;
                p.rect_filled(Rect::from_center_size(q, vec2(7.0, 5.0) * z), 1.0, c);
            }
        }
        NodeKind::Device => {
            let inner = r.shrink2(vec2(9.0, 0.0) * z);
            p.rect(inner, 3.0, fill, stroke, StrokeKind::Inside);
            for i in 0..5 {
                let y = r.top() + 14.0 * z + i as f32 * (r.height() - 28.0 * z) / 4.0;
                for (x, dx) in [(r.left(), 9.0), (r.right(), -9.0)] {
                    p.line_segment([pos2(x, y), pos2(x + dx * z, y)], stroke);
                }
            }
            p.rect(
                Rect::from_center_size(r.center_top() + vec2(0.0, 17.0) * z, vec2(14.0, 12.0) * z),
                1.0,
                Color32::TRANSPARENT,
                stroke,
                StrokeKind::Inside,
            );
        }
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
        NodeKind::Interface => {
            let d = 15.0 * z;
            poly(vec![
                r.left_top(),
                r.right_top() - vec2(d, 0.0),
                r.right_center(),
                r.right_bottom() - vec2(d, 0.0),
                r.left_bottom(),
            ]);
            p.line_segment(
                [
                    r.center_top() + vec2(-17.0, 17.0) * z,
                    r.center_top() + vec2(17.0, 17.0) * z,
                ],
                stroke,
            );
            for x in [-10.0, 0.0, 10.0] {
                p.line_segment(
                    [
                        r.center_top() + vec2(x, 11.0) * z,
                        r.center_top() + vec2(x, 21.0) * z,
                    ],
                    stroke,
                );
            }
        }
        NodeKind::Image => {
            p.rect(
                r.translate(vec2(5.0, -5.0) * z),
                2.0,
                fill,
                stroke,
                StrokeKind::Inside,
            );
            p.rect(r, 2.0, fill, stroke, StrokeKind::Inside);
            p.line_segment(
                [
                    r.center_top() + vec2(-18.0, 17.0) * z,
                    r.center_top() + vec2(18.0, 17.0) * z,
                ],
                stroke,
            );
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
