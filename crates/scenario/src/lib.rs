// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared, nonblocking scenario execution. Only the native adapter accesses files
//! and processes; the runner uses UI time, app actions, and an artifact sink.
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
mod network;
mod playback;
mod script;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail, ensure};
use config::{Action, Chapter, Config, NetworkColor, Pacing, Panel, Selector, Slide, Step};
use playback::{Mode, Playback};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use vmctl_viz_vis::automation::{
    Controls, Driver, Panel as ToolPanel, TerminalId, TrafficColor, TrafficFilter,
};

pub(crate) trait Artifacts {
    fn tick(&mut self, ctx: &egui::Context, elapsed: f64) -> Result<()>;
    fn ready(&self) -> bool;
    fn start_recording(&mut self) -> Result<()> {
        Ok(())
    }
    fn screenshot(&mut self, name: &str) -> Result<()>;
    fn screenshot_pending(&self) -> bool;
    fn event(&mut self, event: &Value) -> Result<()>;
    /// Retain the final evidence frame while sessions are released.
    fn freeze(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn annotate(&mut self, _chapter: &Chapter) -> Result<()> {
        Ok(())
    }
    fn slide(&mut self, _slide: &Slide) -> Result<()> {
        Ok(())
    }
    fn finish(&mut self, report: Value) -> Result<()>;
    fn finished(&mut self) -> Option<Result<()>>;
}

struct Command {
    cursor: u64,
    expected: i32,
}
struct Terminal {
    id: TerminalId,
    cursor: u64,
    command: Option<Command>,
    output: Option<script::Output>,
    output_cursor: u64,
    opened_step: usize,
}
pub(crate) struct Runner {
    config: Config,
    artifacts: Box<dyn Artifacts>,
    nonce: String,
    start: Option<f64>,
    index: usize,
    entered: Option<f64>,
    active_entered: f64,
    applied: bool,
    settle_until: f64,
    terminals: BTreeMap<String, Terminal>,
    transcripts: BTreeMap<String, String>,
    sessions: Vec<Value>,
    capture: Option<String>,
    snapshots: BTreeMap<String, network::Baseline>,
    packet_baseline: Option<network::Baseline>,
    evidence: Option<Value>,
    rows: Vec<Value>,
    failure: Option<String>,
    finishing: Option<f64>,
    submitted: bool,
    cleanup_started: bool,
    playback: Playback,
    done: bool,
    last_wait: String,
}
impl Runner {
    pub(crate) fn new(config: Config, artifacts: Box<dyn Artifacts>, nonce: String) -> Self {
        Self {
            playback: Playback::new(config.presentation.start_paused),
            config,
            artifacts,
            nonce,
            start: None,
            index: 0,
            entered: None,
            active_entered: 0.,
            applied: false,
            settle_until: 0.,
            terminals: BTreeMap::new(),
            transcripts: BTreeMap::new(),
            sessions: vec![],
            capture: None,
            snapshots: BTreeMap::new(),
            packet_baseline: None,
            evidence: None,
            rows: vec![],
            failure: None,
            finishing: None,
            submitted: false,
            cleanup_started: false,
            done: false,
            last_wait: String::new(),
        }
    }
    fn stop(&mut self) {
        if !self.done && self.finishing.is_none() {
            self.failure = Some("Stopped".into());
        }
    }
    pub(crate) fn controls(&mut self, ui: &mut egui::Ui) {
        let paused = self.playback.mode == Mode::Paused;
        if self.finishing.is_none() {
            let now = ui.input(|i| i.time);
            ui.menu_button("...", |ui| {
                if ui
                    .add_enabled(paused, egui::Button::new("Run to end"))
                    .clicked()
                {
                    self.change_mode(Mode::RunToEnd, now);
                    ui.close();
                }
                if ui.button("Stop").clicked() {
                    self.stop();
                    ui.close();
                }
            })
            .response
            .on_hover_text("Scenario controls");
            if ui
                .small_button(if paused { "Continue" } else { "Break" })
                .clicked()
            {
                self.change_mode(if paused { Mode::Continue } else { Mode::Paused }, now);
            }
            if ui
                .add_enabled(
                    paused && self.index < self.config.steps.len(),
                    egui::Button::new("Next").small(),
                )
                .clicked()
            {
                self.change_mode(Mode::Next, now);
            }
            ui.separator();
        }
        ui.small(self.progress());
        let index = if self.entered.is_none() && paused {
            self.index.checked_sub(1)
        } else {
            Some(self.index.min(self.config.steps.len() - 1))
        };
        let description = self.description(index, ui.input(|i| i.time));
        ui.add_sized(
            egui::vec2(ui.available_width().min(240.), ui.spacing().interact_size.y),
            egui::Label::new(egui::RichText::new(description).small()).truncate(),
        );
    }
    fn description(&mut self, index: Option<usize>, now: f64) -> String {
        let Some(index) = index else {
            return self.config.name.clone();
        };
        let step = &self.config.steps[index];
        let action = if let Action::Hold(duration) = step.action {
            let remaining = if index < self.index {
                0.
            } else if self.entered.is_some() {
                (duration.0 - (self.playback.time(now) - self.active_entered)).max(0.)
            } else {
                duration.0
            };
            format!("hold {}s", remaining.ceil() as u64)
        } else {
            step.action.name().to_owned()
        };
        match &step.id {
            Some(id) => format!("{id} · {action}"),
            None => action,
        }
    }
    fn progress(&self) -> String {
        let (state, count) = if self.finishing.is_some() {
            ("Finishing", self.rows.len())
        } else if self.playback.mode == Mode::Paused {
            if self.entered.is_some() {
                ("Paused at", self.index + 1)
            } else if self.index == 0 {
                ("Ready", 0)
            } else {
                ("Paused after", self.index)
            }
        } else {
            ("Running", (self.index + 1).min(self.config.steps.len()))
        };
        format!("{state} {count}/{}", self.config.steps.len())
    }
    fn playback_event(&mut self, elapsed: f64) {
        if let Err(error) = self.artifacts.event(&json!({
            "event":"playback_changed", "time":elapsed,
            "mode":self.playback.mode.name(), "completed_steps":self.index,
            "active_step":self.entered.map(|_| self.index + 1),
        })) {
            self.failure.get_or_insert_with(|| error.to_string());
        }
    }
    fn change_mode(&mut self, mode: Mode, now: f64) {
        self.playback.set_mode(mode, now);
        // Explicit advancement should not wait for an inter-step demo delay.
        if mode != Mode::Paused {
            self.settle_until = self.playback.time(now);
        }
        if let Some(start) = self.start {
            self.playback_event(now - start);
        }
    }
    fn update(&mut self, host: &mut dyn Controls, ui: &egui::Ui) {
        if self.done {
            return;
        }
        let ctx = ui.ctx();
        let now = ctx.input(|i| i.time);
        if self.start.is_none() {
            self.playback_event(0.);
        }
        let start = *self.start.get_or_insert(now);
        let elapsed = now - start;
        let active_time = self.playback.time(now);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
            1. / f64::from(self.config.recording.fps),
        ));
        if let Err(error) = self.artifacts.tick(ctx, elapsed) {
            self.failure
                .get_or_insert_with(|| format!("Recording: {error:#}"));
        }
        if self.finishing.is_some() {
            self.finalize(host, elapsed);
            return;
        }
        if self.failure.is_some() {
            self.begin_finish(host, ctx, elapsed);
            return;
        }
        if let Err(error) = self.observe_commands(host) {
            self.failure = Some(format!("Terminal observation: {error:#}"));
            return;
        }
        if !self.artifacts.ready() {
            if self.entered.is_some() {
                let step = self.config.steps[self.index].clone();
                let deadline = step.timeout.unwrap_or(self.config.defaults.timeout).0;
                if self.playback.mode != Mode::Paused
                    && active_time - self.active_entered > deadline
                {
                    self.fail_step(
                        &step,
                        elapsed,
                        format!("Recording did not produce its first frame within {deadline}s"),
                    );
                }
            } else if elapsed > self.config.defaults.timeout.0 {
                self.failure = Some("Recording did not produce its first frame".into());
            }
            return;
        }
        if self.playback.mode == Mode::Paused {
            return;
        }
        if self.index == self.config.steps.len() {
            self.begin_finish(host, ctx, elapsed);
            return;
        }
        let step = self.config.steps[self.index].clone();
        if self.entered.is_some() {
            let deadline = step.timeout.unwrap_or(self.config.defaults.timeout).0;
            // Presentation holds are explicit durations, independent of action deadlines.
            if !matches!(step.action, Action::Hold(_))
                && active_time - self.active_entered > deadline
            {
                self.fail_step(
                    &step,
                    elapsed,
                    format!("Timed out after {deadline}s: {}", self.last_wait),
                );
                return;
            }
        }
        if active_time < self.settle_until {
            return;
        }
        if self.entered.is_none() {
            self.entered = Some(elapsed);
            self.active_entered = active_time;
            self.last_wait = format!("waiting for {}", step.action.name());
            if let Err(error) = self.artifacts.event(&json!({"event":"step_started", "time":elapsed, "step":self.index + 1, "id":step.id, "action":step.action.name()})) {
                self.fail_step(&step, elapsed, error.to_string());
                return;
            }
        }
        match self.execute(host, &step.action, active_time) {
            Ok(true) => {
                let mut row = json!({"step":self.index + 1, "id":step.id, "action":step.action.name(), "status":"passed", "started":self.entered, "finished":elapsed});
                if let Some(evidence) = self.evidence.take() {
                    row["evidence"] = evidence;
                }
                if let Err(error) = self
                    .artifacts
                    .event(&json!({"event":"step_finished", "result":row}))
                {
                    self.fail_step(&step, elapsed, error.to_string());
                    return;
                }
                self.rows.push(row);
                self.index += 1;
                self.entered = None;
                self.applied = false;
                self.packet_baseline = None;
                self.settle_until = active_time
                    + if self.config.presentation.pacing == Pacing::Demo {
                        0.25
                    } else {
                        0.
                    };
                if (step.breakpoint && self.playback.mode != Mode::RunToEnd)
                    || self.playback.mode == Mode::Next
                {
                    self.change_mode(Mode::Paused, now);
                }
            }
            Ok(false) => {}
            Err(error) => self.fail_step(&step, elapsed, format!("{error:#}")),
        }
    }
    fn fail_step(&mut self, step: &Step, elapsed: f64, error: String) {
        let mut row = json!({"step":self.index + 1, "id":step.id, "action":step.action.name(), "status":"failed", "started":self.entered, "finished":elapsed, "error":error});
        if let Some(evidence) = self.evidence.take() {
            row["evidence"] = evidence;
        }
        let _ = self
            .artifacts
            .event(&json!({"event":"step_finished", "result":row}));
        self.rows.push(row);
        self.failure = Some(format!(
            "Step {} ({}): {error}",
            self.index + 1,
            step.id.as_deref().unwrap_or(step.action.name())
        ));
    }
    fn begin_finish(&mut self, host: &mut dyn Controls, ctx: &egui::Context, elapsed: f64) {
        // Cancellation and recorder/observation failures can happen between
        // dispatches. Pair the started step with a failed result in those cases.
        if self.entered.is_some()
            && let Some(error) = self.failure.clone()
            && self
                .rows
                .last()
                .is_none_or(|row| row["step"] != self.index + 1)
        {
            let step = self.config.steps[self.index].clone();
            self.fail_step(&step, elapsed, error);
        }
        if self.failure.is_none() {
            let pending: Vec<_> = self
                .terminals
                .iter()
                .filter(|(_, t)| t.command.is_some())
                .map(|(alias, _)| alias.clone())
                .collect();
            for alias in pending {
                match self.command_done(host, &alias) {
                    Ok(true) => {}
                    Ok(false) => {
                        self.failure = Some(format!(
                            "Unfinished command in {alias}; add terminal.wait or terminal.close"
                        ));
                        break;
                    }
                    Err(error) => {
                        self.failure = Some(error.to_string());
                        break;
                    }
                }
            }
        }
        // Capture evidence before closing any owned sessions.
        for (alias, terminal) in &self.terminals {
            let transcript = host.terminal_transcript(terminal.id);
            self.transcripts
                .entry(alias.clone())
                .or_default()
                .push_str(&transcript);
            self.sessions.push(
                json!({"alias":alias, "opened_step":terminal.opened_step, "transcript":transcript}),
            );
        }
        if let Err(error) = self.artifacts.screenshot(if self.failure.is_some() {
            "failure.png"
        } else {
            "final.png"
        }) {
            self.failure.get_or_insert_with(|| error.to_string());
        }
        self.finishing = Some(elapsed);
        ctx.request_repaint();
    }
    fn finalize(&mut self, host: &mut dyn Controls, elapsed: f64) {
        if !self.submitted {
            if self.artifacts.screenshot_pending() && elapsed - self.finishing.unwrap() < 10. {
                return;
            }
            if self.artifacts.screenshot_pending() {
                self.failure
                    .get_or_insert_with(|| "Final screenshot timed out".into());
            }
            if !self.cleanup_started {
                match self.artifacts.freeze() {
                    Ok(false) if elapsed - self.finishing.unwrap() < 25. => return,
                    Ok(true) => {}
                    Ok(false) => {
                        self.failure
                            .get_or_insert_with(|| "Recorder stop timed out".into());
                    }
                    Err(error) => {
                        self.failure
                            .get_or_insert_with(|| format!("Recorder stop: {error:#}"));
                    }
                }
                for terminal in self.terminals.values() {
                    host.terminal_close(terminal.id);
                }
                if self.capture.is_some() {
                    host.capture_close();
                }
                self.cleanup_started = true;
            }
            match host.cleanup_complete() {
                Ok(true) => {}
                Ok(false) if elapsed - self.finishing.unwrap() < 20. => return,
                Ok(false) => {
                    self.failure
                        .get_or_insert_with(|| "Session cleanup timed out".into());
                }
                Err(error) => {
                    self.failure
                        .get_or_insert_with(|| format!("Session cleanup: {error:#}"));
                }
            }
            let result = json!({
                "version":1, "name":self.config.name, "status":if self.failure.is_some() { "failed" } else { "passed" },
                "error":self.failure, "duration_seconds":elapsed, "steps":self.rows, "terminal_transcripts":self.transcripts,
                "terminal_sessions":self.sessions,
                "coverage":"app_actions", "source":self.config.source,
            });
            if let Err(error) = self.artifacts.finish(result) {
                self.failure.get_or_insert_with(|| error.to_string());
            }
            self.submitted = true;
        }
        if let Some(result) = self.artifacts.finished() {
            if let Err(error) = result {
                self.failure.get_or_insert_with(|| error.to_string());
            }
            self.done = true;
        }
    }
    fn terminal(&self, alias: &str) -> Result<&Terminal> {
        self.terminals
            .get(alias)
            .ok_or_else(|| anyhow::anyhow!("unknown terminal: {alias}"))
    }
    fn observe_commands(&mut self, host: &dyn Controls) -> Result<()> {
        for terminal in self.terminals.values_mut() {
            let Some(command) = &mut terminal.command else {
                continue;
            };
            let observation = terminal.output.as_mut().unwrap();
            if observation.result.is_some() {
                continue;
            }
            let output = host.terminal_output(terminal.id, command.cursor)?;
            observation.push(output);
            command.cursor += output.len() as u64;
        }
        Ok(())
    }
    fn command_done(&mut self, host: &dyn Controls, alias: &str) -> Result<bool> {
        self.observe_commands(host)?;
        let terminal = self.terminal(alias)?;
        let command = terminal
            .command
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no pending command in {alias}"))?;
        if let Some(code) = terminal.output.as_ref().and_then(|output| output.result) {
            ensure!(
                code == command.expected,
                "terminal {alias}: expected exit {}, got {code}",
                command.expected
            );
            self.terminals.get_mut(alias).unwrap().command = None;
            return Ok(true);
        }
        host.terminal_ready(terminal.id)?;
        Ok(false)
    }
    fn execute(
        &mut self,
        host: &mut dyn Controls,
        action: &Action,
        active_time: f64,
    ) -> Result<bool> {
        let first = !self.applied;
        match action {
            Action::StartRecording(_) => {
                if first {
                    self.artifacts.start_recording()?;
                }
                return Ok(self.artifacts.ready());
            }
            Action::Chapter(v) => {
                if first {
                    self.artifacts.annotate(v)?;
                }
            }
            Action::Slide(v) => {
                if first {
                    self.artifacts.slide(v)?;
                }
            }
            Action::Deselect(_) => {
                if first {
                    host.deselect();
                }
            }
            Action::Focus(v) => {
                if first {
                    host.focus(&v.resource.id())?;
                }
            }
            Action::Select(v) => {
                if first {
                    host.select(
                        &v.resources.iter().map(Selector::id).collect::<Vec<_>>(),
                        v.others,
                        v.inverse,
                    )?;
                }
            }
            Action::Fit(v) => {
                if first {
                    host.fit(&v.resources.iter().map(Selector::id).collect::<Vec<_>>())?;
                }
            }
            Action::Panel(panel) | Action::MaximizePanel(panel) | Action::ClosePanel(panel) => {
                if first {
                    let panel = match panel {
                        Panel::Resources => ToolPanel::Resources,
                        Panel::Properties => ToolPanel::Properties,
                        Panel::Topology => ToolPanel::Topology,
                        Panel::Yaml => ToolPanel::Yaml,
                        Panel::Activity => ToolPanel::Activity,
                        Panel::Terminal => ToolPanel::Terminal,
                        Panel::Network => ToolPanel::Network,
                    };
                    if matches!(action, Action::MaximizePanel(_)) {
                        host.panel_maximize(panel);
                    } else if matches!(action, Action::ClosePanel(_)) {
                        host.panel_close(panel);
                    } else {
                        host.panel(panel);
                    }
                }
            }
            Action::RestorePanel(_) => {
                if first {
                    host.panel_restore();
                }
            }
            Action::SetProperty(v) => {
                if first {
                    let id = v.resource.id();
                    let mut value = host
                        .resource(&id)
                        .ok_or_else(|| anyhow::anyhow!("resource not found: {}", id.name))?;
                    set_property(&mut value, &v.path, v.value.clone())?;
                    host.replace_resource(&id, value)?;
                }
            }
            Action::ExpectProperty(v) => {
                let value = host
                    .resource(&v.resource.id())
                    .ok_or_else(|| anyhow::anyhow!("resource not found: {}", v.resource.name))?;
                let actual = value.pointer(&v.path);
                ensure!(
                    actual == Some(&v.equals),
                    "{} {}: expected {}, got {}",
                    v.resource.name,
                    v.path,
                    v.equals,
                    actual.unwrap_or(&Value::Null)
                );
            }
            Action::Wait(v) => {
                let state = host.resource_state(&v.resource.id());
                self.last_wait = format!(
                    "{}: expected {}, got {}",
                    v.resource.name,
                    v.state,
                    state.as_deref().unwrap_or("unavailable")
                );
                return Ok(state.as_deref() == Some(&v.state));
            }
            Action::OpenTerminal(v) => {
                if first {
                    self.last_wait = format!("{}: waiting for a running VM", v.resource.name);
                    let Some(id) = host.terminal_open(&v.resource.id())? else {
                        return Ok(false);
                    };
                    self.terminals.insert(
                        v.alias.clone(),
                        Terminal {
                            id,
                            cursor: 0,
                            command: None,
                            output: None,
                            output_cursor: 0,
                            opened_step: self.index + 1,
                        },
                    );
                    self.applied = true;
                }
                return host.terminal_ready(self.terminal(&v.alias)?.id);
            }
            Action::RunTerminal(v) => {
                if first {
                    let terminal = self.terminal(&v.terminal)?;
                    ensure!(
                        terminal.command.is_none(),
                        "terminal {} already has a pending command; use terminal.wait",
                        v.terminal
                    );
                    let id = terminal.id;
                    let marker = format!("vmctl-{}-{}", self.nonce, self.index);
                    let body = v
                        .command
                        .as_ref()
                        .or(v.script.as_ref())
                        .ok_or_else(|| anyhow::anyhow!("script file was not loaded"))?;
                    let bytes = script::command(
                        body,
                        &v.interpreter,
                        &marker,
                        v.clear.unwrap_or(self.config.defaults.terminal_clear),
                    );
                    let cursor = host.terminal_cursor(id)?;
                    host.terminal_focus(id)?;
                    host.terminal_send(id, bytes.as_bytes())?;
                    let terminal = self.terminals.get_mut(&v.terminal).unwrap();
                    terminal.cursor = cursor;
                    terminal.output = Some(script::Output::new(&marker));
                    terminal.output_cursor = 0;
                    terminal.command = Some(Command {
                        cursor,
                        expected: v.expect_exit,
                    });
                    self.applied = true;
                    return Ok(false);
                }
                self.last_wait = format!("{}: waiting for command exit", v.terminal);
                return if v.wait {
                    self.command_done(host, &v.terminal)
                } else {
                    Ok(true)
                };
            }
            Action::WaitTerminal(alias) => {
                self.last_wait = format!("{alias}: waiting for command exit");
                return self.command_done(host, alias);
            }
            Action::SendTerminal(v) => {
                if first {
                    let id = self.terminal(&v.terminal)?.id;
                    let cursor = host.terminal_cursor(id)?;
                    if v.focus {
                        host.terminal_focus(id)?;
                    }
                    host.terminal_send(id, v.text.as_bytes())?;
                    let terminal = self.terminals.get_mut(&v.terminal).unwrap();
                    terminal.cursor = cursor;
                    if terminal.command.is_none() {
                        terminal.output = None;
                    }
                    terminal.output_cursor =
                        terminal.output.as_ref().map_or(0, script::Output::cursor);
                }
            }
            Action::KeyTerminal(v) => {
                if first {
                    let (key, modifiers) = terminal_key(v.key);
                    host.terminal_key(self.terminal(&v.terminal)?.id, key, modifiers)?;
                }
            }
            Action::ExpectTerminal(v) => {
                let terminal = self.terminal(&v.terminal)?;
                let command = match v.source {
                    Some(config::TerminalExpectSource::Command) => true,
                    Some(config::TerminalExpectSource::Terminal) => false,
                    None => terminal.output.is_some(),
                };
                let output = if command {
                    terminal
                        .output
                        .as_ref()
                        .ok_or_else(|| {
                            anyhow::anyhow!("no tracked command output in {}", v.terminal)
                        })?
                        .after(terminal.output_cursor)?
                } else {
                    host.terminal_output(terminal.id, terminal.cursor)?
                };
                let matched = String::from_utf8_lossy(output).contains(&v.contains);
                self.last_wait = format!("{}: waiting for {:?}", v.terminal, v.contains);
                return Ok(matched);
            }
            Action::CloseTerminal(alias) => {
                if first {
                    let terminal = self
                        .terminals
                        .remove(alias)
                        .ok_or_else(|| anyhow::anyhow!("unknown terminal: {alias}"))?;
                    let transcript = host.terminal_transcript(terminal.id);
                    self.transcripts
                        .entry(alias.clone())
                        .or_default()
                        .push_str(&transcript);
                    self.sessions.push(json!({"alias":alias, "opened_step":terminal.opened_step, "closed_step":self.index + 1, "transcript":transcript}));
                    host.terminal_close(terminal.id);
                }
            }
            Action::StartCapture(v) => {
                if first {
                    self.last_wait = "waiting for fresh stack inventory".into();
                    if !host.capture_start()? {
                        return Ok(false);
                    }
                    self.capture = Some(v.alias.clone());
                    self.snapshots.clear();
                    self.applied = true;
                }
                self.last_wait = "waiting for capture interfaces".into();
                return Ok(host.capture_snapshot()?.is_some_and(|s| {
                    !s.links.is_empty() && s.links.iter().all(|l| l.state == "capturing")
                }));
            }
            Action::StopCapture(alias) => {
                if first {
                    ensure!(
                        self.capture.as_ref() == Some(alias),
                        "unknown capture: {alias}"
                    );
                    host.capture_stop();
                    self.applied = true;
                }
                let done = host.capture_stopped()?;
                if done {
                    self.capture = None;
                }
                return Ok(done);
            }
            Action::ShowNetwork(v) => {
                ensure!(
                    self.capture.as_ref() == Some(&v.capture),
                    "unknown capture: {}",
                    v.capture
                );
                if first {
                    host.capture_filter(&TrafficFilter {
                        network: v.filter.network.clone(),
                        protocol: v.filter.protocol.clone(),
                        vni: v.filter.vni.clone(),
                        search: v.filter.search.clone(),
                        include_related: v.filter.include_related,
                    });
                    if let Some(color) = v.color_by {
                        host.capture_color(match color {
                            NetworkColor::Network => TrafficColor::Network,
                            NetworkColor::Vni => TrafficColor::Vni,
                        });
                    }
                }
            }
            Action::SnapshotNetwork(v) => {
                ensure!(
                    self.capture.as_ref() == Some(&v.capture),
                    "unknown capture: {}",
                    v.capture
                );
                self.last_wait = "waiting for capture snapshot".into();
                let Some(snapshot) = host.capture_snapshot()? else {
                    return Ok(false);
                };
                if first {
                    self.snapshots
                        .insert(v.name.clone(), network::Baseline::new(snapshot));
                    self.artifacts.event(&json!({
                        "event": "network_snapshot", "name": v.name, "capture": v.capture,
                        "snapshot": snapshot,
                    }))?;
                }
            }
            Action::ExpectNetwork(v) => {
                ensure!(
                    self.capture.as_ref() == Some(&v.capture),
                    "unknown capture: {}",
                    v.capture
                );
                self.last_wait = format!(
                    "{}: waiting for {} matching packets",
                    v.capture, v.min_packets
                );
                let Some(snapshot) = host.capture_snapshot()? else {
                    return Ok(false);
                };
                let baseline = if let Some(name) = &v.since {
                    self.snapshots
                        .get(name)
                        .ok_or_else(|| anyhow::anyhow!("unknown network snapshot: {name}"))?
                } else {
                    self.packet_baseline
                        .get_or_insert_with(|| network::Baseline::new(snapshot))
                };
                let evidence = baseline.evidence(snapshot, v)?;
                let passed = evidence["packets"].as_u64().unwrap() >= v.min_packets;
                self.evidence = Some(evidence);
                return Ok(passed);
            }
            Action::Hold(duration) => {
                return Ok(self.config.presentation.pacing == Pacing::Test
                    || active_time - self.active_entered >= duration.0);
            }
            Action::Screenshot(name) => {
                if first {
                    self.artifacts.screenshot(name)?;
                    self.applied = true;
                    return Ok(false);
                }
                return Ok(!self.artifacts.screenshot_pending());
            }
        }
        self.applied = true;
        // Always render a mutation before advancing to the next instruction.
        Ok(!first)
    }
}

fn set_property(root: &mut Value, path: &str, value: Value) -> Result<()> {
    ensure!(
        path.starts_with('/') && path.len() > 1,
        "property path must be a JSON pointer"
    );
    let (parent, key) = path.rsplit_once('/').unwrap();
    let key = key.replace("~1", "/").replace("~0", "~");
    let target = root
        .pointer_mut(parent)
        .ok_or_else(|| anyhow::anyhow!("property parent not found: {parent}"))?;
    match target {
        Value::Object(fields) => {
            fields.insert(key, value);
        }
        Value::Array(items) => {
            let index: usize = key.parse()?;
            *items
                .get_mut(index)
                .ok_or_else(|| anyhow::anyhow!("property index out of range: {path}"))? = value;
        }
        _ => bail!("property parent is not an object or list: {parent}"),
    }
    Ok(())
}

impl Driver for Runner {
    fn tick(&mut self, host: &mut dyn Controls, ui: &mut egui::Ui) {
        self.update(host, ui);
    }
    fn controls(&mut self, ui: &mut egui::Ui) {
        Runner::controls(self, ui);
    }
    fn cancel(&mut self) {
        self.stop();
    }
    fn finished(&self) -> bool {
        self.done
    }
}
fn terminal_key(key: config::Key) -> (egui::Key, egui::Modifiers) {
    use config::Key;
    let (key, ctrl) = match key {
        Key::Enter => (egui::Key::Enter, false),
        Key::Tab => (egui::Key::Tab, false),
        Key::Escape => (egui::Key::Escape, false),
        Key::CtrlC => (egui::Key::C, true),
        Key::CtrlD => (egui::Key::D, true),
        Key::Up => (egui::Key::ArrowUp, false),
        Key::Down => (egui::Key::ArrowDown, false),
        Key::Left => (egui::Key::ArrowLeft, false),
        Key::Right => (egui::Key::ArrowRight, false),
    };
    (
        key,
        egui::Modifiers {
            ctrl,
            ..Default::default()
        },
    )
}
