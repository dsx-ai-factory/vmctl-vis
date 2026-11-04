// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Convert capture counters into rates once per snapshot, never per paint frame.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(crate) struct TrafficRate {
    pub flow: NetworkFlow,
    pub related: Option<RelatedVni>,
    pub bytes_per_second: f64,
    pub packets_per_second: f64,
}

#[derive(Default)]
pub(super) struct TrafficMeter {
    observed_at: Option<u64>,
    counters: BTreeMap<u64, (u64, u64)>,
    pub rates: Vec<TrafficRate>,
}

impl TrafficMeter {
    pub fn observe(&mut self, snapshot: &NetworkSnapshot) {
        profiling::scope!("network.observe");
        let previous = self.observed_at;
        self.rates.clear();
        if previous.is_some_and(|time| time >= snapshot.observed_at_ms) {
            return;
        }
        let related = RelatedTraffic::new(snapshot);
        if let Some(previous) = previous.filter(|time| *time < snapshot.observed_at_ms) {
            let seconds = (snapshot.observed_at_ms - previous) as f64 / 1000.;
            for flow in &snapshot.flows {
                // New bucket IDs may include historical rows. Only count rows
                // updated since the last observation, and only their new bytes.
                let counters = self.counters.get(&flow.id).copied();
                if counters.is_none() && flow.last_seen_ms <= previous {
                    continue;
                }
                let (bytes, packets) = counters.unwrap_or_default();
                let bytes = flow.bytes.saturating_sub(bytes);
                let packets = flow.packets.saturating_sub(packets);
                if bytes > 0 || packets > 0 {
                    self.rates.push(TrafficRate {
                        flow: flow.clone(),
                        related: related.get(flow.id),
                        bytes_per_second: bytes as f64 / seconds,
                        packets_per_second: packets as f64 / seconds,
                    });
                }
            }
        }
        // The first observation establishes a baseline, including on restart.
        // Replacing this map also bounds memory to the backend's flow retention.
        self.observed_at = Some(snapshot.observed_at_ms);
        self.counters = snapshot
            .flows
            .iter()
            .map(|f| (f.id, (f.bytes, f.packets)))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_count_deltas_and_new_buckets_without_replaying_history() {
        let mut meter = TrafficMeter::default();
        let mut flow = super::super::tests::flow();
        flow.last_seen_ms = 100;
        let mut snapshot = NetworkSnapshot {
            observed_at_ms: 200,
            flows: vec![flow.clone()],
            ..Default::default()
        };
        meter.observe(&snapshot);
        assert!(meter.rates.is_empty());
        snapshot.observed_at_ms = 700;
        snapshot.flows[0].last_seen_ms = 600;
        snapshot.flows[0].bytes += 1000;
        snapshot.flows[0].packets += 2;
        meter.observe(&snapshot);
        assert_eq!(meter.rates[0].bytes_per_second, 2000.);
        assert_eq!(meter.rates[0].packets_per_second, 4.);

        // A completed one-second bucket and its successor can coexist.
        flow.id = 2;
        flow.first_seen_ms = 1000;
        flow.last_seen_ms = 1100;
        flow.bytes = 3000;
        snapshot.observed_at_ms = 1200;
        snapshot.flows.push(flow.clone());
        meter.observe(&snapshot);
        assert_eq!(meter.rates.len(), 1);
        assert_eq!(meter.rates[0].bytes_per_second, 6000.);
        snapshot.observed_at_ms = 1600;
        meter.observe(&snapshot);
        assert!(meter.rates.is_empty());
        meter.observe(&snapshot);
        assert!(meter.rates.is_empty());

        // Eviction does not subtract traffic or cause retained rows to replay.
        snapshot.flows.remove(0);
        snapshot.observed_at_ms = 2000;
        meter.observe(&snapshot);
        assert!(meter.rates.is_empty());
        assert_eq!(meter.counters.len(), 1);
    }

    #[test]
    fn counter_deltas_survive_timestamp_ties_and_out_of_order_snapshots() {
        let mut meter = TrafficMeter::default();
        let mut snapshot = NetworkSnapshot {
            observed_at_ms: 100,
            flows: vec![super::super::tests::flow()],
            ..Default::default()
        };
        meter.observe(&snapshot);
        let old = snapshot.clone();
        snapshot.observed_at_ms = 600;
        // Packet timestamps can precede ingestion; counters remain authoritative.
        snapshot.flows[0].bytes += 500;
        snapshot.flows[0].packets += 5;
        meter.observe(&snapshot);
        assert_eq!(meter.rates[0].bytes_per_second, 1000.);
        meter.observe(&old);
        assert!(meter.rates.is_empty());
        snapshot.observed_at_ms = 1100;
        snapshot.flows[0].bytes += 500;
        meter.observe(&snapshot);
        assert_eq!(meter.rates[0].bytes_per_second, 1000.);
    }
}
