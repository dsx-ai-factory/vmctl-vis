//! Arc-length motion and a continuous, tapered glow around every route corner.
use super::*;

pub(super) struct PulsePath {
    points: Vec<Pos2>,
    distances: Vec<f32>,
    pub length: f32,
}

impl PulsePath {
    pub fn new(points: &[Pos2]) -> Self {
        let mut path = Self {
            points: Vec::new(),
            distances: Vec::new(),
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
}

fn smoothstep(value: f32) -> f32 {
    let value = value.clamp(0., 1.);
    value * value * (3. - 2. * value)
}

pub(super) fn pulse_mesh(path: &PulsePath, line: &TrafficLine, color: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    if path.length <= f32::EPSILON || line.opacity <= 0. {
        return mesh;
    }
    let length = line.pulse_length();
    // Include the tail's exit in the cycle. Wrapping then happens entirely off
    // the path, so a pulse never teleports visibly back to the source.
    let span = path.length + length;
    let density = line.pulse_density().min((span / (length * 1.8)).max(1.));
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
        let mut samples: Vec<_> = (0..=12)
            .map(|i| start + (end - start) * i as f32 / 12.)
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
            let brightness = position * position * smoothstep((1. - position) / 0.12);
            let radius = line.pulse_width() / 2. * (0.25 + 0.75 * position.sqrt());
            for (across, alpha) in [
                (-2., 0.),
                (-1., 0.12),
                (-0.45, 0.8),
                (0., 1.),
                (0.45, 0.8),
                (1., 0.12),
                (2., 0.),
            ] {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: point + normal * (across * radius),
                    uv: egui::epaint::WHITE_UV,
                    color: color.gamma_multiply(opacity * brightness * alpha),
                });
            }
        }
        for row in 0..samples.len().saturating_sub(1) as u32 {
            for column in 0..6 {
                let i = base + row * 7 + column;
                mesh.add_triangle(i, i + 7, i + 1);
                mesh.add_triangle(i + 1, i + 7, i + 8);
            }
        }
    }
    mesh
}
