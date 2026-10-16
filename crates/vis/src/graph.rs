mod buses;
pub mod export;
mod layout;
mod paint;
#[cfg(test)]
mod tests;
mod traffic;
#[cfg(test)]
mod visibility_tests;

use crate::theme::{Palette, tint};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use layout::{Scene, is_network};
use std::collections::{BTreeMap, BTreeSet};
use vmctl_viz_core::{Edge, EdgeKind, Node, NodeKind, ResourceId, Topology};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum NetworkLayout {
    #[default]
    Compact,
    Buses,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum TrafficColorMode {
    #[default]
    Network,
    Vni,
}

#[derive(Clone)]
pub struct Graph {
    network_layout: NetworkLayout,
    pub(super) traffic_color_mode: TrafficColorMode,
    pub(super) vni_colors: crate::network::VniColors,
    show_all_networks: bool,
    show_dependencies: bool,
    bus_offsets: BTreeMap<String, f32>,
    pub(super) traffic: Vec<crate::network::TrafficRate>,
    traffic_lines: BTreeMap<traffic::LinkKey, traffic::TrafficLine>,
    traffic_time: Option<f64>,
    pub(super) live: BTreeMap<ResourceId, crate::live::LiveResource>,
    pub(super) live_command: Option<crate::live::ResourceCommand>,
    hidden: BTreeSet<ResourceId>,
    hidden_links: BTreeSet<ResourceId>,
    positions: BTreeMap<String, Pos2>,
    rack_memberships: Vec<BTreeSet<String>>,
    upstream_nodes: BTreeSet<String>,
    focus_positions: BTreeMap<String, Pos2>,
    focused: Option<String>,
    overview_camera: Option<(f32, Vec2)>,
    reveal: Option<String>,
    pub selected: Option<String>,
    pub fit: bool,
    zoom: f32,
    pan: Vec2,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            network_layout: NetworkLayout::default(),
            traffic_color_mode: TrafficColorMode::default(),
            vni_colors: Default::default(),
            show_all_networks: false,
            show_dependencies: false,
            bus_offsets: BTreeMap::new(),
            traffic: Vec::new(),
            traffic_lines: BTreeMap::new(),
            traffic_time: None,
            live: BTreeMap::new(),
            live_command: None,
            hidden: BTreeSet::new(),
            hidden_links: BTreeSet::new(),
            positions: BTreeMap::new(),
            rack_memberships: Vec::new(),
            upstream_nodes: BTreeSet::new(),
            focus_positions: BTreeMap::new(),
            focused: None,
            overview_camera: None,
            reveal: None,
            selected: None,
            fit: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Graph {
    pub fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut graph = Self::default();
        if storage
            .and_then(|s| s.get_string("traffic_color_mode"))
            .as_deref()
            == Some("vni")
        {
            graph.traffic_color_mode = TrafficColorMode::Vni;
        }
        graph
    }

    pub fn save_preferences(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            "traffic_color_mode",
            match self.traffic_color_mode {
                TrafficColorMode::Network => "network",
                TrafficColorMode::Vni => "vni",
            }
            .into(),
        );
    }

    pub fn clear_document(&mut self) {
        *self = Self {
            traffic_color_mode: self.traffic_color_mode,
            vni_colors: std::mem::take(&mut self.vni_colors),
            ..Self::default()
        };
    }

    pub fn is_visible(&self, id: &ResourceId) -> bool {
        !self.hidden.contains(id)
    }

    pub fn set_visible(&mut self, id: &ResourceId, visible: bool) {
        let changed = if visible {
            self.hidden.remove(id)
        } else {
            self.hidden.insert(id.clone())
        };
        if changed {
            // Visibility changes reflow both views, including manually placed cards.
            self.positions.clear();
            self.focus_positions.clear();
            self.overview_camera = None;
            self.fit = true;
        }
    }

    pub fn remap_resource(&mut self, old: &ResourceId, new: &ResourceId) {
        if self.hidden.remove(old) {
            self.hidden.insert(new.clone());
        }
        if self.hidden_links.remove(old) {
            self.hidden_links.insert(new.clone());
        }
    }

    pub fn links_visible(&self, id: &ResourceId) -> bool {
        !self.hidden_links.contains(id)
    }

    pub fn set_links_visible(&mut self, id: &ResourceId, visible: bool) {
        if visible {
            self.hidden_links.remove(id);
        } else {
            self.hidden_links.insert(id.clone());
        }
    }

    pub fn visible_topology(&self, t: &Topology) -> Topology {
        profiling::scope!("graph.visible_topology");
        let mut visible = t.clone();
        if self.hidden.is_empty() {
            return visible;
        }
        // Derived nodes follow their remaining connections. In particular, a host
        // interface may be shared by several networks but record only one owner.
        let derived = |n: &vmctl_viz_core::Node| {
            n.resources.is_empty()
                || matches!(
                    n.kind,
                    NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                )
        };
        visible
            .nodes
            .retain(|n| derived(n) || n.resources.iter().any(|id| self.is_visible(id)));
        let ids: BTreeSet<_> = visible.nodes.iter().map(|n| n.id.as_str()).collect();
        visible
            .edges
            .retain(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()));
        let connected: BTreeSet<_> = visible
            .edges
            .iter()
            .flat_map(|e| [e.from.as_str(), e.to.as_str()])
            .collect();
        visible
            .nodes
            .retain(|n| !derived(n) || connected.contains(n.id.as_str()));
        visible
    }

    pub fn remap(&mut self, old: &str, new: &str) {
        if old != new {
            if let Some(offset) = self.bus_offsets.remove(old) {
                self.bus_offsets.insert(new.into(), offset);
            }
            for positions in [&mut self.positions, &mut self.focus_positions] {
                if let Some(p) = positions.remove(old) {
                    positions.insert(new.into(), p);
                }
            }
            if self.focused.as_deref() == Some(old) {
                self.focused = Some(new.into());
            }
        }
        self.selected = Some(new.into());
    }

    pub fn reset(&mut self) {
        if self.focused.is_some() {
            self.focus_positions.clear();
        } else {
            self.positions.clear();
            self.bus_offsets.clear();
        }
        self.fit = true;
    }

    fn focus(&mut self, id: &str, t: &Topology) {
        if !t.node(id).is_some_and(|n| is_network(n.kind)) {
            return;
        }
        if self.focused.as_deref() != Some(id) {
            if self.focused.is_none() {
                self.overview_camera = Some((self.zoom, self.pan));
            }
            self.focused = Some(id.into());
            self.focus_positions.clear();
            self.fit = true;
        }
        self.selected = Some(id.into());
    }

    fn overview(&mut self) {
        self.focused = None;
        self.focus_positions.clear();
        if let Some((zoom, pan)) = self.overview_camera.take() {
            self.zoom = zoom;
            self.pan = pan;
            self.fit = false;
        } else {
            self.fit = true;
        }
    }

    pub fn select_resource(&mut self, id: Option<&ResourceId>, t: &Topology) {
        if let Some(id) = id {
            self.set_visible(id, true);
        }
        let visible = self.visible_topology(t);
        self.selected = id
            .and_then(|id| visible.nodes.iter().find(|n| n.resources.contains(id)))
            .map(|n| n.id.clone());
        self.reveal_selection(&visible);
    }

    pub fn selected_resource(
        &self,
        t: &Topology,
        current: Option<&ResourceId>,
    ) -> Option<ResourceId> {
        let node = self.selected.as_ref().and_then(|id| t.node(id))?;
        let owner = |node: &vmctl_viz_core::Node| {
            current
                .filter(|id| node.resources.contains(id) && self.is_visible(id))
                .cloned()
                .or_else(|| {
                    node.resources
                        .iter()
                        .find(|id| self.is_visible(id))
                        .cloned()
                })
        };
        owner(node).or_else(|| {
            if node.kind != NodeKind::Interface {
                return None;
            }
            // Shared host interfaces can record a hidden owner. Find the visible
            // declaration attached to the derived node instead.
            t.edges
                .iter()
                .filter(|e| e.to == node.id)
                .filter_map(|e| t.node(&e.from))
                .find_map(owner)
        })
    }

    pub fn reveal_selection(&mut self, t: &Topology) {
        if let (Some(network), Some(selected)) = (&self.focused, &self.selected)
            && network != selected
            && !layout::members(t, network).contains(selected.as_str())
        {
            self.overview();
        }
        self.reveal = self.selected.clone();
    }

    pub fn controls(&mut self, ui: &mut egui::Ui, t: &Topology) {
        self.sync(t);
        let colors = Palette::of(ui);
        if let Some(id) = self.focused.clone() {
            if ui.button("← All topology").clicked() {
                self.overview();
            }
            if let Some(n) = t.node(&id) {
                ui.colored_label(colors.accent, format!("Network: {}", t.short_name(&n.name)));
            }
        } else {
            let network = self
                .selected
                .as_ref()
                .and_then(|id| t.node(id))
                .filter(|n| is_network(n.kind));
            if ui
                .add_enabled(network.is_some(), egui::Button::new("Focus network"))
                .on_hover_text(
                    "Select a network in Resources, or double-click a cable, to see its member VMs.",
                )
                .clicked()
            {
                self.focus(&network.unwrap().id, t);
            }
        }
    }

    pub fn layout_control(&mut self, ui: &mut egui::Ui) {
        let mut layout = self.network_layout;
        egui::ComboBox::from_id_salt("network-layout")
            .selected_text(match layout {
                NetworkLayout::Compact => "Compact networks",
                NetworkLayout::Buses => "Network buses",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut layout, NetworkLayout::Compact, "Compact networks");
                ui.selectable_value(&mut layout, NetworkLayout::Buses, "Network buses");
            })
            .response
            .on_hover_text("Network rendering · keeps card placement and rack groups. Network focus shows the same member detail in either mode.");
        self.set_network_layout(layout);
        if layout == NetworkLayout::Buses && self.focused.is_none() {
            let mut show_all = self.show_all_networks;
            ui.checkbox(&mut show_all, "Show all networks")
                .on_hover_text("By default, show networks shared by at least two VMs. Show all adds single-VM networks beside their VM and empty networks as bars. All networks remain available in Resources and network focus.");
            self.set_show_all_networks(show_all);
        }
        ui.checkbox(&mut self.show_dependencies, "Show depends on")
            .on_hover_text("Show declared VM dependency links.");
    }

    fn set_show_all_networks(&mut self, show_all: bool) {
        if self.show_all_networks != show_all {
            self.show_all_networks = show_all;
            self.traffic_lines.clear();
            self.overview_camera = None;
            self.fit = true;
        }
    }

    fn set_network_layout(&mut self, layout: NetworkLayout) {
        if self.network_layout != layout {
            self.network_layout = layout;
            // Captured rates remain available. Discard old route afterglows so
            // no pulse can imply a connection belonging to the other mode.
            self.traffic_lines.clear();
            self.overview_camera = None;
            self.fit = true;
        }
    }

    fn sync(&mut self, t: &Topology) {
        profiling::scope!("graph.sync");
        self.bus_offsets
            .retain(|id, _| t.node(id).is_some_and(|n| is_network(n.kind)));
        let memberships: Vec<_> = layout::rack_memberships(t)
            .into_iter()
            .filter(|members| members.len() > 1)
            .collect();
        let upstream = layout::upstream_nodes(t, &layout::presidents(t));
        if self.rack_memberships != memberships || self.upstream_nodes != upstream {
            self.fit |= !self.positions.is_empty();
            self.positions.clear();
            self.rack_memberships = memberships;
            self.upstream_nodes = upstream;
        }
        layout::sync_overview(t, &mut self.positions);
        if self
            .focused
            .as_ref()
            .is_some_and(|id| !t.node(id).is_some_and(|n| is_network(n.kind)))
        {
            self.overview();
            self.fit = true;
        }
        if let Some(id) = &self.focused {
            layout::sync_focus(t, id, &mut self.focus_positions);
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|id| t.node(id).is_none())
        {
            self.selected = None;
        }
    }

    fn scene(&self, t: &Topology) -> Scene {
        profiling::scope!("graph.scene");
        if let Some(id) = &self.focused {
            Scene::focused(t, id, &self.focus_positions)
        } else {
            match self.network_layout {
                NetworkLayout::Compact => Scene::overview(t, &self.positions),
                NetworkLayout::Buses => Scene::buses(
                    t,
                    &self.positions,
                    &self.bus_offsets,
                    self.show_all_networks,
                ),
            }
        }
    }

    fn move_network(&mut self, id: &str, delta: Vec2) {
        if self.focused.as_deref() == Some(id) {
            for p in self.focus_positions.values_mut() {
                *p += delta;
            }
        } else if self.network_layout == NetworkLayout::Buses {
            let offset = self.bus_offsets.entry(id.into()).or_default();
            *offset = (*offset + delta.y).max(0.0);
        } else if let Some(p) = self.positions.get_mut(id) {
            p.y += delta.y;
        }
    }

    /// Returns true when the user selects a resource or clears the selection.
    pub fn show(&mut self, ui: &mut egui::Ui, t: &Topology, filter: &str) -> bool {
        self.show_canvas(ui, t, filter, true)
    }

    fn frame_bounds(&mut self, viewport: Rect, bounds: Rect) {
        if bounds.is_finite() {
            self.zoom = (viewport.width() / bounds.width())
                .min(viewport.height() / bounds.height())
                .clamp(0.08, 1.4);
            self.pan = -bounds.center().to_vec2() * self.zoom;
        }
    }

    fn move_rack_group(&mut self, group: &layout::RackGroup, scene: &Scene, mut delta: Vec2) {
        if scene
            .layout_anchors
            .iter()
            .any(|id| group.members.contains(id))
        {
            delta.y = 0.0;
        }
        for id in &group.members {
            if let Some(position) = self.positions.get_mut(id) {
                *position += delta;
            }
        }
    }

    fn show_canvas(&mut self, ui: &mut egui::Ui, t: &Topology, filter: &str, grid: bool) -> bool {
        profiling::scope!("graph.canvas");
        let colors = Palette::of(ui);
        self.sync(t);
        let scene = self.scene(t);
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = response.rect;
        if !rect.is_positive() {
            return false;
        }
        if self.fit {
            self.frame_bounds(rect, scene.bounds().expand(80.0));
            self.fit = false;
        }
        if let Some(id) = self.reveal.take()
            && let Some(bounds) = scene.rect(&id)
        {
            self.frame_bounds(rect, bounds.expand(60.0));
        }
        let mut selection_clicked = response.clicked();
        if response.dragged() {
            self.pan += ui.input(|i| i.pointer.delta());
        }
        if response.clicked() {
            self.selected = None;
        }
        if response.contains_pointer() {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                let old = self.zoom;
                self.zoom = (self.zoom * (delta * 0.002).exp()).clamp(0.08, 30.0);
                let offset =
                    ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center()) - rect.center();
                self.pan = offset - (offset - self.pan) * (self.zoom / old);
            }
        }
        let view = View {
            zoom: self.zoom,
            center: rect.center() + self.pan,
        };
        if grid {
            draw_grid(&painter, rect, view);
        }
        let filter = filter.to_lowercase();
        let mut focus_request = None;
        for group in &scene.groups {
            let r = view.rect(group.bounds);
            let header = Rect::from_min_size(r.min, vec2(r.width(), 26.0 * view.zoom));
            let hit = ui.interact(
                header.intersect(rect),
                ui.id().with((&group.label, "rack-group")),
                Sense::click_and_drag(),
            );
            if hit.dragged() {
                self.move_rack_group(group, &scene, ui.input(|i| i.pointer.delta()) / view.zoom);
            }
            hit.on_hover_text("Power targets and shared devices · drag to move the group");
            if !painter.clip_rect().intersects(r) {
                continue;
            }
            let active = self
                .selected
                .as_ref()
                .is_some_and(|id| group.members.contains(id));
            let stroke = if active {
                colors.accent
            } else {
                colors.muted.gamma_multiply(0.5)
            };
            painter.rect(
                r,
                8.0,
                tint(colors.canvas, colors.muted, 0.035),
                Stroke::new(if active { 1.5 } else { 1.0 }, stroke),
                StrokeKind::Inside,
            );
            view.text(
                &painter,
                header.shrink(2.0 * view.zoom),
                header.left_center() + vec2(12.0 * view.zoom, 0.0),
                Align2::LEFT_CENTER,
                ellipsize(
                    &group.label,
                    header.width() - 110.0 * view.zoom,
                    14.0 * view.zoom,
                ),
                FontId::proportional((14.0 * view.zoom).max(9.0)),
                colors.text,
            );
            view.text(
                &painter,
                header,
                header.right_center() - vec2(12.0 * view.zoom, 0.0),
                Align2::RIGHT_CENTER,
                format!("{} resources", group.members.len()),
                FontId::proportional((10.0 * view.zoom).max(7.0)),
                colors.muted,
            );
        }
        for (label, bounds) in &scene.tier_labels {
            let r = view.rect(*bounds);
            view.text(
                &painter,
                r,
                r.left_top(),
                Align2::LEFT_TOP,
                *label,
                FontId::monospace((11.0 * view.zoom).max(8.0)),
                colors.muted,
            );
        }
        for (id, bounds) in &scene.bands {
            let node = t.node(id).unwrap();
            let r = view.rect(*bounds);
            let focused = self.focused.as_deref() == Some(id);
            let header = network_header(r, focused, view.zoom);
            let mut hit = ui.interact(
                (if focused { header } else { r }).intersect(rect),
                ui.id().with((id, "header")),
                Sense::click_and_drag(),
            );
            for (i, edge) in borders(r).into_iter().enumerate() {
                hit = hit.union(ui.interact(
                    edge.intersect(rect),
                    ui.id().with((id, "border", i)),
                    Sense::click_and_drag(),
                ));
            }
            if hit.clicked() || hit.drag_started() {
                selection_clicked = true;
                self.selected = Some(id.clone());
            }
            if hit.double_clicked() {
                focus_request = Some(id.clone());
            }
            if hit.dragged() {
                self.move_network(id, ui.input(|i| i.pointer.delta()) / view.zoom);
            }
            if !painter.clip_rect().intersects(r) {
                continue;
            }
            let active = self.selected.as_ref() == Some(id);
            let related = scene.related(t, self.selected.as_deref(), id);
            let dim = !matches_filter(node, &filter)
                && !layout::members(t, id)
                    .iter()
                    .any(|m| t.node(m).is_some_and(|n| matches_filter(n, &filter)));
            let painter = dimmed_painter(
                &painter,
                (dim && !active) || (self.selected.is_some() && !active && !related),
            );
            let accent = scene.network_color(colors, id);
            painter.rect_filled(
                r,
                6.0,
                tint(colors.canvas, accent, if active { 0.07 } else { 0.025 }),
            );
            painter.rect_filled(
                header,
                5.0,
                tint(colors.canvas, accent, if active { 0.10 } else { 0.05 }),
            );
            // Outline after both fills so the label panel cannot cover the
            // bus's left, top, and bottom borders.
            painter.rect_stroke(
                r,
                6.0,
                Stroke::new(
                    if active { 2.0 } else { 1.0 },
                    accent.gamma_multiply(if active || related { 1.0 } else { 0.7 }),
                ),
                StrokeKind::Inside,
            );
            if node.kind == NodeKind::ExternalNetwork {
                painter.rect_stroke(
                    r.shrink(4.0),
                    4.0,
                    Stroke::new(1.0, accent.gamma_multiply(0.6)),
                    StrokeKind::Inside,
                );
            }
            let show_details = header.height() >= 28.0;
            view.text(
                &painter,
                header.shrink(4.0),
                if show_details {
                    header.left_top() + vec2(12.0, 10.0) * view.zoom
                } else {
                    header.left_center() + vec2(12.0, 0.0) * view.zoom
                },
                if show_details {
                    Align2::LEFT_TOP
                } else {
                    Align2::LEFT_CENTER
                },
                ellipsize(
                    t.short_name(&node.name),
                    header.width() - 24.0 * view.zoom,
                    (14.0 * view.zoom).max(10.0),
                ),
                FontId::proportional((14.0 * view.zoom).max(10.0)),
                accent,
            );
            let count = layout::members(t, id).len();
            let nics = t
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Nic && &e.to == id)
                .count();
            let label = format!(
                "{} · {count} VMs · {nics} NICs",
                if node.kind == NodeKind::ExternalNetwork {
                    "EXT L2"
                } else {
                    "L2"
                }
            );
            let live = node
                .resources
                .iter()
                .find_map(|id| self.live.get(id))
                .filter(|live| !live.not_deployed);
            let label = live
                .map(|live| format!("{} · {count} VMs", live.label()))
                .unwrap_or(label);
            if show_details {
                view.text(
                    &painter,
                    header.shrink(4.0),
                    header.left_bottom() + vec2(12.0, -10.0) * view.zoom,
                    Align2::LEFT_BOTTOM,
                    label,
                    FontId::monospace((9.0 * view.zoom).max(7.0)),
                    live.map(|live| live.color(colors)).unwrap_or(colors.muted),
                );
            }
            if !focused && self.node_links_visible(node) {
                painter.line_segment(
                    [
                        view.point(pos2(
                            bounds.left() + layout::HEADER_WIDTH + 12.0,
                            bounds.center().y,
                        )),
                        view.point(pos2(bounds.right() - 14.0, bounds.center().y)),
                    ],
                    Stroke::new(if active { 2.0 } else { 1.0 }, accent.gamma_multiply(0.6)),
                );
            } else if focused && scene.cards.is_empty() {
                painter.text(
                    r.center() + vec2(0.0, 20.0),
                    Align2::CENTER_CENTER,
                    "No VMs attached to this network",
                    FontId::proportional(15.0),
                    colors.muted,
                );
            }
            hit.on_hover_ui(|ui| {
                node_tooltip(ui, node);
                if let Some(live) = live {
                    ui.horizontal(|ui| crate::live::badge(ui, live.state()));
                    ui.label(&live.resource.detail);
                    ui.label(format!("Draft comparison: {}", live.difference().label()));
                }
                ui.label(format!("{count} member VMs · {nics} NIC attachments"));
                ui.label("Declared shared L2 segment · cables show manifest attachments");
                for e in t
                    .edges
                    .iter()
                    .filter(|e| e.kind == EdgeKind::Link && &e.from == id)
                {
                    if let Some(n) = t.node(&e.to) {
                        ui.label(format!("Host link: {}", n.name));
                    }
                }
                ui.label(if focused {
                    "Click to edit · double-click to focus · drag to arrange"
                } else {
                    "Click to edit · double-click to focus · drag down to add spacing"
                });
            });
        }
        if let Some((network, focus)) = self.draw_edges(ui, &painter, t, &scene, view) {
            selection_clicked = true;
            self.selected = Some(network.clone());
            if focus {
                focus_request = Some(network);
            }
        }
        self.draw_traffic(ui, &painter, t, &scene, view);
        for (id, bounds) in &scene.cards {
            let n = t.node(id).unwrap();
            let r = view.rect(*bounds);
            let hit = ui.interact(r.intersect(rect), ui.id().with(id), Sense::click_and_drag());
            if hit.clicked() || hit.drag_started() {
                selection_clicked = true;
                self.selected = Some(id.clone());
            }
            if hit.double_clicked() && is_network(n.kind) {
                focus_request = Some(id.clone());
            }
            if hit.dragged() {
                let delta = ui.input(|i| i.pointer.delta()) / view.zoom;
                let target = scene.network_owners.get(id).unwrap_or(id);
                if let Some(group) = scene
                    .groups
                    .iter()
                    .find(|group| group.members.contains(target))
                {
                    self.move_rack_group(group, &scene, delta);
                } else {
                    let positions = if self.focused.is_some() {
                        &mut self.focus_positions
                    } else {
                        &mut self.positions
                    };
                    *positions.get_mut(target).unwrap() += delta;
                }
            }
            if !painter.clip_rect().intersects(r.expand(6.0)) {
                continue;
            }
            let active = self.selected.as_ref() == Some(id);
            let related = scene.related(t, self.selected.as_deref(), id);
            let dim = !matches_filter(n, &filter);
            let painter = dimmed_painter(
                &painter,
                (dim && !active) || (self.selected.is_some() && !active && !related),
            );
            let accent = if is_network(n.kind) {
                scene.network_color(colors, id)
            } else {
                colors.node(n.kind)
            };
            if related {
                painter.rect_stroke(
                    r.expand(4.0),
                    7.0,
                    Stroke::new(1.0, colors.accent.gamma_multiply(0.7)),
                    StrokeKind::Outside,
                );
            }
            paint::draw_node(&painter, r, n.kind, accent, active, view.zoom);
            let font = (15.0 * view.zoom).max(9.0);
            view.text(
                &painter,
                r,
                r.center() + vec2(0.0, 4.0) * view.zoom,
                Align2::CENTER_CENTER,
                ellipsize(t.short_name(&n.name), r.width() - 12.0, font),
                FontId::proportional(font),
                colors.text,
            );
            let live = if matches!(
                n.kind,
                NodeKind::Machine
                    | NodeKind::Device
                    | NodeKind::Volume
                    | NodeKind::Network
                    | NodeKind::ExternalNetwork
                    | NodeKind::Image
            ) {
                n.resources
                    .iter()
                    .find_map(|id| self.live.get(id))
                    .filter(|live| !live.not_deployed)
            } else {
                None
            };
            let subtitle = live
                .map(|live| format!("{} · {}", paint::short_kind(n.kind), live.label()))
                .unwrap_or_else(|| paint::short_kind(n.kind).into());
            view.text(
                &painter,
                r,
                r.center()
                    + vec2(
                        0.0,
                        if n.kind == NodeKind::Volume {
                            20.0
                        } else {
                            27.0
                        },
                    ) * view.zoom,
                Align2::CENTER_CENTER,
                subtitle,
                FontId::monospace((9.0 * view.zoom).max(6.0)),
                live.map(|live| live.color(colors)).unwrap_or(accent),
            );
            hit.on_hover_ui(|ui| {
                node_tooltip(ui, n);
                if let Some(owner) = scene.network_owners.get(id) {
                    ui.label(format!(
                        "Declared network · one member VM: {}",
                        t.node(owner).unwrap().name
                    ));
                    ui.label("Click to inspect · double-click to focus · drag to move with its VM");
                }
                for (network, president) in &scene.presidents {
                    if president == id {
                        ui.label(format!(
                            "Layout anchor for {} (NIC-count heuristic)",
                            t.node(network).unwrap().name
                        ));
                        ui.label(
                            "Shared membership does not establish forwarding through this VM.",
                        );
                    }
                }
                if let Some(live) = live {
                    ui.separator();
                    crate::live::badge(ui, live.state());
                    ui.label(&live.resource.detail);
                    ui.label(format!("Draft comparison: {}", live.difference().label()));
                }
            });
        }
        for port in &scene.ports {
            let e = t.edges.iter().find(|e| e.id == port.edge).unwrap();
            if !self.edge_visible(e, t) {
                continue;
            }
            let n = t.node(&port.network).unwrap();
            let r = view.rect(port.rect);
            let c = scene.network_color(colors, &port.network);
            let local = self.focused.as_ref() == Some(&port.network);
            let hit = ui.interact(
                r.intersect(rect),
                ui.id().with((&port.edge, "port")),
                Sense::click(),
            );
            if hit.clicked() {
                selection_clicked = true;
                self.selected = Some(port.network.clone());
            }
            if hit.double_clicked() {
                focus_request = Some(port.network.clone());
            }
            if !painter.clip_rect().intersects(r) {
                continue;
            }
            let active = self.selected.as_ref() == Some(&port.network)
                || self.selected.as_ref() == Some(&e.from);
            let painter = dimmed_painter(&painter, self.selected.is_some() && !active);
            painter.rect(
                r,
                3.0,
                tint(colors.canvas, c, if active { 0.09 } else { 0.035 }),
                Stroke::new(1.0, c.gamma_multiply(if active { 1.0 } else { 0.65 })),
                StrokeKind::Inside,
            );
            let label = format!(
                "{} {} {}",
                e.label,
                if local { "·" } else { "→" },
                t.short_name(&n.name)
            );
            let font = (10.0 * view.zoom).max(8.0);
            view.text(
                &painter,
                r,
                r.left_center() + vec2(7.0, 0.0),
                Align2::LEFT_CENTER,
                ellipsize(&label, r.width() - 14.0, font),
                FontId::monospace(font),
                c,
            );
            hit.on_hover_ui(|ui| {
                edge_tooltip(ui, e, t);
                ui.label("Click to inspect network · double-click to focus");
            });
        }
        if t.nodes.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No resources",
                FontId::proportional(15.0),
                colors.muted,
            );
        }
        if let Some(id) = focus_request {
            self.focus(&id, t);
        }
        selection_clicked
    }

    fn node_links_visible(&self, node: &Node) -> bool {
        // Derived nodes can record just one of several owners (e.g. a shared
        // host interface). Their declared endpoint controls each connection.
        matches!(
            node.kind,
            NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
        ) || node.resources.iter().all(|id| self.links_visible(id))
    }

    fn edge_visible(&self, edge: &Edge, t: &Topology) -> bool {
        (self.show_dependencies || edge.kind != EdgeKind::Dependency)
            && [&edge.from, &edge.to]
                .iter()
                .all(|id| t.node(id).is_some_and(|node| self.node_links_visible(node)))
    }

    fn scene_edge_visible(&self, edge: &Edge, t: &Topology, scene: &Scene) -> bool {
        self.edge_visible(edge, t)
            && [&edge.from, &edge.to].iter().all(|id| {
                t.node(scene.endpoint(id))
                    .is_some_and(|node| self.node_links_visible(node))
            })
    }

    fn draw_edges(
        &self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        t: &Topology,
        scene: &Scene,
        view: View,
    ) -> Option<(String, bool)> {
        profiling::scope!("graph.edges");
        if self.focused.is_some() {
            return None;
        }
        let colors = Palette::of(ui);
        for e in t
            .edges
            .iter()
            .filter(|e| e.kind != EdgeKind::Nic && self.scene_edge_visible(e, t, scene))
        {
            let Some(path) = scene.attachment_path(t, e) else {
                continue;
            };
            let points: Vec<_> = path.into_iter().map(|q| view.point(q)).collect();
            let active = scene.edge_active(e, self.selected.as_deref());
            let p = dimmed_painter(p, self.selected.is_some() && !active);
            let network = [&e.from, &e.to]
                .into_iter()
                .find(|id| t.node(id).is_some_and(|n| is_network(n.kind)));
            let accent = if let Some(network) = network {
                scene.network_color(colors, network)
            } else if e.kind.is_relationship() {
                colors.purple
            } else {
                colors.muted
            };
            let c = accent.gamma_multiply(if active { 1.0 } else { 0.65 });
            p.add(egui::Shape::line(
                paint::rounded_cable(&points, 6.0 * view.zoom),
                Stroke::new(if active { 1.7 } else { 1.0 }, c),
            ));
            if e.kind.is_relationship() {
                let end = points[points.len() - 1];
                let d = (end - points[points.len() - 2]).normalized();
                let n = vec2(-d.y, d.x);
                p.add(egui::Shape::convex_polygon(
                    vec![end, end - d * 8.0 + n * 4.0, end - d * 8.0 - n * 4.0],
                    c,
                    Stroke::NONE,
                ));
            }
            if active {
                let longest = points
                    .windows(2)
                    .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
                    .unwrap();
                edge_label(ui, &p, e, t, longest[0].lerp(longest[1], 0.5), accent);
            }
        }
        // Draw active NICs last so their routes remain legible at crossings.
        let mut nics: Vec<_> = t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Nic && self.scene_edge_visible(e, t, scene))
            .collect();
        let active = |e: &vmctl_viz_core::Edge| scene.edge_active(e, self.selected.as_deref());
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|point| p.clip_rect().contains(*point));
        let mut hovered: Option<(f32, &Edge, egui::Response)> = None;
        let mut selection = None;
        nics.sort_by_key(|e| active(e));
        for e in nics {
            let Some(points) = scene.nic_path(e) else {
                continue;
            };
            let points: Vec<_> = points.iter().map(|q| view.point(*q)).collect();
            let active = active(e);
            let p = dimmed_painter(p, self.selected.is_some() && !active);
            let accent = scene.network_color(colors, &e.to);
            let c = accent.gamma_multiply(if active { 1.0 } else { 0.85 });
            if active {
                p.add(egui::Shape::line(
                    paint::rounded_cable(&points, 6.0 * view.zoom),
                    Stroke::new(5.0, colors.canvas),
                ));
            }
            p.add(egui::Shape::line(
                paint::rounded_cable(&points, 6.0 * view.zoom),
                Stroke::new(if active { 2.2 } else { 1.4 }, c),
            ));
            let start = points[0];
            let end = *points.last().unwrap();
            p.circle_filled(start, 2.5, c);
            p.circle_filled(
                end,
                if active { 4.5 } else { 3.2 },
                accent.gamma_multiply(if active { 1.0 } else { 0.7 }),
            );
            // Register every segment each frame: egui resolves clicks against
            // the previous frame, so creating a hit area only on hover loses
            // clicks that move onto a cable and press in the same frame.
            for (index, pair) in points.windows(2).enumerate() {
                let hit = ui.interact(
                    Rect::from_two_pos(pair[0], pair[1])
                        .expand(6.0)
                        .intersect(p.clip_rect()),
                    ui.id().with((&e.id, "cable", index)),
                    Sense::click(),
                );
                if hit.clicked() || hit.double_clicked() {
                    selection = Some((e.to.clone(), hit.double_clicked()));
                }
                if let Some(pointer) = pointer {
                    let distance = traffic::segment_distance(pointer, pair[0], pair[1]);
                    if distance <= 6.0
                        && hovered
                            .as_ref()
                            .is_none_or(|(previous, _, _)| distance < *previous)
                    {
                        hovered = Some((distance, e, hit));
                    }
                }
            }
            if active {
                edge_label(ui, &p, e, t, start + vec2(0.0, 11.0), accent);
            }
        }
        if let Some((_, edge, hit)) = hovered {
            hit.on_hover_ui(|ui| {
                edge_tooltip(ui, edge, t);
                if let Some(president) = scene.presidents.get(&edge.to).and_then(|id| t.node(id)) {
                    ui.label(format!("Layout anchor: {} (NIC-count heuristic)", president.name));
                    ui.label("This cable represents shared membership, not an observed route through the anchor.");
                }
                ui.label("Click to inspect network · double-click to focus");
            });
        }
        selection
    }
}

#[derive(Clone, Copy)]
struct View {
    zoom: f32,
    center: Pos2,
}
impl View {
    fn point(self, p: Pos2) -> Pos2 {
        self.center + p.to_vec2() * self.zoom
    }
    fn rect(self, r: Rect) -> Rect {
        Rect::from_min_max(self.point(r.min), self.point(r.max))
    }

    /// Reuse a small set of raster sizes during continuous zoom. Scaling the
    /// cached glyph geometry keeps motion smooth without rasterizing a new font
    /// atlas on every wheel frame. Half-octave buckets stay within 19% of the
    /// displayed size. Exports use zoom=1 and retain exact font sizes/metrics.
    #[allow(clippy::too_many_arguments)] // Painter-style arguments plus the label's clip bounds.
    fn text(
        self,
        painter: &egui::Painter,
        clip: Rect,
        pos: Pos2,
        anchor: Align2,
        text: impl ToString,
        mut font: FontId,
        color: Color32,
    ) {
        let clip = clip.intersect(painter.clip_rect());
        if !clip.is_positive() {
            return;
        }
        let size = font.size;
        if self.zoom != 1.0 {
            font.size = 2.0_f32.powf((size.log2() * 2.0).round() / 2.0);
        }
        let scale = size / font.size;
        let galley = painter.layout_no_wrap(text.to_string(), font, color);
        let rect = anchor.anchor_size(pos, galley.size() * scale);
        if !clip.intersects(rect) {
            return;
        }
        let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, galley, color);
        if scale != 1.0 {
            shape.transform(egui::emath::TSTransform::from_scaling(scale));
        }
        shape.pos = rect.min;
        // A different scissor rectangle breaks egui's mesh batching. Most
        // labels fit their card/header, so clipping them individually only
        // creates extra GPU submissions (and synchronous debug GL checks).
        // Include glyph overhang and pixel-rounding slack in the containment
        // test; overflowing labels still receive the exact original clip.
        if clip.contains_rect(
            shape
                .visual_bounding_rect()
                .expand(1.0 / painter.pixels_per_point()),
        ) {
            painter.add(shape);
        } else {
            painter.with_clip_rect(clip).add(shape);
        }
    }
}
fn network_header(r: Rect, focused: bool, zoom: f32) -> Rect {
    Rect::from_min_size(
        r.min,
        if focused {
            vec2(r.width(), 68.0 * zoom)
        } else {
            vec2(layout::HEADER_WIDTH * zoom, r.height())
        },
    )
}
fn borders(r: Rect) -> [Rect; 4] {
    let w = 5.0_f32.min(r.height() / 4.0);
    [
        Rect::from_min_max(r.min, pos2(r.right(), r.top() + w)),
        Rect::from_min_max(pos2(r.left(), r.bottom() - w), r.max),
        Rect::from_min_max(r.min, pos2(r.left() + w, r.bottom())),
        Rect::from_min_max(pos2(r.right() - w, r.top()), r.max),
    ]
}
fn dimmed_painter(painter: &egui::Painter, dim: bool) -> egui::Painter {
    let mut painter = painter.clone();
    if dim {
        painter.multiply_opacity(0.35);
    }
    painter
}
fn matches_filter(n: &vmctl_viz_core::Node, filter: &str) -> bool {
    filter.is_empty()
        || n.name.to_lowercase().contains(filter)
        || n.kind.label().to_lowercase().contains(filter)
}
fn ellipsize(text: &str, width: f32, font: f32) -> String {
    let count = (width / (font * 0.6)).max(3.0) as usize;
    if text.chars().count() <= count {
        text.into()
    } else {
        format!("{}…", text.chars().take(count - 1).collect::<String>())
    }
}
fn node_tooltip(ui: &mut egui::Ui, n: &vmctl_viz_core::Node) {
    ui.strong(&n.name);
    ui.label(n.kind.label());
    for f in &n.fields {
        ui.label(format!("{}: {}", f.label, f.value));
    }
    if n.resources.is_empty() {
        ui.label("Derived reference; edit attachments in the owning VM.");
    }
}
fn edge_tooltip(ui: &mut egui::Ui, e: &vmctl_viz_core::Edge, t: &Topology) {
    ui.strong(&e.label);
    ui.label(match e.kind {
        EdgeKind::Nic => "Declared NIC attachment · manifest network reference",
        EdgeKind::Link => "Declared host link · manifest network configuration",
        EdgeKind::Egress => "Declared egress · manifest network configuration",
        EdgeKind::Power => "Declared power target · manifest VM configuration",
        EdgeKind::Dependency => "Declared dependency · manifest VM configuration",
        EdgeKind::Device => "Declared device binding · manifest VM configuration",
        EdgeKind::Volume => "Declared volume attachment · manifest VM configuration",
        EdgeKind::Image => "Declared image reference · manifest VM configuration",
    });
    ui.label(format!(
        "{} → {}",
        t.node(&e.from).map(|n| n.name.as_str()).unwrap_or(&e.from),
        t.node(&e.to).map(|n| n.name.as_str()).unwrap_or(&e.to)
    ));
    for f in &e.fields {
        ui.label(format!("{}: {}", f.label, f.value));
    }
}
fn edge_label(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    e: &vmctl_viz_core::Edge,
    t: &Topology,
    at: Pos2,
    c: Color32,
) {
    let colors = Palette::of(ui);
    let galley = p.layout_no_wrap(e.label.clone(), FontId::monospace(9.0), c);
    let rect = Rect::from_center_size(at, galley.size() + vec2(6.0, 4.0));
    p.rect_filled(rect, 3.0, colors.canvas);
    p.galley(rect.min + vec2(3.0, 2.0), galley, c);
    ui.interact(
        rect.intersect(p.clip_rect()),
        ui.id().with((&e.id, "label")),
        Sense::hover(),
    )
    .on_hover_ui(|ui| edge_tooltip(ui, e, t));
}
fn draw_grid(p: &egui::Painter, r: Rect, v: View) {
    let colors = Palette::for_theme(p.ctx().theme());
    let grid = 30.0 * v.zoom.max(0.65);
    let mut x = r.left() + (v.center.x - r.left()).rem_euclid(grid);
    while x < r.right() {
        let mut y = r.top() + (v.center.y - r.top()).rem_euclid(grid);
        while y < r.bottom() {
            p.circle_filled(pos2(x, y), 0.7, colors.grid);
            y += grid;
        }
        x += grid;
    }
}
