// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Reuse graph preparation across camera-only frames. Topology vectors and
//! position maps remain mutable, so compare exact snapshots rather than pointer
//! identity or lengths; same-size edits and restored/filtered documents matter.

use super::*;
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct PreparedTopology {
    source: Arc<Topology>,
    lookups: Arc<Lookups>,
}

#[derive(Clone)]
pub(super) struct VisibleCache {
    source: Arc<Topology>,
    hidden: BTreeSet<ResourceId>,
    focus_set: focus_set::FocusSet,
    visible: Arc<Topology>,
}

impl Graph {
    pub(super) fn represents_topology(&self, source: &Arc<Topology>, t: &Topology) -> bool {
        std::ptr::eq(source.as_ref(), t)
            || self.visible_cache.borrow().as_ref().is_some_and(|cache| {
                Arc::ptr_eq(&cache.source, source) && std::ptr::eq(cache.visible.as_ref(), t)
            })
    }

    pub(super) fn shared_topology(&self, t: &Topology) -> Arc<Topology> {
        if let Some(cache) = self.prepared_topology.borrow().as_ref()
            && std::ptr::eq(cache.source.as_ref(), t)
        {
            return Arc::clone(&cache.source);
        }
        if let Some(cache) = self.visible_cache.borrow().as_ref()
            && std::ptr::eq(cache.visible.as_ref(), t)
        {
            return Arc::clone(&cache.visible);
        }
        Arc::new(t.clone())
    }

    /// Prepare indexes once before rendering panels. Retaining the source Arc
    /// makes identity validation sound even when callers use Arc::make_mut.
    pub(crate) fn prepare_topology(&self, t: &Arc<Topology>) {
        let mut prepared = self.prepared_topology.borrow_mut();
        if prepared
            .as_ref()
            .is_some_and(|cache| Arc::ptr_eq(&cache.source, t))
        {
            return;
        }
        profiling::scope!("graph.prepare_topology");
        *prepared = Some(PreparedTopology {
            source: Arc::clone(t),
            lookups: Arc::new(Lookups::new(t)),
        });
    }

    /// Share the prepared view between controls and the canvas without cloning
    /// every node's fields and every edge on each pan or zoom frame.
    #[cfg(test)]
    pub(crate) fn cached_visible_topology(&self, t: &Topology) -> Arc<Topology> {
        self.cached_visible(t, || Arc::new(t.clone()))
    }

    pub(crate) fn cached_visible_topology_shared(&self, t: &Arc<Topology>) -> Arc<Topology> {
        self.prepare_topology(t);
        self.cached_visible(t, || Arc::clone(t))
    }

    fn cached_visible(
        &self,
        t: &Topology,
        source: impl FnOnce() -> Arc<Topology>,
    ) -> Arc<Topology> {
        profiling::scope!("graph.visible_topology.cached");
        if let Some(cache) = self.visible_cache.borrow().as_ref()
            && (std::ptr::eq(cache.source.as_ref(), t) || cache.source.as_ref() == t)
            && cache.hidden == self.hidden
            && cache.focus_set.view_eq(&self.focus_set)
        {
            return Arc::clone(&cache.visible);
        }
        profiling::scope!("graph.visible_topology.rebuild");
        let source = source();
        let visible = if self.hidden.is_empty() && !self.focus_set.isolating() {
            Arc::clone(&source)
        } else {
            Arc::new(self.visible_topology(t))
        };
        *self.visible_cache.borrow_mut() = Some(VisibleCache {
            source,
            hidden: self.hidden.clone(),
            focus_set: self.focus_set.clone(),
            visible: Arc::clone(&visible),
        });
        visible
    }
}

#[derive(Clone)]
struct Inputs {
    topology: Arc<Topology>,
    nic_counts: Arc<BTreeMap<String, usize>>,
    lookups: Arc<Lookups>,
}

impl Inputs {
    fn new(graph: &Graph, t: &Topology, nic_counts: &BTreeMap<String, usize>) -> Self {
        let topology = graph
            .visible_cache
            .borrow()
            .as_ref()
            .filter(|cache| std::ptr::eq(cache.visible.as_ref(), t))
            .map(|cache| Arc::clone(&cache.visible))
            .unwrap_or_else(|| Arc::new(t.clone()));
        Self {
            topology,
            nic_counts: Arc::new(nic_counts.clone()),
            lookups: Arc::new(Lookups::new(t)),
        }
    }

    fn matches(&self, t: &Topology, nic_counts: &BTreeMap<String, usize>) -> bool {
        // Identity is safe only for this owned Arc: retaining it prevents
        // mutation through Arc::get_mut, and make_mut creates a new allocation.
        // Unshared/public Topology values still receive exact content checks.
        (std::ptr::eq(self.topology.as_ref(), t) || self.topology.as_ref() == t)
            && self.nic_counts.as_ref() == nic_counts
    }
}

pub(super) struct Lookups {
    nodes: HashMap<String, usize>,
    edges: HashMap<String, usize>,
    resources: HashMap<ResourceId, Vec<usize>>,
    traffic: std::sync::OnceLock<traffic::AttachmentIndex>,
    pub(super) network_members: HashMap<String, BTreeSet<String>>,
    pub(super) network_nics: HashMap<String, usize>,
}

impl Lookups {
    fn new(t: &Topology) -> Self {
        let mut network_members = HashMap::<String, BTreeSet<String>>::new();
        let mut network_nics = HashMap::<String, usize>::new();
        for edge in &t.edges {
            if edge.kind == EdgeKind::Nic {
                network_members
                    .entry(edge.to.clone())
                    .or_default()
                    .insert(edge.from.clone());
                *network_nics.entry(edge.to.clone()).or_default() += 1;
            }
        }
        Self {
            nodes: t
                .nodes
                .iter()
                .enumerate()
                .map(|(index, node)| (node.id.clone(), index))
                .collect(),
            edges: t
                .edges
                .iter()
                .enumerate()
                .map(|(index, edge)| (edge.id.clone(), index))
                .collect(),
            resources: {
                let mut resources = HashMap::<ResourceId, Vec<usize>>::new();
                for (index, node) in t.nodes.iter().enumerate() {
                    for resource in &node.resources {
                        resources.entry(resource.clone()).or_default().push(index);
                    }
                }
                resources
            },
            traffic: Default::default(),
            network_members,
            network_nics,
        }
    }

    pub(super) fn node<'a>(&self, t: &'a Topology, id: &str) -> Option<&'a Node> {
        // Helpers may be called without scene() after a public vector edit.
        // Validate the indexed identity and fall back to a scan in that case.
        self.nodes
            .get(id)
            .and_then(|&index| t.nodes.get(index))
            .filter(|node| node.id == id)
            .or_else(|| t.node(id))
    }

    pub(super) fn snapshot_node<'a>(&self, t: &'a Topology, id: &str) -> Option<&'a Node> {
        self.nodes.get(id).and_then(|&index| t.nodes.get(index))
    }

    pub(super) fn edge<'a>(&self, t: &'a Topology, id: &str) -> Option<&'a Edge> {
        self.edges
            .get(id)
            .and_then(|&index| t.edges.get(index))
            .filter(|edge| edge.id == id)
            .or_else(|| t.edges.iter().find(|edge| edge.id == id))
    }

    pub(super) fn snapshot_edge<'a>(&self, t: &'a Topology, id: &str) -> Option<&'a Edge> {
        self.edges.get(id).and_then(|&index| t.edges.get(index))
    }

    pub(super) fn traffic(&self, t: &Topology) -> &traffic::AttachmentIndex {
        self.traffic
            .get_or_init(|| traffic::AttachmentIndex::new(t, self))
    }
}

impl Graph {
    pub(super) fn topology_lookups(&self, t: &Topology) -> Arc<Lookups> {
        if let Some(cache) = self.prepared_topology.borrow().as_ref()
            && std::ptr::eq(cache.source.as_ref(), t)
        {
            return Arc::clone(&cache.lookups);
        }
        if let Some(cache) = self.scene_cache.borrow().as_ref()
            && (std::ptr::eq(cache.inputs.topology.as_ref(), t)
                || cache.inputs.topology.as_ref() == t)
        {
            return Arc::clone(&cache.inputs.lookups);
        }
        Arc::new(Lookups::new(t))
    }

    pub(super) fn indexed_node<'a>(&self, t: &'a Topology, id: &str) -> Option<&'a Node> {
        if let Some(cache) = self.prepared_topology.borrow().as_ref()
            && std::ptr::eq(cache.source.as_ref(), t)
        {
            return cache
                .lookups
                .nodes
                .get(id)
                .and_then(|&index| t.nodes.get(index));
        }
        self.scene_cache.borrow().as_ref().map_or_else(
            || t.node(id),
            |cache| {
                if std::ptr::eq(cache.inputs.topology.as_ref(), t) {
                    cache.lookups().snapshot_node(t, id)
                } else {
                    cache.lookups().node(t, id)
                }
            },
        )
    }

    pub(super) fn resource_nodes<'a>(&self, t: &'a Topology, id: &ResourceId) -> Vec<&'a Node> {
        if let Some(cache) = self.prepared_topology.borrow().as_ref()
            && std::ptr::eq(cache.source.as_ref(), t)
        {
            return cache
                .lookups
                .resources
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|&index| t.nodes.get(index))
                .collect();
        }
        // Unprepared callers can mutate public vectors freely. Never reuse a
        // stale resource index merely because the node allocation is unchanged.
        t.nodes
            .iter()
            .filter(|node| node.resources.contains(id))
            .collect()
    }
}

#[derive(Clone)]
pub(super) struct SyncCache {
    inputs: Inputs,
    pub(super) overview_constraints: Arc<layout::OverviewConstraints>,
    group_columns: usize,
    positions: BTreeMap<String, Pos2>,
    focus_positions: BTreeMap<String, Pos2>,
    focused: Option<String>,
    bus_offsets: BTreeMap<String, f32>,
}

impl SyncCache {
    pub(super) fn inputs_match(&self, t: &Topology, nic_counts: &BTreeMap<String, usize>) -> bool {
        self.inputs.matches(t, nic_counts)
    }

    pub(super) fn overview_constraints(
        &self,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        group_columns: usize,
    ) -> Option<Arc<layout::OverviewConstraints>> {
        (self.group_columns == group_columns && self.inputs.matches(t, nic_counts))
            .then(|| Arc::clone(&self.overview_constraints))
    }

    pub(super) fn new(
        graph: &Graph,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        overview_constraints: Arc<layout::OverviewConstraints>,
    ) -> Self {
        let inputs = graph
            .sync_cache
            .as_ref()
            .filter(|cache| cache.inputs.matches(t, nic_counts))
            .map(|cache| cache.inputs.clone())
            .unwrap_or_else(|| Inputs::new(graph, t, nic_counts));
        Self {
            inputs,
            overview_constraints,
            group_columns: graph.group_columns,
            positions: graph.positions.clone(),
            focus_positions: graph.focus_positions.clone(),
            focused: graph.focused.clone(),
            bus_offsets: graph.bus_offsets.clone(),
        }
    }

    pub(super) fn matches(
        &self,
        graph: &Graph,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
    ) -> bool {
        self.group_columns == graph.group_columns
            && self.focused == graph.focused
            && self.bus_offsets == graph.bus_offsets
            && self.positions == graph.positions
            && self.focus_positions == graph.focus_positions
            && self.inputs.matches(t, nic_counts)
    }
}

#[derive(Clone)]
pub(super) struct SceneCache {
    inputs: Inputs,
    group_columns: usize,
    positions: BTreeMap<String, Pos2>,
    focus_positions: BTreeMap<String, Pos2>,
    focused: Option<String>,
    network_layout: NetworkLayout,
    show_all_networks: bool,
    bus_offsets: BTreeMap<String, f32>,
    focus_set: focus_set::FocusSet,
    edge_visibility: RefCell<Option<EdgeVisibility>>,
    pub(super) scene: Arc<Scene>,
}

#[derive(Clone)]
struct EdgeVisibility {
    hidden_links: BTreeSet<ResourceId>,
    show_dependencies: bool,
    visible: Arc<[bool]>,
}

impl SceneCache {
    pub(super) fn lookups(&self) -> &Arc<Lookups> {
        &self.inputs.lookups
    }

    pub(super) fn edge_visibility(&self, graph: &Graph) -> Arc<[bool]> {
        let mut cached = self.edge_visibility.borrow_mut();
        if let Some(cached) = cached.as_ref()
            && cached.hidden_links == graph.hidden_links
            && cached.show_dependencies == graph.show_dependencies
        {
            return Arc::clone(&cached.visible);
        }
        profiling::scope!("graph.edge_visibility.rebuild");
        // The scene owns an exact topology snapshot. Endpoint and projected
        // president checks need repeating only when connection controls change.
        let visible = self
            .inputs
            .topology
            .edges
            .iter()
            .map(|edge| graph.scene_edge_visible(edge, &self.inputs.topology, &self.scene))
            .collect::<Arc<[bool]>>();
        *cached = Some(EdgeVisibility {
            hidden_links: graph.hidden_links.clone(),
            show_dependencies: graph.show_dependencies,
            visible: Arc::clone(&visible),
        });
        visible
    }

    pub(super) fn new(
        graph: &Graph,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        scene: Arc<Scene>,
    ) -> Self {
        // sync has just captured these inputs in the canvas path. Share its
        // topology allocation, but still support standalone/export scene calls.
        let inputs = graph
            .sync_cache
            .as_ref()
            .filter(|cache| cache.inputs.matches(t, nic_counts))
            .map(|cache| cache.inputs.clone())
            .unwrap_or_else(|| Inputs::new(graph, t, nic_counts));
        Self {
            inputs,
            group_columns: graph.group_columns,
            positions: graph.positions.clone(),
            focus_positions: graph.focus_positions.clone(),
            focused: graph.focused.clone(),
            network_layout: graph.network_layout,
            show_all_networks: graph.show_all_networks,
            bus_offsets: graph.bus_offsets.clone(),
            focus_set: graph.focus_set.clone(),
            edge_visibility: Default::default(),
            scene,
        }
    }

    pub(super) fn matches(
        &self,
        graph: &Graph,
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
    ) -> bool {
        self.group_columns == graph.group_columns
            && self.network_layout == graph.network_layout
            && self.focused == graph.focused
            && self.show_all_networks == graph.show_all_networks
            // Focus membership only changes geometry when it reveals selected
            // networks in the bus overview. Compact/all-network views apply
            // highlighting while painting; isolation changes the topology.
            && (self.focused.is_some()
                || self.network_layout == NetworkLayout::Compact
                || self.show_all_networks
                || self.focus_set.view_eq(&graph.focus_set))
            && self.positions == graph.positions
            && self.focus_positions == graph.focus_positions
            && self.bus_offsets == graph.bus_offsets
            && self.inputs.matches(t, nic_counts)
    }
}
