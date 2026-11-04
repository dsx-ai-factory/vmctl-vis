// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Content renderers are independent of their workspace placement.
use super::workspace::Panel;
use super::{App, Palette, ResourceKind, RichText, egui, live, manifest, resources};
use std::sync::Arc;
use vmctl_vis_core::Topology;

impl App {
    pub(super) fn sync_workspace(&mut self) {
        if let Some(panel) = self.live.requested_panel.take() {
            self.workspace.open(panel);
        }
    }

    pub(super) fn panel_content(
        &mut self,
        ui: &mut egui::Ui,
        panel: &Panel,
        t: &mut Arc<Topology>,
        live_state: &live::State,
    ) {
        profiling::scope!("editor.panel_content");
        self.runtime_topology.apply(t, &live_state.resources);
        self.graph.prepare_topology(t);
        let client = self.launcher.client();
        match panel {
            Panel::Resources => self.resources_panel(ui, t, live_state),
            Panel::Properties => {
                egui::ScrollArea::vertical()
                    .id_salt(self.selected.clone())
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.properties(ui, t));
            }
            Panel::Topology => self.topology_panel(ui, t, live_state),
            Panel::Yaml => {
                self.topology_cache.yaml(&self.doc).show(ui);
            }
            Panel::Activity => self.live.activity(ui, live_state),
            Panel::Network => self.live.network.show(
                ui,
                &client,
                live_state.stack.as_ref(),
                live_state.fresh,
                &mut self.graph.traffic_color_mode,
                &self.graph.vni_colors,
            ),
            Panel::Terminals => {
                self.live
                    .terminal
                    .show(ui, &client, live_state.stack.as_ref(), live_state.fresh)
            }
        }
    }

    fn resources_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &mut Arc<Topology>,
        live_state: &live::State,
    ) {
        profiling::scope!("editor.resources_panel");
        ui.add_space(10.0);
        ui.strong("Resources");
        ui.menu_button("+ Add resource", |ui| {
            for kind in ResourceKind::ALL {
                if ui.button(kind.label()).clicked() {
                    match self.doc.create(kind) {
                        Ok(id) => {
                            *t = Arc::new(manifest::topology(&self.doc));
                            self.select(Some(id), t);
                            self.graph.fit = true;
                            self.status = "Created resource".into();
                            self.status_error = false;
                        }
                        Err(e) => self.report(Err(e), ""),
                    }
                    ui.close();
                }
            }
        });
        if ui
            .add_sized(
                [ui.available_width(), 30.0],
                egui::Button::selectable(
                    self.selected.is_none() && self.graph.selected.is_none(),
                    (),
                )
                .left_text("Stack settings")
                .stroke(egui::Stroke::NONE)
                .truncate(),
            )
            .clicked()
        {
            self.select(None, t);
        }
        ui.separator();
        let mut ids = self.doc.resources();
        ids.extend(
            live_state
                .resources
                .iter()
                .filter(|(_, live)| !live.in_draft)
                .map(|(id, _)| id.clone()),
        );
        if let Some(id) = resources::show(
            ui,
            &ids,
            self.selected.as_ref(),
            &mut self.sidebar_reveal,
            &mut self.graph,
            t,
        ) {
            self.select(Some(id), t);
            self.open_selected_vm_shell(ui.ctx(), live_state);
        }
    }

    fn topology_panel(&mut self, ui: &mut egui::Ui, t: &Arc<Topology>, live_state: &live::State) {
        profiling::scope!("editor.topology_panel");
        let colors = Palette::of(ui);
        // Layout priority uses all NICs, including those on hidden networks.
        if !self
            .topology_metrics
            .as_ref()
            .is_some_and(|(source, _)| Arc::ptr_eq(source, t))
        {
            self.topology_metrics = Some((Arc::clone(t), t.nic_counts()));
        }
        let nic_counts = &self.topology_metrics.as_ref().unwrap().1;
        let mut visible = self.graph.cached_visible_topology_shared(t);
        ui.horizontal_wrapped(|ui| {
            // ComboBox nests a horizontal row; give it the full padded button height.
            let button_height = ui
                .text_style_height(&egui::TextStyle::Button)
                .max(ui.spacing().icon_width)
                + 2.0 * ui.spacing().button_padding.y;
            ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.max(button_height);
            if ui.button("Fit").clicked() {
                self.graph.fit = true;
            }
            if ui.button("Layout").clicked() {
                self.graph.reset();
            }
            self.graph.controls(ui, &visible, nic_counts);
            if ui
                .add_enabled(
                    self.diagram_pending.is_none(),
                    egui::Button::new("Export diagram…"),
                )
                .clicked()
            {
                self.diagram_open = true;
            }
            self.graph.layout_control(ui);
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Highlight resources...")
                    .desired_width(210.0),
            );
            if self.graph.focus_set_control(ui, t) {
                visible = self.graph.cached_visible_topology_shared(t);
            }
            ui.label(
                RichText::new(format!(
                    "{} resources · {} connections",
                    visible.nodes.len(),
                    visible.edges.len()
                ))
                .small()
                .color(colors.muted),
            );
        });
        let previous = self.graph.selected.clone();
        let selection_clicked = self.graph.show(ui, &visible, nic_counts, &self.filter);
        if selection_clicked || previous != self.graph.selected {
            self.selected = self
                .graph
                .selected_resource(&visible, self.selected.as_ref());
            self.sidebar_reveal = self.selected.clone();
            self.open_selected_vm_shell(ui.ctx(), live_state);
            self.rename = self
                .selected
                .as_ref()
                .map(|r| r.name.clone())
                .unwrap_or_default();
            self.property_filter.clear();
            ui.ctx().request_repaint();
        }
    }
}
