// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{BTreeMap, BTreeSet};
use vmctl_vis_core::{EdgeKind, Node, NodeKind, Topology};
mod index;
use index::TopologyIndex;
mod spatial;
pub(super) use spatial::{PlacementIndex, RectIndex};
mod tracks;
use tracks::Tracks;
mod vacancies;
use vacancies::Vacancies;

pub(super) const CARD_SIZE: Vec2 = vec2(210.0, 84.0);
/// A docked device plugs into the right edge of its host.
pub(super) const DEVICE_WIDTH: f32 = 160.0;
/// A standard host holds this many docked devices before it grows taller.
const DOCK_CAPACITY: usize = 3;
const DOCK_GAP: f32 = 2.0;
pub(super) const COLUMN: f32 = 260.0;
pub(super) const HEADER_WIDTH: f32 = 250.0;
/// Clearance between a dock and the first cable lane beside it, and between lanes.
pub(super) const DOCK_GUTTER: f32 = 12.0;
const LANE_PITCH: f32 = 8.0;
/// A shared device's tie runs between a dock and its first cable lane, and
/// this far below the row it passes under.
const TIE_INSET: f32 = DOCK_GUTTER / 2.0;
const TIE_DEPTH: f32 = 20.0;
/// Half the length of the seam crossing kept for a docked binding's traffic.
const JOINT_REACH: f32 = 16.0;
const ROW: f32 = 128.0;
const DEVICE_ROW: f32 = 160.0;
const UPSTREAM_Y: f32 = -208.0;

pub(super) fn is_network(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::Network | NodeKind::ExternalNetwork)
}

pub(super) fn members<'a>(t: &'a Topology, network: &str) -> BTreeSet<&'a str> {
    t.edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Nic && e.to == network)
        .map(|e| e.from.as_str())
        .collect()
}

pub(super) fn network_members(t: &Topology) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut members = BTreeMap::<&str, BTreeSet<&str>>::new();
    for edge in t.edges.iter().filter(|edge| edge.kind == EdgeKind::Nic) {
        members.entry(&edge.to).or_default().insert(&edge.from);
    }
    members
}

fn endpoint_order<'a>(t: &'a Topology, counts: &BTreeMap<String, usize>) -> Vec<&'a Node> {
    let mut machines: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                NodeKind::Machine | NodeKind::Device | NodeKind::Missing
            )
        })
        .collect();
    machines.sort_by_key(|n| (std::cmp::Reverse(counts[n.id.as_str()]), &n.id));
    machines
}

/// Each network is represented by its attached node with the most total NICs.
/// A stable ID tie-break keeps the election independent of declaration order.
pub(super) fn presidents(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
) -> BTreeMap<String, String> {
    let mut presidents = BTreeMap::<String, String>::new();
    for edge in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
        presidents
            .entry(edge.to.clone())
            .and_modify(|president| {
                if counts[edge.from.as_str()] > counts[president.as_str()]
                    || (counts[edge.from.as_str()] == counts[president.as_str()]
                        && edge.from < *president)
                {
                    *president = edge.from.clone();
                }
            })
            .or_insert_with(|| edge.from.clone());
    }
    presidents
}

/// An upstream node leads a network into a rack group or serves dependencies
/// from multiple racks. Singleton networks alone confer no upstream role.
pub(super) fn upstream_nodes(
    t: &Topology,
    presidents: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    let memberships: Vec<_> = rack_memberships(t)
        .into_iter()
        .filter(|group| group.len() > 1)
        .collect();
    let grouped: BTreeSet<_> = memberships.iter().flatten().cloned().collect();
    let mut upstream: BTreeSet<_> = t
        .edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Nic && grouped.contains(&edge.from))
        .filter_map(|edge| presidents.get(&edge.to))
        .filter(|president| !grouped.contains(*president))
        .cloned()
        .collect();
    let owners: BTreeMap<_, _> = memberships
        .iter()
        .enumerate()
        .flat_map(|(index, members)| members.iter().map(move |id| (id.as_str(), index)))
        .collect();
    let machines: BTreeSet<_> = t
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Machine)
        .map(|node| node.id.as_str())
        .collect();
    let mut dependents = BTreeMap::<&str, BTreeSet<usize>>::new();
    for edge in t
        .edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Dependency)
    {
        if let Some(&owner) = owners.get(edge.from.as_str())
            && !grouped.contains(&edge.to)
            && machines.contains(edge.to.as_str())
        {
            dependents.entry(&edge.to).or_default().insert(owner);
        }
    }
    upstream.extend(
        dependents
            .into_iter()
            .filter(|(_, groups)| groups.len() > 1)
            .map(|(id, _)| id.to_owned()),
    );
    upstream
}

/// Host height for a stack of docked devices.
fn dock_height(devices: usize) -> f32 {
    CARD_SIZE
        .y
        .max(devices as f32 * CARD_SIZE.y / DOCK_CAPACITY as f32)
}

/// The widest spread of the cable lanes beside a column of docks.
const LANE_SPAN: f32 = 120.0;

/// Spacing of the cable lanes beside a column of docks: closer once the
/// column carries more cables than fit at the standard pitch.
fn lane_pitch(cables: usize) -> f32 {
    LANE_PITCH.min(LANE_SPAN / cables.max(1) as f32)
}

/// Docks whose right edges line up share one gutter, and so one set of lanes.
fn dock_column(right: f32) -> i64 {
    (right * 2.0).round() as i64
}

/// Marks the key of a further card of a shared device.
const COPY_MARK: char = '\u{1f}';

/// The key of the card that shows a shared device in the dock of a host other
/// than its home. Node IDs start with their kind, so a key that starts with a
/// control character is never one, and the length keeps the device apart from
/// the host.
fn copy_key(device: &str, host: &str) -> String {
    format!("{COPY_MARK}{}{COPY_MARK}{device}{host}", device.len())
}

/// The room each host's dock takes: the devices it must hold, counted from
/// the dock's standard capacity. Placement depends on nothing else about it.
pub(super) fn dock_footprints(t: &Topology) -> BTreeMap<String, usize> {
    let devices: BTreeSet<&str> = t
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Device)
        .map(|node| node.id.as_str())
        .collect();
    let mut hosts = BTreeMap::<&str, BTreeSet<&str>>::new();
    for edge in t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Device && devices.contains(e.to.as_str()))
    {
        hosts.entry(&edge.from).or_default().insert(&edge.to);
    }
    hosts
        .into_iter()
        .map(|(host, devices)| (host.to_owned(), devices.len().max(DOCK_CAPACITY)))
        .collect()
}

/// Docks among placed cards. A device plugs into every host bound to it.
struct Docks<'a> {
    /// Each host with the devices plugged into it, in ID order.
    stacks: BTreeMap<&'a str, Vec<&'a str>>,
    /// The host whose dock holds the card filed under the device's own ID: the
    /// rightmost one. The device's other hosts hold copies of it.
    homes: BTreeMap<&'a str, &'a str>,
}

impl Docks<'_> {
    /// Height a host gains beyond a standard card to hold its docked devices.
    fn growth(&self, host: &str) -> f32 {
        self.stacks
            .get(host)
            .map_or(0.0, |devices| dock_height(devices.len()) - CARD_SIZE.y)
    }

    /// The key of the card that shows `device` in the dock of `host`.
    fn card(&self, device: &str, host: &str) -> String {
        if self.homes.get(device).is_some_and(|home| *home == host) {
            device.to_owned()
        } else {
            copy_key(device, host)
        }
    }
}

/// A host card and the slots of its docked devices, stacked flush against its
/// right edge. The host keeps its top edge, so a taller dock never leaves its row.
fn dock(host: Pos2, devices: usize) -> (Rect, Vec<Rect>) {
    let body = Rect::from_min_size(card(host).min, vec2(CARD_SIZE.x, dock_height(devices)));
    let pitch = (body.height() + DOCK_GAP) / devices.max(1) as f32;
    let slots = (0..devices)
        .map(|i| {
            let top = body.top() + i as f32 * pitch;
            Rect::from_min_max(
                pos2(body.right(), top),
                pos2(
                    body.right() + DEVICE_WIDTH,
                    (top + pitch - DOCK_GAP).min(body.bottom()),
                ),
            )
        })
        .collect();
    (body, slots)
}

/// Every bound device docks into each of its placed hosts, in ID order.
fn device_docks<'a, H: Iterator<Item = &'a str>>(
    bindings: impl Iterator<Item = (&'a str, H)>,
    positions: &BTreeMap<String, Pos2>,
) -> Docks<'a> {
    let mut docks = Docks {
        stacks: BTreeMap::new(),
        homes: BTreeMap::new(),
    };
    for (device, hosts) in bindings {
        let mut hosts: Vec<_> = hosts.filter(|host| positions.contains_key(*host)).collect();
        hosts.sort_unstable();
        hosts.dedup();
        if let Some(home) = hosts
            .iter()
            .copied()
            .max_by(|a, b| positions[*a].x.total_cmp(&positions[*b].x).then(a.cmp(b)))
        {
            docks.homes.insert(device, home);
        }
        for host in hosts {
            docks.stacks.entry(host).or_default().push(device);
        }
    }
    docks
}

/// Card rectangles for placed resources, including grown hosts, their docked
/// devices and the copies of shared devices.
fn card_rects(positions: &BTreeMap<String, Pos2>, docks: &Docks<'_>) -> BTreeMap<String, Rect> {
    let mut cards: BTreeMap<_, _> = positions
        .iter()
        .map(|(id, p)| (id.clone(), card(*p)))
        .collect();
    for (host, devices) in &docks.stacks {
        let (body, slots) = dock(positions[*host], devices.len());
        cards.insert((*host).to_owned(), body);
        for (device, slot) in devices.iter().zip(slots) {
            cards.insert(docks.card(device, host), slot);
        }
    }
    cards
}

/// Topology-only constraints needed when every overview card is already placed.
/// The graph retains this beside its immutable topology and NIC-count snapshot.
pub(super) struct OverviewConstraints {
    valid: BTreeSet<String>,
    expected_positions: usize,
    upstream: BTreeSet<String>,
    egress: BTreeSet<String>,
    top_order: Vec<String>,
    rack_order: Vec<String>,
    device_hosts: BTreeMap<String, BTreeSet<String>>,
}

impl OverviewConstraints {
    fn out_of_order(&self, positions: &BTreeMap<String, Pos2>) -> bool {
        [(true, &self.top_order), (false, &self.rack_order)]
            .into_iter()
            .any(|(top, order)| {
                order.windows(2).any(|pair| {
                    positions
                        .get(&pair[0])
                        .zip(positions.get(&pair[1]))
                        .is_some_and(|(a, b)| {
                            if top {
                                a.x >= b.x
                            } else {
                                a.y > b.y || (a.y == b.y && a.x >= b.x)
                            }
                        })
                })
            })
    }

    /// Docks among the placed cards: each host with the devices plugged into it.
    fn docks(&self, positions: &BTreeMap<String, Pos2>) -> Docks<'_> {
        device_docks(
            self.device_hosts
                .iter()
                .filter(|(device, _)| positions.contains_key(*device))
                .map(|(device, hosts)| (device.as_str(), hosts.iter().map(String::as_str))),
            positions,
        )
    }

    fn constrain(&self, positions: &mut BTreeMap<String, Pos2>) {
        // Shared infrastructure stays above the grid. Rack members retain their
        // row placement, including vertical movement when dragging a whole group.
        for (id, p) in positions.iter_mut() {
            if self.upstream.contains(id) {
                p.y = UPSTREAM_Y;
            } else {
                p.y = p.y.max(0.0);
            }
        }
        // A docked device has no placement of its own: it follows its hosts.
        // Its position records the card in its rightmost host's dock.
        let docks = self.docks(positions);
        let docked: BTreeMap<_, _> = docks
            .stacks
            .iter()
            .flat_map(|(host, devices)| {
                let (_, slots) = dock(positions[*host], devices.len());
                let docks = &docks;
                devices
                    .iter()
                    .zip(slots)
                    .filter(move |(device, _)| docks.homes[*device] == *host)
                    .map(|(device, slot)| ((*device).to_owned(), slot.center()))
            })
            .collect();
        // Egress stays below every card, including hosts grown by their docks.
        let floor = positions
            .iter()
            .filter(|(id, _)| !self.egress.contains(*id) && !docked.contains_key(*id))
            .map(|(id, p)| p.y + docks.growth(id) + ROW + 28.0)
            .fold(0.0, f32::max);
        positions.extend(docked);
        for (id, p) in positions.iter_mut() {
            if self.egress.contains(id) {
                p.y = p.y.max(floor);
            }
        }
    }

    /// Leave incomplete or reordered layouts untouched for the full placement
    /// path. In particular, do not clamp before that path checks leader order.
    pub(super) fn sync_existing(&self, positions: &mut BTreeMap<String, Pos2>) -> bool {
        profiling::scope!("layout.sync_overview.cached_constraints");
        if positions.len() != self.expected_positions
            || positions.keys().any(|id| !self.valid.contains(id))
            || self.out_of_order(positions)
        {
            return false;
        }
        self.constrain(positions);
        true
    }
}

// Components use actual topology relations, never names such as "host" or
// "bmc". Power pairs form the smallest unit; shared devices join these units.
fn components<'a>(ids: BTreeSet<&'a str>, links: &[(&'a str, &'a str)]) -> Vec<BTreeSet<&'a str>> {
    profiling::scope!("layout.components");
    let mut neighbors = BTreeMap::<&str, Vec<&str>>::new();
    for &(a, b) in links {
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    }
    let mut remaining = ids;
    let mut groups = Vec::new();
    while let Some(first) = remaining.pop_first() {
        let mut group = BTreeSet::from([first]);
        let mut pending = vec![first];
        while let Some(id) = pending.pop() {
            for &other in neighbors.get(id).into_iter().flatten() {
                if remaining.remove(other) {
                    group.insert(other);
                    pending.push(other);
                }
            }
        }
        groups.push(group);
    }
    groups
}

/// Undirected connected components over power targets and device bindings.
/// Walking both endpoints includes every VM sharing a device, recursively.
pub(super) fn rack_memberships(t: &Topology) -> Vec<BTreeSet<String>> {
    profiling::scope!("layout.rack_memberships");
    let links: Vec<_> = t
        .edges
        .iter()
        .filter(|e| matches!(e.kind, EdgeKind::Power | EdgeKind::Device))
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect();
    let linked: BTreeSet<_> = links.iter().flat_map(|&(a, b)| [a, b]).collect();
    let ids = t
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.kind, NodeKind::Machine | NodeKind::Device) || linked.contains(n.id.as_str())
        })
        .map(|n| n.id.as_str())
        .collect();
    components(ids, &links)
        .into_iter()
        .map(|group| group.into_iter().map(str::to_owned).collect())
        .collect()
}

struct ResourceGroup<'a> {
    ids: BTreeSet<&'a str>,
    owner: Option<&'a str>,
    priority: usize,
}

fn resource_groups<'a>(
    t: &'a Topology,
    index: &TopologyIndex<'a>,
    counts: &BTreeMap<String, usize>,
    presidents: &'a BTreeMap<String, String>,
) -> Vec<ResourceGroup<'a>> {
    profiling::scope!("layout.resource_groups");
    let machines = endpoint_order(t, counts);
    let elected: BTreeSet<_> = presidents.values().map(String::as_str).collect();
    let leaders: Vec<_> = machines
        .iter()
        .filter(|n| elected.contains(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    let ranks: BTreeMap<_, _> = leaders
        .iter()
        .enumerate()
        .map(|(rank, id)| (*id, rank))
        .collect();
    let memberships = rack_memberships(t);
    let mut groups: Vec<_> = memberships
        .iter()
        .map(|members| {
            members
                .iter()
                .map(|id| index.nodes[id.as_str()].id.as_str())
                .collect::<BTreeSet<_>>()
        })
        .map(|ids| {
            // A shared device takes precedence over network affiliation, keeping
            // its host/BMC groups together even when they use different networks.
            let owner = ids
                .iter()
                .copied()
                .filter(|id| ranks.contains_key(id))
                .min_by_key(|id| ranks[id])
                .or_else(|| {
                    let mut weights = BTreeMap::<&str, usize>::new();
                    for edge in ids
                        .iter()
                        .flat_map(|id| index.outgoing(id))
                        .filter(|e| e.kind == EdgeKind::Nic)
                    {
                        if let Some(president) = presidents.get(&edge.to) {
                            *weights.entry(president).or_default() += 1;
                        }
                    }
                    weights
                        .keys()
                        .copied()
                        .filter(|id| ranks.contains_key(id))
                        .min_by_key(|id| (std::cmp::Reverse(weights[id]), ranks[id]))
                });
            let priority = ids.iter().map(|id| counts[*id]).max().unwrap_or(0);
            ResourceGroup {
                ids,
                owner,
                priority,
            }
        })
        .collect();
    // Network affinity may point to a secondary hub in a rack. Use that rack's
    // first hub as the anchor, so the rack remains a single indivisible block.
    let owners: BTreeMap<_, _> = groups
        .iter()
        .filter_map(|g| g.owner.map(|owner| (g, owner)))
        .flat_map(|(g, owner)| {
            g.ids
                .iter()
                .filter(|id| ranks.contains_key(*id))
                .map(move |id| (*id, owner))
        })
        .collect();
    for group in &mut groups {
        group.owner = group.owner.map(|id| owners.get(id).copied().unwrap_or(id));
    }
    groups.sort_by_key(|g| {
        (
            g.owner.and_then(|id| ranks.get(id).copied()),
            !g.owner.is_some_and(|id| g.ids.contains(id)),
            std::cmp::Reverse(g.priority),
            *g.ids.first().unwrap(),
        )
    });
    groups
}

/// Bound devices of `ids`, each with the hosts it is bound to.
fn bindings<'a, 'i>(
    index: &'i TopologyIndex<'a>,
    ids: impl Iterator<Item = &'i str> + 'i,
) -> impl Iterator<Item = (&'a str, impl Iterator<Item = &'a str> + 'i)> + 'i {
    ids.filter_map(|id| index.nodes.get(id))
        .filter(|node| node.kind == NodeKind::Device)
        .map(|node| {
            (
                node.id.as_str(),
                index
                    .incoming(&node.id)
                    .filter(|edge| edge.kind == EdgeKind::Device)
                    .map(|edge| edge.from.as_str()),
            )
        })
}

/// Make room for docks inside a group: a free column beside every host, and
/// lower rows moved below any host that grew taller than a standard card.
fn reserve_docks(positions: &mut BTreeMap<String, Pos2>, docks: &Docks<'_>) {
    let mut hosts: Vec<_> = docks.stacks.keys().map(|host| positions[*host]).collect();
    // Right to left: a shift never moves a host that is still to be checked.
    hosts.sort_by(|a, b| b.x.total_cmp(&a.x).then(a.y.total_cmp(&b.y)));
    for host in hosts {
        let reach = CARD_SIZE.x + DEVICE_WIDTH + 24.0;
        if positions
            .values()
            .any(|p| p.y == host.y && p.x > host.x && p.x - host.x < reach)
        {
            for p in positions.values_mut().filter(|p| p.x > host.x) {
                p.x += COLUMN;
            }
        }
    }
    // Each row's tallest host decides how far the rows below it move.
    let mut rows = Vec::<(f32, f32)>::new();
    for host in docks.stacks.keys() {
        let growth = docks.growth(host);
        if growth > 0.0 {
            let y = positions[*host].y;
            match rows.iter_mut().find(|(row, _)| *row == y) {
                Some((_, tallest)) => *tallest = tallest.max(growth),
                None => rows.push((y, growth)),
            }
        }
    }
    if !rows.is_empty() {
        for p in positions.values_mut() {
            p.y += rows
                .iter()
                .filter(|(row, _)| *row < p.y)
                .map(|(_, growth)| growth)
                .sum::<f32>();
        }
    }
}

// Devices dock into their machines. Power-only controllers go below, so host
// traffic never has to wrap around a BMC card.
fn group_positions(
    index: &TopologyIndex<'_>,
    counts: &BTreeMap<String, usize>,
    group: &ResourceGroup<'_>,
    leaders: &BTreeSet<String>,
) -> BTreeMap<String, Pos2> {
    let mut positions = group_base_positions(index, counts, group, leaders);
    let docks = device_docks(bindings(index, group.ids.iter().copied()), &positions);
    reserve_docks(&mut positions, &docks);
    for (host, devices) in &docks.stacks {
        let (_, slots) = dock(positions[*host], devices.len());
        for (device, slot) in devices.iter().zip(slots) {
            if docks.homes[device] == *host {
                positions.insert((*device).to_owned(), slot.center());
            }
        }
    }
    positions
}

fn group_base_positions(
    index: &TopologyIndex<'_>,
    counts: &BTreeMap<String, usize>,
    group: &ResourceGroup<'_>,
    leaders: &BTreeSet<String>,
) -> BTreeMap<String, Pos2> {
    profiling::scope!("layout.group_positions");
    let power_links: Vec<_> = group
        .ids
        .iter()
        .flat_map(|id| index.outgoing(id))
        .filter(|e| e.kind == EdgeKind::Power)
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect();
    let controllers: BTreeSet<_> = power_links
        .iter()
        .map(|(from, _)| *from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|id| {
            group.ids.contains(id)
                && !leaders.contains(*id)
                && !index.incoming(id).any(|e| e.kind == EdgeKind::Power)
                && !index.incident(id).any(|e| e.kind == EdgeKind::Device)
        })
        .collect();
    // Devices take no grid cell here: group_positions docks them into their
    // hosts. This uses bindings, not model names or display metadata.
    let mut endpoints: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| index.nodes[id].kind == NodeKind::Machine && !controllers.contains(id))
        .collect();
    endpoints.sort_by_key(|id| (!leaders.contains(*id), std::cmp::Reverse(counts[*id]), *id));
    let devices: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| index.nodes[id].kind == NodeKind::Device)
        .collect();
    // A single host keeps its management row directly below its dock.
    if endpoints.len() == 1
        && !devices.is_empty()
        && group.ids.len() == 1 + devices.len() + controllers.len()
    {
        let mut positions = BTreeMap::from([(endpoints[0].to_owned(), pos2(0.0, 0.0))]);
        for (i, id) in controllers.into_iter().enumerate() {
            positions.insert(id.to_owned(), pos2(i as f32 * COLUMN, DEVICE_ROW));
        }
        return positions;
    }
    // Two machines sharing a board each dock a copy of it: the first one's
    // dock fills the column between them.
    if endpoints.len() == 2
        && (1..=2).contains(&devices.len())
        && group.ids.len() == endpoints.len() + devices.len() + controllers.len()
        && devices.iter().all(|device| {
            endpoints.iter().all(|vm| {
                index
                    .outgoing(vm)
                    .any(|e| e.kind == EdgeKind::Device && e.from == *vm && e.to == *device)
            })
        })
    {
        let mut positions = BTreeMap::from([
            (endpoints[0].to_owned(), pos2(0.0, 0.0)),
            (endpoints[1].to_owned(), pos2(2.0 * COLUMN, 0.0)),
        ]);
        let mut space = Vacancies::new(&positions, &[]);
        for id in controllers {
            let target = index
                .outgoing(id)
                .find(|edge| edge.kind == EdgeKind::Power)
                .unwrap()
                .to
                .as_str();
            let x = positions[target].x;
            space.place(&mut positions, id, pos2(x, DEVICE_ROW), 3);
        }
        return positions;
    }
    // Racks with both devices and controllers keep a taller row pitch.
    let row = if !controllers.is_empty() && !devices.is_empty() {
        DEVICE_ROW
    } else {
        ROW
    };
    let machines = group
        .ids
        .iter()
        .copied()
        .filter(|id| index.nodes[id].kind == NodeKind::Machine)
        .collect();
    let mut pairs = components(machines, &power_links);
    pairs.sort_by_cached_key(|pair| {
        (
            !group.owner.is_some_and(|id| pair.contains(id)),
            std::cmp::Reverse(pair.iter().map(|id| counts[*id]).max().unwrap_or(0)),
            *pair.first().unwrap(),
        )
    });
    let mut hubs: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| leaders.contains(*id) && index.nodes[id].kind != NodeKind::Device)
        .collect();
    hubs.sort_by_key(|id| (std::cmp::Reverse(counts[*id]), *id));
    let columns = ((pairs.len() as f32).sqrt().ceil().clamp(1.0, 4.0) as usize).max(hubs.len());
    let mut positions = BTreeMap::new();
    for (i, id) in hubs.iter().enumerate() {
        positions.insert((*id).to_owned(), pos2(i as f32 * COLUMN, 0.0));
    }
    let hub_slots: BTreeMap<_, _> = hubs
        .iter()
        .enumerate()
        .map(|(slot, &id)| (id, slot))
        .collect();
    let mut slots = BTreeMap::<usize, Vec<&str>>::new();
    let mut next_slot = hubs.len();
    for pair in &pairs {
        let slot = if let Some(slot) = pair.iter().filter_map(|id| hub_slots.get(id)).min() {
            *slot
        } else {
            let slot = next_slot;
            next_slot += 1;
            slot
        };
        let mut members: Vec<_> = pair
            .iter()
            .copied()
            .filter(|id| !leaders.contains(*id) && !controllers.contains(id))
            .collect();
        members.sort_by_cached_key(|id| {
            (
                !leaders.contains(*id),
                index
                    .outgoing(id)
                    .any(|edge| edge.kind == EdgeKind::Power && pair.contains(edge.to.as_str())),
                std::cmp::Reverse(counts[*id]),
                *id,
            )
        });
        slots.insert(slot, members);
    }
    let mut row_y = 0.0;
    let last_slot = slots.keys().next_back().copied().unwrap_or(0);
    for start in (0..=last_slot).step_by(columns) {
        let mut height = row;
        for col in 0..columns {
            if let Some(members) = slots.get(&(start + col)) {
                let offset = usize::from(start + col < hubs.len());
                for (i, id) in members.iter().enumerate() {
                    positions.insert(
                        (*id).to_owned(),
                        pos2(col as f32 * COLUMN, row_y + (i + offset) as f32 * row),
                    );
                }
                height = height.max((members.len() + offset) as f32 * row);
            }
        }
        row_y += height;
    }
    // Remaining members, such as a missing device source, sit below their peers.
    let others: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| {
            !matches!(index.nodes[id].kind, NodeKind::Machine | NodeKind::Device)
                && !positions.contains_key(*id)
        })
        .collect();
    let mut space = Vacancies::new(&positions, &[]);
    for id in others {
        let neighbors: Vec<_> = index
            .incoming(id)
            .filter(|e| e.kind == EdgeKind::Device)
            .filter_map(|e| positions.get(&e.from))
            .copied()
            .collect();
        let x = neighbors.iter().map(|p| p.x).sum::<f32>() / neighbors.len().max(1) as f32;
        let y = neighbors
            .iter()
            .map(|p| p.y + row)
            .fold(0.0, f32::max)
            .max(row_y);
        // Keep all cards on the same column grid, leaving clear cable gutters.
        space.place(&mut positions, id, pos2(x, y), columns);
    }
    let controller_y = positions.values().map(|p| p.y + row).fold(row_y, f32::max);
    for id in controllers {
        let targets: Vec<_> = index
            .outgoing(id)
            .filter(|edge| edge.kind == EdgeKind::Power)
            .filter_map(|edge| positions.get(&edge.to))
            .collect();
        let x = targets.iter().map(|p| p.x).sum::<f32>() / targets.len().max(1) as f32;
        space.place(&mut positions, id, pos2(x, controller_y), columns);
    }
    positions
}

#[cfg(test)]
fn place_near(
    positions: &mut BTreeMap<String, Pos2>,
    id: &str,
    preferred: Pos2,
    columns: usize,
    reserved: &[Rect],
) {
    Vacancies::new(positions, reserved).place(positions, id, preferred, columns);
}

pub(super) fn sync_overview(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
    positions: &mut BTreeMap<String, Pos2>,
    group_columns: usize,
) -> OverviewConstraints {
    profiling::scope!("layout.sync_overview");
    let (index, presidents, upstream, groups);
    let leaders: BTreeSet<String>;
    let mut owned_groups;
    let (order, top_order, rack_order): (Vec<_>, Vec<_>, Vec<_>);
    {
        profiling::scope!("layout.sync_overview.prelude");
        index = TopologyIndex::new(t);
        presidents = self::presidents(t, counts);
        leaders = presidents.values().cloned().collect();
        upstream = upstream_nodes(t, &presidents);
        groups = resource_groups(t, &index, counts, &presidents);
        owned_groups = BTreeMap::<Option<&str>, Vec<&ResourceGroup<'_>>>::new();
        let mut owner_groups = BTreeMap::new();
        for group in &groups {
            owned_groups.entry(group.owner).or_default().push(group);
            if let Some(owner) = group.owner
                && group.ids.contains(owner)
            {
                owner_groups.insert(owner, group);
            }
        }
        let machines = endpoint_order(t, counts);
        order = machines
            .iter()
            .filter(|n| leaders.contains(&n.id) && owner_groups.contains_key(n.id.as_str()))
            .map(|n| n.id.as_str())
            .collect();
        let hub_order: Vec<_> = order
            .iter()
            .flat_map(|owner| {
                let group = owner_groups[owner];
                let mut hubs: Vec<_> = group
                    .ids
                    .iter()
                    .copied()
                    .filter(|id| leaders.contains(*id))
                    .collect();
                hubs.sort_by_key(|id| (std::cmp::Reverse(counts[*id]), *id));
                hubs
            })
            .collect();
        top_order = machines
            .iter()
            .filter(|n| upstream.contains(&n.id))
            .map(|n| n.id.as_str())
            .collect();
        // A docked device follows its host; it has no row-major place to keep.
        rack_order = hub_order
            .into_iter()
            .filter(|id| !upstream.contains(*id) && index.nodes[*id].kind != NodeKind::Device)
            .collect();
    }
    // Only a declared device docks. A binding to a missing source keeps the
    // free card that reports it.
    let mut device_hosts = BTreeMap::<String, BTreeSet<String>>::new();
    for edge in t.edges.iter().filter(|e| {
        e.kind == EdgeKind::Device
            && index
                .nodes
                .get(e.to.as_str())
                .is_some_and(|node| node.kind == NodeKind::Device)
    }) {
        device_hosts
            .entry(edge.to.clone())
            .or_default()
            .insert(edge.from.clone());
    }
    let constraints = OverviewConstraints {
        device_hosts,
        valid: index
            .nodes
            .keys()
            .filter(|id| !presidents.contains_key(**id))
            .map(|id| (*id).to_owned())
            .collect(),
        expected_positions: t.nodes.len() - presidents.len(),
        upstream: upstream.clone(),
        egress: index
            .nodes
            .iter()
            .filter(|(_, node)| node.kind == NodeKind::Egress)
            .map(|(id, _)| (*id).to_owned())
            .collect(),
        top_order: top_order.iter().map(|id| (*id).to_owned()).collect(),
        rack_order: rack_order.into_iter().map(str::to_owned).collect(),
    };
    {
        profiling::scope!("layout.sync_overview.constraints");
        positions.retain(|id, _| constraints.valid.contains(id));
        if constraints.out_of_order(positions) {
            // Preserve row-major NIC priority within each tier without pulling
            // a rack member away from its power/device component.
            positions.clear();
        }
        constraints.constrain(positions);
    }
    if positions.len() == constraints.expected_positions {
        return constraints;
    }
    profiling::scope!("layout.sync_overview.placement");
    let mut blocks = Vec::new();
    for owner in order.iter().copied().map(Some).chain(std::iter::once(None)) {
        blocks.extend(
            owned_groups
                .get(&owner)
                .into_iter()
                .flatten()
                .filter(|g| !g.ids.iter().all(|id| upstream.contains(*id)))
                .map(|g| group_positions(&index, counts, g, &leaders))
                .filter(|p| !p.is_empty()),
        );
    }
    let group_columns = group_columns.clamp(1, 12).min(blocks.len().max(1));
    let stride = blocks
        .iter()
        .map(|block| {
            (block.values().map(|p| p.x).fold(0.0, f32::max) / COLUMN).round() as usize + 2
        })
        .max()
        .unwrap_or(1);
    let column = (group_columns * stride).saturating_sub(1).max(1);
    let mut desired = BTreeMap::new();
    let mut row_y = 0.0;
    for row in blocks.chunks(group_columns) {
        let mut next_y = row_y;
        for (column, block) in row.iter().enumerate() {
            let docks = constraints.docks(block);
            for (id, p) in block {
                let p = *p + vec2((column * stride) as f32 * COLUMN, row_y);
                // Docked devices end with their host, which may be taller.
                if !docks.homes.contains_key(id.as_str()) {
                    next_y = next_y.max(p.y + docks.growth(id) + ROW + 80.0);
                }
                desired.insert(id.clone(), p);
            }
        }
        row_y = next_y;
    }
    // Center the upstream tier over the racks it serves. It does not reserve
    // empty columns beside the compact rack boxes below.
    let docks = constraints.docks(&desired);
    let rects = card_rects(&desired, &docks);
    let reach = dock_cable_reach(&index, &presidents, &rects, &docks);
    let rack_bounds = groups
        .iter()
        .filter(|group| group.ids.len() > 1)
        .flat_map(|group| member_cards(group.ids.iter().copied(), &rects, &docks))
        .fold(Rect::NOTHING, Rect::union);
    let center = if rack_bounds.is_finite() {
        rack_bounds.center().x
    } else {
        0.0
    };
    for (index, id) in top_order.iter().enumerate() {
        let x = center + (index as f32 - (top_order.len() - 1) as f32 / 2.0) * COLUMN;
        desired.insert((*id).to_owned(), pos2(x, UPSTREAM_Y));
    }
    let reserved: Vec<_> = groups
        .iter()
        .filter(|group| group.ids.len() > 1)
        .map(|group| rack_box(group.ids.iter().copied(), &rects, &docks, &reach))
        .collect();
    // Volumes, image builds and host interfaces sit near their owners, without
    // forcing every device below every VM. Egress alone retains a bottom tier.
    let mut resources: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| !presidents.contains_key(&n.id) && !desired.contains_key(&n.id))
        .collect();
    resources.sort_by_key(|n| (n.kind == NodeKind::Egress, n.kind, &n.id));
    let mut space = Vacancies::new(&desired, &reserved);
    let mut egress_y = None;
    for node in resources {
        let neighbors: Vec<_> = index
            .incident(&node.id)
            .filter_map(|e| {
                let id = if e.from == node.id {
                    &e.to
                } else if e.to == node.id {
                    &e.from
                } else {
                    return None;
                };
                // A neighbour grown by its dock reaches further down.
                let id = presidents.get(id).unwrap_or(id);
                desired.get(id).map(|p| (*p, docks.growth(id)))
            })
            .collect();
        let x = neighbors.iter().map(|(p, _)| p.x).sum::<f32>() / neighbors.len().max(1) as f32;
        let y = if node.kind == NodeKind::Egress {
            // Egress is the final suffix, so every non-egress position is now
            // fixed. Additional egress resources share this same preferred tier.
            *egress_y.get_or_insert_with(|| {
                desired
                    .iter()
                    .filter(|(id, _)| {
                        index.nodes[id.as_str()].kind != NodeKind::Egress
                            && !docks.homes.contains_key(id.as_str())
                    })
                    .map(|(id, p)| p.y + docks.growth(id) + ROW)
                    .fold(0.0, f32::max)
            })
        } else {
            neighbors
                .iter()
                .map(|(p, growth)| p.y + growth + ROW)
                .fold(0.0, f32::max)
        };
        space.place(&mut desired, &node.id, pos2(x, y), column.max(1));
    }
    let mut occupied = PlacementIndex::default();
    for rect in card_rects(positions, &constraints.docks(positions)).into_values() {
        occupied.insert(rect.expand(24.0));
    }
    for (id, mut p) in desired {
        // The final constraint pass docks every bound device into its host.
        if constraints.device_hosts.contains_key(&id) {
            positions.entry(id).or_insert(p);
            continue;
        }
        if positions.contains_key(&id) {
            continue;
        }
        while occupied.intersects(card(p)) {
            if leaders.contains(&id) {
                p.x += COLUMN;
            } else {
                p.y += ROW;
            }
        }
        positions.insert(id, p);
        occupied.insert(card(p).expand(24.0));
    }
    constraints.constrain(positions);
    constraints
}

pub(super) fn sync_focus(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
    network: &str,
    positions: &mut BTreeMap<String, Pos2>,
) {
    profiling::scope!("layout.sync_focus");
    let index = TopologyIndex::new(t);
    let members = members(t, network);
    positions.retain(|id, _| members.contains(id.as_str()));
    let elected = presidents(t, counts).get(network).cloned();
    let machines: Vec<_> = endpoint_order(t, counts)
        .into_iter()
        .filter(|n| members.contains(n.id.as_str()) && Some(&n.id) != elected.as_ref())
        .collect();
    let top = positions
        .values()
        .map(|p| p.y)
        .reduce(f32::min)
        .unwrap_or(0.0);
    if let Some(id) = &elected {
        positions.entry(id.clone()).or_insert(pos2(COLUMN, top)).y = top;
    }
    for (id, p) in positions.iter_mut() {
        if Some(id) != elected.as_ref() {
            p.y = p.y.max(top + ROW);
        }
    }
    let mut y = top + ROW;
    let mut occupied = PlacementIndex::default();
    for (id, &p) in positions.iter() {
        occupied.insert(footprint(&index, id, p).expand(18.0));
    }
    for row in machines.chunks(3) {
        for (col, n) in row.iter().enumerate() {
            if positions.contains_key(&n.id) {
                continue;
            }
            let mut p = pos2(col as f32 * COLUMN, y);
            clear_focus_collisions(&occupied, &index, &n.id, &mut p);
            positions.insert(n.id.clone(), p);
            occupied.insert(footprint(&index, &n.id, p).expand(18.0));
        }
        y += row
            .iter()
            .map(|n| footprint(&index, &n.id, Pos2::ZERO).height())
            .fold(CARD_SIZE.y, f32::max)
            + 60.0;
    }
    // New NICs can make a card's port list taller. Reflow only colliding cards
    // so editing a member never hides another member's card or NIC labels.
    let mut ids: Vec<_> = positions.keys().cloned().collect();
    ids.sort_by(|a, b| {
        positions[a]
            .y
            .total_cmp(&positions[b].y)
            .then(positions[a].x.total_cmp(&positions[b].x))
    });
    let mut occupied = PlacementIndex::default();
    for id in ids {
        let p = positions.get_mut(&id).unwrap();
        clear_focus_collisions(&occupied, &index, &id, p);
        occupied.insert(footprint(&index, &id, *p).expand(18.0));
    }
}

fn clear_focus_collisions(
    occupied: &PlacementIndex,
    index: &TopologyIndex<'_>,
    id: &str,
    p: &mut Pos2,
) {
    while let Some(bottom) = occupied.intersection_bottom(footprint(index, id, *p)) {
        // Focus layout uses integral coordinates and a power-of-two row step.
        // Jump over a tall shared switch in one query, preserving exactly the
        // positions produced by repeated additions within f32's integer range.
        // Arbitrary dragged fractional coordinates retain the original steps.
        let mut steps = (((f64::from(bottom) - f64::from(card(*p).top())) / f64::from(ROW)).floor()
            + 1.0)
            .max(1.0) as f32;
        let mut next = p.y + steps * ROW;
        if p.y.fract() == 0.0 && p.y.abs() < 16_777_216.0 && next.abs() < 16_777_216.0 {
            // Estimate in f64 to avoid rounding a long distance up to the next
            // row, then retain the exact f32 rectangle boundary predicate.
            while steps > 1.0 && card(pos2(p.x, p.y + (steps - 1.0) * ROW)).top() > bottom {
                steps -= 1.0;
            }
            next = p.y + steps * ROW;
            while card(pos2(p.x, next)).top() <= bottom {
                next += ROW;
            }
            p.y = next;
        } else {
            p.y += ROW;
        }
    }
}

pub(super) fn card(p: Pos2) -> Rect {
    Rect::from_center_size(p, CARD_SIZE)
}

fn footprint(index: &TopologyIndex<'_>, id: &str, p: Pos2) -> Rect {
    let mut r = card(p);
    r.max.y += 12.0 + 26.0 * index.nic_counts.get(id).copied().unwrap_or(0) as f32;
    r
}

pub(super) struct Port {
    pub edge: String,
    pub network: String,
    pub rect: Rect,
}

/// A cable's attachment to a docked device, whose only free edge is its right one.
#[derive(Clone, Copy)]
pub(super) struct DockPort {
    /// Where the cable meets the device.
    pub at: Pos2,
    /// X of the cable's vertical run in the gutter beside the dock.
    pub lane: f32,
}

pub(super) struct RackGroup {
    pub members: BTreeSet<String>,
    pub bounds: Rect,
    pub label: String,
}

fn group_bounds(cards: impl Iterator<Item = Rect>) -> Rect {
    let mut bounds = cards.fold(Rect::NOTHING, Rect::union).expand(16.0);
    bounds.min.y -= 24.0;
    bounds
}

/// The room beside each dock for its cables: the lanes of its column of
/// docks, one for every cable that can end at one of their devices in either
/// network layout. It depends only on the topology and the cards, so both
/// layouts reserve the same room.
fn dock_cable_reach<'a>(
    index: &TopologyIndex<'_>,
    presidents: &BTreeMap<String, String>,
    cards: &BTreeMap<String, Rect>,
    docks: &Docks<'a>,
) -> BTreeMap<&'a str, Rect> {
    // Cables per column of docks: to the buses, and in compact networks.
    let mut columns = BTreeMap::<i64, (usize, usize)>::new();
    // In compact networks a supporting link of a network ends at its leader.
    let mut links = BTreeMap::<&str, usize>::new();
    for (network, leader) in presidents {
        let count = index
            .incident(network)
            .filter(|e| !matches!(e.kind, EdgeKind::Nic | EdgeKind::Device))
            .count();
        if count > 0 {
            *links.entry(leader.as_str()).or_default() += count;
        }
    }
    let mut cabled = Vec::new();
    for (host, devices) in &docks.stacks {
        let (mut buses, mut compact) = (0, 0);
        for device in devices {
            if docks.homes.get(device) == Some(host) {
                compact += links.get(device).copied().unwrap_or(0);
            }
            let mut led = BTreeSet::new();
            // A shared device's NIC belongs to the copy on the host declaring it.
            for edge in index
                .outgoing(device)
                .filter(|e| e.kind == EdgeKind::Nic && nic_host(index, docks, e) == Some(*host))
            {
                buses += 1;
                // A leader's own NIC needs no cable in compact networks.
                if presidents.get(&edge.to).map(String::as_str) == Some(*device) {
                    led.insert(edge.to.as_str());
                } else {
                    compact += 1;
                }
            }
            // There the other members' cables end at this device instead.
            for network in led {
                compact += index
                    .incoming(network)
                    .filter(|e| e.kind == EdgeKind::Nic && e.from != *device)
                    .count();
            }
        }
        if buses.max(compact) > 0 {
            let column = columns
                .entry(dock_column(cards[*host].right() + DEVICE_WIDTH))
                .or_default();
            column.0 += buses;
            column.1 += compact;
            cabled.push(*host);
        }
    }
    cabled
        .into_iter()
        .map(|host| {
            let body = cards[host];
            let right = body.right() + DEVICE_WIDTH;
            let (buses, compact) = columns[&dock_column(right)];
            let lanes = buses.max(compact);
            (
                host,
                Rect::from_min_max(
                    pos2(right, body.top()),
                    pos2(
                        right + DOCK_GUTTER + (lanes - 1) as f32 * lane_pitch(lanes),
                        body.bottom(),
                    ),
                ),
            )
        })
        .collect()
}

/// The host whose dock holds the card a device's NIC leaves from: the one
/// declaring it, or the device's home when no placed host does.
fn nic_host<'a>(
    index: &TopologyIndex<'_>,
    docks: &Docks<'a>,
    edge: &vmctl_vis_core::Edge,
) -> Option<&'a str> {
    index
        .nic_host(edge)
        .and_then(|host| {
            let (host, devices) = docks.stacks.get_key_value(host)?;
            devices.contains(&edge.from.as_str()).then_some(*host)
        })
        .or_else(|| docks.homes.get(edge.from.as_str()).copied())
}

/// The cards showing the members of a group: one per resource, and one more
/// for each further host of a shared device.
fn member_cards<'a>(
    members: impl Iterator<Item = &'a str> + 'a,
    cards: &'a BTreeMap<String, Rect>,
    docks: &'a Docks<'_>,
) -> impl Iterator<Item = Rect> + 'a {
    members.flat_map(move |id| {
        let copies =
            docks
                .stacks
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(move |device| match docks.card(device, id) {
                    key if key != *device => cards.get(&key).copied(),
                    _ => None,
                });
        cards.get(id).copied().into_iter().chain(copies)
    })
}

/// A rack box holds its members' cards and the cable lanes of their docks.
fn rack_box<'a>(
    members: impl Iterator<Item = &'a str> + Clone + 'a,
    cards: &'a BTreeMap<String, Rect>,
    docks: &'a Docks<'_>,
    reach: &BTreeMap<&str, Rect>,
) -> Rect {
    let cables = members
        .clone()
        .filter_map(|id| reach.get(id))
        .fold(Rect::NOTHING, |bounds, lanes| bounds.union(*lanes));
    group_bounds(member_cards(members, cards, docks)).union(cables.expand(12.0))
}

pub(super) struct Scene {
    pub cards: BTreeMap<String, Rect>,
    pub bands: BTreeMap<String, Rect>,
    pub ports: Vec<Port>,
    port_indices: BTreeMap<String, usize>,
    pub presidents: BTreeMap<String, String>,
    /// Single-member network cards follow their VM in bus mode.
    pub network_owners: BTreeMap<String, String>,
    // Card placement constraints apply in both rendering modes; only compact
    // mode redirects network endpoints to an elected machine.
    pub layout_anchors: BTreeSet<String>,
    /// Docked device cards and the host each one plugs into. A device bound
    /// by several hosts has a card in each of their docks.
    pub docks: BTreeMap<String, String>,
    /// Shared devices with every card that shows them, the home card first.
    copies: BTreeMap<String, Vec<String>>,
    /// The device shown by each further card of a shared device.
    originals: BTreeMap<String, String>,
    /// Ties between the cards of each shared device.
    ties: std::sync::OnceLock<BTreeMap<String, Vec<[Pos2; 6]>>>,
    /// The ports a host binds on a shared device, by that host's card of it.
    copy_ports: BTreeMap<String, String>,
    /// The card a native NIC leaves from, when it is not its device's home card.
    nic_cards: BTreeMap<String, String>,
    /// The card cables to a network end at, when its leader is a shared device
    /// and the leading NIC belongs to one of its copies.
    leader_cards: BTreeMap<String, String>,
    pub tier_labels: Vec<(&'static str, Rect)>,
    pub groups: Vec<RackGroup>,
    pub(super) network_indices: BTreeMap<String, usize>,
    pub(super) nic_paths: BTreeMap<String, Vec<Pos2>>,
    /// Seam crossings of device bindings. They carry traffic but draw no cable.
    joints: BTreeMap<String, [Pos2; 2]>,
    /// Cable ports by docked device card, then edge.
    dock_ports: BTreeMap<String, BTreeMap<String, DockPort>>,
    attachment_fractions: BTreeMap<String, f32>,
    attachment_paths: BTreeMap<String, Vec<Pos2>>,
    related_nodes: BTreeMap<String, BTreeSet<String>>,
}

fn attachment_fractions(t: &Topology) -> BTreeMap<String, f32> {
    let edges: Vec<_> = t
        .edges
        .iter()
        .filter(|edge| edge.kind != EdgeKind::Nic)
        .collect();
    let count = edges.len();
    edges
        .into_iter()
        .enumerate()
        .map(|(index, edge)| (edge.id.clone(), (index + 1) as f32 / (count + 1) as f32))
        .collect()
}

fn network_indices(t: &Topology) -> BTreeMap<String, usize> {
    profiling::scope!("layout.network_indices");
    let members = network_members(t);
    let mut networks: Vec<_> = t.nodes.iter().filter(|n| is_network(n.kind)).collect();
    networks.sort_by_key(|n| {
        (
            members.get(n.id.as_str()).map_or(0, BTreeSet::len) < 2,
            &n.id,
        )
    });
    networks
        .into_iter()
        .enumerate()
        .map(|(index, n)| (n.id.clone(), index))
        .collect()
}

impl Scene {
    pub fn overview(
        t: &Topology,
        counts: &BTreeMap<String, usize>,
        positions: &BTreeMap<String, Pos2>,
    ) -> Self {
        let mut scene = Self::overview_cards(t, counts, positions);
        scene.plan_dock_ports(t);
        scene.route_nics(t);
        scene.join_bindings(t);
        scene.cache_attachment_paths(t);
        scene.index_related(t);
        scene
    }

    pub(super) fn overview_cards(
        t: &Topology,
        counts: &BTreeMap<String, usize>,
        positions: &BTreeMap<String, Pos2>,
    ) -> Self {
        profiling::scope!("layout.overview");
        let index = TopologyIndex::new(t);
        let docks = device_docks(
            bindings(&index, positions.keys().map(String::as_str)),
            positions,
        );
        let presidents = presidents(t, counts);
        let mut scene = Self {
            cards: card_rects(positions, &docks),
            docks: BTreeMap::new(),
            copies: BTreeMap::new(),
            originals: BTreeMap::new(),
            ties: std::sync::OnceLock::new(),
            copy_ports: BTreeMap::new(),
            nic_cards: BTreeMap::new(),
            leader_cards: BTreeMap::new(),
            bands: BTreeMap::new(),
            tier_labels: Vec::new(),
            groups: Vec::new(),
            ports: Vec::new(),
            port_indices: BTreeMap::new(),
            layout_anchors: presidents.values().cloned().collect(),
            presidents,
            network_owners: BTreeMap::new(),
            network_indices: network_indices(t),
            nic_paths: BTreeMap::new(),
            joints: BTreeMap::new(),
            dock_ports: BTreeMap::new(),
            attachment_fractions: attachment_fractions(t),
            attachment_paths: BTreeMap::new(),
            related_nodes: BTreeMap::new(),
        };
        let mut hosts = BTreeMap::<&str, Vec<&str>>::new();
        for (host, devices) in &docks.stacks {
            for device in devices {
                let card = docks.card(device, host);
                if card != *device {
                    scene.originals.insert(card.clone(), (*device).to_owned());
                }
                scene.docks.insert(card, (*host).to_owned());
                hosts.entry(device).or_default().push(host);
            }
        }
        for (device, hosts) in hosts.into_iter().filter(|(_, hosts)| hosts.len() > 1) {
            let home = docks.homes[device];
            let mut cards = vec![device.to_owned()];
            for host in hosts {
                let card = docks.card(device, host);
                // The binding label is "binding:port"; the port names this host's side.
                let mut ports: Vec<_> = index
                    .outgoing(host)
                    .filter(|e| e.kind == EdgeKind::Device && e.to == device)
                    .map(|e| {
                        let port = e
                            .label
                            .rsplit_once(':')
                            .map_or(e.label.as_str(), |(_, port)| port);
                        (e.id.as_str(), port)
                    })
                    .collect();
                // Binding order, whatever order the topology lists its edges in.
                ports.sort_unstable();
                let ports: Vec<_> = ports.into_iter().map(|(_, port)| port).collect();
                scene.copy_ports.insert(card.clone(), ports.join(", "));
                if host != home {
                    cards.push(card);
                }
            }
            scene.copies.insert(device.to_owned(), cards);
        }
        for device in docks.homes.keys() {
            for edge in index.outgoing(device).filter(|e| e.kind == EdgeKind::Nic) {
                if let Some(host) = nic_host(&index, &docks, edge)
                    && docks.homes[device] != host
                {
                    scene
                        .nic_cards
                        .insert(edge.id.clone(), docks.card(device, host));
                }
            }
        }
        let reach = dock_cable_reach(&index, &scene.presidents, &scene.cards, &docks);
        scene.groups = rack_memberships(t)
            .into_iter()
            .filter(|members| members.len() > 1)
            .map(|members| {
                let representative = members
                    .iter()
                    .min_by_key(|id| {
                        (
                            index.nodes[id.as_str()].kind != NodeKind::Machine,
                            std::cmp::Reverse(counts[id.as_str()]),
                            *id,
                        )
                    })
                    .unwrap();
                let label = t
                    .short_name(&index.nodes[representative.as_str()].name)
                    .to_owned();
                let bounds = rack_box(
                    members.iter().map(String::as_str),
                    &scene.cards,
                    &docks,
                    &reach,
                );
                RackGroup {
                    members,
                    bounds,
                    label,
                }
            })
            .collect();
        scene
    }

    pub fn focused(t: &Topology, network: &str, positions: &BTreeMap<String, Pos2>) -> Self {
        profiling::scope!("layout.focused");
        let index = TopologyIndex::new(t);
        let cards: BTreeMap<_, _> = positions
            .iter()
            .map(|(id, p)| (id.clone(), card(*p)))
            .collect();
        let mut ports = Vec::new();
        let mut bounds = Rect::NOTHING;
        for (id, r) in &cards {
            bounds = bounds.union(*r);
            for (i, e) in index
                .outgoing(id)
                .filter(|e| e.kind == EdgeKind::Nic)
                .enumerate()
            {
                let rect = Rect::from_min_size(
                    r.left_bottom() + vec2(0.0, 12.0 + i as f32 * 26.0),
                    vec2(CARD_SIZE.x, 22.0),
                );
                bounds = bounds.union(rect);
                ports.push(Port {
                    edge: e.id.clone(),
                    network: e.to.clone(),
                    rect,
                });
            }
        }
        if !bounds.is_finite() {
            bounds = Rect::from_min_size(pos2(-105.0, -52.0), vec2(500.0, 130.0));
        }
        bounds = bounds.expand(36.0);
        bounds.min.y -= 72.0;
        bounds.max.x = bounds.max.x.max(bounds.min.x + 550.0);
        let mut scene = Self {
            cards,
            bands: BTreeMap::from([(network.into(), bounds)]),
            tier_labels: Vec::new(),
            groups: Vec::new(),
            port_indices: ports
                .iter()
                .enumerate()
                .map(|(index, port)| (port.edge.clone(), index))
                .collect(),
            ports,
            presidents: BTreeMap::new(),
            network_owners: BTreeMap::new(),
            layout_anchors: BTreeSet::new(),
            docks: BTreeMap::new(),
            copies: BTreeMap::new(),
            originals: BTreeMap::new(),
            ties: std::sync::OnceLock::new(),
            copy_ports: BTreeMap::new(),
            nic_cards: BTreeMap::new(),
            leader_cards: BTreeMap::new(),
            network_indices: network_indices(t),
            nic_paths: BTreeMap::new(),
            joints: BTreeMap::new(),
            dock_ports: BTreeMap::new(),
            attachment_fractions: attachment_fractions(t),
            attachment_paths: BTreeMap::new(),
            related_nodes: BTreeMap::new(),
        };
        scene.cache_attachment_paths(t);
        scene.index_related(t);
        scene
    }

    pub fn network_color(&self, palette: crate::theme::Palette, id: &str) -> eframe::egui::Color32 {
        palette.network_at(self.network_indices.get(id).copied().unwrap_or(0))
    }

    pub fn port(&self, edge: &str) -> Option<&Port> {
        self.port_indices.get(edge).map(|&index| &self.ports[index])
    }

    pub fn bounds(&self) -> Rect {
        self.cards
            .values()
            .chain(self.bands.values())
            .chain(self.tier_labels.iter().map(|(_, rect)| rect))
            .chain(self.groups.iter().map(|group| &group.bounds))
            .copied()
            .fold(Rect::NOTHING, Rect::union)
            .union(
                self.nic_paths
                    .values()
                    .flatten()
                    .fold(Rect::NOTHING, |mut bounds, point| {
                        bounds.extend_with(*point);
                        bounds
                    }),
            )
    }

    pub fn rect(&self, id: &str) -> Option<Rect> {
        let id = self.endpoint(id);
        self.cards.get(id).or_else(|| self.bands.get(id)).copied()
    }

    pub fn endpoint<'a>(&'a self, id: &'a str) -> &'a str {
        self.presidents.get(id).map(String::as_str).unwrap_or(id)
    }

    /// The resource a card shows. A device bound by several hosts has a card in
    /// each of their docks, and all of them show that one device.
    pub fn resource<'a>(&'a self, card: &'a str) -> &'a str {
        self.originals.get(card).map_or(card, String::as_str)
    }

    /// Shared devices: those with a card in more than one dock.
    pub fn shared_devices(&self) -> impl Iterator<Item = &str> {
        self.copies.keys().map(String::as_str)
    }

    /// Everything that shows a resource: every card of a shared device.
    pub fn extent(&self, id: &str) -> Option<Rect> {
        match self.copies.get(id) {
            Some(cards) => cards
                .iter()
                .filter_map(|card| self.cards.get(card))
                .copied()
                .reduce(Rect::union),
            None => self.rect(id),
        }
    }

    /// For a card of a shared device: the ports its host binds, and how many
    /// hosts hold a card of that device.
    pub fn shared(&self, card: &str) -> Option<(&str, usize)> {
        let hosts = self.copies.get(self.resource(card))?.len();
        Some((self.copy_ports.get(card)?, hosts))
    }

    /// Links between the cards of a shared device, for marking them as one.
    /// Each leaves a card's free edge, passes under the higher row, below any
    /// taller host standing between the two cards, and enters the next card,
    /// clear of the cable lanes beside the docks. They are worked out once
    /// per scene, when first asked for.
    pub fn ties(&self, device: &str) -> &[[Pos2; 6]] {
        self.ties
            .get_or_init(|| {
                let cards: Vec<_> = self.cards.values().copied().collect();
                let index = RectIndex::new(cards.iter().copied());
                self.copies
                    .keys()
                    .map(|device| (device.clone(), self.device_ties(device, &cards, &index)))
                    .collect()
            })
            .get(device)
            .map_or(&[], Vec::as_slice)
    }

    fn device_ties(&self, device: &str, cards: &[Rect], index: &RectIndex) -> Vec<[Pos2; 6]> {
        let mut slots: Vec<_> = self
            .copies
            .get(device)
            .into_iter()
            .flatten()
            .filter_map(|card| Some((*self.cards.get(card)?, self.row_card(card)?)))
            .collect();
        slots.sort_by(|a, b| {
            a.0.left()
                .total_cmp(&b.0.left())
                .then(a.0.top().total_cmp(&b.0.top()))
        });
        slots
            .windows(2)
            .map(|pair| {
                let [(a, row_a), (b, row_b)] = [pair[0], pair[1]];
                let (lane_a, lane_b) = (a.right() + TIE_INSET, b.right() + TIE_INSET);
                let mut y = if row_a.bottom() <= row_b.top() {
                    row_a.bottom()
                } else if row_b.bottom() <= row_a.top() {
                    row_b.bottom()
                } else {
                    row_a.bottom().max(row_b.bottom())
                };
                let (left, right) = (lane_a.min(lane_b), lane_a.max(lane_b));
                for _ in 0..8 {
                    let mut below = y;
                    index.any(
                        Rect::from_min_max(pos2(left, y), pos2(right, y + TIE_DEPTH + 1.0)),
                        |card| {
                            let card = cards[card];
                            if card.right() > left
                                && card.left() < right
                                && card.top() < y + TIE_DEPTH + 1.0
                                && card.bottom() > y
                            {
                                below = below.max(card.bottom());
                            }
                            false
                        },
                    );
                    if below == y {
                        break;
                    }
                    y = below;
                }
                let y = y + TIE_DEPTH;
                [
                    pos2(a.right(), a.center().y),
                    pos2(lane_a, a.center().y),
                    pos2(lane_a, y),
                    pos2(lane_b, y),
                    pos2(lane_b, b.center().y),
                    pos2(b.right(), b.center().y),
                ]
            })
            .collect()
    }

    /// The card a NIC leaves from. A shared device's NIC belongs to the copy
    /// docked into the host that declares it.
    pub(super) fn member_card<'a>(&'a self, edge: &'a vmctl_vis_core::Edge) -> &'a str {
        self.nic_cards
            .get(&edge.id)
            .map_or(edge.from.as_str(), String::as_str)
    }

    /// The card a NIC's cable ends at in compact networks: its network's leader.
    pub(super) fn leader_card<'a>(&'a self, edge: &'a vmctl_vis_core::Edge) -> &'a str {
        match self.leader_cards.get(&edge.to) {
            Some(card) => card,
            None => self.endpoint(&edge.to),
        }
    }

    pub fn edge_active(&self, edge: &vmctl_vis_core::Edge, selected: Option<&str>) -> bool {
        selected.is_some_and(|id| {
            id == edge.from
                || id == edge.to
                || id == self.endpoint(&edge.from)
                || id == self.endpoint(&edge.to)
        })
    }

    pub(super) fn index_related(&mut self, t: &Topology) {
        profiling::scope!("layout.index_related");
        let mut related = BTreeMap::<String, BTreeSet<String>>::new();
        for edge in &t.edges {
            let mut endpoints = vec![
                edge.from.as_str(),
                edge.to.as_str(),
                self.endpoint(&edge.from),
                self.endpoint(&edge.to),
            ];
            endpoints.sort_unstable();
            endpoints.dedup();
            for &id in &endpoints {
                related
                    .entry(id.to_owned())
                    .or_default()
                    .extend(endpoints.iter().map(|other| (*other).to_owned()));
            }
        }
        self.related_nodes = related;
    }

    pub fn related(&self, _t: &Topology, selected: Option<&str>, id: &str) -> bool {
        selected
            .and_then(|selected| self.related_nodes.get(selected))
            .is_some_and(|related| related.contains(id))
    }

    pub(super) fn cache_attachment_paths(&mut self, t: &Topology) {
        profiling::scope!("layout.attachment_paths");
        let card_ids: Vec<_> = self.cards.keys().collect();
        let cards = RectIndex::new(self.cards.values().copied());
        let groups = RectIndex::new(self.groups.iter().map(|group| group.bounds));
        let right = self.bounds().right();
        self.attachment_paths = t
            .edges
            .iter()
            .filter(|edge| edge.kind != EdgeKind::Nic)
            .filter_map(|edge| {
                self.build_attachment_path(edge, &cards, &card_ids, &groups, right)
                    .map(|path| (edge.id.clone(), path))
            })
            .collect();
    }

    pub fn attachment_points(&self, edge: &vmctl_vis_core::Edge) -> Option<&[Pos2]> {
        self.attachment_paths.get(&edge.id).map(Vec::as_slice)
    }

    /// Where a docked binding crosses from its host into its device.
    pub fn joint(&self, edge: &vmctl_vis_core::Edge) -> Option<[Pos2; 2]> {
        self.joints.get(&edge.id).copied()
    }

    pub fn attachment_path(&self, _t: &Topology, edge: &vmctl_vis_core::Edge) -> Option<Vec<Pos2>> {
        self.attachment_points(edge).map(<[Pos2]>::to_vec)
    }

    fn build_attachment_path(
        &self,
        edge: &vmctl_vis_core::Edge,
        cards: &RectIndex,
        card_ids: &[&String],
        groups: &RectIndex,
        bounds_right: f32,
    ) -> Option<Vec<Pos2>> {
        if self.joints.contains_key(&edge.id) {
            return None;
        }
        let a = self.rect(&edge.from)?;
        let b = self.rect(&edge.to)?;
        let fraction = *self.attachment_fractions.get(&edge.id)?;
        if edge.from == edge.to {
            let left = a.center_top() - vec2(28.0, 0.0);
            let right = a.center_top() + vec2(28.0, 0.0);
            return Some(vec![
                left,
                left - vec2(0.0, 40.0),
                right - vec2(0.0, 40.0),
                right,
            ]);
        }
        if self.bands.contains_key(&edge.from) || self.bands.contains_key(&edge.to) {
            let (card, band) = if self.bands.contains_key(&edge.to) {
                (a, b)
            } else {
                (b, a)
            };
            let x = bounds_right + 20.0 + fraction * 40.0;
            let y = card.top() - 16.0 - fraction * 30.0;
            let mut path = vec![
                card.center_top(),
                pos2(card.center().x, y),
                pos2(x, y),
                pos2(x, band.center().y),
                band.right_center(),
            ];
            if self.bands.contains_key(&edge.from) {
                path.reverse();
            }
            return Some(path);
        }
        // A docked end leaves by its port on the card's free edge and runs in
        // its lane; any other end leaves the middle of its top or bottom.
        let leave = |id: &str, card: Rect, up: bool, level: f32| match self
            .dock_port(self.endpoint(id), &edge.id)
        {
            Some(port) => vec![port.at, pos2(port.lane, port.at.y), pos2(port.lane, level)],
            None => {
                let x = card.center().x;
                vec![
                    pos2(x, if up { card.top() } else { card.bottom() }),
                    pos2(x, level),
                ]
            }
        };
        // Rows compare by their top edge: a dock can make its host taller,
        // and a docked device shares its host's row.
        let row_a = self.row_card(self.endpoint(&edge.from)).unwrap_or(a);
        let row_b = self.row_card(self.endpoint(&edge.to)).unwrap_or(b);
        let reversed = row_b.top() < row_a.top();
        let ((upper_id, upper, upper_row), (lower_id, lower, lower_row)) = if reversed {
            ((&edge.to, b, row_b), (&edge.from, a, row_a))
        } else {
            ((&edge.from, a, row_a), (&edge.to, b, row_b))
        };
        let y = upper_row.bottom() + 8.0 + fraction * 8.0;
        let approach = lower_row.top() - 8.0 - fraction * 8.0;
        // Cards on one row, or on rows with no clear band between them, are
        // joined over the top.
        if y >= approach {
            let mut top = row_a.top().min(row_b.top());
            if top == -CARD_SIZE.y / 2.0 {
                for card in [a, b] {
                    groups.any(card, |index| {
                        let bounds = self.groups[index].bounds;
                        if bounds.contains_rect(card) {
                            top = top.min(bounds.top());
                        }
                        false
                    });
                }
            }
            let y = top - 16.0 - fraction * 16.0;
            let mut path = leave(&edge.from, a, true, y);
            path.extend(leave(&edge.to, b, true, y).into_iter().rev());
            path.dedup();
            return Some(path);
        }
        // Supporting links use the narrow inside edge of the destination
        // column's gutter, leaving the wider outer tracks for network cables.
        if edge.kind == EdgeKind::Power && upper.center().x == lower.center().x {
            let corridor = Rect::from_two_pos(upper.center_bottom(), lower.center_top());
            if !cards.any(corridor, |index| {
                card_ids[index] != &edge.from && card_ids[index] != &edge.to
            }) {
                let mut path = vec![upper.center_bottom(), lower.center_top()];
                if reversed {
                    path.reverse();
                }
                return Some(path);
            }
        }
        let mut head = leave(upper_id, upper, false, y);
        let mut tail = leave(lower_id, lower, true, approach);
        tail.reverse();
        // A dock fills the gutter beside its host. The run takes the first
        // gutter clear of every card it passes: the lower end's lane when it
        // is docked, else right of the lower card, left of it, then right of
        // whatever stands in the way.
        let offset = 4.0 + fraction * 6.0;
        let blocked = |x: f32| {
            let mut right = None::<f32>;
            cards.any(
                Rect::from_two_pos(pos2(x - 2.0, y), pos2(x + 2.0, approach)),
                |index| {
                    let card = self.cards[card_ids[index]].right();
                    right = Some(right.map_or(card, |right| right.max(card)));
                    false
                },
            );
            right
        };
        let docked = tail.len() > 2;
        let mut x = if docked {
            tail[0].x
        } else {
            lower.right() + offset
        };
        if blocked(x).is_some() {
            let left = lower.left() - offset;
            if !docked && blocked(left).is_none() {
                x = left;
            } else {
                for _ in 0..8 {
                    match blocked(x) {
                        Some(right) => x = right + offset,
                        None => break,
                    }
                }
            }
        }
        // A taller host on the upper end's row reaches below a standard
        // card: the run passes under every card between that end and the gutter.
        let start = head.last().unwrap().x;
        let mut level = y;
        for _ in 0..4 {
            let mut bottom = None::<f32>;
            cards.any(
                Rect::from_two_pos(pos2(start, level), pos2(x, level)).expand(2.0),
                |index| {
                    let card = self.cards[card_ids[index]].bottom();
                    bottom = Some(bottom.map_or(card, |bottom| bottom.max(card)));
                    false
                },
            );
            match bottom {
                Some(bottom) if bottom + 8.0 + fraction * 8.0 < approach => {
                    level = bottom + 8.0 + fraction * 8.0;
                }
                _ => break,
            }
        }
        head.last_mut().unwrap().y = level;
        let mut path = head;
        path.extend([pos2(x, level), pos2(x, approach)]);
        path.extend(tail);
        path.dedup();
        if reversed {
            path.reverse();
        }
        Some(path)
    }

    /// The card that decides a resource's row: a docked device shares its host's.
    fn row_card(&self, id: &str) -> Option<Rect> {
        match self.docks.get(id) {
            Some(host) => self.cards.get(host).copied(),
            None => self.rect(id),
        }
    }

    pub(super) fn dock_port(&self, device: &str, edge: &str) -> Option<DockPort> {
        self.dock_ports.get(device)?.get(edge).copied()
    }

    /// Give every cable that ends at a docked device a port on the device's
    /// right edge and a lane in the gutter beside its dock. Docks stacked in
    /// one column share that gutter, so lanes are numbered across the column
    /// and no two cables run along the same line. Cables leaving upward take
    /// the upper ports, and the inner lanes of those starting above them; the
    /// reverse below. That keeps cables leaving one way from crossing.
    pub(super) fn plan_dock_ports(&mut self, t: &Topology) {
        profiling::scope!("layout.dock_ports");
        if self.docks.is_empty() {
            return;
        }
        // Cables to a network led by a shared device end at the card whose
        // host declares the leading NIC: the first, when several hosts do.
        let mut leaders = BTreeMap::<&str, (&str, &str)>::new();
        for edge in t.edges.iter().filter(|e| {
            e.kind == EdgeKind::Nic
                && self.presidents.get(&e.to) == Some(&e.from)
                && self.copies.contains_key(&e.from)
        }) {
            let lead = (edge.id.as_str(), self.member_card(edge));
            leaders
                .entry(&edge.to)
                .and_modify(|first| *first = (*first).min(lead))
                .or_insert(lead);
        }
        let leaders: BTreeMap<_, _> = leaders
            .into_iter()
            .filter(|(network, (_, card))| self.presidents[*network] != *card)
            .map(|(network, (_, card))| (network.to_owned(), card.to_owned()))
            .collect();
        self.leader_cards = leaders;
        struct Cable<'a> {
            device: &'a str,
            edge: &'a str,
            /// The right edge of the dock the cable leaves.
            right: f32,
            top: f32,
            up: bool,
            peer: f32,
        }
        let mut columns = BTreeMap::<i64, Vec<Cable<'_>>>::new();
        let mut ends = Vec::new();
        for edge in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
            let (member, leader) = (self.member_card(edge), self.leader_card(edge));
            if self.endpoint(&edge.to) != edge.from && self.cards.contains_key(member) {
                ends.push((edge, member, leader));
            }
        }
        // A supporting link of a network ends at its leader, which may be docked.
        for edge in t
            .edges
            .iter()
            .filter(|e| !matches!(e.kind, EdgeKind::Nic | EdgeKind::Device))
        {
            let (from, to) = (self.endpoint(&edge.from), self.endpoint(&edge.to));
            if from != to {
                ends.push((edge, from, to));
            }
        }
        for (edge, a, b) in ends {
            for (device, peer) in [(a, b), (b, a)] {
                let (Some(host), Some(row), Some(other)) = (
                    self.docks.get(device),
                    self.row_card(device),
                    self.row_card(peer),
                ) else {
                    continue;
                };
                let right = self.cards[host].right() + DEVICE_WIDTH;
                columns.entry(dock_column(right)).or_default().push(Cable {
                    device,
                    edge: &edge.id,
                    right,
                    top: self.cards[device].top(),
                    // A cable to a peer on the same row arcs over that row.
                    up: other.top() < row.top() + 1.0,
                    peer: other.center().x,
                });
            }
        }
        let mut planned = BTreeMap::<String, BTreeMap<String, DockPort>>::new();
        for mut cables in columns.into_values() {
            // Inner lanes first. A cable turning back over the dock stays
            // inside one that continues right; nearer peers turn first.
            cables.sort_by(|a, b| {
                b.up.cmp(&a.up)
                    .then(if a.up {
                        a.top.total_cmp(&b.top)
                    } else {
                        b.top.total_cmp(&a.top)
                    })
                    .then((a.peer >= a.right).cmp(&(b.peer >= b.right)))
                    .then(b.peer.total_cmp(&a.peer))
                    .then(a.edge.cmp(b.edge))
            });
            let spacing = lane_pitch(cables.len());
            let mut devices = BTreeMap::<&str, (Vec<usize>, Vec<usize>)>::new();
            for (lane, cable) in cables.iter().enumerate() {
                let (ups, downs) = devices.entry(cable.device).or_default();
                if cable.up { ups } else { downs }.push(lane);
            }
            for (device, (ups, downs)) in devices {
                let slot = self.cards[device];
                let count = ups.len() + downs.len();
                // Top to bottom: upward cables, then downward ones, innermost last.
                for (index, lane) in ups.into_iter().chain(downs.into_iter().rev()).enumerate() {
                    planned.entry(device.to_owned()).or_default().insert(
                        cables[lane].edge.to_owned(),
                        DockPort {
                            at: pos2(
                                slot.right(),
                                slot.top()
                                    + slot.height() * (index + 1) as f32 / (count + 1) as f32,
                            ),
                            lane: cables[lane].right + DOCK_GUTTER + lane as f32 * spacing,
                        },
                    );
                }
            }
        }
        self.dock_ports = planned;
    }

    pub fn nic_path(&self, edge: &vmctl_vis_core::Edge) -> Option<&[Pos2]> {
        self.nic_paths.get(&edge.id).map(Vec::as_slice)
    }

    /// Every binding is a joint between a host and its card of the device:
    /// no cable, only a seam crossing that measured traffic can follow.
    pub(super) fn join_bindings(&mut self, t: &Topology) {
        profiling::scope!("layout.join_bindings");
        let mut seams = BTreeMap::<&str, Vec<&str>>::new();
        for edge in t.edges.iter().filter(|e| e.kind == EdgeKind::Device) {
            // The device's own ID names its card in its home dock.
            let copy = copy_key(&edge.to, &edge.from);
            let card = [edge.to.as_str(), copy.as_str()]
                .into_iter()
                .find_map(|card| {
                    self.docks
                        .get_key_value(card)
                        .filter(|(_, host)| **host == edge.from)
                });
            if let Some((card, _)) = card {
                seams.entry(card).or_default().push(&edge.id);
            }
        }
        let mut joints = BTreeMap::new();
        for (card, mut bindings) in seams {
            bindings.sort_unstable();
            let slot = self.cards[card];
            let count = bindings.len();
            let spacing = 6.0_f32.min(slot.height() / (count + 1) as f32);
            for (index, binding) in bindings.into_iter().enumerate() {
                let y = slot.center().y + (index as f32 - (count - 1) as f32 / 2.0) * spacing;
                joints.insert(
                    binding.to_owned(),
                    [
                        pos2(slot.left() - JOINT_REACH, y),
                        pos2(slot.left() + JOINT_REACH, y),
                    ],
                );
            }
        }
        self.joints = joints;
    }

    // Repairs routes that cross a card. A docked device offers only its right
    // edge, and a host every edge but the one its dock covers.
    fn clear_stacked_routes(&self, t: &Topology, paths: &mut BTreeMap<String, Vec<Pos2>>) {
        let mut edges: Vec<_> = t
            .edges
            .iter()
            .filter(|e| paths.contains_key(&e.id))
            .collect();
        edges.sort_by_key(|e| &e.id);
        let ends: Vec<_> = edges
            .iter()
            .map(|e| (self.member_card(e), self.leader_card(e)))
            .collect();
        let hosts: BTreeSet<&str> = self.docks.values().map(String::as_str).collect();
        for (ordinal, edge) in edges.iter().enumerate() {
            let (from, target) = ends[ordinal];
            let fraction = |node: &str| {
                let peers: Vec<_> = edges
                    .iter()
                    .zip(&ends)
                    .filter(|(_, (member, leader))| *member == node || *leader == node)
                    .map(|(e, _)| e)
                    .collect();
                let height = self.cards[node].height();
                let index = peers.iter().position(|e| e.id == edge.id).unwrap();
                if peers.len() == 1 {
                    0.5
                } else {
                    (4.0 + index as f32 * (height - 8.0) / (peers.len() - 1) as f32) / height
                }
            };
            // A cable ending at a docked device leaves beside the rest of its
            // dock, which is flush with it: only an actual overlap blocks it.
            let docks = [from, target].map(|id| self.docks.get(id));
            let flush = |id: &String| {
                docks
                    .iter()
                    .flatten()
                    .any(|host| *host == id || self.docks.get(id) == Some(*host))
            };
            let clear = |path: &[Pos2]| {
                path.windows(2).all(|pair| {
                    let segment = Rect::from_two_pos(pair[0], pair[1]);
                    // The margin test rejects most cards before the dock lookup.
                    !self.cards.iter().any(|(id, rect)| {
                        if id == from || id == target {
                            // A cable meets its own cards only at their edge.
                            return rect.expand(-0.5).intersects(segment);
                        }
                        rect.expand(8.0_f32.min(rect.height() * 0.4))
                            .intersects(segment)
                            && (!flush(id) || rect.expand(-0.5).intersects(segment))
                    })
                })
            };
            let path = paths.get_mut(&edge.id).unwrap();
            if clear(path) {
                continue;
            }
            let a = self.cards[from];
            let b = self.cards[target];
            let padding = 10.0 + ordinal as f32 * 0.001;
            let region = a.union(b).expand(COLUMN);
            // Beside the docks of its column a docked device's cable keeps to
            // its lane: the strip between those docks and the lane is closed.
            let lanes: Vec<_> = [from, target]
                .into_iter()
                .filter_map(|id| {
                    let port = self.dock_port(id, &edge.id)?;
                    Some((dock_column(self.cards[id].right()), port.lane))
                })
                .collect();
            let obstacles = |keep_lanes: bool| -> Vec<Rect> {
                self.cards
                    .iter()
                    .map(|(id, card)| {
                        let mut obstacle = card.expand(padding);
                        if keep_lanes && self.docks.contains_key(id) {
                            let column = dock_column(card.right());
                            let lane = lanes
                                .iter()
                                .filter(|(other, _)| *other == column)
                                .map(|(_, lane)| *lane)
                                .fold(f32::INFINITY, f32::min);
                            if lane.is_finite() {
                                obstacle.max.x = obstacle.max.x.max(lane);
                            }
                        }
                        obstacle
                    })
                    .filter(|r| r.intersects(region))
                    .collect()
            };
            let stub = padding + 2.0;
            let ports = |id: &str, rect: Rect| {
                // Keep a docked device's planned port and lane, then try other
                // ports on the same edge. A host's dock covers its right edge.
                let planned = self.dock_port(id, &edge.id);
                let docked = self.docks.contains_key(id);
                let covered = hosts.contains(id);
                let reach = planned.map_or(stub, |port| port.lane - rect.right());
                [
                    planned.map_or_else(
                        || fraction(id),
                        |port| (port.at.y - rect.top()) / rect.height(),
                    ),
                    0.15,
                    0.35,
                    0.65,
                    0.85,
                ]
                .into_iter()
                .flat_map(move |f| {
                    let side = (
                        pos2(rect.right(), rect.top() + rect.height() * f),
                        vec2(reach, 0.0),
                    );
                    let others = [
                        (
                            pos2(rect.left(), rect.top() + rect.height() * f),
                            vec2(-stub, 0.0),
                        ),
                        (
                            pos2(rect.left() + rect.width() * f, rect.top()),
                            vec2(0.0, -stub),
                        ),
                        (
                            pos2(rect.left() + rect.width() * f, rect.bottom()),
                            vec2(0.0, stub),
                        ),
                    ];
                    std::iter::once(side)
                        .filter(move |_| !covered)
                        .chain(others.into_iter().filter(move |_| !docked))
                })
                .collect::<Vec<_>>()
            };
            let starts = ports(from, a);
            let ends = ports(target, b);
            // A card standing in the lane itself leaves only the open strip.
            'repair: for keep_lanes in [true, false] {
                if keep_lanes && lanes.is_empty() {
                    continue;
                }
                let router = super::buses::OrthogonalRouter::new(&obstacles(keep_lanes));
                for ((start, start_offset), (end, end_offset)) in starts
                    .iter()
                    .copied()
                    .flat_map(|start| ends.iter().copied().map(move |end| (start, end)))
                    .take(16)
                {
                    if let Some(route) = router.route(start + start_offset, end + end_offset) {
                        let mut candidate: Vec<_> = std::iter::once(start)
                            .chain(route)
                            .chain(std::iter::once(end))
                            .collect();
                        straighten(&mut candidate);
                        if clear(&candidate) {
                            *path = candidate;
                            break 'repair;
                        }
                    }
                }
            }
        }
    }

    fn route_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_nics");
        let card_ids: Vec<_> = self.cards.keys().collect();
        let obstacles = RectIndex::new(self.cards.values().copied());
        let dock_hosts: BTreeSet<&str> = self.docks.values().map(String::as_str).collect();
        let group_centers: BTreeMap<_, _> = self
            .groups
            .iter()
            .flat_map(|group| {
                group
                    .members
                    .iter()
                    .map(move |id| (id.as_str(), group.bounds.center().x))
            })
            .collect();
        let mut cables: Vec<_> = t
            .edges
            .iter()
            .filter(|e| {
                e.kind == EdgeKind::Nic
                    && self
                        .presidents
                        .get(&e.to)
                        .is_some_and(|president| president != &e.from)
            })
            .collect();
        cables.sort_by(|a, b| {
            a.to.cmp(&b.to)
                .then(a.from.cmp(&b.from))
                .then(a.id.cmp(&b.id))
        });
        // Ports face their peers. Sort by the peer's actual position, then by
        // network, so parallel cables stay together and fans do not braid.
        // Rows compare by their top edge: a dock can make its host taller, and
        // a docked device shares its host's row.
        let row = |id: &str| self.row_card(id).unwrap();
        let mut slots = BTreeMap::<(&str, bool), Vec<(&str, Pos2, &str)>>::new();
        for edge in &cables {
            let (from, president) = (self.member_card(edge), self.leader_card(edge));
            let a = row(from);
            let b = row(president);
            let same_row = (a.top() - b.top()).abs() < 1.0;
            slots
                .entry((from, same_row || a.top() > b.top()))
                .or_default()
                .push((&edge.id, self.cards[president].center(), &edge.to));
            slots
                .entry((president, same_row || b.top() > a.top()))
                .or_default()
                .push((&edge.id, self.cards[from].center(), &edge.to));
        }
        for ports in slots.values_mut() {
            ports.sort_by(|a, b| {
                a.1.x
                    .total_cmp(&b.1.x)
                    .then(a.1.y.total_cmp(&b.1.y))
                    .then(a.2.cmp(b.2))
                    .then(a.0.cmp(b.0))
            });
        }
        let ports: BTreeMap<_, _> = slots
            .into_iter()
            .flat_map(|((id, top), ports)| {
                let r = self.cards[id];
                let count = ports.len();
                let spacing = 14.0_f32.min((r.width() - 32.0) / count.max(1) as f32);
                ports
                    .into_iter()
                    .enumerate()
                    .map(move |(index, (edge, _, _))| {
                        (
                            (id, top, edge),
                            pos2(
                                r.center().x + (index as f32 - (count - 1) as f32 / 2.0) * spacing,
                                if top { r.top() } else { r.bottom() },
                            ),
                        )
                    })
            })
            .collect();
        // A docked device's cable runs in its gutter lane: it meets the row's
        // top or bottom there, as a port on that edge would.
        let port = |id: &str, top: bool, edge: &str| match self.dock_port(id, edge) {
            Some(port) => pos2(
                port.lane,
                if top { row(id).top() } else { row(id).bottom() },
            ),
            None => ports[&(id, top, edge)],
        };
        let mut paths = BTreeMap::new();
        let mut top = Vec::new();
        let mut down = Vec::new();
        for edge in &cables {
            let edge = *edge;
            let (from, president) = (self.member_card(edge), self.leader_card(edge));
            let member = row(from);
            let leader = row(president);
            if (member.top() - leader.top()).abs() < 1.0 {
                top.push((
                    edge,
                    port(from, true, &edge.id),
                    port(president, true, &edge.id),
                ));
            } else {
                let reverse = leader.top() < member.top();
                let (upper, lower) = if reverse {
                    (president, from)
                } else {
                    (from, president)
                };
                let start = port(upper, false, &edge.id);
                let end = port(lower, true, &edge.id);
                let obstructed =
                    obstacles.any(Rect::from_two_pos(pos2(end.x, start.y), end), |index| {
                        let id = card_ids[index];
                        let r = self.cards[id];
                        id != from
                            && id != president
                            && r.left() <= end.x
                            && r.right() >= end.x
                            && r.bottom() > start.y
                            && r.top() < end.y
                    });
                down.push((edge, start, end, obstructed, lower.to_owned(), reverse));
            }
        }
        // Short inter-president arcs sit inside longer ones. Disjoint spans
        // reuse a track; overlapping spans never share a horizontal segment.
        top.sort_by(|a, b| {
            (a.1.x - a.2.x)
                .abs()
                .total_cmp(&(b.1.x - b.2.x).abs())
                .then(a.0.id.cmp(&b.0.id))
        });
        let mut tracks = Tracks::default();
        for (edge, start, end) in top {
            let track = cable_track(&mut tracks, start.x, end.x);
            let y = start.y.min(end.y) - 60.0 - track as f32 * 7.0;
            paths.insert(
                edge.id.clone(),
                vec![start, pos2(start.x, y), pos2(end.x, y), end],
            );
        }
        // Right-going fans turn from right to left; left-going fans use the
        // reverse order. This nests the elbows around their vertical stubs.
        down.sort_by(|a, b| {
            let right_a = a.2.x >= a.1.x;
            let right_b = b.2.x >= b.1.x;
            right_a
                .cmp(&right_b)
                .then_with(|| {
                    if right_a {
                        b.1.x.total_cmp(&a.1.x)
                    } else {
                        a.1.x.total_cmp(&b.1.x)
                    }
                })
                .then(a.0.id.cmp(&b.0.id))
        });
        let fractions = blocked_column_fractions(
            &down
                .iter()
                .map(|(_, _, _, blocked, lower, _)| (self.cards[lower].center().x, *blocked))
                .collect::<Vec<_>>(),
        );
        let mut tracks = BTreeMap::<u32, Tracks>::new();
        for (index, (edge, start, end, obstructed, lower, reverse)) in down.iter().enumerate() {
            let fraction = fractions[index];
            let x = if *obstructed {
                let card = self.cards[lower];
                // A docked device's left edge is its host, and a host's dock
                // covers its right edge.
                let left = dock_hosts.contains(lower.as_str())
                    || !self.docks.contains_key(lower)
                        && group_centers
                            .get(lower.as_str())
                            .is_some_and(|center| card.center().x < *center);
                if left {
                    card.left() - 10.0 - fraction * 32.0
                } else {
                    card.right() + 10.0 + fraction * 32.0
                }
            } else {
                end.x
            };
            let track = cable_track(tracks.entry(start.y.to_bits()).or_default(), start.x, x);
            let y = start.y + 12.0 + track as f32 * 5.0;
            let mut path = vec![*start, pos2(start.x, y), pos2(x, y)];
            if *obstructed {
                let approach = end.y - 22.0 - fraction * 18.0;
                path.extend([pos2(x, approach), pos2(end.x, approach)]);
            }
            path.push(*end);
            if *reverse {
                path.reverse();
            } // Preserve member -> network direction for traffic.
            paths.insert(edge.id.clone(), path);
        }
        // Replace each lane's virtual row port with the turn into the device.
        for edge in cables {
            let path = paths.get_mut(&edge.id).unwrap();
            if let Some(port) = self.dock_port(self.member_card(edge), &edge.id) {
                path[0] = pos2(port.lane, port.at.y);
                path.insert(0, port.at);
            }
            if let Some(port) = self.dock_port(self.leader_card(edge), &edge.id) {
                *path.last_mut().unwrap() = pos2(port.lane, port.at.y);
                path.push(port.at);
            }
        }
        self.clear_stacked_routes(t, &mut paths);
        self.nic_paths = paths;
    }
}

/// Drops the points where a route doubles back along its own line.
fn straighten(path: &mut Vec<Pos2>) {
    let mut index = 1;
    while index + 1 < path.len() {
        let (a, b, c) = (path[index - 1], path[index], path[index + 1]);
        let collinear = (a.x == b.x && b.x == c.x) || (a.y == b.y && b.y == c.y);
        if collinear && (b - a).dot(c - b) <= 0.0 {
            path.remove(index);
            index = index.max(2) - 1;
        } else {
            index += 1;
        }
    }
}

pub(super) fn blocked_column_fractions(columns: &[(f32, bool)]) -> Vec<f32> {
    profiling::scope!("layout.nic_column_slots");
    let mut groups = BTreeMap::<u32, Vec<usize>>::new();
    for (index, &(x, blocked)) in columns.iter().enumerate() {
        if blocked {
            groups.entry(x.to_bits()).or_default().push(index);
        }
    }
    let mut groups: Vec<_> = groups
        .into_iter()
        .map(|(x, indices)| (f32::from_bits(x), indices))
        .collect();
    groups.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut fractions = vec![0.0; columns.len()];
    let mut counts = vec![0usize; columns.len() + 1];
    let mut active_first = 0;
    let mut active_end = 0;
    let mut active_count = 0;
    for (x, indices) in &groups {
        // Keep the original strict, floating-point distance check. Nearby
        // dragged columns may overlap without forming a transitive group.
        let first = groups.partition_point(|other| *x - other.0 >= 1.0);
        let end = groups.partition_point(|other| other.0 - *x < 1.0);
        // The x window slides monotonically. A Fenwick tree supplies original
        // edge ranks without collecting/sorting every overlapping window.
        for (_, indices) in &groups[active_end..end] {
            for &index in indices {
                active_count += 1;
                let mut i = index + 1;
                while i < counts.len() {
                    counts[i] += 1;
                    i += i & i.wrapping_neg();
                }
            }
        }
        for (_, indices) in &groups[active_first..first] {
            for &index in indices {
                active_count -= 1;
                let mut i = index + 1;
                while i < counts.len() {
                    counts[i] -= 1;
                    i += i & i.wrapping_neg();
                }
            }
        }
        active_first = first;
        active_end = end;
        for &index in indices {
            let mut slot = 0;
            let mut i = index;
            while i > 0 {
                slot += counts[i];
                i &= i - 1;
            }
            fractions[index] = (slot + 1) as f32 / (active_count + 1) as f32;
        }
    }
    fractions
}

fn cable_track(tracks: &mut Tracks, a: f32, b: f32) -> usize {
    tracks.reserve(a, b)
}

#[cfg(test)]
mod interaction_probe {
    use super::*;

    /// One explicit phase per process so an external watchdog can bound slow
    /// baselines without reporting a timed-out operation as a completed sample.
    #[test]
    #[ignore]
    fn profile_layout_interactions() {
        use std::time::Instant;
        let fixture = std::env::var("VMCTL_VIS_PROFILE_STACK").unwrap();
        let phase = std::env::var("VMCTL_VIS_PROFILE_PHASE").unwrap_or_else(|_| "initial".into());
        let doc = vmctl_vis_core::Document::load(std::path::Path::new(&fixture)).unwrap();
        let mut topology = vmctl_vis_core::manifest::topology(&doc);
        let mut counts = topology.nic_counts();
        let mut positions = BTreeMap::new();
        let mut focus_positions = BTreeMap::new();
        let network = network_members(&topology)
            .into_iter()
            .max_by_key(|(id, members)| (members.len(), *id))
            .unwrap()
            .0
            .to_owned();
        eprintln!(
            "layout_probe phase={phase} stage=setup nodes={} edges={}",
            topology.nodes.len(),
            topology.edges.len()
        );
        if phase != "initial" {
            sync_overview(&topology, &counts, &mut positions, 3);
            std::hint::black_box(Scene::overview(&topology, &counts, &positions));
        }
        if phase == "focus-drag" || phase == "focus-drag-fraction" {
            sync_focus(&topology, &counts, &network, &mut focus_positions);
            std::hint::black_box(Scene::focused(&topology, &network, &focus_positions));
            if phase == "focus-drag-fraction" {
                let elected = presidents(&topology, &counts)[&network].clone();
                let leader = focus_positions[&elected];
                let member = focus_positions
                    .iter()
                    .filter(|(id, _)| **id != elected)
                    .max_by(|a, b| a.1.y.total_cmp(&b.1.y))
                    .unwrap()
                    .0
                    .clone();
                // A real pointer drag can move the farthest card over the tall
                // shared switch, with fractional world Y after dividing by zoom.
                focus_positions.insert(member, pos2(leader.x, leader.y + ROW + 0.375));
            } else {
                focus_positions.values_mut().next().unwrap().x += 33.0;
            }
        }
        if phase == "drag" {
            let members = rack_memberships(&topology)
                .into_iter()
                .find(|group| group.len() > 1)
                .unwrap();
            for id in members {
                positions.get_mut(&id).unwrap().x += 33.0;
            }
        }
        if phase == "visibility" {
            let members = rack_memberships(&topology)
                .into_iter()
                .find(|group| group.len() > 1)
                .unwrap();
            topology.nodes.retain(|node| !members.contains(&node.id));
            topology
                .edges
                .retain(|edge| !members.contains(&edge.from) && !members.contains(&edge.to));
            positions.clear();
        }
        if phase == "edit-nic" {
            let mut edge = topology
                .edges
                .iter()
                .find(|edge| edge.kind == EdgeKind::Nic)
                .unwrap()
                .clone();
            edge.id.push_str("-probe");
            topology.edges.push(edge);
            counts = topology.nic_counts();
        }
        eprintln!("layout_probe phase={phase} stage=measure");
        let started = Instant::now();
        let scene = match phase.as_str() {
            "focus" | "focus-drag" | "focus-drag-fraction" => {
                sync_focus(&topology, &counts, &network, &mut focus_positions);
                Scene::focused(&topology, &network, &focus_positions)
            }
            "buses" | "all-networks" | "bus-drag" => {
                let offsets = if phase == "bus-drag" {
                    BTreeMap::from([(network.clone(), 27.0)])
                } else {
                    BTreeMap::new()
                };
                Scene::buses(&topology, &counts, &positions, &offsets, |_| {
                    phase != "buses"
                })
            }
            _ => {
                let columns = match phase.as_str() {
                    "columns-1" => 1,
                    "columns-12" => 12,
                    _ => 3,
                };
                if phase.starts_with("columns-") {
                    positions.clear();
                }
                sync_overview(&topology, &counts, &mut positions, columns);
                Scene::overview(&topology, &counts, &positions)
            }
        };
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        // Stable geometry fingerprint compares complete routes, port positions
        // and card/bus placement across baseline and optimized implementations.
        let mut fingerprint = 0xcbf29ce484222325u64;
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                fingerprint ^= u64::from(*byte);
                fingerprint = fingerprint.wrapping_mul(0x100000001b3);
            }
        };
        for (id, rect) in scene.cards.iter().chain(scene.bands.iter()) {
            add(id.as_bytes());
            for value in [rect.left(), rect.top(), rect.right(), rect.bottom()] {
                add(&value.to_bits().to_le_bytes());
            }
        }
        for (id, points) in scene.nic_paths.iter().chain(scene.attachment_paths.iter()) {
            add(id.as_bytes());
            for point in points {
                add(&point.x.to_bits().to_le_bytes());
                add(&point.y.to_bits().to_le_bytes());
            }
        }
        for port in &scene.ports {
            add(port.edge.as_bytes());
            for value in [
                port.rect.left(),
                port.rect.top(),
                port.rect.right(),
                port.rect.bottom(),
            ] {
                add(&value.to_bits().to_le_bytes());
            }
        }
        println!(
            "{}",
            serde_json::json!({"phase":phase,"nodes":topology.nodes.len(),"edges":topology.edges.len(),"elapsed_ms":elapsed_ms,"cards":scene.cards.len(),"ports":scene.ports.len(),"fingerprint":format!("{fingerprint:016x}")})
        );
    }
}

#[cfg(test)]
mod performance_tests {
    use super::*;

    fn constraint_cases(
        topology: &Topology,
        positions: &BTreeMap<String, Pos2>,
        constraints: &OverviewConstraints,
    ) -> Vec<(String, BTreeMap<String, Pos2>)> {
        let mut cases = Vec::new();
        for id in positions.keys().step_by((positions.len() / 12).max(1)) {
            let mut moved = positions.clone();
            *moved.get_mut(id).unwrap() += vec2(17.375, 13.5);
            cases.push((format!("card:{id}"), moved));
        }
        let groups = rack_memberships(topology);
        for (index, group) in groups
            .iter()
            .filter(|group| group.len() > 1)
            .enumerate()
            .step_by((groups.len() / 4).max(1))
        {
            let mut moved = positions.clone();
            for id in group {
                if let Some(p) = moved.get_mut(id) {
                    *p += vec2(-21.625, 11.25);
                }
            }
            cases.push((format!("group:{index}"), moved));
        }
        for (label, ids, y) in [
            ("upstream-clamp", &constraints.upstream, 77.25),
            ("egress-floor", &constraints.egress, -31.75),
        ] {
            let mut moved = positions.clone();
            for id in ids {
                if let Some(p) = moved.get_mut(id) {
                    p.y = y;
                }
            }
            cases.push((label.into(), moved));
        }
        for (label, order) in [
            ("top-order", &constraints.top_order),
            ("rack-order", &constraints.rack_order),
        ] {
            if let [first, second, ..] = order.as_slice() {
                let mut moved = positions.clone();
                moved.insert(second.clone(), moved[first]);
                cases.push((label.into(), moved));
            }
        }
        // Clamping can collapse distinct negative rows. The full algorithm
        // checks ordering before clamping, so the fast path must do the same.
        let mut moved = positions.clone();
        for (index, id) in constraints.rack_order.iter().enumerate() {
            moved.insert(
                id.clone(),
                pos2(
                    -(index as f32),
                    index as f32 - constraints.rack_order.len() as f32,
                ),
            );
        }
        cases.push(("negative-ordered-leaders".into(), moved));
        if let Some(first) = positions.keys().next() {
            let mut missing = positions.clone();
            missing.remove(first);
            cases.push(("missing-card".into(), missing.clone()));
            missing.insert("stale-card".into(), pos2(5.0, -100.0));
            cases.push(("replaced-card".into(), missing));
        }
        let mut stale = positions.clone();
        stale.insert("stale-card".into(), pos2(5.0, -100.0));
        cases.push(("stale-card".into(), stale));
        cases
    }

    fn compare_constraint_paths(topology: &Topology) -> serde_json::Value {
        use std::time::Instant;
        let counts = topology.nic_counts();
        let mut positions = BTreeMap::new();
        let constraints = sync_overview(topology, &counts, &mut positions, 3);
        for edge in topology.edges.iter().filter(|e| e.kind == EdgeKind::Device) {
            assert!(
                positions[&edge.to].x > positions[&edge.from].x,
                "{} must be right of {}",
                edge.to,
                edge.from
            );
        }
        let mut results = Vec::new();
        let mut fast_paths = 0;
        let mut fallbacks = 0;
        for (case, initial) in constraint_cases(topology, &positions, &constraints) {
            let mut expected = initial.clone();
            let started = Instant::now();
            sync_overview(topology, &counts, &mut expected, 3);
            let full_ms = started.elapsed().as_secs_f64() * 1000.0;
            let mut actual = initial.clone();
            let started = Instant::now();
            let fast_path = constraints.sync_existing(&mut actual);
            if fast_path {
                fast_paths += 1;
            } else {
                fallbacks += 1;
                assert_eq!(actual, initial, "fallback must not mutate {case}");
                sync_overview(topology, &counts, &mut actual, 3);
            }
            let cached_ms = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(actual, expected, "{case}");
            for (device, hosts) in &constraints.device_hosts {
                for host in hosts {
                    assert!(
                        actual[device].x > actual[host].x,
                        "{case}: {device} must be right of {host}"
                    );
                }
            }
            results.push(serde_json::json!({
                "case":case,"fast_path":fast_path,"full_ms":full_ms,"cached_ms":cached_ms,
            }));
        }
        assert!(fast_paths > 0);
        assert!(fallbacks >= 3);
        serde_json::json!({"nodes":topology.nodes.len(),"edges":topology.edges.len(),"cases":results})
    }

    #[test]
    fn cached_overview_constraints_match_full_sync_for_drags_and_fallbacks() {
        for (name, yaml) in [
            (
                "grid-groups.yaml",
                include_bytes!("../../../../tests/fixtures/grid-groups.yaml").as_slice(),
            ),
            (
                "large-topology.yaml",
                include_bytes!("../../../../tests/fixtures/large-topology.yaml").as_slice(),
            ),
        ] {
            let doc = vmctl_vis_core::Document::from_upload(name, yaml).unwrap();
            compare_constraint_paths(&vmctl_vis_core::manifest::topology(&doc));
        }
    }

    #[test]
    #[ignore]
    fn profile_stack_drag_constraints() {
        let path = std::env::var("VMCTL_VIS_PROFILE_STACK").expect("VMCTL_VIS_PROFILE_STACK");
        let doc = vmctl_vis_core::Document::load(std::path::Path::new(&path)).unwrap();
        let topology = vmctl_vis_core::manifest::topology(&doc);
        println!("{}", compare_constraint_paths(&topology));
        let counts = topology.nic_counts();
        let mut positions = BTreeMap::new();
        sync_overview(&topology, &counts, &mut positions, 3);
        let started = std::time::Instant::now();
        let mut scene = Scene::overview_cards(&topology, &counts, &positions);
        println!("cards: {:?}", started.elapsed());
        scene.plan_dock_ports(&topology);
        scene.route_nics(&topology);
        println!("nics: {:?}", started.elapsed());
        scene.join_bindings(&topology);
        println!("devices: {:?}", started.elapsed());
        scene.cache_attachment_paths(&topology);
        for edge in topology.edges.iter().filter(|e| e.kind == EdgeKind::Device) {
            assert!(
                scene.cards[&edge.to].left() >= scene.cards[&edge.from].right(),
                "{}",
                edge.id
            );
        }
        println!("scene: {:?}", started.elapsed());
    }

    #[test]
    fn egress_resources_share_the_floor_after_all_other_resource_kinds() {
        let mut nodes: Vec<_> = (0..3)
            .map(|i| (format!("volume-{i}"), NodeKind::Volume))
            .chain(std::iter::once(("missing".into(), NodeKind::Missing)))
            .chain((0..32).map(|i| (format!("egress-{i:02}"), NodeKind::Egress)))
            .map(|(id, kind)| Node {
                name: id.clone(),
                id,
                kind,
                resources: Vec::new(),
                fields: Vec::new(),
            })
            .collect();
        // Declaration order must not affect the egress suffix or its floor.
        nodes.reverse();
        let topology = Topology {
            name: "egress-floor".into(),
            version: String::new(),
            source: String::new(),
            nodes,
            edges: Vec::new(),
            diagnostics: Vec::new(),
        };
        let mut positions = BTreeMap::new();
        sync_overview(&topology, &topology.nic_counts(), &mut positions, 3);
        assert_eq!(positions["missing"], pos2(0.0, ROW * 3.0));
        for i in 0..32 {
            assert_eq!(
                positions[&format!("egress-{i:02}")],
                pos2(0.0, (ROW * (i + 4) as f32).max(ROW * 4.0 + 28.0))
            );
        }
    }

    #[test]
    fn repeated_power_targets_do_not_change_controller_membership_or_placement() {
        let document = vmctl_vis_core::Document::from_upload(
            "power-targets.yaml",
            b"version: '0.6'\nvms:\n  target: {image: base}\n  controller: {image: base, power_target: target}\n",
        ).unwrap();
        let mut topology = vmctl_vis_core::manifest::topology(&document);
        let mut expected = BTreeMap::new();
        sync_overview(&topology, &topology.nic_counts(), &mut expected, 3);
        let power = topology
            .edges
            .iter()
            .find(|edge| edge.kind == EdgeKind::Power)
            .unwrap()
            .clone();
        for i in 0..100 {
            let mut edge = power.clone();
            edge.id = format!("repeated-power-{i}");
            topology.edges.push(edge);
        }
        let mut actual = BTreeMap::new();
        sync_overview(&topology, &topology.nic_counts(), &mut actual, 3);
        assert_eq!(actual, expected);
    }

    #[test]
    fn focus_collision_jumps_preserve_integer_and_dragged_fractional_positions() {
        let doc = vmctl_vis_core::Document::from_upload(
            "grid-groups.yaml",
            include_bytes!("../../../../tests/fixtures/grid-groups.yaml"),
        )
        .unwrap();
        let topology = vmctl_vis_core::manifest::topology(&doc);
        let index = TopologyIndex::new(&topology);
        let id = index.nodes.keys().next().copied().unwrap();
        let mut occupied = PlacementIndex::default();
        occupied.insert(Rect::from_min_max(
            pos2(-120.0, -3_000_000.0),
            pos2(120.0, 1_396_467.0 + 0.75),
        ));
        let mut distant = pos2(0.0, -2_975_970.0);
        clear_focus_collisions(&occupied, &index, id, &mut distant);
        assert_eq!(
            distant.y, 1_396_510.0,
            "long distances must not round across a valid row"
        );
        for case in 0..100 {
            let mut occupied = PlacementIndex::default();
            occupied.insert(Rect::from_min_max(
                pos2(-120.0, -60.0),
                pos2(120.0, 1000.0 + case as f32 * 513.0),
            ));
            occupied.insert(Rect::from_min_max(
                pos2(-120.0, 1100.0),
                pos2(120.0, 1400.0),
            ));
            let mut expected = pos2(0.0, if case % 2 == 0 { 0.0 } else { 0.375 });
            let mut actual = expected;
            while occupied.intersects(footprint(&index, id, expected)) {
                expected.y += ROW;
            }
            clear_focus_collisions(&occupied, &index, id, &mut actual);
            assert_eq!(actual, expected, "case {case}");
        }
    }

    #[test]
    fn seven_groups_wrap_in_three_columns_without_changing_internal_layout() {
        let doc = vmctl_vis_core::Document::from_upload(
            "grid-groups.yaml",
            include_bytes!("../../../../tests/fixtures/grid-groups.yaml"),
        )
        .unwrap();
        let topology = vmctl_vis_core::manifest::topology(&doc);
        let counts = topology.nic_counts();
        let mut positions = BTreeMap::new();
        sync_overview(&topology, &counts, &mut positions, 3);
        let mut bounds = Vec::new();
        for index in 0..7 {
            let host = positions[&format!("vm:host-{index}")];
            let dpu = positions[&format!("vm:dpu-{index}")];
            let device = positions[&format!("device:board-{index}")];
            assert_eq!(host - dpu, vec2(2.0 * COLUMN, 0.0));
            // The board docks flush against its rightmost machine.
            assert_eq!(device - host, vec2((CARD_SIZE.x + DEVICE_WIDTH) / 2.0, 0.0));
            if index > 0 {
                let previous = positions[&format!("vm:dpu-{}", index - 1)];
                if index % 3 == 0 {
                    assert_eq!(dpu.x, positions["vm:dpu-0"].x);
                    assert!(dpu.y > previous.y);
                } else {
                    assert!(dpu.x > previous.x);
                    assert_eq!(dpu.y, previous.y);
                }
            }
            bounds.push(group_bounds([host, dpu, device].into_iter().map(card)));
        }
        for (index, bound) in bounds.iter().enumerate() {
            for other in &bounds[index + 1..] {
                assert!(!bound.intersects(*other));
            }
            assert!(card(positions["vm:controller"]).bottom() < bound.top());
        }
        let before = positions.clone();
        sync_overview(&topology, &counts, &mut positions, 3);
        assert_eq!(positions, before);
        positions.clear();
        sync_overview(&topology, &counts, &mut positions, 2);
        assert_eq!(positions["vm:dpu-2"].x, positions["vm:dpu-0"].x);
        assert!(positions["vm:dpu-2"].y > positions["vm:dpu-0"].y);
    }

    #[test]
    fn blocked_columns_preserve_strict_distance_and_original_cable_order() {
        let mut columns = vec![
            (0.0, true),
            (0.75, true),
            (1.5, true),
            (0.0, false),
            (-0.0, true),
            (-1.0, true),
            (-0.999_999_94, true),
            (0.999_999_94, true),
            (1.0, true),
            (0.75, true),
            (65_536.0, true),
            (65_536.99, true),
            (65_537.0, true),
        ];
        // Shuffled indices distinguish original cable order from coordinate order.
        for offset in 0..columns.len() {
            columns.rotate_left(offset);
            let actual = blocked_column_fractions(&columns);
            for (index, &(x, blocked)) in columns.iter().enumerate() {
                if !blocked {
                    continue;
                }
                let peers: Vec<_> = columns
                    .iter()
                    .enumerate()
                    .filter(|(_, (other, blocked))| *blocked && (x - other).abs() < 1.0)
                    .map(|(index, _)| index)
                    .collect();
                let expected = (peers.iter().position(|&other| other == index).unwrap() + 1) as f32
                    / (peers.len() + 1) as f32;
                assert_eq!(actual[index], expected, "offset {offset}, index {index}");
            }
        }
    }

    #[test]
    fn nearest_placement_preserves_exhaustive_scores_and_ties() {
        let mut seed = 17_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as u32
        };
        for case in 0..160 {
            let columns = (random() % 8 + 1) as usize;
            let count = (random() % 25) as usize;
            let mut positions = BTreeMap::new();
            for index in 0..count {
                positions.insert(
                    index.to_string(),
                    pos2(
                        (random() % columns as u32) as f32 * COLUMN + (random() % 31) as f32,
                        (random() % 7) as f32 * ROW - 100.0,
                    ),
                );
            }
            let reserved = if case % 3 == 0 {
                vec![Rect::from_min_max(pos2(-130.0, -80.0), pos2(350.0, 360.0))]
            } else {
                Vec::new()
            };
            let preferred = pos2(
                (random() % (columns as u32 + 2)) as f32 * COLUMN * 0.5 - 80.0,
                (random() % 500) as f32 - 150.0,
            );
            let score = |p: Pos2| (p.x - preferred.x).abs() + (p.y - preferred.y) * 2.0;
            let expected = (0..=positions.len() * 2 + 1)
                .flat_map(|row| {
                    (0..columns).map(move |column| {
                        pos2(column as f32 * COLUMN, preferred.y + row as f32 * ROW)
                    })
                })
                .filter(|p| {
                    positions
                        .values()
                        .all(|q| !card(*q).expand(24.0).intersects(card(*p)))
                        && reserved
                            .iter()
                            .all(|r| !r.expand(12.0).intersects(card(*p)))
                })
                .min_by(|a, b| {
                    score(*a)
                        .total_cmp(&score(*b))
                        .then(a.y.total_cmp(&b.y))
                        .then(a.x.total_cmp(&b.x))
                });
            // The old bounded search could have no placement when every
            // candidate was reserved. Compare precisely the defined cases.
            if let Some(expected) = expected {
                place_near(&mut positions, "new", preferred, columns, &reserved);
                assert_eq!(positions["new"], expected, "case {case}");
            }
        }
    }

    #[test]
    fn components_do_not_connect_through_excluded_nodes() {
        let groups = components(
            BTreeSet::from(["a", "b", "c", "d"]),
            &[
                ("a", "b"),
                ("b", "a"),
                ("b", "excluded"),
                ("excluded", "c"),
                ("c", "c"),
            ],
        );
        assert_eq!(
            groups,
            vec![
                BTreeSet::from(["a", "b"]),
                BTreeSet::from(["c"]),
                BTreeSet::from(["d"])
            ]
        );
    }

    #[test]
    fn indexed_relationships_preserve_projected_and_declared_endpoints() {
        let topology = vmctl_vis_core::manifest::topology(&crate::test_support::document());
        let counts = topology.nic_counts();
        let mut positions = BTreeMap::new();
        sync_overview(&topology, &counts, &mut positions, 3);
        for scene in [
            Scene::overview(&topology, &counts, &positions),
            Scene::buses(&topology, &counts, &positions, &BTreeMap::new(), |_| true),
        ] {
            for selected in &topology.nodes {
                for node in &topology.nodes {
                    let expected = topology.edges.iter().any(|edge| {
                        scene.edge_active(edge, Some(&selected.id))
                            && (node.id == edge.from
                                || node.id == edge.to
                                || node.id == scene.endpoint(&edge.from)
                                || node.id == scene.endpoint(&edge.to))
                    });
                    assert_eq!(
                        scene.related(&topology, Some(&selected.id), &node.id),
                        expected
                    );
                    assert!(!scene.related(&topology, None, &node.id));
                }
            }
        }
    }

    /// Run explicitly with VMCTL_VIS_PROFILE_STACK=/path/to/stack.yaml.
    #[test]
    #[ignore]
    fn profile_stack_layout() {
        use std::time::Instant;
        #[cfg(feature = "profile")]
        let _capture = crate::performance::native_capture().unwrap();
        let path = std::env::var("VMCTL_VIS_PROFILE_STACK")
            .expect("Set VMCTL_VIS_PROFILE_STACK to a local YAML fixture");
        let started = Instant::now();
        let doc = vmctl_vis_core::Document::load(std::path::Path::new(&path)).unwrap();
        let parse_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        let topology = vmctl_vis_core::manifest::topology(&doc);
        let topology_ms = started.elapsed().as_secs_f64() * 1000.0;
        let counts = topology.nic_counts();
        let mut graph = super::super::Graph::default();
        let started = Instant::now();
        graph.sync(&topology, &counts);
        let initial_sync_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        std::hint::black_box(graph.scene(&topology, &counts));
        let initial_scene_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut subsequent_ms = Vec::new();
        for _ in 0..10 {
            let started = Instant::now();
            graph.sync(&topology, &counts);
            std::hint::black_box(graph.scene(&topology, &counts));
            subsequent_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "{}",
            serde_json::json!({
                "nodes": topology.nodes.len(), "edges": topology.edges.len(),
                "parse_ms": parse_ms, "topology_ms": topology_ms,
                "initial_sync_ms": initial_sync_ms, "initial_scene_ms": initial_scene_ms,
                "subsequent_sync_scene_ms": subsequent_ms,
            })
        );
    }
}
