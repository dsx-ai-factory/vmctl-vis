// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Packet assertions compare counters from the same capture, never wall clocks
//! across hosts. Retained historical rows contribute only their counter delta.
use crate::config::NetworkExpect;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use vmctl_viz_vis::automation::NetworkSnapshot;

pub(crate) struct Baseline {
    observed: u64,
    packets: BTreeMap<u64, u64>,
    evicted: u64,
}

impl Baseline {
    pub fn new(snapshot: &NetworkSnapshot) -> Self {
        Self {
            observed: snapshot.observed_at_ms,
            packets: snapshot.flows.iter().map(|f| (f.id, f.packets)).collect(),
            evicted: snapshot.evicted_flows,
        }
    }
    pub fn evidence(&self, snapshot: &NetworkSnapshot, expect: &NetworkExpect) -> Result<Value> {
        // Eviction can reduce this lower bound, but cannot fabricate packets.
        ensure!(
            snapshot.evicted_flows >= self.evicted,
            "capture flow counter reset"
        );
        ensure!(
            snapshot.observed_at_ms >= self.observed,
            "capture clock moved backwards"
        );
        let mut matched = Vec::new();
        let mut packets = 0u64;
        for flow in &snapshot.flows {
            let previous = self.packets.get(&flow.id).copied().unwrap_or(0);
            ensure!(flow.packets >= previous, "capture packet counter reset");
            let delta = flow.packets - previous;
            if delta > 0
                && expect.network.as_ref().is_none_or(|n| n == &flow.network)
                && expect
                    .source_vm
                    .as_deref()
                    .is_none_or(|vm| Some(vm) == flow.source.vm.as_deref())
                && expect
                    .destination_vm
                    .as_deref()
                    .is_none_or(|vm| Some(vm) == flow.destination.vm.as_deref())
                && expect
                    .protocol
                    .as_ref()
                    .is_none_or(|p| p.eq_ignore_ascii_case(&flow.protocol))
                && expect
                    .source_ip
                    .as_ref()
                    .is_none_or(|ip| Some(ip.as_str()) == flow.source.ip.as_deref())
                && expect
                    .destination_ip
                    .as_ref()
                    .is_none_or(|ip| Some(ip.as_str()) == flow.destination.ip.as_deref())
                && expect
                    .destination_port
                    .is_none_or(|p| Some(p) == flow.destination.port)
                && expect.vni.is_none_or(|v| Some(v) == flow.vni)
            {
                packets = packets.saturating_add(delta);
                matched.push(json!({"flow":flow, "packets":delta}));
            }
        }
        Ok(json!({
            "baseline_observed_at_ms":self.observed, "observed_at_ms":snapshot.observed_at_ms,
            "packets":packets, "min_packets":expect.min_packets, "flows":matched,
            "evicted_flows_since_baseline":snapshot.evicted_flows - self.evicted,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_packets_do_not_pass_but_counter_deltas_and_new_flows_do() {
        let mut snapshot: NetworkSnapshot = serde_json::from_value(json!({
            "observed_at_ms":100, "links":[], "evicted_flows":0,
            "flows":[{
                "id":1, "network":"fabric", "first_seen_ms":10, "last_seen_ms":20,
                "source":{"mac":"a", "ip":"10.0.0.1"}, "destination":{"mac":"b", "ip":"10.0.0.2", "port":80},
                "protocol":"TCP", "vni":3, "packets":100, "bytes":1000
            }]
        })).unwrap();
        let mut expect: NetworkExpect = serde_json::from_value(json!({
            "capture":"traffic", "destination_port":80, "vni":3, "min_packets":3
        }))
        .unwrap();
        let baseline = Baseline::new(&snapshot);
        snapshot.observed_at_ms = 200;
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 0);
        snapshot.flows[0].packets += 2;
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 2);
        let mut new = snapshot.flows[0].clone();
        new.id = 2;
        new.packets = 1;
        snapshot.flows.push(new);
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 3);
        expect.destination_vm = Some("tor2".into());
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 0);
        snapshot.flows[1].destination.vm = Some("tor2".into());
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 1);
        expect.source_vm = Some("tor1".into());
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 0);
        snapshot.flows[1].source.vm = Some("tor1".into());
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 1);
        expect.source_vm = None;
        expect.destination_vm = None;
        snapshot.flows[1].vni = None;
        assert_eq!(baseline.evidence(&snapshot, &expect).unwrap()["packets"], 2);
        snapshot.flows.remove(0);
        snapshot.evicted_flows = 1;
        let evidence = baseline.evidence(&snapshot, &expect).unwrap();
        assert_eq!(evidence["packets"], 0);
        assert_eq!(evidence["evicted_flows_since_baseline"], 1);
    }
}
