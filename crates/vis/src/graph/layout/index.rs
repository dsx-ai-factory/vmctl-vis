// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use vmctl_vis_core::{Edge, EdgeKind, Node, Topology};

/// Per-preparation adjacency preserves declaration order within every list.
pub(super) struct TopologyIndex<'a> {
    pub nodes: BTreeMap<&'a str, &'a Node>,
    pub outgoing: BTreeMap<&'a str, Vec<&'a Edge>>,
    pub incoming: BTreeMap<&'a str, Vec<&'a Edge>>,
    pub incident: BTreeMap<&'a str, Vec<&'a Edge>>,
    pub nic_counts: BTreeMap<&'a str, usize>,
    /// The machine behind each device binding, keyed by the binding's edge ID
    /// without its kind prefix. A native NIC shares that key with its binding.
    binding_hosts: BTreeMap<&'a str, &'a str>,
}

impl<'a> TopologyIndex<'a> {
    pub fn new(topology: &'a Topology) -> Self {
        let mut index = Self {
            nodes: topology
                .nodes
                .iter()
                .map(|node| (node.id.as_str(), node))
                .collect(),
            outgoing: BTreeMap::new(),
            incoming: BTreeMap::new(),
            incident: BTreeMap::new(),
            nic_counts: BTreeMap::new(),
            binding_hosts: BTreeMap::new(),
        };
        for edge in &topology.edges {
            index.outgoing.entry(&edge.from).or_default().push(edge);
            index.incoming.entry(&edge.to).or_default().push(edge);
            index.incident.entry(&edge.from).or_default().push(edge);
            if edge.to != edge.from {
                index.incident.entry(&edge.to).or_default().push(edge);
            }
            if edge.kind == EdgeKind::Nic {
                *index.nic_counts.entry(&edge.from).or_default() += 1;
            }
            if edge.kind == EdgeKind::Device
                && let Some(binding) = edge.id.strip_prefix("binding:")
            {
                index.binding_hosts.insert(binding, &edge.from);
            }
        }
        index
    }

    pub fn outgoing(&self, id: &str) -> impl Iterator<Item = &'a Edge> + '_ {
        self.outgoing.get(id).into_iter().flatten().copied()
    }

    pub fn incoming(&self, id: &str) -> impl Iterator<Item = &'a Edge> + '_ {
        self.incoming.get(id).into_iter().flatten().copied()
    }

    pub fn incident(&self, id: &str) -> impl Iterator<Item = &'a Edge> + '_ {
        self.incident.get(id).into_iter().flatten().copied()
    }

    /// The machine whose binding declares a device's native NIC.
    pub fn nic_host(&self, edge: &Edge) -> Option<&'a str> {
        self.binding_hosts
            .get(edge.id.strip_prefix("device-nic:")?)
            .copied()
    }
}
