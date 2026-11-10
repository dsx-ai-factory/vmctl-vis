// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::client::Reply;
use eframe::egui;
use std::sync::mpsc::Receiver;
use vmctl_vis_api::{Manifest, Snapshot};

pub(super) struct Launcher {
    endpoint: String,
    token: String,
    draft_endpoint: String,
    draft_token: String,
    draft_use_token: bool,
    connected: bool,
    settings: bool,
    snapshot: Option<Snapshot>,
    poll: Option<Receiver<Reply>>,
    pending: Option<(String, Receiver<Reply>)>,
    last_poll: f64,
    received_at: f64,
    error: String,
    editor: Option<Reply<(String, Manifest)>>,
}
impl Default for Launcher {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:8787".into(),
            token: String::new(),
            draft_endpoint: "http://127.0.0.1:8787".into(),
            draft_token: String::new(),
            draft_use_token: false,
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
        self.endpoint = endpoint.trim().trim_end_matches('/').into();
        self.token = token.trim().into();
        #[cfg(target_arch = "wasm32")]
        super::web::remember_launcher_connection(&self.endpoint, &self.token);
        self.draft_endpoint = self.endpoint.clone();
        self.draft_token = self.token.clone();
        self.draft_use_token = !self.token.is_empty();
        self.connected = !self.endpoint.is_empty();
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
            self.pending = Some((
                id.to_owned(),
                self.request(ctx, &format!("/stacks/{id}/manifest"), None),
            ));
        }
    }
    pub(super) fn take_editor(&mut self) -> Option<Reply<(String, Manifest)>> {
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
        if let Some(reply) = self.pending.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            let (id, _) = self.pending.take().unwrap();
            self.editor = Some(reply.and_then(|value| {
                serde_json::from_value(value)
                    .map(|manifest| (id, manifest))
                    .map_err(|e| e.to_string())
            }));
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
                    if !self.error.is_empty() {
                        ui.colored_label(super::Palette::of(ui).warning, &self.error);
                    }
                    ui.label("URL");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft_endpoint).desired_width(430.),
                    );
                    ui.checkbox(&mut self.draft_use_token, "Connection token");
                    if self.draft_use_token {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.draft_token)
                                .password(true)
                                .desired_width(430.),
                        );
                    }
                    if ui
                        .add_enabled(
                            !self.draft_endpoint.trim().is_empty()
                                && (!self.draft_use_token || !self.draft_token.trim().is_empty()),
                            egui::Button::new("Connect"),
                        )
                        .clicked()
                    {
                        let token = if self.draft_use_token {
                            self.draft_token.clone()
                        } else {
                            String::new()
                        };
                        self.connect(self.draft_endpoint.clone(), token);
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
    use vmctl_vis_api::Action;

    #[test]
    fn token_is_off_by_default_and_follows_explicit_connections() {
        let mut launcher = Launcher::default();
        assert!(!launcher.draft_use_token);
        launcher.connect("http://127.0.0.1:8787".into(), "test-token".into());
        assert!(launcher.draft_use_token);
        launcher.connect("http://127.0.0.1:8787".into(), String::new());
        assert!(!launcher.draft_use_token);
        assert!(launcher.draft_token.is_empty());
        assert!(launcher.connected);
        assert!(!launcher.settings);
    }

    #[test]
    fn native_requests_support_optional_auth_and_json_content_type() {
        let mut cases = vec![
            ("/snapshot", None),
            (
                "/stacks",
                Some(serde_json::json!({"path": "/tmp/toy/vm.yaml"})),
            ),
        ];
        for action in [Action::Up, Action::Stop, Action::Restart, Action::Down] {
            cases.push((
                "/stacks/toy/actions",
                Some(serde_json::json!({"action": action})),
            ));
        }
        for token in ["test-token", "", "   "] {
            for (route, body) in cases.iter().cloned() {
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
                        .map_or(0, |(_, value)| value.parse().unwrap());
                    let mut bytes = vec![0; length];
                    reader.read_exact(&mut bytes).unwrap();
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
                    (start, headers, bytes)
                });
                let mut launcher = Launcher::default();
                launcher.connect(endpoint, token.into());
                let ctx = egui::Context::default();
                let reply = if body.is_some() {
                    launcher.request(&ctx, route, body.clone())
                } else {
                    launcher.tick(&ctx);
                    launcher
                        .poll
                        .take()
                        .expect("connected launcher polls without a token")
                };
                reply
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .unwrap();
                let (start, headers, bytes) = capture.join().unwrap();
                let method = if body.is_some() { "POST" } else { "GET" };
                assert_eq!(start, format!("{method} /api{route} HTTP/1.1\r\n"));
                let content_types: Vec<_> = headers
                    .iter()
                    .filter(|(key, _)| key == "content-type")
                    .map(|(_, value)| value.as_str())
                    .collect();
                let auth: Vec<_> = headers
                    .iter()
                    .filter(|(key, _)| key == "authorization")
                    .map(|(_, value)| value.as_str())
                    .collect();
                if token.trim().is_empty() {
                    assert!(auth.is_empty());
                } else {
                    assert_eq!(auth, ["Bearer test-token"]);
                }
                if let Some(body) = body {
                    assert_eq!(content_types, ["application/json"], "body: {body}");
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                        body
                    );
                } else {
                    assert!(bytes.is_empty());
                }
            }
        }
    }
}
