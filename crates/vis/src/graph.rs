// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

mod buses;
pub mod export;
mod focus_set;
mod layout;
pub use focus_set::OtherNodes;
#[cfg(test)]
mod interaction_bench;
mod name_filter;
mod nic_labels;
mod paint;
mod performance;
#[cfg(test)]
mod performance_tests;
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
use std::{cell::RefCell, sync::Arc};
use vmctl_vis_core::{Edge, EdgeKind, Node, NodeKind, ResourceId, Topology};

const MIN_ZOOM: f32 = 0.001;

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
    prepared_topology: RefCell<Option<performance::PreparedTopology>>,
    visible_cache: RefCell<Option<performance::VisibleCache>>,
    sync_cache: Option<Arc<performance::SyncCache>>,
    scene_cache: RefCell<Option<performance::SceneCache>>,
    network_layout: NetworkLayout,
    group_columns: usize,
    pub(super) traffic_color_mode: TrafficColorMode,
    pub(super) vni_colors: crate::network::VniColors,
    show_all_networks: bool,
    show_dependencies: bool,
    bus_offsets: BTreeMap<String, f32>,
    pub(super) traffic: Vec<crate::network::TrafficRate>,
    traffic_lines: BTreeMap<traffic::LinkKey, traffic::TrafficLine>,
    traffic_time: Option<f64>,
    pub(super) live: BTreeMap<ResourceId, crate::live::LiveResource>,
    hidden: BTreeSet<ResourceId>,
    hidden_links: BTreeSet<ResourceId>,
    positions: BTreeMap<String, Pos2>,
    rack_memberships: Vec<BTreeSet<String>>,
    upstream_nodes: BTreeSet<String>,
    dock_footprints: BTreeMap<String, usize>,
    focus_positions: BTreeMap<String, Pos2>,
    focused: Option<String>,
    overview_camera: Option<(f32, Vec2)>,
    reveal: Option<String>,
    framing: Option<Vec<String>>,
    framed_viewport: Option<Rect>,
    pub selected: Option<String>,
    focus_set: focus_set::FocusSet,
    focus_revision: u64,
    focus_membership: RefCell<Option<focus_set::Membership>>,
    focus_set_search: String,
    pub fit: bool,
    zoom: f32,
    pan: Vec2,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            prepared_topology: Default::default(),
            visible_cache: Default::default(),
            sync_cache: None,
            scene_cache: Default::default(),
            network_layout: NetworkLayout::default(),
            group_columns: 3,
            traffic_color_mode: TrafficColorMode::default(),
            vni_colors: Default::default(),
            show_all_networks: false,
            show_dependencies: false,
            bus_offsets: BTreeMap::new(),
            traffic: Vec::new(),
            traffic_lines: BTreeMap::new(),
            traffic_time: None,
            live: BTreeMap::new(),
            hidden: BTreeSet::new(),
            hidden_links: BTreeSet::new(),
            positions: BTreeMap::new(),
            rack_memberships: Vec::new(),
            upstream_nodes: BTreeSet::new(),
            dock_footprints: BTreeMap::new(),
            focus_positions: BTreeMap::new(),
            focused: None,
            overview_camera: None,
            reveal: None,
            framing: None,
            framed_viewport: None,
            selected: None,
            focus_set: Default::default(),
            focus_revision: 0,
            focus_membership: Default::default(),
            focus_set_search: String::new(),
            fit: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Graph {
    pub(super) fn clear_traffic(&mut self) {
        self.traffic_lines.clear();
        self.traffic_time = None;
    }

    pub fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut graph = Self::default();
        if storage
            .and_then(|s| s.get_string("traffic_color_mode"))
            .as_deref()
            == Some("vni")
        {
            graph.traffic_color_mode = TrafficColorMode::Vni;
        }
        if let Some(columns) = storage
            .and_then(|s| s.get_string("group_columns"))
            .and_then(|value| value.parse::<usize>().ok())
        {
            graph.group_columns = columns.clamp(1, 12);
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
        storage.set_string("group_columns", self.group_columns.to_string());
    }

    pub fn clear_document(&mut self) {
        *self = Self {
            traffic_color_mode: self.traffic_color_mode,
            group_columns: self.group_columns,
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
            self.reflow_visibility();
        }
    }

    fn reflow_visibility(&mut self) {
        // Visibility changes reflow both views, including manually placed cards.
        self.positions.clear();
        self.focus_positions.clear();
        self.overview_camera = None;
        self.clear_traffic();
        self.fit = true;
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

    pub(crate) fn set_resources_links_visible(&mut self, ids: &[ResourceId], visible: bool) {
        for id in ids {
            self.set_links_visible(id, visible);
        }
    }

    pub fn visible_topology(&self, t: &Topology) -> Topology {
        profiling::scope!("graph.visible_topology");
        let mut visible = t.clone();
        if self.hidden.is_empty() && !self.focus_set.isolating() {
            return visible;
        }
        // Derived nodes follow their remaining connections. In particular, a host
        // interface may be shared by several networks but record only one owner.
        let derived = |n: &vmctl_vis_core::Node| {
            n.resources.is_empty()
                || matches!(
                    n.kind,
                    NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                )
        };
        visible.nodes.retain(|n| {
            !self.focus_set.hides(n)
                && (derived(n) || n.resources.iter().any(|id| self.is_visible(id)))
        });
        let ids: BTreeSet<_> = visible.nodes.iter().map(|n| n.id.as_str()).collect();
        visible
            .edges
            .retain(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()));
        let connected: BTreeSet<_> = visible
            .edges
            .iter()
            .flat_map(|e| [e.from.as_str(), e.to.as_str()])
            .collect();
        visible.nodes.retain(|n| {
            !derived(n)
                || connected.contains(n.id.as_str())
                || (!self.focus_set.inverse && self.focus_set.contains(n))
        });
        visible
    }

    pub fn remap(&mut self, old: &str, new: &str) {
        self.focus_set.remap(old, new);
        self.focus_revision = self.focus_revision.wrapping_add(1);
        *self.focus_membership.borrow_mut() = None;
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
        if !self.indexed_node(t, id).is_some_and(|n| is_network(n.kind)) {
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
            self.set_resource_visible(id, true, t);
        }
        let visible = self.cached_visible_topology_shared(&self.shared_topology(t));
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
        let node = self
            .selected
            .as_ref()
            .and_then(|id| self.indexed_node(t, id))?;
        let owner = |node: &vmctl_vis_core::Node| {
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
                .filter_map(|e| self.indexed_node(t, &e.from))
                .find_map(owner)
        })
    }

    pub fn reveal_selection(&mut self, t: &Topology) {
        self.framing = None;
        if let (Some(network), Some(selected)) = (&self.focused, &self.selected)
            && network != selected
            && !layout::members(t, network).contains(selected.as_str())
        {
            self.overview();
        }
        self.reveal = self.selected.clone();
    }

    /// Frame an explicit set in the overview without changing its layout.
    /// Retain framing across dock changes until the user moves the camera.
    pub fn frame_nodes(&mut self, nodes: Vec<String>) {
        if self.focused.is_some() {
            self.overview();
        }
        self.reveal = None;
        self.fit = false;
        self.framing = Some(nodes);
        self.framed_viewport = None;
    }

    pub fn controls(
        &mut self,
        ui: &mut egui::Ui,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
    ) {
        self.sync(t, nic_counts);
        let colors = Palette::of(ui);
        if let Some(id) = self.focused.clone() {
            if ui.button("← All topology").clicked() {
                self.overview();
            }
            if let Some(n) = self.indexed_node(t, &id) {
                ui.colored_label(colors.accent, format!("Network: {}", t.short_name(&n.name)));
            }
        } else {
            let network = self
                .selected
                .as_ref()
                .and_then(|id| self.indexed_node(t, id))
                .filter(|n| is_network(n.kind));
            if ui
                .add_enabled(network.is_some(), egui::Button::new("Focus network"))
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
            });
        self.set_network_layout(layout);
        let mut group_columns = self.group_columns;
        let label = "Group columns";
        let label_width = ui
            .painter()
            .layout_no_wrap(
                label.into(),
                egui::TextStyle::Body.resolve(ui.style()),
                Palette::of(ui).text,
            )
            .size()
            .x;
        let control_height = ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y,
        );
        ui.allocate_ui_with_layout(
            vec2(
                label_width + ui.spacing().item_spacing.x + ui.spacing().interact_size.x,
                control_height,
            ),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(egui::Label::new(label).wrap_mode(egui::TextWrapMode::Extend));
                ui.add(egui::DragValue::new(&mut group_columns).range(1..=12));
            },
        );
        self.set_group_columns(group_columns);
        if layout == NetworkLayout::Buses && self.focused.is_none() {
            let mut show_all = self.show_all_networks;
            ui.checkbox(&mut show_all, "Show all networks");
            self.set_show_all_networks(show_all);
        }
        ui.checkbox(&mut self.show_dependencies, "Show depends on");
    }

    fn set_show_all_networks(&mut self, show_all: bool) {
        if self.show_all_networks != show_all {
            self.show_all_networks = show_all;
            self.traffic_lines.clear();
            self.overview_camera = None;
            self.fit = true;
        }
    }

    fn set_group_columns(&mut self, columns: usize) {
        let columns = columns.clamp(1, 12);
        if self.group_columns != columns {
            self.group_columns = columns;
            self.reflow_visibility();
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

    fn sync(&mut self, t: &Topology, nic_counts: &BTreeMap<String, usize>) {
        profiling::scope!("graph.sync");
        // Selection is public and does not affect layout. Prune it even when
        // the layout snapshot is unchanged.
        if self
            .selected
            .as_ref()
            .is_some_and(|id| self.indexed_node(t, id).is_none())
        {
            self.selected = None;
        }
        if self
            .sync_cache
            .as_ref()
            .is_some_and(|cache| cache.matches(self, t, nic_counts))
        {
            return;
        }
        profiling::scope!("graph.sync.rebuild");
        let lookups = self.topology_lookups(t);
        self.bus_offsets.retain(|id, _| {
            lookups
                .snapshot_node(t, id)
                .is_some_and(|n| is_network(n.kind))
        });
        if !self
            .sync_cache
            .as_ref()
            .is_some_and(|cache| cache.inputs_match(t, nic_counts))
        {
            let memberships: Vec<_> = layout::rack_memberships(t)
                .into_iter()
                .filter(|members| members.len() > 1)
                .collect();
            let upstream = layout::upstream_nodes(t, &layout::presidents(t, nic_counts));
            // A host that gains a dock, or outgrows a standard card, needs room
            // that only a fresh placement makes.
            let footprints = layout::dock_footprints(t);
            if self.rack_memberships != memberships
                || self.upstream_nodes != upstream
                || self.dock_footprints != footprints
            {
                self.fit |= !self.positions.is_empty();
                self.positions.clear();
                self.rack_memberships = memberships;
                self.upstream_nodes = upstream;
                self.dock_footprints = footprints;
            }
        }
        let overview_constraints = self
            .sync_cache
            .as_ref()
            .and_then(|cache| cache.overview_constraints(t, nic_counts, self.group_columns))
            .filter(|constraints| constraints.sync_existing(&mut self.positions))
            .unwrap_or_else(|| {
                Arc::new(layout::sync_overview(
                    t,
                    nic_counts,
                    &mut self.positions,
                    self.group_columns,
                ))
            });
        if self.focused.as_ref().is_some_and(|id| {
            !lookups
                .snapshot_node(t, id)
                .is_some_and(|n| is_network(n.kind))
        }) {
            self.overview();
            self.fit = true;
        }
        if let Some(id) = &self.focused {
            layout::sync_focus(t, nic_counts, id, &mut self.focus_positions);
        }
        self.sync_cache = Some(Arc::new(performance::SyncCache::new(
            self,
            t,
            nic_counts,
            overview_constraints,
        )));
    }

    fn scene(&self, t: &Topology, nic_counts: &BTreeMap<String, usize>) -> Arc<Scene> {
        profiling::scope!("graph.scene");
        // Bus construction queries active networks before painting. Prepare
        // regex membership against the current filtered snapshot first.
        self.prepare_focus_membership(t);
        if let Some(cache) = self.scene_cache.borrow().as_ref()
            && cache.matches(self, t, nic_counts)
        {
            return Arc::clone(&cache.scene);
        }
        profiling::scope!("graph.scene.rebuild");
        let scene = if let Some(id) = &self.focused {
            Scene::focused(t, id, &self.focus_positions)
        } else {
            match self.network_layout {
                NetworkLayout::Compact => Scene::overview(t, nic_counts, &self.positions),
                NetworkLayout::Buses => {
                    // scene() validated this membership against t above. Use
                    // it directly during construction, including owned clones
                    // which cannot share the cache's allocation identity.
                    let membership = self.focus_membership.borrow();
                    Scene::buses(t, nic_counts, &self.positions, &self.bus_offsets, |id| {
                        self.show_all_networks
                            || (!self.focus_set.inverse
                                && self.focus_set.active()
                                && membership.as_ref().is_some_and(|set| set.contains(id)))
                    })
                }
            }
        };
        let scene = Arc::new(scene);
        *self.scene_cache.borrow_mut() = Some(performance::SceneCache::new(
            self,
            t,
            nic_counts,
            Arc::clone(&scene),
        ));
        scene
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
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        filter: &str,
    ) -> bool {
        self.show_canvas(ui, t, nic_counts, filter, true)
    }

    fn frame_bounds(&mut self, viewport: Rect, bounds: Rect, max_zoom: f32) {
        if bounds.is_finite() {
            self.zoom = (viewport.width() / bounds.width())
                .min(viewport.height() / bounds.height())
                .clamp(MIN_ZOOM, max_zoom);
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

    fn show_canvas(
        &mut self,
        ui: &mut egui::Ui,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        filter: &str,
        grid: bool,
    ) -> bool {
        profiling::scope!("graph.canvas");
        let colors = Palette::of(ui);
        self.sync(t, nic_counts);
        let scene = self.scene(t, nic_counts);
        let (lookups, edge_visibility) = {
            let cache = self.scene_cache.borrow();
            let cache = cache.as_ref().unwrap();
            (Arc::clone(cache.lookups()), cache.edge_visibility(self))
        };
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = response.rect;
        if !rect.is_positive() {
            return false;
        }
        if self.fit {
            if self.framed_viewport.is_some() {
                self.framing = None;
            }
            self.frame_bounds(rect, scene.bounds().expand(80.0), 1.4);
            self.fit = false;
        }
        if let Some(id) = self.reveal.take()
            && let Some(bounds) = scene.rect(&id)
        {
            self.frame_bounds(rect, bounds.expand(60.0), 1.4);
        }
        if let Some(nodes) = &self.framing
            && self.framed_viewport != Some(rect)
        {
            let bounds = if nodes.is_empty() {
                scene.bounds()
            } else {
                nodes
                    .iter()
                    .filter_map(|id| scene.rect(id))
                    .fold(Rect::NOTHING, |bounds, node| bounds.union(node))
            };
            self.frame_bounds(rect, bounds.expand(60.0), 2.0);
            self.framed_viewport = Some(rect);
        }
        let mut selection_clicked = response.clicked();
        if response.dragged() {
            self.framing = None;
            self.pan += ui.input(|i| i.pointer.delta());
        }
        if response.clicked() {
            self.selected = None;
        }
        if response.contains_pointer() {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            if delta != 0.0 {
                self.framing = None;
                let old = self.zoom;
                self.zoom = (self.zoom * (delta * 0.002).exp()).clamp(MIN_ZOOM, 30.0);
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
        let additive = ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
        let dragged = ui.ctx().dragged_id();
        let mut focus_request = None;
        {
            profiling::scope!("graph.paint.groups");
            for group in &scene.groups {
                let r = view.rect(group.bounds);
                let header = Rect::from_min_size(r.min, vec2(r.width(), 26.0 * view.zoom));
                let id = ui.id().with((&group.label, "rack-group"));
                if !painter.clip_rect().intersects(r) && dragged != Some(id) {
                    continue;
                }
                let hit = ui.interact(header.intersect(rect), id, Sense::click_and_drag());
                if hit.dragged() {
                    self.move_rack_group(
                        group,
                        &scene,
                        ui.input(|i| i.pointer.delta()) / view.zoom,
                    );
                }
                if !painter.clip_rect().intersects(r) {
                    continue;
                }
                let active = group.members.iter().any(|id| self.node_active(id, t));
                let painter = dimmed_painter(&painter, self.focus_set.active() && !active);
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
        {
            profiling::scope!("graph.paint.networks");
            for (id, bounds) in &scene.bands {
                let node = lookups.node(t, id).unwrap();
                let r = view.rect(*bounds);
                let header_id = ui.id().with((id, "header"));
                let border_ids = [0usize, 1, 2, 3].map(|i| ui.id().with((id, "border", i)));
                if !painter.clip_rect().intersects(r)
                    && !dragged.is_some_and(|id| id == header_id || border_ids.contains(&id))
                {
                    continue;
                }
                let focused = self.focused.as_deref() == Some(id);
                let header = network_header(r, focused, view.zoom);
                let mut hit = ui.interact(
                    (if focused { header } else { r }).intersect(rect),
                    header_id,
                    Sense::click_and_drag(),
                );
                for (i, edge) in borders(r).into_iter().enumerate() {
                    hit = hit.union(ui.interact(
                        edge.intersect(rect),
                        border_ids[i],
                        Sense::click_and_drag(),
                    ));
                }
                if hit.clicked() || hit.drag_started() {
                    selection_clicked = true;
                    self.click_node(id, additive, t);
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
                let active = self.node_active(id, t);
                let related = self.node_related(t, &scene, id);
                let members = lookups.network_members.get(id);
                let dim = !matches_filter(node, &filter)
                    && !members.into_iter().flatten().any(|m| {
                        lookups
                            .node(t, m)
                            .is_some_and(|n| matches_filter(n, &filter))
                    });
                let painter = dimmed_painter(
                    &painter,
                    (dim && !active) || (self.highlighting() && !active && !related),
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
                let count = members.map_or(0, BTreeSet::len);
                let nics = lookups.network_nics.get(id).copied().unwrap_or(0);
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
            }
        }
        if let Some((network, focus)) =
            self.draw_edges(ui, &painter, t, &scene, &edge_visibility, view)
        {
            selection_clicked = true;
            self.click_node(&network, additive, t);
            if focus {
                focus_request = Some(network);
            }
        }
        let seam_traffic = self.draw_traffic(ui, &painter, t, &scene, view);
        {
            profiling::scope!("graph.paint.cards");
            // Docked devices and bars paint after their hosts: each tab
            // overlaps its host.
            let docked = |(id, _): &(&String, &Rect)| {
                scene.docks.contains_key(*id) || scene.bars.contains_key(*id)
            };
            for (id, bounds) in scene
                .cards
                .iter()
                .filter(|card| !docked(card))
                .chain(scene.cards.iter().filter(docked))
            {
                let resource = id.as_str();
                let n = lookups.node(t, resource).unwrap();
                let r = view.rect(*bounds);
                let interaction_id = ui.id().with(id);
                if !painter.clip_rect().intersects(r.expand(6.0)) && dragged != Some(interaction_id)
                {
                    continue;
                }
                let hit = ui.interact(r.intersect(rect), interaction_id, Sense::click_and_drag());
                if hit.clicked() || hit.drag_started() {
                    selection_clicked = true;
                    self.click_node(resource, additive, t);
                }
                if hit.double_clicked() && is_network(n.kind) {
                    focus_request = Some(resource.to_owned());
                }
                if hit.dragged() {
                    let delta = ui.input(|i| i.pointer.delta()) / view.zoom;
                    let target = scene
                        .network_owners
                        .get(resource)
                        .map_or(resource, String::as_str);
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
                        if let Some(position) = positions.get_mut(target) {
                            *position += delta;
                        }
                    }
                }
                if !painter.clip_rect().intersects(r.expand(6.0)) {
                    continue;
                }
                let active = self.node_active(resource, t);
                let related = self.node_related(t, &scene, resource);
                let dim = !matches_filter(n, &filter);
                let painter = dimmed_painter(
                    &painter,
                    (dim && !active) || (self.highlighting() && !active && !related),
                );
                let accent = if is_network(n.kind) {
                    scene.network_color(colors, resource)
                } else {
                    colors.node(n.kind)
                };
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
                let subtitle_color = live.map(|live| live.color(colors)).unwrap_or(accent);
                if let Some(bar) = scene.bars.get(id) {
                    // One cell over each machine bound to the device.
                    let hosts: Vec<_> = bar
                        .hosts
                        .iter()
                        .map(|(host, ports)| (view.rect(scene.cards[host]), ports.as_str()))
                        .collect();
                    let cells: Vec<_> = hosts
                        .iter()
                        .map(|(card, ports)| (card.left(), card.right(), *ports))
                        .collect();
                    // The bar reaches down to each machine nothing else covers.
                    let feet: Vec<_> = hosts
                        .iter()
                        .zip(&bar.feet)
                        .filter(|(_, foot)| **foot)
                        .map(|((card, _), _)| (card.left(), card.right(), card.top()))
                        .collect();
                    paint::draw_bar(&painter, r, &feet, bar.level, accent, active, view.zoom);
                    if related {
                        painter.rect_stroke(
                            r.shrink((2.0 * view.zoom).clamp(1.0, 3.0)),
                            2.0,
                            Stroke::new(1.0, colors.accent.gamma_multiply(0.7)),
                            StrokeKind::Inside,
                        );
                    }
                    let pad = 8.0 * view.zoom;
                    let font = (14.0 * view.zoom).min(r.height() * 0.6);
                    let note = FontId::monospace((9.0 * view.zoom).max(6.0));
                    let unit = note.size * 0.6;
                    // The name at the left end; each machine's ports over it.
                    for (index, (left, right, ports)) in cells.into_iter().enumerate() {
                        let cell = Rect::from_min_max(pos2(left, r.top()), pos2(right, r.bottom()));
                        let room = cell.width() - 2.0 * pad;
                        let ports = ellipsize(
                            ports,
                            if index == 0 { room * 0.45 } else { room },
                            note.size,
                        );
                        if index == 0 {
                            // The name keeps the room its glyphs need, not a
                            // monospace estimate of it.
                            let room = room - (ports.chars().count() + 1) as f32 * unit;
                            view.text(
                                &painter,
                                cell,
                                cell.left_center() + vec2(pad, 0.0),
                                Align2::LEFT_CENTER,
                                ellipsize(t.short_name(&n.name), room / 0.55 * 0.6, font),
                                FontId::proportional(font),
                                colors.text,
                            );
                        }
                        view.text(
                            &painter,
                            cell,
                            cell.right_center() - vec2(pad, 0.0),
                            Align2::RIGHT_CENTER,
                            ports,
                            note.clone(),
                            colors.muted,
                        );
                    }
                    continue;
                }
                if let Some(host) = scene.docks.get(id) {
                    let index = scene
                        .docks
                        .iter()
                        .filter(|(device, owner)| {
                            *owner == host && scene.cards[*device].top() < scene.cards[id].top()
                        })
                        .count();
                    paint::draw_docked_device(
                        &painter,
                        r,
                        accent,
                        active,
                        index % 2 == 1,
                        view.zoom,
                    );
                    if related {
                        // The ring sits inside the piece: its neighbours are flush.
                        // It closes in on the edge as the piece shrinks, clear of the name.
                        painter.rect_stroke(
                            r.shrink((2.0 * view.zoom).clamp(1.0, 3.0)),
                            2.0,
                            Stroke::new(1.0, colors.accent.gamma_multiply(0.7)),
                            StrokeKind::Inside,
                        );
                    }
                    // Only a full-height piece has room for the kind and state.
                    let detailed = r.height() >= 60.0 * view.zoom;
                    let name = t.short_name(&n.name);
                    let font = (15.0 * view.zoom).min(r.height() * 0.6);
                    let note = FontId::monospace((9.0 * view.zoom).max(6.0));
                    let unit = note.size * 0.6;
                    // A shared device docked here names the ports its hosts
                    // bind and counts those hosts.
                    let shared = scene
                        .shared(id)
                        .map(|(ports, hosts)| (ports, format!("×{hosts}")));
                    let mut rows = vec![(name.to_owned(), FontId::proportional(font), colors.text)];
                    match shared {
                        // A slim piece has one line: the name, then the note.
                        // The name keeps as much room as an unshared piece gives it.
                        Some((ports, count)) if r.height() < 38.0 * view.zoom => {
                            let pad = 8.0 * view.zoom;
                            let glyph = font * 0.55;
                            let most =
                                r.width() - 2.0 * pad - (count.chars().count() + 1) as f32 * unit;
                            let fits = ((most / glyph).max(3.0)) as usize;
                            let name = if name.chars().count() <= fits {
                                name.to_owned()
                            } else {
                                format!("{}…", name.chars().take(fits - 1).collect::<String>())
                            };
                            let room = most - unit - name.chars().count() as f32 * glyph;
                            let tag = if room >= 3.0 * unit {
                                format!("{} {count}", ellipsize(ports, room, note.size))
                            } else {
                                count
                            };
                            let name_right =
                                r.right() - pad - (tag.chars().count() + 1) as f32 * unit;
                            view.text(
                                &painter,
                                r,
                                pos2((r.left() + pad + name_right) / 2.0, r.center().y),
                                Align2::CENTER_CENTER,
                                name,
                                FontId::proportional(font),
                                colors.text,
                            );
                            view.text(
                                &painter,
                                r,
                                r.right_center() - vec2(pad, 0.0),
                                Align2::RIGHT_CENTER,
                                tag,
                                note,
                                colors.muted,
                            );
                            continue;
                        }
                        Some((ports, count)) => {
                            let room = r.width() - 16.0 * view.zoom - count.len() as f32 * unit;
                            rows.push((
                                format!("{} {count}", ellipsize(ports, room, note.size)),
                                note.clone(),
                                colors.muted,
                            ));
                        }
                        None => {}
                    }
                    if detailed {
                        rows.push((subtitle, note, subtitle_color));
                    }
                    rows[0].0 = ellipsize(name, r.width() - 12.0, font);
                    // Center the lines as a block: the name, then smaller notes.
                    let pitch = 18.0 * view.zoom;
                    let first = -(rows.len() as f32 - 1.0) / 2.0 * pitch
                        - if rows.len() > 1 { 2.0 * view.zoom } else { 0.0 };
                    for (index, (text, font, color)) in rows.into_iter().enumerate() {
                        view.text(
                            &painter,
                            r,
                            r.center() + vec2(0.0, first + index as f32 * pitch),
                            Align2::CENTER_CENTER,
                            text,
                            font,
                            color,
                        );
                    }
                    continue;
                }
                if related {
                    painter.rect_stroke(
                        r.expand(4.0),
                        7.0,
                        Stroke::new(1.0, colors.accent.gamma_multiply(0.7)),
                        StrokeKind::Outside,
                    );
                }
                paint::draw_node(&painter, r, n.kind, accent, active, view.zoom);
                // A host grown by its dock keeps its title where a standard card has it.
                let center = if r.height() > (layout::CARD_SIZE.y + 1.0) * view.zoom {
                    pos2(
                        r.center().x,
                        r.top() + layout::CARD_SIZE.y / 2.0 * view.zoom,
                    )
                } else {
                    r.center()
                };
                let font = (15.0 * view.zoom).max(9.0);
                view.text(
                    &painter,
                    r,
                    center + vec2(0.0, 4.0) * view.zoom,
                    Align2::CENTER_CENTER,
                    ellipsize(t.short_name(&n.name), r.width() - 12.0, font),
                    FontId::proportional(font),
                    colors.text,
                );
                view.text(
                    &painter,
                    r,
                    center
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
                    subtitle_color,
                );
                // A machine bound to a shared device docked in another
                // machine names that device and the ports it binds there.
                if let Some((device, ports)) = scene.tags(resource).first() {
                    let name = lookups
                        .node(t, device)
                        .map_or(device.as_str(), |device| t.short_name(&device.name));
                    let note = FontId::monospace((8.0 * view.zoom).max(6.0));
                    let more = match scene.tags(resource).len() - 1 {
                        0 => String::new(),
                        more => format!(" +{more}"),
                    };
                    // The icon keeps the middle of the card's top.
                    let room =
                        r.width() / 2.0 - 36.0 * view.zoom - more.len() as f32 * note.size * 0.6;
                    view.text(
                        &painter,
                        r,
                        r.left_top() + vec2(8.0, 7.0) * view.zoom,
                        Align2::LEFT_TOP,
                        format!(
                            "{}{more}",
                            ellipsize(&format!("{name} {ports}"), room, note.size)
                        ),
                        note,
                        colors.node(NodeKind::Device),
                    );
                }
            }
        }
        // A shared device whose hosts stand on different rows docks into one
        // of them. Highlighting it shows the links to its other hosts; at
        // rest they add no lines.
        for device in scene
            .shared_devices()
            .filter(|device| self.node_active(device, t))
        {
            for (_, tie) in scene.ties(device) {
                let points: Vec<_> = tie.iter().map(|point| view.point(*point)).collect();
                painter.extend(egui::Shape::dashed_line(
                    &points,
                    Stroke::new(1.5, colors.node(NodeKind::Device)),
                    5.0,
                    4.0,
                ));
            }
        }
        // Traffic through a docked binding crosses the seam on top of both cards.
        painter.extend(seam_traffic);
        {
            profiling::scope!("graph.paint.ports");
            for port in &scene.ports {
                let r = view.rect(port.rect);
                if !painter.clip_rect().intersects(r) {
                    continue;
                }
                let e = lookups.edge(t, &port.edge).unwrap();
                if !self.edge_visible(e, t) {
                    continue;
                }
                let n = lookups.node(t, &port.network).unwrap();
                let c = scene.network_color(colors, &port.network);
                let local = self.focused.as_ref() == Some(&port.network);
                let hit = ui.interact(
                    r.intersect(rect),
                    ui.id().with((&port.edge, "port")),
                    Sense::click(),
                );
                if hit.clicked() {
                    selection_clicked = true;
                    self.click_node(&port.network, additive, t);
                }
                if hit.double_clicked() {
                    focus_request = Some(port.network.clone());
                }
                if !painter.clip_rect().intersects(r) {
                    continue;
                }
                let active = self.edge_active(&scene, e, t);
                let painter = dimmed_painter(&painter, self.highlighting() && !active);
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
                hit.on_hover_ui(|ui| edge_tooltip(ui, e, t));
            }
        }
        self.draw_nic_labels(ui, &painter, t, &scene, &edge_visibility, view);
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
            && [&edge.from, &edge.to].iter().all(|id| {
                self.indexed_node(t, id)
                    .is_some_and(|node| self.node_links_visible(node))
            })
    }

    fn scene_edge_visible(&self, edge: &Edge, t: &Topology, scene: &Scene) -> bool {
        self.edge_visible(edge, t)
            && [&edge.from, &edge.to].iter().all(|id| {
                self.indexed_node(t, scene.endpoint(id))
                    .is_some_and(|node| self.node_links_visible(node))
            })
    }

    fn draw_edges(
        &self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        t: &Topology,
        scene: &Scene,
        edge_visibility: &[bool],
        view: View,
    ) -> Option<(String, bool)> {
        profiling::scope!("graph.edges");
        if self.focused.is_some() {
            return None;
        }
        let colors = Palette::of(ui);
        {
            profiling::scope!("graph.edges.attachments");
            for (e, _) in t
                .edges
                .iter()
                .zip(edge_visibility)
                .filter(|(e, visible)| e.kind != EdgeKind::Nic && **visible)
            {
                let Some(path) = scene.attachment_points(e) else {
                    continue;
                };
                let active = self.edge_active(scene, e, t);
                if !view.path_intersects(path, p.clip_rect(), 12.0) {
                    if active {
                        let longest = path
                            .windows(2)
                            .max_by(|a, b| {
                                a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1]))
                            })
                            .unwrap();
                        let network = [&e.from, &e.to].into_iter().find(|id| {
                            self.indexed_node(t, id)
                                .is_some_and(|node| is_network(node.kind))
                        });
                        let accent = network.map(|id| scene.network_color(colors, id)).unwrap_or(
                            if e.kind.is_relationship() {
                                colors.purple
                            } else {
                                colors.muted
                            },
                        );
                        edge_label(
                            ui,
                            p,
                            e,
                            t,
                            view.point(longest[0].lerp(longest[1], 0.5)),
                            accent,
                        );
                    }
                    continue;
                }
                let points: Vec<_> = path.iter().map(|q| view.point(*q)).collect();
                let p = dimmed_painter(p, self.highlighting() && !active);
                let network = [&e.from, &e.to]
                    .into_iter()
                    .find(|id| self.indexed_node(t, id).is_some_and(|n| is_network(n.kind)));
                let accent = if let Some(network) = network {
                    scene.network_color(colors, network)
                } else if e.kind.is_relationship() {
                    colors.purple
                } else {
                    colors.muted
                };
                let c = accent.gamma_multiply(if active { 1.0 } else { 0.65 });
                paint::draw_cable(
                    &p,
                    paint::rounded_cable(&points, 6.0 * view.zoom),
                    Stroke::new(if active { 1.7 } else { 1.0 }, c),
                    None,
                );
                if e.kind.is_relationship() {
                    let end = points[points.len() - 1];
                    let d = (end - points[points.len() - 2]).normalized();
                    let n = vec2(-d.y, d.x);
                    if p.clip_rect().expand(10.0).contains(end) {
                        p.add(egui::Shape::convex_polygon(
                            vec![end, end - d * 8.0 + n * 4.0, end - d * 8.0 - n * 4.0],
                            c,
                            Stroke::NONE,
                        ));
                    }
                }
                if active {
                    let longest = points
                        .windows(2)
                        .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
                        .unwrap();
                    edge_label(ui, &p, e, t, longest[0].lerp(longest[1], 0.5), accent);
                }
            }
        }
        profiling::scope!("graph.edges.nics");
        // Draw active NICs last so their routes remain legible at crossings.
        let (inactive, active_nics): (Vec<_>, Vec<_>) = t
            .edges
            .iter()
            .zip(edge_visibility)
            .filter(|(e, visible)| e.kind == EdgeKind::Nic && **visible)
            .map(|(edge, _)| (edge, self.edge_active(scene, edge, t)))
            .partition(|(_, active)| !active);
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|point| p.clip_rect().contains(*point));
        let mut hovered: Option<(f32, &Edge, egui::Response)> = None;
        let mut selection = None;
        for (e, active) in inactive.into_iter().chain(active_nics) {
            let Some(points) = scene.nic_path(e) else {
                continue;
            };
            if !view.path_intersects(points, p.clip_rect(), 6.0) {
                continue;
            }
            let points: Vec<_> = points.iter().map(|q| view.point(*q)).collect();
            let p = dimmed_painter(p, self.highlighting() && !active);
            let accent = scene.network_color(colors, &e.to);
            let c = accent.gamma_multiply(if active { 1.0 } else { 0.85 });
            paint::draw_cable(
                &p,
                paint::rounded_cable(&points, 6.0 * view.zoom),
                Stroke::new(if active { 2.2 } else { 1.4 }, c),
                active.then(|| Stroke::new(5.0, colors.canvas)),
            );
            let start = points[0];
            let end = *points.last().unwrap();
            if p.clip_rect().expand(3.5).contains(start) {
                p.circle_filled(start, 2.5, c);
            }
            if p.clip_rect().expand(5.5).contains(end) {
                p.circle_filled(
                    end,
                    if active { 4.5 } else { 3.2 },
                    accent.gamma_multiply(if active { 1.0 } else { 0.7 }),
                );
            }
            // Register every visible segment each frame: egui resolves clicks
            // against the previous frame, so creating hit areas only on hover
            // loses clicks that move onto a cable and press in the same frame.
            for (index, pair) in points.windows(2).enumerate() {
                let bounds = Rect::from_two_pos(pair[0], pair[1]).expand(6.0);
                if !bounds.intersects(p.clip_rect()) {
                    continue;
                }
                let hit = ui.interact(
                    bounds.intersect(p.clip_rect()),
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
        }
        if let Some((_, edge, hit)) = hovered {
            hit.on_hover_ui(|ui| edge_tooltip(ui, edge, t));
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
    fn path_intersects(self, path: &[Pos2], clip: Rect, margin: f32) -> bool {
        // Include rounded corners as well as stroke/click widths. Checking
        // individual segments avoids retaining routes that merely surround the
        // viewport with their bounding box.
        let clip = clip.expand(margin + 6.0 * self.zoom);
        path.windows(2).any(|pair| {
            clip.intersects(Rect::from_two_pos(self.point(pair[0]), self.point(pair[1])))
        })
    }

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
        // Subpixel labels cannot convey text, but each distinct scissor still
        // splits a GPU batch. Skip them before formatting or rasterizing glyphs.
        let min_label_size = 2.0 / painter.pixels_per_point();
        if !clip.is_positive() || clip.width() < min_label_size || clip.height() < min_label_size {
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
fn matches_filter(n: &vmctl_vis_core::Node, filter: &str) -> bool {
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
fn edge_tooltip(ui: &mut egui::Ui, e: &vmctl_vis_core::Edge, t: &Topology) {
    ui.strong(&e.label);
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
    e: &vmctl_vis_core::Edge,
    t: &Topology,
    at: Pos2,
    c: Color32,
) {
    let colors = Palette::of(ui);
    let galley = p.layout_no_wrap(e.label.clone(), FontId::monospace(9.0), c);
    let rect = Rect::from_center_size(at, galley.size() + vec2(6.0, 4.0));
    if !rect.intersects(p.clip_rect()) {
        return;
    }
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
