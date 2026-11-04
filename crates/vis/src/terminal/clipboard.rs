// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;

fn modifiers_id() -> egui::Id {
    egui::Id::new("terminal_modifiers_before_frame")
}

pub(super) fn initial_modifiers(ctx: &egui::Context) -> egui::Modifiers {
    ctx.data(|d| d.get_temp(modifiers_id()))
        .unwrap_or_else(|| ctx.input(|i| i.modifiers))
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/src/terminal/clipboard.js")]
extern "C" {
    #[wasm_bindgen(js_name = setTerminalFocus)]
    pub(crate) fn set_terminal_focus(focused: bool, selection: &str);
    #[wasm_bindgen(catch, js_name = copyText)]
    fn copy_text(text: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(catch, js_name = readText)]
    async fn read_text() -> Result<JsValue, JsValue>;
}

pub(super) fn copy(ctx: &egui::Context, text: String) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    #[cfg(not(target_arch = "wasm32"))]
    ctx.copy_text(text);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        copy_text(&text)
            .map_err(|_| "Could not copy. Select the text and use Ctrl+C or Cmd+C.".to_owned())?;
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn paste_target() -> egui::Id {
    egui::Id::new("terminal_clipboard_target")
}

impl Terminal {
    pub(super) fn copy(&mut self, ctx: &egui::Context, all: bool) {
        let text = if all {
            self.displayed_screen().contents()
        } else {
            self.selection
                .as_ref()
                .map_or_else(String::new, Selection::text)
        };
        self.clipboard_notice = copy(ctx, text).err().unwrap_or_default();
    }

    pub(super) fn request_paste(&mut self, ctx: &egui::Context, id: TerminalId) {
        if !self.running {
            return;
        }
        ctx.memory_mut(|m| m.request_focus(screen_id(id)));
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Route the reply to the initiating session even if focus changes.
            ctx.data_mut(|d| d.insert_temp(paste_target(), id));
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            self.clipboard_reads.push_back(rx);
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let result = read_text()
                    .await
                    .map(|value| value.as_string().unwrap_or_default())
                    .map_err(|_| {
                        "Clipboard access is unavailable. Use Ctrl+V or Cmd+V to paste.".to_owned()
                    });
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
    }
}

impl Terminals {
    pub(crate) fn clipboard_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Copy/Cut do not carry modifiers. Replay ModifiersChanged in event
        // order, starting with the previous frame's state: a fast key release
        // can otherwise make Ctrl+C indistinguishable from a menu copy.
        let modifiers = ctx.input(|i| i.modifiers);
        ctx.data_mut(|d| d.insert_temp(modifiers_id(), modifiers));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(id) = ctx.data_mut(|d| d.remove_temp::<TerminalId>(paste_target())) {
            let mut received = false;
            raw.events.retain(|event| {
                if !received && matches!(event, egui::Event::Paste(_)) {
                    received = true;
                    if let Some(terminal) = self.sessions.get_mut(&id) {
                        terminal.queue_event(event);
                    }
                    false
                } else {
                    true
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (ctx, raw);
    }
}
