// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use selection::Position;

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn terminal() -> Terminal {
    let mut terminal = Terminal {
        running: true,
        ..Terminal::default()
    };
    terminal.parser.process(b"copy this\r\nnext line");
    terminal
}

fn select(terminal: &mut Terminal) {
    terminal.selection = Some(Selection {
        screen: terminal.parser.screen().clone(),
        anchor: Position { row: 0, col: 0 },
        end: Position { row: 0, col: 9 },
    });
}

#[test]
fn terminal_resize_and_selection_preserve_nonzero_screen_bounds() {
    let ctx = egui::Context::default();
    let mut terminal = Terminal::default();
    for size in [vec2(40., 20.), vec2(600., 300.)] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| terminal.show(ui, 0),
        );
        output.textures_delta.clear();
        let (rows, cols) = terminal.parser.screen().size();
        assert_eq!(
            (rows.get(), cols.get()),
            (terminal.dimensions.rows, terminal.dimensions.cols)
        );
        assert!(rows.get() >= 2 && cols.get() >= 20);
        let position = selection::position(
            egui::pos2(10_000., 10_000.),
            egui::Rect::from_min_size(egui::Pos2::ZERO, size),
            vec2(8., 17.),
            terminal.parser.screen(),
        );
        assert_eq!(
            position,
            Position {
                row: rows.get() - 1,
                col: cols.get()
            }
        );
    }
}

#[test]
fn clipboard_shortcuts_never_leak_control_bytes_with_a_selection() {
    let ctx = egui::Context::default();
    let mut terminal = terminal();
    select(&mut terminal);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        for modifiers in [
            egui::Modifiers::CTRL,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            egui::Modifiers::MAC_CMD,
        ] {
            terminal.handle_event(ui.ctx(), 0, &key(egui::Key::C, modifiers), modifiers);
            terminal.handle_event(ui.ctx(), 0, &egui::Event::Copy, modifiers);
        }
    });
    output.textures_delta.clear();
    assert!(terminal.input.is_empty());
    assert!(terminal.has_selection());
    assert!(output.platform_output.commands.iter().any(
        |command| matches!(command, egui::OutputCommand::CopyText(text) if text == "copy this")
    ));
}

#[test]
fn interrupt_and_copy_without_selection_remain_distinct() {
    let ctx = egui::Context::default();
    let mut terminal = terminal();
    for modifiers in [
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        egui::Modifiers::MAC_CMD,
        egui::Modifiers::NONE,
    ] {
        terminal.handle_event(&ctx, 0, &egui::Event::Copy, modifiers);
    }
    assert!(terminal.input.is_empty());
    terminal.handle_event(&ctx, 0, &egui::Event::Copy, egui::Modifiers::CTRL);
    assert_eq!(terminal.input.drain(..).collect::<Vec<_>>(), b"\x03");
    terminal.handle_event(
        &ctx,
        0,
        &key(egui::Key::C, egui::Modifiers::CTRL),
        egui::Modifiers::CTRL,
    );
    assert_eq!(terminal.input.drain(..).collect::<Vec<_>>(), b"\x03");
    terminal.handle_event(&ctx, 0, &egui::Event::Cut, egui::Modifiers::CTRL);
    assert_eq!(terminal.input.drain(..).collect::<Vec<_>>(), b"\x18");
}

#[test]
fn paste_is_sent_once_with_unicode_and_normalized_line_endings() {
    let ctx = egui::Context::default();
    let mut terminal = terminal();
    select(&mut terminal);
    let text = "a\r\nβ\n界\rc\t";
    for bracketed in [false, true] {
        terminal.parser.process(if bracketed {
            b"\x1b[?2004h"
        } else {
            b"\x1b[?2004l"
        });
        // Web delivers both the key and paste; native delivers only paste.
        terminal.handle_event(
            &ctx,
            0,
            &key(egui::Key::V, egui::Modifiers::CTRL),
            egui::Modifiers::CTRL,
        );
        terminal.handle_event(
            &ctx,
            0,
            &egui::Event::Paste(text.into()),
            egui::Modifiers::CTRL,
        );
        let expected = if bracketed {
            "\x1b[200~a\rβ\r界\rc\t\x1b[201~"
        } else {
            "a\rβ\r界\rc\t"
        };
        assert_eq!(
            terminal.input.drain(..).collect::<Vec<_>>(),
            expected.as_bytes()
        );
    }
    assert!(!terminal.has_selection());
    assert!(encode(&egui::Event::Paste(String::new()), false, true).is_empty());
}

#[test]
fn large_pastes_queue_whole_or_report_failure_without_dropping_existing_input() {
    let mut terminal = terminal();
    let text = "λ".repeat(40_000);
    terminal.queue_event(&egui::Event::Paste(text.clone()));
    assert_eq!(terminal.input.len(), text.len());
    terminal.queue_event(&egui::Event::Paste("x".repeat(MAX_QUEUED_INPUT)));
    assert!(!terminal.clipboard_notice.is_empty());
    assert_eq!(
        terminal.input.drain(..).collect::<Vec<_>>(),
        text.as_bytes()
    );
}

#[test]
fn selection_preserves_wrapped_text_wide_glyphs_and_output_snapshot() {
    let (rows, cols) = nonzero_dimensions(TerminalSize { rows: 5, cols: 8 });
    let mut parser = vt100::Parser::new(rows, cols, 20);
    parser.process("abcdef界e\u{301}f\r\nlast".as_bytes());
    let mut selection = Selection::new(parser.screen(), Position { row: 0, col: 0 });
    selection.end = Position { row: 2, col: 4 };
    assert_eq!(selection.text(), "abcdef界e\u{301}f\nlast");
    std::mem::swap(&mut selection.anchor, &mut selection.end);
    assert_eq!(selection.text(), "abcdef界e\u{301}f\nlast");
    parser.process(b"\x1b[2J\x1b[Hchanged");
    assert_eq!(selection.text(), "abcdef界e\u{301}f\nlast");
    assert!(selection.contains(0, 6));
    assert!(selection.contains(0, 7));
    assert!(!selection.contains(2, 4));
}

#[test]
fn selection_can_copy_scrollback() {
    let (rows, cols) = nonzero_dimensions(TerminalSize { rows: 2, cols: 20 });
    let mut parser = vt100::Parser::new(rows, cols, 20);
    parser.process(b"old\r\nnew\r\nlatest");
    parser.screen_mut().set_scrollback(1);
    let mut selection = Selection::new(parser.screen(), Position { row: 0, col: 0 });
    selection.end = Position { row: 1, col: 3 };
    assert_eq!(selection.text(), "old\nnew");
}

#[test]
fn requested_native_paste_targets_original_pane_and_discards_closed_pane_reply() {
    let ctx = egui::Context::default();
    let mut terminals = Terminals::default();
    let first = terminals.insert_session("app");
    let second = terminals.insert_session("app");
    for session in terminals.sessions.values_mut() {
        session.running = true;
    }
    terminals
        .sessions
        .get_mut(&first)
        .unwrap()
        .request_paste(&ctx, first);
    ctx.memory_mut(|m| m.request_focus(screen_id(second)));
    let mut raw = egui::RawInput {
        events: vec![
            egui::Event::Paste("original".into()),
            egui::Event::Paste("keyboard".into()),
        ],
        ..Default::default()
    };
    terminals.clipboard_input(&ctx, &mut raw);
    assert_eq!(raw.events, vec![egui::Event::Paste("keyboard".into())]);
    raw.events.clear();
    assert_eq!(
        terminals.sessions[&first]
            .input
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        b"original"
    );
    assert!(terminals.sessions[&second].input.is_empty());
    terminals
        .sessions
        .get_mut(&first)
        .unwrap()
        .request_paste(&ctx, first);
    terminals.close_session(&ctx, first);
    raw.events.push(egui::Event::Paste("discard".into()));
    terminals.clipboard_input(&ctx, &mut raw);
    assert!(raw.events.is_empty());
    assert!(terminals.sessions[&second].input.is_empty());
}

#[test]
fn fast_modifier_release_does_not_lose_interrupt_or_turn_shift_copy_into_interrupt() {
    let ctx = egui::Context::default();
    let mut terminals = Terminals::default();
    let id = terminals.insert_session("app");
    terminals.sessions.get_mut(&id).unwrap().running = true;
    let mut frame = |events| {
        let mut raw = egui::RawInput {
            events,
            ..Default::default()
        };
        terminals.clipboard_input(&ctx, &mut raw);
        let mut output = ctx.run_ui(raw, |ui| {
            terminals.sessions.get_mut(&id).unwrap().show(ui, id)
        });
        output.textures_delta.clear();
    };
    frame(vec![]);
    ctx.memory_mut(|m| m.request_focus(screen_id(id)));
    frame(vec![
        egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
        egui::Event::Copy,
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        egui::Event::ModifiersChanged(egui::Modifiers::CTRL | egui::Modifiers::SHIFT),
        egui::Event::Copy,
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    assert_eq!(
        terminals.sessions[&id]
            .input
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        b"\x03"
    );
}
