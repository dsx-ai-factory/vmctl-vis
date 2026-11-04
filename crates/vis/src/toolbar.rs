// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! A single application bar; infrequent commands live in conventional menus.
use super::*;

impl App {
    pub(super) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        t: &mut Arc<Topology>,
        state: &live::State,
    ) {
        let colors = Palette::of(ui);
        egui::Panel::top("header")
            .exact_size(40.0)
            .frame(
                egui::Frame::new()
                    .fill(colors.panel)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().button_padding = egui::vec2(8.0, 4.0);
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                egui::MenuBar::new()
                    .style(|style: &mut egui::Style| {
                        egui::containers::menu::menu_style(style);
                        style.spacing.button_padding = egui::vec2(8.0, 4.0);
                    })
                    .config(egui::containers::menu::MenuConfig::new().style(
                        |style: &mut egui::Style| {
                            egui::containers::menu::menu_style(style);
                            style.spacing.item_spacing.y = 4.0;
                            style.spacing.button_padding = egui::vec2(8.0, 4.0);
                        },
                    ))
                    .ui(ui, |ui| {
                        ui.label(RichText::new("vmctl").size(16.0).strong());
                        ui.add_space(10.0);
                        self.file_menu(ui, state);
                        self.edit_menu(ui, t);
                        self.view_menu(ui);
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        // Reserve actions first. The title uses only the remaining space,
                        // so a long stack name never wraps or displaces the controls.
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.connection_button(ui, state);
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(8.0);
                            self.live.stack_actions(ui, &self.doc, state);
                            ui.add_space(16.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width().max(0.0), 28.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| self.document_title(ui),
                            );
                        });
                    });
            });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui, state: &live::State) {
        ui.menu_button("File", |ui| {
            ui.set_min_width(220.0);
            #[cfg(target_arch = "wasm32")]
            self.browser_open_button(ui);
            self.live
                .stack_picker(ui, &mut self.launcher, &self.doc, state);
            ui.separator();
            let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ));
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    egui::Button::new(if cfg!(target_arch = "wasm32") {
                        "Download YAML…"
                    } else {
                        "Export YAML…"
                    })
                    .shortcut_text(shortcut),
                )
                .clicked()
            {
                self.yaml_export_open = true;
                ui.close();
            }
            #[cfg(not(target_arch = "wasm32"))]
            if ui
                .add_enabled(self.pending.is_none(), egui::Button::new("Validate"))
                .clicked()
            {
                self.start_work(false);
                ui.close();
            }
            #[cfg(target_arch = "wasm32")]
            self.browser_json_button(ui);
        });
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui, t: &mut Arc<Topology>) {
        ui.menu_button("Edit", |ui| {
            ui.set_min_width(180.0);
            for (label, key, enabled) in [
                ("Undo", egui::Key::Z, self.doc.can_undo()),
                ("Redo", egui::Key::Y, self.doc.can_redo()),
            ] {
                let shortcut = ui
                    .ctx()
                    .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key));
                if ui
                    .add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut))
                    .clicked()
                {
                    if key == egui::Key::Z {
                        self.doc.undo();
                    } else {
                        self.doc.redo();
                    }
                    *t = Arc::new(manifest::topology(&self.doc));
                    ui.close();
                }
            }
        });
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("View", |ui| {
            ui.set_min_width(200.0);
            self.workspace.menu_contents(ui);
            ui.separator();
            let (label, next_theme) = match self.theme {
                egui::Theme::Dark => ("Light mode", egui::Theme::Light),
                egui::Theme::Light => ("Dark mode", egui::Theme::Dark),
            };
            if ui.button(label).clicked() {
                self.theme = next_theme;
                ui.ctx().set_theme(next_theme);
                ui.ctx().request_discard("color theme changed");
                ui.close();
            }
        });
    }

    fn document_title(&self, ui: &mut egui::Ui) {
        let colors = Palette::of(ui);
        let name = self.doc.name();
        let dirty = self.doc.dirty();
        // Reserve room only for the draft indicator; runtime status lives in the connection button.
        let reserved = if dirty { 108.0 } else { 48.0 };
        let title = RichText::new(&name).strong();
        let text_width = egui::WidgetText::from(title.clone())
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            )
            .size()
            .x;
        let width = (ui.available_width() - reserved)
            .clamp(0.0, 340.0)
            .min(text_width);
        ui.add_sized([width, 28.0], egui::Label::new(title).truncate())
            .on_hover_text(format!(
                "{}\n{}",
                name,
                self.doc
                    .source
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "Unsaved document".into())
            ));
        ui.add_space(6.0);
        ui.label(
            RichText::new(if dirty {
                "Draft · unexported"
            } else {
                "Draft"
            })
            .small()
            .color(if dirty { colors.warning } else { colors.muted }),
        );
    }

    fn connection_button(&mut self, ui: &mut egui::Ui, state: &live::State) {
        let colors = Palette::of(ui);
        let error = self.launcher.connection_error();
        let (label, color) = if state.fresh {
            let status = state
                .stack
                .as_ref()
                .map(|stack| stack.state.as_str())
                .unwrap_or("not deployed");
            let label = status
                .split_whitespace()
                .map(|word| {
                    let mut chars = word.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            (label, colors.green)
        } else {
            let gray = if ui.visuals().dark_mode { 160 } else { 100 };
            ("No Connection".to_owned(), egui::Color32::from_gray(gray))
        };
        let hint = if error.is_empty() {
            "Open connection settings".to_owned()
        } else {
            format!("{error}\nOpen connection settings")
        };
        if ui
            .add(
                egui::Button::new(RichText::new(label).strong().color(color))
                    .fill(theme::tint(colors.panel, color, 0.14))
                    .stroke(egui::Stroke::new(1.0, color))
                    .min_size(egui::vec2(0.0, 28.0)),
            )
            .on_hover_text(hint)
            .clicked()
        {
            self.launcher.open_connection();
        }
    }
}
