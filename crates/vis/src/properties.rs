//! Recursive typed forms, driven exclusively by the schema derived in core.
use eframe::egui::{self, RichText, collapsing_header::CollapsingState};
use serde_json::{Value, json};
use vmctl_viz_core::{Document, ResourceKind};

use crate::theme::{Palette, tint};

#[derive(Clone, Default)]
struct ListItemIds {
    next: u64,
    ids: Vec<u64>,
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
        let set = ui
            .small_button("Set")
            .on_hover_text("Set an explicit value")
            .clicked();
        ui.label(RichText::new("Default").small().weak());
        if set {
            value[key] = seed(field, root);
        }
        return set;
    }
    let mut changed = false;
    ui.menu_button("...", |ui| {
        if ui
            .button("Use default (unset)")
            .on_hover_text(
                "Remove this explicit value from the document and use the vmctl default.",
            )
            .clicked()
        {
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
        return if compact {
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
                let refs = reference_options(path, doc);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !refs.is_empty() {
                            egui::ComboBox::from_id_salt("reference")
                                .width(22.0)
                                .selected_text("")
                                .show_ui(ui, |ui| {
                                    for r in refs {
                                        if ui.selectable_label(text == r, &r).clicked() {
                                            text = r;
                                            changed = true;
                                        }
                                    }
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
            if let Some(items) = value.as_array_mut() {
                let mut remove = None;
                let mut swap = None;
                let n = items.len();
                // Keep disclosure state with an item when it is moved or a
                // preceding item is removed. New items get fresh widget IDs.
                let ids_id = ui.id().with("list-item-ids");
                let mut ids =
                    ui.data_mut(|d| d.get_temp::<ListItemIds>(ids_id).unwrap_or_default());
                ids.ids.truncate(n);
                while ids.ids.len() < n {
                    ids.ids.push(ids.next);
                    ids.next += 1;
                }
                let all_open = collection_controls(ui, n);
                for (i, item) in items.iter_mut().enumerate() {
                    ui.push_id(ids.ids[i], |ui| {
                        item_frame(ui).show(ui, |ui| {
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
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    items.remove(i);
                    ids.ids.remove(i);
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
                        let description = field
                            .get("description")
                            .or_else(|| resolve(field, root).get("description"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let tooltip = format!("{key}\n{description}");
                        if !structured_value(field, root, value.get(key)) {
                            ui.horizontal(|ui| {
                                let label_width = (ui.available_width() * 0.34).clamp(90.0, 128.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(label_width, 22.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_width(label_width);
                                        ui.add(egui::Label::new(&label).truncate())
                                            .on_hover_text(tooltip.trim());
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
                                    .on_hover_text(tooltip.trim())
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
fn reference_options(path: &str, doc: &Document) -> Vec<String> {
    let kind = if path.ends_with("/network") {
        Some(ResourceKind::Network)
    } else if path.ends_with("/power_target") || path.contains("/depends_on/") {
        Some(ResourceKind::Vm)
    } else if path.ends_with("/source") && path.contains("/devices/") {
        Some(ResourceKind::Device)
    } else if path.ends_with("/source") && path.contains("/volumes/") {
        Some(ResourceKind::Volume)
    } else {
        None
    };
    let mut refs: Vec<_> = doc
        .resources()
        .into_iter()
        .filter(|r| Some(r.kind) == kind)
        .map(|r| r.name)
        .collect();
    if kind == Some(ResourceKind::Network) && !refs.iter().any(|r| r == "default") {
        refs.push("default".into());
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let root = vmctl_viz_core::schema::json_schema();
        let doc = vmctl_viz_core::demo().unwrap();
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
                serde_json::from_value::<vmctl_viz_core::schema::StackConfig>(stack).unwrap()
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
        let root = vmctl_viz_core::schema::json_schema();
        let doc = vmctl_viz_core::demo().unwrap();
        let vm = vmctl_viz_core::schema::VmConfig::default();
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
            serde_json::from_value::<vmctl_viz_core::schema::VmConfig>(value).unwrap(),
            vm
        );
    }
    #[test]
    fn every_resource_seed_deserializes_through_its_strong_type() {
        let root = vmctl_viz_core::schema::json_schema();
        for kind in ResourceKind::ALL {
            let value = seed(&root["$defs"][kind.schema_name()], &root);
            let mut stack = json!({});
            stack[kind.collection()] = json!({"sample":value});
            serde_json::from_value::<vmctl_viz_core::schema::StackConfig>(stack).unwrap();
        }
    }
    #[test]
    fn union_matching_distinguishes_wire_forms() {
        let root = vmctl_viz_core::schema::json_schema();
        let schema = &root["$defs"]["EnvValue"];
        let v = variants(schema).unwrap();
        assert!(matches(&json!({"value":"test"}), &v[0], &root));
        assert!(!matches(&json!({"valueFrom":{"env":"HOST"}}), &v[0], &root));
        assert!(matches(&json!({"valueFrom":{"env":"HOST"}}), &v[1], &root));
    }
}
