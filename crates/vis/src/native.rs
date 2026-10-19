//! Native window, filesystem exports, and vmctl subprocess validation.
use super::*;
use std::sync::mpsc;
#[cfg(test)]
mod tests;

/// Supplied by the native composition root; the UI has no server dependency.
pub struct NativeLifecycle {
    pub exit_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Freeze new operations and return whether an admitted operation is active.
    pub prepare_close: Box<dyn Fn() -> bool>,
    pub cancel_close: Box<dyn Fn()>,
}
impl Default for NativeLifecycle {
    fn default() -> Self {
        Self {
            exit_requested: Default::default(),
            prepare_close: Box::new(|| false),
            cancel_close: Box::new(|| {}),
        }
    }
}

pub fn run(
    doc: Document,
    vm_bin: PathBuf,
    deadline: Duration,
    quit_after: Option<Duration>,
    connection: (String, String),
    lifecycle: NativeLifecycle,
    automation: Option<crate::automation::Options>,
) -> Result<()> {
    #[cfg(feature = "profile")]
    let _profile = crate::performance::native_capture()?;
    let size = automation
        .as_ref()
        .map_or([1500., 960.], |a| a.viewport.map(|v| v as f32));
    let automated = automation.is_some();
    // eframe reads saved window settings even when persist_window is false.
    // Drivers must neither inherit nor overwrite the user's normal workspace.
    let isolated_storage = automated.then(tempfile::tempdir).transpose()?;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("vmctl -- {}", doc.name()))
        .with_inner_size(size)
        .with_resizable(!automated)
        .with_min_inner_size([1050.0, 700.0]);
    if automated {
        viewport = viewport.with_min_inner_size(size).with_max_inner_size(size);
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        persist_window: !automated,
        persistence_path: isolated_storage
            .as_ref()
            .map(|dir| dir.path().join("state.ron")),
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "vmctl-viz",
        options,
        Box::new(move |cc| {
            #[cfg(feature = "profile")]
            if std::env::var_os("VMCTL_VIZ_TRACE").is_some()
                && let Some(state) = &cc.wgpu_render_state
            {
                eprintln!("Profiling renderer: {:?}", state.adapter.get_info());
            }
            let mut app = App::new(cc, doc);
            if let Some(automation) = automation {
                app.theme = automation.theme;
                cc.egui_ctx.set_theme(app.theme);
                cc.egui_ctx.set_pixels_per_point(1.);
                app.graph = Graph::default();
                app.workspace = workspace::Workspace::default();
                app.driver = Some(automation.driver);
            }
            app.vm_bin = vm_bin;
            app.deadline = deadline;
            app.quit_after = quit_after;
            app.launcher.connect(connection.0, connection.1);
            app.lifecycle = lifecycle;
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("cannot open WebGPU window: {e}"))
}
impl App {
    pub(super) fn native_close(&mut self, ctx: &egui::Context) {
        let forced = self
            .lifecycle
            .exit_requested
            .load(std::sync::atomic::Ordering::Acquire)
            || self.quit_after.is_some_and(|d| self.started.elapsed() >= d);
        if let Some(driver) = &mut self.driver {
            if !driver.finished() && (forced || ctx.input(|i| i.viewport().close_requested())) {
                driver.cancel();
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            return;
        }
        if forced || (self.waiting_for_operation && !(self.lifecycle.prepare_close)()) {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if !self.allow_close && ctx.input(|i| i.viewport().close_requested()) {
            let busy = (self.lifecycle.prepare_close)();
            if self.doc.dirty() || busy {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close = true;
            } else {
                self.allow_close = true;
            }
        }
    }

    pub(super) fn close_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_close || self.allow_close {
            return;
        }
        let busy = (self.lifecycle.prepare_close)();
        let dirty = self.doc.dirty();
        egui::Modal::new(egui::Id::new("close_app")).show(ctx, |ui| {
            ui.heading(if self.waiting_for_operation {
                "Waiting for the operation to finish"
            } else if busy {
                "An operation is still running"
            } else if dirty {
                "Unexported changes"
            } else {
                "Close application"
            });
            if dirty {
                ui.label("Export your stack before closing to keep your edits.");
            }
            if busy {
                ui.label("Closing interrupts the operation. VMs stay running.");
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Keep editing").clicked() {
                    self.confirm_close = false;
                    self.waiting_for_operation = false;
                    (self.lifecycle.cancel_close)();
                }
                if busy
                    && !self.waiting_for_operation
                    && ui
                        .button(if dirty {
                            "Discard edits, wait and close"
                        } else {
                            "Wait and close"
                        })
                        .clicked()
                {
                    self.waiting_for_operation = true;
                }
                let label = match (busy, dirty) {
                    (true, true) => "Discard edits, interrupt and close",
                    (true, false) => "Interrupt and close",
                    (false, true) => "Discard and close",
                    (false, false) => "Close",
                };
                if ui.button(label).clicked() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    pub(super) fn start_diagram_export(&mut self) {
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

    pub(super) fn start_work(&mut self, export: bool) {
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
}
