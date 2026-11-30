// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! A selection keeps the displayed screen stable while new PTY output arrives.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Position {
    pub row: u16,
    pub col: u16,
}

pub(super) struct Selection {
    pub screen: vt100::Screen,
    pub anchor: Position,
    pub end: Position,
}

impl Selection {
    pub fn new(screen: &vt100::Screen, anchor: Position) -> Self {
        Self {
            screen: screen.clone(),
            anchor,
            end: anchor,
        }
    }

    pub fn contains(&self, row: u16, col: u16) -> bool {
        let position = Position { row, col };
        self.anchor.min(self.end) <= position && position < self.anchor.max(self.end)
    }

    pub fn text(&self) -> String {
        let start = self.anchor.min(self.end);
        let end = self.anchor.max(self.end);
        self.screen
            .contents_between(start.row, start.col, end.row, end.col)
    }
}

pub(super) fn position(
    pointer: egui::Pos2,
    area: egui::Rect,
    cell: egui::Vec2,
    screen: &vt100::Screen,
) -> Position {
    let (rows, cols) = screen.size();
    let row = ((pointer.y - area.top()) / cell.y)
        .floor()
        .clamp(0., (rows.get() - 1) as f32) as u16;
    let mut col = ((pointer.x - area.left()) / cell.x)
        .round()
        .clamp(0., cols.get() as f32) as u16;
    // A wide glyph and its combining marks must be selected as one unit.
    if screen
        .cell(row, col)
        .is_some_and(vt100::Cell::is_wide_continuation)
    {
        col -= 1;
    }
    Position { row, col }
}
