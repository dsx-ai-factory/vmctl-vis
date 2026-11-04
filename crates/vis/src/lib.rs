// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared native and browser stack editor, rendered by egui.
pub mod automation;
mod client;
mod drift;
mod graph;
mod host_file;
mod launcher;
mod live;
#[cfg(not(target_arch = "wasm32"))]
mod native;
mod network;
mod panels;
#[cfg(feature = "profile")]
mod performance;
#[cfg(all(feature = "profile", not(target_arch = "wasm32")))]
pub use performance::native_capture as start_performance_capture;
mod properties;
mod resources;
mod terminal;
mod theme;
mod toolbar;
mod topology_cache;
mod workspace;
mod yaml_preview;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{NativeLifecycle, run};
#[cfg(target_arch = "wasm32")]
pub mod web;
use anyhow::Result;
use eframe::egui::{self, RichText};
use graph::Graph;
pub use graph::export;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};
use theme::Palette;
use vmctl_vis_core::{
    Document, ResourceId, ResourceKind, Topology, manifest,
    schema::{self, StackConfig},
};

struct WorkResult {
    result: Result<Option<PathBuf>>,
    config: StackConfig,
}
struct App {
    driver: Option<Box<dyn automation::Driver>>,
    launcher: launcher::Launcher,
    live: live::EditorLive,
    yaml_export_open: bool,
    doc: Document,
    topology_cache: topology_cache::TopologyCache,
    runtime_topology: drift::RuntimeTopology,
    topology_metrics: Option<(Arc<Topology>, std::collections::BTreeMap<String, usize>)>,
    host_file: host_file::HostFile,
    theme: egui::Theme,
    graph: Graph,
    selected: Option<ResourceId>,
    sidebar_reveal: Option<ResourceId>,
    rename: String,
    filter: String,
    property_filter: String,
    schema: serde_json::Value,
    output: String,
    diagram_open: bool,
    diagram_path: String,
    diagram_format: export::Format,
    png_scale: f32,
    diagram_pending: Option<Receiver<Result<PathBuf>>>,
    #[cfg(not(target_arch = "wasm32"))]
    vm_bin: PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    deadline: Duration,
    pending: Option<Receiver<WorkResult>>,
    status: String,
    status_error: bool,
    workspace: workspace::Workspace,
    #[cfg(not(target_arch = "wasm32"))]
    started: std::time::Instant,
    #[cfg(not(target_arch = "wasm32"))]
    quit_after: Option<Duration>,
    #[cfg(not(target_arch = "wasm32"))]
    lifecycle: NativeLifecycle,
    #[cfg(not(target_arch = "wasm32"))]
    waiting_for_operation: bool,
    confirm_close: bool,
    allow_close: bool,
    #[cfg(target_arch = "wasm32")]
    browser: web::Browser,
}
impl App {
    fn new(cc: &eframe::CreationContext<'_>, doc: Document) -> Self {
        theme::install(&cc.egui_ctx);
        let theme = theme::restore(cc.storage);
        cc.egui_ctx.set_theme(theme);
        let output = doc
            .source
            .as_ref()
            .map(|p| {
                p.with_file_name(format!(
                    "{}.edited.yaml",
                    p.file_stem().unwrap_or_default().to_string_lossy()
                ))
            })
            .unwrap_or_else(|| doc.base.join("stack.yaml"))
            .display()
            .to_string();
        let doc_diagram_path = PathBuf::from(&output)
            .with_extension("svg")
            .display()
            .to_string();
        Self {
            driver: None,
            launcher: launcher::Launcher::default(),
            live: live::EditorLive::default(),
            yaml_export_open: false,
            host_file: host_file::HostFile::new(&doc),
            doc,
            topology_cache: Default::default(),
            runtime_topology: Default::default(),
            topology_metrics: None,
            theme,
            graph: Graph::restore(cc.storage),
            selected: None,
            sidebar_reveal: None,
            rename: String::new(),
            filter: String::new(),
            property_filter: String::new(),
            schema: schema::json_schema(),
            output,
            diagram_open: false,
            diagram_path: doc_diagram_path,
            diagram_format: export::Format::Svg,
            png_scale: 2.0,
            diagram_pending: None,
            #[cfg(not(target_arch = "wasm32"))]
            vm_bin: PathBuf::from("vm"),
            #[cfg(not(target_arch = "wasm32"))]
            deadline: Duration::from_secs(30),
            pending: None,
            status: String::new(),
            status_error: false,
            workspace: workspace::Workspace::restore(cc.storage),
            #[cfg(not(target_arch = "wasm32"))]
            started: std::time::Instant::now(),
            #[cfg(not(target_arch = "wasm32"))]
            quit_after: None,
            #[cfg(not(target_arch = "wasm32"))]
            lifecycle: NativeLifecycle::default(),
            #[cfg(not(target_arch = "wasm32"))]
            waiting_for_operation: false,
            confirm_close: false,
            allow_close: false,
            #[cfg(target_arch = "wasm32")]
            browser: web::Browser::default(),
        }
    }

    fn open_remote_manifest(&mut self, _id: String, manifest: vmctl_vis_api::Manifest) {
        let result = schema::from_yaml(&manifest.yaml).map(|config| {
            let path = PathBuf::from(&manifest.path);
            let mut doc = Document::new(
                config,
                path.parent().unwrap_or(std::path::Path::new(".")).into(),
            );
            doc.source = Some(path.clone());
            self.host_file = host_file::HostFile::new(&doc);
            self.doc = doc;
            self.graph.clear_document();
            self.selected = None;
            self.sidebar_reveal = None;
            self.filter.clear();
            self.property_filter.clear();
            self.workspace.open(workspace::Panel::Topology);
            let output = path.with_file_name(format!(
                "{}.edited.yaml",
                path.file_stem().unwrap_or_default().to_string_lossy()
            ));
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.output = output.display().to_string();
            }
            #[cfg(target_arch = "wasm32")]
            {
                self.output = output
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
            }
            self.diagram_path = PathBuf::from(&self.output)
                .with_extension("svg")
                .display()
                .to_string();
            #[cfg(target_arch = "wasm32")]
            self.browser_live_stack_opened(&_id);
        });
        self.report(result, "Connected.");
    }

    fn diagram_dialog(&mut self, ctx: &egui::Context) {
        if !self.diagram_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Export diagram")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Format");
                    let previous = self.diagram_format;
                    egui::ComboBox::from_id_salt("diagram_format")
                        .selected_text(self.diagram_format.label())
                        .show_ui(ui, |ui| {
                            for format in [
                                export::Format::Svg,
                                export::Format::Png,
                                export::Format::Mermaid,
                            ] {
                                ui.selectable_value(
                                    &mut self.diagram_format,
                                    format,
                                    format.label(),
                                );
                            }
                        });
                    if previous != self.diagram_format {
                        self.diagram_path = PathBuf::from(&self.diagram_path)
                            .with_extension(self.diagram_format.extension())
                            .display()
                            .to_string();
                    }
                });
                if self.diagram_format == export::Format::Png {
                    ui.add(egui::Slider::new(&mut self.png_scale, 0.25..=4.0).text("PNG scale"));
                }
                ui.label(if cfg!(target_arch = "wasm32") {
                    "Download filename"
                } else {
                    "Save to"
                });
                ui.add(egui::TextEdit::singleline(&mut self.diagram_path).desired_width(560.0));
                if ui
                    .add_enabled(
                        self.diagram_pending.is_none(),
                        egui::Button::new("Export diagram"),
                    )
                    .clicked()
                {
                    self.start_diagram_export();
                }
            });
        self.diagram_open &= open;
    }

    fn select(&mut self, id: Option<ResourceId>, topology: &Topology) {
        self.rename = id.as_ref().map(|r| r.name.clone()).unwrap_or_default();
        self.graph.select_resource(id.as_ref(), topology);
        self.selected = id;
        self.property_filter.clear();
    }
    fn open_selected_vm_shell(&mut self, ctx: &egui::Context, state: &live::State) {
        if !self.can_open_selected_terminal(state) {
            return;
        }
        if let Some(id) = &self.selected
            && id.kind == ResourceKind::Vm
        {
            self.live
                .open_terminal(ctx, self.launcher.client(), state, &id.name);
        }
    }
    fn can_open_selected_terminal(&self, state: &live::State) -> bool {
        self.selected.as_ref().is_some_and(|id| {
            id.kind == ResourceKind::Vm
                && terminal::Terminals::can_open(state.stack.as_ref(), &id.name, state.fresh)
        })
    }
    fn terminal_button(&mut self, ui: &mut egui::Ui, state: &live::State) {
        if self
            .selected
            .as_ref()
            .is_some_and(|id| id.kind == ResourceKind::Vm)
        {
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
            if ui
                .add_enabled(
                    self.can_open_selected_terminal(state),
                    egui::Button::new("Open terminal"),
                )
                .on_hover_text(ui.ctx().format_shortcut(&shortcut))
                .clicked()
            {
                self.open_selected_vm_shell(ui.ctx(), state);
            }
        }
    }
    fn report(&mut self, result: Result<()>, success: &str) {
        match result {
            Ok(()) => {
                self.status = success.into();
                self.status_error = false;
            }
            Err(e) => {
                self.status = format!("{e:#}");
                self.status_error = true;
            }
        }
    }
    fn properties(&mut self, ui: &mut egui::Ui, t: &mut Arc<Topology>, state: &live::State) {
        profiling::scope!("editor.properties");
        let colors = Palette::of(ui);
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
        ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);
        ui.spacing_mut().interact_size.y = 22.0;
        ui.add_space(4.0);
        if let Some(id) = &self.selected
            && let Some(live) = self.graph.live.get(id)
        {
            if !live.in_draft {
                ui.heading(&live.resource.name);
                drift::properties(ui, live);
                self.terminal_button(ui, state);
                return;
            }
            egui::CollapsingHeader::new("Runtime comparison")
                .default_open(live.difference() != drift::Difference::Present)
                .show(ui, |ui| drift::properties(ui, live));
            ui.separator();
        }
        if let Some(id) = self.selected.clone().filter(|id| {
            // Presence does not need the JSON form of a potentially large resource.
            match id.kind {
                ResourceKind::Vm => self.doc.config.vms.contains_key(&id.name),
                ResourceKind::Network => self.doc.config.networks.contains_key(&id.name),
                ResourceKind::Device => self.doc.config.devices.contains_key(&id.name),
                ResourceKind::Volume => self.doc.config.volumes.contains_key(&id.name),
                ResourceKind::Image => self.doc.config.images.contains_key(&id.name),
            }
        }) {
            let mut rename = false;
            let mut delete = false;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("...", |ui| {
                        ui.label("Resource name");
                        ui.add(egui::TextEdit::singleline(&mut self.rename).desired_width(200.0));
                        if ui
                            .add_enabled(self.rename != id.name, egui::Button::new("Rename"))
                            .clicked()
                        {
                            rename = true;
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Delete resource").clicked() {
                            delete = true;
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("Resource options");
                    ui.label(RichText::new(id.kind.label()).small().color(colors.muted));
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width().max(0.0), 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(RichText::new(&id.name).size(17.0)).truncate())
                                .on_hover_text(&id.name);
                        },
                    );
                });
            });
            self.terminal_button(ui, state);
            if rename {
                match self.doc.rename(&id, &self.rename) {
                    Ok(next) => {
                        self.graph.remap_resource(&id, &next);
                        let next_topology = manifest::topology(&self.doc);
                        if let (Some(old), Some(new)) = (
                            t.nodes.iter().find(|n| n.resources.contains(&id)),
                            next_topology
                                .nodes
                                .iter()
                                .find(|n| n.resources.contains(&next)),
                        ) {
                            self.graph.remap(&old.id, &new.id);
                        }
                        *t = Arc::new(next_topology);
                        self.selected = Some(next);
                        self.status = "Renamed resource".into();
                        self.status_error = false;
                    }
                    Err(e) => self.report(Err(e), ""),
                }
            }
            if delete {
                let result = self.doc.delete(&id);
                let deleted = result.is_ok();
                self.report(result, "Deleted resource");
                if deleted {
                    self.selected = None;
                    self.graph.selected = None;
                    *t = Arc::new(manifest::topology(&self.doc));
                    return;
                }
            }
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut self.property_filter)
                    .hint_text("Find a property...")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(2.0);
            if let Some(mut value) = self.doc.resource(&id) {
                let schema = self.schema["$defs"][id.kind.schema_name()].clone();
                if properties::panel_form(
                    ui,
                    &mut value,
                    &schema,
                    &self.schema,
                    &format!("{}/{}", id.kind.collection(), id.name),
                    &self.property_filter.to_lowercase(),
                    &self.doc,
                ) {
                    let result = self.doc.replace_resource(&id, value);
                    if result.is_ok() {
                        *t = Arc::new(manifest::topology(&self.doc));
                    }
                    self.report(result, "Edited resource");
                }
            }
        } else if let Some(node) = self.graph.selected.as_ref().and_then(|id| t.node(id)) {
            ui.heading(&node.name);
            ui.label(node.kind.label());
            for field in &node.fields {
                ui.strong(&field.label);
                ui.label(&field.value);
            }
        } else {
            ui.heading("Stack settings");
            // The stack form edits two fields. Keep all resource data and the
            // schema definitions out of its per-frame JSON copies.
            let mut value = serde_json::json!({
                "name": self.doc.config.name,
                "version": self.doc.config.version,
            });
            let schema = serde_json::json!({
                "type": "object",
                "properties": {
                    "name": self.schema["properties"]["name"],
                    "version": self.schema["properties"]["version"],
                },
            });
            if properties::panel_form(
                ui,
                &mut value,
                &schema,
                &self.schema,
                "stack",
                "",
                &self.doc,
            ) {
                match serde_json::from_value::<StackConfig>(value) {
                    Ok(settings) => {
                        let mut config = self.doc.config.clone();
                        config.name = settings.name;
                        config.version = settings.version;
                        self.doc.commit(config);
                        *t = Arc::new(manifest::topology(&self.doc));
                    }
                    Err(e) => self.report(Err(e.into()), ""),
                }
            }
        }
    }
}
impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.live.terminal.clipboard_input(ctx, raw);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.driver.is_some() {
            return;
        }
        theme::save(storage, self.theme);
        self.graph.save_preferences(storage);
        self.workspace.save(storage);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_arch = "wasm32")]
        terminal::clipboard::set_terminal_focus(false, "");
        profiling::finish_frame!();
        profiling::scope!("editor.ui");
        let colors = Palette::of(ui);
        #[cfg(target_arch = "wasm32")]
        self.browser_input(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        self.native_close(ui.ctx());
        #[cfg(target_arch = "wasm32")]
        if ui.input(|i| i.viewport().close_requested()) && self.doc.dirty() && !self.allow_close {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        self.launcher.tick(ui.ctx());
        if let Some(manifest) = self.launcher.take_editor() {
            match manifest {
                Ok((id, manifest)) => self.open_remote_manifest(id, manifest),
                Err(error) => self.report(Err(anyhow::anyhow!(error)), ""),
            }
        }
        if let Some(saved) = self
            .live
            .tick(ui.ctx(), self.launcher.client(), &mut self.doc)
        {
            self.host_file.saved(saved);
        }
        let mut reloaded = false;
        if !self.live.saving() {
            reloaded = self.host_file.tick(ui, &self.launcher, &mut self.doc);
        }
        reloaded |= self.host_file.banner(ui, &mut self.doc);
        if reloaded {
            if self
                .selected
                .as_ref()
                .is_some_and(|id| self.doc.resource(id).is_none())
            {
                self.selected = None;
                self.graph.selected = None;
                self.sidebar_reveal = None;
                self.rename.clear();
            }
            self.report(Ok(()), "Reloaded host file");
        }
        let title = format!("vmctl -- {}", self.doc.name());
        #[cfg(not(target_arch = "wasm32"))]
        if ui.input(|i| i.viewport().title.as_deref() != Some(title.as_str())) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(document) = web_sys::window().and_then(|window| window.document())
            && document.title() != title
        {
            document.set_title(&title);
        }
        self.sync_workspace();
        if let Some(result) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            match result.result {
                Ok(Some(path)) => {
                    self.doc.mark_exported(result.config);
                    self.status = format!("Exported {} · vmctl validation passed", path.display());
                    self.status_error = false;
                }
                Ok(None) => {
                    self.status = if result.config == self.doc.config {
                        "vmctl validation passed"
                    } else {
                        "Previous revision validated"
                    }
                    .into();
                    self.status_error = false;
                }
                Err(e) => self.report(Err(e), ""),
            }
        }
        if let Some(result) = self
            .diagram_pending
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        {
            self.diagram_pending = None;
            match result {
                Ok(path) => self.report(Ok(()), &format!("Exported diagram {}", path.display())),
                Err(e) => self.report(Err(e), ""),
            }
        }
        if !self.live.terminal_has_focus(ui.ctx()) && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
                self.doc.undo();
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)) {
                self.doc.redo();
            }
        }
        if !self.live.terminal_has_focus(ui.ctx())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
        {
            self.yaml_export_open = true;
        }
        if let Some(mut driver) = self.driver.take() {
            let state = live::State::new(&self.launcher, &self.doc, ui);
            let mut controls = automation::AppControls {
                app: self,
                ctx: ui.ctx().clone(),
                live: state,
            };
            driver.tick(&mut controls, ui);
            #[cfg(not(target_arch = "wasm32"))]
            if driver.finished() {
                self.allow_close = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            self.driver = Some(driver);
        }
        // Reproject on document edits; camera movement reuses desired topology.
        // Edit handlers replace this pass's Arc; runtime observations copy on write.
        let mut t = self.topology_cache.get(&self.doc);
        let mut live_state = live::State::new(&self.launcher, &self.doc, ui);
        // A current snapshot must not authorize overwriting unseen host edits.
        live_state.host_file_changed = self.host_file.changed;
        if !self.live.terminal_has_focus(ui.ctx())
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter))
        {
            self.open_selected_vm_shell(ui.ctx(), &live_state);
        }
        self.graph.live = live_state.resources.clone();
        self.runtime_topology.apply(&mut t, &self.graph.live);
        self.graph
            .vni_colors
            .observe(self.live.network.observed_vnis());
        if self.live.network.take_filter_change() {
            // Old flow afterglow must not survive a change of test/endpoints.
            self.graph.clear_traffic();
        }
        self.graph.traffic = self.live.network.traffic(ui.ctx());
        self.toolbar(ui, &mut t, &live_state);
        if self.driver.is_some() || !self.status.is_empty() || !t.diagnostics.is_empty() {
            egui::Panel::bottom("footer").show(ui, |ui| {
                let status = |ui: &mut egui::Ui| {
                    if self.pending.is_some() || self.diagram_pending.is_some() {
                        ui.spinner();
                    }
                    ui.colored_label(
                        if self.status_error {
                            colors.red
                        } else {
                            colors.muted
                        },
                        &self.status,
                    );
                };
                if let Some(driver) = &mut self.driver {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        driver.controls(ui);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), status);
                    });
                } else {
                    ui.horizontal_wrapped(status);
                }
                if !t.diagnostics.is_empty() {
                    egui::CollapsingHeader::new(format!("{} topology issues", t.diagnostics.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for d in &t.diagnostics {
                                ui.colored_label(colors.warning, d);
                            }
                        });
                }
            });
        }
        self.sync_workspace();
        // Temporarily take placement state so panel renderers can freely edit the app.
        let mut workspace = std::mem::take(&mut self.workspace);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                workspace.show(ui, |ui, panel| {
                    self.panel_content(ui, panel, &mut t, &live_state)
                });
            });
        self.workspace = workspace;
        self.sync_workspace();
        self.diagram_dialog(ui.ctx());
        self.launcher.connection_dialog(ui.ctx());
        self.live
            .dialogs(ui.ctx(), &self.launcher.client(), &live_state, &self.doc);
        if self.yaml_export_open {
            let mut open = true;
            egui::Window::new(if cfg!(target_arch = "wasm32") {
                "Download YAML"
            } else {
                "Export YAML"
            })
            .open(&mut open)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.label(if cfg!(target_arch = "wasm32") {
                    "Download filename"
                } else {
                    "Export to"
                });
                ui.add(egui::TextEdit::singleline(&mut self.output).desired_width(520.));
                if ui
                    .add_enabled(self.pending.is_none(), egui::Button::new("Export"))
                    .clicked()
                {
                    self.start_work(true);
                    self.yaml_export_open = false;
                }
            });
            self.yaml_export_open &= open;
        }
        #[cfg(target_arch = "wasm32")]
        self.browser_dialogs(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        self.close_dialog(ui.ctx());
        #[cfg(target_arch = "wasm32")]
        if self.confirm_close {
            egui::Modal::new(egui::Id::new("unsaved")).show(ui.ctx(), |ui| {
                ui.heading("Unexported changes");
                ui.label("Export your stack before closing to keep these changes.");
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() {
                        self.confirm_close = false;
                    }
                    if ui.button("Discard and close").clicked() {
                        self.allow_close = true;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        }
        ui.ctx().request_repaint_after(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod test_support;
