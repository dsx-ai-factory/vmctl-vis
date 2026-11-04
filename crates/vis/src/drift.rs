// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Explain the editor and operation sources without treating inventory as a plan.
use crate::{Palette, live::LiveResource};
use eframe::egui::{self, RichText};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};
use vmctl_viz_api::{JobState, ManifestStatus, Resource, Stack};
use vmctl_viz_core::{Node, NodeKind, ResourceId, ResourceKind, Topology};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Difference {
    Present,
    Missing,
    Changed,
    Extra,
    Unknown,
}
impl Difference {
    pub fn label(self) -> &'static str {
        match self {
            Self::Present => "Present",
            Self::Missing => "Missing",
            Self::Changed => "Changed",
            Self::Extra => "Runtime only",
            Self::Unknown => "Not checked",
        }
    }
    pub fn color(self, colors: Palette) -> egui::Color32 {
        match self {
            Self::Present => colors.muted,
            Self::Missing | Self::Changed | Self::Extra => colors.warning,
            Self::Unknown => colors.muted,
        }
    }
}

pub(super) fn compare(
    declared: bool,
    configured: &BTreeMap<String, String>,
    resource: &Resource,
    fresh: bool,
) -> Difference {
    if !fresh {
        return Difference::Unknown;
    }
    if let Some(observed) = &resource.observed {
        if !declared {
            return Difference::Extra;
        }
        if configured
            .iter()
            .any(|(key, value)| observed.get(key).is_some_and(|actual| actual != value))
        {
            return Difference::Changed;
        }
        if configured.keys().any(|key| !observed.contains_key(key)) {
            return Difference::Unknown;
        }
        Difference::Present
    } else if declared && resource.state == "absent" {
        Difference::Missing
    } else {
        Difference::Unknown
    }
}

impl LiveResource {
    pub fn difference(&self) -> Difference {
        if self.not_deployed {
            return Difference::Unknown;
        }
        compare(self.in_draft, &self.draft, &self.resource, self.fresh)
    }
    pub fn label(&self) -> String {
        match self.difference() {
            Difference::Present | Difference::Unknown => self.state().into(),
            Difference::Missing => "missing".into(),
            difference => format!("{} · {}", difference.label().to_lowercase(), self.state()),
        }
    }
    pub fn color(&self, colors: Palette) -> egui::Color32 {
        match self.difference() {
            Difference::Present | Difference::Unknown => {
                crate::live::state_color(colors, self.state())
            }
            difference => difference.color(colors),
        }
    }
}

pub(super) fn not_deployed(stack: &Stack) -> bool {
    // Absence is expected before deployment. A known deployment whose resources
    // have disappeared must still report drift.
    stack.manifest_status == ManifestStatus::NotApplied && stack.state == "not deployed"
}

pub(super) fn tooltip(ui: &mut egui::Ui, state: &crate::live::State, revision: &str) {
    let colors = Palette::of(ui);
    let label = status(state, revision);
    let color = match label {
        "No drift detected" => colors.green,
        "Changes to apply" | "Drift detected" | "Apply failed" => colors.warning,
        _ => colors.muted,
    };
    ui.label(RichText::new(label).color(color));
}

fn runtime_changed(state: &crate::live::State) -> bool {
    state.resources.values().any(|r| {
        matches!(
            r.difference(),
            Difference::Changed | Difference::Missing | Difference::Extra
        )
    })
}

pub(super) fn has_changes(state: &crate::live::State, revision: &str) -> bool {
    runtime_changed(state)
        || state.stack.as_ref().is_some_and(|s| {
            s.revision.as_deref().is_some_and(|saved| saved != revision)
                || s.manifest_status == ManifestStatus::Changed
        })
}

fn status(state: &crate::live::State, revision: &str) -> &'static str {
    if state.stack.is_none() || !state.fresh {
        "Not compared"
    } else if state
        .stack
        .as_ref()
        .is_some_and(|s| s.job.as_ref().is_some_and(|j| j.state == JobState::Running))
    {
        "Applying…"
    } else if state.stack.as_ref().is_some_and(|s| {
        s.job.as_ref().is_some_and(|j| {
            j.action == vmctl_viz_api::Action::Restart
                && matches!(j.state, JobState::Failed | JobState::Interrupted)
        })
    }) {
        "Apply failed"
    } else if runtime_changed(state) {
        "Drift detected"
    } else if has_changes(state, revision) {
        "Changes to apply"
    } else if state.stack.as_ref().is_some_and(not_deployed) {
        "Not deployed"
    } else if state
        .stack
        .as_ref()
        .is_some_and(|s| s.revision.is_none() || s.manifest_status != ManifestStatus::Current)
        || state
            .resources
            .iter()
            .any(|(id, r)| id.kind != ResourceKind::Image && r.difference() == Difference::Unknown)
    {
        "Not verified"
    } else {
        "No drift detected"
    }
}

pub(super) fn properties(ui: &mut egui::Ui, live: &LiveResource) {
    let colors = Palette::of(ui);
    ui.colored_label(live.color(colors), live.label());
    if !live.resource.detail.is_empty() {
        ui.label(&live.resource.detail);
    }
    let keys: BTreeSet<_> = live
        .draft
        .keys()
        .chain(live.resource.observed.iter().flat_map(|p| p.keys()))
        .collect();
    if !keys.is_empty() {
        egui::Grid::new("compared_properties")
            .striped(true)
            .show(ui, |ui| {
                for heading in ["Property", "Model", "Runtime"] {
                    ui.strong(heading);
                }
                ui.end_row();
                for key in keys {
                    ui.label(key);
                    for values in [Some(&live.draft), live.resource.observed.as_ref()] {
                        ui.label(
                            values
                                .and_then(|v| v.get(key))
                                .map(String::as_str)
                                .unwrap_or("—"),
                        );
                    }
                    ui.end_row();
                }
            });
    }
}

/// Add inventory-only cards without inventing attachments or editing the YAML.
#[derive(Default)]
pub(super) struct RuntimeTopology {
    saved: Option<RuntimeProjection>,
}

struct RuntimeProjection {
    source: Arc<Topology>,
    extras: Vec<(ResourceId, String)>,
    topology: Arc<Topology>,
}

impl RuntimeTopology {
    pub fn apply(
        &mut self,
        topology: &mut Arc<Topology>,
        resources: &BTreeMap<ResourceId, LiveResource>,
    ) {
        profiling::scope!("topology.runtime.cached");
        let extras: Vec<_> = resources
            .iter()
            .filter(|(_, live)| !live.in_draft)
            .map(|(id, live)| (id.clone(), live.resource.name.clone()))
            .collect();
        if let Some(saved) = &self.saved
            && (Arc::ptr_eq(topology, &saved.source) || Arc::ptr_eq(topology, &saved.topology))
            && saved.extras == extras
        {
            *topology = Arc::clone(&saved.topology);
            return;
        }
        if let Some(saved) = &self.saved
            && Arc::ptr_eq(topology, &saved.topology)
        {
            // A caller may carry the previous observed view into a refresh.
            // Rebuild from declarations so removed/renamed observations vanish.
            *topology = Arc::clone(&saved.source);
        }
        if extras.is_empty() {
            self.saved = None;
            return;
        }
        let source = Arc::clone(topology);
        augment_topology(topology, resources);
        self.saved = Some(RuntimeProjection {
            source,
            extras,
            topology: Arc::clone(topology),
        });
    }
}

pub(super) fn augment_topology(
    topology: &mut Arc<Topology>,
    resources: &BTreeMap<ResourceId, LiveResource>,
) {
    profiling::scope!("topology.augment_runtime");
    if !resources.values().any(|live| !live.in_draft) {
        return;
    }
    let mut declared: HashSet<_> = topology
        .nodes
        .iter()
        .flat_map(|node| node.resources.iter().cloned())
        .collect();
    let mut networks = HashMap::new();
    for (index, node) in topology.nodes.iter().enumerate() {
        if matches!(node.kind, NodeKind::Network | NodeKind::ExternalNetwork) {
            networks.entry(node.name.clone()).or_insert(index);
        }
    }
    for (id, live) in resources.iter().filter(|(_, live)| !live.in_draft) {
        if !declared.insert(id.clone()) {
            continue;
        }
        // Keep the cached desired projection shared until an actual runtime
        // addition needs to modify this frame's view.
        let topology = Arc::make_mut(topology);
        // A referenced external network already has a node; attach its observed
        // identity instead of drawing a second copy of the same network.
        if id.kind == ResourceKind::Network
            && let Some(&index) = networks.get(&live.resource.name)
        {
            topology.nodes[index].resources.push(id.clone());
            continue;
        }
        if id.kind == ResourceKind::Network {
            networks
                .entry(live.resource.name.clone())
                .or_insert(topology.nodes.len());
        }
        topology.nodes.push(Node {
            id: format!("runtime:{:?}:{}", id.kind, id.name),
            name: live.resource.name.clone(),
            kind: match id.kind {
                ResourceKind::Vm => NodeKind::Machine,
                ResourceKind::Network => NodeKind::ExternalNetwork,
                ResourceKind::Device => NodeKind::Device,
                ResourceKind::Volume => NodeKind::Volume,
                ResourceKind::Image => NodeKind::Image,
            },
            resources: vec![id.clone()],
            fields: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::map_resources;
    use vmctl_viz_core::{Document, manifest, schema::from_yaml};

    fn stack() -> Stack {
        serde_json::from_value(serde_json::json!({
            "id":"lab", "name":"lab", "path":"/host/vm.yaml", "discovered":true,
            "manifest_status":"changed", "manifest_error":null, "state":"running", "job":null,
            "resources":[
                {"kind":"VM", "name":"app", "state":"running", "detail":"", "declared":true,
                 "observed":{"CPUs":"2", "Memory (MiB)":"2048"}},
                {"kind":"VM", "name":"missing", "state":"absent", "detail":"", "declared":true},
                {"kind":"VM", "name":"extra", "state":"running", "detail":"", "declared":false, "observed":{}},
                {"kind":"Volume", "name":"lab/data", "state":"unknown", "detail":"offline", "declared":true},
                {"kind":"Network", "name":"actual", "state":"present", "detail":"", "declared":true,
                 "observed":{"MTU":"1500"}},
                {"kind":"Network", "name":"alias", "state":"present", "detail":"", "declared":false, "observed":{"MTU":"1500"}}
            ]
        })).unwrap()
    }
    fn doc() -> Document {
        Document::new(from_yaml("version: '0.6'\nname: lab\nvms:\n  app:\n    image: test\n    cpus: 2\n  missing:\n    image: test\n  new-draft:\n    image: test\nvolumes:\n  data:\n    size: 1GiB\nnetworks:\n  alias:\n    name: actual\n    mtu: 9000\n  second-alias:\n    name: actual\n    mtu: 1500\n").unwrap(), "/host".into())
    }

    #[test]
    fn exporting_does_not_clear_observed_drift() {
        let mut doc = doc();
        let stack = stack();
        let mut config = doc.config.clone();
        config.vms.get_mut("app").unwrap().cpus = Some(8);
        doc.commit(config.clone());
        doc.mark_exported(config);
        assert!(!doc.dirty());
        let mapped = map_resources(&doc, &stack, true);
        let app = &mapped[&ResourceId::new(ResourceKind::Vm, "app")];
        assert_eq!(app.draft["CPUs"], "8");
        assert_eq!(app.resource.observed.as_ref().unwrap()["CPUs"], "2");
        assert_eq!(app.difference(), Difference::Changed);
        // Undoing the model edit matches inventory.
        doc.undo();
        let mapped = map_resources(&doc, &stack, true);
        let app = &mapped[&ResourceId::new(ResourceKind::Vm, "app")];
        assert_eq!(app.difference(), Difference::Present);
    }

    #[test]
    fn distinguishes_missing_unknown_extra_and_aliases_without_inventing_defaults() {
        let mapped = map_resources(&doc(), &stack(), true);
        for (kind, name, expected) in [
            (ResourceKind::Vm, "app", Difference::Present),
            (ResourceKind::Vm, "missing", Difference::Missing),
            (ResourceKind::Vm, "new-draft", Difference::Unknown),
            (ResourceKind::Vm, "extra", Difference::Extra),
            (ResourceKind::Volume, "data", Difference::Unknown),
            (ResourceKind::Network, "alias", Difference::Changed),
            (ResourceKind::Network, "second-alias", Difference::Present),
            (ResourceKind::Network, "alias (runtime)", Difference::Extra),
        ] {
            assert_eq!(
                mapped[&ResourceId::new(kind, name)].difference(),
                expected,
                "{name}"
            );
        }
        assert_eq!(
            mapped
                .values()
                .filter(|r| r.resource.name == "actual")
                .count(),
            2
        );
    }

    #[test]
    fn lost_connection_never_claims_missing_or_current() {
        let stack = stack();
        let mapped = map_resources(&doc(), &stack, false);
        assert!(
            mapped
                .values()
                .all(|r| r.difference() == Difference::Unknown && r.state() == "stale")
        );
    }

    #[test]
    fn undeployed_model_is_not_drift_but_missing_deployed_resources_are() {
        let doc = Document::new(
            from_yaml("version: '0.6'\nname: lab\nvms:\n  app:\n    image: test\n    cpus: 2\nvolumes:\n  data:\n    size: 1GiB\n").unwrap(),
            "/host".into(),
        );
        let revision = vmctl_viz_core::comparison::revision(&doc.config);
        let mut stack: Stack = serde_json::from_value(serde_json::json!({
            "id":"lab", "name":"lab", "path":"/host/vm.yaml", "discovered":false,
            "manifest_status":"not applied", "manifest_error":null,
            "revision":revision, "state":"not deployed", "job":null,
            "resources":[
                {"kind":"VM", "name":"app", "state":"absent", "detail":"", "declared":true},
                {"kind":"Volume", "name":"lab/data", "state":"absent", "detail":"", "declared":true}
            ]
        }))
        .unwrap();
        let state = |stack: &Stack, fresh| crate::live::State {
            stack: Some(stack.clone()),
            resources: map_resources(&doc, stack, fresh),
            fresh,
            enabled: fresh,
            host_file_changed: false,
        };
        let undeployed = state(&stack, true);
        assert_eq!(status(&undeployed, &revision), "Not deployed");
        assert!(!has_changes(&undeployed, &revision));
        assert!(has_changes(&undeployed, "edited-model"));
        assert_eq!(status(&undeployed, "edited-model"), "Changes to apply");
        assert!(
            undeployed
                .resources
                .values()
                .all(|r| { r.difference() == Difference::Unknown && r.label() == "not deployed" })
        );
        let disconnected = state(&stack, false);
        assert_eq!(status(&disconnected, &revision), "Not compared");
        assert!(
            disconnected
                .resources
                .values()
                .all(|r| r.label() == "stale")
        );

        // Missing resources after an application are still a real discrepancy,
        // even when all inventory is now empty.
        stack.discovered = true;
        stack.manifest_status = ManifestStatus::Current;
        let deployed = state(&stack, true);
        assert_eq!(status(&deployed, &revision), "Drift detected");
        assert!(has_changes(&deployed, &revision));
        assert!(
            deployed
                .resources
                .values()
                .all(|r| { r.difference() == Difference::Missing && r.label() == "missing" })
        );

        // A partial deployment must not hide its missing resources either.
        stack.discovered = false;
        stack.manifest_status = ManifestStatus::NotApplied;
        stack.state = "partial".into();
        stack.resources[0].state = "running".into();
        stack.resources[0].observed = Some(BTreeMap::from([("CPUs".into(), "2".into())]));
        assert_eq!(status(&state(&stack, true), &revision), "Drift detected");
    }

    #[test]
    fn indicator_tracks_the_whole_model_independently_of_export_and_runtime_properties() {
        let mut doc = doc();
        let saved = vmctl_viz_core::comparison::revision(&doc.config);
        let mut stack = stack();
        stack.manifest_status = ManifestStatus::Current;
        stack.revision = Some(saved.clone());
        let mut state = crate::live::State {
            stack: Some(stack),
            resources: BTreeMap::new(),
            fresh: true,
            enabled: true,
            host_file_changed: false,
        };
        assert_eq!(status(&state, &saved), "No drift detected");
        assert!(!has_changes(&state, &saved));
        let mut next = doc.config.clone();
        next.vms.get_mut("app").unwrap().image =
            vmctl_viz_core::schema::VmImage::Tag("new-image".into());
        doc.commit(next.clone());
        doc.mark_exported(next);
        assert!(!doc.dirty());
        assert_eq!(
            status(&state, &vmctl_viz_core::comparison::revision(&doc.config)),
            "Changes to apply"
        );
        assert!(has_changes(
            &state,
            &vmctl_viz_core::comparison::revision(&doc.config)
        ));
        doc.undo();
        assert!(!has_changes(
            &state,
            &vmctl_viz_core::comparison::revision(&doc.config)
        ));
        state.stack.as_mut().unwrap().manifest_status = ManifestStatus::Changed;
        assert_eq!(status(&state, &saved), "Changes to apply");
        assert!(has_changes(&state, &saved));
        state.fresh = false;
        assert_eq!(status(&state, &saved), "Not compared");
    }

    #[test]
    fn runtime_resources_are_selectable_without_mutating_the_draft_or_inventing_edges() {
        let doc = doc();
        let before = vmctl_viz_core::document_yaml(&doc.config).unwrap();
        let resources = map_resources(&doc, &stack(), true);
        let desired = Arc::new(manifest::topology(&doc));
        let mut topology = Arc::clone(&desired);
        let edges = topology.edges.len();
        augment_topology(&mut topology, &BTreeMap::new());
        assert!(Arc::ptr_eq(&topology, &desired));
        augment_topology(&mut topology, &resources);
        let nodes = topology.nodes.len();
        augment_topology(&mut topology, &resources);
        assert_eq!(topology.nodes.len(), nodes);
        assert_eq!(topology.edges.len(), edges);
        assert_eq!(*desired, manifest::topology(&doc));
        topology.validate().unwrap();
        let extra = ResourceId::new(ResourceKind::Vm, "extra");
        let mut graph = crate::graph::Graph::default();
        graph.select_resource(Some(&extra), &topology);
        assert_eq!(graph.selected_resource(&topology, None), Some(extra));
        assert_eq!(vmctl_viz_core::document_yaml(&doc.config).unwrap(), before);
    }

    #[test]
    fn runtime_projection_reuses_unchanged_inventory_and_tracks_replacements() {
        let doc = doc();
        let desired = Arc::new(manifest::topology(&doc));
        let resources = map_resources(&doc, &stack(), true);
        let mut cache = RuntimeTopology::default();
        let mut first = Arc::clone(&desired);
        cache.apply(&mut first, &resources);
        assert!(!Arc::ptr_eq(&first, &desired));
        let mut next = Arc::clone(&desired);
        cache.apply(&mut next, &resources);
        assert!(Arc::ptr_eq(&first, &next));
        cache.apply(&mut next, &resources);
        assert!(Arc::ptr_eq(&first, &next));
        let mut changed = resources.clone();
        changed
            .values_mut()
            .find(|live| !live.in_draft)
            .unwrap()
            .resource
            .name
            .push_str("-changed");
        let mut next = Arc::clone(&desired);
        cache.apply(&mut next, &changed);
        assert!(!Arc::ptr_eq(&first, &next));
        let mut expected = Arc::clone(&desired);
        augment_topology(&mut expected, &changed);
        assert_eq!(next, expected);
        cache.apply(&mut next, &resources);
        assert_eq!(next, first);
        let mut absent = next;
        cache.apply(&mut absent, &BTreeMap::new());
        assert!(Arc::ptr_eq(&absent, &desired));
    }
}
