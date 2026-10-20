use super::*;
use anyhow::{Result, anyhow};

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
}

impl FocusSet {
    pub(super) fn active(&self) -> bool {
        !self.nodes.is_empty()
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.nodes.contains(id)
    }

    pub(super) fn hides(&self, id: &str) -> bool {
        self.isolating() && !self.nodes.contains(id)
    }

    pub(super) fn isolating(&self) -> bool {
        self.active() && self.others == OtherNodes::Hide
    }

    pub(super) fn edge_active(&self, edge: &Edge) -> bool {
        self.nodes.contains(&edge.from) && self.nodes.contains(&edge.to)
    }

    pub(super) fn remap(&mut self, old: &str, new: &str) {
        if self.nodes.remove(old) {
            self.nodes.insert(new.into());
        }
    }
}

impl Graph {
    /// An exact induced subgraph: callers include connecting network/device
    /// resources explicitly. Never infer a request path from shared attachments.
    pub fn select_resources(
        &mut self,
        resources: &[ResourceId],
        others: OtherNodes,
        t: &Topology,
    ) -> Result<()> {
        let nodes = resources
            .iter()
            .map(|id| {
                t.nodes
                    .iter()
                    .find(|node| node.resources.contains(id))
                    .map(|node| node.id.clone())
                    .ok_or_else(|| anyhow!("graph node not found: {}", id.name))
            })
            .collect::<Result<BTreeSet<_>>>()?;
        // Resolve the entire request before changing any view state.
        for id in resources {
            self.set_resource_visible(id, true, t);
        }
        self.selected = None;
        self.set_focus_set(FocusSet { nodes, others });
        Ok(())
    }

    pub fn clear_focus_set(&mut self) {
        self.set_focus_set(FocusSet::default());
    }

    fn set_focus_set(&mut self, set: FocusSet) {
        if self.focus_set == set {
            return;
        }
        let reflow = (self.focus_set.active() && self.focus_set.others == OtherNodes::Hide)
            || (set.active() && set.others == OtherNodes::Hide);
        self.focus_set = set;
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

    pub(super) fn node_active(&self, id: &str) -> bool {
        if self.focus_set.active() {
            self.focus_set.nodes.contains(id)
        } else {
            self.selected.as_deref() == Some(id)
        }
    }

    pub(super) fn node_related(&self, t: &Topology, scene: &Scene, id: &str) -> bool {
        !self.focus_set.active() && scene.related(t, self.selected.as_deref(), id)
    }

    pub(super) fn edge_active(&self, scene: &Scene, edge: &Edge) -> bool {
        if self.focus_set.active() {
            self.focus_set.edge_active(edge)
        } else {
            scene.edge_active(edge, self.selected.as_deref())
        }
    }

    pub(super) fn click_node(&mut self, id: &str, additive: bool) {
        if additive {
            let mut set = self.focus_set.clone();
            if !set.active()
                && let Some(selected) = &self.selected
            {
                set.nodes.insert(selected.clone());
            }
            if !set.nodes.remove(id) {
                set.nodes.insert(id.into());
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

    pub(crate) fn focus_set_control(&mut self, ui: &mut egui::Ui, t: &Topology) -> bool {
        let mut set = self.focus_set.clone();
        // This receives the complete topology, never the isolated view.
        set.nodes.retain(|id| t.node(id).is_some());
        let label = if set.active() {
            format!("Focus set · {}", set.nodes.len())
        } else {
            "Focus set".into()
        };
        let response = ui.add(egui::Button::selectable(set.active(), label));
        egui::Popup::from_toggle_button_response(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(280.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut set.others, OtherNodes::Dim, "Dim others");
                    ui.selectable_value(&mut set.others, OtherNodes::Hide, "Hide others");
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(set.active(), egui::Button::new("Fit set"))
                        .clicked()
                    {
                        self.frame_nodes(set.nodes.iter().cloned().collect());
                    }
                    if ui
                        .add_enabled(set.active(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        set.nodes.clear();
                        self.selected = None;
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.focus_set_search)
                        .hint_text("Find nodes…")
                        .desired_width(f32::INFINITY),
                );
                ui.separator();
                let search = self.focus_set_search.to_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for node in &t.nodes {
                            if !node.name.to_lowercase().contains(&search) {
                                continue;
                            }
                            let mut checked = set.nodes.contains(&node.id);
                            let label = format!(
                                "{} · {}",
                                t.short_name(&node.name),
                                paint::short_kind(node.kind)
                            );
                            if ui.checkbox(&mut checked, label).changed() {
                                if checked {
                                    for id in &node.resources {
                                        self.set_resource_visible(id, true, t);
                                    }
                                    set.nodes.insert(node.id.clone());
                                } else {
                                    set.nodes.remove(&node.id);
                                }
                            }
                        }
                    });
            });
        let changed = self.focus_set != set;
        self.set_focus_set(set);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmctl_viz_core::{Document, ResourceKind, manifest};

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
                .select_resources(&resources(), OtherNodes::Dim, &t)
                .unwrap();
            assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
            assert_eq!(graph.positions, positions);
            let scene = graph.scene(&t, &t.nic_counts());
            let active: Vec<_> = t
                .edges
                .iter()
                .filter(|e| graph.edge_active(&scene, e))
                .collect();
            assert_eq!(active.len(), 2);
            assert!(
                active
                    .iter()
                    .all(|e| e.to == "network:lan" && e.from != "vm:unrelated")
            );
            graph.click_node("vm:unrelated", false);
            assert!(!graph.node_active("vm:unrelated"));
            assert!(graph.node_active("vm:client"));
            graph
                .select_resources(&resources(), OtherNodes::Hide, &t)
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
        graph.set_name_filter("^management$".into());
        graph
            .select_resources(&resources(), OtherNodes::Hide, &t)
            .unwrap();
        let previous = graph.focus_set.clone();
        assert!(
            graph
                .select_resources(
                    &[hidden.clone(), ResourceId::new(ResourceKind::Vm, "missing")],
                    OtherNodes::Dim,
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
        assert!(visible.node("network:management").is_none());
    }

    #[test]
    fn additive_selection_rename_empty_set_and_document_reset() {
        let t = topology();
        let mut graph = Graph::default();
        graph.click_node("vm:client", false);
        graph.click_node("vm:server", true);
        assert!(graph.node_active("vm:client") && graph.node_active("vm:server"));
        graph.click_node("vm:client", true);
        assert!(!graph.node_active("vm:client"));
        graph.remap("vm:server", "vm:renamed");
        assert!(graph.node_active("vm:renamed"));
        assert!(!graph.node_active("vm:server"));
        graph.click_node("vm:renamed", true);
        assert!(!graph.highlighting());
        graph.select_resources(&[], OtherNodes::Hide, &t).unwrap();
        assert!(!graph.highlighting());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
        graph
            .select_resources(&resources(), OtherNodes::Hide, &t)
            .unwrap();
        graph.clear_document();
        assert!(!graph.focus_set.active());
        assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
    }

    #[test]
    fn bus_focus_keeps_a_selected_network_with_one_or_no_remaining_members() {
        let t = topology();
        for resources in [resources()[1..].to_vec(), resources()[2..].to_vec()] {
            let mut graph = Graph::default();
            graph.set_network_layout(NetworkLayout::Buses);
            graph
                .select_resources(&resources, OtherNodes::Hide, &t)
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
