//! Explain the editor and operation sources without treating inventory as a plan.
use crate::{Palette, live::LiveResource};
use eframe::egui::{self, RichText};
use std::collections::{BTreeMap, BTreeSet};
use vmctl_viz_api::{Resource, Stack};
use vmctl_viz_core::{Field, Node, NodeKind, ResourceId, ResourceKind, Topology};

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
    stack.manifest_status == "not applied" && stack.state == "not deployed"
}

pub(super) fn applied_status(stack: &Stack, fresh: bool) -> String {
    if !fresh {
        return "Last Up: status unavailable while disconnected.".into();
    }
    match stack.manifest_status.as_str() {
        "current" => "Host file is unchanged since the last Up. Runtime may still differ.".into(),
        "changed" => "Host file has changed since the last Up.".into(),
        "not applied" => "This host file has not been applied.".into(),
        other => format!("Last Up: cannot compare the host file ({other})."),
    }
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
    if let Some(stack) = &state.stack {
        ui.label(applied_status(stack, state.fresh));
    }
    ui.small(LIMITS);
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
                || s.manifest_status == "changed"
        })
}

fn status(state: &crate::live::State, revision: &str) -> &'static str {
    if state.stack.is_none() || !state.fresh {
        "Not compared"
    } else if state
        .stack
        .as_ref()
        .is_some_and(|s| s.job.as_ref().is_some_and(|j| j.state == "running"))
    {
        "Applying…"
    } else if state.stack.as_ref().is_some_and(|s| {
        s.job.as_ref().is_some_and(|j| {
            j.action == vmctl_viz_api::Action::Restart
                && matches!(j.state.as_str(), "failed" | "interrupted")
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
        .is_some_and(|s| s.revision.is_none() || s.manifest_status != "current")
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

const LIMITS: &str = "Checks explicit CPU, memory and network MTU values. Other settings and inherited defaults are not compared. Present means found in inventory, not fully in sync.";

pub(super) fn properties(ui: &mut egui::Ui, live: &LiveResource) {
    let colors = Palette::of(ui);
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(live.color(colors), live.label());
        ui.label(
            RichText::new("Compared with current model")
                .small()
                .color(colors.muted),
        );
    });
    ui.label(&live.resource.detail).on_hover_text(LIMITS);
    if !live.in_draft {
        ui.label("Read only: this resource is not in the editor model.");
    }
    if !live.fresh {
        ui.label("Showing the last observation; comparison is unavailable.");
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
        ui.label(
            RichText::new("— = not specified or not observed")
                .small()
                .color(colors.muted),
        );
    }
}

/// Add inventory-only cards without inventing attachments or editing the YAML.
pub(super) fn augment_topology(
    topology: &mut Topology,
    resources: &BTreeMap<ResourceId, LiveResource>,
) {
    for (id, live) in resources.iter().filter(|(_, live)| !live.in_draft) {
        if topology.nodes.iter().any(|n| n.resources.contains(id)) {
            continue;
        }
        // A referenced external network already has a node; attach its observed
        // identity instead of drawing a second copy of the same network.
        if id.kind == ResourceKind::Network
            && let Some(node) = topology.nodes.iter_mut().find(|n| {
                matches!(n.kind, NodeKind::Network | NodeKind::ExternalNetwork)
                    && n.name == live.resource.name
            })
        {
            node.resources.push(id.clone());
            continue;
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
            fields: vec![
                Field::new("Source", "Runtime inventory; not in editor model"),
                Field::new("Connections", "Not shown; draft has no declaration"),
            ],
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
        let mapped = map_resources(&doc, &stack, true, true);
        let app = &mapped[&ResourceId::new(ResourceKind::Vm, "app")];
        assert_eq!(app.draft["CPUs"], "8");
        assert_eq!(app.resource.observed.as_ref().unwrap()["CPUs"], "2");
        assert_eq!(app.difference(), Difference::Changed);
        assert_eq!(
            applied_status(&stack, true),
            "Host file has changed since the last Up."
        );
        // Undoing the model edit matches inventory.
        doc.undo();
        let mapped = map_resources(&doc, &stack, true, true);
        let app = &mapped[&ResourceId::new(ResourceKind::Vm, "app")];
        assert_eq!(app.difference(), Difference::Present);
    }

    #[test]
    fn distinguishes_missing_unknown_extra_and_aliases_without_inventing_defaults() {
        let mapped = map_resources(&doc(), &stack(), true, true);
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
        let mapped = map_resources(&doc(), &stack, false, false);
        assert!(
            mapped
                .values()
                .all(|r| r.difference() == Difference::Unknown
                    && r.state() == "stale"
                    && !r.enabled)
        );
        assert!(applied_status(&stack, false).contains("unavailable"));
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
            resources: map_resources(&doc, stack, fresh, fresh),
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
        stack.manifest_status = "current".into();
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
        stack.manifest_status = "not applied".into();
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
        stack.manifest_status = "current".into();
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
        state.stack.as_mut().unwrap().manifest_status = "changed".into();
        assert_eq!(status(&state, &saved), "Changes to apply");
        assert!(has_changes(&state, &saved));
        state.fresh = false;
        assert_eq!(status(&state, &saved), "Not compared");
    }

    #[test]
    fn runtime_resources_are_selectable_without_mutating_the_draft_or_inventing_edges() {
        let doc = doc();
        let before = vmctl_viz_core::document_yaml(&doc.config).unwrap();
        let resources = map_resources(&doc, &stack(), true, true);
        let mut topology = manifest::topology(&doc);
        let edges = topology.edges.len();
        augment_topology(&mut topology, &resources);
        let nodes = topology.nodes.len();
        augment_topology(&mut topology, &resources);
        assert_eq!(topology.nodes.len(), nodes);
        assert_eq!(topology.edges.len(), edges);
        topology.validate().unwrap();
        let extra = ResourceId::new(ResourceKind::Vm, "extra");
        let mut graph = crate::graph::Graph::default();
        graph.select_resource(Some(&extra), &topology);
        assert_eq!(graph.selected_resource(&topology, None), Some(extra));
        assert_eq!(vmctl_viz_core::document_yaml(&doc.config).unwrap(), before);
    }
}
