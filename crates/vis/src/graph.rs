use super::{MUTED, TEAL};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use std::collections::BTreeMap;
use vmctl_viz_core::{NodeKind, Topology};

pub struct Graph {
    positions: BTreeMap<String, Pos2>,
    pub selected: Option<String>,
    pub fit: bool,
    zoom: f32,
    pan: Vec2,
}
impl Default for Graph {
    fn default() -> Self {
        Self {
            positions: BTreeMap::new(),
            selected: None,
            fit: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}
impl Graph {
    pub fn remap(&mut self, old: &str, new: &str) {
        if old != new
            && let Some(position) = self.positions.remove(old)
        {
            self.positions.insert(new.into(), position);
        }
        self.selected = Some(new.into());
    }
    pub fn reset(&mut self) {
        self.positions.clear();
        self.fit = true;
    }
    fn sync(&mut self, t: &Topology) {
        self.positions.retain(|k, _| t.node(k).is_some());
        let mut columns: BTreeMap<i32, Vec<_>> = BTreeMap::new();
        for n in &t.nodes {
            let x = match n.kind {
                NodeKind::Machine => 0,
                NodeKind::Network | NodeKind::ExternalNetwork => -310,
                NodeKind::Interface | NodeKind::Image => -610,
                NodeKind::Device | NodeKind::Volume => 310,
                NodeKind::Egress | NodeKind::Missing => 610,
            };
            columns.entry(x).or_default().push(n);
        }
        for (x, nodes) in columns {
            for (i, n) in nodes.iter().enumerate() {
                if !self.positions.contains_key(&n.id) {
                    let mut position = pos2(
                        x as f32,
                        (i as f32 - (nodes.len() - 1) as f32 / 2.0) * 155.0,
                    );
                    while self.positions.values().any(|p| {
                        (p.x - position.x).abs() < 220.0 && (p.y - position.y).abs() < 135.0
                    }) {
                        position.y += 155.0;
                    }
                    self.positions.insert(n.id.clone(), position);
                }
            }
        }
        self.positions.retain(|k, _| t.node(k).is_some());
        if self
            .selected
            .as_ref()
            .is_some_and(|id| t.node(id).is_none())
        {
            self.selected = None;
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, t: &Topology, filter: &str) {
        self.sync(t);
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = response.rect;
        if !rect.is_positive() {
            return;
        }
        if self.fit {
            let mut bounds = Rect::NOTHING;
            for p in self.positions.values() {
                bounds.extend_with(*p);
            }
            if bounds.is_finite() {
                let size = bounds.size() + vec2(230.0, 160.0);
                self.zoom = ((rect.width() - 40.0) / size.x)
                    .min((rect.height() - 40.0) / size.y)
                    .clamp(0.15, 1.4);
                self.pan = -bounds.center().to_vec2() * self.zoom;
            }
            self.fit = false;
        }
        if response.dragged() {
            self.pan += ui.input(|i| i.pointer.delta());
        }
        if response.clicked() {
            self.selected = None;
        }
        if response.hovered() {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                let old = self.zoom;
                self.zoom = (self.zoom * (delta * 0.002).exp()).clamp(0.12, 3.0);
                let pointer = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                let offset = pointer - rect.center();
                self.pan = offset - (offset - self.pan) * (self.zoom / old);
            }
        }
        let zoom = self.zoom;
        let center = rect.center() + self.pan;
        let screen = |p: Pos2| center + p.to_vec2() * zoom;
        let grid = 30.0 * zoom.max(0.65);
        let mut x = rect.left() + (center.x - rect.left()).rem_euclid(grid);
        while x < rect.right() {
            let mut y = rect.top() + (center.y - rect.top()).rem_euclid(grid);
            while y < rect.bottom() {
                painter.circle_filled(pos2(x, y), 0.7, Color32::from_rgb(32, 43, 57));
                y += grid;
            }
            x += grid;
        }
        let mut parallel: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for e in &t.edges {
            let a = screen(self.positions[&e.from]);
            let b = screen(self.positions[&e.to]);
            let dir = (b - a).normalized();
            let normal = vec2(-dir.y, dir.x);
            let start = boundary(a, b, zoom);
            let end = boundary(b, a, zoom);
            let count = parallel.entry((&e.from, &e.to)).or_default();
            let offset = normal
                * (*count as f32 * 22.0 + if e.kind.is_relationship() { 50.0 } else { 0.0 })
                * zoom;
            *count += 1;
            let control = start.lerp(end, 0.5) + offset;
            let active = self
                .selected
                .as_ref()
                .is_some_and(|s| s == &e.from || s == &e.to);
            let accent = if e.kind.is_relationship() {
                Color32::from_rgb(173, 141, 213)
            } else {
                TEAL
            };
            let color = if active {
                accent.gamma_multiply(0.8)
            } else {
                Color32::from_rgb(53, 72, 91)
            };
            let points = if e.from == e.to {
                [
                    start,
                    start + vec2(100.0, -120.0) * zoom,
                    end + vec2(-100.0, -120.0) * zoom,
                    end,
                ]
            } else if e.kind.is_relationship() && (a.x - b.x).abs() < 150.0 * zoom {
                // Route VM-to-VM relationships around the column, so an
                // unrelated intervening VM never appears attached to the edge.
                let start = a + vec2(105.0, 0.0) * zoom;
                let end = b + vec2(105.0, 0.0) * zoom;
                let bend = vec2(135.0 + *count as f32 * 15.0, 0.0) * zoom;
                [start, start + bend, end + bend, end]
            } else {
                [start, control, control, end]
            };
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                points,
                false,
                Color32::TRANSPARENT,
                Stroke::new(if active { 1.7 } else { 1.0 }, color),
            ));
            if e.kind.is_relationship() {
                let end = points[3];
                let d = (end - points[2]).normalized();
                let n = vec2(-d.y, d.x);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        end,
                        end - d * 9.0 * zoom + n * 4.0 * zoom,
                        end - d * 9.0 * zoom - n * 4.0 * zoom,
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            let label = pos2(
                (points[0].x + 3.0 * points[1].x + 3.0 * points[2].x + points[3].x) / 8.0,
                (points[0].y + 3.0 * points[1].y + 3.0 * points[2].y + points[3].y) / 8.0,
            );
            if active || zoom > 0.8 {
                let r = Rect::from_center_size(
                    label,
                    vec2((e.label.len() as f32 * 6.0 + 10.0) * zoom, 20.0 * zoom),
                );
                painter.rect_filled(r, 3.0, Color32::from_rgb(11, 17, 26));
                painter.text(
                    label,
                    Align2::CENTER_CENTER,
                    &e.label,
                    FontId::monospace(10.0 * zoom),
                    if active { accent } else { MUTED },
                );
                let hover = ui.interact(r, ui.id().with(&e.id), Sense::hover());
                hover.on_hover_ui(|ui| {
                    ui.strong(e.kind.label());
                    ui.label(format!("{} > {}", e.from, e.to));
                    for f in &e.fields {
                        ui.label(format!("{}: {}", f.label, f.value));
                    }
                });
            }
        }
        let filter = filter.to_lowercase();
        for n in &t.nodes {
            let p = screen(self.positions[&n.id]);
            let r = Rect::from_center_size(p, vec2(210.0, 104.0) * zoom);
            let hit = ui.interact(r, ui.id().with(&n.id), Sense::click_and_drag());
            if hit.clicked() || hit.drag_started() {
                self.selected = Some(n.id.clone());
            }
            if hit.dragged() {
                *self.positions.get_mut(&n.id).unwrap() += ui.input(|i| i.pointer.delta()) / zoom;
            }
            let active = self.selected.as_ref() == Some(&n.id);
            let dim = !filter.is_empty()
                && !n.name.to_lowercase().contains(&filter)
                && !n.kind.label().to_lowercase().contains(&filter);
            let accent = color(n.kind).gamma_multiply(if dim { 0.3 } else { 1.0 });
            draw_node(&painter, r, n.kind, accent, active, zoom);
            let font = (14.0 * zoom).max(11.0);
            let max_chars = ((r.width() - 12.0) / (font * 0.55)).max(6.0) as usize;
            let name = if n.name.chars().count() > max_chars {
                format!(
                    "{}...",
                    n.name.chars().take(max_chars - 3).collect::<String>()
                )
            } else {
                n.name.clone()
            };
            painter.text(
                p + vec2(0.0, 4.0) * zoom,
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(font),
                if dim {
                    MUTED.gamma_multiply(0.4)
                } else {
                    Color32::from_rgb(230, 238, 245)
                },
            );
            painter.text(
                p + vec2(0.0, 27.0) * zoom,
                Align2::CENTER_CENTER,
                short_kind(n.kind),
                FontId::monospace((9.0 * zoom).max(7.5)),
                accent,
            );
            hit.on_hover_ui(|ui| {
                ui.strong(&n.name);
                ui.label(n.kind.label());
                for f in &n.fields {
                    ui.label(format!("{}: {}", f.label, f.value));
                }
                if n.resources.is_empty() {
                    ui.label("Derived reference; edit attachments in the owning VM.");
                }
            });
        }
        if t.nodes.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Create a resource to start your stack",
                FontId::proportional(20.0),
                MUTED,
            );
        }
    }
}
fn boundary(a: Pos2, b: Pos2, z: f32) -> Pos2 {
    let d = b - a;
    if d.length_sq() < 1.0 {
        return a + vec2(0.0, -52.0) * z;
    }
    let scale = (105.0 * z / d.x.abs()).min(52.0 * z / d.y.abs());
    a + d * scale.min(0.4)
}
pub fn color(kind: NodeKind) -> Color32 {
    match kind {
        NodeKind::Machine => Color32::from_rgb(139, 168, 255),
        NodeKind::Network => TEAL,
        NodeKind::ExternalNetwork => Color32::from_rgb(111, 190, 200),
        NodeKind::Device => Color32::from_rgb(215, 153, 249),
        NodeKind::Volume => super::AMBER,
        NodeKind::Interface => Color32::from_rgb(176, 193, 206),
        NodeKind::Egress => Color32::from_rgb(109, 195, 248),
        NodeKind::Image => Color32::from_rgb(242, 155, 127),
        NodeKind::Missing => Color32::from_rgb(255, 114, 131),
    }
}
fn short_kind(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Machine => "VIRTUAL MACHINE",
        NodeKind::Network => "L2 NETWORK",
        NodeKind::ExternalNetwork => "EXTERNAL L2",
        NodeKind::Device => "NATIVE DEVICE",
        NodeKind::Volume => "VOLUME",
        NodeKind::Interface => "HOST INTERFACE",
        NodeKind::Egress => "VM EGRESS",
        NodeKind::Image => "IMAGE BUILD",
        NodeKind::Missing => "MISSING REFERENCE",
    }
}
fn draw_node(p: &egui::Painter, r: Rect, k: NodeKind, c: Color32, active: bool, z: f32) {
    let fill = if active {
        c.gamma_multiply(0.13)
    } else {
        Color32::from_rgb(20, 29, 42)
    };
    let stroke = Stroke::new(
        if active { 2.3 } else { 1.2 },
        c.gamma_multiply(if active { 1.0 } else { 0.65 }),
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
                let y = r.top() + (14.0 + i as f32 * 18.0) * z;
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
            p.rect_filled(body, 0.0, fill);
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
            p.line_segment([body.left_top(), body.left_bottom()], stroke);
            p.line_segment([body.right_top(), body.right_bottom()], stroke);
            p.add(egui::Shape::ellipse_filled(
                r.center_top() + vec2(0.0, 12.0) * z,
                vec2(r.width() / 2.0, 12.0 * z),
                Color32::from_rgb(38, 40, 43),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn additions_do_not_overlap_or_move_existing_nodes() {
        let mut doc = vmctl_viz_core::demo().unwrap();
        let mut g = Graph::default();
        g.sync(&vmctl_viz_core::manifest::topology(&doc));
        let before = g.positions.clone();
        for _ in 0..4 {
            doc.create(vmctl_viz_core::ResourceKind::Vm).unwrap();
        }
        g.sync(&vmctl_viz_core::manifest::topology(&doc));
        for (id, p) in before {
            assert_eq!(g.positions[&id], p);
        }
        let positions: Vec<_> = g.positions.values().collect();
        for (i, a) in positions.iter().enumerate() {
            for b in &positions[i + 1..] {
                assert!((a.x - b.x).abs() >= 220.0 || (a.y - b.y).abs() >= 135.0);
            }
        }
    }
}
