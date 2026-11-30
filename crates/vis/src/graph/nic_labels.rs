// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Selected NIC identities stay on their routes, outside cards and other labels.
use super::*;

impl Graph {
    pub(super) fn draw_nic_labels(
        &self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        topology: &Topology,
        scene: &Scene,
        visibility: &[bool],
        view: View,
    ) {
        // Focused networks already render a named port for every NIC.
        if self.focused.is_some() || !self.highlighting() {
            return;
        }
        let clip = painter.clip_rect().shrink(4.0);
        let colors = Palette::of(ui);
        let mut occupied: Vec<_> = scene
            .cards
            .values()
            .map(|r| view.rect(*r).expand(4.0))
            .filter(|r| r.intersects(clip))
            .collect();
        for (edge, visible) in topology.edges.iter().zip(visibility) {
            if !visible || edge.kind != EdgeKind::Nic || !self.edge_active(scene, edge, topology) {
                continue;
            }
            let Some(path) = scene.nic_path(edge) else {
                continue;
            };
            if !view.path_intersects(path, clip, 0.0) {
                continue;
            }
            let network = self
                .indexed_node(topology, &edge.to)
                .map(|node| topology.short_name(&node.name))
                .unwrap_or(&edge.to);
            let text = format!("{network} · {}", edge.label);
            let font = 11.0;
            let galley = painter.layout_no_wrap(
                ellipsize(&text, clip.width().min(280.0) - 12.0, font),
                FontId::proportional(font),
                colors.text,
            );
            let points: Vec<_> = path.iter().map(|p| view.point(*p)).collect();
            let Some((rect, anchor)) =
                position(&points, galley.size() + vec2(10.0, 6.0), clip, &occupied)
            else {
                continue;
            };
            let accent = scene.network_color(colors, &edge.to);
            painter.line_segment(
                [anchor, anchor.clamp(rect.min, rect.max)],
                Stroke::new(1.0, accent),
            );
            painter.rect(
                rect,
                3.0,
                colors.canvas,
                Stroke::new(1.0, accent),
                StrokeKind::Inside,
            );
            painter.galley(rect.min + vec2(5.0, 3.0), galley, colors.text);
            ui.interact(rect, ui.id().with((&edge.id, "label")), Sense::hover())
                .on_hover_ui(|ui| edge_tooltip(ui, edge, topology));
            occupied.push(rect.expand(4.0));
        }
    }
}

fn position(points: &[Pos2], size: Vec2, clip: Rect, occupied: &[Rect]) -> Option<(Rect, Pos2)> {
    if size.x > clip.width() || size.y > clip.height() {
        return None;
    }
    let mut segments: Vec<_> = points.windows(2).collect();
    segments.sort_by(|a, b| b[0].distance_sq(b[1]).total_cmp(&a[0].distance_sq(a[1])));
    for pair in segments {
        if !Rect::from_two_pos(pair[0], pair[1])
            .expand(1.0)
            .intersects(clip)
        {
            continue;
        }
        let horizontal = (pair[1].x - pair[0].x).abs() >= (pair[1].y - pair[0].y).abs();
        let normal = if horizontal {
            vec2(0.0, -1.0)
        } else {
            vec2(1.0, 0.0)
        };
        let half = if horizontal { size.y } else { size.x } * 0.5;
        for gap in [4.0, size.y + 8.0, size.y * 2.0 + 12.0] {
            for fraction in [0.5, 0.25, 0.75, 0.0, 1.0] {
                let anchor = pair[0].lerp(pair[1], fraction).clamp(clip.min, clip.max);
                for side in [1.0, -1.0] {
                    let center = (anchor + normal * (half + gap) * side)
                        .clamp(clip.min + size * 0.5, clip.max - size * 0.5);
                    let rect = Rect::from_center_size(center, size);
                    if occupied.iter().all(|other| !rect.intersects(*other)) {
                        return Some((rect, anchor));
                    }
                }
            }
        }
    }
    None
}
