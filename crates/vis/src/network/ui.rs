//! Capture controls and a scrollable per-network summary.
use super::*;
use eframe::egui::RichText;
use std::collections::BTreeSet;

impl Network {
    fn capture_controls(
        &mut self,
        ui: &mut egui::Ui,
        client: &Client,
        stack: Option<&Stack>,
        fresh: bool,
        color_mode: &mut TrafficColorMode,
    ) {
        let colors = Palette::of(ui);
        let wide = ui.available_width() >= 620.;
        ui.horizontal(|ui| {
            let busy = matches!(self.pending, Some((_, Request::Start | Request::Stop, _)));
            if let Some((client, id)) = &self.capture {
                if ui
                    .add_enabled(!busy, egui::Button::new("Stop capture"))
                    .clicked()
                {
                    // A pending read can be discarded; it has no server-side effect.
                    self.pending = Some((
                        client.clone(),
                        Request::Stop,
                        client.request_with(
                            ui.ctx(),
                            &format!("/network/{id}/close"),
                            Some(serde_json::json!({})),
                            |bytes| Request::Stop.decode(bytes),
                        ),
                    ));
                }
            } else if ui
                .add_enabled(
                    fresh && stack.is_some() && self.pending.is_none(),
                    egui::Button::new("Start capture"),
                )
                .clicked()
            {
                self.pending = Some((
                    client.clone(),
                    Request::Start,
                    client.request_with(
                        ui.ctx(),
                        &format!("/stacks/{}/network", stack.unwrap().id),
                        Some(serde_json::json!({})),
                        |bytes| Request::Start.decode(bytes),
                    ),
                ));
            }
            if busy {
                ui.spinner();
            } else if let Some(s) = &self.snapshot {
                let capturing = s.links.iter().filter(|l| l.state == "capturing").count();
                let stale = ui.input(|i| i.time) - self.received > 3. || !self.error.is_empty();
                let label = if self.capture.is_none() {
                    "Stopped"
                } else if stale {
                    "Stale"
                } else if capturing == 0 {
                    "No capture"
                } else if capturing < s.links.len() {
                    "Partial"
                } else {
                    "Live"
                };
                ui.colored_label(
                    if label == "Live" {
                        colors.green
                    } else {
                        colors.warning
                    },
                    label,
                );
                if wide {
                    ui.weak(format!("{capturing}/{} interfaces", s.links.len()));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if wide {
                    traffic_color_control(ui, color_mode);
                } else {
                    ui.menu_button("Display", |ui| {
                        traffic_color_control(ui, color_mode);
                    });
                }
            });
        });
    }

    fn filter_controls(&mut self, ui: &mut egui::Ui) {
        // Switch complete groups at a breakpoint instead of wrapping individual
        // widgets. A dock resize must not scatter fields across unrelated rows.
        let wide = ui.available_width() >= 760.;
        ui.horizontal(|ui| {
            let search_width = (ui.available_width() - if wide { 500. } else { 100. }).max(80.);
            ui.add_sized(
                [search_width, 26.],
                egui::TextEdit::singleline(&mut self.filter.search)
                    .margin(egui::Margin::symmetric(6, 5))
                    .hint_text("Search traffic…"),
            );
            if wide {
                self.network_filter(ui);
                self.protocol_filter(ui);
                vni_filter(ui, &mut self.filter.vni);
                ui.checkbox(&mut self.filter.include_related, "Related traffic");
                if ui
                    .add_enabled(self.filter != Filter::default(), egui::Button::new("Reset"))
                    .clicked()
                {
                    self.filter = Filter::default();
                }
            } else {
                let count = [
                    !self.filter.network.is_empty(),
                    !self.filter.protocol.is_empty(),
                    !self.filter.vni.is_empty(),
                    self.filter.include_related,
                ]
                .into_iter()
                .filter(|v| *v)
                .count();
                let title = if count == 0 {
                    "Filters".into()
                } else {
                    format!("Filters ({count})")
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(title, |ui| {
                        egui::Grid::new("traffic_filters")
                            .spacing([12., 6.])
                            .show(ui, |ui| {
                                ui.label("Network");
                                self.network_filter(ui);
                                ui.end_row();
                                ui.label("Protocol");
                                self.protocol_filter(ui);
                                ui.end_row();
                                ui.label("VNI");
                                vni_filter(ui, &mut self.filter.vni);
                                ui.end_row();
                            });
                        ui.checkbox(&mut self.filter.include_related, "Related traffic");
                        if ui
                            .add_enabled(
                                self.filter != Filter::default(),
                                egui::Button::new("Reset filters"),
                            )
                            .clicked()
                        {
                            self.filter = Filter::default();
                        }
                    });
                });
            }
        });
    }

    fn network_filter(&mut self, ui: &mut egui::Ui) {
        let networks: BTreeSet<_> = self
            .snapshot
            .iter()
            .flat_map(|s| s.links.iter().map(|l| l.network.as_str()))
            .collect();
        egui::ComboBox::from_id_salt("traffic_network_filter")
            .selected_text(if self.filter.network.is_empty() {
                "All networks"
            } else {
                &self.filter.network
            })
            .width(128.)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.filter.network, String::new(), "All networks");
                for n in networks {
                    ui.selectable_value(&mut self.filter.network, n.into(), n);
                }
            });
    }

    fn protocol_filter(&mut self, ui: &mut egui::Ui) {
        let protocols: BTreeSet<_> = self
            .snapshot
            .iter()
            .flat_map(|s| s.flows.iter().map(|f| f.protocol.as_str()))
            .collect();
        egui::ComboBox::from_id_salt("traffic_protocol_filter")
            .selected_text(if self.filter.protocol.is_empty() {
                "All protocols"
            } else {
                &self.filter.protocol
            })
            .width(112.)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.filter.protocol, String::new(), "All protocols");
                for n in protocols {
                    ui.selectable_value(&mut self.filter.protocol, n.into(), n);
                }
            });
    }

    fn coverage(&mut self, ui: &mut egui::Ui, vni_colors: &VniColors) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let colors = Palette::of(ui);
        egui::Frame::new()
            .fill(colors.canvas)
            .corner_radius(4)
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::both()
                    .id_salt("capture_coverage")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("capture_interfaces")
                            .spacing([14., 4.])
                            .show(ui, |ui| {
                                for title in
                                    ["Network", "Interface", "State", "Packets", "Bytes", "VNIs"]
                                {
                                    ui.weak(title);
                                }
                                ui.end_row();
                                for link in &snapshot.links {
                                    if ui
                                        .selectable_label(
                                            self.filter.network == link.network,
                                            &link.network,
                                        )
                                        .clicked()
                                    {
                                        self.filter.network = link.network.clone();
                                    }
                                    ui.monospace(&link.interface);
                                    let state = if self.capture.is_none() {
                                        "stopped"
                                    } else {
                                        &link.state
                                    };
                                    ui.colored_label(
                                        if state == "capturing" {
                                            colors.green
                                        } else {
                                            colors.warning
                                        },
                                        state,
                                    )
                                    .on_hover_text(&link.detail);
                                    ui.monospace(link.packets.to_string())
                                        .on_hover_text(format!(
                                            "{} undecoded frames",
                                            link.undecoded
                                        ));
                                    ui.monospace(link.bytes.to_string());
                                    ui.horizontal(|ui| {
                                        if link.vnis.is_empty() {
                                            ui.weak("—");
                                        }
                                        for v in &link.vnis {
                                            if ui
                                                .selectable_label(
                                                    self.filter.vni == v.vni.to_string(),
                                                    RichText::new(v.vni.to_string())
                                                        .color(vni_colors.color(colors, v.vni)),
                                                )
                                                .clicked()
                                            {
                                                self.filter.vni = v.vni.to_string();
                                            }
                                        }
                                    });
                                    ui.end_row();
                                    if link.state == "error" || link.state == "unavailable" {
                                        ui.colored_label(colors.warning, &link.detail);
                                        ui.end_row();
                                    }
                                }
                            });
                    });
            });
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        client: &Client,
        stack: Option<&Stack>,
        fresh: bool,
        color_mode: &mut TrafficColorMode,
        vni_colors: &VniColors,
    ) {
        profiling::scope!("network.show");
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 26.;
            ui.spacing_mut().button_padding = egui::vec2(8., 4.);
            ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
            let colors = Palette::of(ui);
            self.capture_controls(ui, client, stack, fresh, color_mode);
            if !self.error.is_empty() {
                ui.colored_label(colors.red, &self.error);
            }
            self.filter_controls(ui);
            if self.snapshot.is_some() {
                self.coverage(ui, vni_colors);
            } else {
                ui.centered_and_justified(|ui| {
                    ui.weak(if stack.is_none() {
                        "No stack connected"
                    } else {
                        "No capture"
                    });
                });
            }
        });
    }
}

fn vni_filter(ui: &mut egui::Ui, vni: &mut String) {
    ui.add_sized(
        [76., 26.],
        egui::TextEdit::singleline(vni)
            .margin(egui::Margin::symmetric(6, 5))
            .hint_text("VNI"),
    );
}

fn traffic_color_control(ui: &mut egui::Ui, color_mode: &mut TrafficColorMode) {
    ui.allocate_ui_with_layout(
        egui::vec2(170., 26.),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.weak("Pulse color");
            egui::ComboBox::from_id_salt("traffic_color")
                .width(94.)
                .selected_text(match color_mode {
                    TrafficColorMode::Network => "Network",
                    TrafficColorMode::Vni => "VNI",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(color_mode, TrafficColorMode::Network, "Network");
                    ui.selectable_value(color_mode, TrafficColorMode::Vni, "VNI");
                });
        },
    );
}
