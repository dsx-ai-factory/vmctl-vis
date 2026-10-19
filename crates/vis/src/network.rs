//! Live capture controls and searchable stack-wide traffic. View filters never
//! change what the backend captures, and Terminal can stay open during capture.
mod colors;
mod related;
mod traffic;
use super::{
    Palette,
    client::{Client, Reply},
    graph::TrafficColorMode,
};
pub(super) use colors::VniColors;
use eframe::egui::{self, RichText};
pub(crate) use related::RelatedVni;
use related::{FlowExport, RelatedTraffic};
use std::{collections::BTreeSet, sync::mpsc::Receiver, time::Duration};
pub(crate) use traffic::TrafficRate;
use vmctl_viz_api::{NetworkCapture, NetworkEndpoint, NetworkFlow, NetworkSnapshot, Stack};

#[derive(Default)]
pub(super) struct Network {
    capture: Option<(Client, String)>,
    pending: Option<(Client, Request, Receiver<Reply<NetworkReply>>)>,
    abandoned: Vec<(Client, Receiver<Reply<NetworkReply>>)>,
    snapshot: Option<NetworkSnapshot>,
    frozen: Option<NetworkSnapshot>,
    revision: u64,
    frozen_revision: u64,
    log: FilteredLog,
    next_poll: f64,
    received: f64,
    error: String,
    filter: Filter,
    cleared: u64,
    selected: Option<u64>,
    show_links: bool,
    traffic: traffic::TrafficMeter,
}
#[derive(Clone, Copy)]
enum Request {
    Start,
    Poll,
    Stop,
}
enum NetworkReply {
    Started(NetworkCapture),
    Snapshot(NetworkSnapshot),
    Stopped,
}
impl Request {
    fn decode(self, bytes: &[u8]) -> Reply<NetworkReply> {
        // Decode the large snapshot directly, on the fetch callback. Building
        // a generic JSON tree and then consuming it on the UI thread doubled
        // allocation and made each poll an expensive animation frame.
        match self {
            Self::Start => serde_json::from_slice(bytes).map(NetworkReply::Started),
            Self::Poll => serde_json::from_slice(bytes).map(NetworkReply::Snapshot),
            Self::Stop => {
                serde_json::from_slice::<serde_json::Value>(bytes).map(|_| NetworkReply::Stopped)
            }
        }
        .map_err(|e| e.to_string())
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
struct Filter {
    search: String,
    network: String,
    protocol: String,
    vni: String,
    include_related: bool,
}

/// Indices into one immutable snapshot, in newest-first order. Animation frames
/// reuse the result; capture, pause/resume, clearing, and filter edits select a
/// different key. This never changes capture or the graph's current rates.
#[derive(Default)]
struct FilteredLog {
    key: Option<(u64, Filter, u64)>,
    rows: Vec<usize>,
    retained: usize,
    related: RelatedTraffic,
}
impl FilteredLog {
    fn update(
        &mut self,
        snapshot: &NetworkSnapshot,
        revision: u64,
        filter: &Filter,
        cleared: u64,
    ) -> bool {
        if self
            .key
            .as_ref()
            .is_some_and(|(r, f, c)| *r == revision && f == filter && *c == cleared)
        {
            return false;
        }
        profiling::scope!("network.filter_log");
        if self.key.as_ref().is_none_or(|(r, _, _)| *r != revision) {
            self.related = RelatedTraffic::new(snapshot);
        }
        self.rows.clear();
        self.retained = 0;
        for (index, flow) in snapshot.flows.iter().enumerate().rev() {
            if flow.id > cleared {
                self.retained += 1;
                if filter.matches(flow, self.related.get(flow.id)) {
                    self.rows.push(index);
                }
            }
        }
        self.key = Some((revision, filter.clone(), cleared));
        true
    }
}
impl Filter {
    fn relation(&self, f: &NetworkFlow, related: Option<RelatedVni>) -> Option<RelatedVni> {
        related.filter(|_| self.include_related && f.vni.is_none())
    }

    fn export<'a>(&self, flow: &'a NetworkFlow, related: Option<RelatedVni>) -> FlowExport<'a> {
        FlowExport {
            flow,
            related_vni: self.relation(flow, related),
        }
    }

    fn matches(&self, f: &NetworkFlow, related: Option<RelatedVni>) -> bool {
        let related = self.relation(f, related);
        let vni = f.vni.or(related.map(|r| r.vni));
        if !self.network.is_empty() && f.network != self.network {
            return false;
        }
        if !self.protocol.is_empty() && f.protocol != self.protocol {
            return false;
        }
        if !self.vni.is_empty() && vni.map(|v| v.to_string()).as_deref() != Some(self.vni.trim()) {
            return false;
        }
        if self.search.trim().is_empty() {
            return true;
        }
        let text = format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            f.network,
            f.protocol,
            f.vni
                .map(|v| v.to_string())
                .unwrap_or_else(|| "untagged".into()),
            f.source.vm.as_deref().unwrap_or(""),
            f.destination.vm.as_deref().unwrap_or(""),
            f.source.ip.as_deref().unwrap_or(""),
            f.destination.ip.as_deref().unwrap_or(""),
            f.source.mac,
            f.destination.mac,
            f.source.port.map(|v| v.to_string()).unwrap_or_default(),
            f.destination
                .port
                .map(|v| v.to_string())
                .unwrap_or_default(),
            f.outer_source.as_deref().unwrap_or(""),
            f.outer_destination.as_deref().unwrap_or(""),
            if f.vni.is_some() { "VXLAN" } else { "plain" },
            related
                .map(|r| format!("related {}", r.vni))
                .unwrap_or_default()
        )
        .to_lowercase();
        self.search
            .to_lowercase()
            .split_whitespace()
            .all(|term| text.contains(term))
    }
}
impl Network {
    pub fn reset(&mut self, ctx: &egui::Context) {
        if let Some((client, id)) = self.capture.take() {
            client.request(
                ctx,
                &format!("/network/{id}/close"),
                Some(serde_json::json!({})),
            );
        }
        let mut abandoned = std::mem::take(&mut self.abandoned);
        if let Some((client, Request::Start, rx)) = self.pending.take() {
            abandoned.push((client, rx));
        }
        *self = Self {
            abandoned,
            ..Self::default()
        };
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        profiling::scope!("network.tick");
        self.abandoned.retain(|(client, rx)| match rx.try_recv() {
            Ok(Ok(value)) => {
                if let NetworkReply::Started(session) = value {
                    client.request(
                        ctx,
                        &format!("/network/{}/close", session.id),
                        Some(serde_json::json!({})),
                    );
                }
                false
            }
            Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
        });
        let time = ctx.input(|i| i.time);
        if let Some(reply) = self
            .pending
            .as_ref()
            .and_then(|(_, _, rx)| rx.try_recv().ok())
        {
            let (client, _, _) = self.pending.take().unwrap();
            let result = reply.map(|value| match value {
                NetworkReply::Started(s) => {
                    self.capture = Some((client, s.id));
                    self.snapshot = None;
                    self.log = Default::default();
                    self.traffic = Default::default();
                    self.frozen = None;
                    self.cleared = 0;
                    self.selected = None;
                    self.next_poll = 0.;
                }
                NetworkReply::Snapshot(s) => {
                    self.revision += 1;
                    self.traffic.observe(&s);
                    self.snapshot = Some(s);
                    self.received = time;
                }
                NetworkReply::Stopped => {
                    self.capture = None;
                }
            });
            self.error = result.err().unwrap_or_default();
            self.next_poll = time + if self.error.is_empty() { 0.4 } else { 2. };
        }
        if let Some((client, id)) = &self.capture
            && self.pending.is_none()
            && time >= self.next_poll
        {
            self.pending = Some((
                client.clone(),
                Request::Poll,
                client.request_with(ctx, &format!("/network/{id}"), None, |bytes| {
                    Request::Poll.decode(bytes)
                }),
            ));
        }
        if self.capture.is_some() || self.pending.is_some() || !self.abandoned.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    pub fn traffic(&self, ctx: &egui::Context) -> Vec<TrafficRate> {
        profiling::scope!("network.traffic");
        // Missing telemetry is never replayed as continuing traffic. The graph
        // owns its afterglow, so stopping capture or losing a poll fades softly.
        if self.capture.is_none()
            || !self.error.is_empty()
            || ctx.input(|i| i.time) - self.received > 1.2
        {
            return vec![];
        }
        self.traffic
            .rates
            .iter()
            .filter(|rate| self.filter.matches(&rate.flow, rate.related))
            .map(|rate| TrafficRate {
                related: self.filter.relation(&rate.flow, rate.related),
                ..rate.clone()
            })
            .collect()
    }
    pub fn observed_vnis(&self) -> impl Iterator<Item = u32> + '_ {
        self.snapshot.iter().flat_map(|s| {
            s.flows
                .iter()
                .filter_map(|f| f.vni)
                .chain(s.links.iter().flat_map(|l| l.vnis.iter().map(|v| v.vni)))
        })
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
        let colors = Palette::of(ui);
        ui.horizontal_wrapped(|ui| {
            if let Some((client, id)) = &self.capture {
                if ui
                    .add_enabled(
                        !matches!(self.pending, Some((_, Request::Start | Request::Stop, _))),
                        egui::Button::new("Stop capture"),
                    )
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
            if self
                .pending
                .as_ref()
                .is_some_and(|(_, kind, _)| matches!(kind, Request::Start | Request::Stop))
            {
                ui.spinner();
            }
            let paused = self.frozen.is_some();
            if ui
                .add_enabled(
                    self.snapshot.is_some(),
                    egui::Button::new(if paused { "Resume log" } else { "Pause log" }),
                )
                .clicked()
            {
                self.frozen = if paused { None } else { self.snapshot.clone() };
                self.frozen_revision = self.revision;
            }
            if ui.small_button("Clear log").clicked() {
                self.cleared = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.flows.last())
                    .map(|f| f.id)
                    .unwrap_or(0);
                self.frozen = None;
                self.selected = None;
            }
            ui.separator();
            traffic_color_control(ui, color_mode);
            ui.separator();
            if let Some(s) = &self.snapshot {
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
                ui.allocate_ui_with_layout(
                    egui::vec2(260., ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.colored_label(
                            if label == "Live" {
                                colors.green
                            } else {
                                colors.warning
                            },
                            format!("{label} · {capturing}/{} interfaces", s.links.len()),
                        );
                        if ui
                            .selectable_label(self.show_links, "Coverage / VNIs")
                            .clicked()
                        {
                            self.show_links = !self.show_links;
                        }
                    },
                );
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(colors.red, &self.error);
        }
        if stack.is_none() {
            ui.weak("No stack connected");
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter.search)
                    .desired_width(200.)
                    .hint_text("Search VM, IP, port, VNI…"),
            );
            let networks: BTreeSet<_> = self
                .snapshot
                .as_ref()
                .into_iter()
                .flat_map(|s| s.links.iter().map(|l| l.network.clone()))
                .collect();
            egui::ComboBox::from_id_salt("traffic_network_filter")
                .selected_text(if self.filter.network.is_empty() {
                    "All networks"
                } else {
                    &self.filter.network
                })
                .width(125.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter.network, String::new(), "All networks");
                    for n in networks {
                        ui.selectable_value(&mut self.filter.network, n.clone(), n);
                    }
                });
            let protocols: BTreeSet<_> = self
                .snapshot
                .as_ref()
                .into_iter()
                .flat_map(|s| s.flows.iter().map(|f| f.protocol.clone()))
                .collect();
            egui::ComboBox::from_id_salt("traffic_protocol_filter")
                .selected_text(if self.filter.protocol.is_empty() {
                    "All protocols"
                } else {
                    &self.filter.protocol
                })
                .width(100.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filter.protocol, String::new(), "All protocols");
                    for n in protocols {
                        ui.selectable_value(&mut self.filter.protocol, n.clone(), n);
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.filter.vni)
                    .desired_width(70.)
                    .hint_text("VNI"),
            );
            ui.checkbox(&mut self.filter.include_related, "Include related traffic");
            if ui.small_button("Reset filters").clicked() {
                self.filter = Filter::default();
            }
        });
        let Some(snapshot) = self.frozen.as_ref().or(self.snapshot.as_ref()) else {
            ui.add_space(10.);
            ui.weak("No capture");
            return;
        };
        if self.show_links {
            egui::ScrollArea::vertical()
                .id_salt("capture_coverage")
                .max_height(100.)
                .show(ui, |ui| {
                    for link in &snapshot.links {
                        ui.horizontal_wrapped(|ui| {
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
                            );
                            if ui
                                .selectable_label(
                                    self.filter.network == link.network,
                                    &link.network,
                                )
                                .clicked()
                            {
                                self.filter.network = link.network.clone();
                            }
                            ui.weak(format!(
                                "{} · {} packets · {} bytes",
                                link.interface, link.packets, link.bytes
                            ));
                            for v in &link.vnis {
                                if ui
                                    .add(egui::Button::new(
                                        RichText::new(format!("VNI {}", v.vni))
                                            .color(vni_colors.color(colors, v.vni)),
                                    ))
                                    .clicked()
                                {
                                    self.filter.vni = v.vni.to_string();
                                }
                            }
                        })
                        .response
                        .on_hover_text(format!(
                            "{}\n{} undecoded frames",
                            link.detail, link.undecoded
                        ));
                        if link.state == "error" || link.state == "unavailable" {
                            ui.label(RichText::new(&link.detail).small().color(colors.warning));
                        }
                    }
                });
        }
        self.log.update(
            snapshot,
            if self.frozen.is_some() {
                self.frozen_revision
            } else {
                self.revision
            },
            &self.filter,
            self.cleared,
        );
        let flows: Vec<_> = self.log.rows.iter().map(|&i| &snapshot.flows[i]).collect();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{} matching / {} retained",
                flows.len(),
                self.log.retained
            ));
            if self.filter.include_related {
                let count = flows
                    .iter()
                    .filter(|f| self.log.related.get(f.id).is_some())
                    .count();
                ui.weak(format!("{count} related"));
            }
            if snapshot.evicted_flows > 0 {
                ui.weak(format!("{} older rows evicted", snapshot.evicted_flows));
            }
            if ui.small_button("Copy results JSON").clicked() {
                let rows: Vec<_> = flows
                    .iter()
                    .map(|f| self.filter.export(f, self.log.related.get(f.id)))
                    .collect();
                match serde_json::to_string_pretty(&rows) {
                    Ok(json) => ui.ctx().copy_text(json),
                    Err(e) => self.error = e.to_string(),
                }
            }
        });
        if let Some(flow) = self
            .selected
            .and_then(|id| snapshot.flows.iter().find(|f| f.id == id))
        {
            let mut detail = format!(
                "{} → {} · {} → {}{}",
                flow.source.mac,
                flow.destination.mac,
                endpoint(&flow.source),
                endpoint(&flow.destination),
                flow.outer_source
                    .as_ref()
                    .map(|s| format!(
                        " · VXLAN outer {} → {}",
                        s,
                        flow.outer_destination.as_deref().unwrap_or("?")
                    ))
                    .unwrap_or_default()
            );
            if let Some(related) = self.filter.relation(flow, self.log.related.get(flow.id)) {
                detail.push_str(&format!(" · {}", related.description()));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("×").clicked() {
                    self.selected = None;
                }
                ui.add(egui::Label::new(RichText::new(&detail).small()).selectable(true));
                if ui.small_button("Copy row").clicked()
                    && let Ok(json) = serde_json::to_string_pretty(
                        &self.filter.export(flow, self.log.related.get(flow.id)),
                    )
                {
                    ui.ctx().copy_text(json);
                }
            });
        }
        if flows.is_empty() {
            ui.weak(if snapshot.flows.is_empty() {
                "No packets"
            } else {
                "No traffic matches these filters."
            });
        }
        egui::ScrollArea::horizontal()
            .id_salt("traffic_horizontal")
            .min_scrolled_height(0.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(780.);
                let endpoint_width = ((ui.available_width() - 524.) / 2.).max(140.);
                let widths = [
                    108.,
                    104.,
                    endpoint_width,
                    endpoint_width,
                    80.,
                    88.,
                    64.,
                    80.,
                ];
                let table_width = widths.iter().sum();
                let (_, header) = ui.allocate_space(egui::vec2(table_width, 24.));
                let mut x = header.left();
                for (title, width) in [
                    "Time (UTC)",
                    "Network",
                    "Source",
                    "Destination",
                    "Protocol",
                    "VNI",
                    "Packets",
                    "Bytes",
                ]
                .into_iter()
                .zip(widths)
                {
                    let cell = egui::Rect::from_min_size(
                        egui::pos2(x, header.top()),
                        egui::vec2(width, header.height()),
                    );
                    traffic_cell(ui, cell, RichText::new(title).strong());
                    x += width;
                }
                ui.separator();
                ui.spacing_mut().item_spacing.y = 0.;
                egui::ScrollArea::vertical()
                    .id_salt("traffic_rows")
                    .min_scrolled_height(0.)
                    .auto_shrink([false, false])
                    .show_rows(ui, 28., flows.len(), |ui, rows| {
                        for row in rows {
                            let f = flows[row];
                            let related = self.filter.relation(f, self.log.related.get(f.id));
                            let (_, rect) = ui.allocate_space(egui::vec2(table_width, 28.));
                            let response =
                                ui.interact(rect, ui.id().with(f.id), egui::Sense::click());
                            if response.clicked() {
                                self.selected = Some(f.id);
                            }
                            let background = if self.selected == Some(f.id) {
                                ui.visuals().selection.bg_fill
                            } else if response.hovered() || response.has_focus() {
                                ui.visuals().widgets.hovered.weak_bg_fill
                            } else if row % 2 == 1 {
                                colors.raised
                            } else {
                                colors.panel
                            };
                            ui.painter().rect_filled(rect, 0., background);
                            let ms = f.last_seen_ms;
                            let timestamp = format!(
                                "{:02}:{:02}:{:02}.{:03}",
                                ms / 3_600_000 % 24,
                                ms / 60_000 % 60,
                                ms / 1000 % 60,
                                ms % 1000
                            );
                            let values = [
                                timestamp,
                                f.network.clone(),
                                f.source.vm.clone().unwrap_or_else(|| endpoint(&f.source)),
                                f.destination
                                    .vm
                                    .clone()
                                    .unwrap_or_else(|| endpoint(&f.destination)),
                                f.protocol.clone(),
                                f.vni.map(|v| v.to_string()).unwrap_or_else(|| {
                                    related.map_or_else(|| "—".into(), |r| format!("~{}", r.vni))
                                }),
                                f.packets.to_string(),
                                f.bytes.to_string(),
                            ];
                            let mut x = rect.left();
                            for (column, (value, width)) in
                                values.into_iter().zip(widths).enumerate()
                            {
                                let text = RichText::new(&value).monospace().size(12.).color(
                                    if column == 5 {
                                        f.vni.or(related.map(|r| r.vni)).map_or_else(
                                            || colors.untagged_traffic(),
                                            |vni| vni_colors.color(colors, vni),
                                        )
                                    } else {
                                        colors.text
                                    },
                                );
                                let cell = egui::Rect::from_min_size(
                                    egui::pos2(x, rect.top()),
                                    egui::vec2(width, rect.height()),
                                );
                                let tooltip = match column {
                                    2 => format!("{}\nMAC: {}", endpoint(&f.source), f.source.mac),
                                    3 => format!(
                                        "{}\nMAC: {}",
                                        endpoint(&f.destination),
                                        f.destination.mac
                                    ),
                                    5 if related.is_some() => related.unwrap().description(),
                                    _ => value,
                                };
                                traffic_cell(ui, cell, text).on_hover_text(tooltip);
                                x += width;
                            }
                        }
                    });
            });
    }
}
fn traffic_cell(ui: &mut egui::Ui, rect: egui::Rect, text: RichText) -> egui::Response {
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(8., 0.)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
    .add(
        egui::Label::new(text)
            .halign(egui::Align::Min)
            .selectable(false)
            .truncate()
            .show_tooltip_when_elided(false),
    )
}
fn endpoint(e: &NetworkEndpoint) -> String {
    let address = match (&e.ip, e.port) {
        (Some(ip), Some(port)) if ip.contains(':') => format!("[{ip}]:{port}"),
        (Some(ip), Some(port)) => format!("{ip}:{port}"),
        (Some(ip), None) => ip.clone(),
        _ => e.mac.clone(),
    };
    if let Some(vm) = &e.vm {
        format!("{vm} · {address}")
    } else {
        address
    }
}
fn traffic_color_control(ui: &mut egui::Ui, color_mode: &mut TrafficColorMode) {
    let colors = Palette::of(ui);
    // Keep the label and both choices together when a docked panel narrows.
    ui.allocate_ui_with_layout(
        egui::vec2(190., ui.spacing().interact_size.y + 6.),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label("Pulse color");
            egui::Frame::new()
                .fill(colors.canvas)
                .stroke(egui::Stroke::new(
                    1.,
                    crate::theme::tint(colors.panel, colors.border, 0.5),
                ))
                .corner_radius(5)
                .inner_margin(2)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    ui.selectable_value(color_mode, TrafficColorMode::Network, "Network");
                    ui.selectable_value(color_mode, TrafficColorMode::Vni, "VNI");
                });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn flow() -> NetworkFlow {
        NetworkFlow {
            id: 1,
            network: "fabric".into(),
            first_seen_ms: 0,
            last_seen_ms: 0,
            source: NetworkEndpoint {
                vm: Some("dpu-a".into()),
                binding: None,
                mac: "02:00:00:00:00:01".into(),
                ip: Some("10.1.0.2".into()),
                port: Some(40000),
            },
            destination: NetworkEndpoint {
                vm: Some("dpu-b".into()),
                binding: None,
                mac: "02:00:00:00:00:02".into(),
                ip: Some("10.1.0.3".into()),
                port: Some(80),
            },
            protocol: "TCP".into(),
            vni: Some(5001),
            outer_source: Some("192.0.2.1".into()),
            outer_destination: Some("192.0.2.2".into()),
            packets: 4,
            bytes: 320,
        }
    }
    #[test]
    fn filtered_log_reuses_frames_and_tracks_edits_clear_pause_and_resume() {
        let mut live = NetworkSnapshot {
            flows: vec![flow()],
            ..Default::default()
        };
        live.flows.push(NetworkFlow {
            id: 2,
            protocol: "UDP".into(),
            ..flow()
        });
        let frozen = live.clone();
        let mut log = FilteredLog::default();
        let mut filter = Filter::default();
        assert!(log.update(&live, 1, &filter, 0));
        assert_eq!(log.rows, [1, 0]);
        assert_eq!(log.retained, 2);
        assert!(!log.update(&live, 1, &filter, 0));
        filter.search = "udp".into();
        assert!(log.update(&live, 1, &filter, 0));
        assert_eq!(log.rows, [1]);
        live.flows.remove(0); // Eviction changes indices, and new data changes matches.
        live.flows.push(NetworkFlow {
            id: 3,
            protocol: "UDP".into(),
            ..flow()
        });
        assert!(!log.update(&frozen, 1, &filter, 0)); // Paused despite live revision 2.
        assert!(log.update(&live, 2, &filter, 0)); // Resume uses current indices.
        assert_eq!(log.rows, [1, 0]);
        assert!(log.update(&live, 2, &filter, 2));
        assert_eq!(log.rows, [1]);
        assert_eq!(log.retained, 1);
        filter.vni = "other".into();
        assert!(log.update(&live, 2, &filter, 2));
        assert!(log.rows.is_empty());
    }

    #[test]
    fn capture_replies_decode_directly_and_reject_wrong_or_invalid_payloads() {
        let snapshot = NetworkSnapshot {
            flows: vec![flow()],
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&snapshot).unwrap();
        let NetworkReply::Snapshot(decoded) = Request::Poll.decode(&bytes).unwrap() else {
            panic!("expected snapshot")
        };
        assert_eq!(
            serde_json::to_value(decoded).unwrap(),
            serde_json::to_value(snapshot).unwrap()
        );
        assert!(Request::Poll.decode(b"not json").is_err());
        assert!(Request::Poll.decode(br#"{"id":"capture"}"#).is_err());
        assert!(matches!(
            Request::Start.decode(br#"{"id":"capture"}"#),
            Ok(NetworkReply::Started(_))
        ));
    }

    #[test]
    fn search_matches_inner_outer_vm_and_vni_and_combines_filters() {
        let f = flow();
        let mut filter = Filter {
            search: "DPU-A 192.0.2.2 80 vxlan".into(),
            vni: "5001".into(),
            ..Default::default()
        };
        assert!(filter.matches(&f, None));
        filter.network = "other".into();
        assert!(!filter.matches(&f, None));
        filter.network = "fabric".into();
        filter.protocol = "UDP".into();
        assert!(!filter.matches(&f, None));
        filter.protocol = "TCP".into();
        filter.vni = "5002".into();
        assert!(!filter.matches(&f, None));
    }
    #[test]
    fn idle_or_stale_traffic_does_not_animate() {
        let ctx = egui::Context::default();
        let f = flow();
        let mut n = Network {
            capture: Some((Client::new("test".into(), "test".into()), "id".into())),
            snapshot: Some(NetworkSnapshot {
                observed_at_ms: 3000,
                flows: vec![f],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(n.traffic(&ctx).is_empty());
        n.traffic.rates.push(TrafficRate {
            flow: flow(),
            related: None,
            bytes_per_second: 1000.,
            packets_per_second: 10.,
        });
        assert_eq!(n.traffic(&ctx).len(), 1);
        n.error = "offline".into();
        assert!(n.traffic(&ctx).is_empty());
        n.error.clear();
        n.received = -2.;
        assert!(n.traffic(&ctx).is_empty());
    }
}
