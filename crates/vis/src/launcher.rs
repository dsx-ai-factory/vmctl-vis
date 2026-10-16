use super::client::Reply;
use eframe::egui::{self, RichText};
use std::sync::mpsc::Receiver;
use vmctl_viz_api::{Manifest, Snapshot};

pub(super) struct Launcher {
    endpoint: String,
    token: String,
    draft_endpoint: String,
    draft_token: String,
    connected: bool,
    settings: bool,
    snapshot: Option<Snapshot>,
    poll: Option<Receiver<Reply>>,
    pending: Option<Receiver<Reply>>,
    last_poll: f64,
    received_at: f64,
    error: String,
    editor: Option<Result<Manifest, String>>,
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
            poll: None,
            pending: None,
            last_poll: -100.,
            received_at: 0.,
            error: String::new(),
            editor: None,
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
        self.last_poll = -100.;
        self.error.clear();
        self.editor = None;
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
    #[cfg(test)]
    pub(super) fn set_snapshot_for_test(&mut self, snapshot: Snapshot) {
        self.snapshot = Some(snapshot);
        self.connected = true;
        self.received_at = 1.;
    }
    pub(super) fn connection_error(&self) -> &str {
        &self.error
    }
    pub(super) fn open_connection(&mut self) {
        self.settings = true;
    }
    pub(super) fn open_manifest(&mut self, ctx: &egui::Context, id: &str) {
        if self.pending.is_none() {
            self.pending = Some(self.request(ctx, &format!("/stacks/{id}/manifest"), None));
        }
    }
    pub(super) fn take_editor(&mut self) -> Option<Result<Manifest, String>> {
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
                    self.snapshot = Some(snapshot);
                    self.received_at = time;
                    self.error.clear();
                }
                Err(error) => self.error = error,
            }
        }
        if let Some(reply) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            self.editor = Some(
                reply.and_then(|value| serde_json::from_value(value).map_err(|e| e.to_string())),
            );
            self.last_poll = -100.;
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

    pub(super) fn connection_dialog(&mut self, ctx: &egui::Context) {
        if self.settings {
            let mut open = true;
            egui::Window::new("Backend connection")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("The backend runs on the machine that owns the VMs.");
                    if !self.error.is_empty() {
                        ui.colored_label(super::Palette::of(ui).warning, &self.error);
                    }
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
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        time::Duration,
    };
    use vmctl_viz_api::Action;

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
