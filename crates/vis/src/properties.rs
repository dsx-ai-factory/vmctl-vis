// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Recursive typed forms, driven exclusively by the schema derived in core.
use eframe::egui::{self, RichText, collapsing_header::CollapsingState};
use serde_json::{Value, json};
use vmctl_vis_core::{Document, ResourceKind};

use crate::theme::{Palette, tint};

#[derive(Clone, Default)]
struct ListItemIds {
    next: u64,
    ids: Vec<u64>,
    layouts: std::collections::HashMap<u64, ItemLayout>,
    focused: Option<(u64, egui::Id)>,
    style: Option<egui::Style>,
    width: f32,
    scale: f32,
    filter: String,
}

#[derive(Clone)]
struct ItemLayout {
    value: Value,
    size: egui::Vec2,
    remeasure_until: f64,
}

fn reference_choices(ui: &mut egui::Ui, text: &mut String, refs: &[&str]) -> bool {
    profiling::scope!("properties.reference_rows");
    // ComboBox supplies the scroll area. Keep focused rows and their neighbors
    // registered while skipping widget construction for distant options.
    let focus_key = ui.id().with("reference_row_focus");
    let focused = ui.memory(|memory| memory.focused());
    let focus_row = ui.data(|data| {
        data.get_temp::<(usize, egui::Id)>(focus_key)
            .filter(|(_, id)| Some(*id) == focused)
            .map(|(row, _)| row)
    });
    let height = ui.spacing().interact_size.y;
    let mut changed = false;
    for (row, &reference) in refs.iter().enumerate() {
        let rect = egui::Rect::from_min_size(
            ui.next_widget_position(),
            egui::vec2(ui.available_width(), height),
        );
        let keyboard_neighbor = focus_row.is_some_and(|index| index.abs_diff(row) <= 1)
            || (focused.is_some() && (row == 0 || row + 1 == refs.len()));
        if !keyboard_neighbor
            && !ui
                .clip_rect()
                .expand2(egui::vec2(0., height * 2.))
                .intersects(rect)
        {
            ui.allocate_space(rect.size());
            continue;
        }
        let response = ui
            .push_id(row, |ui| ui.selectable_label(text == reference, reference))
            .inner;
        if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(focus_key, (row, response.id)));
        }
        if response.clicked() {
            *text = reference.to_owned();
            changed = true;
            ui.close();
        }
    }
    changed
}

fn field_label(key: &str) -> String {
    match key {
        "cpus" => "CPUs".into(),
        "memory_mib" => "Memory (MiB)".into(),
        "nics" => "Network interfaces".into(),
        "env" => "Environment variables".into(),
        "arch" => "Architecture".into(),
        "ip" => "IP address".into(),
        "mac" => "MAC address".into(),
        "mtu" => "MTU".into(),
        "smbios" => "SMBIOS".into(),
        "nic_model" => "NIC model".into(),
        "max_nic_slots" => "Maximum NIC slots".into(),
        "cpu_model" => "CPU model".into(),
        "hugetlb_backed" => "Hugepage memory".into(),
        "publish" => "Published ports".into(),
        _ => {
            let label = key.replace(['_', '-'], " ");
            let mut chars = label.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
    }
}

fn matches_filter(key: &str, field: &Value, root: &Value, filter: &str) -> bool {
    filter.is_empty()
        || key.to_lowercase().contains(filter)
        || field_label(key).to_lowercase().contains(filter)
        || resolve(field, root)
            .to_string()
            .to_lowercase()
            .contains(filter)
}

fn collection_controls(ui: &mut egui::Ui, count: usize) -> Option<bool> {
    if count < 2 {
        return None;
    }
    let mut all_open = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(count > 0, egui::Button::new("Collapse all").small())
            .clicked()
        {
            all_open = Some(false);
        }
        if ui
            .add_enabled(count > 0, egui::Button::new("Expand all").small())
            .clicked()
        {
            all_open = Some(true);
        }
    });
    all_open
}

fn item_frame(ui: &egui::Ui) -> egui::Frame {
    let colors = Palette::of(ui);
    egui::Frame::NONE
        .fill(tint(colors.panel, colors.raised, 0.2))
        .inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top: 2,
            bottom: 4,
        })
}

fn heading(ui: &mut egui::Ui, text: RichText, clickable: bool) -> egui::Response {
    let size = egui::vec2(ui.available_width().max(0.0), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add(egui::Label::new(text).truncate().sense(if clickable {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            }))
        },
    )
    .inner
}

fn reveal_search(ui: &mut egui::Ui, state: &mut CollapsingState, filter: &str) {
    let id = state.id().with("search");
    let previous = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    if previous != filter {
        if !filter.is_empty() {
            state.set_open(true);
        }
        ui.data_mut(|d| d.insert_temp(id, filter.to_owned()));
    }
}

fn section(
    ui: &mut egui::Ui,
    title: &str,
    default_open: bool,
    filter: &str,
    contents: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let colors = Palette::of(ui);
    let response = egui::Frame::NONE.show(ui, |ui| {
        ui.separator();
        ui.set_min_width(ui.available_width());
        let mut state = CollapsingState::load_with_default_open(
            ui.ctx(),
            ui.make_persistent_id(title),
            default_open,
        );
        reveal_search(ui, &mut state, filter);
        ui.horizontal(|ui| {
            state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
            if heading(
                ui,
                RichText::new(title.to_uppercase())
                    .strong()
                    .size(12.0)
                    .extra_letter_spacing(0.7)
                    .color(colors.accent),
                true,
            )
            .clicked()
            {
                state.toggle(ui);
            }
        });
        state
            .show_body_unindented(ui, contents)
            .is_some_and(|response| response.inner)
    });
    ui.add_space(4.0);
    response.inner
}

fn structured(schema: &Value, root: &Value) -> bool {
    let s = resolve(schema, root);
    if let Some(options) = variants(s) {
        return options.iter().any(|s| !is_null(s) && structured(s, root));
    }
    matches!(kind(s), "array" | "object")
}

fn structured_value(schema: &Value, root: &Value, value: Option<&Value>) -> bool {
    value
        .filter(|v| !v.is_null())
        .map(|v| v.is_object() || v.is_array())
        .unwrap_or_else(|| structured(schema, root))
}

/// Apply the same schema-driven hierarchy to every resource and stack settings.
pub fn panel_form(
    ui: &mut egui::Ui,
    value: &mut Value,
    schema: &Value,
    root: &Value,
    path: &str,
    filter: &str,
    doc: &Document,
) -> bool {
    profiling::scope!("properties.form");
    ui.push_id(path, |ui| {
        let schema = resolve(schema, root);
        if schema["properties"].as_object().is_none() {
            return section(ui, "Configuration", true, filter, |ui| {
                form(ui, value, schema, root, path, filter, doc)
            });
        }
        let mut changed = false;
        for group in 0..3 {
            let mut part = schema.clone();
            let props = part["properties"].as_object_mut().unwrap();
            props.retain(|key, field| {
                let field_group = if structured_value(field, root, value.get(key)) {
                    1
                } else if value.get(key).is_some_and(|v| !v.is_null())
                    || schema["required"]
                        .as_array()
                        .is_some_and(|keys| keys.iter().any(|k| k == key))
                {
                    0
                } else {
                    2
                };
                field_group == group && matches_filter(key, field, root, filter)
            });
            if props.is_empty() {
                continue;
            }
            changed |= ui
                .push_id(group, |ui| {
                    if group == 1 {
                        form(ui, value, &part, root, path, filter, doc)
                    } else {
                        let title = if group == 0 {
                            "General"
                        } else {
                            "Optional properties"
                        };
                        section(ui, title, group == 0, filter, |ui| {
                            form(ui, value, &part, root, path, filter, doc)
                        })
                    }
                })
                .inner;
        }
        changed
    })
    .inner
}

// Presence is a data operation, deliberately separate from disclosure controls.
fn presence_actions(
    ui: &mut egui::Ui,
    value: &mut Value,
    key: &str,
    field: &Value,
    root: &Value,
    required: bool,
) -> bool {
    if required {
        return false;
    }
    let present = value.get(key).is_some_and(|v| !v.is_null());
    if !present {
        let set = ui.small_button("Set").clicked();
        ui.label(RichText::new("Default").small().weak());
        if set {
            value[key] = seed(field, root);
        }
        return set;
    }
    let mut changed = false;
    ui.menu_button("...", |ui| {
        if ui.button("Use default (unset)").clicked() {
            if let Some(map) = value.as_object_mut() {
                map.remove(key);
                changed = true;
            }
            ui.close();
        }
    })
    .response
    .on_hover_text("Value options");
    changed
}

pub fn resolve<'a>(schema: &'a Value, root: &'a Value) -> &'a Value {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str)
        && let Some(value) = reference.strip_prefix('#').and_then(|p| root.pointer(p))
    {
        return resolve(value, root);
    }
    schema
}
fn variants(schema: &Value) -> Option<&Vec<Value>> {
    schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(Value::as_array)
}
fn is_null(schema: &Value) -> bool {
    schema["type"] == "null"
}
fn nullable(schema: &Value, root: &Value) -> bool {
    let s = resolve(schema, root);
    s["type"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == "null"))
        || variants(s).is_some_and(|v| v.iter().any(|s| is_null(resolve(s, root))))
}
fn kind(schema: &Value) -> &str {
    schema["type"]
        .as_str()
        .or_else(|| {
            schema["type"]
                .as_array()
                .and_then(|a| a.iter().filter_map(Value::as_str).find(|s| *s != "null"))
        })
        .unwrap_or("object")
}
pub fn seed(schema: &Value, root: &Value) -> Value {
    let s = resolve(schema, root);
    if let Some(default) = s.get("default").filter(|v| !v.is_null()) {
        return default.clone();
    }
    if let Some(v) = s.get("const") {
        return v.clone();
    }
    if let Some(v) = s["enum"].as_array().and_then(|v| v.first()) {
        return v.clone();
    }
    if let Some(v) = variants(s) {
        return v
            .iter()
            .find(|v| !is_null(v))
            .map(|v| seed(v, root))
            .unwrap_or(Value::Null);
    }
    match kind(s) {
        "string" => json!(""),
        "boolean" => json!(false),
        "integer" | "number" => s.get("minimum").cloned().unwrap_or(json!(0)),
        "array" => json!([]),
        _ => {
            let mut v = json!({});
            if let Some(keys) = s["required"].as_array() {
                for key in keys.iter().filter_map(Value::as_str) {
                    v[key] = seed(&s["properties"][key], root);
                }
            }
            v
        }
    }
}
fn matches(value: &Value, s: &Value, root: &Value) -> bool {
    let s = resolve(s, root);
    if let Some(v) = variants(s) {
        return v.iter().any(|v| matches(value, v, root));
    }
    if let Some(v) = s.get("const") {
        return value == v;
    }
    if let Some(v) = s["enum"].as_array() {
        return v.contains(value);
    }
    match kind(s) {
        "string" => value.is_string(),
        "integer" => value.is_u64() || value.is_i64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => value.as_object().is_some_and(|m| {
            s["required"].as_array().is_none_or(|req| {
                req.iter()
                    .filter_map(Value::as_str)
                    .all(|k| m.contains_key(k))
            }) && (s["additionalProperties"] != false
                || m.keys().all(|k| s["properties"].get(k).is_some()))
        }),
    }
}
fn variant_label(s: &Value, root: &Value) -> String {
    if let Some(reference) = s["$ref"].as_str() {
        return reference.rsplit('/').next().unwrap_or("object").into();
    }
    let s = resolve(s, root);
    if let Some(v) = s["const"].as_str() {
        return v.into();
    }
    if let Some(a) = s["enum"].as_array() {
        return a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" / ");
    }
    match kind(s) {
        "string" => "Text",
        other => other,
    }
    .into()
}

pub fn form(
    ui: &mut egui::Ui,
    value: &mut Value,
    schema: &Value,
    root: &Value,
    path: &str,
    filter: &str,
    doc: &Document,
) -> bool {
    ui.push_id(path, |ui| edit(ui, value, schema, root, path, filter, doc))
        .inner
}
fn edit(
    ui: &mut egui::Ui,
    value: &mut Value,
    schema: &Value,
    root: &Value,
    path: &str,
    filter: &str,
    doc: &Document,
) -> bool {
    let s = resolve(schema, root);
    let mut changed = false;
    if let Some(all) = variants(s) {
        let variants: Vec<_> = all.iter().filter(|v| !is_null(v)).collect();
        if variants.len() == 1 {
            return form(ui, value, variants[0], root, path, filter, doc);
        }
        if variants.is_empty() {
            return false;
        }
        let current = variants
            .iter()
            .position(|v| matches(value, v, root))
            .unwrap_or(0);
        let compact = !value.is_object() && !value.is_array();
        let mut draw = |ui: &mut egui::Ui| {
            let mut selected = current;
            egui::ComboBox::from_id_salt("variant")
                .width(if compact { 56.0 } else { 110.0 })
                .selected_text(variant_label(variants[current], root))
                .show_ui(ui, |ui| {
                    for (i, v) in variants.iter().enumerate() {
                        ui.selectable_value(&mut selected, i, variant_label(v, root));
                    }
                });
            if selected != current {
                *value = seed(variants[selected], root);
                changed = true;
            }
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width().max(0.0), 22.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    form(
                        ui,
                        value,
                        variants[selected],
                        root,
                        &format!("{path}/variant{selected}"),
                        filter,
                        doc,
                    )
                },
            )
            .inner
                || changed
        };
        return if compact && ui.available_width() >= 240.0 {
            ui.horizontal(draw).inner
        } else {
            draw(ui)
        };
    }
    if let Some(options) = s["enum"].as_array() {
        egui::ComboBox::from_id_salt("enum")
            .selected_text(value.as_str().unwrap_or("Choose"))
            .show_ui(ui, |ui| {
                for option in options {
                    changed |= ui
                        .selectable_value(value, option.clone(), option.as_str().unwrap_or("value"))
                        .changed();
                }
            });
        return changed;
    }
    if let Some(v) = s.get("const") {
        ui.label(v.as_str().unwrap_or("fixed value"));
        return false;
    }
    match kind(s) {
        "string" => {
            if let Some(text) = value.as_str() {
                let mut text = text.to_owned();
                let multiline = text.contains('\n');
                let reference = reference_kind(path);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if reference.is_some_and(|kind| reference_count(kind, doc) > 0) {
                            egui::ComboBox::from_id_salt("reference")
                                .width(22.0)
                                .selected_text("")
                                .show_ui(ui, |ui| {
                                    // Enumerate only the open dropdown, never every
                                    // reference field in a large NIC form.
                                    let refs = reference_options(reference.unwrap(), doc);
                                    changed |= reference_choices(ui, &mut text, &refs);
                                })
                                .response
                                .on_hover_text("Select resource");
                        }
                        let widget = if multiline {
                            egui::TextEdit::multiline(&mut text).desired_rows(3)
                        } else {
                            egui::TextEdit::singleline(&mut text)
                        };
                        changed |= ui.add(widget.desired_width(ui.available_width())).changed();
                    })
                });
                if changed {
                    *value = json!(text);
                }
            }
        }
        "boolean" => {
            if let Some(v) = value.as_bool() {
                let mut v = v;
                changed = ui.checkbox(&mut v, "Enabled").changed();
                if changed {
                    *value = json!(v);
                }
            }
        }
        "integer" | "number" => {
            if let Some(v) = value.as_u64() {
                let mut v = v;
                let min = s["minimum"].as_u64().unwrap_or(0);
                let max = s["maximum"].as_u64().unwrap_or(u64::MAX);
                changed = ui
                    .add(egui::DragValue::new(&mut v).range(min..=max).speed(1))
                    .changed();
                if changed {
                    *value = json!(v);
                }
            }
        }
        "array" => {
            profiling::scope!("properties.list");
            if let Some(items) = value.as_array_mut() {
                let mut remove = None;
                let mut swap = None;
                let n = items.len();
                // Keep disclosure state with an item when it is moved or a
                // preceding item is removed. New items get fresh widget IDs.
                let ids_id = ui.id().with("list-item-ids");
                let mut ids =
                    ui.data_mut(|d| d.remove_temp::<ListItemIds>(ids_id).unwrap_or_default());
                for removed in ids.ids.drain(n.min(ids.ids.len())..) {
                    ids.layouts.remove(&removed);
                }
                while ids.ids.len() < n {
                    ids.ids.push(ids.next);
                    ids.next += 1;
                }
                let all_open = collection_controls(ui, n);
                if all_open.is_some()
                    || ids.width != ui.available_width()
                    || ids.scale != ui.ctx().pixels_per_point()
                    || ids.style.as_ref() != Some(ui.style().as_ref())
                    || ids.filter != filter
                {
                    ids.layouts.clear();
                    ids.width = ui.available_width();
                    ids.scale = ui.ctx().pixels_per_point();
                    ids.style = Some(ui.style().as_ref().clone());
                    ids.filter = filter.to_owned();
                }
                let focused = ui.memory(|memory| memory.focused());
                ids.focused = ids.focused.filter(|(_, widget)| Some(*widget) == focused);
                let focused_index = ids
                    .focused
                    .and_then(|(id, _)| ids.ids.iter().position(|item| *item == id));
                let now = ui.input(|input| input.time);
                for (i, item) in items.iter_mut().enumerate() {
                    let item_id = ids.ids[i];
                    // Reuse measured heights only for exactly unchanged values
                    // and presentation. Keep focused items and traversal neighbors live.
                    let keep_focus = focused_index.is_some_and(|index| index.abs_diff(i) <= 1)
                        || (focused.is_some() && (i == 0 || i + 1 == n));
                    if !keep_focus
                        && let Some(layout) = ids.layouts.get(&item_id)
                        && layout.value == *item
                        && now >= layout.remeasure_until
                        && !ui
                            .clip_rect()
                            .expand(100.)
                            .intersects(egui::Rect::from_min_size(
                                ui.next_widget_position(),
                                layout.size,
                            ))
                    {
                        ui.allocate_space(layout.size);
                        ui.add_space(4.0);
                        continue;
                    }
                    let before = item.clone();
                    let response = ui.push_id(item_id, |ui| {
                        let frame = item_frame(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let mut section = CollapsingState::load_with_default_open(
                                ui.ctx(),
                                ui.make_persistent_id("list-item"),
                                true,
                            );
                            if let Some(open) = all_open {
                                section.set_open(open);
                            }
                            ui.horizontal(|ui| {
                                section.show_toggle_button(
                                    ui,
                                    egui::collapsing_header::paint_default_icon,
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.menu_button("...", |ui| {
                                            if ui
                                                .add_enabled(i > 0, egui::Button::new("Move up"))
                                                .clicked()
                                            {
                                                swap = Some((i, i - 1));
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    i + 1 < n,
                                                    egui::Button::new("Move down"),
                                                )
                                                .clicked()
                                            {
                                                swap = Some((i, i + 1));
                                                ui.close();
                                            }
                                            ui.separator();
                                            if ui.button("Remove item").clicked() {
                                                remove = Some(i);
                                                ui.close();
                                            }
                                        })
                                        .response
                                        .on_hover_text("Item options");
                                        let summary = item
                                            .as_str()
                                            .or_else(|| {
                                                ["name", "network", "source"].iter().find_map(
                                                    |key| item.get(key).and_then(Value::as_str),
                                                )
                                            })
                                            .unwrap_or("");
                                        let label = format!("[{i}] {summary}");
                                        if heading(ui, RichText::new(&label).strong(), true)
                                            .on_hover_text(&label)
                                            .clicked()
                                        {
                                            section.toggle(ui);
                                        }
                                    },
                                );
                            });
                            changed |= section
                                .show_body_unindented(ui, |ui| {
                                    form(
                                        ui,
                                        item,
                                        &s["items"],
                                        root,
                                        &format!("{path}/{i}"),
                                        filter,
                                        doc,
                                    )
                                })
                                .is_some_and(|response| response.inner);
                            let openness = section.openness(ui.ctx());
                            openness == 0.0 || openness == 1.0
                        });
                        (frame.response.rect, frame.inner)
                    });
                    let (rect, settled) = response.inner;
                    let interacted = ui.input(|input| {
                        (input.pointer.any_pressed() || input.pointer.any_released())
                            && input
                                .pointer
                                .interact_pos()
                                .is_some_and(|point| rect.contains(point))
                    });
                    let remeasure_until = if interacted {
                        now + f64::from(ui.style().animation_time) + 0.05
                    } else {
                        ids.layouts
                            .get(&item_id)
                            .map_or(0., |layout| layout.remeasure_until)
                    };
                    if settled {
                        ids.layouts.insert(
                            item_id,
                            ItemLayout {
                                value: before,
                                size: rect.size(),
                                remeasure_until,
                            },
                        );
                    } else {
                        ids.layouts.remove(&item_id);
                    }
                    if let Some(widget) = ui.memory(|memory| memory.focused())
                        && ui
                            .ctx()
                            .read_response(widget)
                            .is_some_and(|response| rect.intersects(response.rect))
                    {
                        ids.focused = Some((item_id, widget));
                    }
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    items.remove(i);
                    let removed = ids.ids.remove(i);
                    ids.layouts.remove(&removed);
                    changed = true;
                } else if let Some((a, b)) = swap {
                    items.swap(a, b);
                    ids.ids.swap(a, b);
                    changed = true;
                }
                if ui.button("+ Add item").clicked() {
                    items.push(seed(&s["items"], root));
                    changed = true;
                }
                ui.data_mut(|d| d.insert_temp(ids_id, ids));
            }
        }
        _ => {
            if let Some(props) = s["properties"].as_object() {
                let required = s["required"].as_array();
                let mut keys: Vec<_> = props.keys().collect();
                const ORDER: &[&str] = &[
                    "version",
                    "name",
                    "image",
                    "cpus",
                    "memory_mib",
                    "nics",
                    "devices",
                    "volumes",
                    "allow_egress",
                    "publish",
                    "arch",
                ];
                keys.sort_by_key(|key| (ORDER.iter().position(|k| k == key).unwrap_or(100), *key));
                for key in keys {
                    let field = &props[key];
                    if !matches_filter(key, field, root, filter) {
                        continue;
                    }
                    // Default-empty collections must remain editable even
                    // though serde omits them from the wire representation.
                    // Optional NICs retain their distinct unset/[] semantics.
                    let collection = matches!(kind(resolve(field, root)), "array" | "object")
                        && variants(resolve(field, root)).is_none()
                        && !nullable(field, root);
                    let required =
                        required.is_some_and(|a| a.iter().any(|v| v == key)) || collection;
                    if collection && value.get(key).is_none() {
                        value[key] = seed(field, root);
                    }
                    ui.push_id(key, |ui| {
                        let colors = Palette::of(ui);
                        let label = field_label(key);
                        if !structured_value(field, root, value.get(key)) {
                            if ui.available_width() < 340.0 {
                                ui.horizontal(|ui| {
                                    ui.label(&label).on_hover_text(key);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            changed |= presence_actions(
                                                ui, value, key, field, root, required,
                                            );
                                        },
                                    );
                                });
                                if let Some(v) = value.get_mut(key).filter(|v| !v.is_null()) {
                                    changed |=
                                        form(ui, v, field, root, &format!("{path}/{key}"), "", doc);
                                }
                                ui.add_space(4.0);
                                return;
                            }
                            ui.horizontal(|ui| {
                                let label_width = (ui.available_width() * 0.34).clamp(90.0, 128.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(label_width, 22.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_width(label_width);
                                        ui.add(egui::Label::new(&label).truncate())
                                            .on_hover_text(key);
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        changed |=
                                            presence_actions(ui, value, key, field, root, required);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(ui.available_width().max(0.0), 22.0),
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                if let Some(v) =
                                                    value.get_mut(key).filter(|v| !v.is_null())
                                                {
                                                    changed |= form(
                                                        ui,
                                                        v,
                                                        field,
                                                        root,
                                                        &format!("{path}/{key}"),
                                                        "",
                                                        doc,
                                                    );
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                            return;
                        }
                        ui.add_space(3.0);
                        ui.separator();
                        let mut disclosure = CollapsingState::load_with_default_open(
                            ui.ctx(),
                            ui.make_persistent_id("field-section"),
                            value.get(key).is_some_and(|v| match v {
                                Value::Array(items) => !items.is_empty() && items.len() <= 4,
                                Value::Object(entries) => !entries.is_empty() && entries.len() <= 4,
                                _ => !v.is_null(),
                            }),
                        );
                        reveal_search(ui, &mut disclosure, filter);
                        ui.horizontal(|ui| {
                            disclosure.show_toggle_button(
                                ui,
                                egui::collapsing_header::paint_default_icon,
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if presence_actions(ui, value, key, field, root, required) {
                                        changed = true;
                                        disclosure.set_open(true);
                                    }
                                    if let Some(items) = value.get(key).and_then(Value::as_array) {
                                        ui.label(
                                            RichText::new(items.len().to_string()).small().weak(),
                                        );
                                    }
                                    if let Some(entries) = value.get(key).and_then(Value::as_object)
                                    {
                                        ui.label(
                                            RichText::new(entries.len().to_string()).small().weak(),
                                        );
                                    }
                                    if heading(
                                        ui,
                                        RichText::new(label.to_uppercase())
                                            .size(11.0)
                                            .strong()
                                            .color(colors.text),
                                        true,
                                    )
                                    .on_hover_text(key)
                                    .clicked()
                                    {
                                        disclosure.toggle(ui);
                                    }
                                },
                            );
                        });
                        changed |= disclosure
                            .show_body_unindented(ui, |ui| {
                                if let Some(v) = value.get_mut(key).filter(|v| !v.is_null()) {
                                    form(ui, v, field, root, &format!("{path}/{key}"), "", doc)
                                } else {
                                    false
                                }
                            })
                            .is_some_and(|response| response.inner);
                    });
                }
            } else if let (Some(item_schema), Some(map)) = (
                s.get("additionalProperties").filter(|v| v.is_object()),
                value.as_object_mut(),
            ) {
                let keys: Vec<_> = map.keys().cloned().collect();
                let mut remove = None;
                let mut rename = None;
                let all_open = collection_controls(ui, keys.len());
                for key in keys {
                    ui.push_id(&key, |ui| {
                        item_frame(ui).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let mut section = CollapsingState::load_with_default_open(
                                ui.ctx(),
                                ui.make_persistent_id("map-entry"),
                                true,
                            );
                            if let Some(open) = all_open {
                                section.set_open(open);
                            }
                            ui.horizontal(|ui| {
                                section.show_toggle_button(
                                    ui,
                                    egui::collapsing_header::paint_default_icon,
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.menu_button("...", |ui| {
                                            let rename_id = ui.id().with("rename-key");
                                            let mut text = ui.data_mut(|d| {
                                                d.get_temp::<String>(rename_id)
                                                    .unwrap_or_else(|| key.clone())
                                            });
                                            ui.label("Entry name");
                                            ui.text_edit_singleline(&mut text);
                                            if ui
                                                .add_enabled(
                                                    !text.trim().is_empty()
                                                        && text != key
                                                        && !map.contains_key(&text),
                                                    egui::Button::new("Rename"),
                                                )
                                                .clicked()
                                            {
                                                rename = Some((key.clone(), text.clone()));
                                                ui.close();
                                            }
                                            ui.data_mut(|d| d.insert_temp(rename_id, text));
                                            ui.separator();
                                            if ui.button("Remove entry").clicked() {
                                                remove = Some(key.clone());
                                                ui.close();
                                            }
                                        })
                                        .response
                                        .on_hover_text("Entry options");
                                        if heading(ui, RichText::new(&key).strong(), true)
                                            .on_hover_text(&key)
                                            .clicked()
                                        {
                                            section.toggle(ui);
                                        }
                                    },
                                );
                            });
                            changed |= section
                                .show_body_unindented(ui, |ui| {
                                    form(
                                        ui,
                                        map.get_mut(&key).unwrap(),
                                        item_schema,
                                        root,
                                        &format!("{path}/{key}"),
                                        filter,
                                        doc,
                                    )
                                })
                                .is_some_and(|response| response.inner);
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(key) = remove {
                    map.remove(&key);
                    changed = true;
                }
                if let Some((old, new)) = rename
                    && let Some(v) = map.remove(&old)
                {
                    map.insert(new, v);
                    changed = true;
                }
                let id = ui.id().with("new-map-key");
                let mut key = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut key)
                            .hint_text("New entry name")
                            .desired_width(160.0),
                    );
                    if ui
                        .add_enabled(
                            !key.trim().is_empty() && !map.contains_key(&key),
                            egui::Button::new("+ Add"),
                        )
                        .clicked()
                    {
                        map.insert(key.clone(), seed(item_schema, root));
                        key.clear();
                        changed = true;
                    }
                });
                if map.contains_key(&key) {
                    ui.colored_label(ui.visuals().warn_fg_color, "That name already exists");
                }
                ui.data_mut(|d| d.insert_temp(id, key));
            }
        }
    }
    changed
}
fn reference_kind(path: &str) -> Option<ResourceKind> {
    Some(if path.ends_with("/network") {
        ResourceKind::Network
    } else if path.ends_with("/power_target") || path.contains("/depends_on/") {
        ResourceKind::Vm
    } else if path.ends_with("/source") && path.contains("/devices/") {
        ResourceKind::Device
    } else if path.ends_with("/source") && path.contains("/volumes/") {
        ResourceKind::Volume
    } else {
        return None;
    })
}

fn reference_count(kind: ResourceKind, doc: &Document) -> usize {
    match kind {
        ResourceKind::Vm => doc.config.vms.len(),
        ResourceKind::Network => {
            doc.config.networks.len() + usize::from(!doc.config.networks.contains_key("default"))
        }
        ResourceKind::Device => doc.config.devices.len(),
        ResourceKind::Volume => doc.config.volumes.len(),
        ResourceKind::Image => 0,
    }
}

fn reference_options(kind: ResourceKind, doc: &Document) -> Vec<&str> {
    profiling::scope!("properties.reference_options");
    let mut refs: Vec<_> = match kind {
        ResourceKind::Vm => doc.config.vms.keys().map(String::as_str).collect(),
        ResourceKind::Network => doc.config.networks.keys().map(String::as_str).collect(),
        ResourceKind::Device => doc.config.devices.keys().map(String::as_str).collect(),
        ResourceKind::Volume => doc.config.volumes.keys().map(String::as_str).collect(),
        ResourceKind::Image => unreachable!(),
    };
    if kind == ResourceKind::Network && !doc.config.networks.contains_key("default") {
        refs.push("default");
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_property_forms_keep_labels_above_readable_values() {
        let doc = crate::test_support::document();
        let root = vmctl_vis_core::schema::json_schema();
        for (definition, original, label, text, path) in [
            (
                "VmConfig",
                json!({"image":"library/ubuntu:latest"}),
                "Image",
                "library/ubuntu:latest",
                "vms/controller",
            ),
            (
                "Nic",
                json!({"network":"admin", "ip":"10.10.0.2/24"}),
                "IP address",
                "10.10.0.2/24",
                "vms/controller/nics/0",
            ),
        ] {
            let schema = if definition == "VmConfig" {
                &root["$defs"][ResourceKind::Vm.schema_name()]
            } else {
                &root["$defs"][definition]
            };
            assert!(!schema.is_null(), "Missing schema {definition}");
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut value = original.clone();
            for width in [220., 420., 220.] {
                let mut found = Vec::new();
                for _ in 0..3 {
                    found =
                        crate::test_support::frame(&ctx, egui::vec2(width, 1200.), vec![], |ui| {
                            assert!(!panel_form(ui, &mut value, schema, &root, path, "", &doc));
                        });
                }
                let label = found.iter().find(|l| l.text == label).unwrap();
                let input = found.iter().find(|l| l.text == text).unwrap();
                if width < 300. {
                    assert!(
                        input.rect.top() > label.rect.bottom(),
                        "{definition}: value must be below label"
                    );
                    assert!(
                        input.rect.right() <= width - 8.,
                        "{definition}: value clipped at {width}"
                    );
                } else {
                    assert!(
                        (input.rect.center().y - label.rect.center().y).abs() < 12.,
                        "Wide form should retain inline labels"
                    );
                }
            }
            for (key, expected) in original.as_object().unwrap() {
                assert_eq!(&value[key], expected);
            }
        }
    }

    #[test]
    fn reference_collections_preserve_default_and_empty_collection_behavior() {
        let mut doc = Document::new(vmctl_vis_core::schema::from_yaml(
            "version: '0.6'\nname: lab\nnetworks:\n  fabric: {}\nvms:\n  host:\n    image: vm\n"
        ).unwrap(), ".".into());
        assert_eq!(
            reference_kind("vms/host/nics/0/network"),
            Some(ResourceKind::Network)
        );
        assert_eq!(
            reference_kind("vms/host/devices/0/source"),
            Some(ResourceKind::Device)
        );
        assert_eq!(
            reference_kind("vms/host/depends_on/0"),
            Some(ResourceKind::Vm)
        );
        assert_eq!(reference_kind("vms/host/name"), None);
        assert_eq!(reference_count(ResourceKind::Device, &doc), 0);
        assert_eq!(
            reference_options(ResourceKind::Network, &doc),
            ["fabric", "default"]
        );
        doc.config
            .networks
            .insert("default".into(), doc.config.networks["fabric"].clone());
        assert_eq!(reference_count(ResourceKind::Network, &doc), 2);
        assert_eq!(
            reference_options(ResourceKind::Network, &doc),
            ["default", "fabric"]
        );
    }

    #[test]
    fn reference_dropdown_keeps_offscreen_keyboard_neighbors_registered() {
        use egui::{Event, Pos2, Rect, epaint::Shape};
        use std::collections::BTreeMap;

        fn frame(
            ctx: &egui::Context,
            text: &mut String,
            refs: &[&str],
            events: Vec<Event>,
        ) -> BTreeMap<String, Rect> {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 700.0))),
                    time: Some(ctx.input(|input| input.time) + 0.1),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ComboBox::from_id_salt("reference-test")
                        .selected_text("Reference")
                        .width(250.0)
                        .height(320.0)
                        .show_ui(ui, |ui| reference_choices(ui, text, refs));
                },
            );
            fn labels(shape: &Shape, found: &mut BTreeMap<String, Rect>) {
                match shape {
                    Shape::Text(text) => {
                        found.insert(
                            text.galley.text().into(),
                            text.galley.rect.translate(text.pos.to_vec2()),
                        );
                    }
                    Shape::Vec(shapes) => {
                        for shape in shapes {
                            labels(shape, found);
                        }
                    }
                    _ => {}
                }
            }
            let mut found = BTreeMap::new();
            for shape in &output.shapes {
                labels(&shape.shape, &mut found);
            }
            output.textures_delta.clear();
            found
        }
        fn key(ctx: &egui::Context, text: &mut String, refs: &[&str], key: egui::Key) {
            for pressed in [true, false] {
                frame(
                    ctx,
                    text,
                    refs,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }

        let names: Vec<_> = (0..3000)
            .map(|index| format!("network-{index:04}"))
            .collect();
        let refs: Vec<_> = names.iter().map(String::as_str).collect();
        let ctx = egui::Context::default();
        let mut text = String::new();
        frame(&ctx, &mut text, &refs, vec![]);
        let point = frame(&ctx, &mut text, &refs, vec![])["Reference"].center();
        frame(&ctx, &mut text, &refs, vec![Event::PointerMoved(point)]);
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut text,
                &refs,
                vec![Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        let labels = frame(&ctx, &mut text, &refs, vec![]);
        assert!(
            labels
                .keys()
                .filter(|name| name.starts_with("network-"))
                .count()
                < 40
        );
        let point = labels["network-0000"].center();
        let mut row_focused = false;
        for _ in 0..10 {
            key(&ctx, &mut text, &refs, egui::Key::Tab);
            row_focused = ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| {
                    response.rect.height() < 30.0 && response.rect.contains(point)
                });
            if row_focused {
                break;
            }
        }
        assert!(row_focused, "Tab must enter the first reference row");
        let focused = ctx.memory(|memory| memory.focused()).unwrap();
        frame(
            &ctx,
            &mut text,
            &refs,
            vec![
                Event::PointerMoved(point),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -1200.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for _ in 0..4 {
            frame(&ctx, &mut text, &refs, vec![]);
        }
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(focused));
        assert!(ctx.read_response(focused).unwrap().rect.bottom() < 0.0);
        key(&ctx, &mut text, &refs, egui::Key::Tab);
        key(&ctx, &mut text, &refs, egui::Key::Space);
        assert_eq!(
            text, "network-0001",
            "Tab must keep reference order after scrolling"
        );
    }

    #[test]
    fn virtual_lists_keep_measured_extents_and_update_offscreen_values_and_disclosure() {
        use egui::{Event, Pos2, Rect, epaint::Shape};
        fn labels(shape: &Shape, found: &mut std::collections::BTreeMap<String, Rect>) {
            match shape {
                Shape::Text(text) => {
                    found.insert(
                        text.galley.text().into(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    );
                }
                Shape::Vec(shapes) => {
                    for shape in shapes {
                        labels(shape, found);
                    }
                }
                _ => {}
            }
        }
        let doc = crate::test_support::document();
        let ctx = egui::Context::default();
        let schema = json!({"type":"array", "items":{"type":"string"}});
        let mut value = json!(
            (0..100)
                .map(|index| format!("entry-{index:03}"))
                .collect::<Vec<_>>()
        );
        let mut time = 0.;
        let mut frame = |value: &mut Value, offset, events| {
            time += 0.2;
            let mut extent = 0.;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400., 450.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    extent = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show(ui, |ui| {
                            assert!(!form(ui, value, &schema, &schema, "audit-list", "", &doc));
                        })
                        .content_size
                        .y;
                },
            );
            let mut found = std::collections::BTreeMap::new();
            for shape in &output.shapes {
                labels(&shape.shape, &mut found);
            }
            output.textures_delta.clear();
            (extent, found)
        };
        for _ in 0..3 {
            frame(&mut value, 0., vec![]);
        }
        let (expanded, _) = frame(&mut value, 0., vec![]);
        assert_eq!(frame(&mut value, 0., vec![]).0, expanded);
        let (_, end) = frame(&mut value, expanded - 400., vec![]);
        assert!(
            end.contains_key("[99] entry-099"),
            "height={expanded}, labels={:?}",
            end.keys().collect::<Vec<_>>()
        );
        value[0] = json!("first\nsecond\nthird");
        let (updated, _) = frame(&mut value, expanded - 400., vec![]);
        assert!(
            updated > expanded,
            "changed offscreen text must invalidate measured height"
        );
        for (label, opening) in [("Collapse all", false), ("Expand all", true)] {
            let (_, found) = frame(&mut value, 0., vec![]);
            let point = found[label].center();
            frame(&mut value, 0., vec![Event::PointerMoved(point)]);
            for pressed in [true, false] {
                frame(
                    &mut value,
                    0.,
                    vec![Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            for _ in 0..3 {
                frame(&mut value, 0., vec![]);
            }
            let (height, _) = frame(&mut value, 0., vec![]);
            if opening {
                assert_eq!(height, updated);
            } else {
                assert!(height < expanded * 0.8);
            }
            let (_, end) = frame(&mut value, height - 400., vec![]);
            assert!(end.contains_key("[99] entry-099"));
            assert_eq!(value.as_array().unwrap().len(), 100);
            assert_eq!(value[0], "first\nsecond\nthird");
        }
    }

    #[test]
    fn object_list_filter_remeasures_offscreen_rows_and_restores_extent() {
        use egui::{Pos2, Rect, epaint::Shape};

        fn frame(
            ctx: &egui::Context,
            value: &mut Value,
            schema: &Value,
            doc: &Document,
            filter: &str,
            offset: f32,
        ) -> (f32, Vec<String>) {
            let mut extent = 0.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 450.0))),
                    time: Some(ctx.input(|input| input.time) + 0.2),
                    ..Default::default()
                },
                |ui| {
                    extent = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show(ui, |ui| {
                            assert!(!form(ui, value, schema, schema, "audit-list", filter, doc));
                        })
                        .content_size
                        .y;
                },
            );
            fn labels(shape: &Shape, found: &mut Vec<String>) {
                match shape {
                    Shape::Text(text) => found.push(text.galley.text().into()),
                    Shape::Vec(shapes) => {
                        for shape in shapes {
                            labels(shape, found);
                        }
                    }
                    _ => {}
                }
            }
            let mut found = Vec::new();
            for shape in &output.shapes {
                labels(&shape.shape, &mut found);
            }
            output.textures_delta.clear();
            (extent, found)
        }

        let doc = crate::test_support::document();
        let schema = json!({
            "type":"array",
            "items":{
                "type":"object",
                "required":["name","network","mac","mtu","description"],
                "properties":{
                    "name":{"type":"string"},
                    "network":{"type":"string"},
                    "mac":{"type":"string"},
                    "mtu":{"type":"integer"},
                    "description":{"type":"string"}
                }
            }
        });
        let original = json!(
            (0..80)
                .map(|index| json!({
                    "name":format!("entry-{index:03}"),
                    "network":"admin",
                    "mac":"02:00:00:00:00:01",
                    "mtu":1500,
                    "description":if index % 3 == 0 { "first\nsecond\nthird" } else { "single" }
                }))
                .collect::<Vec<_>>()
        );
        let mut value = original.clone();
        let ctx = egui::Context::default();
        for _ in 0..4 {
            frame(&ctx, &mut value, &schema, &doc, "", 0.0);
        }
        let (unfiltered_extent, labels) = frame(&ctx, &mut value, &schema, &doc, "", 0.0);
        assert!(!labels.iter().any(|label| label == "[79] entry-079"));

        let fresh_ctx = egui::Context::default();
        let mut fresh = original.clone();
        for _ in 0..4 {
            frame(&fresh_ctx, &mut fresh, &schema, &doc, "network", 0.0);
        }
        let expected_filtered = frame(&fresh_ctx, &mut fresh, &schema, &doc, "network", 0.0).0;
        let filtered_extent = frame(&ctx, &mut value, &schema, &doc, "network", 0.0).0;
        assert_eq!(filtered_extent, expected_filtered);
        assert!(filtered_extent < unfiltered_extent * 0.6);
        let (extent_at_end, labels) = frame(
            &ctx,
            &mut value,
            &schema,
            &doc,
            "network",
            filtered_extent - 400.0,
        );
        assert_eq!(extent_at_end, expected_filtered);
        assert!(labels.iter().any(|label| label == "[79] entry-079"));
        assert_eq!(value, original);
        assert_eq!(fresh, original);

        let restored_extent = frame(&ctx, &mut value, &schema, &doc, "", 0.0).0;
        assert_eq!(restored_extent, unfiltered_extent);
        let (_, labels) = frame(&ctx, &mut value, &schema, &doc, "", restored_extent - 400.0);
        assert!(labels.iter().any(|label| label == "[79] entry-079"));
        assert_eq!(value, original);
    }

    #[test]
    fn section_disclosure_preserves_values_for_every_resource_kind_even_during_search() {
        use egui::{Event, Pos2, Rect, epaint::Shape};
        use std::collections::BTreeMap;

        fn labels(shape: &Shape, found: &mut BTreeMap<String, Rect>) {
            match shape {
                Shape::Text(text) => {
                    found.insert(
                        text.galley.text().into(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    );
                }
                Shape::Vec(shapes) => {
                    for shape in shapes {
                        labels(shape, found);
                    }
                }
                _ => {}
            }
        }

        let root = vmctl_vis_core::schema::json_schema();
        let doc = crate::test_support::document();
        for (kind, mut value, filter, title, body_label) in [
            (
                ResourceKind::Vm,
                json!({"image":"test", "nics":vec![json!({"network":"admin"}); 32]}),
                "nics",
                "NETWORK INTERFACES",
                "Collapse all",
            ),
            (
                ResourceKind::Network,
                json!({"link":{"interface":"eth9"}}),
                "link",
                "LINK",
                "Interface",
            ),
            (
                ResourceKind::Device,
                json!({"image":"test", "parameters":{"ports":"32", "mtu":"1500"}}),
                "parameters",
                "PARAMETERS",
                "Collapse all",
            ),
            (
                ResourceKind::Volume,
                json!({"size":"20GiB"}),
                "",
                "GENERAL",
                "Size",
            ),
            (
                ResourceKind::Image,
                json!({"build":"./image"}),
                "",
                "GENERAL",
                "Build",
            ),
        ] {
            let normalize = |value: &Value| {
                let mut stack = json!({});
                stack[kind.collection()] = json!({"sample":value});
                serde_json::from_value::<vmctl_vis_core::schema::StackConfig>(stack).unwrap()
            };
            let expected = normalize(&value);
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let mut frame = |events| {
                time += 0.1;
                let mut changed = false;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(390.0, 1200.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        changed = panel_form(
                            ui,
                            &mut value,
                            &root["$defs"][kind.schema_name()],
                            &root,
                            &format!("{}/sample", kind.collection()),
                            filter,
                            &doc,
                        );
                    },
                );
                assert!(!changed, "Disclosure edited {kind:?}");
                assert_eq!(normalize(&value), expected, "Disclosure lost {kind:?} data");
                let mut found = BTreeMap::new();
                for shape in &output.shapes {
                    labels(&shape.shape, &mut found);
                }
                output.textures_delta.clear();
                found
            };
            let mut found = frame(vec![]);
            for _ in 0..4 {
                found = frame(vec![]);
            }
            assert!(found.contains_key(body_label), "Missing {kind:?} editor");
            for open in [false, true] {
                let pos = found[title].center();
                frame(vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    frame(vec![Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
                for _ in 0..4 {
                    found = frame(vec![]);
                }
                assert_eq!(
                    found.contains_key(body_label),
                    open,
                    "{kind:?} disclosure did not toggle"
                );
            }
        }
    }

    #[test]
    fn omitted_collections_remain_editable_without_inventing_nics_or_dirtying_document() {
        let root = vmctl_vis_core::schema::json_schema();
        let doc = crate::test_support::document();
        let vm = vmctl_vis_core::schema::VmConfig::default();
        let mut value = serde_json::to_value(&vm).unwrap();
        let ctx = egui::Context::default();
        let mut changed = false;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            changed = form(
                ui,
                &mut value,
                &root["$defs"]["VmConfig"],
                &root,
                "vms/new",
                "",
                &doc,
            );
        });
        output.textures_delta.clear();
        assert!(!changed);
        for key in ["env", "devices", "volumes", "publish", "depends_on"] {
            assert!(value.get(key).is_some(), "{key} is inaccessible");
        }
        assert!(value.get("nics").is_none());
        assert_eq!(
            serde_json::from_value::<vmctl_vis_core::schema::VmConfig>(value).unwrap(),
            vm
        );
    }
    #[test]
    fn every_resource_seed_deserializes_through_its_strong_type() {
        let root = vmctl_vis_core::schema::json_schema();
        for kind in ResourceKind::ALL {
            let value = seed(&root["$defs"][kind.schema_name()], &root);
            let mut stack = json!({});
            stack[kind.collection()] = json!({"sample":value});
            serde_json::from_value::<vmctl_vis_core::schema::StackConfig>(stack).unwrap();
        }
    }
    #[test]
    fn union_matching_distinguishes_wire_forms() {
        let root = vmctl_vis_core::schema::json_schema();
        let schema = &root["$defs"]["EnvValue"];
        let v = variants(schema).unwrap();
        assert!(matches(&json!({"value":"test"}), &v[0], &root));
        assert!(!matches(&json!({"valueFrom":{"env":"HOST"}}), &v[0], &root));
        assert!(matches(&json!({"valueFrom":{"env":"HOST"}}), &v[1], &root));
    }
}
