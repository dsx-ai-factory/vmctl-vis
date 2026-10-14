//! Stable resource rows: selection and canvas visibility are separate controls.
use crate::{graph::Graph, theme::Palette};
use eframe::egui::{self, RichText};
use vmctl_viz_core::{ResourceId, ResourceKind};

pub(crate) fn show(
    ui: &mut egui::Ui,
    resources: &[ResourceId],
    selected: Option<&ResourceId>,
    reveal: &mut Option<ResourceId>,
    graph: &mut Graph,
) -> Option<ResourceId> {
    let mut selection = None;
    let colors = Palette::of(ui);
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    egui::ScrollArea::vertical()
        .id_salt("resource_list")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            for kind in ResourceKind::ALL {
                let items: Vec<_> = resources.iter().filter(|r| r.kind == kind).collect();
                if items.is_empty() {
                    continue;
                }
                let reveal_section = reveal.as_ref().is_some_and(|id| id.kind == kind);
                let section = egui::CollapsingHeader::new(
                    RichText::new(format!("{} ({})", kind.label(), items.len()))
                        .small()
                        .color(colors.muted),
                )
                .id_salt(kind)
                .default_open(true)
                .open(reveal_section.then_some(true))
                .show(ui, |ui| {
                    for id in items {
                        ui.push_id(id, |ui| {
                            ui.horizontal(|ui| {
                                let mut visible = graph.is_visible(id);
                                if ui
                                    .add(egui::Checkbox::without_text(&mut visible))
                                    .on_hover_text(format!("Show {} in topology", id.name))
                                    .changed()
                                {
                                    graph.set_visible(id, visible);
                                }
                                let text = RichText::new(&id.name).color(if visible {
                                    colors.text
                                } else {
                                    colors.muted
                                });
                                // A selectable button's hover frame otherwise changes its
                                // allocated size in egui. Reserve a whole single-line row
                                // and keep its stroke out of the layout calculation.
                                let response = ui
                                    .add_sized(
                                        [ui.available_width(), 30.0],
                                        egui::Button::selectable(selected == Some(id), ())
                                            .left_text(text)
                                            .stroke(egui::Stroke::NONE)
                                            .truncate(),
                                    )
                                    .on_hover_text(&id.name);
                                if response.clicked() {
                                    selection = Some(id.clone());
                                }
                                if reveal.as_ref() == Some(id) {
                                    response.scroll_to_me_animation(
                                        None,
                                        egui::style::ScrollAnimation::none(),
                                    );
                                }
                            });
                        });
                    }
                });
                if reveal_section && section.fully_open() {
                    *reveal = None;
                }
                ui.add_space(8.0);
            }
        });
    selection
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, Rect, Shape, pos2, vec2};
    use std::collections::BTreeMap;

    struct Harness {
        ctx: egui::Context,
        graph: Graph,
        resources: Vec<ResourceId>,
        selected: Option<ResourceId>,
        reveal: Option<ResourceId>,
        labels: BTreeMap<String, Rect>,
        panel: Rect,
        time: f64,
    }

    impl Harness {
        fn new(count: usize, dark: bool) -> Self {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            Self {
                ctx,
                graph: Graph::default(),
                resources: (0..count)
                    .map(|i| {
                        ResourceId::new(
                            ResourceKind::Vm,
                            format!("machine-{i:02}-with-a-long-name"),
                        )
                    })
                    .chain([ResourceId::new(ResourceKind::Network, "admin")])
                    .collect(),
                selected: None,
                reveal: None,
                labels: BTreeMap::new(),
                panel: Rect::NOTHING,
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, |ui| {
                self.panel = egui::Panel::left("resources")
                    .default_size(210.0)
                    .min_size(160.0)
                    .show(ui, |ui| {
                        if let Some(id) = show(
                            ui,
                            &self.resources,
                            self.selected.as_ref(),
                            &mut self.reveal,
                            &mut self.graph,
                        ) {
                            self.selected = Some(id);
                        }
                    })
                    .response
                    .rect;
            });
            self.labels.clear();
            fn text_rects(shape: &Shape, clip: Rect, labels: &mut BTreeMap<String, Rect>) {
                match shape {
                    Shape::Text(text) => {
                        let rect = text.galley.rect.translate(text.pos.to_vec2());
                        if clip.contains_rect(rect) {
                            labels.insert(text.galley.text().into(), rect);
                        }
                    }
                    Shape::Vec(shapes) => {
                        for shape in shapes {
                            text_rects(shape, clip, labels);
                        }
                    }
                    _ => {}
                }
            }
            for shape in &output.shapes {
                text_rects(&shape.shape, shape.clip_rect, &mut self.labels);
            }
            output.textures_delta.clear();
        }

        fn settle(&mut self) {
            for _ in 0..5 {
                self.frame(vec![]);
            }
        }

        fn click(&mut self, point: Pos2) {
            self.frame(vec![Event::PointerMoved(point)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            self.settle();
        }
    }

    #[test]
    fn hovering_and_selecting_rows_keeps_sidebar_geometry_stable() {
        for count in [3, 30] {
            for dark in [false, true] {
                let mut h = Harness::new(count, dark);
                h.settle();
                let labels = h.labels.clone();
                let panel = h.panel;
                let first = h.resources[0].name.clone();
                let point = labels[&first].center();
                h.frame(vec![Event::PointerMoved(point)]);
                h.settle();
                assert_eq!(h.panel, panel);
                for (name, rect) in &labels {
                    assert_eq!(h.labels.get(name), Some(rect), "hover moved {name}");
                }
                h.click(point);
                assert_eq!(h.selected.as_ref(), Some(&h.resources[0]));
                assert!(h.graph.is_visible(&h.resources[0]));
                h.frame(vec![Event::PointerMoved(pos2(500.0, 450.0))]);
                h.settle();
                for (name, rect) in &labels {
                    assert_eq!(h.labels.get(name), Some(rect), "selection moved {name}");
                }
            }
        }
    }

    #[test]
    fn sections_collapse_independently_and_keep_state_when_counts_change() {
        let mut h = Harness::new(3, true);
        h.settle();
        let header = h.labels["VM (3)"].center();
        let network_y = h.labels["Network (1)"].top();
        h.click(header);
        assert!(!h.labels.contains_key(&h.resources[0].name));
        assert!(h.labels.contains_key("admin"));
        assert!(h.labels["Network (1)"].top() < network_y);
        h.resources
            .push(ResourceId::new(ResourceKind::Vm, "new-vm"));
        h.settle();
        assert!(!h.labels.contains_key("new-vm"));
        h.click(h.labels["VM (4)"].center());
        assert!(h.labels.contains_key("new-vm"));
        assert!(h.labels.contains_key(&h.resources[0].name));
    }

    #[test]
    fn visibility_checkbox_keeps_the_row_available_without_selecting_it() {
        let mut h = Harness::new(3, true);
        h.settle();
        let first = h.resources[0].clone();
        let labels = h.labels.clone();
        // The checkbox is immediately before the fixed label column.
        let checkbox = pos2(
            labels[&first.name].left() - 28.0,
            labels[&first.name].center().y,
        );
        h.click(checkbox);
        assert!(!h.graph.is_visible(&first));
        assert!(h.selected.is_none());
        assert_eq!(h.labels[&first.name], labels[&first.name]);
        h.click(checkbox);
        assert!(h.graph.is_visible(&first));
        assert!(h.selected.is_none());
    }

    #[test]
    fn graph_selection_expands_its_section_and_scrolls_to_the_selected_row() {
        let mut h = Harness::new(30, true);
        h.settle();
        h.click(h.labels["VM (30)"].center());
        let selected = h.resources[29].clone();
        assert!(!h.labels.contains_key(&selected.name));
        h.selected = Some(selected.clone());
        h.reveal = Some(selected.clone());
        h.settle();
        assert!(h.labels.contains_key(&selected.name));
        assert!(h.panel.contains_rect(h.labels[&selected.name]));
        assert!(h.reveal.is_none());

        // A subsequent graph selection scrolls back to an earlier resource.
        let first = h.resources[0].clone();
        h.selected = Some(first.clone());
        h.reveal = Some(first.clone());
        h.settle();
        assert!(h.labels.contains_key(&first.name));
        assert_eq!(h.selected.as_ref(), Some(&first));
        // Users can still collapse a selected resource's section afterwards.
        h.frame(vec![
            Event::PointerMoved(pos2(100.0, 200.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, 2000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.settle();
        h.click(h.labels["VM (30)"].center());
        assert!(!h.labels.contains_key(&first.name));
        h.reveal = Some(first.clone());
        h.settle();
        assert!(h.labels.contains_key(&first.name));
    }
}
