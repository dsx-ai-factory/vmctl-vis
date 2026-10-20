use super::*;
use regex::Regex;

#[derive(Clone, Default)]
pub(super) struct NameFilter {
    pattern: String,
    regex: Option<Regex>,
    error: Option<String>,
    // Explicit Show/selection actions follow the existing resource controls.
    // Editing the filter starts a new set of matches without these exceptions.
    shown: BTreeSet<ResourceId>,
}

impl NameFilter {
    fn matches(&self, name: &str) -> bool {
        self.regex
            .as_ref()
            .is_some_and(|regex| regex.is_match(name))
    }

    pub(super) fn active(&self) -> bool {
        self.regex.is_some()
    }

    pub(super) fn hides_resource(&self, id: &ResourceId) -> bool {
        self.matches(&id.name) && !self.shown.contains(id)
    }

    pub(super) fn hides_node(&self, node: &Node) -> bool {
        self.matches(&node.name) && !node.resources.iter().any(|id| self.shown.contains(id))
    }

    pub(super) fn set_visible(&mut self, id: &ResourceId, visible: bool) -> bool {
        if visible && self.active() {
            let hidden = self.hides_resource(id);
            self.shown.insert(id.clone());
            hidden
        } else {
            self.shown.remove(id)
        }
    }

    pub(super) fn remap_resource(&mut self, old: &ResourceId, new: &ResourceId) {
        if self.shown.remove(old) {
            self.shown.insert(new.clone());
        }
    }
}

impl Graph {
    pub(crate) fn set_resource_visible(&mut self, id: &ResourceId, visible: bool, t: &Topology) {
        let before = self.resource_visible(id, t);
        self.set_visible(id, visible);
        if before != self.resource_visible(id, t) {
            self.reflow_visibility();
        }
    }

    pub(crate) fn resource_visible(&self, id: &ResourceId, t: &Topology) -> bool {
        self.is_visible(id)
            && (!self.name_filter.active()
                || !t.nodes.iter().any(|node| {
                    !matches!(
                        node.kind,
                        NodeKind::Interface | NodeKind::Egress | NodeKind::Missing
                    ) && node.resources.contains(id)
                        && self.name_filter.hides_node(node)
                }))
    }

    pub(super) fn set_name_filter(&mut self, pattern: String) {
        self.name_filter.pattern = pattern;
        let regex = if self.name_filter.pattern.is_empty() {
            Ok(None)
        } else {
            Regex::new(&self.name_filter.pattern).map(Some)
        };
        match regex {
            Ok(regex) => {
                self.name_filter.regex = regex;
                self.name_filter.error = None;
                self.name_filter.shown.clear();
                self.reflow_visibility();
            }
            Err(error) => {
                // Preserve the last valid filter while an expression is incomplete.
                self.name_filter.error = Some(
                    error
                        .to_string()
                        .lines()
                        .last()
                        .unwrap_or("Invalid regex")
                        .trim_start_matches("error: ")
                        .to_owned(),
                );
            }
        }
    }

    pub(crate) fn name_filter_control(&mut self, ui: &mut egui::Ui, t: &Topology) -> bool {
        let active = self.name_filter.active();
        let count = t
            .nodes
            .iter()
            .filter(|node| {
                self.name_filter.hides_node(node)
                    || (!node.resources.is_empty()
                        && node
                            .resources
                            .iter()
                            .all(|id| self.name_filter.hides_resource(id)))
            })
            .count();
        let label = if active {
            format!("Hide nodes · {count}")
        } else {
            "Hide nodes".into()
        };
        let colors = Palette::of(ui);
        let mut button = egui::Button::selectable(active, label);
        if self.name_filter.error.is_some() {
            button = button.stroke(Stroke::new(1.0, colors.warning));
        }
        let response = ui.add(button);
        let mut changed = false;
        egui::Popup::from_toggle_button_response(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(260.0);
                ui.label("Name regex");
                let mut pattern = self.name_filter.pattern.clone();
                let input = ui.add(
                    egui::TextEdit::singleline(&mut pattern)
                        .id_salt("hide_node_names")
                        .font(egui::TextStyle::Monospace)
                        .hint_text("bmc")
                        .desired_width(f32::INFINITY),
                );
                if response.clicked() {
                    input.request_focus();
                }
                if input.changed() {
                    self.set_name_filter(pattern);
                    changed = true;
                }
                if let Some(error) = &self.name_filter.error {
                    ui.colored_label(colors.warning, format!("Invalid regex: {error}"));
                }
                if ui
                    .add_enabled(
                        !self.name_filter.pattern.is_empty(),
                        egui::Button::new("Clear"),
                    )
                    .clicked()
                {
                    self.set_name_filter(String::new());
                    changed = true;
                    input.request_focus();
                }
            });
        changed
    }
}
