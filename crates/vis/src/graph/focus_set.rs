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
    pub(super) inverse: bool,
    names: name_filter::NameFilter,
    excluded: BTreeSet<String>,
}

impl FocusSet {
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

    pub(super) fn contains_id(&self, id: &str, t: &Topology) -> bool {
        // Exact scenario selections stay cheap on large topologies.
        if !self.names.active() {
            self.active() && (self.nodes.contains(id) != self.inverse)
        } else {
            t.node(id).is_some_and(|node| self.contains(node))
        }
    }

    pub(super) fn hides(&self, node: &Node) -> bool {
        self.isolating() && !self.contains(node)
    }

    pub(super) fn isolating(&self) -> bool {
        self.active() && self.others == OtherNodes::Hide
    }

    pub(super) fn edge_active(&self, edge: &Edge, t: &Topology) -> bool {
        [&edge.from, &edge.to]
            .iter()
            .all(|id| self.contains_id(id, t))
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
    /// An exact induced subgraph: callers include connecting network/device
    /// resources explicitly. Never infer a request path from shared attachments.
    pub fn select_resources(
        &mut self,
        resources: &[ResourceId],
        others: OtherNodes,
        inverse: bool,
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

    pub fn clear_focus_set(&mut self) {
        self.set_focus_set(FocusSet::default());
    }

    fn set_focus_set(&mut self, set: FocusSet) {
        if self.focus_set == set {
            return;
        }
        let view_changed = self.focus_set.nodes != set.nodes
            || self.focus_set.excluded != set.excluded
            || self.focus_set.names.expression() != set.names.expression()
            || self.focus_set.others != set.others
            || self.focus_set.inverse != set.inverse;
        let reflow = self.focus_set.isolating() || set.isolating();
        self.focus_set = set;
        if !view_changed {
            return;
        }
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
            self.focus_set.contains_id(id, t)
        } else {
            self.selected.as_deref() == Some(id)
        }
    }

    pub(super) fn node_related(&self, t: &Topology, scene: &Scene, id: &str) -> bool {
        !self.focus_set.active() && scene.related(t, self.selected.as_deref(), id)
    }

    pub(super) fn edge_active(&self, scene: &Scene, edge: &Edge, t: &Topology) -> bool {
        if self.focus_set.active() {
            self.focus_set.edge_active(edge, t)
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
            if let Some(node) = t.node(id) {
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
            && !t.nodes.iter().any(|node| {
                !matches!(
                    node.kind,
                    NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                ) && node.resources.contains(id)
                    && self.focus_set.hides(node)
            })
    }

    pub(crate) fn set_resource_visible(&mut self, id: &ResourceId, visible: bool, t: &Topology) {
        self.set_visible(id, visible);
        if visible && self.focus_set.isolating() {
            let mut set = self.focus_set.clone();
            for node in &t.nodes {
                if node.resources.contains(id) && set.hides(node) {
                    set.set_checked(node, !set.inverse);
                }
            }
            self.set_focus_set(set);
        }
    }

    fn fit_focus_set(&mut self, t: &Topology) {
        let nodes = self
            .visible_topology(t)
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
        let mut set = self.focus_set.clone();
        // This receives the complete topology, never the isolated view.
        set.nodes.retain(|id| t.node(id).is_some());
        set.excluded.retain(|id| t.node(id).is_some());
        let count = t.nodes.iter().filter(|node| set.contains(node)).count();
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
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for node in &t.nodes {
                            if !node.name.to_lowercase().contains(&search)
                                && !node
                                    .resources
                                    .iter()
                                    .any(|id| id.name.to_lowercase().contains(&search))
                            {
                                continue;
                            }
                            let mut checked = set.matches(node);
                            let label = format!(
                                "{} · {}",
                                t.short_name(&node.name),
                                paint::short_kind(node.kind)
                            );
                            if ui.checkbox(&mut checked, label).changed() {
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
