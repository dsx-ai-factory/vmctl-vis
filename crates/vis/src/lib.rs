//! Shared native and browser stack editor, rendered by egui.
mod client;
mod graph;
mod launcher;
mod live;
#[cfg(not(target_arch = "wasm32"))]
mod native;
mod network;
#[cfg(feature = "profile")]
mod performance;
mod properties;
mod resources;
mod terminal;
mod theme;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{NativeLifecycle, run};
#[cfg(target_arch = "wasm32")]
pub mod web;
use anyhow::Result;
use eframe::egui::{self, RichText};
use graph::Graph;
pub use graph::export;
use std::{path::PathBuf, sync::mpsc::Receiver, time::Duration};
use theme::Palette;
use vmctl_viz_core::{
    Document, ResourceId, ResourceKind, Topology, manifest,
    schema::{self, StackConfig},
};

struct WorkResult {
    result: Result<Option<PathBuf>>,
    config: StackConfig,
}
struct App {
    launcher: launcher::Launcher,
    show_launcher: bool,
    live: live::EditorLive,
    yaml_export_open: bool,
    doc: Document,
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
    yaml: bool,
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
            launcher: launcher::Launcher::default(),
            show_launcher: true,
            live: live::EditorLive::default(),
            yaml_export_open: false,
            doc,
            theme,
            graph: Graph::default(),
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
            yaml: false,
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

    fn open_remote_manifest(&mut self, manifest: vmctl_viz_api::Manifest) {
        let result = schema::from_yaml(&manifest.yaml).map(|config| {
            let path = PathBuf::from(&manifest.path);
            let mut doc = Document::new(
                config,
                path.parent().unwrap_or(std::path::Path::new(".")).into(),
            );
            doc.source = Some(path.clone());
            self.doc = doc;
            self.graph = Graph::default();
            self.selected = None;
            self.sidebar_reveal = None;
            self.filter.clear();
            self.property_filter.clear();
            self.yaml = false;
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
            self.show_launcher = false;
        });
        self.report(result, "Opened the backend manifest in the editor. Launcher actions use the saved file on the host.");
    }

    fn diagram_dialog(&mut self, ctx: &egui::Context) {
        if !self.diagram_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Export diagram").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Format");
                let previous = self.diagram_format;
                egui::ComboBox::from_id_salt("diagram_format").selected_text(self.diagram_format.label()).show_ui(ui, |ui| {
                    for format in [export::Format::Svg, export::Format::Png, export::Format::Mermaid] {
                        ui.selectable_value(&mut self.diagram_format, format, format.label());
                    }
                });
                if previous != self.diagram_format {
                    self.diagram_path = PathBuf::from(&self.diagram_path).with_extension(self.diagram_format.extension()).display().to_string();
                }
            });
            if self.diagram_format == export::Format::Mermaid {
                ui.label("Complete topology with connection labels; Mermaid chooses the layout.");
            } else {
                ui.label("Current layout, resource and link visibility, network focus, and theme; full drawing beyond the viewport.");
                if self.diagram_format == export::Format::Png {
                    ui.add(egui::Slider::new(&mut self.png_scale, 0.25..=4.0).text("PNG scale"));
                }
            }
            ui.label(if cfg!(target_arch = "wasm32") { "Download filename" } else { "Save to" });
            ui.add(egui::TextEdit::singleline(&mut self.diagram_path).desired_width(560.0));
            #[cfg(not(target_arch = "wasm32"))]
            ui.label("Existing files are never overwritten.");
            if ui.add_enabled(self.diagram_pending.is_none(), egui::Button::new("Export diagram")).clicked() {
                self.start_diagram_export();
            }
        });
        self.diagram_open &= open;
    }

    fn select(&mut self, id: Option<ResourceId>, topology: &Topology) {
        if id.is_some() {
            self.yaml = false;
        }
        self.rename = id.as_ref().map(|r| r.name.clone()).unwrap_or_default();
        self.graph.select_resource(id.as_ref(), topology);
        self.selected = id;
        self.property_filter.clear();
    }
    fn open_selected_vm_shell(&mut self, ctx: &egui::Context, state: &live::State) {
        if let Some(id) = &self.selected
            && id.kind == ResourceKind::Vm
        {
            self.live.command(
                ctx,
                self.launcher.client(),
                state,
                live::ResourceCommand::Terminal(id.name.clone()),
            );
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
    fn properties(&mut self, ui: &mut egui::Ui, t: &mut Topology) {
        profiling::scope!("editor.properties");
        let colors = Palette::of(ui);
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
        ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);
        ui.spacing_mut().interact_size.y = 22.0;
        ui.add_space(4.0);
        if let Some(id) = self
            .selected
            .clone()
            .filter(|id| self.doc.resource(id).is_some())
        {
            let mut rename = false;
            let mut delete = false;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("...", |ui| {
                        ui.label("Resource name");
                        ui.add(egui::TextEdit::singleline(&mut self.rename).desired_width(200.0));
                        if ui.add_enabled(self.rename != id.name, egui::Button::new("Rename")).clicked() {
                            rename = true;
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Delete resource")
                            .on_hover_text("Referenced resources must be detached first. Undo restores deletions.")
                            .clicked() {
                            delete = true;
                            ui.close();
                        }
                    }).response.on_hover_text("Resource options");
                    ui.label(RichText::new(id.kind.label()).small().color(colors.muted));
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width().max(0.0), 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| { ui.add(egui::Label::new(RichText::new(&id.name).size(17.0)).truncate()).on_hover_text(&id.name); },
                    );
                });
            });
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
                        *t = next_topology;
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
                    *t = manifest::topology(&self.doc);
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
                        *t = manifest::topology(&self.doc);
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
            ui.add_space(12.0);
            ui.label(RichText::new("Derived reference").color(colors.muted))
                .on_hover_text("Edit the owning resource to change this reference.");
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
                        *t = manifest::topology(&self.doc);
                    }
                    Err(e) => self.report(Err(e.into()), ""),
                }
            }
        }
    }
}
impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        theme::save(storage, self.theme);
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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
        if !self.show_launcher
            && let Some(manifest) = self.launcher.take_editor()
        {
            self.open_remote_manifest(manifest);
        }
        self.live.tick(ui.ctx(), self.launcher.client(), &self.doc);
        if self.show_launcher && !self.confirm_close {
            egui::Panel::top("launcher_header").show(ui, |ui| {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("vmctl").size(22.0).strong());
                    ui.separator();
                    ui.selectable_label(true, "Stacks")
                        .on_hover_text("Launch and observe stacks");
                    if ui.selectable_label(false, "Editor").clicked() {
                        self.show_launcher = false;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if self.theme == egui::Theme::Dark {
                            "Light mode"
                        } else {
                            "Dark mode"
                        };
                        if ui.button(label).clicked() {
                            self.theme = if self.theme == egui::Theme::Dark {
                                egui::Theme::Light
                            } else {
                                egui::Theme::Dark
                            };
                            ui.ctx().set_theme(self.theme);
                        }
                    });
                });
                ui.add_space(10.0);
            });
            if let Some(manifest) = self.launcher.show(ui, !self.doc.dirty()) {
                self.open_remote_manifest(manifest);
            }
            #[cfg(target_arch = "wasm32")]
            self.browser_dialogs(ui.ctx());
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            return;
        }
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
                        "Validation passed for the previous revision; the document has changed"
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
        // One topology per UI pass; edit handlers update this local value when
        // they commit a change. Camera movement never needs extra projections.
        let mut t = manifest::topology(&self.doc);
        let live_state = live::State::new(&self.launcher, &self.doc, ui);
        self.graph.live = live_state.resources.clone();
        self.graph.traffic = self.live.network.traffic(ui.ctx());
        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("vmctl").size(18.0).strong());
                if ui.button("Stacks").clicked() { self.show_launcher = true; }
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{}{}",
                        self.doc.name(),
                        if self.doc.dirty() { " *" } else { "" }
                    ))
                    .size(16.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (label, next_theme) = match self.theme {
                        egui::Theme::Dark => ("Light mode", egui::Theme::Light),
                        egui::Theme::Light => ("Dark mode", egui::Theme::Dark),
                    };
                    if ui
                        .add(egui::Button::new(label).min_size(egui::vec2(100.0, 26.0)))
                        .clicked()
                    {
                        self.theme = next_theme;
                        ui.ctx().set_theme(next_theme);
                        ui.ctx().request_discard("color theme changed");
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            self.pending.is_none(),
                            egui::Button::new(
                                RichText::new(if cfg!(target_arch = "wasm32") { "Download YAML…" } else { "Export YAML…" })
                                    .color(colors.on_accent)
                                    .strong(),
                            )
                            .fill(colors.accent),
                        )
                        .on_hover_text(if cfg!(target_arch = "wasm32") {
                            "Download the current draft. Validate it with vmctl before deployment."
                        } else {
                            "Validate and write a new YAML file. Existing files are not overwritten."
                        })
                        .clicked()
                    {
                        self.yaml_export_open = true;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui
                        .add_enabled(self.pending.is_none(), egui::Button::new("Validate"))
                        .clicked()
                    {
                        self.start_work(false);
                    }
                    #[cfg(target_arch = "wasm32")]
                    self.browser_buttons(ui);
                    if ui
                        .add_enabled(self.doc.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.doc.redo();
                        t = manifest::topology(&self.doc);
                    }
                    if ui
                        .add_enabled(self.doc.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.doc.undo();
                        t = manifest::topology(&self.doc);
                    }
                });
            });
            ui.add_space(6.0);
            self.live.toolbar(ui, &mut self.launcher, &self.doc, &live_state);
            if !self.launcher.connection_error().is_empty() {
                ui.colored_label(colors.warning, self.launcher.connection_error());
            }
            ui.add_space(6.0);
        });
        if !self.status.is_empty() || !t.diagnostics.is_empty() {
            egui::Panel::bottom("footer").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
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
                });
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
        egui::Panel::left("resources")
            .default_size(if live_state.stack.is_some() {
                310.0
            } else {
                210.0
            })
            .min_size(if live_state.stack.is_some() {
                290.0
            } else {
                160.0
            })
            .show(ui, |ui| {
                ui.add_space(10.0);
                ui.strong("Resources");
                ui.menu_button("+ Add resource", |ui| {
                    for kind in ResourceKind::ALL {
                        if ui.button(kind.label()).clicked() {
                            match self.doc.create(kind) {
                                Ok(id) => {
                                    t = manifest::topology(&self.doc);
                                    self.select(Some(id), &t);
                                    self.graph.fit = true;
                                    self.status = "Created resource".into();
                                    self.status_error = false;
                                }
                                Err(e) => self.report(Err(e), ""),
                            }
                            ui.close();
                        }
                    }
                });
                if ui
                    .add_sized(
                        [ui.available_width(), 30.0],
                        egui::Button::selectable(
                            self.selected.is_none() && self.graph.selected.is_none(),
                            (),
                        )
                        .left_text("Stack settings")
                        .stroke(egui::Stroke::NONE)
                        .truncate(),
                    )
                    .clicked()
                {
                    self.select(None, &t);
                }
                ui.separator();
                if let Some(id) = resources::show(
                    ui,
                    &self.doc.resources(),
                    self.selected.as_ref(),
                    &mut self.sidebar_reveal,
                    &mut self.graph,
                ) {
                    self.select(Some(id), &t);
                    self.open_selected_vm_shell(ui.ctx(), &live_state);
                }
            });
        if let Some(command) = self.graph.live_command.take() {
            self.live
                .command(ui.ctx(), self.launcher.client(), &live_state, command);
        }
        egui::Panel::right("properties")
            .default_size(390.0)
            .min_size(310.0)
            .resizable(true)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.selected.clone())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.properties(ui, &mut t);
                    });
            });
        self.live.panel(ui, &self.launcher.client(), &live_state);
        let t = self.graph.visible_topology(&t);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(colors.canvas).inner_margin(14.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.yaml, false, "Topology")
                        .on_hover_text("Drag resources to arrange. Drag empty canvas to pan; scroll to zoom. Double-click a network to focus.");
                    ui.selectable_value(&mut self.yaml, true, "YAML preview");
                    if !self.yaml {
                        if ui.button("Fit").clicked() {
                            self.graph.fit = true;
                        }
                        if ui.button("Layout").clicked() {
                            self.graph.reset();
                        }
                        self.graph.controls(ui, &t);
                        if ui.add_enabled(self.diagram_pending.is_none(), egui::Button::new("Export diagram…")).clicked() {
                            self.diagram_open = true;
                        }
                    }
                });
                if self.yaml {
                    let mut yaml = vmctl_viz_core::document_yaml(&self.doc.config).unwrap_or_default();
                    egui::ScrollArea::both().show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut yaml).code_editor().desired_width(f32::INFINITY).interactive(false));
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Highlight resources...").desired_width(210.0));
                        ui.label(RichText::new(format!("{} resources · {} connections", t.nodes.len(), t.edges.len())).small().color(colors.muted));
                    });
                    let previous = self.graph.selected.clone();
                    let selection_clicked = self.graph.show(ui, &t, &self.filter);
                    if selection_clicked || previous != self.graph.selected {
                        self.selected = self.graph.selected_resource(&t, self.selected.as_ref());
                        self.sidebar_reveal = self.selected.clone();
                        self.open_selected_vm_shell(ui.ctx(), &live_state);
                        self.rename = self.selected.as_ref().map(|r| r.name.clone()).unwrap_or_default();
                        self.property_filter.clear();
                        ui.ctx().request_repaint();
                    }
                }
            });
        self.diagram_dialog(ui.ctx());
        self.launcher.connection_dialog(ui.ctx());
        self.live.dialogs(
            ui.ctx(),
            &self.launcher.client(),
            &live_state,
            self.doc.dirty(),
        );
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
                #[cfg(not(target_arch = "wasm32"))]
                ui.label("Validates with vmctl. Existing files are never overwritten.");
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
