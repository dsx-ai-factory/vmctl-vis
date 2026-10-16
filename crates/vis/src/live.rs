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
use vmctl_viz_api::{Action, Resource, Stack};
use vmctl_viz_core::{Document, ResourceId, ResourceKind};

#[derive(Clone)]
pub(super) struct LiveResource {
    pub resource: Resource,
    pub fresh: bool,
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runtime_names_map_to_declarations_and_stale_state_disables_actions() {
        let config = vmctl_viz_core::schema::from_yaml("version: '0.6'\nname: lab\nnetworks:\n  alias:\n    external: true\n    name: existing-lan\nvolumes:\n  data:\n    size: 1GiB\ndevices:\n  chip:\n    image: device\nvms:\n  app:\n    image: vm\n").unwrap();
        let doc = Document::new(config, ".".into());
        let resources = [
            ("VM", "app", "running"),
            ("Network", "existing-lan", "present"),
            ("Device", "lab/chip", "ready"),
            ("Volume", "lab/data", "ready"),
        ]
        .into_iter()
        .map(|(kind, name, state)| Resource {
            kind: kind.into(),
            name: name.into(),
            state: state.into(),
            detail: String::new(),
            declared: true,
        })
        .collect();
        let stack = Stack {
            id: "lab".into(),
            name: "lab".into(),
            path: Some("/vm.yaml".into()),
            discovered: true,
            manifest_status: "current".into(),
            manifest_error: None,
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
        if self.fresh {
            &self.resource.state
        } else {
            "stale"
        }
    }
}
pub(super) struct State {
    pub stack: Option<Stack>,
    pub resources: BTreeMap<ResourceId, LiveResource>,
    pub fresh: bool,
    pub enabled: bool,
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
                    .any(|s| s.job.as_ref().is_some_and(|j| j.state == "running"))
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
        }
    }
}
fn map_resources(
    doc: &Document,
    stack: &Stack,
    fresh: bool,
    enabled: bool,
) -> BTreeMap<ResourceId, LiveResource> {
    doc.resources()
        .into_iter()
        .filter_map(|id| {
            let (kind, name) = match id.kind {
                ResourceKind::Vm => ("VM", id.name.clone()),
                ResourceKind::Device => ("Device", format!("{}/{}", stack.name, id.name)),
                ResourceKind::Volume => ("Volume", format!("{}/{}", stack.name, id.name)),
                ResourceKind::Network => (
                    "Network",
                    doc.config.networks[&id.name]
                        .name
                        .clone()
                        .unwrap_or_else(|| id.name.clone()),
                ),
                ResourceKind::Image => ("Image", id.name.clone()),
            };
            stack
                .resources
                .iter()
                .find(|r| r.kind == kind && r.name == name)
                .map(|r| {
                    (
                        id,
                        LiveResource {
                            resource: r.clone(),
                            fresh,
                            enabled,
                        },
                    )
                })
        })
        .collect()
}
pub(super) fn state_color(colors: Palette, state: &str) -> egui::Color32 {
    match state {
        "running" | "present" | "ready" => colors.green,
        "failed" | "error" => colors.red,
        "unknown" | "stale" | "partial" | "frozen" => colors.warning,
        _ => colors.muted,
    }
}
pub(super) fn badge(ui: &mut egui::Ui, state: &str) {
    let color = state_color(Palette::of(ui), state);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8., 14.), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3., color);
    ui.label(RichText::new(state).small().color(color));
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
                Action::Down => "Stop this VM and preserve its disk, networks, and volumes.",
                Action::Up => "Start this existing VM. Use stack Up to create missing VMs.",
                _ => "Stop and start this VM; preserve its disk.",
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
        if live.resource.state == "absent" {
            ui.label("Use stack Up to create this VM from the manifest.");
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
}
#[derive(Default)]
pub(super) struct EditorLive {
    pub terminal: Terminals,
    pub network: crate::network::Network,
    pub requested_panel: Option<Panel>,
    confirm: Option<Operation>,
    pending: Option<Receiver<Reply>>,
    notice: String,
    context: Option<(Client, String)>,
}
impl EditorLive {
    pub fn tick(&mut self, ctx: &egui::Context, client: Client, doc: &Document) {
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
            self.notice.clear();
        }
        self.context = Some((client, identity));
        self.terminal.tick(ctx);
        self.network.tick(ctx);
        if let Some(reply) = self.pending.as_ref().and_then(|r| r.try_recv().ok()) {
            self.pending = None;
            self.notice = match reply {
                Ok(_) => "Operation accepted. Live state and output update below.".into(),
                Err(error) => format!("Request failed: {error}"),
            };
        }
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
                        .on_hover_text("Open this backend manifest in the editor")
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
                ui.label("Connect to a backend to see its stacks.");
            }
        });
        if state.stack.is_none()
            && let Some(path) = &doc.source
            && ui
                .add_enabled(
                    state.fresh && self.pending.is_none(),
                    egui::Button::new("Live connect"),
                )
                .on_hover_text(
                    "Register this saved manifest on the backend host; no resources are started.",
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
        // Rendered in a right-to-left group so the primary action sits before its menu.
        let (response, _) = egui::containers::menu::MenuButton::from_button(
            egui::Button::new("")
                .min_size(egui::vec2(26.0, 28.0))
                .fill(Palette::of(ui).raised),
        )
        .ui(ui, |ui| {
            ui.set_min_width(200.0);
            ui.strong("Stack actions");
            ui.label(RichText::new("Uses the saved host manifest").small());
            if doc.dirty() {
                ui.colored_label(Palette::of(ui).warning, "Draft changes are not deployed.");
            }
            ui.separator();
            for action in [Action::Stop, Action::Restart, Action::Down] {
                if action == Action::Down {
                    ui.separator();
                }
                self.action_button(ui, state, action, false);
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
        response.on_hover_text("More stack actions: Stop, Restart, Down");
        self.action_button(ui, state, Action::Up, true);
    }

    fn action_button(&mut self, ui: &mut egui::Ui, state: &State, action: Action, primary: bool) {
        let available = state.enabled
            && self.pending.is_none()
            && state.stack.as_ref().is_some_and(|s| {
                s.manifest_error.is_none() || action == Action::Down && s.discovered
            });
        let colors = Palette::of(ui);
        let button = if primary {
            egui::Button::new(RichText::new("▶ Up").strong().color(colors.on_accent))
                .fill(colors.accent)
                .min_size(egui::vec2(64.0, 28.0))
        } else if action == Action::Down {
            egui::Button::new(RichText::new("Down…").color(colors.red))
        } else {
            egui::Button::new(format!("{}…", action.label()))
        };
        let hint = if state.stack.is_none() {
            "Open a live stack or register the saved manifest from File → Live connect."
        } else if !state.fresh {
            "The backend is stale or unavailable. Reconnect before running stack actions."
        } else if !state.enabled || self.pending.is_some() {
            "Wait for the current operation to finish."
        } else {
            "Review this action before running it on the saved host manifest. Draft changes are not deployed."
        };
        if ui
            .add_enabled(available, button)
            .on_hover_text(hint)
            .clicked()
        {
            let stack = state.stack.as_ref().unwrap();
            self.confirm = Some(Operation {
                stack: stack.id.clone(),
                name: stack.name.clone(),
                resource: None,
                action,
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
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if let Some(job) = state.stack.as_ref().and_then(|s| s.job.as_ref()) {
            ui.horizontal(|ui| {
                if job.state == "running" {
                    ui.spinner();
                }
                ui.strong(format!(
                    "{} {} · {}",
                    job.action.label(),
                    job.resource.as_deref().unwrap_or("stack"),
                    job.state
                ));
                ui.label(RichText::new("Latest operation").small());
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
            ui.label("No operations in this session. Changes made with vmctl appear in the live resource indicators.");
        }
    }
    pub fn dialogs(&mut self, ctx: &egui::Context, client: &Client, state: &State, dirty: bool) {
        if let Some(operation) = self.confirm.clone() {
            egui::Modal::new(egui::Id::new("editor_live_action")).show(ctx, |ui| {
                let target = operation.resource.as_deref().unwrap_or(&operation.name);
                ui.heading(format!("{} {target}?", operation.action.label()));
                ui.label(match (&operation.resource, operation.action) {
                    (Some(_), Action::Down | Action::Stop) => "Stop this VM. Its disk, networks, and volumes are preserved.",
                    (Some(_), Action::Up) => "Start this existing VM using its current configuration.",
                    (Some(_), _) => "Stop and start this VM. Its disk is preserved.",
                    (None, Action::Down) => "Delete this stack's VMs and their disks, and remove owned networks. Named volumes are retained.",
                    (None, Action::Stop) => "Stop all VMs in this stack and preserve their disks.",
                    (None, _) => "Prepare images automatically: reuse cached images, build declared recipes, and download missing images. Then apply the saved manifest on the backend host. Progress appears in Activity. Running VMs may be restarted.",
                });
                if dirty { ui.colored_label(Palette::of(ui).warning, "Your editor draft is not applied by this operation."); }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { self.confirm = None; }
                    if ui.add_enabled(state.enabled && self.pending.is_none() && state.stack.as_ref().is_some_and(|s| s.id == operation.stack), egui::Button::new(format!("{} {}", operation.action.label(), if operation.resource.is_some() { "VM" } else { "stack" }))).clicked() {
                        let (route, body) = if let Some(name) = operation.resource {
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
