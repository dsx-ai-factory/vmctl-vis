// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use eframe::egui;
use std::sync::mpsc::{self, Receiver};
pub(super) type Reply<T = serde_json::Value> = Result<T, String>;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Client {
    pub endpoint: String,
    token: String,
}
impl Client {
    pub fn new(endpoint: String, token: String) -> Self {
        Self { endpoint, token }
    }
    pub fn request(
        &self,
        ctx: &egui::Context,
        route: &str,
        body: Option<serde_json::Value>,
    ) -> Receiver<Reply> {
        self.request_with(ctx, route, body, |bytes| {
            serde_json::from_slice(bytes).map_err(|e| e.to_string())
        })
    }

    pub fn request_with<T: Send + 'static>(
        &self,
        ctx: &egui::Context,
        route: &str,
        body: Option<serde_json::Value>,
        decode: impl FnOnce(&[u8]) -> Reply<T> + Send + 'static,
    ) -> Receiver<Reply<T>> {
        let url = format!("{}/api{route}", self.endpoint.trim_end_matches('/'));
        let mut request = if let Some(body) = body {
            ehttp::Request::post_json(url, &body).expect("JSON value serializes")
        } else {
            ehttp::Request::get(url)
        };
        let token = self.token.trim();
        if !token.is_empty() {
            request
                .headers
                .insert("Authorization", format!("Bearer {token}"));
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        ehttp::fetch(request, move |result| {
            profiling::scope!("client.decode_json");
            let result = result.and_then(|response| {
                if response.ok {
                    return decode(&response.bytes);
                }
                let value: serde_json::Value =
                    serde_json::from_slice(&response.bytes).map_err(|_| {
                        format!(
                            "HTTP {}: endpoint did not return launcher JSON",
                            response.status
                        )
                    })?;
                Err(value["error"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("HTTP {}", response.status)))
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        rx
    }
}
