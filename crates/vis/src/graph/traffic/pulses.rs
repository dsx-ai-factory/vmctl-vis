// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Small, solid swellings of the cable itself, moving by arc length.
use super::*;

pub(super) struct PulsePath {
    points: Vec<Pos2>,
    distances: Vec<f32>,
    bounds: Rect,
    pub length: f32,
}

impl PulsePath {
    pub fn new(points: &[Pos2]) -> Self {
        let mut path = Self {
            points: Vec::new(),
            distances: Vec::new(),
            bounds: Rect::NOTHING,
            length: 0.,
        };
        for &point in points {
            if let Some(&previous) = path.points.last() {
                let distance = point.distance(previous);
                if distance <= f32::EPSILON {
                    continue;
                }
                path.length += distance;
            }
            path.points.push(point);
            path.distances.push(path.length);
            path.bounds.extend_with(point);
        }
        path
    }

    pub fn sample(&self, distance: f32) -> Option<(Pos2, Vec2)> {
        if self.points.len() < 2 {
            return None;
        }
        let distance = distance.clamp(0., self.length);
        let end = self
            .distances
            .partition_point(|d| *d < distance)
            .clamp(1, self.points.len() - 1);
        let start = end - 1;
        let direction = (self.points[end] - self.points[start]).normalized();
        let mut normal = vec2(-direction.y, direction.x);
        if (distance - self.distances[end]).abs() < 0.001 && end + 1 < self.points.len() {
            let next = (self.points[end + 1] - self.points[end]).normalized();
            let next_normal = vec2(-next.y, next.x);
            normal = (normal + next_normal) / (1. + normal.dot(next_normal)).max(0.5);
        }
        let fraction =
            (distance - self.distances[start]) / (self.distances[end] - self.distances[start]);
        Some((self.points[start].lerp(self.points[end], fraction), normal))
    }

    fn range_bounds(&self, start: f32, end: f32) -> Rect {
        let Some((first, _)) = self.sample(start) else {
            return Rect::NOTHING;
        };
        let mut bounds = Rect::from_two_pos(first, self.sample(end).unwrap().0);
        // Endpoints alone miss a bend that enters the viewport and leaves again.
        let first = self.distances.partition_point(|d| *d <= start);
        let last = self.distances.partition_point(|d| *d < end);
        for point in &self.points[first..last] {
            bounds.extend_with(*point);
        }
        bounds
    }
}

fn smoothstep(value: f32) -> f32 {
    let value = value.clamp(0., 1.);
    value * value * (3. - 2. * value)
}

pub(super) fn pulse_mesh(
    path: &PulsePath,
    line: &TrafficLine,
    color: Color32,
    zoom: f32,
    clip: Rect,
) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    if path.length <= f32::EPSILON || line.opacity <= 0. {
        return mesh;
    }
    let width = line.screen_width(zoom);
    // Fitted cables normally lie entirely inside the canvas. Preserve that
    // cheap path: only partially visible cables need per-pulse bounds checks.
    let fully_visible = clip.contains_rect(path.bounds.expand(width + 1.));
    let length = line.pulse_length(zoom);
    // Include the bulge's exit in the cycle. Wrapping then happens entirely off
    // the path, so a pulse never teleports visibly back to the source.
    let span = path.length + length;
    // Density follows observed traffic, up to eight nodules per stream.
    // Leave room between nodules even on a short, zoomed-out cable.
    let density = line.pulse_density().min((span / (length * 3.)).max(1.));
    for (slot, offset) in PULSE_OFFSETS.into_iter().enumerate() {
        // Fixed phase offsets keep existing pulses in place as density changes;
        // newly needed slots fade in rather than redistributing every pulse.
        let opacity = line.opacity * smoothstep(density - slot as f32);
        if opacity <= 0.001 {
            continue;
        }
        let head = (line.phase + offset).fract() * span;
        let tail = head - length;
        let start = tail.max(0.);
        let end = head.min(path.length);
        if end <= start {
            continue;
        }
        // The join normal can extend to twice the radius. Include that and
        // the antialias fringe so clipping never removes a visible shoulder.
        if !fully_visible && !clip.intersects(path.range_bounds(start, end).expand(width + 1.)) {
            continue;
        }
        let mut samples: Vec<_> = (0..=24)
            .map(|i| start + (end - start) * i as f32 / 24.)
            .collect();
        // Include exact bends so no part of a pulse cuts across a route corner.
        samples.extend(
            path.distances
                .iter()
                .copied()
                .filter(|d| *d > start && *d < end),
        );
        samples.sort_by(f32::total_cmp);
        samples.dedup_by(|a, b| (*a - *b).abs() < 0.001);
        let base = mesh.vertices.len() as u32;
        for distance in &samples {
            let Some((point, normal)) = path.sample(*distance) else {
                continue;
            };
            let position = ((*distance - tail) / length).clamp(0., 1.);
            // A symmetric round belly with smooth shoulders back into the
            // 1.4-point cable. Only a one-pixel antialias fringe surrounds it.
            let x = (position * 2. - 1.).abs();
            let profile = (1. - x * x).sqrt() * smoothstep((1. - x) / 0.25);
            let radius = 0.7 + (width / 2. - 0.7) * profile;
            let fade = smoothstep(position / 0.15) * smoothstep((1. - position) / 0.15);
            for (offset, alpha) in [
                (-radius - 0.5, 0.),
                (-radius + 0.5, 1.),
                (0., 1.),
                (radius - 0.5, 1.),
                (radius + 0.5, 0.),
            ] {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: point + normal * offset,
                    uv: egui::epaint::WHITE_UV,
                    color: color.gamma_multiply(opacity * fade * alpha),
                });
            }
        }
        for row in 0..samples.len().saturating_sub(1) as u32 {
            for column in 0..4 {
                let i = base + row * 5 + column;
                mesh.add_triangle(i, i + 5, i + 1);
                mesh.add_triangle(i + 1, i + 5, i + 6);
            }
        }
    }
    mesh
}
