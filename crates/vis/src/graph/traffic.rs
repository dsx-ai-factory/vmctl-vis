use super::*;
use crate::network::traffic_color;
mod pulses;
use pulses::{PulsePath, pulse_mesh};

// A fixed scale makes links comparable even when other traffic starts/stops.
const RATE_KNEE: f64 = 1024.;
const RATE_CEILING: f64 = 100. * 1024. * 1024.;
const RISE_HALF_LIFE: f32 = 0.45;
const FALL_HALF_LIFE: f32 = 0.9;
const PULSE_OFFSETS: [f32; 8] = [0., 0.5, 0.25, 0.75, 0.125, 0.625, 0.375, 0.875];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Direction {
    Outbound,
    Inbound,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LinkKey {
    edge: String,
    from: String,
    to: String,
    vni: Option<u32>,
    direction: Direction,
}

#[derive(Clone, Default)]
pub(super) struct TrafficLine {
    path: Vec<Pos2>,
    network: String,
    vm: String,
    resources: Vec<ResourceId>,
    focus: Option<String>,
    bytes: f64,
    packets: f64,
    strength: f32,
    opacity: f32,
    lane: f32,
    phase: f32,
}

impl TrafficLine {
    fn advance(&mut self, bytes: f64, packets: f64, dt: f32) {
        self.bytes = bytes;
        self.packets = packets;
        let strength =
            ((bytes / RATE_KNEE).ln_1p() / (RATE_CEILING / RATE_KNEE).ln_1p()).clamp(0., 1.) as f32;
        let opacity = if bytes > 0. {
            0.85 + 0.15 * strength
        } else {
            0.
        };
        self.strength = ease(self.strength, strength, dt);
        self.opacity = ease(self.opacity, opacity, dt);
    }

    fn pulse_width(&self) -> f32 {
        2.5 + 3. * self.strength
    }
    fn pulse_length(&self) -> f32 {
        20. + 38. * self.strength
    }
    fn pulse_density(&self) -> f32 {
        1. + 7. * self.strength
    }
    fn pulse_speed(&self) -> f32 {
        150. + 330. * self.strength
    }

    fn travel(&mut self, distance: f32, dt: f32) {
        // Integrate the phase; changing speed must never reposition a pulse.
        // Speed is a visual throughput cue, not measured propagation latency.
        self.phase = (self.phase
            + self.pulse_speed() * dt / (distance + self.pulse_length()).max(1.))
        .rem_euclid(1.);
    }
}

fn ease(current: f32, target: f32, dt: f32) -> f32 {
    let half_life = if target > current {
        RISE_HALF_LIFE
    } else {
        FALL_HALF_LIFE
    };
    target + (current - target) * 2_f32.powf(-dt / half_life)
}

impl Graph {
    fn traffic_targets(&self, t: &Topology, scene: &Scene) -> BTreeMap<LinkKey, TrafficLine> {
        // Sum flows per NIC, VNI, and direction. Request/response traffic must
        // never merge into a single stream with an invented direction.
        let mut attachments = BTreeMap::new();
        for edge in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
            let (Some(vm), Some(network)) = (t.node(&edge.from), t.node(&edge.to)) else {
                continue;
            };
            if vm.kind != NodeKind::Machine || !is_network(network.kind) {
                continue;
            }
            attachments
                .entry((vm.name.as_str(), network.name.as_str()))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(edge));
        }
        let mut targets: BTreeMap<LinkKey, TrafficLine> = BTreeMap::new();
        for rate in &self.traffic {
            let f = &rate.flow;
            let mut seen = BTreeSet::new();
            for (direction, vm) in [
                (Direction::Outbound, f.source.vm.as_deref()),
                (Direction::Inbound, f.destination.vm.as_deref()),
            ] {
                let Some(vm) = vm else {
                    continue;
                };
                let Some(Some(edge)) = attachments.get(&(vm, f.network.as_str())) else {
                    continue;
                };
                if !seen.insert((&edge.id, direction))
                    || !self.scene_edge_visible(edge, t, scene)
                    || self.focused.as_ref().is_some_and(|id| id != &edge.to)
                {
                    continue;
                }
                let key = LinkKey {
                    edge: edge.id.clone(),
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    vni: f.vni,
                    direction,
                };
                if let Some(line) = targets.get_mut(&key) {
                    line.bytes += rate.bytes_per_second;
                    line.packets += rate.packets_per_second;
                    continue;
                }
                let Some(path) = traffic_path(edge, scene, self.focused.is_some()) else {
                    continue;
                };
                targets.insert(
                    key,
                    TrafficLine {
                        path,
                        network: f.network.clone(),
                        vm: vm.into(),
                        resources: [
                            edge.from.as_str(),
                            edge.to.as_str(),
                            scene.endpoint(&edge.to),
                        ]
                        .into_iter()
                        .filter_map(|id| t.node(id))
                        .flat_map(|n| n.resources.clone())
                        .collect(),
                        focus: self.focused.clone(),
                        bytes: rate.bytes_per_second,
                        packets: rate.packets_per_second,
                        ..Default::default()
                    },
                );
            }
        }
        targets
    }

    pub(super) fn draw_traffic(
        &mut self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        t: &Topology,
        scene: &Scene,
        view: View,
    ) {
        let now = ui.input(|i| i.time);
        let dt = self
            .traffic_time
            .replace(now)
            .map_or(0., |last| (now - last).max(0.) as f32);
        let mut targets = self.traffic_targets(t, scene);
        for (key, line) in &mut self.traffic_lines {
            if let Some(target) = targets.remove(key) {
                line.path = target.path;
                line.resources = target.resources;
                line.focus = target.focus;
                line.advance(target.bytes, target.packets, dt);
            } else {
                line.advance(0., 0., dt);
                // Follow layout edits during the afterglow. Removed attachments
                // retain their last world-space path, which still pans/zooms.
                if line.focus == self.focused
                    && let Some(edge) = t.edges.iter().find(|e| same_edge(key, e))
                    && let Some(path) = traffic_path(edge, scene, self.focused.is_some())
                {
                    line.path = path;
                }
            }
        }
        for (key, mut line) in targets {
            let (bytes, packets) = (line.bytes, line.packets);
            // Always enter transparent, even after a long idle frame.
            line.advance(bytes, packets, 0.);
            self.traffic_lines.insert(key, line);
        }
        self.traffic_lines
            .retain(|_, line| line.bytes > 0. || line.opacity > 0.001);
        let mut lanes: BTreeMap<(String, String, String), Vec<LinkKey>> = BTreeMap::new();
        for key in self.traffic_lines.keys() {
            lanes
                .entry((key.edge.clone(), key.from.clone(), key.to.clone()))
                .or_default()
                .push(key.clone());
        }
        for keys in lanes.values() {
            for (index, key) in keys.iter().enumerate() {
                let target = (index as f32 - (keys.len() - 1) as f32 / 2.) * 7.;
                let line = self.traffic_lines.get_mut(key).unwrap();
                // A VNI appearing/disappearing must not snap neighboring lanes.
                line.lane += (target - line.lane) * (1. - 2_f32.powf(-dt / RISE_HALF_LIFE));
            }
        }
        let colors = Palette::of(ui);
        let mut drawn = false;
        let mut hover: Option<(f32, Vec<String>)> = None;
        for (key, line) in &mut self.traffic_lines {
            if line.focus != self.focused
                || line
                    .resources
                    .iter()
                    .any(|r| self.hidden.contains(r) || self.hidden_links.contains(r))
            {
                continue;
            }
            let points: Vec<_> = line.path.iter().map(|point| view.point(*point)).collect();
            let mut points = offset_path(&points, line.lane);
            if key.direction == Direction::Inbound {
                points.reverse();
            }
            let path = PulsePath::new(&points);
            line.travel(path.length, dt);
            let color = key.vni.map_or_else(
                || scene.network_color(colors, &key.to),
                |vni| traffic_color(colors, &line.network, Some(vni)),
            );
            // The guide stays thin. Only the moving pulse changes size/load.
            p.add(egui::Shape::line(
                points.clone(),
                Stroke::new(1., color.gamma_multiply(line.opacity * 0.12)),
            ));
            p.add(egui::Shape::mesh(pulse_mesh(&path, line, color)));
            drawn = true;
            if let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
                && p.clip_rect().contains(pointer)
            {
                let distance = points
                    .windows(2)
                    .map(|pair| segment_distance(pointer, pair[0], pair[1]))
                    .fold(f32::INFINITY, f32::min);
                if distance < (line.pulse_width() / 2. + 4.).max(6.)
                    && hover
                        .as_ref()
                        .is_none_or(|(previous, _)| distance < *previous)
                {
                    let label = key
                        .vni
                        .map_or_else(|| "untagged".into(), |vni| format!("VNI {vni}"));
                    let retired = !t.edges.iter().any(|e| same_edge(key, e));
                    hover = Some((
                        distance,
                        vec![
                            format!("{} · {label}", line.network),
                            match key.direction {
                                Direction::Outbound => format!("{} → {}", line.vm, line.network),
                                Direction::Inbound => format!("{} → {}", line.network, line.vm),
                            },
                            format!("{} · {:.0} packets/s", byte_rate(line.bytes), line.packets),
                            if retired {
                                "Removed attachment · recent traffic"
                            } else if line.bytes == 0. {
                                "Recent traffic · fading"
                            } else {
                                "Pulses show throughput and direction · speed is not latency"
                            }
                            .into(),
                        ],
                    ));
                }
            }
        }
        if let Some((_, text)) = hover {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                ui.id().with("traffic_rate"),
                egui::PopupAnchor::Pointer,
            )
            .show(|ui| {
                for line in text {
                    ui.label(line);
                }
            });
        }
        if drawn {
            p.text(p.clip_rect().left_top() + vec2(12., 12.), Align2::LEFT_TOP,
                "Observed traffic · pulses show direction and throughput · color = VNI / network · hover for rate",
                FontId::proportional(11.), colors.muted);
        }
        if !self.traffic_lines.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
}

fn same_edge(key: &LinkKey, edge: &Edge) -> bool {
    edge.id == key.edge && edge.from == key.from && edge.to == key.to
}

fn traffic_path(edge: &Edge, scene: &Scene, focused: bool) -> Option<Vec<Pos2>> {
    if focused {
        let port = scene.ports.iter().find(|port| port.edge == edge.id)?;
        let band = scene.bands.get(&edge.to)?;
        let start = port.rect.center_bottom();
        Some(vec![start, pos2(start.x, band.bottom() - 14.)])
    } else {
        scene.nic_path(edge).map(|points| points.to_vec())
    }
}

fn byte_rate(bytes: f64) -> String {
    for (unit, divisor) in [
        ("GiB/s", 1024_f64.powi(3)),
        ("MiB/s", 1024_f64.powi(2)),
        ("KiB/s", 1024.),
    ] {
        if bytes >= divisor {
            return format!("{:.1} {unit}", bytes / divisor);
        }
    }
    format!("{bytes:.0} B/s")
}

pub(super) fn segment_distance(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let delta = b - a;
    if delta.length_sq() < f32::EPSILON {
        return point.distance(a);
    }
    point.distance(a + delta * ((point - a).dot(delta) / delta.length_sq()).clamp(0., 1.))
}

fn offset_path(points: &[Pos2], offset: f32) -> Vec<Pos2> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let normal = |a: Pos2, b: Pos2| {
                let d = (b - a).normalized();
                vec2(-d.y, d.x)
            };
            let before = index.checked_sub(1).map(|i| normal(points[i], *point));
            let after = points.get(index + 1).map(|p| normal(*point, *p));
            let shift = match (before, after) {
                (Some(a), Some(b)) => (a + b) / (1. + a.dot(b)).max(0.5),
                (Some(a), None) | (None, Some(a)) => a,
                _ => Vec2::ZERO,
            };
            *point + shift * offset
        })
        .collect()
}

#[cfg(test)]
mod tests;
