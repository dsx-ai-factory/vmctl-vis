use super::{
    Palette,
    client::{Client, Reply},
};
use eframe::egui::{self, Color32, FontId, RichText, vec2};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::mpsc::Receiver,
};
use vmctl_viz_api::{
    Stack, TerminalCreate, TerminalInput, TerminalOutput, TerminalSession, TerminalSize,
};

#[derive(Default)]
pub(super) struct Terminals {
    sessions: BTreeMap<String, Terminal>,
    active: Option<String>,
}
impl Terminals {
    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        ctx.memory(|m| m.has_focus(egui::Id::new("vm_terminal_screen")))
    }
    pub fn close(&mut self, ctx: &egui::Context) {
        for session in self.sessions.values_mut() {
            session.close(ctx);
        }
        self.active = None;
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        for session in self.sessions.values_mut() {
            session.tick(ctx);
        }
        self.sessions
            .retain(|_, session| !session.closing || session.busy());
    }
    pub fn activate(
        &mut self,
        ctx: &egui::Context,
        client: Client,
        stack: &Stack,
        name: &str,
        fresh: bool,
    ) {
        self.active = Some(name.into());
        if fresh
            && stack
                .resources
                .iter()
                .any(|r| r.name == name && r.has_terminal())
        {
            let session = self.sessions.entry(name.into()).or_default();
            if session.session.is_none() && !session.busy() {
                session.open(ctx, client, &stack.id, name);
            }
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, client: &Client, stack: Option<&Stack>, fresh: bool) {
        let Some(stack) = stack else {
            ui.label("Open a live stack to connect to its VMs.");
            return;
        };
        egui::Panel::right("terminal_vm_list")
            .resizable(true)
            .default_size(185.)
            .min_size(140.)
            .max_size(260.)
            .show(ui, |ui| {
                ui.strong("VM shells");
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("terminal_vms_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for vm in stack.resources.iter().filter(|r| r.kind == "VM") {
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if self.sessions.contains_key(&vm.name)
                                            && ui
                                                .small_button("x")
                                                .on_hover_text("Close this SSH session")
                                                .clicked()
                                        {
                                            self.sessions
                                                .get_mut(&vm.name)
                                                .unwrap()
                                                .close(ui.ctx());
                                        }
                                        super::live::status_dot(
                                            ui,
                                            if fresh { &vm.state } else { "stale" },
                                            &vm.detail,
                                        );
                                        let label = vm
                                            .name
                                            .strip_prefix(&format!("{}-", stack.name))
                                            .unwrap_or(&vm.name);
                                        if ui
                                            .add_sized(
                                                [ui.available_width(), 24.],
                                                egui::Button::selectable(
                                                    self.active.as_deref() == Some(&vm.name),
                                                    (),
                                                )
                                                .left_text(label)
                                                .truncate(),
                                            )
                                            .on_hover_text(&vm.name)
                                            .clicked()
                                        {
                                            self.activate(
                                                ui.ctx(),
                                                client.clone(),
                                                stack,
                                                &vm.name,
                                                fresh,
                                            );
                                        }
                                    },
                                );
                            });
                        }
                    });
            });
        let Some(name) = self.active.clone() else {
            ui.label("Choose a VM on the right or click a VM in the graph to open its shell.");
            return;
        };
        let available = fresh
            && stack
                .resources
                .iter()
                .any(|r| r.name == name && r.has_terminal());
        let reconnect = self
            .sessions
            .get(&name)
            .is_none_or(|s| !s.running && !s.busy());
        if reconnect {
            ui.horizontal(|ui| {
                ui.label(&name);
                if ui
                    .add_enabled(available, egui::Button::new("Connect"))
                    .clicked()
                {
                    self.sessions.entry(name.clone()).or_default().open(
                        ui.ctx(),
                        client.clone(),
                        &stack.id,
                        &name,
                    );
                }
                if !available {
                    ui.label("Start the VM and wait for a live connection.");
                }
            });
        }
        if let Some(session) = self.sessions.get_mut(&name) {
            session.show(ui);
        }
    }
}

pub(super) struct Terminal {
    client: Option<Client>,
    session: Option<String>,
    creating: Option<Receiver<Reply>>,
    reading: Option<Receiver<Reply>>,
    writing: Option<Receiver<Reply>>,
    closing: bool,
    pub name: String,
    running: bool,
    drained: bool,
    parser: vt100::Parser,
    offset: u64,
    input: VecDeque<u8>,
    dimensions: TerminalSize,
    sent_dimensions: TerminalSize,
    last_poll: f64,
    notice: String,
}
impl Default for Terminal {
    fn default() -> Self {
        Self {
            client: None,
            session: None,
            creating: None,
            reading: None,
            writing: None,
            closing: false,
            name: String::new(),
            running: false,
            drained: false,
            parser: vt100::Parser::new(24, 80, 2000),
            offset: 0,
            input: VecDeque::new(),
            dimensions: TerminalSize { rows: 24, cols: 80 },
            sent_dimensions: TerminalSize { rows: 24, cols: 80 },
            last_poll: -100.,
            notice: String::new(),
        }
    }
}
impl Terminal {
    pub fn busy(&self) -> bool {
        self.creating.is_some()
    }
    pub fn open(&mut self, ctx: &egui::Context, client: Client, stack: &str, name: &str) {
        if self.busy() {
            return;
        }
        self.close(ctx);
        *self = Self::default();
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
        if let (Some(client), Some(id)) = (&self.client, self.session.take()) {
            client.request(
                ctx,
                &format!("/terminals/{id}/close"),
                Some(serde_json::json!({})),
            );
        }
        self.reading = None;
        self.writing = None;
        self.input.clear();
        self.running = false;
        self.notice = "Disconnected".into();
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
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
                Err(error) => self.notice = error,
            }
        }
        if let Some(reply) = self.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.reading = None;
            match reply.and_then(|v| {
                serde_json::from_value::<TerminalOutput>(v).map_err(|e| e.to_string())
            }) {
                Ok(output) => {
                    if output.truncated {
                        self.parser =
                            vt100::Parser::new(self.dimensions.rows, self.dimensions.cols, 2000);
                        self.notice = "Earlier output expired while disconnected.".into();
                    }
                    self.parser.process(&output.data);
                    self.offset = output.next_offset;
                    self.running = output.running;
                    self.drained = !output.running && output.data.is_empty();
                    if let Some(error) = output.error {
                        self.notice = error;
                    } else if !self.running {
                        self.notice =
                            format!("Shell exited ({})", output.exit_code.unwrap_or_default());
                    }
                }
                Err(error) => {
                    self.notice = error;
                    self.running = false;
                    self.drained = true;
                }
            }
        }
        if let Some(reply) = self.writing.as_ref().and_then(|r| r.try_recv().ok()) {
            self.writing = None;
            if let Err(error) = reply {
                self.notice = format!("Input failed: {error}. Reconnect before continuing.");
                self.input.clear();
                self.running = false;
                self.drained = true;
            }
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
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let colors = Palette::of(ui);
        ui.horizontal(|ui| {
            if self.name.is_empty() {
                ui.label("Select a running VM in the tree, then open its shell.");
            } else {
                ui.strong(format!("{} · SSH", self.name));
            }
            if self.busy() {
                ui.spinner();
            }
            if self.session.is_some() && ui.small_button("Disconnect").clicked() {
                self.close(ui.ctx());
            }
            if ui.small_button("Copy screen").clicked() {
                ui.ctx().copy_text(self.parser.screen().contents());
            }
            ui.label(
                RichText::new("Click to type · Ctrl+C interrupts · scroll for history")
                    .small()
                    .color(colors.muted),
            );
        });
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).color(colors.warning));
        }
        let (_, rect) = ui.allocate_space(ui.available_size());
        let id = egui::Id::new("vm_terminal_screen");
        // Use a stable focus ID independent of the panel's dynamic controls.
        let focus = ui.interact(rect, id, egui::Sense::click());
        if focus.clicked() {
            focus.request_focus();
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
        let bg = Color32::from_rgb(18, 21, 25);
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
            self.dimensions = dimensions;
            self.parser
                .screen_mut()
                .set_size(dimensions.rows, dimensions.cols);
        }
        if focus.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let offset = (self.parser.screen().scrollback() as i32
                    + (scroll / 4.).round() as i32)
                    .max(0) as usize;
                self.parser.screen_mut().set_scrollback(offset);
            }
        }
        if focus.has_focus() && self.running {
            let events = ui.input(|i| i.events.clone());
            for event in events {
                let bytes = encode(
                    &event,
                    self.parser.screen().application_cursor(),
                    self.parser.screen().bracketed_paste(),
                );
                if !bytes.is_empty() && self.input.len() + bytes.len() <= 64 * 1024 {
                    self.input.extend(bytes);
                    self.parser.screen_mut().set_scrollback(0);
                }
            }
            ui.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_)
                    )
                })
            });
        }
        let screen = self.parser.screen();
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
        if !screen.hide_cursor() && screen.scrollback() == 0 && self.running {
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

fn encode(event: &egui::Event, application_cursor: bool, bracketed_paste: bool) -> Vec<u8> {
    use egui::{Event, Key};
    match event {
        // Native eframe consumes these shortcuts before emitting Key events.
        #[cfg(not(target_arch = "wasm32"))]
        Event::Copy => vec![3],
        #[cfg(not(target_arch = "wasm32"))]
        Event::Cut => vec![24],
        Event::Text(text) => text.as_bytes().to_vec(),
        Event::Paste(text) => {
            let text = text.replace('\n', "\r");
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
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(encode(&egui::Event::Copy, false, false), b"\x03");
        assert_eq!(
            encode(&key(egui::Key::ArrowUp, egui::Modifiers::NONE), true, false),
            b"\x1bOA"
        );
        assert_eq!(
            encode(&egui::Event::Paste("one\ntwo".into()), false, true),
            b"\x1b[200~one\rtwo\x1b[201~"
        );
        let mut parser = vt100::Parser::new(4, 40, 0);
        parser.process(b"\x1b[32mready\x1b[0m\r\n");
        assert_eq!(
            parser.screen().cell(0, 0).unwrap().fgcolor(),
            vt100::Color::Idx(2)
        );
        assert_eq!(parser.screen().contents(), "ready");
    }
}
