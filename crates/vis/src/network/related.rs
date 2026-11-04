// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Conservative, snapshot-local connection correlation. Raw packet metadata is
//! never rewritten, and inferred associations never become new evidence.
use std::{collections::BTreeMap, net::IpAddr};
use vmctl_vis_api::{NetworkFlow, NetworkSnapshot};

const WINDOW_MS: u64 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RelatedVni {
    pub vni: u32,
    pub evidence_flow_id: u64,
}

#[derive(Default)]
pub(super) struct RelatedTraffic(BTreeMap<u64, RelatedVni>);

type Connection<'a> = (&'a str, (IpAddr, u16), (IpAddr, u16));

fn connection(flow: &NetworkFlow) -> Option<Connection<'_>> {
    if !matches!(flow.protocol.as_str(), "TCP" | "UDP") || flow.first_seen_ms > flow.last_seen_ms {
        return None;
    }
    let endpoint = |e: &vmctl_vis_api::NetworkEndpoint| {
        Some((e.ip.as_ref()?.parse::<IpAddr>().ok()?, e.port?))
    };
    let a = endpoint(&flow.source)?;
    let b = endpoint(&flow.destination)?;
    Some((flow.protocol.as_str(), a.min(b), a.max(b)))
}

#[cfg(test)]
fn gap(a: &NetworkFlow, b: &NetworkFlow) -> u64 {
    a.first_seen_ms
        .saturating_sub(b.last_seen_ms)
        .max(b.first_seen_ms.saturating_sub(a.last_seen_ms))
}

/// Constant-size range summaries retain ambiguity and deterministic nearest
/// evidence, even when every packet bucket belongs to the same connection.
#[derive(Clone, Copy)]
struct Evidence {
    min_vni: u32,
    max_vni: u32,
    min_id: u64,
    first: (u64, u64),
    last: (u64, std::cmp::Reverse<u64>),
}

impl Evidence {
    fn new(flow: &NetworkFlow) -> Self {
        Self {
            min_vni: flow.vni.unwrap(),
            max_vni: flow.vni.unwrap(),
            min_id: flow.id,
            first: (flow.first_seen_ms, flow.id),
            last: (flow.last_seen_ms, std::cmp::Reverse(flow.id)),
        }
    }

    fn merge(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(a), Some(b)) => Some(Self {
                min_vni: a.min_vni.min(b.min_vni),
                max_vni: a.max_vni.max(b.max_vni),
                min_id: a.min_id.min(b.min_id),
                first: a.first.min(b.first),
                last: a.last.max(b.last),
            }),
            (a, b) => a.or(b),
        }
    }
}

struct EvidenceTree {
    len: usize,
    tree: Vec<Option<Evidence>>,
}

impl EvidenceTree {
    fn new(flows: &[&NetworkFlow]) -> Self {
        let len = flows.len().next_power_of_two();
        let mut tree = vec![None; 2 * len];
        for (index, flow) in flows.iter().enumerate() {
            tree[len + index] = Some(Evidence::new(flow));
        }
        for index in (1..len).rev() {
            tree[index] = Evidence::merge(tree[index * 2], tree[index * 2 + 1]);
        }
        Self { len, tree }
    }

    fn range(&self, start: usize, end: usize) -> Option<Evidence> {
        let (mut start, mut end) = (self.len + start, self.len + end);
        let mut result = None;
        while start < end {
            if start % 2 == 1 {
                result = Evidence::merge(result, self.tree[start]);
                start += 1;
            }
            if end % 2 == 1 {
                end -= 1;
                result = Evidence::merge(result, self.tree[end]);
            }
            start /= 2;
            end /= 2;
        }
        result
    }
}

fn correlate_connection(
    mut tagged: Vec<&NetworkFlow>,
    mut plain: Vec<&NetworkFlow>,
    related: &mut BTreeMap<u64, RelatedVni>,
) {
    tagged.sort_unstable_by_key(|flow| (flow.first_seen_ms, flow.id));
    plain.sort_unstable_by_key(|flow| (flow.last_seen_ms, flow.id));
    let mut by_end = tagged.clone();
    by_end.sort_unstable_by_key(|flow| (flow.last_seen_ms, flow.id));
    let starts = EvidenceTree::new(&tagged);
    let ends = EvidenceTree::new(&by_end);
    // Sweep starts in query-end order. A reversed-end Fenwick tree answers
    // overlap queries in O(log F), without enumerating overlapping intervals.
    let mut active = vec![None; by_end.len() + 1];
    let mut next = 0;
    for flow in plain {
        while next < tagged.len() && tagged[next].first_seen_ms <= flow.last_seen_ms {
            let candidate = tagged[next];
            let mut index =
                by_end.len() - by_end.partition_point(|f| f.last_seen_ms < candidate.last_seen_ms);
            while index < active.len() {
                active[index] = Evidence::merge(active[index], Some(Evidence::new(candidate)));
                index += index & index.wrapping_neg();
            }
            next += 1;
        }
        let mut index =
            by_end.len() - by_end.partition_point(|f| f.last_seen_ms < flow.first_seen_ms);
        let mut overlap = None;
        while index > 0 {
            overlap = Evidence::merge(overlap, active[index]);
            index &= index - 1;
        }
        let left = ends.range(
            by_end
                .partition_point(|f| f.last_seen_ms < flow.first_seen_ms.saturating_sub(WINDOW_MS)),
            by_end.partition_point(|f| f.last_seen_ms < flow.first_seen_ms),
        );
        let right = starts.range(
            tagged.partition_point(|f| f.first_seen_ms <= flow.last_seen_ms),
            tagged.partition_point(|f| {
                f.first_seen_ms <= flow.last_seen_ms.saturating_add(WINDOW_MS)
            }),
        );
        let all = Evidence::merge(overlap, Evidence::merge(left, right));
        if let Some(all) = all
            && all.min_vni == all.max_vni
        {
            let nearest = [
                overlap.map(|e| (0, e.min_id)),
                left.map(|e| (flow.first_seen_ms - e.last.0, e.last.1.0)),
                right.map(|e| (e.first.0 - flow.last_seen_ms, e.first.1)),
            ]
            .into_iter()
            .flatten()
            .min()
            .unwrap();
            related.insert(
                flow.id,
                RelatedVni {
                    vni: all.min_vni,
                    evidence_flow_id: nearest.1,
                },
            );
        }
    }
}

impl RelatedTraffic {
    pub fn new(snapshot: &NetworkSnapshot) -> Self {
        profiling::scope!("network.correlate");
        // Build from ALL retained tagged observations before applying any view
        // filters. Otherwise selecting a VNI could hide conflicting evidence.
        let mut tagged: BTreeMap<Connection<'_>, Vec<&NetworkFlow>> = BTreeMap::new();
        let mut plain: BTreeMap<Connection<'_>, Vec<&NetworkFlow>> = BTreeMap::new();
        for flow in &snapshot.flows {
            if let Some(key) = connection(flow) {
                if flow.vni.is_some() {
                    tagged.entry(key).or_default().push(flow);
                } else if flow.outer_source.is_none() && flow.outer_destination.is_none() {
                    plain.entry(key).or_default().push(flow);
                }
            }
        }
        let mut related = BTreeMap::new();
        for (key, flows) in plain {
            if let Some(candidates) = tagged.remove(&key) {
                correlate_connection(candidates, flows, &mut related);
            }
        }
        Self(related)
    }

    pub fn get(&self, id: u64) -> Option<RelatedVni> {
        self.0.get(&id).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_queries_match_exhaustive_evidence_for_overlaps_ties_and_time_boundaries() {
        let mut random = 19_u64;
        for round in 0..12 {
            let mut flows = Vec::new();
            for index in 0..240 {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                let base = if round % 3 == 0 { u64::MAX - 30_000 } else { 0 };
                let first = base + random % 20_000;
                let last = first + (random >> 16) % 4_000;
                let mut flow = if index % 3 == 0 { plain() } else { tagged() };
                flow.id = index;
                flow.first_seen_ms = first;
                flow.last_seen_ms = last;
                if flow.vni.is_some() && round % 2 == 0 {
                    flow.vni = Some(5001 + (random % 3) as u32);
                }
                flows.push(flow);
            }
            // Include complete overlap, zero-width and maximal timestamps.
            for (index, first, last) in [(240, 0, u64::MAX), (241, 0, 0), (242, u64::MAX, u64::MAX)]
            {
                flows.push(NetworkFlow {
                    id: index,
                    first_seen_ms: first,
                    last_seen_ms: last,
                    ..plain()
                });
            }
            let result = correlate(flows.clone());
            for flow in flows.iter().filter(|flow| flow.vni.is_none()) {
                let candidates: Vec<_> = flows
                    .iter()
                    .filter(|candidate| {
                        candidate.vni.is_some() && gap(flow, candidate) <= WINDOW_MS
                    })
                    .collect();
                let vnis: std::collections::BTreeSet<_> =
                    candidates.iter().filter_map(|flow| flow.vni).collect();
                let expected = (vnis.len() == 1).then(|| RelatedVni {
                    vni: *vnis.first().unwrap(),
                    evidence_flow_id: candidates
                        .iter()
                        .min_by_key(|candidate| (gap(flow, candidate), candidate.id))
                        .unwrap()
                        .id,
                });
                assert_eq!(
                    result.get(flow.id),
                    expected,
                    "round {round}, flow {}",
                    flow.id
                );
            }
        }
    }

    #[test]
    #[ignore = "local dense-flow performance audit"]
    fn dense_connection_scaling() {
        for pairs in [1000, 3500, 7000] {
            let flows = (0..pairs)
                .flat_map(|i| {
                    [
                        NetworkFlow {
                            id: i * 2,
                            ..tagged()
                        },
                        NetworkFlow {
                            id: i * 2 + 1,
                            ..plain()
                        },
                    ]
                })
                .collect();
            let snapshot = NetworkSnapshot {
                flows,
                ..Default::default()
            };
            let start = std::time::Instant::now();
            for _ in 0..5 {
                let related = RelatedTraffic::new(&snapshot);
                assert_eq!(related.0.len(), pairs as usize);
                assert!(related.0.values().all(|e| e.evidence_flow_id == 0));
                std::hint::black_box(related);
            }
            eprintln!(
                "correlate {pairs} tagged + {pairs} plain: {:.3} ms",
                start.elapsed().as_secs_f64() * 200.
            );
        }
    }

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
    fn toggle_filters_topology_traffic_without_changing_observed_packets() {
        use super::super::{Client, Filter, Network, traffic::TrafficMeter};
        let mut snapshot = NetworkSnapshot {
            observed_at_ms: 10_600,
            flows: vec![tagged(), plain()],
            ..Default::default()
        };
        let mut filter = Filter {
            vni: "5001".into(),
            ..Default::default()
        };
        let related = RelatedTraffic::new(&snapshot);
        let tagged = &snapshot.flows[0];
        let plain = &snapshot.flows[1];
        assert!(filter.matches(tagged, None));
        assert!(!filter.matches(plain, related.get(plain.id)));
        filter.include_related = true;
        assert!(filter.matches(plain, related.get(plain.id)));
        filter.search = "plain related 5001".into();
        assert!(!filter.matches(tagged, None));
        assert!(filter.matches(plain, related.get(plain.id)));
        filter.search.clear();
        filter.network = "fabric".into();
        assert!(filter.matches(tagged, None));
        assert!(!filter.matches(plain, related.get(plain.id)));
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
        assert!(snapshot.flows[1].vni.is_none());
        assert!(snapshot.flows[1].outer_source.is_none());
    }
}
