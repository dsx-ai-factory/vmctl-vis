// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topology {
    pub name: String,
    pub version: String,
    pub source: String,
    pub nodes: Vec<Node>,
    pub diagnostics: Vec<String>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Machine,
    Network,
    ExternalNetwork,
    Device,
    Volume,
    Interface,
    Egress,
    Image,
    Missing,
}

impl NodeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Machine => "VM declaration",
            Self::Network => "Owned L2 network",
            Self::ExternalNetwork => "External L2 reference",
            Self::Device => "Native device",
            Self::Volume => "Persistent volume",
            Self::Interface => "External interface",
            Self::Egress => "Per-VM egress",
            Self::Image => "Image build",
            Self::Missing => "Missing reference",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    /// Manifest identity, not a runtime UUID.
    pub id: String,
    pub name: String,
    pub kind: NodeKind,
    pub resources: Vec<crate::ResourceId>,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub value: String,
}

impl Field {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Nic,
    Device,
    Volume,
    Link,
    Egress,
    Dependency,
    Power,
    Image,
}

impl EdgeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nic => "NIC",
            Self::Device => "Device binding",
            Self::Volume => "Volume attachment",
            Self::Link => "Host link",
            Self::Egress => "Egress",
            Self::Dependency => "Depends on",
            Self::Power => "Power target",
            Self::Image => "Image",
        }
    }
    pub fn is_relationship(self) -> bool {
        matches!(self, Self::Dependency | Self::Power)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub label: String,
    pub fields: Vec<Field>,
}

impl Topology {
    /// Count outgoing NIC connections on their VM or device, including parallel NICs.
    /// Use the complete topology when counts must survive visibility filtering.
    pub fn nic_counts(&self) -> BTreeMap<String, usize> {
        profiling::scope!("topology.nic_counts");
        let mut counts: BTreeMap<_, _> = self.nodes.iter().map(|n| (n.id.clone(), 0)).collect();
        for edge in self.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
            *counts.entry(edge.from.clone()).or_default() += 1;
        }
        counts
    }

    pub fn validate(&self) -> Result<()> {
        profiling::scope!("topology.validate");
        ensure!(!self.name.is_empty(), "stack has no name");
        let mut ids = HashSet::new();
        for n in &self.nodes {
            ensure!(
                !n.id.is_empty() && !n.name.is_empty(),
                "node is missing its identity"
            );
            ensure!(ids.insert(&n.id), "duplicate topology node: {}", n.id);
        }
        let mut edge_ids = HashSet::new();
        for edge in &self.edges {
            ensure!(
                edge_ids.insert(&edge.id),
                "duplicate topology edge: {}",
                edge.id
            );
            ensure!(
                ids.contains(&edge.from) && ids.contains(&edge.to),
                "{} references a missing resource",
                edge.id
            );
        }
        Ok(())
    }
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn short_name<'a>(&self, name: &'a str) -> &'a str {
        name.strip_prefix(&format!("{}-", self.name))
            .unwrap_or(name)
    }
}
