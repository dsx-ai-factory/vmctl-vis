// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Live capture summaries and topology traffic. View filters never
//! change what the backend captures, and Terminal can stay open during capture.
mod colors;
mod related;
mod traffic;
mod ui;
pub(crate) mod vni_filter;
use super::{
    Palette,
    client::{Client, Reply},
    graph::TrafficColorMode,
};
pub(super) use colors::VniColors;
use eframe::egui;
use related::RelatedTraffic;
pub(crate) use related::RelatedVni;
use std::{sync::mpsc::Receiver, time::Duration};
pub(crate) use traffic::TrafficRate;
use vmctl_viz_api::{NetworkCapture, NetworkFlow, NetworkSnapshot, Stack};
use vni_filter::VniFilter;

#[derive(Default)]
pub(super) struct Network {
    capture: Option<(Client, String)>,
    pending: Option<(Client, Request, Receiver<Reply<NetworkReply>>)>,
    abandoned: Vec<(Client, Receiver<Reply<NetworkReply>>)>,
    closing: Vec<Receiver<Reply>>,
    cleanup_error: Option<String>,
    snapshot: Option<NetworkSnapshot>,
    next_poll: f64,
    received: f64,
    error: String,
    filter: Filter,
    previous_filter: Filter,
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

impl Filter {
    fn relation(&self, f: &NetworkFlow, related: Option<RelatedVni>) -> Option<RelatedVni> {
        related.filter(|_| self.include_related && f.vni.is_none())
    }

    #[cfg(test)]
    fn matches(&self, f: &NetworkFlow, related: Option<RelatedVni>) -> bool {
        self.vni
            .parse()
            .is_ok_and(|vnis| self.matches_vnis(f, related, &vnis))
    }

    fn matches_vnis(&self, f: &NetworkFlow, related: Option<RelatedVni>, vnis: &VniFilter) -> bool {
        let related = self.relation(f, related);
        let vni = f.vni.or(related.map(|r| r.vni));
        if !self.network.is_empty() && f.network != self.network {
            return false;
        }
        if !self.protocol.is_empty() && f.protocol != self.protocol {
            return false;
        }
        if !vnis.matches(vni) {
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
    pub fn take_filter_change(&mut self) -> bool {
        if self.filter == self.previous_filter {
            return false;
        }
        self.previous_filter = self.filter.clone();
        true
    }

    pub(crate) fn start(
        &mut self,
        ctx: &egui::Context,
        client: &Client,
        stack: &Stack,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.capture.is_none() && self.pending.is_none(),
            "capture already active"
        );
        self.error.clear();
        self.pending = Some((
            client.clone(),
            Request::Start,
            client.request_with(
                ctx,
                &format!("/stacks/{}/network", stack.id),
                Some(serde_json::json!({})),
                |bytes| Request::Start.decode(bytes),
            ),
        ));
        Ok(())
    }
    pub(crate) fn stop(&mut self, ctx: &egui::Context) {
        if let Some((client, id)) = &self.capture {
            self.pending = Some((
                client.clone(),
                Request::Stop,
                client.request_with(
                    ctx,
                    &format!("/network/{id}/close"),
                    Some(serde_json::json!({})),
                    |bytes| Request::Stop.decode(bytes),
                ),
            ));
        }
    }
    pub(crate) fn automation_snapshot(&self, now: f64) -> anyhow::Result<Option<&NetworkSnapshot>> {
        anyhow::ensure!(self.error.is_empty(), "capture failed: {}", self.error);
        Ok(self
            .snapshot
            .as_ref()
            .filter(|_| self.capture.is_some() && now - self.received <= 3.))
    }
    pub(crate) fn automation_stopped(&self) -> anyhow::Result<bool> {
        anyhow::ensure!(self.error.is_empty(), "capture failed: {}", self.error);
        Ok(self.capture.is_none() && self.pending.is_none())
    }
    pub(crate) fn automation_filter(&mut self, filter: &crate::automation::TrafficFilter) {
        self.filter = Filter {
            network: filter.network.clone(),
            protocol: filter.protocol.to_uppercase(),
            vni: filter.vni.to_string(),
            search: filter.search.clone(),
            include_related: filter.include_related,
        };
    }
    pub(crate) fn automation_cleanup(&self) -> anyhow::Result<bool> {
        anyhow::ensure!(
            self.cleanup_error.is_none(),
            "capture cleanup failed: {}",
            self.cleanup_error.as_deref().unwrap_or_default()
        );
        Ok(self.abandoned.is_empty() && self.closing.is_empty())
    }
    pub fn reset(&mut self, ctx: &egui::Context) {
        if let Some((client, id)) = self.capture.take() {
            self.closing.push(client.request(
                ctx,
                &format!("/network/{id}/close"),
                Some(serde_json::json!({})),
            ));
        }
        let mut abandoned = std::mem::take(&mut self.abandoned);
        if let Some((client, Request::Start, rx)) = self.pending.take() {
            abandoned.push((client, rx));
        }
        *self = Self {
            abandoned,
            closing: std::mem::take(&mut self.closing),
            cleanup_error: self.cleanup_error.take(),
            ..Self::default()
        };
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        profiling::scope!("network.tick");
        self.closing.retain(|rx| match rx.try_recv() {
            Ok(reply) => {
                if let Err(error) = reply {
                    self.cleanup_error = Some(error);
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.cleanup_error = Some("capture close disconnected".into());
                false
            }
        });
        self.abandoned.retain(|(client, rx)| match rx.try_recv() {
            Ok(Ok(value)) => {
                if let NetworkReply::Started(session) = value {
                    self.closing.push(client.request(
                        ctx,
                        &format!("/network/{}/close", session.id),
                        Some(serde_json::json!({})),
                    ));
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
                    self.traffic = Default::default();
                    self.next_poll = 0.;
                }
                NetworkReply::Snapshot(s) => {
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
        if self.capture.is_some()
            || self.pending.is_some()
            || !self.abandoned.is_empty()
            || !self.closing.is_empty()
        {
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
        // Parse once per frame. Invalid input hides traffic rather than silently
        // broadening the selection or using only the valid part of a list.
        let Ok(vnis) = self.filter.vni.parse::<VniFilter>() else {
            return vec![];
        };
        self.traffic
            .rates
            .iter()
            .filter(|rate| self.filter.matches_vnis(&rate.flow, rate.related, &vnis))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmctl_viz_api::NetworkEndpoint;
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
    fn scenario_related_filter_retains_only_correlated_vni_traffic() {
        let mut network = Network::default();
        let mut untagged = flow();
        untagged.vni = None;
        let related = Some(RelatedVni {
            vni: 5001,
            evidence_flow_id: 2,
        });
        let mut filter = crate::automation::TrafficFilter {
            network: String::new(),
            protocol: "tcp".into(),
            vni: "5001".parse().unwrap(),
            search: String::new(),
            include_related: false,
        };
        network.automation_filter(&filter);
        assert!(!network.filter.matches(&untagged, related));
        filter.include_related = true;
        network.automation_filter(&filter);
        assert!(network.filter.matches(&untagged, related));
        assert!(!network.filter.matches(&untagged, None));
        filter.vni = "5002".parse().unwrap();
        network.automation_filter(&filter);
        assert!(!network.filter.matches(&untagged, related));
    }
    #[test]
    fn multiple_vnis_keep_both_tagged_and_related_traffic_without_recoloring() {
        let ctx = egui::Context::default();
        let mut network = Network {
            capture: Some((Client::new("test".into(), "test".into()), "id".into())),
            ..Default::default()
        };
        for vni in [3, 8, 9] {
            for tagged in [true, false] {
                network.traffic.rates.push(TrafficRate {
                    flow: NetworkFlow {
                        vni: tagged.then_some(vni),
                        ..flow()
                    },
                    related: (!tagged).then_some(RelatedVni {
                        vni,
                        evidence_flow_id: 1,
                    }),
                    bytes_per_second: 1000.,
                    packets_per_second: 10.,
                });
            }
        }
        network.traffic.rates.push(TrafficRate {
            flow: NetworkFlow {
                vni: None,
                ..flow()
            },
            related: None,
            bytes_per_second: 1000.,
            packets_per_second: 10.,
        });
        network.automation_filter(&crate::automation::TrafficFilter {
            vni: "8, 3,8".parse().unwrap(),
            include_related: true,
            ..Default::default()
        });
        assert_eq!(network.filter.vni, "3,8");
        let rates = network.traffic(&ctx);
        assert_eq!(rates.len(), 4);
        assert_eq!(
            rates
                .iter()
                .map(|r| r.flow.vni.or(r.related.map(|v| v.vni)))
                .collect::<Vec<_>>(),
            vec![Some(3), Some(3), Some(8), Some(8)]
        );
        assert_eq!(rates.iter().filter(|r| r.flow.vni.is_some()).count(), 2);
        network.filter.include_related = false;
        assert_eq!(network.traffic(&ctx).len(), 2);
        network.filter.protocol = "UDP".into();
        assert!(network.traffic(&ctx).is_empty());
        network.filter.protocol.clear();
        network.filter.search = "absent".into();
        assert!(network.traffic(&ctx).is_empty());
        network.filter.search.clear();
        for invalid in ["3,", "3,no", "3 8", "3,,8", "-1", "16777216"] {
            network.filter.vni = invalid.into();
            assert!(network.traffic(&ctx).is_empty(), "accepted {invalid}");
        }
        network.filter.vni = "  ".into();
        assert_eq!(network.traffic(&ctx).len(), 7);
    }

    #[test]
    fn filter_changes_invalidate_animation_once_for_ui_and_scenario_edits() {
        let mut network = Network::default();
        assert!(!network.take_filter_change());
        network.filter.search = "10.123.0.9 198.18.250.20".into();
        assert!(network.take_filter_change());
        assert!(!network.take_filter_change());
        network.automation_filter(&crate::automation::TrafficFilter {
            vni: "3,8".parse().unwrap(),
            search: "10.123.0.17 198.18.250.20".into(),
            include_related: true,
            ..Default::default()
        });
        assert!(network.take_filter_change());
        assert!(!network.take_filter_change());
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
