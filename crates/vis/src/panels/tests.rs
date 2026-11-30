// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support;

#[test]
fn inspecting_a_vm_never_opens_a_terminal_and_explicit_action_requires_live_vm() {
    for panel in [Panel::Resources, Panel::Topology] {
        let ctx = egui::Context::default();
        let mut app = App::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            test_support::document(),
        );
        app.launcher
            .connect("http://127.0.0.1:1".into(), String::new());
        let mut state = test_support::live_state(&app.doc);
        let mut topology = Arc::new(manifest::topology(&app.doc));
        let mut draw = |panel: &Panel, events| {
            test_support::frame(&ctx, egui::vec2(1400., 900.), events, |ui| {
                app.panel_content(ui, panel, &mut topology, &state)
            })
        };
        let mut labels = Vec::new();
        for _ in 0..3 {
            labels = draw(&panel, vec![]);
        }
        let pos = labels
            .iter()
            .find(|l| l.text == "controller")
            .unwrap()
            .rect
            .center();
        for pressed in [true, false] {
            draw(
                &panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(app.selected.as_ref().unwrap().name, "controller");
        assert!(
            app.live.requested_panel.is_none(),
            "{panel:?} selection opened Terminal"
        );

        for fresh in [false, true] {
            state.fresh = fresh;
            let mut draw = |events| {
                test_support::frame(&ctx, egui::vec2(340., 1000.), events, |ui| {
                    app.panel_content(ui, &Panel::Properties, &mut topology, &state)
                })
            };
            let mut labels = Vec::new();
            for _ in 0..3 {
                labels = draw(vec![]);
            }
            let pos = labels
                .iter()
                .find(|l| l.text == "Open terminal")
                .unwrap()
                .rect
                .center();
            for pressed in [true, false] {
                draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(app.live.requested_panel.is_some(), fresh);
        }
        assert_eq!(app.live.requested_panel, Some(Panel::Terminals));
    }
}
