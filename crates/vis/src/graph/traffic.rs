// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
mod pulses;
use pulses::{PulsePath, pulse_mesh};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

pub(super) struct AttachmentIndex {
    nics: HashMap<String, HashMap<String, Option<usize>>>,
    bindings: HashMap<String, HashMap<String, BindingAttachment>>,
}

struct BindingAttachment {
    edge: usize,
    nic: Option<usize>,
}

impl AttachmentIndex {
    pub(super) fn new(t: &Topology, lookups: &performance::Lookups) -> Self {
        profiling::scope!("graph.traffic.index");
        let mut index = Self {
            nics: HashMap::new(),
            bindings: HashMap::new(),
        };
        let edges: HashMap<_, _> = t
            .edges
            .iter()
            .enumerate()
            .map(|(ordinal, edge)| (edge.id.as_str(), ordinal))
            .collect();
        for (ordinal, edge) in t.edges.iter().enumerate() {
            if edge.kind == EdgeKind::Nic {
                let (Some(vm), Some(network)) = (
                    lookups.snapshot_node(t, &edge.from),
                    lookups.snapshot_node(t, &edge.to),
                ) else {
                    continue;
                };
                if vm.kind == NodeKind::Machine && is_network(network.kind) {
                    index
                        .nics
                        .entry(vm.name.clone())
                        .or_default()
                        .entry(network.name.clone())
                        .and_modify(|entry| *entry = None)
                        .or_insert(Some(ordinal));
                }
            } else if edge.kind == EdgeKind::Device {
                let Some(vm) = lookups.snapshot_node(t, &edge.from) else {
                    continue;
                };
                let prefix = format!(
                    "binding:{}:",
                    edge.from.strip_prefix("vm:").unwrap_or(&edge.from)
                );
                if let Some(binding) = edge.id.strip_prefix(&prefix) {
                    let nic = edges
                        .get(format!("device-nic:{}:{binding}", vm.name).as_str())
                        .copied();
                    if let Some(nic) = nic
                        && let Some(network) = lookups.snapshot_node(t, &t.edges[nic].to)
                        && is_network(network.kind)
                    {
                        index
                            .nics
                            .entry(vm.name.clone())
                            .or_default()
                            .entry(network.name.clone())
                            .and_modify(|entry| *entry = None)
                            .or_insert(Some(nic));
                    }
                    index
                        .bindings
                        .entry(vm.name.clone())
                        .or_default()
                        .insert(binding.into(), BindingAttachment { edge: ordinal, nic });
                }
            }
        }
        index
    }
}

// A fixed scale makes links comparable even when other traffic starts/stops.
const RATE_KNEE: f64 = 1024.;
const RATE_CEILING: f64 = 100. * 1024. * 1024.;
const RISE_HALF_LIFE: f32 = 0.45;
const FALL_HALF_LIFE: f32 = 0.9;
const PULSE_OFFSETS: [f32; 8] = [0., 0.5, 0.25, 0.75, 0.125, 0.625, 0.375, 0.875];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Direction {
    Outbound,
    Inbound,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct LinkKey {
    edge: String,
    from: String,
    to: String,
    vni: Option<u32>,
    related: bool,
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
    phase: f32,
}

impl TrafficLine {
    fn advance(&mut self, bytes: f64, packets: f64, dt: f32) {
        self.bytes = bytes;
        self.packets = packets;
        let strength =
            ((bytes / RATE_KNEE).ln_1p() / (RATE_CEILING / RATE_KNEE).ln_1p()).clamp(0., 1.) as f32;
        let opacity = if bytes > 0. {
            0.95 + 0.05 * strength
        } else {
            0.
        };
        self.strength = ease(self.strength, strength, dt);
        self.opacity = ease(self.opacity, opacity, dt);
    }

    fn pulse_width(&self) -> f32 {
        5.5 + 1.5 * self.strength
    }
    fn pulse_length(&self, zoom: f32) -> f32 {
        self.screen_width(zoom) * 1.4
    }
    fn pulse_density(&self) -> f32 {
        1. + 7. * self.strength
    }
    fn pulse_speed(&self) -> f32 {
        100. + 220. * self.strength
    }

    fn travel(&mut self, distance: f32, dt: f32, zoom: f32) {
        // Integrate the phase; changing speed must never reposition a pulse.
        // Speed is a visual throughput cue, not measured propagation latency.
        self.phase = (self.phase
            + self.pulse_speed() * dt / (distance + self.pulse_length(zoom)).max(1.))
        .rem_euclid(1.);
    }

    fn screen_width(&self, zoom: f32) -> f32 {
        // Shrink with the topology, retaining only a small legibility floor.
        (self.pulse_width() * zoom.clamp(0., 1.).sqrt()).max(2.6)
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
        profiling::scope!("graph.traffic_targets");
        if self.traffic.is_empty() {
            return BTreeMap::new();
        }
        // Sum flows per NIC, VNI, and direction. Request/response traffic must
        // never merge into a single stream with an invented direction.
        let lookups = self.topology_lookups(t);
        let attachments = lookups.traffic(t);
        let mut targets: BTreeMap<LinkKey, TrafficLine> = BTreeMap::new();
        for rate in &self.traffic {
            let f = &rate.flow;
            let mut seen = BTreeSet::new();
            for (direction, endpoint) in [
                (Direction::Outbound, &f.source),
                (Direction::Inbound, &f.destination),
            ] {
                let Some(vm) = endpoint.vm.as_deref() else {
                    continue;
                };
                let binding = endpoint.binding.as_deref().and_then(|binding| {
                    attachments
                        .bindings
                        .get(vm)
                        .and_then(|bindings| bindings.get(binding))
                });
                // A measured binding identifies its own uplink even when the
                // VM has ordinary NICs or other device ports on that network.
                let nic = if endpoint.binding.is_some() {
                    binding.and_then(|binding| binding.nic)
                } else {
                    attachments
                        .nics
                        .get(vm)
                        .and_then(|networks| networks.get(&f.network))
                        .copied()
                        .flatten()
                }
                .and_then(|index| t.edges.get(index))
                .filter(|edge| {
                    lookups
                        .snapshot_node(t, &edge.to)
                        .is_some_and(|network| network.name == f.network)
                });
                let binding = binding.and_then(|binding| t.edges.get(binding.edge));
                for edge in [nic, binding].into_iter().flatten() {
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
                        vni: f.vni.or(rate.related.map(|r| r.vni)),
                        related: f.vni.is_none() && rate.related.is_some(),
                        direction,
                    };
                    if let Some(line) = targets.get_mut(&key) {
                        line.bytes += rate.bytes_per_second;
                        line.packets += rate.packets_per_second;
                        continue;
                    }
                    let Some(path) = traffic_path(t, edge, scene, self.focused.is_some()) else {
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
                            .filter_map(|id| self.indexed_node(t, id))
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
        }
        targets
    }

    /// Paints traffic on cables. Pulses crossing a docked binding lie over
    /// both of its cards, so they are returned for painting after the cards.
    pub(super) fn draw_traffic(
        &mut self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        t: &Topology,
        scene: &Scene,
        view: View,
    ) -> Vec<egui::Shape> {
        profiling::scope!("graph.draw_traffic");
        self.vni_colors.observe(
            self.traffic
                .iter()
                .filter_map(|rate| rate.flow.vni.or(rate.related.map(|r| r.vni))),
        );
        let now = ui.input(|i| i.time);
        let dt = self
            .traffic_time
            .replace(now)
            .map_or(0., |last| (now - last).max(0.) as f32);
        let mut seams = Vec::new();
        if self.traffic.is_empty() && self.traffic_lines.is_empty() {
            return seams;
        }
        let mut targets = self.traffic_targets(t, scene);
        let lookups = self.topology_lookups(t);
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
                    && let Some(edge) = lookups
                        .snapshot_edge(t, &key.edge)
                        .filter(|edge| same_edge(key, edge))
                    && let Some(path) = traffic_path(t, edge, scene, self.focused.is_some())
                {
                    line.path = path;
                }
            }
        }
        for (key, mut line) in targets {
            let (bytes, packets) = (line.bytes, line.packets);
            // Stagger attachments without moving any existing pulse when rates
            // change. Inbound and outbound streams follow the same cable.
            let mut seed = std::hash::DefaultHasher::new();
            key.hash(&mut seed);
            line.phase = (seed.finish() % 10_000) as f32 / 10_000.;
            // Always enter transparent, even after a long idle frame.
            line.advance(bytes, packets, 0.);
            self.traffic_lines.insert(key, line);
        }
        self.traffic_lines
            .retain(|_, line| line.bytes > 0. || line.opacity > 0.001);
        let highlighted: Option<HashSet<_>> = self.highlighting().then(|| {
            self.traffic_lines
                .keys()
                .filter_map(|key| {
                    lookups
                        .snapshot_edge(t, &key.edge)
                        .filter(|edge| same_edge(key, edge) && self.edge_active(scene, edge, t))
                        .map(|edge| edge.id.as_str())
                })
                .collect()
        });
        let colors = Palette::of(ui);
        let mut hover: Option<(f32, Vec<String>)> = None;
        for (key, line) in &mut self.traffic_lines {
            if line.focus != self.focused
                // A membership edit can hide a formerly shared bus. Never
                // leave its afterglow floating where that bus used to be.
                || (self.network_layout == NetworkLayout::Buses
                    && self.focused.is_none()
                    && scene.rect(&key.to).is_none())
                || line
                    .resources
                    .iter()
                    .any(|r| self.hidden.contains(r) || self.hidden_links.contains(r))
            {
                continue;
            }
            let points: Vec<_> = line.path.iter().map(|point| view.point(*point)).collect();
            // Use the exact cable centerline and rounded bends. A pulse is a
            // local widening of this line, never an offset overlay lane.
            let mut points = paint::rounded_cable(&points, 6. * view.zoom);
            if key.direction == Direction::Inbound {
                points.reverse();
            }
            let path = PulsePath::new(&points);
            line.travel(path.length, dt, view.zoom);
            let edge = lookups
                .snapshot_edge(t, &key.edge)
                .filter(|edge| same_edge(key, edge));
            // Keep rates and motion current, but only paint traffic on the
            // highlighted cables while a resource is selected. This also
            // hides fading pulses immediately, including removed attachments.
            if highlighted
                .as_ref()
                .is_some_and(|active| edge.is_none_or(|edge| !active.contains(edge.id.as_str())))
            {
                continue;
            }
            if !view.path_intersects(&line.path, p.clip_rect(), line.screen_width(view.zoom)) {
                continue;
            }
            let color = match (self.traffic_color_mode, key.vni) {
                (TrafficColorMode::Vni, Some(vni)) => self.vni_colors.color(colors, vni),
                (TrafficColorMode::Vni, None) => colors.untagged_traffic(),
                _ => scene.network_color(colors, &key.to),
            };
            let pulses =
                egui::Shape::mesh(pulse_mesh(&path, line, color, view.zoom, p.clip_rect()));
            if edge.is_some_and(|edge| scene.joint(edge).is_some()) {
                seams.push(pulses);
            } else {
                p.add(pulses);
            }
            if let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
                && p.clip_rect().contains(pointer)
            {
                let distance = points
                    .windows(2)
                    .map(|pair| segment_distance(pointer, pair[0], pair[1]))
                    .fold(f32::INFINITY, f32::min);
                if distance < (line.screen_width(view.zoom) / 2. + 4.).max(6.)
                    && hover
                        .as_ref()
                        .is_none_or(|(previous, _)| distance < *previous)
                {
                    let label = key.vni.map_or_else(
                        || "untagged".into(),
                        |vni| {
                            if key.related {
                                format!("Related VNI {vni}")
                            } else {
                                format!("VNI {vni}")
                            }
                        },
                    );
                    hover = Some((
                        distance,
                        vec![
                            format!("{} · {label}", line.network),
                            match key.direction {
                                Direction::Outbound => format!("{} → {}", line.vm, line.network),
                                Direction::Inbound => format!("{} → {}", line.network, line.vm),
                            },
                            format!("{} · {:.0} packets/s", byte_rate(line.bytes), line.packets),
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
        if !self.traffic_lines.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        seams
    }
}

fn same_edge(key: &LinkKey, edge: &Edge) -> bool {
    edge.id == key.edge && edge.from == key.from && edge.to == key.to
}

fn traffic_path(t: &Topology, edge: &Edge, scene: &Scene, focused: bool) -> Option<Vec<Pos2>> {
    if edge.kind == EdgeKind::Device {
        return scene
            .attachment_path(t, edge)
            .or_else(|| scene.joint(edge).map(<[Pos2]>::to_vec));
    }
    if focused {
        let port = scene.port(&edge.id)?;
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

#[cfg(test)]
mod tests;
