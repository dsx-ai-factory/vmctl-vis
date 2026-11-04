// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Stable resource rows: selection and canvas visibility are separate controls.
use crate::{
    graph::Graph,
    theme::{Palette, tint},
};
use eframe::egui::{self, RichText, vec2};
use vmctl_viz_core::{ResourceId, ResourceKind, Topology};

const ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, Debug, Hash)]
enum Control {
    Node,
    Links,
}

impl Control {
    fn visible(self, graph: &Graph, id: &ResourceId, t: &Topology) -> bool {
        match self {
            Self::Node => graph.resource_visible(id, t),
            Self::Links => graph.links_visible(id),
        }
    }

    fn set_visible(self, graph: &mut Graph, ids: &[ResourceId], visible: bool, t: &Topology) {
        match self {
            Self::Node => graph.set_resources_visible(ids, visible, t),
            Self::Links => graph.set_resources_links_visible(ids, visible),
        }
    }
}

// Called in a right-to-left row so both icon columns stay aligned, regardless
// of label length, indentation, selection, or the section's collapsed state.
fn visibility_controls(
    ui: &mut egui::Ui,
    id: egui::Id,
    items: &[&ResourceId],
    target: &str,
    graph: &mut Graph,
    t: &Topology,
) {
    profiling::scope!("resource.visibility_controls");
    ui.spacing_mut().item_spacing.x = 4.0;
    for control in [Control::Links, Control::Node] {
        let count = items
            .iter()
            .filter(|id| control.visible(graph, id, t))
            .count();
        let all = count == items.len();
        let mixed = count > 0 && !all;
        let action = if all { "Hide" } else { "Show" };
        let label = match control {
            Control::Node => format!("{action} {target} in topology"),
            Control::Links => format!("{action} connections to and from {target}"),
        };
        let (_, rect) = ui.allocate_space(vec2(24.0, ROW_HEIGHT));
        let response = ui
            .interact(rect, id.with(control), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&label);
        response.widget_info(|| {
            if mixed {
                egui::WidgetInfo::labeled(egui::WidgetType::Checkbox, ui.is_enabled(), &label)
            } else {
                egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), all, &label)
            }
        });
        if response.clicked() {
            let ids: Vec<_> = items.iter().map(|id| (*id).clone()).collect();
            control.set_visible(graph, &ids, !all, t);
        }
        if ui.is_rect_visible(rect) {
            let colors = Palette::of(ui);
            let painter = ui.painter();
            if response.hovered() || response.has_focus() {
                painter.rect_filled(rect.shrink(1.0), 4.0, colors.raised);
            }
            let color = if count > 0 {
                colors.accent
            } else {
                colors.muted
            };
            let stroke = egui::Stroke::new(1.5, color);
            let center = rect.center();
            match control {
                Control::Node => {
                    painter.circle_stroke(center, 4.5, stroke);
                    if all {
                        painter.circle_filled(center, 2.5, color);
                    }
                }
                Control::Links => {
                    let a = center + vec2(-5.0, 4.0);
                    let b = center + vec2(5.0, -4.0);
                    let direction = (b - a).normalized() * 2.5;
                    painter.line_segment([a + direction, b - direction], stroke);
                    painter.circle_stroke(a, 2.5, stroke);
                    painter.circle_stroke(b, 2.5, stroke);
                }
            }
            if mixed {
                painter.line_segment([center + vec2(-3.0, 9.0), center + vec2(3.0, 9.0)], stroke);
            } else if !all {
                painter.line_segment([center + vec2(-7.0, -7.0), center + vec2(7.0, 7.0)], stroke);
            }
        }
    }
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    resources: &[ResourceId],
    selected: Option<&ResourceId>,
    reveal: &mut Option<ResourceId>,
    graph: &mut Graph,
    t: &Topology,
) -> Option<ResourceId> {
    profiling::scope!("editor.resources");
    let mut selection = None;
    let focus_key = ui.id().with("resource_row_focus");
    let focused = ui.memory(|memory| memory.focused());
    let focused_row = ui
        .data(|data| {
            data.get_temp::<(ResourceId, egui::Id)>(focus_key)
                .filter(|(_, widget)| Some(*widget) == focused)
                .map(|(resource, _)| resource)
        })
        .or_else(|| {
            focused.and_then(|widget| {
                resources
                    .iter()
                    .find(|id| {
                        [Control::Node, Control::Links].iter().any(|control| {
                            widget == egui::Id::new(("resource_visibility", id)).with(control)
                        })
                    })
                    .cloned()
            })
        });
    // Keep adjacent rows in display order registered for Tab/Shift+Tab even
    // when scrolling has moved the focused row far outside the viewport.
    let focus_neighbors = focused_row.as_ref().map_or_else(Vec::new, |focused| {
        let ordered: Vec<_> = ResourceKind::ALL
            .into_iter()
            .flat_map(|kind| resources.iter().filter(move |id| id.kind == kind))
            .collect();
        ordered
            .iter()
            .position(|id| *id == focused)
            .map(|index| ordered[index.saturating_sub(1)..(index + 2).min(ordered.len())].to_vec())
            .unwrap_or_default()
    });
    let colors = Palette::of(ui);
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    egui::ScrollArea::vertical()
        .id_salt("resource_list")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            // Keep the compact list independent of the roomier editor forms.
            ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
            ui.spacing_mut().button_padding = vec2(6.0, 2.0);
            ui.spacing_mut().interact_size.y = ROW_HEIGHT;
            let mut first_section = true;
            for kind in ResourceKind::ALL {
                let items: Vec<_> = resources.iter().filter(|r| r.kind == kind).collect();
                if items.is_empty() {
                    continue;
                }
                if !first_section {
                    ui.add_space(6.0);
                }
                first_section = false;
                let reveal_section = reveal.as_ref().is_some_and(|id| id.kind == kind);
                let mut section = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    ui.make_persistent_id(kind),
                    true,
                );
                if reveal_section {
                    section.set_open(true);
                }
                let heading = format!("{} ({})", kind.label().to_uppercase(), items.len());
                egui::Frame::NONE
                    .fill(colors.raised)
                    .inner_margin(egui::Margin::symmetric(0, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            section.show_toggle_button(
                                ui,
                                egui::collapsing_header::paint_default_icon,
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    visibility_controls(
                                        ui,
                                        egui::Id::new(("section_visibility", kind)),
                                        &items,
                                        &format!("all {}", kind.collection()),
                                        graph,
                                        t,
                                    );
                                    if ui
                                        .add_sized(
                                            [ui.available_width(), ROW_HEIGHT],
                                            egui::Button::selectable(false, ())
                                                .left_text(
                                                    RichText::new(&heading)
                                                        .size(12.0)
                                                        .extra_letter_spacing(0.4)
                                                        .color(colors.text),
                                                )
                                                .stroke(egui::Stroke::NONE)
                                                .truncate(),
                                        )
                                        .on_hover_text(&heading)
                                        .clicked()
                                    {
                                        section.toggle(ui);
                                    }
                                },
                            );
                        })
                    });
                section.show_body_unindented(ui, |ui| {
                    let last_index = items.len() - 1;
                    for (index, id) in items.into_iter().enumerate() {
                        // Rows have a fixed height. Reserve offscreen space
                        // without constructing thousands of invisible widgets.
                        // A requested row still runs its scroll-to-reveal logic.
                        let rect = egui::Rect::from_min_size(
                            ui.next_widget_position(),
                            vec2(ui.available_width(), ROW_HEIGHT),
                        );
                        let overscan = ui.clip_rect().expand2(vec2(0.0, ROW_HEIGHT * 2.0));
                        if !overscan.intersects(rect)
                            && reveal.as_ref() != Some(id)
                            && !focus_neighbors.contains(&id)
                            // Section headers remain focusable offscreen. Keep
                            // their entry/exit rows available during traversal.
                            && !(focused.is_some() && (index == 0 || index == last_index))
                        {
                            ui.allocate_space(rect.size());
                            continue;
                        }
                        ui.push_id(id, |ui| {
                            let is_selected = selected == Some(id);
                            let fill = if is_selected {
                                ui.visuals().selection.bg_fill
                            } else if index % 2 == 1 {
                                tint(colors.panel, colors.raised, 0.55)
                            } else {
                                colors.panel
                            };
                            // Paint across the full row, including the indentation and
                            // visibility controls, so each stripe reads as one resource.
                            let mut row = egui::Frame::NONE
                                .fill(fill)
                                .inner_margin(egui::Margin {
                                    left: ui.spacing().indent as i8,
                                    ..Default::default()
                                })
                                .begin(ui);
                            let mut hovered = false;
                            row.content_ui.horizontal(|ui| {
                                if let Some(live) = graph.live.get(id) {
                                    crate::live::status_dot(
                                        ui,
                                        &live.label(),
                                        &live.resource.detail,
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        visibility_controls(
                                            ui,
                                            egui::Id::new(("resource_visibility", id)),
                                            &[id],
                                            &id.name,
                                            graph,
                                            t,
                                        );
                                        if let Some(live) = graph.live.get(id) {
                                            let difference = live.difference();
                                            if matches!(
                                                difference,
                                                crate::drift::Difference::Missing
                                                    | crate::drift::Difference::Changed
                                                    | crate::drift::Difference::Extra
                                            ) {
                                                ui.label(
                                                    RichText::new(difference.label())
                                                        .small()
                                                        .color(difference.color(colors)),
                                                );
                                            }
                                        }
                                        let text = RichText::new(&id.name).color(
                                            if graph.resource_visible(id, t) {
                                                colors.text
                                            } else {
                                                colors.muted
                                            },
                                        );
                                        // A selectable button's hover frame otherwise changes its
                                        // allocated size in egui. Reserve a whole single-line row
                                        // and keep its stroke out of the layout calculation.
                                        let response = ui
                                            .add_sized(
                                                [ui.available_width(), ROW_HEIGHT],
                                                egui::Button::selectable(is_selected, ())
                                                    .left_text(text)
                                                    .stroke(egui::Stroke::NONE)
                                                    .truncate(),
                                            )
                                            .on_hover_text(&id.name);
                                        hovered = response.hovered() || response.has_focus();
                                        if response.has_focus() {
                                            ui.data_mut(|data| {
                                                data.insert_temp(
                                                    focus_key,
                                                    (id.clone(), response.id),
                                                );
                                            });
                                        }
                                        if response.clicked() {
                                            selection = Some(id.clone());
                                        }
                                        if reveal.as_ref() == Some(id) {
                                            response.scroll_to_me_animation(
                                                None,
                                                egui::style::ScrollAnimation::none(),
                                            );
                                        }
                                    },
                                );
                            });
                            if hovered && !is_selected {
                                row.frame.fill = tint(colors.raised, colors.accent, 0.12);
                            }
                            let response = row.end(ui);
                            if is_selected {
                                let mut marker = response.rect;
                                marker.set_width(3.0);
                                ui.painter().rect_filled(marker, 0.0, colors.accent);
                            }
                        });
                    }
                });
                if reveal_section && section.openness(ui.ctx()) == 1.0 {
                    *reveal = None;
                }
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
        width: f32,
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
                width: 210.0,
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let topology = Topology {
                name: "resources".into(),
                version: "0.6".into(),
                source: String::new(),
                nodes: self
                    .resources
                    .iter()
                    .map(|id| vmctl_viz_core::Node {
                        id: format!("{}:{}", id.kind.collection(), id.name),
                        name: id.name.clone(),
                        kind: if id.kind == ResourceKind::Vm {
                            vmctl_viz_core::NodeKind::Machine
                        } else {
                            vmctl_viz_core::NodeKind::Network
                        },
                        resources: vec![id.clone()],
                        fields: Vec::new(),
                    })
                    .collect(),
                edges: Vec::new(),
                diagnostics: Vec::new(),
            };
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, |ui| {
                self.panel = egui::Panel::left("resources")
                    .default_size(self.width)
                    .min_size(160.0)
                    .show(ui, |ui| {
                        if let Some(id) = show(
                            ui,
                            &self.resources,
                            self.selected.as_ref(),
                            &mut self.reveal,
                            &mut self.graph,
                            &topology,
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

        fn resource_control(&self, resource: &ResourceId, control: Control) -> Pos2 {
            self.ctx
                .read_response(egui::Id::new(("resource_visibility", resource)).with(control))
                .unwrap()
                .rect
                .center()
        }

        fn section_control(&self, kind: ResourceKind, control: Control) -> Pos2 {
            self.ctx
                .read_response(egui::Id::new(("section_visibility", kind)).with(control))
                .unwrap()
                .rect
                .center()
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
        let network_y = h.labels["NETWORK (1)"].top();
        h.click(header);
        assert!(!h.labels.contains_key(&h.resources[0].name));
        assert!(h.labels.contains_key("admin"));
        assert!(h.labels["NETWORK (1)"].top() < network_y);
        h.resources
            .push(ResourceId::new(ResourceKind::Vm, "new-vm"));
        h.settle();
        assert!(!h.labels.contains_key("new-vm"));
        h.click(h.labels["VM (4)"].center());
        assert!(h.labels.contains_key("new-vm"));
        assert!(h.labels.contains_key(&h.resources[0].name));
    }

    #[test]
    fn node_icon_keeps_the_row_available_without_selecting_it() {
        let mut h = Harness::new(3, true);
        h.settle();
        let first = h.resources[0].clone();
        let labels = h.labels.clone();
        let icon = h.resource_control(&first, Control::Node);
        h.click(icon);
        assert!(!h.graph.is_visible(&first));
        assert!(h.selected.is_none());
        assert_eq!(h.labels[&first.name], labels[&first.name]);
        h.click(icon);
        assert!(h.graph.is_visible(&first));
        assert!(h.selected.is_none());
    }

    #[test]
    fn section_node_icons_toggle_only_their_resources_even_when_collapsed() {
        for kind in ResourceKind::ALL {
            for dark in [false, true] {
                let mut h = Harness::new(0, dark);
                let other = ResourceId::new(
                    if kind == ResourceKind::Vm {
                        ResourceKind::Network
                    } else {
                        ResourceKind::Vm
                    },
                    "unrelated",
                );
                h.resources = vec![
                    ResourceId::new(kind, "first"),
                    ResourceId::new(kind, "second"),
                    other.clone(),
                ];
                h.selected = Some(other.clone());
                h.settle();
                let labels = h.labels.clone();
                let heading = format!("{} (2)", kind.label().to_uppercase());
                let header = labels[&heading];
                let icon = h.section_control(kind, Control::Node);

                h.click(icon);
                assert!(!h.graph.is_visible(&h.resources[0]));
                assert!(!h.graph.is_visible(&h.resources[1]));
                assert!(h.graph.is_visible(&other));
                assert_eq!(h.selected.as_ref(), Some(&other));
                assert_eq!(h.labels, labels, "toggling visibility moved resource rows");

                h.click(header.center());
                assert!(!h.labels.contains_key("first"));
                h.click(icon);
                assert!(h.graph.is_visible(&h.resources[0]));
                assert!(h.graph.is_visible(&h.resources[1]));
                assert!(h.graph.is_visible(&other));
                assert_eq!(h.selected.as_ref(), Some(&other));
                assert!(!h.labels.contains_key("first"));
                h.click(header.center());
                assert!(h.labels.contains_key("first"));
                assert!(h.labels.contains_key("second"));
            }
        }
    }

    #[test]
    fn section_node_icon_shows_all_after_individual_visibility_changes() {
        let mut h = Harness::new(3, true);
        h.settle();
        let section_icon = h.section_control(ResourceKind::Vm, Control::Node);
        let row_icon = h.resource_control(&h.resources[0], Control::Node);

        // A mixed section becomes fully visible with one click.
        h.click(row_icon);
        assert!(!h.graph.is_visible(&h.resources[0]));
        assert!(h.graph.is_visible(&h.resources[1]));
        h.click(section_icon);
        assert!(h.resources.iter().all(|id| h.graph.is_visible(id)));

        // Individual controls still work after the section has hidden everything.
        h.click(section_icon);
        h.click(row_icon);
        assert!(h.graph.is_visible(&h.resources[0]));
        assert!(!h.graph.is_visible(&h.resources[1]));
        h.click(section_icon);
        assert!(h.resources.iter().all(|id| h.graph.is_visible(id)));
        assert!(h.selected.is_none());
    }

    #[test]
    fn node_and_connection_icons_align_on_the_right_in_both_themes() {
        for width in [160.0, 210.0, 350.0] {
            for dark in [false, true] {
                let mut h = Harness::new(3, dark);
                h.width = width;
                h.settle();
                let labels = h.labels.clone();
                for control in [Control::Node, Control::Links] {
                    let header = h.section_control(ResourceKind::Vm, control);
                    for resource in h.resources.clone() {
                        let point = h.resource_control(&resource, control);
                        assert_eq!(point.x, header.x);
                        assert!(h.panel.contains(point));
                        assert!(point.x > h.labels[&resource.name].right());
                        h.frame(vec![Event::PointerMoved(point)]);
                        h.settle();
                        assert_eq!(h.labels, labels, "hovering icons moved labels");
                    }
                }
            }
        }
    }

    #[test]
    fn connection_icons_work_independently_for_rows_and_collapsed_sections() {
        for kind in ResourceKind::ALL {
            let mut h = Harness::new(0, true);
            h.resources = vec![
                ResourceId::new(kind, "first"),
                ResourceId::new(kind, "second"),
                ResourceId::new(
                    if kind == ResourceKind::Vm {
                        ResourceKind::Network
                    } else {
                        ResourceKind::Vm
                    },
                    "unrelated",
                ),
            ];
            h.settle();
            let first = h.resources[0].clone();
            let second = h.resources[1].clone();
            let other = h.resources[2].clone();
            let row_links = h.resource_control(&first, Control::Links);
            let section_links = h.section_control(kind, Control::Links);
            h.click(row_links);
            assert!(!h.graph.links_visible(&first));
            assert!(h.graph.links_visible(&second));
            assert!(h.resources.iter().all(|id| h.graph.is_visible(id)));
            h.click(section_links);
            assert!(h.resources.iter().all(|id| h.graph.links_visible(id)));

            h.click(h.labels[&format!("{} (2)", kind.label().to_uppercase())].center());
            h.click(section_links);
            assert!(!h.graph.links_visible(&first));
            assert!(!h.graph.links_visible(&second));
            assert!(h.graph.links_visible(&other));
            assert!(h.resources.iter().all(|id| h.graph.is_visible(id)));
            assert!(!h.labels.contains_key("first"));

            let section_node = h.section_control(kind, Control::Node);
            h.click(section_node);
            h.click(section_node);
            assert!(!h.graph.links_visible(&first));
            assert!(!h.graph.links_visible(&second));
            h.click(section_links);
            assert!(h.resources.iter().all(|id| h.graph.links_visible(id)));
            assert!(h.selected.is_none());
            assert!(!h.labels.contains_key("first"));
        }
    }

    #[test]
    fn large_list_reveals_skipped_rows_and_keeps_selection_controls_working() {
        let mut h = Harness::new(700, true);
        h.settle();
        let last = h.resources[699].clone();
        let control_id = egui::Id::new(("resource_visibility", &last)).with(Control::Node);
        assert!(h.ctx.read_response(control_id).is_none());
        h.selected = Some(last.clone());
        h.reveal = Some(last.clone());
        h.settle();
        assert!(h.labels.contains_key(&last.name));
        assert!(h.panel.contains_rect(h.labels[&last.name]));
        h.click(h.resource_control(&last, Control::Node));
        assert!(!h.graph.is_visible(&last));
        assert_eq!(h.selected.as_ref(), Some(&last));
        h.reveal = Some(h.resources[0].clone());
        h.settle();
        assert!(h.labels.contains_key(&h.resources[0].name));
    }

    #[test]
    fn scrolling_keeps_a_focused_visibility_control_registered() {
        let mut h = Harness::new(700, true);
        h.settle();
        let first = h.resources[0].clone();
        let control = egui::Id::new(("resource_visibility", &first)).with(Control::Node);
        h.ctx.memory_mut(|memory| memory.request_focus(control));
        h.frame(vec![
            Event::PointerMoved(pos2(100.0, 200.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -2000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.settle();
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(control));
        assert!(h.ctx.read_response(control).is_some());
    }

    #[test]
    fn tab_traverses_adjacent_resources_when_the_focused_row_is_offscreen() {
        let mut h = Harness::new(700, true);
        h.settle();
        let first = h.resources[0].clone();
        let second = h.resources[1].clone();
        let first_node = egui::Id::new(("resource_visibility", &first)).with(Control::Node);
        let second_links = egui::Id::new(("resource_visibility", &second)).with(Control::Links);
        h.ctx.memory_mut(|memory| memory.request_focus(first_node));
        h.frame(vec![
            Event::PointerMoved(pos2(100.0, 200.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -2000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.settle();
        assert!(!h.labels.contains_key(&first.name));
        let tab = |shift| Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        };
        h.frame(vec![tab(false)]);
        let first_label = h.ctx.memory(|memory| memory.focused()).unwrap();
        assert_ne!(first_label, first_node);
        h.frame(vec![tab(false)]);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(second_links));
        h.frame(vec![tab(true)]);
        h.frame(vec![]);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(first_label));

        // Section headers sit between the final VM and the first network.
        // Traversing those controls must retain both offscreen boundary rows.
        let last = h.resources[699].clone();
        let network = h.resources[700].clone();
        let last_node = egui::Id::new(("resource_visibility", &last)).with(Control::Node);
        let network_links = egui::Id::new(("resource_visibility", &network)).with(Control::Links);
        h.ctx.memory_mut(|memory| memory.request_focus(last_node));
        h.frame(vec![]);
        h.frame(vec![tab(false)]);
        let last_label = h.ctx.memory(|memory| memory.focused()).unwrap();
        for _ in 0..5 {
            h.frame(vec![tab(false)]);
        }
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(network_links));
        for _ in 0..5 {
            h.frame(vec![tab(true)]);
            h.frame(vec![]);
        }
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(last_label));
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
