// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Optional terminal observation and input for the shared scenario runner.
use super::*;
use anyhow::{Result, ensure};

#[derive(Default)]
pub(super) struct Observation {
    bytes: Vec<u8>,
    start: u64,
    lost: bool,
}
impl Observation {
    pub fn append(&mut self, bytes: &[u8], truncated: bool) {
        self.lost |= truncated;
        self.bytes.extend_from_slice(bytes);
        const LIMIT: usize = 1024 * 1024;
        if self.bytes.len() > LIMIT {
            let remove = self.bytes.len() - LIMIT;
            self.bytes.drain(..remove);
            self.start += remove as u64;
        }
    }
}
impl Terminals {
    pub(crate) fn automation_cleanup(&self) -> Result<bool> {
        ensure!(
            self.cleanup_error.is_none(),
            "terminal cleanup failed: {}",
            self.cleanup_error.as_deref().unwrap_or_default()
        );
        Ok(self.retiring.is_empty())
    }
    pub(crate) fn automation_open(
        &mut self,
        ctx: &egui::Context,
        client: &Client,
        stack: &Stack,
        name: &str,
        fresh: bool,
    ) -> Result<u64> {
        let id = self
            .new_session(ctx, client, stack, name, fresh)
            .ok_or_else(|| anyhow::anyhow!("terminal unavailable: {name}"))?;
        self.sessions.get_mut(&id).unwrap().observation = Some(Observation::default());
        Ok(id)
    }
    pub(crate) fn automation_ready(&self, id: u64) -> Result<bool> {
        let s = self
            .sessions
            .get(&id)
            .ok_or_else(|| anyhow::anyhow!("terminal closed"))?;
        ensure!(
            !s.failed && s.exit_code.is_none() && (s.busy() || s.running),
            "terminal failed: {}",
            s.notice
        );
        Ok(s.running && s.session.is_some())
    }
    pub(crate) fn automation_focus(&mut self, ctx: &egui::Context, id: u64) -> Result<()> {
        ensure!(self.sessions.contains_key(&id), "terminal closed");
        self.active = Some(id);
        ctx.memory_mut(|m| m.request_focus(screen_id(id)));
        Ok(())
    }
    pub(crate) fn automation_cursor(&self, id: u64) -> Result<u64> {
        let s = self
            .sessions
            .get(&id)
            .ok_or_else(|| anyhow::anyhow!("terminal closed"))?;
        let o = s
            .observation
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("terminal observation unavailable"))?;
        Ok(o.start + o.bytes.len() as u64)
    }
    pub(crate) fn automation_output(&self, id: u64, cursor: u64) -> Result<&[u8]> {
        let s = self
            .sessions
            .get(&id)
            .ok_or_else(|| anyhow::anyhow!("terminal closed"))?;
        let o = s
            .observation
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("terminal observation unavailable"))?;
        ensure!(
            !o.lost && cursor >= o.start,
            "terminal output expired; shorten the wait or reduce command output"
        );
        let offset = usize::try_from(cursor - o.start)?;
        ensure!(offset <= o.bytes.len(), "invalid terminal output cursor");
        Ok(&o.bytes[offset..])
    }
    pub(crate) fn automation_send(&mut self, id: u64, data: &[u8]) -> Result<()> {
        ensure!(self.automation_ready(id)?, "terminal is connecting");
        let s = self.sessions.get_mut(&id).unwrap();
        ensure!(
            s.input.len() + data.len() <= MAX_QUEUED_INPUT,
            "terminal input queue is full"
        );
        s.input.extend(data);
        s.selection = None;
        s.parser.screen_mut().set_scrollback(0);
        Ok(())
    }
    pub(crate) fn automation_key(
        &mut self,
        id: u64,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Result<()> {
        ensure!(self.automation_ready(id)?, "terminal is connecting");
        let s = self.sessions.get_mut(&id).unwrap();
        let bytes = encode(
            &egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            s.parser.screen().application_cursor(),
            s.parser.screen().bracketed_paste(),
        );
        self.automation_send(id, &bytes)
    }
    pub(crate) fn automation_close(&mut self, ctx: &egui::Context, id: u64) {
        self.close_session(ctx, id);
    }
    pub(crate) fn automation_transcript(&self, id: u64) -> String {
        self.sessions
            .get(&id)
            .and_then(|s| s.observation.as_ref())
            .map(|o| String::from_utf8_lossy(&o.bytes).into_owned())
            .unwrap_or_default()
    }
}
