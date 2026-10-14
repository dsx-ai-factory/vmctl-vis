//! Native stack editor, rendered by egui on eframe's WebGPU backend.
mod graph;
mod properties;
mod theme;
use anyhow::Result;
use eframe::egui::{self, RichText};
use graph::Graph;
pub use graph::export;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
use theme::Palette;
use vmctl_viz_core::{
    Document, ResourceId, ResourceKind, Topology, manifest,
    schema::{self, StackConfig},
};

pub fn run(
    doc: Document,
    vm_bin: PathBuf,
    deadline: Duration,
    quit_after: Option<Duration>,
) -> Result<()> {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("vmctl-viz / stack editor")
            .with_inner_size([1500.0, 960.0])
            .with_min_inner_size([1050.0, 700.0]),
        ..Default::default()
    };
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
    eframe::run_native(
        "vmctl-viz",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            let theme = theme::restore(cc.storage);
            cc.egui_ctx.set_theme(theme);
            Ok(Box::new(App {
                doc,
                theme,
                graph: Graph::default(),
                selected: None,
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
                vm_bin,
                deadline,
                pending: None,
                status: String::new(),
                status_error: false,
                yaml: false,
                started: Instant::now(),
                quit_after,
                confirm_close: false,
                allow_close: false,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("cannot open WebGPU window: {e}"))
}
struct WorkResult {
    result: Result<Option<PathBuf>>,
    config: StackConfig,
}
struct App {
    doc: Document,
    theme: egui::Theme,
    graph: Graph,
    selected: Option<ResourceId>,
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
    vm_bin: PathBuf,
    deadline: Duration,
    pending: Option<Receiver<WorkResult>>,
    status: String,
    status_error: bool,
    yaml: bool,
    started: Instant,
    quit_after: Option<Duration>,
    confirm_close: bool,
    allow_close: bool,
}
impl App {
    fn start_diagram_export(&mut self) {
        if self.diagram_pending.is_some() {
            return;
        }
        let path = PathBuf::from(&self.diagram_path);
        match export::Format::from_path(&path) {
            Ok(format) if format == self.diagram_format => {}
            _ => {
                self.report(
                    Err(anyhow::anyhow!(
                        "Use a .{} filename for {} export",
                        self.diagram_format.extension(),
                        self.diagram_format.label()
                    )),
                    "",
                );
                return;
            }
        }
        let graph = self.graph.clone();
        let topology = manifest::topology(&self.doc);
        let options = export::Options {
            dark: self.theme == egui::Theme::Dark,
            png_scale: self.png_scale,
        };
        let (tx, rx) = mpsc::channel();
        self.diagram_pending = Some(rx);
        self.status = format!("Exporting {} diagram...", self.diagram_format.label());
        self.status_error = false;
        self.diagram_open = false;
        std::thread::spawn(move || {
            let _ = tx.send(graph.export(&topology, &path, options));
        });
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
                ui.label("Current layout, network focus, and theme; full drawing beyond the viewport.");
                if self.diagram_format == export::Format::Png {
                    ui.add(egui::Slider::new(&mut self.png_scale, 0.25..=4.0).text("PNG scale"));
                }
            }
            ui.label("Save to");
            ui.add(egui::TextEdit::singleline(&mut self.diagram_path).desired_width(560.0));
            ui.label("Existing files are never overwritten.");
            if ui.add_enabled(self.diagram_pending.is_none(), egui::Button::new("Export diagram")).clicked() {
                self.start_diagram_export();
            }
        });
        self.diagram_open &= open;
    }

    fn select(&mut self, id: Option<ResourceId>, topology: &Topology) {
        self.rename = id.as_ref().map(|r| r.name.clone()).unwrap_or_default();
        self.graph.selected = id
            .as_ref()
            .and_then(|id| topology.nodes.iter().find(|n| n.resources.contains(id)))
            .map(|n| n.id.clone());
        self.graph.reveal_selection(topology);
        self.selected = id;
        self.property_filter.clear();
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
    fn start_work(&mut self, export: bool) {
        if self.pending.is_some() {
            return;
        }
        let job = self.doc.export_job();
        let path = PathBuf::from(&self.output);
        let vm = self.vm_bin.clone();
        let deadline = self.deadline;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = if export {
            "Validating export with vmctl..."
        } else {
            "Validating with vmctl..."
        }
        .into();
        self.status_error = false;
        std::thread::spawn(move || {
            let result = (|| -> Result<Option<PathBuf>> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                rt.block_on(async {
                    if export {
                        job.export(&path, &vm, deadline).await.map(Some)
                    } else {
                        job.validate(&vm, deadline).await.map(|_| None)
                    }
                })
            })();
            let _ = tx.send(WorkResult {
                result,
                config: job.config,
            });
        });
    }
    fn properties(&mut self, ui: &mut egui::Ui, t: &Topology) {
        let colors = Palette::of(ui);
        ui.add_space(8.0);
        if let Some(id) = self
            .selected
            .clone()
            .filter(|id| self.doc.resource(id).is_some())
        {
            ui.heading(&id.name);
            ui.label(RichText::new(id.kind.label()).color(colors.muted));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.rename).desired_width(200.0));
                if ui
                    .add_enabled(self.rename != id.name, egui::Button::new("Rename"))
                    .clicked()
                {
                    match self.doc.rename(&id, &self.rename) {
                        Ok(next) => {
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
                            self.selected = Some(next);
                            self.status = "Renamed resource".into();
                            self.status_error = false;
                        }
                        Err(e) => self.report(Err(e), ""),
                    }
                }
            });
            if ui
                .button("Delete resource")
                .on_hover_text(
                    "Referenced resources must be detached first. Undo restores deletions.",
                )
                .clicked()
            {
                let result = self.doc.delete(&id);
                let deleted = result.is_ok();
                self.report(result, "Deleted resource");
                if deleted {
                    self.selected = None;
                    self.graph.selected = None;
                    return;
                }
            }
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut self.property_filter)
                    .hint_text("Find a property...")
                    .desired_width(f32::INFINITY),
            );
            if let Some(mut value) = self.doc.resource(&id) {
                let schema = self.schema["$defs"][id.kind.schema_name()].clone();
                if properties::form(
                    ui,
                    &mut value,
                    &schema,
                    &self.schema,
                    &format!("{}/{}", id.kind.collection(), id.name),
                    &self.property_filter.to_lowercase(),
                    &self.doc,
                ) {
                    let result = self.doc.replace_resource(&id, value);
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
            let mut value = serde_json::to_value(&self.doc.config).expect("typed document");
            let mut schema = self.schema.clone();
            schema["properties"]
                .as_object_mut()
                .unwrap()
                .retain(|k, _| k == "name" || k == "version");
            if properties::form(
                ui,
                &mut value,
                &schema,
                &self.schema,
                "stack",
                "",
                &self.doc,
            ) {
                match serde_json::from_value(value) {
                    Ok(c) => self.doc.commit(c),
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
        let colors = Palette::of(ui);
        let timed_close = self.quit_after.is_some_and(|d| self.started.elapsed() >= d);
        if timed_close {
            self.allow_close = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ui.input(|i| i.viewport().close_requested()) && self.doc.dirty() && !self.allow_close {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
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
        let t = manifest::topology(&self.doc);
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
                self.doc.undo();
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)) {
                self.doc.redo();
            }
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.start_work(true);
        }
        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("vmctl").size(18.0).strong());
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
                                RichText::new("Export YAML")
                                    .color(colors.on_accent)
                                    .strong(),
                            )
                            .fill(colors.accent),
                        )
                        .on_hover_text("Validate and write a new YAML file. Existing files are not overwritten.")
                        .clicked()
                    {
                        self.start_work(true);
                    }
                    if ui
                        .add_enabled(self.pending.is_none(), egui::Button::new("Validate"))
                        .clicked()
                    {
                        self.start_work(false);
                    }
                    if ui
                        .add_enabled(self.doc.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.doc.redo();
                    }
                    if ui
                        .add_enabled(self.doc.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.doc.undo();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Export to").color(colors.muted));
                ui.add(egui::TextEdit::singleline(&mut self.output).desired_width(640.0));
            });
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
            .default_size(210.0)
            .min_size(160.0)
            .show(ui, |ui| {
                ui.add_space(10.0);
                ui.strong("Resources");
                ui.menu_button("+ Add resource", |ui| {
                    for kind in ResourceKind::ALL {
                        if ui.button(kind.label()).clicked() {
                            match self.doc.create(kind) {
                                Ok(id) => {
                                    let t = manifest::topology(&self.doc);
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
                    .selectable_label(
                        self.selected.is_none() && self.graph.selected.is_none(),
                        "Stack settings",
                    )
                    .clicked()
                {
                    self.select(None, &t);
                }
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let resources = self.doc.resources();
                    for kind in ResourceKind::ALL {
                        let items: Vec<_> = resources.iter().filter(|r| r.kind == kind).collect();
                        if items.is_empty() {
                            continue;
                        }
                        ui.label(
                            RichText::new(format!("{} ({})", kind.label(), items.len()))
                                .small()
                                .color(colors.muted),
                        );
                        for id in items {
                            if ui
                                .selectable_label(self.selected.as_ref() == Some(id), &id.name)
                                .clicked()
                            {
                                self.select(Some(id.clone()), &t);
                            }
                        }
                        ui.add_space(8.0);
                    }
                });
            });
        let t = manifest::topology(&self.doc);
        egui::Panel::right("properties")
            .default_size(390.0)
            .min_size(310.0)
            .resizable(true)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.selected.clone())
                    .show(ui, |ui| {
                        self.properties(ui, &t);
                    });
            });
        let t = manifest::topology(&self.doc);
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
                    self.graph.show(ui, &t, &self.filter);
                    if previous != self.graph.selected {
                        self.selected = self.graph.selected.as_ref().and_then(|id| t.node(id)).and_then(|n| n.resources.first()).cloned();
                        self.rename = self.selected.as_ref().map(|r| r.name.clone()).unwrap_or_default();
                        self.property_filter.clear();
                    }
                }
            });
        self.diagram_dialog(ui.ctx());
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
