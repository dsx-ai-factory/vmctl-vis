// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

pub(crate) fn document() -> vmctl_vis_core::Document {
    vmctl_vis_core::Document::new(
        vmctl_vis_core::schema::from_yaml(include_str!("../../../tests/fixtures/editor.yaml"))
            .unwrap(),
        std::path::PathBuf::from("/fixture"),
    )
}

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Vec2};

pub(crate) struct Label {
    pub text: String,
    pub rect: Rect,
    pub color: Color32,
}

pub(crate) fn labels(output: &egui::FullOutput) -> Vec<Label> {
    fn collect(shape: &Shape, found: &mut Vec<Label>) {
        match shape {
            Shape::Text(text) => found.push(Label {
                text: text.galley.text().into(),
                rect: text.galley.rect.translate(text.pos.to_vec2()),
                color: text.override_text_color.unwrap_or_else(|| {
                    text.galley
                        .job
                        .sections
                        .first()
                        .map_or(text.fallback_color, |s| s.format.color)
                }),
            }),
            Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, &mut found);
    }
    found
}

pub(crate) fn frame(
    ctx: &egui::Context,
    size: Vec2,
    events: Vec<egui::Event>,
    mut draw: impl FnMut(&mut egui::Ui),
) -> Vec<Label> {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(ctx.input(|i| i.time) + 0.1),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| draw(ui));
        },
    );
    let found = labels(&output);
    output.textures_delta.clear();
    found
}

pub(crate) fn live_state(doc: &vmctl_vis_core::Document) -> crate::live::State {
    use vmctl_vis_api::{ManifestStatus, Resource, ResourceKind, Stack};
    let stack = Stack {
        id: "lab".into(),
        name: doc.name(),
        path: Some("/fixture/vm.yaml".into()),
        discovered: true,
        manifest_status: ManifestStatus::Current,
        manifest_error: None,
        revision: None,
        state: "running".into(),
        job: None,
        resources: doc
            .config
            .vms
            .keys()
            .map(|name| Resource {
                kind: ResourceKind::Vm,
                name: name.clone(),
                state: "running".into(),
                detail: String::new(),
                declared: true,
                observed: Some(Default::default()),
            })
            .collect(),
    };
    crate::live::State {
        resources: crate::live::map_resources(doc, &stack, true),
        stack: Some(stack),
        fresh: true,
        enabled: true,
        host_file_changed: false,
    }
}
