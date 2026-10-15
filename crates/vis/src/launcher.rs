use super::client::Reply;
use super::{Palette, graph::Graph};
use eframe::egui::{self, RichText};
use std::sync::mpsc::Receiver;
use vmctl_viz_api::*;
use vmctl_viz_core::{Document, Topology, manifest, schema};

#[derive(Clone, Copy)]
enum RequestKind {
    Register,
    Action,
    Editor,
    Topology,
}

pub(super) struct Launcher {
    endpoint: String,
    token: String,
    draft_endpoint: String,
    draft_token: String,
    connected: bool,
    settings: bool,
    snapshot: Option<Snapshot>,
    selected: Option<String>,
    poll: Option<Receiver<Reply>>,
    pending: Option<(RequestKind, Receiver<Reply>)>,
    last_poll: f64,
    received_at: f64,
    error: String,
    notice: String,
    path: String,
    search: String,
    confirm: Option<(String, String, Action)>,
    editor: Option<Manifest>,
    topology: Option<Topology>,
    graph: Graph,
    tab: String,
}
impl Default for Launcher {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:8787".into(),
            token: String::new(),
            draft_endpoint: "http://127.0.0.1:8787".into(),
            draft_token: String::new(),
            connected: false,
            settings: true,
            snapshot: None,
            selected: None,
            poll: None,
            pending: None,
            last_poll: -100.,
            received_at: 0.,
            error: String::new(),
            notice: String::new(),
            path: String::new(),
            search: String::new(),
            confirm: None,
            editor: None,
            topology: None,
            graph: Graph::default(),
            tab: "Resources".into(),
        }
    }
}
impl Launcher {
    pub fn connect(&mut self, endpoint: String, token: String) {
        self.endpoint = endpoint.trim_end_matches('/').into();
        self.token = token;
        self.draft_endpoint = self.endpoint.clone();
        self.draft_token = self.token.clone();
        self.connected = !self.token.trim().is_empty();
        self.settings = !self.connected;
        self.snapshot = None;
        self.poll = None;
        self.pending = None;
        self.selected = None;
        self.last_poll = -100.;
        self.error.clear();
        self.notice.clear();
        self.topology = None;
        self.editor = None;
        self.confirm = None;
    }

    pub(super) fn client(&self) -> super::client::Client {
        super::client::Client::new(self.endpoint.clone(), self.token.clone())
    }
    fn request(
        &self,
        ctx: &egui::Context,
        route: &str,
        body: Option<serde_json::Value>,
    ) -> Receiver<Reply> {
        self.client().request(ctx, route, body)
    }
    pub(super) fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }
    pub(super) fn connection_error(&self) -> &str {
        &self.error
    }
    pub(super) fn open_connection(&mut self) {
        self.settings = true;
    }
    pub(super) fn open_manifest(&mut self, ctx: &egui::Context, id: &str) {
        if self.pending.is_none() {
            self.pending = Some((
                RequestKind::Editor,
                self.request(ctx, &format!("/stacks/{id}/manifest"), None),
            ));
        }
    }
    pub(super) fn take_editor(&mut self) -> Option<Manifest> {
        self.editor.take()
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        let time = ctx.input(|i| i.time);
        if let Some(reply) = self.poll.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.poll = None;
            match reply
                .and_then(|v| serde_json::from_value::<Snapshot>(v).map_err(|e| e.to_string()))
            {
                Ok(snapshot) => {
                    if self.selected.is_none() {
                        self.selected = snapshot.stacks.first().map(|s| s.id.clone());
                    }
                    self.snapshot = Some(snapshot);
                    self.received_at = time;
                    self.error.clear();
                }
                Err(error) => self.error = error,
            }
        }
        if let Some((kind, reply)) = self
            .pending
            .as_ref()
            .and_then(|(kind, rx)| rx.try_recv().ok().map(|v| (*kind, v)))
        {
            self.pending = None;
            match reply {
                Err(error) => self.notice = format!("Request failed: {error}"),
                Ok(value) => {
                    match kind {
                        RequestKind::Register => {
                            self.selected = value["id"].as_str().map(str::to_owned);
                            self.path.clear();
                            self.topology = None;
                            self.notice =
                                "Added to the library. Reading existing deployment state…".into();
                        }
                        RequestKind::Action => {
                            self.notice =
                                "Operation accepted. Output and resources update automatically."
                                    .into()
                        }
                        RequestKind::Editor | RequestKind::Topology => {
                            match serde_json::from_value::<Manifest>(value) {
                                Ok(source) => {
                                    if matches!(kind, RequestKind::Editor) {
                                        self.editor = Some(source);
                                    } else {
                                        match schema::from_yaml(&source.yaml) {
                                            Ok(config) => {
                                                let mut doc = Document::new(
                                                    config,
                                                    std::path::Path::new(&source.path)
                                                        .parent()
                                                        .unwrap_or(std::path::Path::new("."))
                                                        .into(),
                                                );
                                                doc.source = Some(source.path.into());
                                                self.topology = Some(manifest::topology(&doc));
                                                self.graph = Graph::default();
                                                self.tab = "Topology".into();
                                            }
                                            Err(error) => self.notice = error.to_string(),
                                        }
                                    }
                                }
                                Err(error) => self.notice = error.to_string(),
                            }
                        }
                    }
                    self.last_poll = -100.;
                }
            }
        }
        if self.connected && self.poll.is_none() && time - self.last_poll >= 1.0 {
            self.poll = Some(self.request(ctx, "/snapshot", None));
            self.last_poll = time;
        }
    }

    pub(super) fn fresh(&self, ui: &egui::Ui) -> bool {
        self.connected
            && self.error.is_empty()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.observed_at != 0 && s.age_seconds < 30)
            && ui.input(|i| i.time) - self.received_at < 8.0
    }

    pub fn show(&mut self, ui: &mut egui::Ui, can_open_editor: bool) -> Option<Manifest> {
        let colors = Palette::of(ui);
        let fresh = self.fresh(ui);
        egui::Panel::bottom("launcher_connection").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(
                    if fresh { colors.green } else { colors.warning },
                    if fresh {
                        "Connected"
                    } else {
                        "Offline / waiting"
                    },
                );
                ui.label(RichText::new(&self.endpoint).small().color(colors.muted));
                if let Some(s) = &self.snapshot {
                    ui.label(
                        RichText::new(format!("Refreshed {}s ago", s.age_seconds))
                            .small()
                            .color(colors.muted),
                    );
                }
                if ui.button("Connection…").clicked() {
                    self.draft_endpoint = self.endpoint.clone();
                    self.draft_token = self.token.clone();
                    self.settings = true;
                }
            });
            if !self.error.is_empty() {
                ui.colored_label(
                    colors.red,
                    format!(
                        "{} · Showing the last snapshot; actions are disabled.",
                        self.error
                    ),
                );
            }
        });
        egui::Panel::left("stack_library").default_size(260.0).min_size(220.0).show(ui, |ui| {
            ui.add_space(14.);
            ui.horizontal(|ui| {
                ui.heading("Stacks");
                if ui.small_button("Refresh").clicked() { self.last_poll = -100.; }
            });
            ui.label(RichText::new("Your manifests & live deployments").small().color(colors.muted));
            ui.add_space(12.);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Filter stacks…").desired_width(f32::INFINITY));
            ui.add_space(10.);
            egui::ScrollArea::vertical().id_salt("stacks").max_height((ui.available_height() - 180.).max(100.)).show(ui, |ui| {
                if let Some(snapshot) = &self.snapshot {
                    for stack in snapshot.stacks.iter().filter(|s| s.name.to_lowercase().contains(&self.search.to_lowercase())) {
                        let running = stack.job.as_ref().is_some_and(|j| j.state == "running");
                        let label = format!("{}\n{} · {} resources", stack.name, if running { "working" } else { &stack.state }, stack.resources.len());
                        if ui.add_sized([ui.available_width(), 62.], egui::Button::selectable(self.selected.as_deref() == Some(&stack.id), label)).clicked() {
                            self.selected = Some(stack.id.clone());
                            self.topology = None;
                            self.tab = "Resources".into();
                            self.notice.clear();
                        }
                        ui.add_space(4.);
                    }
                }
            });
            ui.add_space(14.);
            ui.separator();
            ui.strong("Add a stack");
            ui.label(RichText::new("Manifest path on the backend host").small().color(colors.muted));
            ui.add(egui::TextEdit::singleline(&mut self.path).hint_text("/path/to/vm.yaml").desired_width(f32::INFINITY));
            if ui.add_enabled(fresh && self.pending.is_none() && !self.path.trim().is_empty(), egui::Button::new("Add / live connect")).clicked() {
                self.pending = Some((RequestKind::Register, self.request(ui.ctx(), "/stacks", Some(serde_json::json!({"path":self.path.trim()})))));
            }
            ui.label(RichText::new("Existing stacks are discovered automatically. Connecting never starts a stack.").small().color(colors.muted));
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(colors.canvas).inner_margin(24.)).show(ui, |ui| {
            let stack = self.snapshot.as_ref().and_then(|s| s.stacks.iter().find(|s| Some(&s.id) == self.selected.as_ref())).cloned();
            if let Some(stack) = stack {
                self.stack_view(ui, &stack, fresh, can_open_editor);
            } else {
                ui.add_space(50.);
                ui.heading("Your stacks, ready to run.");
                ui.add_space(12.);
                ui.label("Add a manifest from the host to launch it, or connect to an existing deployment.");
                ui.label("Stacks started in a terminal appear here automatically.");
                if !self.connected {
                    ui.add_space(16.);
                    ui.label("Start the local launcher service and enter its connection token.");
                    if ui.button("Connect to backend").clicked() { self.settings = true; }
                } else if self.snapshot.is_none() { ui.spinner(); }
            }
        });
        self.connection_dialog(ui.ctx());
        if let Some((id, name, action)) = self.confirm.clone() {
            egui::Modal::new(egui::Id::new("stack_action")).show(ui.ctx(), |ui| {
                ui.heading(format!("{} {name}?", action.label()));
                ui.label(match action {
                    Action::Down => "Remove this stack's VMs and owned networks. VM disks are deleted; named volumes are retained.",
                    Action::Restart => "Stop the stack's VMs, then run Up using the saved manifest. Disks and networks are preserved.",
                    Action::Stop => "Stop the stack's VMs. Keep their disks, networks, and volumes.",
                    Action::Up => "Apply the saved manifest on the backend host. Changed VMs may be stopped and restarted.",
                });
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { self.confirm = None; }
                    if ui.add_enabled(fresh && self.pending.is_none(), egui::Button::new(format!("{} stack", action.label()))).clicked() {
                        self.pending = Some((RequestKind::Action, self.request(ui.ctx(), &format!("/stacks/{id}/actions"), Some(serde_json::json!({"action":action})))));
                        self.confirm = None;
                        self.tab = "Activity".into();
                    }
                });
            });
        }
        self.editor.take()
    }

    pub(super) fn connection_dialog(&mut self, ctx: &egui::Context) {
        if self.settings {
            let mut open = true;
            egui::Window::new("Backend connection")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("The backend runs on the machine that owns the VMs.");
                    ui.label("URL");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft_endpoint).desired_width(430.),
                    );
                    ui.label("Connection token");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft_token)
                            .password(true)
                            .desired_width(430.),
                    );
                    ui.label(
                        RichText::new(
                            "Use the token printed by vmctl-viz-server. It stays in memory.",
                        )
                        .small(),
                    );
                    if ui
                        .add_enabled(
                            !self.draft_token.trim().is_empty(),
                            egui::Button::new("Connect"),
                        )
                        .clicked()
                    {
                        self.connect(self.draft_endpoint.clone(), self.draft_token.clone());
                    }
                });
            self.settings &= open;
        }
    }

    fn stack_view(&mut self, ui: &mut egui::Ui, stack: &Stack, fresh: bool, can_open_editor: bool) {
        let colors = Palette::of(ui);
        ui.horizontal(|ui| {
            ui.heading(RichText::new(&stack.name).size(28.));
            ui.add_space(10.);
            badge(ui, if fresh { &stack.state } else { "stale" });
        });
        ui.add_space(6.);
        ui.label(
            RichText::new(stack.path.as_deref().unwrap_or("Manifest unavailable"))
                .color(colors.muted),
        );
        ui.label(
            RichText::new(if stack.discovered {
                "Connected to an existing vmctl deployment"
            } else {
                "Saved in your stack library"
            })
            .small()
            .color(colors.muted),
        );
        ui.label(
            RichText::new(format!("Manifest: {}", stack.manifest_status))
                .small()
                .color(if stack.manifest_status == "changed" {
                    colors.warning
                } else {
                    colors.muted
                }),
        );
        ui.add_space(18.);
        let busy = self.snapshot.as_ref().is_some_and(|s| {
            s.stacks
                .iter()
                .any(|s| s.job.as_ref().is_some_and(|j| j.state == "running"))
        });
        ui.horizontal(|ui| {
            for action in [Action::Up, Action::Stop, Action::Restart, Action::Down] {
                let enabled = fresh
                    && !busy
                    && self.pending.is_none()
                    && (stack.manifest_error.is_none()
                        || action == Action::Down && stack.discovered);
                let label = RichText::new(action.label());
                let label = if action == Action::Up {
                    label.color(colors.on_accent)
                } else {
                    label
                };
                let button = egui::Button::new(label).min_size(egui::vec2(86., 32.));
                let button = if action == Action::Up {
                    button.fill(colors.accent)
                } else {
                    button
                };
                if ui.add_enabled(enabled, button).clicked() {
                    self.confirm = Some((stack.id.clone(), stack.name.clone(), action));
                }
            }
            ui.separator();
            if ui
                .add_enabled(
                    fresh
                        && can_open_editor
                        && stack.manifest_error.is_none()
                        && self.pending.is_none(),
                    egui::Button::new("Open in editor"),
                )
                .on_hover_text("Open the host manifest. Export any current editor changes first.")
                .clicked()
            {
                self.pending = Some((
                    RequestKind::Editor,
                    self.request(ui.ctx(), &format!("/stacks/{}/manifest", stack.id), None),
                ));
            }
        });
        if let Some(error) = &stack.manifest_error {
            ui.colored_label(colors.warning, error);
        }
        if !self.notice.is_empty() {
            ui.add_space(6.);
            ui.label(&self.notice);
        }
        if let Some(snapshot) = &self.snapshot
            && !snapshot.warnings.is_empty()
        {
            egui::CollapsingHeader::new(format!(
                "{} observation warnings",
                snapshot.warnings.len()
            ))
            .show(ui, |ui| {
                for warning in &snapshot.warnings {
                    ui.colored_label(colors.warning, warning);
                }
            });
        }
        ui.add_space(18.);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, "Resources".into(), "Resources");
            ui.selectable_value(&mut self.tab, "Activity".into(), "Activity");
            if ui
                .add_enabled(
                    stack.manifest_error.is_none() && self.pending.is_none(),
                    egui::Button::selectable(self.tab == "Topology", "Topology"),
                )
                .clicked()
            {
                self.pending = Some((
                    RequestKind::Topology,
                    self.request(ui.ctx(), &format!("/stacks/{}/manifest", stack.id), None),
                ));
            }
        });
        ui.separator();
        match self.tab.as_str() {
            "Activity" => {
                if let Some(job) = &stack.job {
                    ui.horizontal(|ui| {
                        if job.state == "running" {
                            ui.spinner();
                        }
                        ui.strong(format!("{} · {}", job.action.label(), job.state));
                    });
                    ui.label(
                        RichText::new("Latest operation · live output · last 64 KiB")
                            .small()
                            .color(colors.muted),
                    );
                    egui::ScrollArea::both()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&job.output).monospace())
                                    .selectable(true),
                            );
                        });
                } else {
                    ui.label("No operations in this session. Resources update even when changed from a terminal.");
                }
            }
            "Topology" => {
                ui.horizontal(|ui| {
                    ui.label("Declared topology · live state is shown in Resources");
                    if ui.button("Fit").clicked() {
                        self.graph.fit = true;
                    }
                });
                if let Some(topology) = &self.topology {
                    self.graph.show(ui, topology, "");
                }
            }
            _ => {
                ui.label(
                    RichText::new(
                        "Observed host state. “Present” confirms inventory, not guest health.",
                    )
                    .small()
                    .color(colors.muted),
                );
                ui.add_space(12.);
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("live_resources")
                            .striped(true)
                            .num_columns(4)
                            .spacing([26., 14.])
                            .min_col_width(90.)
                            .show(ui, |ui| {
                                for title in ["RESOURCE", "KIND", "STATE", "DETAIL"] {
                                    ui.label(RichText::new(title).small().color(colors.muted));
                                }
                                ui.end_row();
                                for resource in &stack.resources {
                                    ui.strong(&resource.name);
                                    ui.label(&resource.kind);
                                    badge(ui, if fresh { &resource.state } else { "stale" });
                                    ui.vertical(|ui| {
                                        ui.label(&resource.detail);
                                        if !resource.declared {
                                            ui.label(
                                                RichText::new(
                                                    "Observed resource outside the loaded manifest",
                                                )
                                                .small()
                                                .color(colors.warning),
                                            );
                                        }
                                    });
                                    ui.end_row();
                                }
                            });
                        if stack.resources.is_empty() {
                            ui.label("No resources observed or declared.");
                        }
                    });
            }
        }
    }
}

fn badge(ui: &mut egui::Ui, state: &str) {
    let colors = Palette::of(ui);
    let color = match state {
        "running" | "ready" | "present" => colors.green,
        "failed" | "error" => colors.red,
        "unknown" | "partial" | "frozen" | "stale" => colors.warning,
        _ => colors.muted,
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8., 14.), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3., color);
        ui.label(RichText::new(state).color(color));
    });
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        time::Duration,
    };

    #[test]
    fn json_mutations_send_one_content_type_over_native_http() {
        let mut cases = vec![("/stacks", serde_json::json!({"path": "/tmp/toy/vm.yaml"}))];
        for action in [Action::Up, Action::Stop, Action::Restart, Action::Down] {
            cases.push(("/stacks/toy/actions", serde_json::json!({"action": action})));
        }
        for (route, body) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let capture = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut start = String::new();
                reader.read_line(&mut start).unwrap();
                let mut headers = Vec::new();
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (key, value) = line.split_once(':').unwrap();
                    headers.push((key.to_ascii_lowercase(), value.trim().to_owned()));
                }
                let length: usize = headers
                    .iter()
                    .find(|(key, _)| key == "content-length")
                    .unwrap()
                    .1
                    .parse()
                    .unwrap();
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
                (start, headers, bytes)
            });
            let mut launcher = Launcher::default();
            launcher.connect(endpoint, "test-token".into());
            let reply = launcher.request(&egui::Context::default(), route, Some(body.clone()));
            reply
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            let (start, headers, bytes) = capture.join().unwrap();
            assert_eq!(start, format!("POST /api{route} HTTP/1.1\r\n"));
            let content_types: Vec<_> = headers
                .iter()
                .filter(|(key, _)| key == "content-type")
                .map(|(_, value)| value.as_str())
                .collect();
            assert_eq!(content_types, ["application/json"], "body: {body}");
            assert!(headers.contains(&("authorization".into(), "Bearer test-token".into())));
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                body
            );
        }
    }
}
