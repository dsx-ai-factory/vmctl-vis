//! Conservative, snapshot-local connection correlation. Raw packet metadata is
//! never rewritten, and inferred associations never become new evidence.
use std::{collections::BTreeMap, net::IpAddr};
use vmctl_viz_api::{NetworkFlow, NetworkSnapshot};

const WINDOW_MS: u64 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RelatedVni {
    pub vni: u32,
    pub evidence_flow_id: u64,
}

impl RelatedVni {
    pub fn description(self) -> String {
        format!(
            "Related to VNI {} · inferred from matching TCP/UDP IPs and ports in either direction within 2 seconds of captured flow #{} · this packet has no VNI",
            self.vni, self.evidence_flow_id
        )
    }
}

#[derive(Default)]
pub(super) struct RelatedTraffic(BTreeMap<u64, RelatedVni>);

type Connection<'a> = (&'a str, (IpAddr, u16), (IpAddr, u16));

fn connection(flow: &NetworkFlow) -> Option<Connection<'_>> {
    if !matches!(flow.protocol.as_str(), "TCP" | "UDP") || flow.first_seen_ms > flow.last_seen_ms {
        return None;
    }
    let endpoint = |e: &vmctl_viz_api::NetworkEndpoint| {
        Some((e.ip.as_ref()?.parse::<IpAddr>().ok()?, e.port?))
    };
    let a = endpoint(&flow.source)?;
    let b = endpoint(&flow.destination)?;
    Some((flow.protocol.as_str(), a.min(b), a.max(b)))
}

fn gap(a: &NetworkFlow, b: &NetworkFlow) -> u64 {
    a.first_seen_ms
        .saturating_sub(b.last_seen_ms)
        .max(b.first_seen_ms.saturating_sub(a.last_seen_ms))
}

impl RelatedTraffic {
    pub fn new(snapshot: &NetworkSnapshot) -> Self {
        // Build from ALL retained tagged observations before applying any view
        // filters. Otherwise selecting a VNI could hide conflicting evidence.
        let mut tagged: BTreeMap<Connection<'_>, Vec<&NetworkFlow>> = BTreeMap::new();
        for flow in &snapshot.flows {
            if flow.vni.is_some()
                && let Some(key) = connection(flow)
            {
                tagged.entry(key).or_default().push(flow);
            }
        }
        let mut related = BTreeMap::new();
        for flow in snapshot.flows.iter().filter(|f| {
            f.vni.is_none() && f.outer_source.is_none() && f.outer_destination.is_none()
        }) {
            let Some(candidates) = connection(flow).and_then(|key| tagged.get(&key)) else {
                continue;
            };
            let mut best: Option<(u64, RelatedVni)> = None;
            let mut ambiguous = false;
            for candidate in candidates {
                let distance = gap(flow, candidate);
                if distance > WINDOW_MS {
                    continue;
                }
                let evidence = RelatedVni {
                    vni: candidate.vni.unwrap(),
                    evidence_flow_id: candidate.id,
                };
                if best.is_some_and(|(_, previous)| previous.vni != evidence.vni) {
                    ambiguous = true;
                    break;
                }
                if best.is_none_or(|(previous, relation)| {
                    (distance, candidate.id) < (previous, relation.evidence_flow_id)
                }) {
                    best = Some((distance, evidence));
                }
            }
            if !ambiguous && let Some((_, evidence)) = best {
                related.insert(flow.id, evidence);
            }
        }
        Self(related)
    }

    pub fn get(&self, id: u64) -> Option<RelatedVni> {
        self.0.get(&id).copied()
    }
}

#[derive(serde::Serialize)]
pub(super) struct FlowExport<'a> {
    #[serde(flatten)]
    pub flow: &'a NetworkFlow,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub related_vni: Option<RelatedVni>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tagged() -> NetworkFlow {
        NetworkFlow {
            first_seen_ms: 10_000,
            last_seen_ms: 10_500,
            ..super::super::tests::flow()
        }
    }

    fn plain() -> NetworkFlow {
        let mut f = NetworkFlow {
            id: 2,
            network: "host-facing".into(),
            vni: None,
            outer_source: None,
            outer_destination: None,
            ..tagged()
        };
        f.source.mac = "02:11:22:33:44:55".into();
        f.source.vm = Some("storage".into());
        f.destination.vm = Some("host".into());
        f
    }

    fn correlate(flows: Vec<NetworkFlow>) -> RelatedTraffic {
        RelatedTraffic::new(&NetworkSnapshot {
            flows,
            ..Default::default()
        })
    }

    #[test]
    fn matches_both_directions_across_networks_without_rewriting_packet_metadata() {
        for protocol in ["TCP", "UDP"] {
            for reverse in [false, true] {
                let mut tagged = tagged();
                tagged.protocol = protocol.into();
                let mut plain = plain();
                plain.protocol = protocol.into();
                if reverse {
                    std::mem::swap(&mut plain.source, &mut plain.destination);
                }
                let snapshot = NetworkSnapshot {
                    flows: vec![plain, tagged],
                    ..Default::default()
                };
                let before = serde_json::to_value(&snapshot).unwrap();
                let related = RelatedTraffic::new(&snapshot);
                assert_eq!(
                    related.get(2),
                    Some(RelatedVni {
                        vni: 5001,
                        evidence_flow_id: 1
                    })
                );
                assert_eq!(related.get(1), None);
                assert_eq!(before, serde_json::to_value(&snapshot).unwrap());
            }
        }
    }

    #[test]
    fn accepts_only_nearby_evidence_on_either_side_of_the_plain_observation() {
        for (first, last, matches) in [
            (8_000, 8_000, true),
            (7_999, 7_999, false),
            (12_500, 12_999, true),
            (12_501, 12_999, false),
            (9_999, 10_001, true),
            (10_500, 10_000, false),
        ] {
            let mut plain = plain();
            plain.first_seen_ms = first;
            plain.last_seen_ms = last;
            assert_eq!(
                correlate(vec![tagged(), plain]).get(2).is_some(),
                matches,
                "{first}..{last}"
            );
        }
        assert!(
            correlate(vec![plain()]).get(2).is_none(),
            "evicted evidence cannot persist"
        );
        let later = NetworkFlow {
            id: 3,
            first_seen_ms: 13_000,
            last_seen_ms: 13_000,
            ..plain()
        };
        let result = correlate(vec![tagged(), plain(), later]);
        assert!(result.get(2).is_some());
        assert!(
            result.get(3).is_none(),
            "plain traffic must not extend an association"
        );
    }

    #[test]
    fn conflicting_vnis_are_ambiguous_even_on_other_networks_and_choose_nearest_same_vni_evidence()
    {
        let other = NetworkFlow {
            id: 3,
            network: "other-tenant".into(),
            vni: Some(5002),
            ..tagged()
        };
        let same = NetworkFlow {
            id: 4,
            first_seen_ms: 11_000,
            last_seen_ms: 11_000,
            ..tagged()
        };
        for order in [
            vec![tagged(), other.clone(), plain()],
            vec![plain(), other, tagged()],
        ] {
            assert!(correlate(order).get(2).is_none());
        }
        let result = correlate(vec![same, plain(), tagged()]);
        assert_eq!(result.get(2).unwrap().evidence_flow_id, 1);
        let old_other = NetworkFlow {
            id: 3,
            vni: Some(5002),
            first_seen_ms: 0,
            last_seen_ms: 1,
            ..tagged()
        };
        assert_eq!(
            correlate(vec![old_other, plain(), tagged()])
                .get(2)
                .unwrap()
                .vni,
            5001
        );
    }

    #[test]
    fn rejects_incomplete_non_transport_and_different_connections() {
        let mutations: Vec<fn(&mut NetworkFlow)> = vec![
            |f| f.source.ip = None,
            |f| f.destination.ip = None,
            |f| f.source.ip = Some("invalid".into()),
            |f| f.source.port = None,
            |f| f.destination.port = None,
            |f| f.source.port = Some(40001),
            |f| f.destination.port = Some(443),
            |f| f.source.ip = Some("10.1.0.99".into()),
            |f| f.protocol = "UDP".into(),
            |f| f.protocol = "NIC counters".into(),
            |f| f.protocol = "ICMP".into(),
            |f| f.protocol = "IPv4 fragment".into(),
            |f| f.outer_source = Some("192.0.2.1".into()),
            |f| f.vni = Some(5002),
        ];
        for mutate in mutations {
            let mut plain = plain();
            mutate(&mut plain);
            assert!(correlate(vec![tagged(), plain]).get(2).is_none());
        }
    }

    #[test]
    fn normalizes_ipv6_addresses_and_keeps_protocols_separate() {
        let mut tagged = tagged();
        let mut plain = plain();
        tagged.source.ip = Some("2001:db8::1".into());
        plain.source.ip = Some("2001:0db8:0:0:0:0:0:1".into());
        tagged.destination.ip = Some("2001:db8::2".into());
        plain.destination.ip = Some("2001:db8::2".into());
        assert!(
            correlate(vec![tagged.clone(), plain.clone()])
                .get(2)
                .is_some()
        );
        plain.protocol = "UDP".into();
        assert!(correlate(vec![tagged, plain]).get(2).is_none());
    }

    #[test]
    fn toggle_filters_log_graph_and_exports_while_pause_preserves_evidence() {
        use super::super::{Client, Filter, FilteredLog, Network, traffic::TrafficMeter};
        let mut snapshot = NetworkSnapshot {
            observed_at_ms: 10_600,
            flows: vec![tagged(), plain()],
            ..Default::default()
        };
        let frozen = snapshot.clone();
        let mut filter = Filter {
            vni: "5001".into(),
            ..Default::default()
        };
        let mut log = FilteredLog::default();
        log.update(&snapshot, 1, &filter, 0);
        assert_eq!(log.rows, [0]);
        filter.include_related = true;
        log.update(&snapshot, 1, &filter, 0);
        assert_eq!(log.rows, [1, 0]);
        assert!(!log.update(&snapshot, 1, &filter, 0));
        let exported =
            serde_json::to_value(filter.export(&snapshot.flows[1], log.related.get(2))).unwrap();
        assert!(exported["vni"].is_null());
        assert_eq!(exported["related_vni"]["vni"], 5001);
        assert_eq!(exported["related_vni"]["evidence_flow_id"], 1);
        filter.search = "plain related 5001".into();
        log.update(&snapshot, 1, &filter, 0);
        assert_eq!(log.rows, [1]);
        filter.search.clear();
        filter.network = "fabric".into();
        log.update(&snapshot, 1, &filter, 0);
        assert_eq!(log.rows, [0]);
        filter.network.clear();

        let mut meter = TrafficMeter::default();
        meter.observe(&snapshot);
        snapshot.observed_at_ms = 11_100;
        for flow in &mut snapshot.flows {
            flow.bytes += 500;
            flow.packets += 5;
            flow.last_seen_ms = 11_000;
        }
        meter.observe(&snapshot);
        let mut network = Network {
            capture: Some((Client::new("test".into(), "test".into()), "capture".into())),
            traffic: meter,
            filter: filter.clone(),
            ..Default::default()
        };
        let ctx = eframe::egui::Context::default();
        let rates = network.traffic(&ctx);
        assert_eq!(rates.len(), 2);
        assert_eq!(rates[1].flow.vni, None);
        assert_eq!(rates[1].related.unwrap().vni, 5001);
        assert_eq!(rates[1].bytes_per_second, 1000.);
        network.filter.include_related = false;
        assert_eq!(network.traffic(&ctx).len(), 1);
        network.filter.vni.clear();
        assert!(network.traffic(&ctx).iter().all(|r| r.related.is_none()));
        let raw = serde_json::to_value(
            network
                .filter
                .export(&snapshot.flows[1], log.related.get(2)),
        )
        .unwrap();
        assert!(raw.get("related_vni").is_none());

        // Another tenant arrives while paused: frozen results remain stable,
        // and resuming removes the now-ambiguous relation even under a VNI filter.
        snapshot.flows.push(NetworkFlow {
            id: 3,
            vni: Some(5002),
            ..tagged()
        });
        log.update(&frozen, 1, &filter, 0);
        assert_eq!(log.rows, [1, 0]);
        log.update(&snapshot, 2, &filter, 0);
        assert_eq!(log.rows, [0]);
        snapshot.flows.pop();
        log.update(&snapshot, 3, &filter, 1);
        assert_eq!(
            log.rows,
            [1],
            "clearing the log must not clear correlation evidence"
        );
    }
}
