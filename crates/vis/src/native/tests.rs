// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct IdleDriver;
impl crate::automation::Driver for IdleDriver {
    fn tick(&mut self, _: &mut dyn crate::automation::Controls, _: &mut egui::Ui) {}
    fn controls(&mut self, _: &mut egui::Ui) {}
    fn cancel(&mut self) {}
    fn finished(&self) -> bool {
        false
    }
}

#[test]
fn live_windows_allow_resize_and_maximize_without_losing_recording_constraints() {
    let normal = window_viewport("normal".into(), None);
    assert_eq!(normal.resizable, Some(true));
    assert_eq!(normal.max_inner_size, None);
    for (fullscreen, resizable, fixed) in [
        (false, true, false),
        (false, false, true),
        (true, false, false),
        (true, true, false),
    ] {
        let options = crate::automation::Options {
            viewport: [1500, 960],
            fullscreen,
            resizable,
            bottom_height: 0.42,
            scale: 1.,
            theme: egui::Theme::Dark,
            driver: Box::new(IdleDriver),
        };
        let viewport = window_viewport("scenario".into(), Some(&options));
        assert_eq!(viewport.inner_size, Some(egui::vec2(1500., 960.)));
        assert_eq!(viewport.fullscreen, Some(fullscreen));
        assert_eq!(viewport.resizable, Some(!fixed));
        assert_eq!(
            viewport.max_inner_size,
            fixed.then_some(egui::vec2(1500., 960.))
        );
        assert_eq!(
            viewport.min_inner_size,
            Some(if fixed {
                egui::vec2(1500., 960.)
            } else {
                egui::vec2(1050., 700.)
            })
        );
    }
}

struct Harness {
    ctx: egui::Context,
    app: App,
    busy: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    labels: BTreeMap<String, egui::Pos2>,
}
impl Harness {
    fn new(owned: bool, dirty: bool) -> Self {
        let ctx = egui::Context::default();
        let mut app = App::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            crate::test_support::document(),
        );
        if dirty {
            app.doc.create(ResourceKind::Network).unwrap();
        }
        let busy = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));
        if owned {
            let (admission_busy, admission_paused) = (busy.clone(), paused.clone());
            app.lifecycle.prepare_close = Box::new(move || {
                admission_paused.store(true, Ordering::SeqCst);
                admission_busy.load(Ordering::SeqCst)
            });
            let paused = paused.clone();
            app.lifecycle.cancel_close = Box::new(move || paused.store(false, Ordering::SeqCst));
        }
        Self {
            ctx,
            app,
            busy,
            paused,
            labels: BTreeMap::new(),
        }
    }
    fn frame(&mut self, close: bool, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100., 800.),
            )),
            events,
            ..Default::default()
        };
        if close {
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
        }
        let mut output = self.ctx.run_ui(input, |ui| {
            self.app.native_close(ui.ctx());
            self.app.close_dialog(ui.ctx());
        });
        fn labels(shape: &egui::Shape, found: &mut BTreeMap<String, egui::Pos2>) {
            match shape {
                egui::Shape::Text(t) => {
                    found.insert(
                        t.galley.text().into(),
                        t.galley.rect.translate(t.pos.to_vec2()).center(),
                    );
                }
                egui::Shape::Vec(shapes) => {
                    for s in shapes {
                        labels(s, found);
                    }
                }
                _ => {}
            }
        }
        self.labels.clear();
        for shape in &output.shapes {
            labels(&shape.shape, &mut self.labels);
        }
        output.textures_delta.clear();
        output
    }
    fn click(&mut self, label: &str) {
        for _ in 0..3 {
            self.frame(false, vec![]);
        }
        let pos = self.labels[label];
        self.frame(false, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(
                false,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
}

#[test]
fn close_waits_for_owned_operation_and_then_exits() {
    let mut h = Harness::new(true, false);
    let output = h.frame(true, vec![]);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert!(h.paused.load(Ordering::SeqCst));
    h.click("Wait and close");
    assert!(h.app.waiting_for_operation);
    assert!(!h.app.allow_close);
    h.busy.store(false, Ordering::SeqCst);
    let output = h.frame(false, vec![]);
    assert!(h.app.allow_close);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
}

#[test]
fn keeping_edits_reopens_admission_and_explicit_interruption_allows_close() {
    let mut h = Harness::new(true, true);
    h.frame(true, vec![]);
    h.click("Keep editing");
    assert!(!h.app.confirm_close);
    assert!(!h.paused.load(Ordering::SeqCst));
    assert!(h.app.doc.dirty());
    h.frame(true, vec![]);
    h.click("Discard edits, interrupt and close");
    assert!(h.app.allow_close);
}

#[test]
fn signal_bypasses_dirty_and_active_operation_prompts() {
    let mut h = Harness::new(true, true);
    h.frame(true, vec![]);
    h.app
        .lifecycle
        .exit_requested
        .store(true, Ordering::Release);
    h.frame(false, vec![]);
    assert!(h.app.allow_close);
}

#[test]
fn external_backend_close_has_no_operation_prompt_but_preserves_dirty_prompt() {
    let mut h = Harness::new(false, false);
    h.frame(true, vec![]);
    assert!(h.app.allow_close);
    assert!(!h.paused.load(Ordering::SeqCst));
    let mut h = Harness::new(false, true);
    h.frame(true, vec![]);
    assert!(!h.app.allow_close);
    assert!(h.app.confirm_close);
    h.click("Discard and close");
    assert!(h.app.allow_close);
}
