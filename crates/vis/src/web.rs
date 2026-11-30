// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Browser entry point and file I/O. The editor and renderers are shared with native.
use super::*;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = launcherConnection)]
    fn launcher_connection() -> String;
    #[wasm_bindgen(js_name = rememberLauncherConnection)]
    pub(super) fn remember_launcher_connection(endpoint: &str, token: &str);
    #[wasm_bindgen(catch, js_name = chooseYaml)]
    async fn choose_yaml() -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = downloadFile)]
    fn download_file(name: &str, bytes: &[u8], mime: &str) -> std::result::Result<(), JsValue>;
    #[wasm_bindgen(js_name = setDirty)]
    fn set_dirty(dirty: bool);
    #[wasm_bindgen(js_name = selectedStack)]
    fn selected_stack() -> Option<String>;
    #[wasm_bindgen(js_name = setSelectedStack)]
    fn set_selected_stack(id: Option<&str>);
}

#[derive(Default)]
pub(crate) struct Browser {
    picking: bool,
    picked: Rc<RefCell<Option<Result<Option<Document>>>>>,
    replacement: Option<Document>,
    pending_stack: Option<String>,
}

pub async fn start(canvas: web_sys::HtmlCanvasElement) -> std::result::Result<(), JsValue> {
    #[cfg(feature = "profile")]
    crate::performance::browser_capture();
    eframe::WebRunner::new()
        .start(
            canvas,
            eframe::WebOptions {
                renderer: eframe::Renderer::Glow,
                ..Default::default()
            },
            Box::new(|cc| {
                let doc = Document::new(StackConfig::default(), PathBuf::from("Untitled stack"));
                let mut app = App::new(cc, doc);
                if let Ok((endpoint, token)) =
                    serde_json::from_str::<(String, String)>(&launcher_connection())
                {
                    app.launcher.connect(endpoint, token);
                }
                app.output = "stack.yaml".into();
                app.diagram_path = "stack.svg".into();
                app.browser.pending_stack = selected_stack().filter(|id| !id.is_empty());
                Ok(Box::new(app))
            }),
        )
        .await
}

fn js_error(error: JsValue) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        error.as_string().unwrap_or_else(|| format!("{error:?}"))
    )
}

fn download(name: &str, bytes: &[u8], mime: &str) -> Result<()> {
    anyhow::ensure!(
        !name.trim().is_empty()
            && !name.contains(['/', '\\'])
            && !name.chars().any(char::is_control),
        "Use a filename without directories"
    );
    download_file(name, bytes, mime).map_err(js_error)
}

impl App {
    pub(super) fn browser_json_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Topology JSON").clicked() {
            let result = serde_json::to_vec_pretty(&manifest::topology(&self.doc))
                .map_err(anyhow::Error::from)
                .and_then(|bytes| {
                    download(
                        &PathBuf::from(&self.output)
                            .with_extension("json")
                            .display()
                            .to_string(),
                        &bytes,
                        "application/json",
                    )
                });
            self.report(result, "Topology JSON download started");
            ui.close();
        }
    }

    pub(super) fn browser_open_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                !self.browser.picking && self.browser.replacement.is_none(),
                egui::Button::new("Open YAML…"),
            )
            .clicked()
        {
            ui.close();
            self.browser.picking = true;
            let picked = self.browser.picked.clone();
            let ctx = ui.ctx().clone();
            wasm_bindgen_futures::spawn_local(async move {
                let result = async {
                    let file = choose_yaml().await.map_err(js_error)?;
                    if file.is_null() {
                        return Ok(None);
                    }
                    let pair = js_sys::Array::from(&file);
                    let name = pair
                        .get(0)
                        .as_string()
                        .ok_or_else(|| anyhow::anyhow!("file has no name"))?;
                    let bytes = js_sys::Uint8Array::new(&pair.get(1)).to_vec();
                    Document::from_upload(&name, &bytes).map(Some)
                }
                .await;
                *picked.borrow_mut() = Some(result);
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn browser_input(&mut self, ctx: &egui::Context) {
        // Wait for the backend's first observation, including after connecting
        // through the dialog. Its initial snapshot has no inventory yet.
        if !self.doc.dirty()
            && self
                .launcher
                .snapshot()
                .is_some_and(|snapshot| snapshot.observed_at != 0)
            && let Some(id) = self.browser.pending_stack.take()
        {
            if self
                .launcher
                .snapshot()
                .is_some_and(|snapshot| snapshot.stacks.iter().any(|stack| stack.id == id))
            {
                self.launcher.open_manifest(ctx, &id);
            } else {
                self.report(Err(anyhow::anyhow!("Live stack not found: {id}")), "");
            }
        }
        let picked = self.browser.picked.borrow_mut().take();
        if let Some(result) = picked {
            self.browser.picking = false;
            match result {
                Ok(Some(doc)) => self.offer_document(doc),
                Ok(None) => {}
                Err(error) => self.report(Err(error), ""),
            }
        }
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        if !files.is_empty() {
            if files.len() != 1 {
                self.report(Err(anyhow::anyhow!("Open one YAML stack at a time")), "");
            } else if self.browser.replacement.is_some() || self.browser.picking {
                self.report(
                    Err(anyhow::anyhow!("Finish opening the pending stack first")),
                    "",
                );
            } else {
                let file = files[0].clone();
                self.browser.picking = true;
                let picked = self.browser.picked.clone();
                let ctx = ctx.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let result = async {
                        anyhow::ensure!(
                            file.web_file()
                                .is_none_or(|f| f.size() <= 16.0 * 1024.0 * 1024.0),
                            "YAML files must be 16 MiB or smaller"
                        );
                        let bytes = file.bytes_async().await.map_err(anyhow::Error::msg)?;
                        Document::from_upload(&file.path().to_string_lossy(), &bytes).map(Some)
                    }
                    .await;
                    *picked.borrow_mut() = Some(result);
                    ctx.request_repaint();
                });
            }
        }
    }

    fn offer_document(&mut self, doc: Document) {
        if self.doc.dirty() {
            self.browser.replacement = Some(doc);
        } else {
            self.open_document(doc);
        }
    }

    fn open_document(&mut self, doc: Document) {
        self.browser.pending_stack = None;
        set_selected_stack(None);
        let filename = doc
            .source
            .as_ref()
            .expect("uploaded document has a filename");
        self.output = filename
            .with_file_name(format!(
                "{}.edited.yaml",
                filename.file_stem().unwrap_or_default().to_string_lossy()
            ))
            .display()
            .to_string();
        self.diagram_path = PathBuf::from(&self.output)
            .with_extension(self.diagram_format.extension())
            .display()
            .to_string();
        self.status = format!("Opened {}", filename.display());
        self.status_error = false;
        self.host_file = host_file::HostFile::new(&doc);
        self.doc = doc;
        self.graph.clear_document();
        self.selected = None;
        self.sidebar_reveal = None;
        self.rename.clear();
        self.filter.clear();
        self.property_filter.clear();
        self.workspace.open(crate::workspace::Panel::Topology);
        self.diagram_open = false;
    }

    pub(super) fn browser_live_stack_opened(&mut self, id: &str) {
        self.browser.pending_stack = None;
        set_selected_stack(Some(id));
    }

    pub(super) fn start_work(&mut self, _export: bool) {
        let result = vmctl_vis_core::document_yaml(&self.doc.config).and_then(|yaml| {
            download(
                &self.output,
                yaml.as_bytes(),
                "application/yaml;charset=utf-8",
            )
        });
        if result.is_ok() {
            self.doc.mark_exported(self.doc.config.clone());
        }
        self.report(result, "YAML download started");
    }

    pub(super) fn start_diagram_export(&mut self) {
        let result = (|| {
            anyhow::ensure!(
                export::Format::from_path(PathBuf::from(&self.diagram_path).as_path())?
                    == self.diagram_format,
                "Use a .{} filename for {} export",
                self.diagram_format.extension(),
                self.diagram_format.label()
            );
            let topology = manifest::topology(&self.doc);
            let bytes = self.graph.render(
                &topology,
                self.diagram_format,
                export::Options {
                    dark: self.theme == egui::Theme::Dark,
                    png_scale: self.png_scale,
                },
            )?;
            let mime = match self.diagram_format {
                export::Format::Svg => "image/svg+xml",
                export::Format::Png => "image/png",
                export::Format::Mermaid => "text/plain;charset=utf-8",
            };
            download(&self.diagram_path, &bytes, mime)
        })();
        if result.is_ok() {
            self.diagram_open = false;
        }
        self.report(result, "Diagram download started");
    }

    pub(super) fn browser_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(doc) = self.browser.replacement.as_ref() {
            let name = doc.name();
            egui::Modal::new(egui::Id::new("replace-document")).show(ctx, |ui| {
                ui.heading("Unexported changes");
                ui.label(format!(
                    "Download your current YAML before opening {name}, or discard your changes."
                ));
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() {
                        self.browser.replacement = None;
                    }
                    if ui.button("Download current YAML").clicked() {
                        self.start_work(true);
                    }
                    if ui.button("Discard and open").clicked()
                        && let Some(doc) = self.browser.replacement.take()
                    {
                        self.open_document(doc);
                    }
                });
            });
            // After a successful download, opening the pending stack is safe.
            if !self.doc.dirty()
                && let Some(doc) = self.browser.replacement.take()
            {
                self.open_document(doc);
            }
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("drop-overlay"),
            ));
            let rect = ctx.content_rect();
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(220));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drop a YAML stack to open it",
                egui::FontId::proportional(28.0),
                egui::Color32::WHITE,
            );
        }
        set_dirty(self.doc.dirty());
    }
}
