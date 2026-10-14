//! Native stack editor, rendered by egui on eframe's WebGPU backend.
mod graph;
mod properties;
mod theme;
use anyhow::Result;
use eframe::egui::{self, RichText};
use graph::Graph;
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
                vm_bin,
                deadline,
                pending: None,
                status: "Ready · choose a resource to edit its properties".into(),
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
        ui.label(RichText::new("PROPERTIES").color(colors.accent).strong());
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
                            self.status = "Renamed resource and its references".into();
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
                self.report(result, "Deleted resource · Undo restores it");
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
            ui.label(
                RichText::new("Checked = explicitly set · unchecked = vmctl default")
                    .small()
                    .color(colors.muted),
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
                    self.report(result, "Edited · validate before export");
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
            ui.label("This node is derived from references in the stack. Edit the owning resource to change it.");
        } else {
            ui.heading("Stack settings");
            ui.label(RichText::new("All resource fields are available in their property forms. Hover ? for schema notes.").color(colors.muted));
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
            ui.separator();
            ui.strong("Canvas legend");
            for kind in [
                vmctl_viz_core::NodeKind::Machine,
                vmctl_viz_core::NodeKind::Network,
                vmctl_viz_core::NodeKind::ExternalNetwork,
                vmctl_viz_core::NodeKind::Device,
                vmctl_viz_core::NodeKind::Volume,
                vmctl_viz_core::NodeKind::Image,
                vmctl_viz_core::NodeKind::Interface,
                vmctl_viz_core::NodeKind::Egress,
            ] {
                ui.colored_label(colors.node(kind), kind.label());
            }
            ui.separator();
            ui.label("NIC edges preserve list order. Device edges identify binding and port. Dependency and power edges have arrows.");
            ui.label("This canvas represents configuration intent. Image defaults, device packages, and host interfaces are resolved by vmctl at deployment.");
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
                ui.label(RichText::new("vmctl").size(24.0).strong());
                ui.label(
                    RichText::new("/ stack editor")
                        .size(24.0)
                        .color(colors.muted),
                );
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{}{}",
                        self.doc.name(),
                        if self.doc.dirty() { " *" } else { "" }
                    ))
                    .size(18.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (label, next_theme) = match self.theme {
                        egui::Theme::Dark => ("Light mode", egui::Theme::Light),
                        egui::Theme::Light => ("Dark mode", egui::Theme::Dark),
                    };
                    if ui
                        .add(egui::Button::new(label).min_size(egui::vec2(100.0, 26.0)))
                        .on_hover_text("Switch between Gruvbox light and dark palettes")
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
                ui.label(
                    RichText::new("Creates a new file after validation")
                        .small()
                        .color(colors.muted),
                );
            });
            ui.add_space(6.0);
        });
        egui::Panel::bottom("footer").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.pending.is_some() {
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
        egui::Panel::left("resources")
            .default_size(210.0)
            .min_size(160.0)
            .show(ui, |ui| {
                ui.add_space(10.0);
                ui.label(RichText::new("RESOURCES").color(colors.accent).strong());
                ui.menu_button("+ Add resource", |ui| {
                    for kind in ResourceKind::ALL {
                        if ui.button(kind.label()).clicked() {
                            match self.doc.create(kind) {
                                Ok(id) => {
                                    let t = manifest::topology(&self.doc);
                                    self.select(Some(id), &t);
                                    self.graph.fit = true;
                                    self.status = "Created resource · edit its properties".into();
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
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(colors.canvas).inner_margin(14.0)).show(ui,|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.yaml,false,"Topology");ui.selectable_value(&mut self.yaml,true,"YAML preview");
                if !self.yaml {if ui.button("Fit").clicked(){self.graph.fit=true;}
                    if ui.button("Layout").clicked(){self.graph.reset();}
                    self.graph.controls(ui,&t);}
            });
            if self.yaml {
                ui.label(RichText::new("Document preview · export preserves path meaning and validates with vmctl").small().color(colors.muted));
                let mut yaml=vmctl_viz_core::document_yaml(&self.doc.config).unwrap_or_default();
                egui::ScrollArea::both().show(ui,|ui|{ui.add(egui::TextEdit::multiline(&mut yaml).code_editor().desired_width(f32::INFINITY).interactive(false));});
            }else {
                ui.horizontal_wrapped(|ui| {ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Highlight resources...").desired_width(210.0));ui.label(RichText::new(format!("{} resources · {} connections",t.nodes.len(),t.edges.len())).small().color(colors.muted));});
                ui.label(RichText::new(self.graph.hint()).size(11.0).color(colors.muted));
                ui.label(RichText::new("Drag to arrange · drag empty canvas to pan · scroll to zoom · click to edit").size(11.0).color(colors.muted));
                let previous=self.graph.selected.clone();self.graph.show(ui,&t,&self.filter);
                if previous!=self.graph.selected {self.selected=self.graph.selected.as_ref().and_then(|id|t.node(id)).and_then(|n|n.resources.first()).cloned();self.rename=self.selected.as_ref().map(|r|r.name.clone()).unwrap_or_default();self.property_filter.clear();}
            }
        });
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
