// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use crate::test_support;

#[test]
fn connection_health_and_runtime_state_have_independent_labels_and_colors() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let ctx = egui::Context::default();
        let mut app = App::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            test_support::document(),
        );
        ctx.set_theme(theme);
        let colors = Palette::for_theme(theme);
        let mut state = test_support::live_state(&app.doc);
        let mut topology = Arc::new(manifest::topology(&app.doc));
        for (runtime, fresh, expected, color) in [
            ("running", true, "Running", colors.green),
            ("partial", true, "Partial", colors.warning),
            ("unknown", true, "Unknown", colors.warning),
            ("stopped", true, "Stopped", colors.muted),
            ("failed", true, "Failed", colors.red),
            ("running", false, "Stale", colors.warning),
        ] {
            state.stack.as_mut().unwrap().state = runtime.into();
            state.fresh = fresh;
            let labels = test_support::frame(&ctx, egui::vec2(1050., 700.), vec![], |ui| {
                app.toolbar(ui, &mut topology, &state)
            });
            let connection = if fresh { "Connected" } else { "Disconnected" };
            assert!(
                labels.iter().any(|l| l.text == connection),
                "Missing {connection}"
            );
            let status = labels
                .iter()
                .find(|l| l.text == expected)
                .unwrap_or_else(|| panic!("Missing {expected}"));
            assert_eq!(status.color, color, "{expected}");
            assert!(status.rect.right() <= 1050.);
        }
        state.stack = None;
        state.fresh = true;
        let labels = test_support::frame(&ctx, egui::vec2(1050., 700.), vec![], |ui| {
            app.toolbar(ui, &mut topology, &state)
        });
        assert!(labels.iter().any(|l| l.text == "Connected"));
        assert!(
            labels
                .iter()
                .any(|l| l.text == "No stack" && l.color == colors.muted)
        );
    }
}
