// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use anyhow::{Result, anyhow};
use std::collections::HashSet;

#[cfg(test)]
std::thread_local! {
    static REGEX_LOOKUP_FALLBACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone)]
pub(super) struct Membership {
    source: Arc<Topology>,
    revision: u64,
    nodes: HashSet<String>,
}

impl Membership {
    pub(super) fn contains(&self, id: &str) -> bool {
        self.nodes.contains(id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherNodes {
    #[default]
    Dim,
    Hide,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct FocusSet {
    nodes: BTreeSet<String>,
    others: OtherNodes,
    pub(super) inverse: bool,
    names: name_filter::NameFilter,
    excluded: BTreeSet<String>,
}

impl FocusSet {
    pub(super) fn view_eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes
            && self.excluded == other.excluded
            && self.names.expression() == other.names.expression()
            && self.others == other.others
            && self.inverse == other.inverse
    }

    pub(super) fn active(&self) -> bool {
        !self.nodes.is_empty() || self.names.active()
    }

    fn matches(&self, node: &Node) -> bool {
        !self.excluded.contains(&node.id)
            && (self.nodes.contains(&node.id) || self.names.matches(node))
    }

    pub(super) fn contains(&self, node: &Node) -> bool {
        self.active() && (self.matches(node) != self.inverse)
    }

    fn contains_exact_id(&self, id: &str) -> bool {
        self.active() && (self.nodes.contains(id) != self.inverse)
    }

    pub(super) fn hides(&self, node: &Node) -> bool {
        self.isolating() && !self.contains(node)
    }

    pub(super) fn isolating(&self) -> bool {
        self.active() && self.others == OtherNodes::Hide
    }

    fn set_checked(&mut self, node: &Node, checked: bool) {
        if checked {
            self.excluded.remove(&node.id);
            self.nodes.insert(node.id.clone());
        } else {
            self.nodes.remove(&node.id);
            if self.names.matches(node) {
                self.excluded.insert(node.id.clone());
            }
        }
    }

    fn set_pattern(&mut self, pattern: String) {
        if self.names.set_pattern(pattern) {
            self.excluded.clear();
        }
    }

    pub(super) fn remap(&mut self, old: &str, new: &str) {
        for nodes in [&mut self.nodes, &mut self.excluded] {
            if nodes.remove(old) {
                nodes.insert(new.into());
            }
        }
    }
}

impl Graph {
    pub(super) fn prepare_focus_membership(&self, t: &Topology) {
        if !self.focus_set.active() {
            return;
        }
        let mut cache = self.focus_membership.borrow_mut();
        if cache.as_ref().is_some_and(|cache| {
            cache.revision == self.focus_revision
                && (self.represents_topology(&cache.source, t) || cache.source.as_ref() == t)
        }) {
            return;
        }
        profiling::scope!("graph.focus_set.membership");
        *cache = Some(Membership {
            source: self.shared_topology(t),
            revision: self.focus_revision,
            nodes: t
                .nodes
                .iter()
                .filter(|node| self.focus_set.contains(node))
                .map(|node| node.id.clone())
                .collect(),
        });
    }

    /// An exact induced subgraph: callers include connecting network/device
    /// resources explicitly. Never infer a request path from shared attachments.
    pub fn select_resources(
        &mut self,
        resources: &[ResourceId],
        others: OtherNodes,
        inverse: bool,
        t: &Topology,
    ) -> Result<()> {
        let mut resource_nodes = BTreeMap::new();
        for node in &t.nodes {
            for resource in &node.resources {
                // Match the former first-node scan for derived/shared owners.
                resource_nodes.entry(resource).or_insert(&node.id);
            }
        }
        let nodes = resources
            .iter()
            .map(|id| {
                resource_nodes
                    .get(id)
                    .map(|node| (*node).clone())
                    .ok_or_else(|| anyhow!("graph node not found: {}", id.name))
            })
            .collect::<Result<BTreeSet<_>>>()?;
        // Resolve the entire request before changing any view state.
        let set = FocusSet {
            nodes,
            others,
            inverse,
            ..Default::default()
        };
        // Excluding resources must preserve existing manual visibility choices.
        if !inverse {
            for id in resources {
                self.set_visible(id, true);
            }
        }
        self.selected = None;
        self.set_focus_set(set);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn hide_names(&mut self, pattern: String) {
        let mut set = self.focus_set.clone();
        set.inverse = true;
        set.others = OtherNodes::Hide;
        set.set_pattern(pattern);
        self.set_focus_set(set);
    }

    #[cfg(test)]
    pub(super) fn select_names(&mut self, pattern: &str, others: OtherNodes, inverse: bool) {
        let mut set = FocusSet {
            others,
            inverse,
            ..Default::default()
        };
        set.set_pattern(pattern.into());
        self.set_focus_set(set);
    }

    pub fn clear_focus_set(&mut self) {
        self.set_focus_set(FocusSet::default());
    }

    fn set_focus_set(&mut self, set: FocusSet) {
        if self.focus_set == set {
            return;
        }
        let view_changed = !self.focus_set.view_eq(&set);
        let reflow = self.focus_set.isolating() || set.isolating();
        self.focus_set = set;
        if !view_changed {
            return;
        }
        self.focus_revision = self.focus_revision.wrapping_add(1);
        *self.focus_membership.borrow_mut() = None;
        if self.focused.is_some() {
            self.overview();
        }
        self.reveal = None;
        if reflow {
            self.framing = None;
            self.framed_viewport = None;
            self.reflow_visibility();
        }
    }

    pub(super) fn highlighting(&self) -> bool {
        self.focus_set.active() || self.selected.is_some()
    }

    pub(super) fn node_active(&self, id: &str, t: &Topology) -> bool {
        if self.focus_set.active() {
            if !self.focus_set.names.active() {
                return self.focus_set.contains_exact_id(id);
            }
            if let Some(cache) = self.focus_membership.borrow().as_ref()
                && cache.revision == self.focus_revision
                && self.represents_topology(&cache.source, t)
            {
                return cache.nodes.contains(id);
            }
            #[cfg(test)]
            REGEX_LOOKUP_FALLBACKS.with(|count| count.set(count.get() + 1));
            self.indexed_node(t, id)
                .is_some_and(|node| self.focus_set.contains(node))
        } else {
            self.selected.as_deref() == Some(id)
        }
    }

    pub(super) fn node_related(&self, t: &Topology, scene: &Scene, id: &str) -> bool {
        !self.focus_set.active() && scene.related(t, self.selected.as_deref(), id)
    }

    pub(super) fn edge_active(&self, scene: &Scene, edge: &Edge, t: &Topology) -> bool {
        if self.focus_set.active() {
            self.node_active(&edge.from, t) && self.node_active(&edge.to, t)
        } else {
            scene.edge_active(edge, self.selected.as_deref())
        }
    }

    pub(super) fn click_node(&mut self, id: &str, additive: bool, t: &Topology) {
        if additive {
            let mut set = self.focus_set.clone();
            if !set.active()
                && let Some(selected) = &self.selected
            {
                set.nodes.insert(selected.clone());
            }
            if let Some(node) = self.indexed_node(t, id) {
                set.set_checked(node, !set.matches(node));
            }
            self.set_focus_set(set);
        }
        // Properties follows the clicked node independently of the focus set.
        self.selected = if additive && !self.focus_set.active() {
            None
        } else {
            Some(id.into())
        };
    }

    pub(crate) fn resource_visible(&self, id: &ResourceId, t: &Topology) -> bool {
        if !self.focus_set.isolating() {
            return self.is_visible(id);
        }
        self.is_visible(id)
            && !self.resource_nodes(t, id).into_iter().any(|node| {
                !matches!(
                    node.kind,
                    NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                ) && self.focus_set.hides(node)
            })
    }

    pub(crate) fn set_resource_visible(&mut self, id: &ResourceId, visible: bool, t: &Topology) {
        self.set_resources_visible(std::slice::from_ref(id), visible, t);
    }

    pub(crate) fn set_resources_visible(
        &mut self,
        ids: &[ResourceId],
        visible: bool,
        t: &Topology,
    ) {
        profiling::scope!("graph.visibility.bulk");
        let mut changed = false;
        for id in ids {
            changed |= if visible {
                self.hidden.remove(id)
            } else {
                self.hidden.insert(id.clone())
            };
        }
        let mut reflowed = false;
        if visible && self.focus_set.isolating() {
            let mut set = self.focus_set.clone();
            if let [id] = ids {
                for node in self.resource_nodes(t, id) {
                    if set.hides(node) {
                        set.set_checked(node, !set.inverse);
                    }
                }
            } else {
                // Bulk callers also include owned/unprepared topologies. Walk
                // every node once instead of scanning it for each requested ID.
                let requested: HashSet<_> = ids.iter().collect();
                for node in &t.nodes {
                    if node.resources.iter().any(|id| requested.contains(id)) && set.hides(node) {
                        set.set_checked(node, !set.inverse);
                    }
                }
            }
            reflowed = self.focus_set != set;
            self.set_focus_set(set);
        }
        if changed && !reflowed {
            self.reflow_visibility();
        }
    }

    fn fit_focus_set(&mut self, t: &Topology) {
        let nodes = self
            .cached_visible_topology_shared(&self.shared_topology(t))
            .nodes
            .iter()
            .filter(|node| self.focus_set.contains(node))
            .map(|node| node.id.clone())
            .collect::<Vec<_>>();
        if !nodes.is_empty() {
            self.frame_nodes(nodes);
        }
    }

    pub(crate) fn focus_set_control(&mut self, ui: &mut egui::Ui, t: &Topology) -> bool {
        profiling::scope!("graph.focus_set.controls");
        let mut set = self.focus_set.clone();
        // This receives the complete topology, never the isolated view.
        if !set.nodes.is_empty() || !set.excluded.is_empty() {
            let lookups = self.topology_lookups(t);
            set.nodes
                .retain(|id| lookups.snapshot_node(t, id).is_some());
            set.excluded
                .retain(|id| lookups.snapshot_node(t, id).is_some());
        }
        self.prepare_focus_membership(t);
        let count = if !set.active() {
            0
        } else if set == self.focus_set {
            self.focus_membership
                .borrow()
                .as_ref()
                .map_or(0, |cache| cache.nodes.len())
        } else {
            t.nodes.iter().filter(|node| set.contains(node)).count()
        };
        let label = if set.active() {
            format!("Focus set · {count}")
        } else {
            "Focus set".into()
        };
        let colors = Palette::of(ui);
        let mut button = egui::Button::selectable(set.active(), label);
        if set.names.error.is_some() {
            button = button.stroke(Stroke::new(1.0, colors.warning));
        }
        let response = ui.add(button);
        let mut fit = false;
        egui::Popup::from_toggle_button_response(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(300.0);
                ui.checkbox(&mut set.inverse, "Inverse");
                ui.horizontal(|ui| {
                    let (dim, hide) = if set.inverse {
                        ("Dim selected", "Hide selected")
                    } else {
                        ("Dim others", "Hide others")
                    };
                    ui.selectable_value(&mut set.others, OtherNodes::Dim, dim);
                    ui.selectable_value(&mut set.others, OtherNodes::Hide, hide);
                });
                ui.horizontal(|ui| {
                    fit = ui
                        .add_enabled(set.active() && count > 0, egui::Button::new("Fit set"))
                        .clicked();
                    if ui
                        .add_enabled(
                            set.active() || !set.names.pattern.is_empty(),
                            egui::Button::new("Clear"),
                        )
                        .clicked()
                    {
                        set = FocusSet::default();
                        self.selected = None;
                    }
                });
                ui.label("Name regex");
                let mut pattern = set.names.pattern.clone();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut pattern)
                            .id_salt("focus_node_names")
                            .font(egui::TextStyle::Monospace)
                            .hint_text("bmc|ipmi")
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    set.set_pattern(pattern);
                }
                if let Some(error) = &set.names.error {
                    ui.colored_label(colors.warning, format!("Invalid regex: {error}"));
                }
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut self.focus_set_search)
                        .hint_text("Find nodes…")
                        .desired_width(f32::INFINITY),
                );
                let search = self.focus_set_search.to_lowercase();
                let rows: Vec<_> = t
                    .nodes
                    .iter()
                    .filter(|node| {
                        search.is_empty()
                            || node.name.to_lowercase().contains(&search)
                            || node
                                .resources
                                .iter()
                                .any(|id| id.name.to_lowercase().contains(&search))
                    })
                    .collect();
                let focus_key = ui.id().with("focus_node_row");
                let focused = ui.memory(|memory| memory.focused());
                let focus_row = ui.data(|data| {
                    data.get_temp::<(String, egui::Id)>(focus_key)
                        .filter(|(_, id)| Some(*id) == focused)
                        .and_then(|(node, _)| rows.iter().position(|row| row.id == node))
                });
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        profiling::scope!("graph.focus_set.rows");
                        // Keep row geometry stable without constructing every
                        // offscreen checkbox. Retain keyboard neighbors so Tab
                        // continues in document order after manual scrolling.
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let height = ui.spacing().interact_size.y;
                        for (index, node) in rows.iter().enumerate() {
                            let rect = Rect::from_min_size(
                                ui.next_widget_position(),
                                vec2(ui.available_width(), height),
                            );
                            let keyboard_neighbor = focus_row
                                .is_some_and(|row| row.abs_diff(index) <= 1)
                                || (focused.is_some() && (index == 0 || index + 1 == rows.len()));
                            if !ui
                                .clip_rect()
                                .expand2(vec2(0.0, height * 2.0))
                                .intersects(rect)
                                && !keyboard_neighbor
                            {
                                ui.allocate_space(rect.size());
                                continue;
                            }
                            let mut checked = set.matches(node);
                            let label = format!(
                                "{} · {}",
                                t.short_name(&node.name),
                                paint::short_kind(node.kind)
                            );
                            let response = ui
                                .push_id(&node.id, |ui| {
                                    ui.add_sized(
                                        rect.size(),
                                        egui::Checkbox::new(&mut checked, label),
                                    )
                                })
                                .inner;
                            if response.has_focus() {
                                ui.data_mut(|data| {
                                    data.insert_temp(focus_key, (node.id.clone(), response.id))
                                });
                            }
                            if response.changed() {
                                set.set_checked(node, checked);
                                if set.contains(node) {
                                    for id in &node.resources {
                                        self.set_visible(id, true);
                                    }
                                }
                            }
                        }
                    });
            });
        let changed = self.focus_set != set;
        self.set_focus_set(set);
        if fit {
            self.fit_focus_set(t);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmctl_vis_core::{Document, ResourceKind, manifest};

    fn topology() -> Topology {
        manifest::topology(
            &Document::from_upload(
                "focus.yaml",
                br#"
version: '0.6'
name: focus
networks:
  lan: {}
  management: {}
vms:
  client: {image: fixture, nics: [{network: lan}, {network: management}]}
  server: {image: fixture, nics: [{network: lan}, {network: management}]}
  unrelated: {image: fixture, nics: [{network: lan}]}
"#,
            )
            .unwrap(),
        )
    }

    fn resources() -> Vec<ResourceId> {
        vec![
            ResourceId::new(ResourceKind::Vm, "client"),
            ResourceId::new(ResourceKind::Vm, "server"),
            ResourceId::new(ResourceKind::Network, "lan"),
        ]
    }

    #[test]
    fn exact_set_excludes_neighbors_and_shared_management_in_both_layouts() {
        let t = topology();
        for layout in [NetworkLayout::Compact, NetworkLayout::Buses] {
            let mut graph = Graph::default();
            graph.set_network_layout(layout);
            graph.sync(&t, &t.nic_counts());
            let positions = graph.positions.clone();
            graph
                .select_resources(&resources(), OtherNodes::Dim, false, &t)
                .unwrap();
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
            assert_eq!(graph.positions, positions);
            let scene = graph.scene(&t, &t.nic_counts());
            let active: Vec<_> = t
                .edges
                .iter()
                .filter(|e| graph.edge_active(&scene, e, &t))
                .collect();
            assert_eq!(active.len(), 2);
            assert!(
                active
                    .iter()
                    .all(|e| e.to == "network:lan" && e.from != "vm:unrelated")
            );
            graph.click_node("vm:unrelated", false, &t);
            assert!(!graph.node_active("vm:unrelated", &t));
            assert!(graph.node_active("vm:client", &t));
            graph
                .select_resources(&resources(), OtherNodes::Hide, false, &t)
                .unwrap();
            let visible = graph.visible_topology(&t);
            visible.validate().unwrap();
            assert_eq!(visible.nodes.len(), 3);
            assert_eq!(visible.edges.len(), 2);
            graph.sync(&visible, &t.nic_counts());
            assert!(graph.scene(&visible, &t.nic_counts()).bounds().is_finite());
            graph.clear_focus_set();
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        }
    }

    #[test]
    fn invalid_selection_is_atomic_and_clear_preserves_other_visibility() {
        let t = topology();
        let mut graph = Graph::default();
        let hidden = ResourceId::new(ResourceKind::Vm, "unrelated");
        graph.set_visible(&hidden, false);
        graph.hide_names("^management$".into());
        graph
            .select_resources(&resources(), OtherNodes::Hide, false, &t)
            .unwrap();
        let previous = graph.focus_set.clone();
        assert!(
            graph
                .select_resources(
                    &[hidden.clone(), ResourceId::new(ResourceKind::Vm, "missing")],
                    OtherNodes::Dim,
                    false,
                    &t
                )
                .is_err()
        );
        assert!(graph.focus_set == previous);
        assert!(!graph.is_visible(&hidden));
        graph.clear_focus_set();
        let visible = graph.visible_topology(&t);
        assert!(visible.node("vm:client").is_some());
        assert!(visible.node("vm:unrelated").is_none());
        assert!(visible.node("network:management").is_some());
    }

    #[test]
    fn additive_selection_rename_empty_set_and_document_reset() {
        let mut t = topology();
        let mut graph = Graph::default();
        graph.click_node("vm:client", false, &t);
        graph.click_node("vm:server", true, &t);
        assert!(graph.node_active("vm:client", &t) && graph.node_active("vm:server", &t));
        graph.click_node("vm:client", true, &t);
        assert!(!graph.node_active("vm:client", &t));
        graph.remap("vm:server", "vm:renamed");
        t.nodes
            .iter_mut()
            .find(|node| node.id == "vm:server")
            .unwrap()
            .id = "vm:renamed".into();
        assert!(graph.node_active("vm:renamed", &t));
        assert!(!graph.node_active("vm:server", &t));
        graph.click_node("vm:renamed", true, &t);
        assert!(!graph.highlighting());
        graph
            .select_resources(&[], OtherNodes::Hide, false, &t)
            .unwrap();
        assert!(!graph.highlighting());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        graph
            .select_resources(&resources(), OtherNodes::Hide, false, &t)
            .unwrap();
        graph.clear_document();
        assert!(!graph.focus_set.active());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
    }

    #[test]
    fn inverse_selection_uses_the_complement_for_nodes_edges_and_framing() {
        let t = topology();
        for layout in [NetworkLayout::Compact, NetworkLayout::Buses] {
            let mut graph = Graph::default();
            graph.set_network_layout(layout);
            graph.sync(&t, &t.nic_counts());
            let positions = graph.positions.clone();
            graph
                .select_resources(&resources(), OtherNodes::Dim, true, &t)
                .unwrap();
            assert_eq!(graph.positions, positions);
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
            let scene = graph.scene(&t, &t.nic_counts());
            for node in &t.nodes {
                assert_eq!(
                    graph.node_active(&node.id, &t),
                    matches!(node.id.as_str(), "network:management" | "vm:unrelated")
                );
            }
            // The complement's two nodes are disconnected: crossing edges stay dim.
            assert!(
                t.edges
                    .iter()
                    .all(|edge| !graph.edge_active(&scene, edge, &t))
            );
            graph.fit_focus_set(&t);
            assert_eq!(
                graph
                    .framing
                    .as_ref()
                    .unwrap()
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from(["network:management".into(), "vm:unrelated".into()])
            );
            graph
                .select_resources(&resources(), OtherNodes::Hide, true, &t)
                .unwrap();
            let visible = graph.visible_topology(&t);
            visible.validate().unwrap();
            assert_eq!(visible.nodes.len(), 2);
            assert!(visible.edges.is_empty());
            graph.sync(&visible, &t.nic_counts());
            assert!(graph.fit);
            graph.clear_focus_set();
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
            graph
                .select_resources(&[], OtherNodes::Hide, true, &t)
                .unwrap();
            assert!(!graph.highlighting());
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        }
    }

    #[test]
    fn regex_and_checklist_share_membership_and_inverse_preserves_manual_visibility() {
        let t = topology();
        let mut graph = Graph::default();
        let hidden = ResourceId::new(ResourceKind::Vm, "unrelated");
        graph.set_visible(&hidden, false);
        let mut set = FocusSet {
            others: OtherNodes::Hide,
            ..Default::default()
        };
        set.set_pattern("^client$|^lan$".into());
        set.set_checked(t.node("vm:server").unwrap(), true);
        graph.set_focus_set(set.clone());
        let visible = graph.visible_topology(&t);
        visible.validate().unwrap();
        assert_eq!(visible.nodes.len(), 3);
        assert_eq!(visible.edges.len(), 2);
        set.set_checked(t.node("vm:client").unwrap(), false);
        graph.set_focus_set(set.clone());
        assert!(graph.visible_topology(&t).node("vm:client").is_none());
        set.inverse = true;
        graph.set_focus_set(set);
        let visible = graph.visible_topology(&t);
        assert!(visible.node("vm:client").is_some());
        assert!(visible.node("network:lan").is_none());
        assert!(visible.node("vm:server").is_none());
        assert!(visible.node("vm:unrelated").is_none());
        graph
            .select_resources(&resources(), OtherNodes::Hide, true, &t)
            .unwrap();
        assert!(!graph.is_visible(&hidden));
        assert!(graph.focus_set.names.pattern.is_empty());
        graph.clear_focus_set();
        assert!(!graph.is_visible(&hidden));
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len() - 1);
    }

    #[test]
    fn invalid_regex_keeps_layout_and_no_matches_are_distinct_from_no_filter() {
        let t = topology();
        let mut graph = Graph::default();
        let mut set = FocusSet {
            others: OtherNodes::Hide,
            ..Default::default()
        };
        set.set_pattern("^client$".into());
        graph.set_focus_set(set.clone());
        graph.sync(&graph.visible_topology(&t), &t.nic_counts());
        graph.positions.get_mut("vm:client").unwrap().x += 100.0;
        graph.fit = false;
        let positions = graph.positions.clone();
        set.set_pattern("[".into());
        graph.set_focus_set(set.clone());
        assert_eq!(graph.positions, positions);
        assert!(!graph.fit);
        assert_eq!(graph.visible_topology(&t).nodes.len(), 1);
        set.set_pattern("^missing$".into());
        graph.set_focus_set(set.clone());
        assert!(graph.visible_topology(&t).nodes.is_empty());
        set.inverse = true;
        graph.set_focus_set(set.clone());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        set.set_pattern(".*".into());
        graph.set_focus_set(set);
        assert!(graph.visible_topology(&t).nodes.is_empty());
        graph.fit_focus_set(&t);
        assert!(graph.framing.is_none());
        graph.clear_focus_set();
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
    }

    #[test]
    fn prepared_visibility_and_membership_follow_copy_on_write_and_bulk_changes() {
        let mut source = Arc::new(topology());
        let ids: Vec<_> = source
            .nodes
            .iter()
            .flat_map(|node| node.resources.clone())
            .collect();
        for inverse in [false, true] {
            let mut graph = Graph::default();
            graph.prepare_topology(&source);
            let mut set = FocusSet {
                inverse,
                others: OtherNodes::Hide,
                ..Default::default()
            };
            set.set_pattern("client|server".into());
            graph.set_focus_set(set);
            graph.prepare_focus_membership(&source);
            let visible = graph.cached_visible_topology_shared(&source);
            graph.prepare_focus_membership(&visible);
            assert!(Arc::ptr_eq(
                &graph.focus_membership.borrow().as_ref().unwrap().source,
                &source
            ));
            for id in &ids {
                let expected = graph.is_visible(id)
                    && !source.nodes.iter().any(|node| {
                        !matches!(
                            node.kind,
                            NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                        ) && node.resources.contains(id)
                            && graph.focus_set.hides(node)
                    });
                assert_eq!(graph.resource_visible(id, &source), expected);
            }
            let mut sequential = graph.clone();
            for visible in [false, true] {
                graph.set_resources_visible(&ids, visible, &source);
                for id in &ids {
                    sequential.set_resource_visible(id, visible, &source);
                }
                assert_eq!(graph.hidden, sequential.hidden);
                assert!(graph.focus_set == sequential.focus_set);
            }
        }
        let mut graph = Graph::default();
        graph.prepare_topology(&source);
        graph.hide_names("client".into());
        graph.prepare_focus_membership(&source);
        let id = ResourceId::new(vmctl_vis_core::ResourceKind::Vm, "renamed");
        let node = Arc::make_mut(&mut source)
            .nodes
            .iter_mut()
            .find(|node| node.id == "vm:client")
            .unwrap();
        node.name = "renamed".into();
        node.resources = vec![id.clone()];
        // The new allocation must never use the old ownership/membership index.
        assert!(graph.resource_visible(&id, &source));
        graph.prepare_topology(&source);
        graph.prepare_focus_membership(&source);
        assert!(graph.node_active("vm:client", &source));
        assert!(graph.resource_visible(&id, &source));
    }

    #[test]
    fn bus_scene_prepares_regex_membership_before_querying_a_new_filtered_snapshot() {
        let mut source = topology();
        // Removal shifts every surviving ordinal in the old scene index.
        source.nodes.sort_by_key(|node| node.id != "vm:client");
        let source = Arc::new(source);
        let counts = source.nic_counts();
        let mut graph = Graph::default();
        graph.prepare_topology(&source);
        graph.set_network_layout(NetworkLayout::Buses);
        graph.sync(&source, &counts);
        graph.scene(&source, &counts);
        graph.select_names("server|^lan$", OtherNodes::Hide, false);
        let filtered = graph.cached_visible_topology_shared(&source);
        assert!(!Arc::ptr_eq(&source, &filtered));
        assert!(filtered.nodes.len() < source.nodes.len());
        assert!(graph.focus_membership.borrow().is_none());
        graph.sync(&filtered, &counts);
        let owned_graph = graph.clone();
        REGEX_LOOKUP_FALLBACKS.set(0);
        let scene = graph.scene(&filtered, &counts);
        // The isolated network has one remaining member, so Buses renders it
        // as a local card beside that VM rather than a shared band.
        assert!(scene.cards.contains_key("network:lan"));
        assert_eq!(
            scene.network_owners.get("network:lan").map(String::as_str),
            Some("vm:server")
        );
        assert_eq!(REGEX_LOOKUP_FALLBACKS.get(), 0);
        let membership = graph.focus_membership.borrow();
        let membership = membership.as_ref().unwrap();
        assert!(Arc::ptr_eq(&membership.source, &filtered));
        assert_eq!(membership.nodes.len(), filtered.nodes.len());
        // Standalone exports pass an owned visible clone, whose address cannot
        // be retained by the shared-snapshot cache. Bus construction must still
        // consume the membership validated for that immutable call.
        let owned = filtered.as_ref().clone();
        let owned_scene = owned_graph.scene(&owned, &counts);
        assert!(owned_scene.cards.contains_key("network:lan"));
        assert_eq!(REGEX_LOOKUP_FALLBACKS.get(), 0);
    }

    #[test]
    fn large_focus_checklist_virtualizes_rows_and_keeps_offscreen_keyboard_neighbors() {
        fn frame(
            ctx: &egui::Context,
            graph: &mut Graph,
            t: &Topology,
            events: Vec<egui::Event>,
        ) -> BTreeMap<String, Pos2> {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 700.0))),
                    time: Some(ctx.input(|i| i.time) + 0.1),
                    events,
                    ..Default::default()
                },
                |ui| {
                    graph.focus_set_control(ui, t);
                },
            );
            fn labels(shape: &egui::Shape, found: &mut BTreeMap<String, Pos2>) {
                match shape {
                    egui::Shape::Text(text) => {
                        found.insert(
                            text.galley.text().into(),
                            text.galley.rect.translate(text.pos.to_vec2()).center(),
                        );
                    }
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            labels(shape, found);
                        }
                    }
                    _ => {}
                }
            }
            let mut found = BTreeMap::new();
            for shape in &output.shapes {
                labels(&shape.shape, &mut found);
            }
            output.textures_delta.clear();
            found
        }
        fn click(ctx: &egui::Context, graph: &mut Graph, t: &Topology, at: Pos2) {
            frame(ctx, graph, t, vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                frame(
                    ctx,
                    graph,
                    t,
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }
        let mut t = topology();
        let template = t
            .nodes
            .iter()
            .find(|node| node.kind == NodeKind::Machine)
            .unwrap()
            .clone();
        t.nodes = (0..3000)
            .map(|index| {
                let mut node = template.clone();
                node.name = format!("node-{index:04}");
                node.id = format!("vm:{}", node.name);
                node.resources = vec![ResourceId::new(
                    vmctl_vis_core::ResourceKind::Vm,
                    node.name.clone(),
                )];
                node
            })
            .collect();
        t.edges.clear();
        let t = Arc::new(t);
        let ctx = egui::Context::default();
        let mut graph = Graph::default();
        graph.prepare_topology(&t);
        frame(&ctx, &mut graph, &t, vec![]);
        let at = frame(&ctx, &mut graph, &t, vec![])["Focus set"];
        click(&ctx, &mut graph, &t, at);
        let labels = frame(&ctx, &mut graph, &t, vec![]);
        assert!(
            labels
                .keys()
                .filter(|label| label.starts_with("node-"))
                .count()
                < 40
        );
        let at = labels["node-0000 · VM"];
        click(&ctx, &mut graph, &t, at);
        assert!(graph.focus_set.nodes.contains("vm:node-0000"));
        // Mouse clicks select a checkbox without necessarily granting keyboard focus.
        // Enter the checklist through the actual Tab chain before scrolling it away.
        let mut checkbox_focused = false;
        for _ in 0..20 {
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut graph,
                    &t,
                    vec![egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            checkbox_focused = ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| {
                    response.rect.height() < 30.0 && response.rect.contains(at)
                });
            if checkbox_focused {
                break;
            }
        }
        assert!(checkbox_focused, "Tab must enter the checklist");
        frame(
            &ctx,
            &mut graph,
            &t,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -1200.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        for _ in 0..4 {
            frame(&ctx, &mut graph, &t, vec![]);
        }
        for key in [egui::Key::Tab, egui::Key::Space] {
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut graph,
                    &t,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }
        assert!(
            graph.focus_set.nodes.contains("vm:node-0001"),
            "Tab must reach the adjacent offscreen node"
        );
    }

    #[test]
    fn popover_toggles_inverse_keeps_hidden_nodes_editable_and_clears_everything() {
        fn frame(
            ctx: &egui::Context,
            graph: &mut Graph,
            t: &Topology,
            events: Vec<egui::Event>,
        ) -> BTreeMap<String, Pos2> {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(ctx.input(|i| i.time) + 0.1),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    graph.focus_set_control(ui, t);
                },
            );
            fn labels(shape: &egui::Shape, found: &mut BTreeMap<String, Pos2>) {
                match shape {
                    egui::Shape::Text(text) => {
                        found.insert(
                            text.galley.text().into(),
                            text.galley.rect.translate(text.pos.to_vec2()).center(),
                        );
                    }
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            labels(shape, found);
                        }
                    }
                    _ => {}
                }
            }
            let mut found = BTreeMap::new();
            for shape in output.shapes {
                labels(&shape.shape, &mut found);
            }
            output.textures_delta.clear();
            found
        }
        fn click(
            ctx: &egui::Context,
            graph: &mut Graph,
            t: &Topology,
            label: &str,
        ) -> BTreeMap<String, Pos2> {
            frame(ctx, graph, t, vec![]);
            let pos = frame(ctx, graph, t, vec![])[label];
            frame(ctx, graph, t, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(
                    ctx,
                    graph,
                    t,
                    vec![egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            frame(ctx, graph, t, vec![])
        }
        let t = topology();
        let ctx = egui::Context::default();
        let mut graph = Graph::default();
        let labels = click(&ctx, &mut graph, &t, "Focus set");
        assert!(labels.contains_key("Name regex"));
        assert!(labels.contains_key("Inverse"));
        let client = format!("client · {}", paint::short_kind(NodeKind::Machine));
        click(&ctx, &mut graph, &t, &client);
        click(&ctx, &mut graph, &t, "Hide others");
        assert_eq!(graph.visible_topology(&t).nodes.len(), 1);
        let labels = click(&ctx, &mut graph, &t, "Inverse");
        assert!(labels.contains_key("Hide selected"));
        assert!(labels.contains_key(&client));
        assert!(graph.visible_topology(&t).node("vm:client").is_none());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len() - 1);
        click(&ctx, &mut graph, &t, "Fit set");
        assert_eq!(graph.framing.as_ref().unwrap().len(), t.nodes.len() - 1);
        // The checklist still contains the hidden node, so toggling it clears the exclusion.
        click(&ctx, &mut graph, &t, &client);
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        click(&ctx, &mut graph, &t, "bmc|ipmi");
        frame(
            &ctx,
            &mut graph,
            &t,
            vec![egui::Event::Text("^management$".into())],
        );
        assert!(
            graph
                .visible_topology(&t)
                .node("network:management")
                .is_none()
        );
        click(&ctx, &mut graph, &t, "Clear");
        assert!(!graph.focus_set.active());
        assert!(!graph.focus_set.inverse);
        assert!(graph.focus_set.names.pattern.is_empty());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
    }

    #[test]
    fn bus_focus_keeps_a_selected_network_with_one_or_no_remaining_members() {
        let t = topology();
        for resources in [resources()[1..].to_vec(), resources()[2..].to_vec()] {
            let mut graph = Graph::default();
            graph.set_network_layout(NetworkLayout::Buses);
            graph
                .select_resources(&resources, OtherNodes::Hide, false, &t)
                .unwrap();
            let visible = graph.visible_topology(&t);
            graph.sync(&visible, &t.nic_counts());
            let scene = graph.scene(&visible, &t.nic_counts());
            assert!(scene.rect("network:lan").is_some());
            assert!(
                visible
                    .edges
                    .iter()
                    .all(|edge| scene.nic_path(edge).is_some())
            );
        }
    }
}
