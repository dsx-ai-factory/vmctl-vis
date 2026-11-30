// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Integrated terminal controls and layout; process lifetime lives in the parent module.
use super::*;
use egui_dock::{DockArea, TabViewer};

#[derive(Clone)]
enum DragTerminal {
    Session(TerminalId),
    Vm(String),
}

enum Command {
    Select(TerminalId, bool),
    New(String, Option<(TerminalId, Split)>),
    Move(TerminalId, TerminalId, Split),
    Unsplit(TerminalId),
    Close(TerminalId),
    Relaunch(TerminalId),
    Copy(TerminalId, bool),
    Paste(TerminalId),
}

impl Terminals {
    pub fn show(&mut self, ui: &mut egui::Ui, client: &Client, stack: Option<&Stack>, fresh: bool) {
        let mut command = self.toolbar(ui, stack, fresh);
        ui.add_space(3.0);
        egui::Panel::right("terminal_sessions")
            .default_size(240.0)
            .size_range(150.0..=360.0)
            .resizable(true)
            .frame(egui::Frame::NONE.inner_margin(4))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.session_list(ui, stack, fresh, &mut command);
                    });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BACKGROUND))
            .show(ui, |ui| {
                if let Some(index) = self.active.and_then(|id| self.group_index(id)) {
                    let mut panes =
                        std::mem::replace(&mut self.groups[index].panes, DockState::new(vec![]));
                    for (_, leaf) in panes.iter_leaves_mut() {
                        leaf.tab_bar_hidden = true;
                    }
                    let mut style = egui_dock::Style::from_egui(ui.style());
                    style.tab.tab_body.inner_margin = egui::Margin::ZERO;
                    style.tab.tab_body.bg_fill = BACKGROUND;
                    style.separator.width = 5.0;
                    style.buttons.show_tab_bar_size = 0.0;
                    style.buttons.show_tab_bar_hover_expand = 0.0;
                    DockArea::new(&mut panes)
                        .id(egui::Id::new(("terminal_group", self.groups[index].id)))
                        .style(style)
                        .hidable_tab_bars(true)
                        .tab_context_menus(false)
                        .draggable_tabs(false)
                        .show_close_buttons(false)
                        .show_leaf_collapse_buttons(false)
                        .show_leaf_close_all_buttons(false)
                        .show_inside(
                            ui,
                            &mut PaneViewer {
                                terminals: self,
                                stack,
                                fresh,
                                command: &mut command,
                            },
                        );
                    self.groups[index].panes = panes;
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(if stack.is_some() {
                                "No terminal open"
                            } else {
                                "No stack connected"
                            })
                            .color(Color32::GRAY),
                        );
                    });
                }
            });
        if let Some(command) = command {
            self.execute(ui.ctx(), client, stack, fresh, command);
        }
    }

    fn toolbar(&self, ui: &mut egui::Ui, stack: Option<&Stack>, fresh: bool) -> Option<Command> {
        let mut command = None;
        let active = self
            .active
            .and_then(|id| self.sessions.get(&id).map(|s| (id, s)));
        let default_vm = active.map(|(_, s)| s.name.as_str()).or_else(|| {
            stack.and_then(|s| {
                s.resources
                    .iter()
                    .find(|r| r.has_terminal())
                    .map(|r| r.name.as_str())
            })
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(active.map_or_else(|| "Terminal".into(), |(_, s)| s.title()))
                    .color(Palette::of(ui).muted),
            );
            if active.is_some_and(|(_, s)| s.busy()) {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(active.is_some(), |ui| {
                    ui.menu_button("…", |ui| {
                        if let Some((id, session)) = active {
                            if ui
                                .add_enabled(session.has_selection(), egui::Button::new("Copy"))
                                .clicked()
                            {
                                command = Some(Command::Copy(id, false));
                                ui.close();
                            }
                            if ui
                                .add_enabled(session.running, egui::Button::new("Paste"))
                                .clicked()
                            {
                                command = Some(Command::Paste(id));
                                ui.close();
                            }
                            if ui.button("Copy screen").clicked() {
                                command = Some(Command::Copy(id, true));
                                ui.close();
                            }
                            if self
                                .group_index(id)
                                .is_some_and(|i| self.groups[i].panes.iter_all_tabs().count() > 1)
                                && ui.button("Unsplit terminal").clicked()
                            {
                                command = Some(Command::Unsplit(id));
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !session.running
                                        && !session.busy()
                                        && Self::can_open(stack, &session.name, fresh),
                                    egui::Button::new("Relaunch terminal"),
                                )
                                .clicked()
                            {
                                command = Some(Command::Relaunch(id));
                                ui.close();
                            }
                        }
                    });
                    if ui.button("Close").on_hover_text("Close terminal").clicked() {
                        command = active.map(|(id, _)| Command::Close(id));
                    }
                    dropdown(ui, |ui| {
                        if let Some((id, session)) = active {
                            if ui
                                .add_enabled(
                                    Self::can_open(stack, &session.name, fresh),
                                    egui::Button::new("Split down"),
                                )
                                .clicked()
                            {
                                command = Some(Command::New(
                                    session.name.clone(),
                                    Some((id, Split::Below)),
                                ));
                                ui.close();
                            }
                            ui.menu_button("Split another VM", |ui| {
                                vm_menu(ui, stack, fresh, |name| {
                                    command = Some(Command::New(name, Some((id, Split::Right))))
                                });
                            });
                        }
                    });
                    let can_split =
                        active.is_some_and(|(_, s)| Self::can_open(stack, &s.name, fresh));
                    if ui
                        .add_enabled(can_split, egui::Button::new("Split"))
                        .on_hover_text("Split right")
                        .clicked()
                        && let Some((id, session)) = active
                    {
                        command =
                            Some(Command::New(session.name.clone(), Some((id, Split::Right))));
                    }
                });
                dropdown(ui, |ui| {
                    vm_menu(ui, stack, fresh, |name| {
                        command = Some(Command::New(name, None))
                    });
                })
                .on_hover_text("New terminal for a VM");
                let can_new = default_vm.is_some_and(|name| Self::can_open(stack, name, fresh));
                if ui
                    .add_enabled(can_new, egui::Button::new("+"))
                    .on_hover_text("New terminal")
                    .clicked()
                    && let Some(name) = default_vm
                {
                    command = Some(Command::New(name.into(), None));
                }
            });
        });
        command
    }

    fn session_list(
        &self,
        ui: &mut egui::Ui,
        stack: Option<&Stack>,
        fresh: bool,
        command: &mut Option<Command>,
    ) {
        let order: Vec<_> = self
            .groups
            .iter()
            .flat_map(|g| g.panes.iter_all_tabs().map(|(_, &id)| id))
            .collect();
        for group in &self.groups {
            let ids: Vec<_> = group.panes.iter_all_tabs().map(|(_, &id)| id).collect();
            for (i, &id) in ids.iter().enumerate() {
                let Some(session) = self.sessions.get(&id) else {
                    continue;
                };
                ui.push_id(id, |ui| {
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 25.0));
                    let body = egui::Rect::from_min_max(rect.min, rect.max - vec2(48.0, 0.0));
                    let response = ui.interact(body, row_id(id), egui::Sense::click_and_drag());
                    let colors = Palette::of(ui);
                    if self.active == Some(id) || response.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            2.0,
                            if self.active == Some(id) {
                                ui.visuals().selection.bg_fill
                            } else {
                                colors.raised
                            },
                        );
                    }
                    if response.has_focus() {
                        ui.painter().rect_stroke(
                            rect,
                            2.0,
                            egui::Stroke::new(1.0, colors.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let prefix = if ids.len() > 1 { "   >_" } else { ">_" };
                    let title = if session.running {
                        session.title()
                    } else {
                        format!("{} · {}", session.title(), session.status())
                    };
                    ui.painter_at(body.shrink2(vec2(3.0, 0.0))).text(
                        body.left_center() + vec2(3.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        format!("{prefix} {title}"),
                        FontId::proportional(13.0),
                        if session.failed {
                            colors.warning
                        } else {
                            colors.text
                        },
                    );
                    if ids.len() > 1 {
                        let x = rect.left() + 5.0;
                        let y = rect.center().y;
                        let stroke = egui::Stroke::new(1.0, colors.muted);
                        ui.painter().line_segment(
                            [
                                egui::pos2(x, if i == 0 { y } else { rect.top() - 3.0 }),
                                egui::pos2(
                                    x,
                                    if i + 1 == ids.len() {
                                        y
                                    } else {
                                        rect.bottom() + 3.0
                                    },
                                ),
                            ],
                            stroke,
                        );
                        ui.painter()
                            .line_segment([egui::pos2(x, y), egui::pos2(x + 6.0, y)], stroke);
                    }
                    if response.clicked() {
                        response.request_focus();
                        *command = Some(Command::Select(id, false));
                    }
                    if response.double_clicked() {
                        *command = Some(Command::Select(id, true));
                    }
                    if response.has_focus() {
                        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete))
                        {
                            *command = Some(Command::Close(id));
                        }
                        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
                        {
                            *command = Some(Command::Select(id, true));
                        }
                        let delta = if ui
                            .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
                        {
                            -1
                        } else if ui.input_mut(|i| {
                            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                        }) {
                            1
                        } else {
                            0
                        };
                        if delta != 0
                            && let Some(index) = order.iter().position(|&other| other == id)
                        {
                            let next = order[(index as isize + delta)
                                .clamp(0, order.len() as isize - 1)
                                as usize];
                            ui.ctx().memory_mut(|m| m.request_focus(row_id(next)));
                            *command = Some(Command::Select(next, false));
                        }
                    }
                    response.dnd_set_drag_payload(DragTerminal::Session(id));
                    let can_open = Self::can_open(stack, &session.name, fresh);
                    response.context_menu(|ui| {
                        for (label, direction) in [
                            ("Split terminal", Split::Right),
                            ("Split down", Split::Below),
                        ] {
                            if ui.add_enabled(can_open, egui::Button::new(label)).clicked() {
                                *command =
                                    Some(Command::New(session.name.clone(), Some((id, direction))));
                                ui.close();
                            }
                        }
                        if ids.len() > 1 && ui.button("Unsplit terminal").clicked() {
                            *command = Some(Command::Unsplit(id));
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                can_open && !session.running && !session.busy(),
                                egui::Button::new("Relaunch terminal"),
                            )
                            .clicked()
                        {
                            *command = Some(Command::Relaunch(id));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Close terminal").clicked() {
                            *command = Some(Command::Close(id));
                            ui.close();
                        }
                    });
                    response.on_hover_text(format!(
                        "{} · {}\n{}",
                        session.title(),
                        session.status(),
                        session.notice
                    ));
                    let split_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.right() - 47.0, rect.top()),
                        egui::pos2(rect.right() - 24.0, rect.bottom()),
                    );
                    if action_icon(ui, split_rect, Icon::Split, can_open, "Split terminal")
                        .clicked()
                    {
                        *command =
                            Some(Command::New(session.name.clone(), Some((id, Split::Right))));
                    }
                    let close_rect = egui::Rect::from_min_max(
                        egui::pos2(rect.right() - 23.0, rect.top()),
                        rect.max,
                    );
                    if action_icon(ui, close_rect, Icon::Trash, true, "Close terminal").clicked() {
                        *command = Some(Command::Close(id));
                    }
                });
            }
        }
        let available: Vec<_> = stack
            .into_iter()
            .flat_map(|s| &s.resources)
            .filter(|vm| {
                vm.kind == vmctl_vis_api::ResourceKind::Vm
                    && !self.sessions.values().any(|s| s.name == vm.name)
            })
            .collect();
        if !available.is_empty() {
            if !self.sessions.is_empty() {
                ui.separator();
            }
            ui.label(RichText::new("VMs").small().color(Palette::of(ui).muted));
            for vm in available {
                let response = ui.add_enabled(
                    Self::can_open(stack, &vm.name, fresh),
                    egui::Button::new(())
                        .left_text(format!("+  {}", vm.name))
                        .frame(false)
                        .min_size(vec2(ui.available_width(), 25.0))
                        .sense(egui::Sense::click_and_drag())
                        .truncate(),
                );
                if response.clicked() {
                    *command = Some(Command::New(vm.name.clone(), None));
                }
                response.dnd_set_drag_payload(DragTerminal::Vm(vm.name.clone()));
                response.on_hover_text("Open terminal");
            }
        }
    }

    fn execute(
        &mut self,
        ctx: &egui::Context,
        client: &Client,
        stack: Option<&Stack>,
        fresh: bool,
        command: Command,
    ) {
        let focus_screen = !matches!(command, Command::Select(_, false));
        match command {
            Command::Copy(id, all) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    session.copy(ctx, all);
                }
            }
            Command::Paste(id) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    session.request_paste(ctx, id);
                }
            }
            Command::Select(id, _) => {
                if self.sessions.contains_key(&id) {
                    self.active = Some(id);
                }
            }
            Command::New(name, target) => {
                if let Some(stack) = stack
                    && let Some(id) = self.new_session(ctx, client, stack, &name, fresh)
                    && let Some((target, direction)) = target
                {
                    self.split(id, target, direction);
                }
            }
            Command::Move(id, target, direction) => self.split(id, target, direction),
            Command::Unsplit(id) => self.unsplit(id),
            Command::Close(id) => self.close_session(ctx, id),
            Command::Relaunch(id) => {
                if let Some(stack) = stack
                    && let Some(session) = self.sessions.get_mut(&id)
                    && Self::can_open(Some(stack), &session.name, fresh)
                    && !session.running
                    && !session.busy()
                {
                    let name = session.name.clone();
                    session.open(ctx, client.clone(), &stack.id, &name);
                    self.active = Some(id);
                }
            }
        }
        if focus_screen && let Some(id) = self.active {
            ctx.memory_mut(|m| m.request_focus(screen_id(id)));
        }
    }
}

fn vm_menu(
    ui: &mut egui::Ui,
    stack: Option<&Stack>,
    fresh: bool,
    mut selected: impl FnMut(String),
) {
    for vm in stack
        .into_iter()
        .flat_map(|s| &s.resources)
        .filter(|r| r.kind == vmctl_vis_api::ResourceKind::Vm)
    {
        if ui
            .add_enabled(
                Terminals::can_open(stack, &vm.name, fresh),
                egui::Button::new(&vm.name),
            )
            .clicked()
        {
            selected(vm.name.clone());
            ui.close();
        }
    }
    if stack.is_none() {
        ui.label("No stack connected");
    }
}

fn dropdown(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let response = ui.menu_button("  ", contents).response;
    let center = response.rect.center();
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-3.0, -1.5),
            center + vec2(0.0, 1.5),
            center + vec2(3.0, -1.5),
        ],
        egui::Stroke::new(1.2, ui.visuals().text_color()),
    ));
    response
}

enum Icon {
    Split,
    Trash,
}
fn action_icon(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let response = child.add_enabled(
        enabled,
        egui::Button::new("").frame(false).min_size(rect.size()),
    );
    let color = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let stroke = egui::Stroke::new(1.2, color);
    let r = egui::Rect::from_center_size(rect.center(), vec2(12.0, 12.0));
    match icon {
        Icon::Split => {
            ui.painter()
                .rect_stroke(r, 1.0, stroke, egui::StrokeKind::Inside);
            ui.painter()
                .line_segment([r.center_top(), r.center_bottom()], stroke);
        }
        Icon::Trash => {
            ui.painter().rect_stroke(
                egui::Rect::from_min_max(r.min + vec2(2.0, 3.0), r.max - vec2(2.0, 0.0)),
                1.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            ui.painter().line_segment(
                [r.min + vec2(0.0, 2.0), r.right_top() + vec2(0.0, 2.0)],
                stroke,
            );
            ui.painter().line_segment(
                [r.min + vec2(4.0, 0.0), r.right_top() - vec2(4.0, 0.0)],
                stroke,
            );
        }
    }
    response.on_hover_text(tooltip)
}

struct PaneViewer<'a> {
    terminals: &'a mut Terminals,
    stack: Option<&'a Stack>,
    fresh: bool,
    command: &'a mut Option<Command>,
}
impl TabViewer for PaneViewer<'_> {
    type Tab = TerminalId;
    fn title(&mut self, id: &mut TerminalId) -> egui::WidgetText {
        self.terminals.sessions[id].title().into()
    }
    fn id(&mut self, id: &mut TerminalId) -> egui::Id {
        screen_id(*id).with("pane")
    }
    fn scroll_bars(&self, _: &TerminalId) -> [bool; 2] {
        [false, false]
    }
    fn ui(&mut self, ui: &mut egui::Ui, id: &mut TerminalId) {
        let rect = ui.max_rect();
        if let Some(session) = self.terminals.sessions.get_mut(id) {
            if !session.running && !session.busy() {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            Terminals::can_open(self.stack, &session.name, self.fresh),
                            egui::Button::new("Relaunch"),
                        )
                        .clicked()
                    {
                        *self.command = Some(Command::Relaunch(*id));
                    }
                    if ui.button("Close terminal").clicked() {
                        *self.command = Some(Command::Close(*id));
                    }
                });
            }
            session.show(ui, *id);
        }
        if ui.ctx().memory(|m| m.has_focus(screen_id(*id))) {
            self.terminals.active = Some(*id);
        }
        if let Some(drag) = egui::DragAndDrop::payload::<DragTerminal>(ui.ctx())
            && !matches!(*drag, DragTerminal::Session(source) if source == *id)
            && let Some(pointer) = ui
                .input(|i| i.pointer.interact_pos())
                .filter(|p| rect.contains(*p))
        {
            let relative = (pointer - rect.center()) / rect.size();
            let (direction, preview) = if relative.x.abs() > relative.y.abs() {
                if relative.x < 0.0 {
                    (
                        Split::Left,
                        egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.center().x, rect.bottom()),
                        ),
                    )
                } else {
                    (
                        Split::Right,
                        egui::Rect::from_min_max(egui::pos2(rect.center().x, rect.top()), rect.max),
                    )
                }
            } else if relative.y < 0.0 {
                (
                    Split::Above,
                    egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.center().y)),
                )
            } else {
                (
                    Split::Below,
                    egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y), rect.max),
                )
            };
            let accent = Palette::of(ui).accent;
            ui.painter()
                .rect_filled(preview, 0.0, accent.gamma_multiply(0.18));
            ui.painter().rect_stroke(
                preview,
                0.0,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
            if ui.input(|i| i.pointer.any_released()) {
                egui::DragAndDrop::clear_payload(ui.ctx());
                *self.command = Some(match &*drag {
                    DragTerminal::Session(source) => Command::Move(*source, *id, direction),
                    DragTerminal::Vm(name) => Command::New(name.clone(), Some((*id, direction))),
                });
            }
        }
    }
}
