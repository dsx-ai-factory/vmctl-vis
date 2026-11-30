// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::{
    Palette,
    client::{Client, Reply},
};
use eframe::egui::{self, Color32, FontId, RichText, vec2};
use egui_dock::{DockState, Node, Split};
use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU16,
    sync::mpsc::Receiver,
};
use vmctl_vis_api::{
    Stack, TerminalCreate, TerminalInput, TerminalOutput, TerminalSession, TerminalSize,
};

mod automation;
pub(crate) mod clipboard;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod clipboard_tests;
mod selection;
mod ui;
use selection::Selection;
const MAX_QUEUED_INPUT: usize = 1024 * 1024;
const BACKGROUND: Color32 = Color32::from_rgb(18, 21, 25);
type TerminalId = u64;

fn nonzero_dimensions(dimensions: TerminalSize) -> (NonZeroU16, NonZeroU16) {
    (
        NonZeroU16::new(dimensions.rows).expect("terminal rows must be nonzero"),
        NonZeroU16::new(dimensions.cols).expect("terminal columns must be nonzero"),
    )
}

struct Group {
    id: u64,
    panes: DockState<TerminalId>,
}

#[derive(Default)]
pub(super) struct Terminals {
    sessions: BTreeMap<TerminalId, Terminal>,
    // A closed tab can still be waiting for POST /terminals. Keep its receiver
    // until the reply arrives so that the newly allocated PTY is also closed.
    retiring: Vec<Terminal>,
    cleanup_error: Option<String>,
    groups: Vec<Group>,
    active: Option<TerminalId>,
    next_session: TerminalId,
    next_group: u64,
}

impl Terminals {
    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        self.sessions
            .keys()
            .any(|id| ctx.memory(|m| m.has_focus(screen_id(*id))))
    }
    pub fn close(&mut self, ctx: &egui::Context) {
        for (_, mut session) in std::mem::take(&mut self.sessions) {
            session.close(ctx);
            if session.cleanup_pending() {
                self.retiring.push(session);
            }
        }
        self.groups.clear();
        self.active = None;
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        for session in &mut self.retiring {
            session.tick(ctx);
            if let Some(error) = session.release_error.take() {
                self.cleanup_error = Some(error);
            }
        }
        self.retiring.retain(Terminal::cleanup_pending);
        for session in self.sessions.values_mut() {
            session.tick(ctx);
        }
        let completed: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(&id, s)| s.completed().then_some(id))
            .collect();
        for id in completed {
            self.close_session(ctx, id);
        }
    }
    fn group_index(&self, id: TerminalId) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.panes.find_tab(&id).is_some())
    }
    fn ensure_group(&mut self, id: TerminalId) {
        if self.group_index(id).is_none() {
            self.groups.push(Group {
                id: self.next_group,
                panes: DockState::new(vec![id]),
            });
            self.next_group += 1;
        }
    }
    fn remove_pane(&mut self, id: TerminalId) {
        if let Some(index) = self.group_index(id) {
            let path = self.groups[index].panes.find_tab(&id).unwrap();
            self.groups[index].panes.remove_tab(path);
            if self.groups[index].panes.iter_all_tabs().next().is_none() {
                self.groups.remove(index);
            }
        }
    }
    fn split(&mut self, id: TerminalId, target: TerminalId, direction: Split) {
        if id == target || !self.sessions.contains_key(&id) || self.group_index(target).is_none() {
            return;
        }
        self.remove_pane(id);
        // Removing a pane can collapse a split or remove its group entirely.
        let index = self.group_index(target).unwrap();
        let panes = &mut self.groups[index].panes;
        let target = panes.find_tab(&target).unwrap();
        panes.split(target.node_path(), direction, 0.5, Node::leaf(id));
        self.active = Some(id);
    }
    fn unsplit(&mut self, id: TerminalId) {
        if !self.sessions.contains_key(&id) {
            return;
        }
        self.remove_pane(id);
        self.ensure_group(id);
        self.active = Some(id);
    }
    fn close_session(&mut self, ctx: &egui::Context, id: TerminalId) {
        let Some(mut session) = self.sessions.remove(&id) else {
            return;
        };
        let screen_focused = ctx.memory(|m| m.has_focus(screen_id(id)));
        let list_focused = ctx.memory(|m| m.has_focus(row_id(id)));
        let old_group = self.group_index(id).unwrap_or(0);
        let sibling = self.groups.get(old_group).and_then(|g| {
            g.panes
                .iter_all_tabs()
                .find_map(|(_, &other)| (other != id).then_some(other))
        });
        session.close(ctx);
        if session.cleanup_pending() {
            self.retiring.push(session);
        }
        self.remove_pane(id);
        if self.active == Some(id) {
            self.active = sibling.or_else(|| {
                self.groups
                    .get(old_group.min(self.groups.len().saturating_sub(1)))
                    .and_then(|g| g.panes.iter_all_tabs().next().map(|(_, &id)| id))
            });
        }
        // A background exit must not steal focus from an editor or another shell.
        if screen_focused || list_focused {
            ctx.memory_mut(|m| {
                if let Some(next) = self.active {
                    m.request_focus(if list_focused {
                        row_id(next)
                    } else {
                        screen_id(next)
                    });
                } else {
                    m.surrender_focus(if list_focused {
                        row_id(id)
                    } else {
                        screen_id(id)
                    });
                }
            });
        }
    }
    fn insert_session(&mut self, name: &str) -> TerminalId {
        let ordinal = self
            .sessions
            .values()
            .filter(|s| s.name == name)
            .map(|s| s.ordinal)
            .max()
            .unwrap_or(0)
            + 1;
        let id = self.next_session;
        self.next_session += 1;
        self.sessions.insert(
            id,
            Terminal {
                name: name.into(),
                ordinal,
                ..Terminal::default()
            },
        );
        self.ensure_group(id);
        self.active = Some(id);
        id
    }
    pub(super) fn can_open(stack: Option<&Stack>, name: &str, fresh: bool) -> bool {
        fresh
            && stack.is_some_and(|s| {
                s.resources
                    .iter()
                    .any(|r| r.name == name && r.has_terminal())
            })
    }
    fn new_session(
        &mut self,
        ctx: &egui::Context,
        client: &Client,
        stack: &Stack,
        name: &str,
        fresh: bool,
    ) -> Option<TerminalId> {
        if !Self::can_open(Some(stack), name, fresh) {
            return None;
        }
        let id = self.insert_session(name);
        self.sessions
            .get_mut(&id)
            .unwrap()
            .open(ctx, client.clone(), &stack.id, name);
        ctx.memory_mut(|m| m.request_focus(screen_id(id)));
        Some(id)
    }
    pub fn activate(
        &mut self,
        ctx: &egui::Context,
        client: Client,
        stack: &Stack,
        name: &str,
        fresh: bool,
    ) {
        // The explicit Open terminal action focuses the most recent live shell. The +
        // and Split controls explicitly create independent terminal instances.
        let existing =
            self.active
                .filter(|id| self.sessions.get(id).is_some_and(|s| s.name == name))
                .or_else(|| {
                    self.sessions.iter().rev().find_map(|(&id, s)| {
                        (s.name == name && (s.running || s.busy())).then_some(id)
                    })
                })
                .or_else(|| {
                    self.sessions
                        .iter()
                        .rev()
                        .find_map(|(&id, s)| (s.name == name).then_some(id))
                });
        if let Some(id) = existing {
            self.active = Some(id);
            ctx.memory_mut(|m| m.request_focus(screen_id(id)));
        } else {
            self.new_session(ctx, &client, stack, name, fresh);
        }
    }
}

fn screen_id(id: TerminalId) -> egui::Id {
    egui::Id::new(("vm_terminal_screen", id))
}
fn row_id(id: TerminalId) -> egui::Id {
    egui::Id::new(("vm_terminal_row", id))
}

pub(super) struct Terminal {
    client: Option<Client>,
    session: Option<String>,
    creating: Option<Receiver<Reply>>,
    reading: Option<Receiver<Reply>>,
    writing: Option<Receiver<Reply>>,
    releasing: Option<Receiver<Reply>>,
    release_error: Option<String>,
    closing: bool,
    pub name: String,
    ordinal: usize,
    exit_code: Option<u32>,
    failed: bool,
    running: bool,
    drained: bool,
    parser: vt100::Parser,
    offset: u64,
    input: VecDeque<u8>,
    dimensions: TerminalSize,
    sent_dimensions: TerminalSize,
    last_poll: f64,
    notice: String,
    selection: Option<Selection>,
    clipboard_notice: String,
    observation: Option<automation::Observation>,
    #[cfg(target_arch = "wasm32")]
    clipboard_reads: VecDeque<Receiver<Result<String, String>>>,
}
impl Default for Terminal {
    fn default() -> Self {
        Self {
            client: None,
            session: None,
            creating: None,
            reading: None,
            writing: None,
            releasing: None,
            release_error: None,
            closing: false,
            name: String::new(),
            ordinal: 1,
            exit_code: None,
            failed: false,
            running: false,
            drained: false,
            parser: vt100::Parser::new(
                vt100::Parser::DEFAULT_ROWS,
                vt100::Parser::DEFAULT_COLS,
                2000,
            ),
            offset: 0,
            input: VecDeque::new(),
            dimensions: TerminalSize { rows: 24, cols: 80 },
            sent_dimensions: TerminalSize { rows: 24, cols: 80 },
            last_poll: -100.,
            notice: String::new(),
            selection: None,
            clipboard_notice: String::new(),
            observation: None,
            #[cfg(target_arch = "wasm32")]
            clipboard_reads: VecDeque::new(),
        }
    }
}
impl Terminal {
    fn title(&self) -> String {
        if self.ordinal == 1 {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.ordinal)
        }
    }
    fn completed(&self) -> bool {
        self.drained && self.exit_code == Some(0) && !self.failed
    }
    fn status(&self) -> &'static str {
        if self.busy() {
            "Connecting"
        } else if self.running {
            "Running"
        } else if self.exit_code.is_some() {
            "Exited"
        } else {
            "Failed"
        }
    }

    pub fn busy(&self) -> bool {
        self.creating.is_some()
    }
    fn cleanup_pending(&self) -> bool {
        self.busy() || self.releasing.is_some()
    }
    pub fn open(&mut self, ctx: &egui::Context, client: Client, stack: &str, name: &str) {
        if self.busy() {
            return;
        }
        self.close(ctx);
        let ordinal = self.ordinal;
        *self = Self {
            ordinal,
            ..Self::default()
        };
        self.name = name.into();
        let body = TerminalCreate {
            name: name.into(),
            size: self.dimensions,
        };
        self.creating = Some(client.request(
            ctx,
            &format!("/stacks/{stack}/terminals"),
            Some(serde_json::to_value(body).unwrap()),
        ));
        self.client = Some(client);
        self.notice = "Connecting through vmctl SSH…".into();
    }
    pub fn close(&mut self, ctx: &egui::Context) {
        self.closing = true;
        #[cfg(target_arch = "wasm32")]
        {
            self.clipboard_reads.clear();
        }
        self.release(ctx);
        self.reading = None;
        self.writing = None;
        self.input.clear();
        self.running = false;
        self.notice = "Disconnected".into();
    }
    fn release(&mut self, ctx: &egui::Context) {
        if let (Some(client), Some(id)) = (&self.client, self.session.take()) {
            self.releasing = Some(client.request(
                ctx,
                &format!("/terminals/{id}/close"),
                Some(serde_json::json!({})),
            ));
        }
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some(reply) = self.releasing.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(reply) => Some(reply),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("terminal close disconnected".into()))
            }
        }) {
            self.releasing = None;
            self.release_error = reply.err();
        }
        #[cfg(target_arch = "wasm32")]
        while let Some(result) = self
            .clipboard_reads
            .front()
            .and_then(|rx| rx.try_recv().ok())
        {
            self.clipboard_reads.pop_front();
            match result {
                Ok(text) => self.queue_event(&egui::Event::Paste(text)),
                Err(error) => self.clipboard_notice = error,
            }
        }
        if let Some(reply) = self.creating.as_ref().and_then(|r| r.try_recv().ok()) {
            self.creating = None;
            match reply.and_then(|v| {
                serde_json::from_value::<TerminalSession>(v).map_err(|e| e.to_string())
            }) {
                Ok(session) => {
                    self.session = Some(session.id);
                    self.running = true;
                    self.notice.clear();
                    if self.closing {
                        self.close(ctx);
                    }
                }
                Err(error) => {
                    self.notice = error;
                    self.failed = true;
                }
            }
        }
        if let Some(reply) = self.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.reading = None;
            match reply.and_then(|v| {
                serde_json::from_value::<TerminalOutput>(v).map_err(|e| e.to_string())
            }) {
                Ok(output) => {
                    if let Some(observation) = &mut self.observation {
                        observation.append(&output.data, output.truncated);
                    }
                    if output.truncated {
                        let (rows, cols) = nonzero_dimensions(self.dimensions);
                        self.parser = vt100::Parser::new(rows, cols, 2000);
                        self.notice = "Earlier output expired while disconnected.".into();
                    }
                    self.parser.process(&output.data);
                    self.offset = output.next_offset;
                    self.running = output.running;
                    self.exit_code = output.exit_code;
                    self.drained = !output.running && output.data.is_empty();
                    if let Some(error) = output.error {
                        self.failed = true;
                        self.notice = error;
                    } else if !self.running {
                        self.notice =
                            format!("Shell exited ({})", output.exit_code.unwrap_or_default());
                    }
                }
                Err(error) => {
                    self.notice = error;
                    self.failed = true;
                    self.running = false;
                    self.drained = true;
                }
            }
        }
        if let Some(reply) = self.writing.as_ref().and_then(|r| r.try_recv().ok()) {
            self.writing = None;
            if let Err(error) = reply {
                // An exit can race a final resize/input request. Keep reading until
                // the process result is known instead of stranding a clean exit.
                self.notice = format!("Input failed: {error}");
                self.input.clear();
                self.running = false;
            }
        }
        // Retained failure output does not need to occupy a backend PTY slot.
        if self.drained && self.exit_code.is_some() {
            self.release(ctx);
        }
        let (Some(client), Some(id)) = (&self.client, &self.session) else {
            return;
        };
        let time = ctx.input(|i| i.time);
        if !self.drained && self.reading.is_none() && time - self.last_poll > 0.1 {
            self.reading =
                Some(client.request(ctx, &format!("/terminals/{id}?after={}", self.offset), None));
            self.last_poll = time;
        }
        if self.running
            && self.writing.is_none()
            && (!self.input.is_empty() || self.dimensions != self.sent_dimensions)
        {
            let request = TerminalInput {
                data: self.input.drain(..self.input.len().min(2048)).collect(),
                size: (self.dimensions != self.sent_dimensions).then_some(self.dimensions),
            };
            self.sent_dimensions = self.dimensions;
            self.writing = Some(client.request(
                ctx,
                &format!("/terminals/{id}/input"),
                Some(serde_json::to_value(request).unwrap()),
            ));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
    }
    pub fn show(&mut self, ui: &mut egui::Ui, terminal_id: TerminalId) {
        let colors = Palette::of(ui);
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).color(colors.warning));
        }
        if !self.clipboard_notice.is_empty() {
            ui.label(RichText::new(&self.clipboard_notice).color(colors.warning));
        }
        let (_, rect) = ui.allocate_space(ui.available_size());
        let id = screen_id(terminal_id);
        // Use a stable focus ID independent of the panel's dynamic controls.
        let focus = ui
            .interact(rect, id, egui::Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::Text);
        if focus.clicked() || focus.drag_started() || focus.secondary_clicked() {
            focus.request_focus();
        }
        if focus.clicked() {
            self.selection = None;
        }
        ui.ctx().memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let painter = ui.painter_at(rect);
        let bg = BACKGROUND;
        let fg = Color32::from_rgb(220, 225, 231);
        painter.rect_filled(rect, 0.0, bg);
        let font = FontId::monospace(13.0);
        let cell = vec2(
            painter
                .layout_no_wrap("M".into(), font.clone(), fg)
                .size()
                .x,
            17.0,
        );
        let area = rect.shrink(8.0);
        let dimensions = TerminalSize {
            rows: (area.height() / cell.y).floor().clamp(2., 200.) as u16,
            cols: (area.width() / cell.x).floor().clamp(20., 400.) as u16,
        };
        if dimensions != self.dimensions {
            self.selection = None;
            self.dimensions = dimensions;
            let (rows, cols) = nonzero_dimensions(dimensions);
            self.parser.screen_mut().set_size(rows, cols);
        }
        if focus.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                self.selection = None;
                let offset = (self.parser.screen().scrollback() as i32
                    + (scroll / 4.).round() as i32)
                    .max(0) as usize;
                self.parser.screen_mut().set_scrollback(offset);
            }
        }
        if focus.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            let anchor = selection::position(origin, area, cell, self.parser.screen());
            self.selection = Some(Selection::new(self.parser.screen(), anchor));
        }
        if (focus.dragged_by(egui::PointerButton::Primary)
            || focus.drag_stopped_by(egui::PointerButton::Primary))
            && let Some(pointer) = focus.interact_pointer_pos()
            && let Some(selection) = &mut self.selection
        {
            selection.end = selection::position(pointer, area, cell, &selection.screen);
        }
        if focus.drag_stopped_by(egui::PointerButton::Primary) && !self.has_selection() {
            self.selection = None;
        }
        focus.context_menu(|ui| {
            if ui
                .add_enabled(self.has_selection(), egui::Button::new("Copy"))
                .clicked()
            {
                self.copy(ui.ctx(), false);
                ui.close();
                focus.request_focus();
            }
            if ui
                .add_enabled(self.running, egui::Button::new("Paste"))
                .clicked()
            {
                self.request_paste(ui.ctx(), terminal_id);
                ui.close();
                focus.request_focus();
            }
            if ui.button("Copy screen").clicked() {
                self.copy(ui.ctx(), true);
                ui.close();
                focus.request_focus();
            }
        });
        if focus.has_focus() {
            let mut modifiers = clipboard::initial_modifiers(ui.ctx());
            let events = ui.input(|i| i.events.clone());
            for event in &events {
                if let egui::Event::ModifiersChanged(current) = event {
                    modifiers = *current;
                }
                self.handle_event(ui.ctx(), terminal_id, event, modifiers);
            }
            #[cfg(target_arch = "wasm32")]
            clipboard::set_terminal_focus(
                true,
                &self
                    .selection
                    .as_ref()
                    .map_or_else(String::new, Selection::text),
            );
            ui.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key { .. }
                            | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Copy
                            | egui::Event::Cut
                    )
                })
            });
        }
        let screen = self.displayed_screen();
        for row in 0..dimensions.rows {
            for col in 0..dimensions.cols {
                let Some(c) = screen.cell(row, col) else {
                    continue;
                };
                if c.is_wide_continuation() {
                    continue;
                }
                let mut foreground = ansi_color(c.fgcolor(), fg);
                let mut background = ansi_color(c.bgcolor(), bg);
                if c.inverse() {
                    std::mem::swap(&mut foreground, &mut background);
                }
                let pos = area.min + vec2(col as f32 * cell.x, row as f32 * cell.y);
                let bounds = egui::Rect::from_min_size(
                    pos,
                    vec2(cell.x * if c.is_wide() { 2. } else { 1. }, cell.y),
                );
                if background != bg {
                    painter.rect_filled(bounds, 0., background);
                }
                if self
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.contains(row, col))
                {
                    painter.rect_filled(bounds, 0., colors.accent.gamma_multiply(0.4));
                }
                if c.has_contents() {
                    painter.text(
                        pos,
                        egui::Align2::LEFT_TOP,
                        c.contents(),
                        font.clone(),
                        foreground,
                    );
                    if c.underline() {
                        painter.line_segment(
                            [bounds.left_bottom(), bounds.right_bottom()],
                            egui::Stroke::new(1., foreground),
                        );
                    }
                }
            }
        }
        if self.selection.is_none()
            && !screen.hide_cursor()
            && screen.scrollback() == 0
            && self.running
        {
            let (row, col) = screen.cursor_position();
            let cursor = egui::Rect::from_min_size(
                area.min + vec2(col as f32 * cell.x, row as f32 * cell.y),
                cell,
            );
            painter.rect_stroke(
                cursor,
                0.,
                egui::Stroke::new(if focus.has_focus() { 2. } else { 1. }, colors.accent),
                egui::StrokeKind::Inside,
            );
        }
    }
}

impl Terminal {
    fn displayed_screen(&self) -> &vt100::Screen {
        self.selection
            .as_ref()
            .map_or_else(|| self.parser.screen(), |s| &s.screen)
    }

    fn has_selection(&self) -> bool {
        self.selection.as_ref().is_some_and(|s| s.anchor != s.end)
    }

    fn queue_event(&mut self, event: &egui::Event) {
        if !self.running {
            return;
        }
        let bytes = encode(
            event,
            self.parser.screen().application_cursor(),
            self.parser.screen().bracketed_paste(),
        );
        if bytes.is_empty() {
            return;
        }
        if self.input.len() + bytes.len() > MAX_QUEUED_INPUT {
            self.clipboard_notice = "Input was not sent: the 1 MiB input queue is full. Wait for it to drain or paste a smaller block.".into();
            return;
        }
        self.input.extend(bytes);
        self.selection = None;
        self.clipboard_notice.clear();
        self.parser.screen_mut().set_scrollback(0);
    }

    fn handle_event(
        &mut self,
        ctx: &egui::Context,
        id: TerminalId,
        event: &egui::Event,
        modifiers: egui::Modifiers,
    ) {
        use egui::{Event, Key};
        match event {
            Event::Copy | Event::Cut => {
                if self.has_selection() {
                    self.copy(ctx, false);
                } else {
                    // Native eframe replaces Ctrl+C/X with Copy/Cut. Browsers
                    // deliver both the key and clipboard event, so only their
                    // key event may send a control byte.
                    #[cfg(not(target_arch = "wasm32"))]
                    if modifiers.ctrl && !modifiers.shift && !modifiers.mac_cmd && !modifiers.alt {
                        self.queue_event(&Event::Text(
                            if matches!(event, Event::Copy) {
                                "\x03"
                            } else {
                                "\x18"
                            }
                            .into(),
                        ));
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = modifiers;
                }
            }
            Event::Key {
                key: Key::C,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.alt
                && (modifiers.ctrl || modifiers.mac_cmd)
                && (self.has_selection() || modifiers.shift || modifiers.mac_cmd) =>
            {
                self.copy(ctx, false)
            }
            Event::Key {
                key: Key::V,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.alt && (modifiers.ctrl || modifiers.mac_cmd) => {
                // Plain Ctrl/Cmd+V arrives separately as Event::Paste.
                #[cfg(target_arch = "wasm32")]
                if modifiers.ctrl && modifiers.shift {
                    self.request_paste(ctx, id);
                }
            }
            Event::Key {
                key: Key::Insert,
                pressed: true,
                modifiers,
                ..
            } if modifiers.shift && !modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd => {
                self.request_paste(ctx, id)
            }
            Event::Key {
                key: Key::Insert,
                pressed: true,
                modifiers,
                ..
            } if modifiers.ctrl && !modifiers.alt => self.copy(ctx, false),
            Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            } if self.has_selection() => self.selection = None,
            _ => self.queue_event(event),
        }
    }
}

fn encode(event: &egui::Event, application_cursor: bool, bracketed_paste: bool) -> Vec<u8> {
    use egui::{Event, Key};
    match event {
        Event::Text(text) => text.as_bytes().to_vec(),
        Event::Paste(text) => {
            let text = text.replace("\r\n", "\n").replace('\n', "\r");
            if text.is_empty() {
                return vec![];
            }
            if bracketed_paste {
                format!("\x1b[200~{text}\x1b[201~").into_bytes()
            } else {
                text.into_bytes()
            }
        }
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            if modifiers.mac_cmd {
                return vec![];
            }
            if modifiers.ctrl {
                let name = key.name();
                if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() {
                    return vec![name.as_bytes()[0].to_ascii_uppercase() - b'A' + 1];
                }
                if *key == Key::Space {
                    return vec![0];
                }
            }
            let cursor = if application_cursor { "\x1bO" } else { "\x1b[" };
            let code = match key {
                Key::Enter => "\r",
                Key::Backspace => "\x7f",
                Key::Escape => "\x1b",
                Key::Tab if modifiers.shift => "\x1b[Z",
                Key::Tab => "\t",
                Key::ArrowUp => return format!("{cursor}A").into_bytes(),
                Key::ArrowDown => return format!("{cursor}B").into_bytes(),
                Key::ArrowRight => return format!("{cursor}C").into_bytes(),
                Key::ArrowLeft => return format!("{cursor}D").into_bytes(),
                Key::Home => "\x1b[H",
                Key::End => "\x1b[F",
                Key::Delete => "\x1b[3~",
                Key::PageUp => "\x1b[5~",
                Key::PageDown => "\x1b[6~",
                _ => "",
            };
            code.as_bytes().to_vec()
        }
        _ => vec![],
    }
}
fn ansi_color(color: vt100::Color, default: Color32) -> Color32 {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(i) if i >= 232 => Color32::from_gray(8 + (i - 232) * 10),
        vt100::Color::Idx(i) if i >= 16 => {
            let i = i - 16;
            let c = |n| if n == 0 { 0 } else { 55 + n * 40 };
            Color32::from_rgb(c(i / 36), c((i / 6) % 6), c(i % 6))
        }
        vt100::Color::Idx(i) => {
            const COLORS: [[u8; 3]; 16] = [
                [30, 33, 38],
                [224, 108, 117],
                [152, 195, 121],
                [229, 192, 123],
                [97, 175, 239],
                [198, 120, 221],
                [86, 182, 194],
                [220, 223, 228],
                [100, 108, 120],
                [255, 133, 142],
                [179, 220, 150],
                [255, 216, 151],
                [127, 200, 255],
                [224, 150, 250],
                [116, 211, 222],
                [255, 255, 255],
            ];
            let [r, g, b] = COLORS[i as usize];
            Color32::from_rgb(r, g, b)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn output(session: &mut Terminal, data: &[u8], code: u32) {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(serde_json::to_value(TerminalOutput {
            data: data.into(),
            next_offset: session.offset + data.len() as u64,
            running: false,
            truncated: false,
            exit_code: Some(code),
            error: None,
        })
        .unwrap()))
            .unwrap();
        session.reading = Some(rx);
    }

    #[test]
    fn same_vm_instances_move_and_close_independently() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let app = terminals.insert_session("app");
        let worker = terminals.insert_session("app");
        let third = terminals.insert_session("third");
        terminals
            .sessions
            .get_mut(&app)
            .unwrap()
            .parser
            .process(b"first shell");
        terminals
            .sessions
            .get_mut(&worker)
            .unwrap()
            .parser
            .process(b"second shell");
        assert_ne!(screen_id(app), screen_id(worker));
        assert_eq!(terminals.sessions[&worker].title(), "app (2)");
        terminals.split(worker, app, Split::Right);
        terminals.split(third, worker, Split::Below);
        terminals.split(worker, app, Split::Left);
        assert_eq!(terminals.groups.len(), 1);
        assert_eq!(terminals.groups[0].panes.iter_all_tabs().count(), 3);
        terminals.unsplit(worker);
        assert_eq!(terminals.groups.len(), 2);
        terminals.split(worker, app, Split::Right);
        ctx.memory_mut(|m| m.request_focus(screen_id(worker)));
        terminals.close_session(&ctx, worker);
        assert_eq!(terminals.groups.len(), 1);
        assert_eq!(terminals.groups[0].panes.iter_all_tabs().count(), 2);
        assert_eq!(
            terminals.sessions[&app].parser.screen().contents(),
            "first shell"
        );
        assert!(!terminals.sessions.contains_key(&worker));
        assert!(terminals.has_focus(&ctx));
        terminals.close(&ctx);
        assert!(terminals.groups.is_empty());
        assert!(terminals.active.is_none());
        assert!(terminals.sessions.is_empty());
    }

    #[test]
    fn clean_exit_drains_output_reclaims_pane_and_preserves_background_focus() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let first = terminals.insert_session("app");
        let next = terminals.insert_session("worker");
        terminals.split(first, next, Split::Right);
        let editor_focus = egui::Id::new("editor");
        ctx.memory_mut(|m| m.request_focus(editor_focus));
        output(terminals.sessions.get_mut(&first).unwrap(), b"goodbye", 0);
        terminals.tick(&ctx);
        assert_eq!(
            terminals.sessions[&first].parser.screen().contents(),
            "goodbye"
        );
        assert_eq!(
            terminals.sessions.len(),
            2,
            "wait for all output before cleanup"
        );
        output(terminals.sessions.get_mut(&first).unwrap(), b"", 0);
        terminals.tick(&ctx);
        assert_eq!(terminals.active, Some(next));
        assert_eq!(terminals.sessions.len(), 1);
        assert!(ctx.memory(|m| m.has_focus(editor_focus)));
        ctx.memory_mut(|m| m.request_focus(screen_id(next)));
        output(terminals.sessions.get_mut(&next).unwrap(), b"", 0);
        terminals.tick(&ctx);
        assert!(terminals.active.is_none());
        assert!(terminals.groups.is_empty());
        assert!(!terminals.has_focus(&ctx));
    }

    #[test]
    fn failed_shell_keeps_output_and_can_be_removed() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let id = terminals.insert_session("app");
        output(
            terminals.sessions.get_mut(&id).unwrap(),
            b"permission denied",
            1,
        );
        terminals.tick(&ctx);
        output(terminals.sessions.get_mut(&id).unwrap(), b"", 1);
        terminals.tick(&ctx);
        assert_eq!(
            terminals.sessions[&id].parser.screen().contents(),
            "permission denied"
        );
        terminals.close_session(&ctx, id);
        assert!(terminals.sessions.is_empty());
        assert!(terminals.groups.is_empty());
    }

    #[test]
    fn close_while_connecting_cannot_resurrect_or_replace_a_new_instance() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let first = terminals.insert_session("app");
        let (tx, rx) = std::sync::mpsc::channel();
        terminals.sessions.get_mut(&first).unwrap().creating = Some(rx);
        terminals.close_session(&ctx, first);
        assert_eq!(terminals.retiring.len(), 1);
        let new = terminals.insert_session("app");
        assert_ne!(first, new);
        tx.send(Ok(serde_json::json!({"id":"late-session"})))
            .unwrap();
        terminals.tick(&ctx);
        assert!(terminals.retiring.is_empty());
        assert_eq!(terminals.sessions.len(), 1);
        assert!(terminals.sessions[&new].session.is_none());
        assert_eq!(terminals.active, Some(new));
    }

    #[test]
    fn cleanup_waits_for_close_acknowledgement_and_reports_disconnects() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let id = terminals.insert_session("app");
        let (tx, rx) = std::sync::mpsc::channel();
        terminals.sessions.get_mut(&id).unwrap().releasing = Some(rx);
        terminals.close_session(&ctx, id);
        terminals.tick(&ctx);
        assert!(!terminals.automation_cleanup().unwrap());
        tx.send(Ok(serde_json::json!({}))).unwrap();
        terminals.tick(&ctx);
        assert!(terminals.automation_cleanup().unwrap());

        let id = terminals.insert_session("app");
        let (tx, rx) = std::sync::mpsc::channel();
        terminals.sessions.get_mut(&id).unwrap().releasing = Some(rx);
        terminals.close_session(&ctx, id);
        drop(tx);
        terminals.tick(&ctx);
        assert!(terminals.retiring.is_empty());
        assert!(terminals.automation_cleanup().is_err());
    }

    #[test]
    fn exit_racing_an_input_failure_still_reclaims_the_session() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let id = terminals.insert_session("app");
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Err("terminal exited".into())).unwrap();
        terminals.sessions.get_mut(&id).unwrap().writing = Some(rx);
        terminals.tick(&ctx);
        assert!(!terminals.sessions[&id].drained);
        output(terminals.sessions.get_mut(&id).unwrap(), b"", 0);
        terminals.tick(&ctx);
        assert!(terminals.sessions.is_empty());
    }

    #[test]
    fn same_vm_split_input_follows_instance_focus_even_when_panes_move() {
        let ctx = egui::Context::default();
        let mut terminals = Terminals::default();
        let first = terminals.insert_session("app");
        let second = terminals.insert_session("app");
        for s in terminals.sessions.values_mut() {
            s.running = true;
        }
        let mut frame = |events: Vec<egui::Event>, order: [TerminalId; 2]| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1200., 400.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.columns(2, |columns| {
                        for (column, id) in columns.iter_mut().zip(order) {
                            terminals.sessions.get_mut(&id).unwrap().show(column, id);
                        }
                    });
                },
            );
            output.textures_delta.clear();
        };
        frame(vec![], [first, second]);
        ctx.memory_mut(|m| m.request_focus(screen_id(first)));
        frame(vec![egui::Event::Text("first".into())], [first, second]);
        frame(vec![egui::Event::Text(" moved".into())], [second, first]);
        ctx.memory_mut(|m| m.request_focus(screen_id(second)));
        frame(
            vec![
                egui::Event::Text("second".into()),
                egui::Event::Key {
                    key: egui::Key::C,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                },
            ],
            [second, first],
        );
        assert_eq!(
            terminals.sessions[&first]
                .input
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            b"first moved"
        );
        assert_eq!(
            terminals.sessions[&second]
                .input
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            b"second\x03"
        );
    }
    #[test]
    fn terminal_keys_preserve_interactive_protocol() {
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            encode(&key(egui::Key::C, egui::Modifiers::CTRL), false, false),
            b"\x03"
        );
        assert!(encode(&egui::Event::Copy, false, false).is_empty());
        assert_eq!(
            encode(&key(egui::Key::ArrowUp, egui::Modifiers::NONE), true, false),
            b"\x1bOA"
        );
        assert_eq!(
            encode(&egui::Event::Paste("one\ntwo".into()), false, true),
            b"\x1b[200~one\rtwo\x1b[201~"
        );
        let (rows, cols) = nonzero_dimensions(TerminalSize { rows: 4, cols: 40 });
        let mut parser = vt100::Parser::new(rows, cols, 0);
        parser.process(b"\x1b[32mready\x1b[0m\r\n");
        assert_eq!(
            parser.screen().cell(0, 0).unwrap().fgcolor(),
            vt100::Color::Idx(2)
        );
        assert_eq!(parser.screen().contents(), "ready");
    }
}
