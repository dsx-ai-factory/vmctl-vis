//! Live editor controls; observations never mutate the editable manifest.
use super::{
    Palette,
    client::{Client, Reply},
    launcher::Launcher,
    terminal::Terminals,
    workspace::Panel,
};
use eframe::egui::{self, RichText};
use std::{collections::BTreeMap, sync::mpsc::Receiver};
use vmctl_viz_api::{Action, JobState, Resource, ResourceKind as ApiResourceKind, Stack};
use vmctl_viz_core::{Document, ResourceId, ResourceKind, schema::StackConfig};

#[derive(Clone)]
pub(super) struct LiveResource {
    pub resource: Resource,
    pub fresh: bool,
    pub enabled: bool,
    pub not_deployed: bool,
    pub in_draft: bool,
    pub draft: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmctl_viz_api::ManifestStatus;
    #[test]
    fn runtime_names_map_to_declarations_and_stale_state_disables_actions() {
        let config = vmctl_viz_core::schema::from_yaml("version: '0.6'\nname: lab\nnetworks:\n  alias:\n    external: true\n    name: existing-lan\nvolumes:\n  data:\n    size: 1GiB\ndevices:\n  chip:\n    image: device\nvms:\n  app:\n    image: vm\n").unwrap();
        let doc = Document::new(config, ".".into());
        let resources = [
            (ApiResourceKind::Vm, "app", "running"),
            (ApiResourceKind::Network, "existing-lan", "present"),
            (ApiResourceKind::Device, "lab/chip", "ready"),
            (ApiResourceKind::Volume, "lab/data", "ready"),
        ]
        .into_iter()
        .map(|(kind, name, state)| Resource {
            kind,
            name: name.into(),
            state: state.into(),
            detail: String::new(),
            declared: true,
            observed: Some(BTreeMap::new()),
        })
        .collect();
        let stack = Stack {
            id: "lab".into(),
            name: "lab".into(),
            path: Some("/vm.yaml".into()),
            discovered: true,
            manifest_status: ManifestStatus::Current,
            manifest_error: None,
            revision: None,
            state: "running".into(),
            resources,
            job: None,
        };
        let live = map_resources(&doc, &stack, true, true);
        assert_eq!(
            live[&ResourceId::new(ResourceKind::Network, "alias")].state(),
            "present"
        );
        assert_eq!(
            live[&ResourceId::new(ResourceKind::Volume, "data")].state(),
            "ready"
        );
        assert_eq!(
            live[&ResourceId::new(ResourceKind::Device, "chip")].state(),
            "ready"
        );
        assert!(
            live[&ResourceId::new(ResourceKind::Vm, "app")]
                .resource
                .supports(Action::Down)
        );
        let stale = map_resources(&doc, &stack, false, false);
        assert!(stale.values().all(|r| r.state() == "stale" && !r.enabled));
    }
}
impl LiveResource {
    pub fn state(&self) -> &str {
        if !self.fresh {
            "stale"
        } else if self.not_deployed && self.resource.state == "absent" {
            "not deployed"
        } else {
            &self.resource.state
        }
    }
}
pub(super) struct State {
    pub stack: Option<Stack>,
    pub resources: BTreeMap<ResourceId, LiveResource>,
    pub fresh: bool,
    pub enabled: bool,
    pub host_file_changed: bool,
}
impl State {
    pub fn new(launcher: &Launcher, doc: &Document, ui: &egui::Ui) -> Self {
        profiling::scope!("live.state");
        let snapshot = launcher.snapshot();
        let stack = snapshot
            .and_then(|s| {
                s.stacks.iter().find(|s| {
                    s.name == doc.name()
                        && s.path.as_deref().map(std::path::Path::new) == doc.source.as_deref()
                        && doc.source.is_some()
                })
            })
            .cloned();
        let fresh = launcher.fresh(ui);
        let enabled = fresh
            && !snapshot.is_some_and(|s| {
                s.stacks
                    .iter()
                    .any(|s| s.job.as_ref().is_some_and(|j| j.state == JobState::Running))
            });
        let resources = stack
            .as_ref()
            .map(|stack| map_resources(doc, stack, fresh, enabled))
            .unwrap_or_default();
        Self {
            stack,
            resources,
            fresh,
            enabled,
            host_file_changed: false,
        }
    }
}
pub(super) fn map_resources(
    doc: &Document,
    stack: &Stack,
    fresh: bool,
    enabled: bool,
) -> BTreeMap<ResourceId, LiveResource> {
    let not_deployed = crate::drift::not_deployed(stack);
    let mut mapped: BTreeMap<_, _> = doc
        .resources()
        .into_iter()
        .map(|id| {
            let (kind, name) = match id.kind {
                ResourceKind::Vm => (ApiResourceKind::Vm, id.name.clone()),
                ResourceKind::Device => (
                    ApiResourceKind::Device,
                    format!("{}/{}", stack.name, id.name),
                ),
                ResourceKind::Volume => (
                    ApiResourceKind::Volume,
                    format!("{}/{}", stack.name, id.name),
                ),
                ResourceKind::Network => (
                    ApiResourceKind::Network,
                    doc.config.networks[&id.name]
                        .name
                        .clone()
                        .unwrap_or_else(|| id.name.clone()),
                ),
                ResourceKind::Image => (ApiResourceKind::Image, id.name.clone()),
            };
            let resource = stack
                .resources
                .iter()
                .find(|r| r.kind == kind && r.name == name)
                .cloned()
                .unwrap_or_else(|| Resource {
                    kind,
                    name,
                    state: "unknown".into(),
                    detail: String::new(),
                    declared: false,
                    observed: None,
                });
            let draft = vmctl_viz_core::comparison::properties(doc, &id);
            (
                id,
                LiveResource {
                    resource,
                    fresh,
                    enabled,
                    not_deployed,
                    in_draft: true,
                    draft,
                },
            )
        })
        .collect();
    for resource in &stack.resources {
        if resource.observed.is_none()
            || mapped
                .values()
                .any(|r| r.resource.kind == resource.kind && r.resource.name == resource.name)
        {
            continue;
        }
        let kind = match resource.kind {
            ApiResourceKind::Vm => ResourceKind::Vm,
            ApiResourceKind::Network => ResourceKind::Network,
            ApiResourceKind::Device => ResourceKind::Device,
            ApiResourceKind::Volume => ResourceKind::Volume,
            ApiResourceKind::Image => continue,
        };
        // Keep runtime identity separate from local aliases, which can collide
        // with a different network's actual name.
        let mut name = resource.name.clone();
        while mapped.contains_key(&ResourceId::new(kind, &name)) {
            name.push_str(" (runtime)");
        }
        mapped.insert(
            ResourceId::new(kind, name),
            LiveResource {
                resource: resource.clone(),
                fresh,
                enabled,
                not_deployed,
                in_draft: false,
                draft: BTreeMap::new(),
            },
        );
    }
    mapped
}
pub(super) fn state_color(colors: Palette, state: &str) -> egui::Color32 {
    match state {
        "running" | "present" | "ready" => colors.green,
        "failed" | "error" => colors.red,
        "unknown" | "stale" | "partial" | "frozen" | "missing" => colors.warning,
        state if state.starts_with("changed") || state.starts_with("runtime only") => {
            colors.warning
        }
        _ => colors.muted,
    }
}
pub(super) fn status_dot(ui: &mut egui::Ui, state: &str, detail: &str) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(10., 24.), egui::Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), 3., state_color(Palette::of(ui), state));
    response.on_hover_text(format!("{state}\n{detail}"));
}
#[derive(Clone)]
pub(super) enum ResourceCommand {
    Action(String, Action),
    Terminal(String),
}
pub(super) fn resource_menu(ui: &mut egui::Ui, live: &LiveResource) -> Option<ResourceCommand> {
    let mut command = None;
    let (response, _) = egui::containers::menu::MenuButton::from_button(
        egui::Button::new(RichText::new("...").color(Palette::of(ui).muted))
            .frame(false)
            .min_size(egui::vec2(24., 24.)),
    )
    .ui(ui, |ui| {
        ui.strong(&live.resource.name);
        for action in [Action::Up, Action::Down, Action::Restart] {
            let hint = match action {
                Action::Down => "Stop VM",
                Action::Up => "Start VM",
                _ => "Restart VM",
            };
            if ui
                .add_enabled(
                    live.enabled && live.resource.supports(action),
                    egui::Button::new(action.label()),
                )
                .on_hover_text(hint)
                .clicked()
            {
                command = Some(ResourceCommand::Action(live.resource.name.clone(), action));
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add_enabled(
                live.fresh && live.resource.has_terminal(),
                egui::Button::new("Open shell"),
            )
            .clicked()
        {
            command = Some(ResourceCommand::Terminal(live.resource.name.clone()));
            ui.close();
        }
    });
    response.on_hover_text("VM actions");
    command
}

#[derive(Clone)]
struct Operation {
    stack: String,
    name: String,
    resource: Option<String>,
    action: Action,
    draft: Option<StackConfig>,
    revision: Option<String>,
}
#[derive(Default)]
pub(super) struct EditorLive {
    pub terminal: Terminals,
    pub network: crate::network::Network,
    pub requested_panel: Option<Panel>,
    confirm: Option<Operation>,
    pending: Option<Receiver<Reply>>,
    notice: String,
    pending_saved: Option<StackConfig>,
    model_cache: Option<StackConfig>,
    pub model_revision: String,
    context: Option<(Client, String)>,
}
impl EditorLive {
    pub fn saving(&self) -> bool {
        self.pending_saved.is_some()
    }
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        client: Client,
        doc: &mut Document,
    ) -> Option<StackConfig> {
        profiling::scope!("live.tick");
        let identity = format!("{}:{:?}", doc.name(), doc.source);
        if self
            .context
            .as_ref()
            .is_some_and(|old| old != &(client.clone(), identity.clone()))
        {
            self.terminal.close(ctx);
            self.requested_panel = None;
            self.network.reset(ctx);
            self.confirm = None;
            self.pending = None;
            self.pending_saved = None;
            self.notice.clear();
        }
        self.context = Some((client, identity));
        self.terminal.tick(ctx);
        self.network.tick(ctx);
        let mut saved = None;
        if let Some(reply) = self.pending.as_ref().and_then(|r| r.try_recv().ok()) {
            self.pending = None;
            self.notice = match reply {
                Ok(_) => {
                    if let Some(config) = self.pending_saved.take() {
                        doc.mark_exported(config.clone());
                        saved = Some(config);
                    }
                    "Operation accepted".into()
                }
                Err(error) => {
                    self.pending_saved = None;
                    format!("Request failed: {error}")
                }
            };
        }
        saved
    }
    pub fn terminal_has_focus(&self, ctx: &egui::Context) -> bool {
        self.terminal.has_focus(ctx)
    }
    pub fn stack_picker(
        &mut self,
        ui: &mut egui::Ui,
        launcher: &mut Launcher,
        doc: &Document,
        state: &State,
    ) {
        ui.menu_button("Open live stack", |ui| {
            if let Some(snapshot) = launcher.snapshot().cloned() {
                if snapshot.stacks.is_empty() {
                    ui.label("No stacks found on this backend.");
                }
                for stack in snapshot.stacks {
                    if ui
                        .add_enabled(!doc.dirty() && state.fresh, egui::Button::new(&stack.name))
                        .clicked()
                    {
                        launcher.open_manifest(ui.ctx(), &stack.id);
                        ui.close();
                    }
                }
                if doc.dirty() {
                    ui.label("Export your draft before replacing this document.");
                }
            } else {
                ui.label("No backend connected");
            }
        });
        if state.stack.is_none()
            && let Some(path) = &doc.source
            && ui
                .add_enabled(
                    state.fresh && self.pending.is_none(),
                    egui::Button::new("Live connect"),
                )
                .clicked()
        {
            self.pending = Some(launcher.client().request(
                ui.ctx(),
                "/stacks",
                Some(serde_json::json!({"path":path})),
            ));
            ui.close();
        }
    }

    pub fn stack_actions(&mut self, ui: &mut egui::Ui, doc: &Document, state: &State) {
        if self.model_cache.as_ref() != Some(&doc.config) {
            self.model_revision = vmctl_viz_core::comparison::revision(&doc.config);
            self.model_cache = Some(doc.config.clone());
        }
        // Rendered in a right-to-left group so the primary action sits before its menu.
        let (response, _) = egui::containers::menu::MenuButton::from_button(
            egui::Button::new("")
                .min_size(egui::vec2(26.0, 28.0))
                .fill(Palette::of(ui).raised),
        )
        .ui(ui, |ui| {
            ui.set_min_width(200.0);
            ui.strong("Stack actions");
            ui.separator();
            for action in [Action::Stop, Action::Down] {
                if action == Action::Down {
                    ui.separator();
                }
                self.action_button(ui, doc, state, action, false);
            }
        });
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Stack actions")
        });
        let center = response.rect.center();
        ui.painter().add(egui::Shape::line(
            vec![
                center + egui::vec2(-4.0, -2.0),
                center + egui::vec2(0.0, 2.0),
                center + egui::vec2(4.0, -2.0),
            ],
            egui::Stroke::new(1.5, Palette::of(ui).text),
        ));
        response.on_hover_text("Stack actions");
        let action = if crate::drift::has_changes(state, &self.model_revision) {
            Action::Restart
        } else {
            Action::Up
        };
        self.action_button(ui, doc, state, action, true);
    }

    fn action_button(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        state: &State,
        action: Action,
        primary: bool,
    ) {
        let apply = primary && action == Action::Restart;
        let available = state.enabled
            && self.pending.is_none()
            && (!primary || !state.host_file_changed)
            && (!primary || state.stack.as_ref().is_some_and(|s| s.revision.is_some()))
            && state.stack.as_ref().is_some_and(|s| {
                s.manifest_error.is_none() || action == Action::Down && s.discovered
            });
        let colors = Palette::of(ui);
        let button = if primary {
            egui::Button::new(
                RichText::new(if apply {
                    "Apply & restart"
                } else {
                    action.label()
                })
                .strong()
                .color(colors.on_accent),
            )
            .fill(colors.accent)
            .min_size(egui::vec2(64.0, 28.0))
        } else if action == Action::Down {
            egui::Button::new(RichText::new("Down…").color(colors.red))
        } else {
            egui::Button::new(format!("{}…", action.label()))
        };
        let hint = if state.stack.is_none() {
            "Connect a stack from File → Live connect"
        } else if !state.fresh {
            "Reconnect to the backend"
        } else if primary && state.host_file_changed {
            "Resolve the host file conflict"
        } else if !state.enabled || self.pending.is_some() {
            "Operation in progress"
        } else {
            ""
        };
        let tooltip = |ui: &mut egui::Ui| {
            if primary {
                crate::drift::tooltip(ui, state, &self.model_revision);
            }
            if !hint.is_empty() {
                ui.label(hint);
            }
        };
        let response = ui.add_enabled(available, button);
        let response = if primary || !hint.is_empty() {
            response.on_hover_ui(tooltip).on_disabled_hover_ui(tooltip)
        } else {
            response
        };
        if response.clicked() {
            let stack = state.stack.as_ref().unwrap();
            self.confirm = Some(Operation {
                stack: stack.id.clone(),
                name: stack.name.clone(),
                resource: None,
                action,
                draft: apply.then(|| doc.config.clone()),
                revision: stack.revision.clone(),
            });
            ui.close();
        }
    }
    pub fn command(
        &mut self,
        ctx: &egui::Context,
        client: Client,
        state: &State,
        command: ResourceCommand,
    ) {
        let Some(stack) = &state.stack else {
            return;
        };
        match command {
            ResourceCommand::Action(resource, action) => {
                self.confirm = Some(Operation {
                    stack: stack.id.clone(),
                    name: stack.name.clone(),
                    resource: Some(resource),
                    action,
                    draft: None,
                    revision: None,
                })
            }
            ResourceCommand::Terminal(name) => {
                self.terminal
                    .activate(ctx, client, stack, &name, state.fresh);
                self.requested_panel = Some(Panel::Terminals);
            }
        }
    }
    pub fn activity(&mut self, ui: &mut egui::Ui, state: &State) {
        if self.pending_saved.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Validating and saving model…");
            });
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(job) = state.stack.as_ref().and_then(|s| s.job.as_ref()) {
            ui.horizontal(|ui| {
                if job.state == JobState::Running {
                    ui.spinner();
                }
                ui.strong(format!(
                    "{} {} · {}",
                    job.action.label(),
                    job.resource.as_deref().unwrap_or("stack"),
                    job.state.label()
                ));
            });
            egui::ScrollArea::both()
                .id_salt("editor_activity_output")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&job.output).monospace()).selectable(true),
                    );
                });
        } else {
            ui.label("No operations");
        }
    }
    pub fn dialogs(&mut self, ctx: &egui::Context, client: &Client, state: &State, dirty: bool) {
        if let Some(operation) = self.confirm.clone() {
            egui::Modal::new(egui::Id::new("editor_live_action")).show(ctx, |ui| {
                let target = operation.resource.as_deref().unwrap_or(&operation.name);
                ui.set_max_width(600.0);
                let label = if operation.draft.is_some() { "Apply & restart" } else { operation.action.label() };
                ui.heading(format!("{label} {target}?"));
                if operation.draft.is_some() {
                    ui.label("Save changes to:");
                    ui.monospace(state.stack.as_ref().and_then(|s| s.path.as_deref()).unwrap_or("Host file unavailable"));
                    ui.label("Restart all VMs. In-memory state is lost; disks are kept.");
                } else {
                    ui.label(match (&operation.resource, operation.action) {
                        (Some(_), Action::Down | Action::Stop) => "Stop VM. Disk is kept.",
                        (Some(_), Action::Up) => "Start VM.",
                        (Some(_), _) => "Restart VM. Disk is kept.",
                        (None, Action::Up) => "Start stack from the saved host file.",
                        (None, Action::Down) => "Delete stack VMs, disks, and owned networks. Named volumes are kept.",
                        _ => "Stop all VMs. Disks are kept.",
                    });
                    if dirty { ui.label("Unapplied editor changes"); }
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { self.confirm = None; }
                    let needs_model = operation.resource.is_none() && matches!(operation.action, Action::Up | Action::Restart);
                    if ui.add_enabled(state.enabled && (!needs_model || !state.host_file_changed) && self.pending.is_none() && state.stack.as_ref().is_some_and(|s| s.id == operation.stack), egui::Button::new(if operation.draft.is_some() { label.to_owned() } else { format!("{} {}", operation.action.label(), if operation.resource.is_some() { "VM" } else { "stack" }) })).clicked() {
                        let (route, body) = if let Some(config) = operation.draft {
                            let yaml = vmctl_viz_core::document_yaml(&config).expect("typed model serializes");
                            self.pending_saved = Some(config);
                            (format!("/stacks/{}/apply", operation.stack), serde_json::json!({"yaml":yaml, "expected_revision":operation.revision}))
                        } else if let Some(name) = operation.resource {
                            (format!("/stacks/{}/resources/actions", operation.stack), serde_json::json!({"name":name,"action":operation.action}))
                        } else { (format!("/stacks/{}/actions", operation.stack), serde_json::json!({"action":operation.action})) };
                        self.pending = Some(client.request(ctx, &route, Some(body)));
                        self.confirm = None; self.requested_panel = Some(Panel::Activity);
                    }
                });
            });
        }
    }
}
