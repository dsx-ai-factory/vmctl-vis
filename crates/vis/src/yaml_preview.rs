// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Virtual source rows keep glyph layout proportional to the viewport. The
//! complete serialized document remains available to copy and export.
use eframe::egui::{self, RichText};
use std::ops::Range;

pub(super) struct YamlPreview {
    text: String,
    lines: Vec<Range<usize>>,
    columns: usize,
}

impl YamlPreview {
    pub fn new(text: String) -> Self {
        let mut start = 0;
        let mut columns = 0;
        let lines = text
            .split_inclusive('\n')
            .map(|line| {
                let end = start + line.trim_end_matches(['\r', '\n']).len();
                columns = columns.max(line.trim_end_matches(['\r', '\n']).chars().count());
                let range = start..end;
                start += line.len();
                range
            })
            .collect();
        Self {
            text,
            lines,
            columns,
        }
    }

    pub fn show(&self, ui: &mut egui::Ui) {
        profiling::scope!("editor.yaml_preview");
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(self.text.clone());
        }
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
        let width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M')) * self.columns as f32;
        egui::ScrollArea::both()
            .id_salt("yaml_source")
            .auto_shrink([false, false])
            .show_rows(ui, row_height, self.lines.len(), |ui, rows| {
                ui.set_min_width(width);
                for row in rows {
                    ui.push_id(row, |ui| {
                        ui.set_min_height(row_height);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&self.text[self.lines[row].clone()]).monospace(),
                            )
                            .extend()
                            .selectable(true),
                        );
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_rows_preserve_unicode_blank_lines_and_full_copy() {
        let text = "name: café\r\n\r\n# 你好\n";
        let preview = YamlPreview::new(text.into());
        let rows: Vec<_> = preview
            .lines
            .iter()
            .map(|range| &preview.text[range.clone()])
            .collect();
        assert_eq!(rows, ["name: café", "", "# 你好"]);
        assert_eq!(preview.columns, 10);
        assert_eq!(preview.text, text);
    }

    #[test]
    fn large_source_only_lays_out_visible_rows() {
        let text = (0..100_000).map(|i| format!("value-{i}: true\n")).collect();
        let preview = YamlPreview::new(text);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| preview.show(ui));
                },
            );
            assert!(
                output.shapes.len() < 200,
                "source preview must not shape the full document"
            );
            output.textures_delta.clear();
        }
    }
}
