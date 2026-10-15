//! Native window, filesystem exports, and vmctl subprocess validation.
use super::*;
use std::sync::mpsc;

pub fn run(
    doc: Document,
    vm_bin: PathBuf,
    deadline: Duration,
    quit_after: Option<Duration>,
    connection: (String, String),
    editor: bool,
) -> Result<()> {
    #[cfg(feature = "profile")]
    let _profile = crate::performance::native_capture()?;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("vmctl / stacks")
            .with_inner_size([1500.0, 960.0])
            .with_min_inner_size([1050.0, 700.0]),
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
            app.vm_bin = vm_bin;
            app.deadline = deadline;
            app.quit_after = quit_after;
            app.launcher.connect(connection.0, connection.1);
            app.show_launcher = !editor;
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("cannot open WebGPU window: {e}"))
}
impl App {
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
