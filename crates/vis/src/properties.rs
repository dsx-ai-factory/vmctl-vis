//! Recursive typed forms, driven exclusively by the schema derived in core.
use eframe::egui::{self, RichText, collapsing_header::CollapsingState};
use serde_json::{Value, json};
use vmctl_viz_core::{Document, ResourceKind};

#[derive(Clone, Default)]
struct ListItemIds {
    next: u64,
    ids: Vec<u64>,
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
    kind(s).into()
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
        let mut selected = current;
        egui::ComboBox::from_id_salt("variant")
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
        return form(
            ui,
            value,
            variants[selected],
            root,
            &format!("{path}/variant{selected}"),
            filter,
            doc,
        ) || changed;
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
                let widget = if multiline {
                    egui::TextEdit::multiline(&mut text).desired_rows(3)
                } else {
                    egui::TextEdit::singleline(&mut text)
                };
                changed |= ui.add(widget.desired_width(f32::INFINITY)).changed();
                let refs = reference_options(path, doc);
                if !refs.is_empty() {
                    egui::ComboBox::from_id_salt("reference")
                        .selected_text("Select resource...")
                        .show_ui(ui, |ui| {
                            for r in refs {
                                if ui.selectable_label(text == r, &r).clicked() {
                                    text = r;
                                    changed = true;
                                }
                            }
                        });
                }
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
                let mut all_open = None;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{n} items · order is preserved"))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    if ui
                        .add_enabled(n > 0, egui::Button::new("Collapse all").small())
                        .clicked()
                    {
                        all_open = Some(false);
                    }
                    if ui
                        .add_enabled(n > 0, egui::Button::new("Expand all").small())
                        .clicked()
                    {
                        all_open = Some(true);
                    }
                });
                for (i, item) in items.iter_mut().enumerate() {
                    ui.push_id(ids.ids[i], |ui| {
                        let mut section = CollapsingState::load_with_default_open(
                            ui.ctx(),
                            ui.make_persistent_id("list-item"),
                            true,
                        );
                        if let Some(open) = all_open {
                            section.set_open(open);
                        }
                        let header = ui.horizontal(|ui| {
                            section.show_toggle_button(
                                ui,
                                egui::collapsing_header::paint_default_icon,
                            );
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(format!("[{i}]")).strong())
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text(if section.is_open() {
                                    "Collapse item"
                                } else {
                                    "Expand item"
                                })
                                .clicked()
                            {
                                section.toggle(ui);
                            }
                            if ui.add_enabled(i > 0, egui::Button::new("Up")).clicked() {
                                swap = Some((i, i - 1));
                            }
                            if ui
                                .add_enabled(i + 1 < n, egui::Button::new("Down"))
                                .clicked()
                            {
                                swap = Some((i, i + 1));
                            }
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                        changed |= section
                            .show_body_indented(&header.response, ui, |ui| {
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
                    ui.separator();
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
                    if !filter.is_empty()
                        && !key.to_lowercase().contains(filter)
                        && !resolve(field, root)
                            .to_string()
                            .to_lowercase()
                            .contains(filter)
                    {
                        continue;
                    }
                    // Default-empty collections must remain editable even
                    // though serde omits them from the wire representation.
                    // Optional NICs retain their distinct unset/[] toggle.
                    let collection = matches!(kind(resolve(field, root)), "array" | "object")
                        && variants(resolve(field, root)).is_none()
                        && !nullable(field, root);
                    let required =
                        required.is_some_and(|a| a.iter().any(|v| v == key)) || collection;
                    if collection && value.get(key).is_none() {
                        value[key] = seed(field, root);
                    }
                    let present = value.get(key).is_some_and(|v| !v.is_null());
                    let mut enabled = present;
                    ui.push_id(key, |ui| {
                        ui.horizontal(|ui| {
                            let response = if required {
                                ui.strong(key)
                            } else {
                                let response = ui
                                    .checkbox(&mut enabled, RichText::new(key).strong())
                                    .on_hover_text("Checked: explicitly set. Unchecked: omit from YAML and use the vmctl default.");
                                if response.changed() {
                                    if enabled {
                                        value[key] = seed(field, root);
                                    } else if let Some(v) = value.as_object_mut() {
                                        v.remove(key);
                                    }
                                    changed = true;
                                }
                                response
                            };
                            if let Some(description) = field
                                .get("description")
                                .or_else(|| resolve(field, root).get("description"))
                                .and_then(Value::as_str)
                            {
                                response.on_hover_text(description);
                            }
                        });
                        if (enabled || required)
                            && let Some(v) = value.get_mut(key)
                        {
                            changed |= ui
                                .indent("field", |ui| {
                                    form(ui, v, field, root, &format!("{path}/{key}"), "", doc)
                                })
                                .inner;
                        }
                    });
                    ui.add_space(5.0);
                }
            } else if let (Some(item_schema), Some(map)) = (
                s.get("additionalProperties").filter(|v| v.is_object()),
                value.as_object_mut(),
            ) {
                let keys: Vec<_> = map.keys().cloned().collect();
                let mut remove = None;
                let mut rename = None;
                for key in keys {
                    ui.push_id(&key, |ui| {
                        ui.horizontal(|ui| {
                            let rename_id = ui.id().with("rename-key");
                            let mut text = ui.data_mut(|d| {
                                d.get_temp::<String>(rename_id)
                                    .unwrap_or_else(|| key.clone())
                            });
                            ui.add(egui::TextEdit::singleline(&mut text).desired_width(130.0));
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
                            }
                            ui.data_mut(|d| d.insert_temp(rename_id, text));
                            if ui.small_button("Remove").clicked() {
                                remove = Some(key.clone());
                            }
                        });
                        changed |= ui
                            .indent("entry", |ui| {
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
                            .inner;
                    });
                    ui.separator();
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
                ui.horizontal(|ui| {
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
