// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared panel identity and docking policy. Panels own content; this module owns placement.
use eframe::egui;
use egui_dock::{DockArea, DockState, NodeIndex, NodePath, OverlayType, TabViewer};
use serde::{Deserialize, Serialize};

const STORAGE_KEY: &str = "workspace_layout_v1";

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum Panel {
    Resources,
    Properties,
    Topology,
    Yaml,
    Activity,
    Terminals,
    Network,
}

impl Panel {
    pub const TOOLS: [Self; 7] = [
        Self::Resources,
        Self::Properties,
        Self::Topology,
        Self::Yaml,
        Self::Activity,
        Self::Terminals,
        Self::Network,
    ];

    pub fn title(&self) -> String {
        match self {
            Self::Resources => "Resources",
            Self::Properties => "Properties",
            Self::Topology => "Topology",
            Self::Yaml => "YAML preview",
            Self::Activity => "Activity",
            Self::Terminals => "Terminal",
            Self::Network => "Network",
        }
        .into()
    }
}

pub(super) struct Workspace {
    dock: DockState<Panel>,
    maximized: Option<Panel>,
}

impl Default for Workspace {
    fn default() -> Self {
        let mut dock = DockState::new(vec![Panel::Topology, Panel::Yaml]);
        let tree = dock.main_surface_mut();
        let [center, _] = tree.split_left(NodeIndex::root(), 0.20, vec![Panel::Resources]);
        let [center, _] = tree.split_right(center, 0.67, vec![Panel::Properties]);
        tree.split_below(
            center,
            0.72,
            vec![Panel::Activity, Panel::Terminals, Panel::Network],
        );
        Self {
            dock,
            maximized: None,
        }
    }
}

impl Workspace {
    #[cfg(any(not(target_arch = "wasm32"), test))]
    pub fn scenario(bottom_height: f32) -> Self {
        let mut dock = DockState::new(vec![Panel::Topology, Panel::Yaml]);
        dock.main_surface_mut().split_below(
            NodeIndex::root(),
            1.0 - bottom_height,
            vec![Panel::Terminals, Panel::Activity, Panel::Network],
        );
        Self {
            dock,
            maximized: None,
        }
    }

    pub fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(mut dock) =
            storage.and_then(|s| eframe::get_value::<DockState<Panel>>(s, STORAGE_KEY))
        else {
            return Self::default();
        };
        for (_, leaf) in dock.iter_leaves_mut() {
            leaf.active.0 = leaf.active.0.min(leaf.tabs.len().saturating_sub(1));
        }
        Self {
            dock,
            maximized: None,
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.dock);
    }

    pub fn open(&mut self, panel: Panel) {
        if self.maximized.as_ref().is_some_and(|p| p != &panel) {
            self.maximized = None;
        }
        if self.dock.find_tab(&panel).is_none() {
            let anchor = match panel {
                Panel::Activity | Panel::Terminals | Panel::Network => Panel::Activity,
                _ => Panel::Topology,
            };
            if let Some(path) = self.dock.find_tab(&anchor) {
                match panel {
                    Panel::Resources => {
                        self.dock[path.surface].split_left(path.node, 0.20, vec![panel.clone()]);
                    }
                    Panel::Properties => {
                        self.dock[path.surface].split_right(path.node, 0.74, vec![panel.clone()]);
                    }
                    _ => {
                        self.dock.set_focused_node_and_surface(path.node_path());
                        self.dock.push_to_focused_leaf(panel.clone());
                    }
                }
            } else {
                self.dock
                    .main_surface_mut()
                    .push_to_first_leaf(panel.clone());
            }
        }
        if let Some(path) = self.dock.find_tab(&panel) {
            let _ = self.dock.set_active_tab(path);
            self.dock.set_focused_node_and_surface(path.node_path());
            if let Ok(leaf) = self.dock.leaf_mut(path.node_path()) {
                leaf.collapsed = false;
            }
        }
    }

    pub fn close(&mut self, panel: Panel) {
        if self.maximized.as_ref() == Some(&panel) {
            self.maximized = None;
        }
        if let Some(path) = self.dock.find_tab(&panel) {
            self.dock.remove_tab(path);
        }
    }

    pub fn maximize(&mut self, panel: Panel) {
        self.open(panel.clone());
        self.maximized = Some(panel);
    }

    pub fn restore_layout(&mut self) {
        self.maximized = None;
    }

    pub fn menu_contents(&mut self, ui: &mut egui::Ui) {
        for panel in Panel::TOOLS {
            if ui.button(panel.title()).clicked() {
                self.open(panel);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Reset layout").clicked() {
            *self = Self::default();
            ui.close();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, mut content: impl FnMut(&mut egui::Ui, &Panel)) {
        if let Some(panel) = self.maximized.clone() {
            egui::Frame::NONE
                .fill(ui.visuals().panel_fill)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.horizontal(|ui| {
                        ui.strong(panel.title());
                        if ui.button("Restore layout").clicked() {
                            self.restore_layout();
                        }
                    });
                    ui.separator();
                    panel_content(ui, &panel, &mut content);
                });
            return;
        }
        if self.dock.iter_all_tabs().next().is_none() {
            ui.centered_and_justified(|ui| {
                ui.label("No panels open");
            });
            return;
        }
        let mut style = egui_dock::Style::from_egui(ui.style());
        style.overlay.overlay_type = OverlayType::Widgets;
        style.tab_bar.height = 30.0;
        style.tab.tab_body.inner_margin = egui::Margin::same(8);
        style.separator.width = 5.0;
        let bounds = ui.max_rect();
        DockArea::new(&mut self.dock)
            .id(egui::Id::new("editor_workspace"))
            .style(style)
            .window_bounds(bounds)
            .show_leaf_collapse_buttons(false)
            .show_leaf_close_all_buttons(false)
            .show_inside(
                ui,
                &mut Viewer {
                    content: &mut content,
                    maximized: &mut self.maximized,
                },
            );
    }
}

struct Viewer<'a, F> {
    content: &'a mut F,
    maximized: &'a mut Option<Panel>,
}

fn panel_content(
    ui: &mut egui::Ui,
    panel: &Panel,
    content: &mut impl FnMut(&mut egui::Ui, &Panel),
) {
    // Keep widget state (scroll, collapsed sections, text edits) when docking or maximizing.
    ui.scope_builder(
        egui::UiBuilder::new().id(egui::Id::new(("panel_content", panel))),
        |ui| {
            content(ui, panel);
        },
    );
}

impl<F: FnMut(&mut egui::Ui, &Panel)> TabViewer for Viewer<'_, F> {
    type Tab = Panel;

    fn id(&mut self, tab: &mut Panel) -> egui::Id {
        egui::Id::new(tab)
    }
    fn title(&mut self, tab: &mut Panel) -> egui::WidgetText {
        tab.title().into()
    }
    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Panel) {
        panel_content(ui, tab, self.content);
    }
    fn scroll_bars(&self, _: &Panel) -> [bool; 2] {
        [false, false]
    }
    fn on_tab_button(&mut self, tab: &mut Panel, response: &egui::Response) {
        if response.double_clicked() {
            *self.maximized = Some(tab.clone());
        }
    }
    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Panel, _: NodePath) {
        if ui.button("Maximize panel").clicked() {
            *self.maximized = Some(tab.clone());
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_dock::{Split, TabInsert};

    #[derive(Default)]
    struct Storage(std::collections::HashMap<String, String>);
    impl eframe::Storage for Storage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn default_geometry_and_maximize_preserve_panel_identity_and_layout() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::default();
        let frame = |workspace: &mut Workspace| {
            let mut ids = std::collections::HashMap::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1500., 900.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    workspace.show(ui, |ui, panel| {
                        ids.insert(panel.clone(), ui.id());
                    });
                },
            );
            output.textures_delta.clear();
            ids
        };
        frame(&mut workspace);
        let ids = frame(&mut workspace);
        let rect = |workspace: &Workspace, panel| {
            let path = workspace.dock.find_tab(&panel).unwrap();
            workspace.dock.leaf(path.node_path()).unwrap().rect
        };
        let topology = rect(&workspace, Panel::Topology);
        let resources = rect(&workspace, Panel::Resources);
        assert!((280.0..320.0).contains(&resources.width()));
        assert!(topology.width() > 750.0);
        assert!(rect(&workspace, Panel::Properties).left() > topology.right());
        assert!(rect(&workspace, Panel::Activity).top() > topology.bottom());
        workspace.maximize(Panel::Topology);
        let maximized_ids = frame(&mut workspace);
        assert_eq!(maximized_ids.len(), 1);
        assert_eq!(ids[&Panel::Topology], maximized_ids[&Panel::Topology]);
        workspace.restore_layout();
        frame(&mut workspace);
        assert_eq!(rect(&workspace, Panel::Topology), topology);
    }

    #[test]
    fn split_panels_reopen_in_place_and_rejoin_without_duplicates() {
        let mut workspace = Workspace::default();
        let app = Panel::Terminals;
        let worker = Panel::Network;
        workspace.open(app.clone());
        workspace.open(worker.clone());
        let app_path = workspace.dock.find_tab(&app).unwrap();
        let worker_path = workspace.dock.find_tab(&worker).unwrap();
        workspace.dock.move_tab(
            worker_path,
            (app_path.node_path(), TabInsert::Split(Split::Right)),
        );
        let worker_path = workspace.dock.find_tab(&worker).unwrap();
        let app_path = workspace.dock.find_tab(&app).unwrap();
        assert_ne!(app_path.node, worker_path.node);
        workspace.open(worker.clone());
        assert_eq!(workspace.dock.find_tab(&worker), Some(worker_path));
        assert_eq!(
            workspace
                .dock
                .iter_all_tabs()
                .filter(|(_, p)| p == &&worker)
                .count(),
            1
        );
        workspace
            .dock
            .move_tab(worker_path, (app_path.node_path(), TabInsert::Append));
        assert_eq!(
            workspace.dock.find_tab(&app).unwrap().node,
            workspace.dock.find_tab(&worker).unwrap().node
        );
    }

    #[test]
    fn layout_round_trips_without_persisting_maximize() {
        let mut workspace = Workspace::default();
        let path = workspace.dock.find_tab(&Panel::Network).unwrap();
        let target = workspace.dock.find_tab(&Panel::Topology).unwrap();
        workspace
            .dock
            .move_tab(path, (target.node_path(), TabInsert::Split(Split::Right)));
        workspace.open(Panel::Terminals);
        workspace.maximized = Some(Panel::Network);
        let mut storage = Storage::default();
        workspace.save(&mut storage);
        let restored = Workspace::restore(Some(&storage));
        assert!(restored.maximized.is_none());
        let saved: DockState<Panel> = eframe::get_value(&storage, STORAGE_KEY).unwrap();
        assert!(
            saved
                .iter_leaves()
                .all(|(_, leaf)| leaf.active.0 < leaf.tabs.len())
        );
        assert_eq!(restored.dock.iter_all_tabs().count(), Panel::TOOLS.len());
        assert_ne!(
            restored.dock.find_tab(&Panel::Network).unwrap().node,
            restored.dock.find_tab(&Panel::Activity).unwrap().node
        );
        assert_ne!(
            restored.dock.find_tab(&Panel::Network).unwrap().node,
            restored.dock.find_tab(&Panel::Topology).unwrap().node
        );
    }

    #[test]
    fn all_panels_can_reopen_after_being_hidden() {
        let mut workspace = Workspace::default();
        while let Some(path) = workspace.dock.find_tab_from(|_| true) {
            workspace.dock.remove_tab(path);
        }
        for panel in Panel::TOOLS {
            workspace.open(panel);
        }
        assert_eq!(workspace.dock.iter_all_tabs().count(), Panel::TOOLS.len());
    }

    #[test]
    fn scenario_panels_start_closed_and_property_changes_preserve_terminal_height() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::scenario(0.42);
        let frame = |workspace: &mut Workspace| {
            let mut rects = std::collections::HashMap::new();
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1600., 1000.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        workspace.show(ui, |ui, panel| {
                            rects.insert(panel.clone(), ui.max_rect());
                        })
                    },
                );
                output.textures_delta.clear();
            }
            rects
        };
        let before = frame(&mut workspace);
        assert!(!before.contains_key(&Panel::Resources));
        assert!(!before.contains_key(&Panel::Properties));
        assert!(before[&Panel::Topology].width() > 1500.);
        assert!(before[&Panel::Terminals].height() > 350.);
        workspace.open(Panel::Properties);
        let during = frame(&mut workspace);
        assert!(during[&Panel::Properties].left() > during[&Panel::Topology].right());
        assert_eq!(during[&Panel::Terminals], before[&Panel::Terminals]);
        workspace.close(Panel::Properties);
        let after = frame(&mut workspace);
        assert_eq!(after[&Panel::Topology], before[&Panel::Topology]);
        assert_eq!(after[&Panel::Terminals], before[&Panel::Terminals]);
    }
}
