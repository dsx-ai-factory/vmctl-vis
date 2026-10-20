use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{BTreeMap, BTreeSet};
use vmctl_viz_core::{EdgeKind, Node, NodeKind, Topology};

pub(super) const CARD_SIZE: Vec2 = vec2(210.0, 84.0);
pub(super) const COLUMN: f32 = 260.0;
pub(super) const HEADER_WIDTH: f32 = 250.0;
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

fn machine_order<'a>(t: &'a Topology, counts: &BTreeMap<String, usize>) -> Vec<&'a Node> {
    let mut machines: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine)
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

/// An upstream node is ungrouped and leads a network into a rack group.
/// Singleton networks confer no upstream role, regardless of NIC count.
pub(super) fn upstream_nodes(
    t: &Topology,
    presidents: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    let grouped: BTreeSet<_> = rack_memberships(t)
        .into_iter()
        .filter(|group| group.len() > 1)
        .flatten()
        .collect();
    t.edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Nic && grouped.contains(&edge.from))
        .filter_map(|edge| presidents.get(&edge.to))
        .filter(|president| !grouped.contains(*president))
        .cloned()
        .collect()
}

fn constrain_tiers(
    t: &Topology,
    leaders: &BTreeSet<String>,
    upstream: &BTreeSet<String>,
    positions: &mut BTreeMap<String, Pos2>,
) {
    // Hubs anchor the tops of their racks. Other rack members may sit beside
    // them; a global VM/resource row would inflate every box unnecessarily.
    for (id, p) in positions.iter_mut() {
        if upstream.contains(id) {
            p.y = UPSTREAM_Y;
        } else if leaders.contains(id) {
            p.y = 0.0;
        } else {
            p.y = p.y.max(0.0);
        }
    }
    let floor = positions
        .iter()
        .filter(|(id, _)| t.node(id).unwrap().kind != NodeKind::Egress)
        .map(|(_, p)| p.y + ROW + 28.0)
        .fold(0.0, f32::max);
    for (id, p) in positions.iter_mut() {
        if t.node(id).unwrap().kind == NodeKind::Egress {
            p.y = p.y.max(floor);
        }
    }
}

// Components use actual topology relations, never names such as "host" or
// "bmc". Power pairs form the smallest unit; shared devices join these units.
fn components<'a>(ids: BTreeSet<&'a str>, links: &[(&'a str, &'a str)]) -> Vec<BTreeSet<&'a str>> {
    let mut remaining = ids;
    let mut groups = Vec::new();
    while let Some(first) = remaining.pop_first() {
        let mut group = BTreeSet::from([first]);
        let mut pending = vec![first];
        while let Some(id) = pending.pop() {
            for &(a, b) in links {
                let other = if a == id {
                    b
                } else if b == id {
                    a
                } else {
                    continue;
                };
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
    let links: Vec<_> = t
        .edges
        .iter()
        .filter(|e| matches!(e.kind, EdgeKind::Power | EdgeKind::Device))
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect();
    let ids = t
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.kind, NodeKind::Machine | NodeKind::Device)
                || links.iter().any(|(a, b)| *a == n.id || *b == n.id)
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
    counts: &BTreeMap<String, usize>,
    presidents: &'a BTreeMap<String, String>,
) -> Vec<ResourceGroup<'a>> {
    let machines = machine_order(t, counts);
    let leaders: Vec<_> = machines
        .iter()
        .filter(|n| presidents.values().any(|id| id == &n.id))
        .map(|n| n.id.as_str())
        .collect();
    let memberships = rack_memberships(t);
    let mut groups: Vec<_> = memberships
        .iter()
        .map(|members| {
            members
                .iter()
                .map(|id| t.node(id).unwrap().id.as_str())
                .collect::<BTreeSet<_>>()
        })
        .map(|ids| {
            // A shared device takes precedence over network affiliation, keeping
            // its host/BMC groups together even when they use different networks.
            let owner = leaders
                .iter()
                .copied()
                .find(|id| ids.contains(id))
                .or_else(|| {
                    let mut weights = BTreeMap::<&str, usize>::new();
                    for edge in t
                        .edges
                        .iter()
                        .filter(|e| e.kind == EdgeKind::Nic && ids.contains(e.from.as_str()))
                    {
                        if let Some(president) = presidents.get(&edge.to) {
                            *weights.entry(president).or_default() += 1;
                        }
                    }
                    leaders
                        .iter()
                        .copied()
                        .filter(|id| weights.contains_key(id))
                        .min_by_key(|id| {
                            (
                                std::cmp::Reverse(weights[id]),
                                leaders.iter().position(|n| n == id),
                            )
                        })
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
                .filter(|id| leaders.contains(id))
                .map(move |id| (*id, owner))
        })
        .collect();
    for group in &mut groups {
        group.owner = group.owner.map(|id| owners.get(id).copied().unwrap_or(id));
    }
    groups.sort_by_key(|g| {
        (
            leaders.iter().position(|id| Some(*id) == g.owner),
            !g.owner.is_some_and(|id| g.ids.contains(id)),
            std::cmp::Reverse(g.priority),
            *g.ids.first().unwrap(),
        )
    });
    groups
}

// Keep device attachments next to their machines. Power-only controllers go
// below the devices, so host traffic never has to wrap around a BMC card.
fn group_positions(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
    group: &ResourceGroup<'_>,
    leaders: &BTreeSet<String>,
) -> BTreeMap<String, Pos2> {
    let power_links: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Power)
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect();
    let controllers: BTreeSet<_> = power_links
        .iter()
        .map(|(from, _)| *from)
        .filter(|id| {
            group.ids.contains(id)
                && !leaders.contains(*id)
                && !power_links.iter().any(|(_, to)| to == id)
                && !t
                    .edges
                    .iter()
                    .any(|e| e.kind == EdgeKind::Device && (e.from == *id || e.to == *id))
        })
        .collect();
    // A shared two-machine board has a natural left-to-right data path.
    // Put its most-connected device between the machines; management stays
    // below. This uses bindings, not model names or display metadata.
    let mut endpoints: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| t.node(id).unwrap().kind == NodeKind::Machine && !controllers.contains(id))
        .collect();
    endpoints.sort_by_key(|id| (!leaders.contains(*id), std::cmp::Reverse(counts[*id]), *id));
    let mut shared_devices: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| t.node(id).unwrap().kind == NodeKind::Device)
        .collect();
    shared_devices.sort_by_key(|id| {
        (
            std::cmp::Reverse(
                t.edges
                    .iter()
                    .filter(|e| e.kind == EdgeKind::Device && e.to == *id)
                    .count(),
            ),
            *id,
        )
    });
    if endpoints.len() == 2
        && (1..=2).contains(&shared_devices.len())
        && group.ids.len() == endpoints.len() + shared_devices.len() + controllers.len()
        && shared_devices.iter().all(|device| {
            endpoints.iter().all(|vm| {
                t.edges
                    .iter()
                    .any(|e| e.kind == EdgeKind::Device && e.from == *vm && e.to == *device)
            })
        })
    {
        let mut positions = BTreeMap::from([
            (endpoints[0].to_owned(), pos2(0.0, 0.0)),
            (endpoints[1].to_owned(), pos2(2.0 * COLUMN, 0.0)),
        ]);
        for (i, id) in shared_devices.into_iter().enumerate() {
            positions.insert(id.to_owned(), pos2(COLUMN, i as f32 * DEVICE_ROW));
        }
        for id in controllers {
            let target = power_links.iter().find(|(from, _)| *from == id).unwrap().1;
            let x = positions[target].x;
            place_near(&mut positions, id, pos2(x, DEVICE_ROW), 3, &[]);
        }
        return positions;
    }
    // Reserve a separate fan below the NIC fan for device traffic.
    let row = if !controllers.is_empty()
        && group
            .ids
            .iter()
            .any(|id| t.node(id).unwrap().kind == NodeKind::Device)
    {
        DEVICE_ROW
    } else {
        ROW
    };
    let machines = group
        .ids
        .iter()
        .copied()
        .filter(|id| t.node(id).unwrap().kind == NodeKind::Machine)
        .collect();
    let mut pairs = components(machines, &power_links);
    pairs.sort_by_key(|pair| {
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
        .filter(|id| leaders.contains(*id))
        .collect();
    hubs.sort_by_key(|id| (std::cmp::Reverse(counts[*id]), *id));
    let columns = ((pairs.len() as f32).sqrt().ceil().clamp(1.0, 4.0) as usize).max(hubs.len());
    let mut positions = BTreeMap::new();
    for (i, id) in hubs.iter().enumerate() {
        positions.insert((*id).to_owned(), pos2(i as f32 * COLUMN, 0.0));
    }
    let mut slots = BTreeMap::<usize, Vec<&str>>::new();
    let mut next_slot = hubs.len();
    for pair in &pairs {
        let slot = if let Some(index) = hubs.iter().position(|id| pair.contains(id)) {
            index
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
        members.sort_by_key(|id| {
            (
                !leaders.contains(*id),
                power_links
                    .iter()
                    .any(|(from, to)| from == id && pair.contains(to)),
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
    let mut devices: Vec<_> = group
        .ids
        .iter()
        .copied()
        .filter(|id| t.node(id).unwrap().kind != NodeKind::Machine)
        .collect();
    // Stable ownership order keeps shared devices between their attached groups.
    devices.sort();
    for id in devices {
        let neighbors: Vec<_> = t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Device && e.to == id)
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
        place_near(&mut positions, id, pos2(x, y), columns, &[]);
    }
    let controller_y = positions.values().map(|p| p.y + row).fold(row_y, f32::max);
    for id in controllers {
        let targets: Vec<_> = power_links
            .iter()
            .filter(|(from, _)| *from == id)
            .filter_map(|(_, to)| positions.get(*to))
            .collect();
        let x = targets.iter().map(|p| p.x).sum::<f32>() / targets.len().max(1) as f32;
        place_near(&mut positions, id, pos2(x, controller_y), columns, &[]);
    }
    positions
}

fn place_near(
    positions: &mut BTreeMap<String, Pos2>,
    id: &str,
    preferred: Pos2,
    columns: usize,
    reserved: &[Rect],
) {
    let p = (0..=positions.len() * 2 + 1)
        .flat_map(|r| {
            (0..columns).map(move |c| pos2(c as f32 * COLUMN, preferred.y + r as f32 * ROW))
        })
        .filter(|p| {
            positions
                .values()
                .all(|q| !card(*q).expand(24.0).intersects(card(*p)))
                && reserved
                    .iter()
                    .all(|rect| !rect.expand(12.0).intersects(card(*p)))
        })
        .min_by(|a, b| {
            let score = |p: &Pos2| (p.x - preferred.x).abs() + (p.y - preferred.y) * 2.0;
            score(a)
                .total_cmp(&score(b))
                .then(a.y.total_cmp(&b.y))
                .then(a.x.total_cmp(&b.x))
        })
        .unwrap();
    positions.insert(id.to_owned(), p);
}

pub(super) fn sync_overview(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
    positions: &mut BTreeMap<String, Pos2>,
) {
    profiling::scope!("layout.sync_overview");
    let presidents = presidents(t, counts);
    let leaders: BTreeSet<_> = presidents.values().cloned().collect();
    let upstream = upstream_nodes(t, &presidents);
    positions.retain(|id, _| t.node(id).is_some() && !presidents.contains_key(id));
    let groups = resource_groups(t, counts, &presidents);
    let machines = machine_order(t, counts);
    let order: Vec<_> = machines
        .iter()
        .filter(|n| {
            leaders.contains(&n.id)
                && groups
                    .iter()
                    .any(|g| g.owner == Some(n.id.as_str()) && g.ids.contains(n.id.as_str()))
        })
        .map(|n| n.id.as_str())
        .collect();
    let hub_order: Vec<_> = order
        .iter()
        .flat_map(|owner| {
            let group = groups.iter().find(|g| g.ids.contains(owner)).unwrap();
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
    let top_order: Vec<_> = machines
        .iter()
        .filter(|n| upstream.contains(&n.id))
        .map(|n| n.id.as_str())
        .collect();
    let rack_order: Vec<_> = hub_order
        .into_iter()
        .filter(|id| !upstream.contains(*id))
        .collect();
    if [&top_order, &rack_order].into_iter().any(|order| {
        order.windows(2).any(|pair| {
            positions
                .get(pair[0])
                .zip(positions.get(pair[1]))
                .is_some_and(|(a, b)| a.x >= b.x)
        })
    }) {
        // Preserve left-to-right NIC priority within each tier without pulling
        // a rack member away from its power/device component.
        positions.clear();
    }
    constrain_tiers(t, &leaders, &upstream, positions);
    if positions.len() == t.nodes.len() - presidents.len() {
        return;
    }
    let mut desired = BTreeMap::new();
    let mut column = 0;
    for owner in order.iter().copied().map(Some).chain(std::iter::once(None)) {
        let blocks: Vec<_> = groups
            .iter()
            .filter(|g| g.owner == owner && !g.ids.iter().all(|id| upstream.contains(*id)))
            .map(|g| group_positions(t, counts, g, &leaders))
            .filter(|p| !p.is_empty())
            .collect();
        let width = |block: &BTreeMap<String, Pos2>| {
            (block.values().map(|p| p.x).fold(0.0, f32::max) / COLUMN).round() as usize + 1
        };
        if blocks.is_empty() && owner.is_none_or(|id| upstream.contains(id)) {
            continue;
        }
        let columns = ((blocks.iter().map(BTreeMap::len).sum::<usize>() as f32)
            .sqrt()
            .ceil() as usize)
            .clamp(1, 4)
            .max(blocks.iter().map(width).max().unwrap_or(1))
            .min(blocks.iter().map(width).sum::<usize>().max(1));
        if let Some(id) = owner.filter(|id| !upstream.contains(*id)) {
            desired.insert(id.to_owned(), pos2(column as f32 * COLUMN, 0.0));
        }
        let mut x = 0;
        let mut y = 0.0;
        let mut next_y = y;
        for block in blocks {
            let span = width(&block);
            if x + span > columns {
                x = 0;
                y = next_y;
            }
            for (id, p) in block {
                let p = p + vec2((column + x) as f32 * COLUMN, y);
                next_y = next_y.max(p.y + ROW + 40.0);
                desired.insert(id, p);
            }
            x += span;
        }
        column += columns;
    }
    // Center the upstream tier over the racks it serves. It does not reserve
    // empty columns beside the compact rack boxes below.
    let rack_bounds = groups
        .iter()
        .filter(|group| group.ids.len() > 1)
        .flat_map(|group| {
            group
                .ids
                .iter()
                .filter_map(|id| desired.get(*id).copied())
                .map(card)
        })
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
    let reserved: Vec<_> = rack_memberships(t)
        .iter()
        .filter(|ids| ids.len() > 1)
        .map(|ids| {
            group_bounds(
                ids.iter()
                    .filter_map(|id| desired.get(id).copied())
                    .map(card),
            )
        })
        .collect();
    // Volumes, image builds and host interfaces sit near their owners, without
    // forcing every device below every VM. Egress alone retains a bottom tier.
    let mut resources: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| !presidents.contains_key(&n.id) && !desired.contains_key(&n.id))
        .collect();
    resources.sort_by_key(|n| (n.kind == NodeKind::Egress, n.kind, &n.id));
    for node in resources {
        let neighbors: Vec<_> = t
            .edges
            .iter()
            .filter_map(|e| {
                let id = if e.from == node.id {
                    &e.to
                } else if e.to == node.id {
                    &e.from
                } else {
                    return None;
                };
                desired.get(presidents.get(id).unwrap_or(id)).copied()
            })
            .collect();
        let x = neighbors.iter().map(|p| p.x).sum::<f32>() / neighbors.len().max(1) as f32;
        let y = if node.kind == NodeKind::Egress {
            desired
                .iter()
                .filter(|(id, _)| t.node(id).unwrap().kind != NodeKind::Egress)
                .map(|(_, p)| p.y + ROW)
                .fold(0.0, f32::max)
        } else {
            neighbors.iter().map(|p| p.y + ROW).fold(0.0, f32::max)
        };
        place_near(&mut desired, &node.id, pos2(x, y), column.max(1), &reserved);
    }
    for (id, mut p) in desired {
        if positions.contains_key(&id) {
            continue;
        }
        while positions
            .values()
            .any(|q| card(*q).expand(24.0).intersects(card(p)))
        {
            if leaders.contains(&id) {
                p.x += COLUMN;
            } else {
                p.y += ROW;
            }
        }
        positions.insert(id, p);
    }
    constrain_tiers(t, &leaders, &upstream, positions);
}

pub(super) fn sync_focus(
    t: &Topology,
    counts: &BTreeMap<String, usize>,
    network: &str,
    positions: &mut BTreeMap<String, Pos2>,
) {
    profiling::scope!("layout.sync_focus");
    let members = members(t, network);
    positions.retain(|id, _| members.contains(id.as_str()));
    let elected = presidents(t, counts).get(network).cloned();
    let machines: Vec<_> = machine_order(t, counts)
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
    for row in machines.chunks(3) {
        for (col, n) in row.iter().enumerate() {
            if positions.contains_key(&n.id) {
                continue;
            }
            let mut p = pos2(col as f32 * COLUMN, y);
            while positions.iter().any(|(id, q)| {
                footprint(t, id, *q)
                    .expand(18.0)
                    .intersects(footprint(t, &n.id, p))
            }) {
                p.y += ROW;
            }
            positions.insert(n.id.clone(), p);
        }
        y += row
            .iter()
            .map(|n| footprint(t, &n.id, Pos2::ZERO).height())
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
    let mut occupied = Vec::<Rect>::new();
    for id in ids {
        let p = positions.get_mut(&id).unwrap();
        while occupied
            .iter()
            .any(|r| r.expand(18.0).intersects(footprint(t, &id, *p)))
        {
            p.y += ROW;
        }
        occupied.push(footprint(t, &id, *p));
    }
}

pub(super) fn card(p: Pos2) -> Rect {
    Rect::from_center_size(p, CARD_SIZE)
}

fn footprint(t: &Topology, id: &str, p: Pos2) -> Rect {
    let mut r = card(p);
    r.max.y += 12.0
        + 26.0
            * t.edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Nic && e.from == id)
                .count() as f32;
    r
}

pub(super) struct Port {
    pub edge: String,
    pub network: String,
    pub rect: Rect,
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

pub(super) struct Scene {
    pub cards: BTreeMap<String, Rect>,
    pub bands: BTreeMap<String, Rect>,
    pub ports: Vec<Port>,
    pub presidents: BTreeMap<String, String>,
    /// Single-member network cards follow their VM in bus mode.
    pub network_owners: BTreeMap<String, String>,
    // Card placement constraints apply in both rendering modes; only compact
    // mode redirects network endpoints to an elected machine.
    pub layout_anchors: BTreeSet<String>,
    pub tier_labels: Vec<(&'static str, Rect)>,
    pub groups: Vec<RackGroup>,
    pub(super) network_indices: BTreeMap<String, usize>,
    pub(super) nic_paths: BTreeMap<String, Vec<Pos2>>,
    device_paths: BTreeMap<String, Vec<Pos2>>,
}

fn network_indices(t: &Topology) -> BTreeMap<String, usize> {
    let mut networks: Vec<_> = t.nodes.iter().filter(|n| is_network(n.kind)).collect();
    networks.sort_by_key(|n| (members(t, &n.id).len() < 2, &n.id));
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
        scene.route_nics(t);
        scene.route_devices(t);
        scene
    }

    pub(super) fn overview_cards(
        t: &Topology,
        counts: &BTreeMap<String, usize>,
        positions: &BTreeMap<String, Pos2>,
    ) -> Self {
        profiling::scope!("layout.overview");
        let cards = positions
            .iter()
            .map(|(id, p)| (id.clone(), card(*p)))
            .collect();
        let presidents = presidents(t, counts);
        let mut scene = Self {
            cards,
            bands: BTreeMap::new(),
            tier_labels: Vec::new(),
            groups: Vec::new(),
            ports: Vec::new(),
            layout_anchors: presidents.values().cloned().collect(),
            presidents,
            network_owners: BTreeMap::new(),
            network_indices: network_indices(t),
            nic_paths: BTreeMap::new(),
            device_paths: BTreeMap::new(),
        };
        scene.groups = rack_memberships(t)
            .into_iter()
            .filter(|members| members.len() > 1)
            .map(|members| {
                let representative = members
                    .iter()
                    .min_by_key(|id| {
                        (
                            t.node(id).unwrap().kind != NodeKind::Machine,
                            std::cmp::Reverse(counts[id.as_str()]),
                            *id,
                        )
                    })
                    .unwrap();
                let label = t
                    .short_name(&t.node(representative).unwrap().name)
                    .to_owned();
                let bounds =
                    group_bounds(members.iter().filter_map(|id| scene.cards.get(id).copied()));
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
        let cards: BTreeMap<_, _> = positions
            .iter()
            .map(|(id, p)| (id.clone(), card(*p)))
            .collect();
        let mut ports = Vec::new();
        let mut bounds = Rect::NOTHING;
        for (id, r) in &cards {
            bounds = bounds.union(*r);
            for (i, e) in t
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::Nic && e.from == *id)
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
        Self {
            cards,
            bands: BTreeMap::from([(network.into(), bounds)]),
            tier_labels: Vec::new(),
            groups: Vec::new(),
            ports,
            presidents: BTreeMap::new(),
            network_owners: BTreeMap::new(),
            layout_anchors: BTreeSet::new(),
            network_indices: network_indices(t),
            nic_paths: BTreeMap::new(),
            device_paths: BTreeMap::new(),
        }
    }

    pub fn network_color(&self, palette: crate::theme::Palette, id: &str) -> eframe::egui::Color32 {
        palette.network_at(self.network_indices.get(id).copied().unwrap_or(0))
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
                    .chain(self.device_paths.values())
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

    pub fn edge_active(&self, edge: &vmctl_viz_core::Edge, selected: Option<&str>) -> bool {
        selected.is_some_and(|id| {
            id == edge.from
                || id == edge.to
                || id == self.endpoint(&edge.from)
                || id == self.endpoint(&edge.to)
        })
    }

    pub fn related(&self, t: &Topology, selected: Option<&str>, id: &str) -> bool {
        t.edges.iter().any(|e| {
            self.edge_active(e, selected)
                && (id == e.from
                    || id == e.to
                    || id == self.endpoint(&e.from)
                    || id == self.endpoint(&e.to))
        })
    }

    pub fn attachment_path(&self, t: &Topology, edge: &vmctl_viz_core::Edge) -> Option<Vec<Pos2>> {
        if let Some(path) = self.device_paths.get(&edge.id) {
            return Some(path.clone());
        }
        let a = self.rect(&edge.from)?;
        let b = self.rect(&edge.to)?;
        let edges: Vec<_> = t.edges.iter().filter(|e| e.kind != EdgeKind::Nic).collect();
        let index = edges.iter().position(|e| e.id == edge.id)?;
        let fraction = (index + 1) as f32 / (edges.len() + 1) as f32;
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
            let x = self.bounds().right() + 20.0 + fraction * 40.0;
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
        if (a.center().y - b.center().y).abs() < 1.0 {
            let top = if a.center().y == 0.0 {
                self.groups
                    .iter()
                    .filter(|group| group.bounds.contains_rect(a) || group.bounds.contains_rect(b))
                    .map(|group| group.bounds.top())
                    .fold(a.top().min(b.top()), f32::min)
            } else {
                a.top().min(b.top())
            };
            let y = top - 16.0 - fraction * 16.0;
            return Some(vec![
                a.center_top(),
                pos2(a.center().x, y),
                pos2(b.center().x, y),
                b.center_top(),
            ]);
        }
        // Supporting links use the narrow inside edge of the destination
        // column's gutter, leaving the wider outer tracks for network cables.
        let (upper, lower) = if a.center().y < b.center().y {
            (a, b)
        } else {
            (b, a)
        };
        if edge.kind == EdgeKind::Power && upper.center().x == lower.center().x {
            let corridor = Rect::from_two_pos(upper.center_bottom(), lower.center_top());
            if self
                .cards
                .iter()
                .all(|(id, rect)| id == &edge.from || id == &edge.to || !rect.intersects(corridor))
            {
                let mut path = vec![upper.center_bottom(), lower.center_top()];
                if a.center().y > b.center().y {
                    path.reverse();
                }
                return Some(path);
            }
        }
        let x = lower.right() + 4.0 + fraction * 6.0;
        let y = upper.bottom() + 8.0 + fraction * 8.0;
        let approach = lower.top() - 8.0 - fraction * 8.0;
        let mut path = vec![
            upper.center_bottom(),
            pos2(upper.center().x, y),
            pos2(x, y),
            pos2(x, approach),
            pos2(lower.center().x, approach),
            lower.center_top(),
        ];
        if a.center().y > b.center().y {
            path.reverse();
        }
        Some(path)
    }

    pub fn nic_path(&self, edge: &vmctl_viz_core::Edge) -> Option<&[Pos2]> {
        self.nic_paths.get(&edge.id).map(Vec::as_slice)
    }

    pub(super) fn route_devices(&mut self, t: &Topology) {
        let mut edges: Vec<_> = t
            .edges
            .iter()
            .filter(|e| {
                e.kind == EdgeKind::Device
                    && self.cards.contains_key(&e.from)
                    && self.cards.contains_key(&e.to)
            })
            .collect();
        edges.sort_by_key(|e| (&e.from, &e.to, &e.id));
        let side = |id: &str, peer: Rect| {
            let own = self.cards[id];
            let center = self
                .groups
                .iter()
                .find(|g| g.members.contains(id))
                .map_or(own.center().x, |g| g.bounds.center().x);
            if (own.center().x - peer.center().x).abs() < 1.0 {
                own.center().x >= center
            } else {
                peer.center().x > own.center().x
            }
        };
        let mut slots = BTreeMap::<(&str, bool, bool), Vec<(&str, Pos2)>>::new();
        for edge in &edges {
            let a = self.cards[&edge.from];
            let b = self.cards[&edge.to];
            if a.center().y == b.center().y {
                continue;
            }
            for (id, own, peer) in [(&edge.from, a, b), (&edge.to, b, a)] {
                slots
                    .entry((id, own.center().y >= peer.center().y, side(id, peer)))
                    .or_default()
                    .push((&edge.id, peer.center()));
            }
        }
        for ports in slots.values_mut() {
            ports.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.0.cmp(b.0)));
        }
        let port = |id: &str, peer: &str, top: bool, edge: &str| {
            let r = self.cards[id];
            let right = side(id, self.cards[peer]);
            let ports = &slots[&(id, top, right)];
            let i = ports.iter().position(|p| p.0 == edge).unwrap();
            // Device ports occupy the shoulders; NICs and power use the center.
            // Stagger cross-column arrivals from departures in that column.
            // Otherwise a host->power leg can lie on a DPU->NIC leg even when
            // their horizontal tracks differ. Same-column links stay straight.
            let base = if top && (r.center().x - self.cards[peer].center().x).abs() >= 1.0 {
                84.0
            } else {
                60.0
            };
            let spacing = 12.0_f32
                .min((r.width() / 2.0 - 8.0 - base) / ports.len().saturating_sub(1).max(1) as f32);
            let offset = if right {
                base + i as f32 * spacing
            } else {
                -base - (ports.len() - 1 - i) as f32 * spacing
            };
            pos2(
                r.center().x + offset,
                if top { r.top() } else { r.bottom() },
            )
        };
        let obstacles: Vec<_> = self.cards.values().map(|r| r.expand(10.0)).collect();
        let mut tracks = BTreeMap::<u32, Vec<Vec<(f32, f32)>>>::new();
        for edge in edges {
            let same_row = self.cards[&edge.from].center().y == self.cards[&edge.to].center().y;
            if same_row {
                let a = self.cards[&edge.from];
                let b = self.cards[&edge.to];
                let mut peers: Vec<_> = t
                    .edges
                    .iter()
                    .filter(|e| {
                        e.kind == EdgeKind::Device && e.from == edge.from && e.to == edge.to
                    })
                    .collect();
                peers.sort_by_key(|e| &e.id);
                let i = peers.iter().position(|e| e.id == edge.id).unwrap();
                let spacing = 12.0_f32.min((a.height() - 24.0) / peers.len() as f32);
                let offset = (i as f32 - (peers.len() - 1) as f32 / 2.0) * spacing;
                let right = a.center().x < b.center().x;
                let start = pos2(
                    if right { a.right() } else { a.left() },
                    a.center().y + offset,
                );
                let end = pos2(
                    if right { b.left() } else { b.right() },
                    b.center().y + offset,
                );
                let mut path = vec![start, end];
                if self.cards.iter().any(|(id, r)| {
                    id != &edge.from
                        && id != &edge.to
                        && r.expand(10.0).intersects(Rect::from_two_pos(start, end))
                }) {
                    let stub = vec2(if right { 12.0 } else { -12.0 }, 0.0);
                    if let Some(route) =
                        super::buses::orthogonal_route(start + stub, end - stub, &obstacles)
                    {
                        path = std::iter::once(start)
                            .chain(route)
                            .chain(std::iter::once(end))
                            .collect();
                    }
                }
                self.device_paths.insert(edge.id.clone(), path);
                continue;
            }
            let reverse = self.cards[&edge.from].center().y > self.cards[&edge.to].center().y;
            let (upper, lower) = if reverse {
                (&edge.to, &edge.from)
            } else {
                (&edge.from, &edge.to)
            };
            let start = port(upper, lower, false, &edge.id);
            let end = port(lower, upper, true, &edge.id);
            let track = cable_track(tracks.entry(start.y.to_bits()).or_default(), start.x, end.x);
            let y = start.y + 36.0 + track as f32 * 12.0;
            let mut path = if (start.x - end.x).abs() < 0.1 {
                vec![start, end]
            } else {
                vec![start, pos2(start.x, y), pos2(end.x, y), end]
            };
            let blocked = path.windows(2).any(|pair| {
                self.cards.iter().any(|(id, r)| {
                    id != upper
                        && id != lower
                        && r.expand(10.0)
                            .intersects(Rect::from_two_pos(pair[0], pair[1]))
                })
            }) || y > end.y - 10.0;
            if blocked {
                let start_stub = start + vec2(0.0, 12.0);
                let end_stub = end - vec2(0.0, 12.0);
                if let Some(route) =
                    super::buses::orthogonal_route(start_stub, end_stub, &obstacles)
                {
                    path = std::iter::once(start)
                        .chain(route)
                        .chain(std::iter::once(end))
                        .collect();
                }
            }
            if reverse {
                path.reverse();
            }
            self.device_paths.insert(edge.id.clone(), path);
        }
    }

    fn route_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_nics");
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
        let mut slots = BTreeMap::<(&str, bool), Vec<(&str, Pos2, &str)>>::new();
        for edge in &cables {
            let a = self.cards[&edge.from];
            let b = self.cards[self.endpoint(&edge.to)];
            let same_row = (a.center().y - b.center().y).abs() < 1.0;
            slots
                .entry((&edge.from, same_row || a.center().y > b.center().y))
                .or_default()
                .push((&edge.id, b.center(), &edge.to));
            slots
                .entry((
                    self.endpoint(&edge.to),
                    same_row || b.center().y > a.center().y,
                ))
                .or_default()
                .push((&edge.id, a.center(), &edge.to));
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
        let port = |id: &str, top: bool, edge: &str| {
            let r = self.cards[id];
            let ports = &slots[&(id, top)];
            let index = ports.iter().position(|p| p.0 == edge).unwrap();
            let spacing = 14.0_f32.min((r.width() - 32.0) / ports.len().max(1) as f32);
            pos2(
                r.center().x + (index as f32 - (ports.len() - 1) as f32 / 2.0) * spacing,
                if top { r.top() } else { r.bottom() },
            )
        };
        let mut paths = BTreeMap::new();
        let mut top = Vec::new();
        let mut down = Vec::new();
        for edge in cables {
            let president = self.endpoint(&edge.to);
            let member = self.cards[&edge.from];
            let leader = self.cards[president];
            if (member.center().y - leader.center().y).abs() < 1.0 {
                top.push((
                    edge,
                    port(&edge.from, true, &edge.id),
                    port(president, true, &edge.id),
                ));
            } else {
                let reverse = leader.center().y < member.center().y;
                let (upper, lower) = if reverse {
                    (president, edge.from.as_str())
                } else {
                    (edge.from.as_str(), president)
                };
                let start = port(upper, false, &edge.id);
                let end = port(lower, true, &edge.id);
                let obstructed = self.cards.iter().any(|(id, r)| {
                    id != &edge.from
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
        let mut tracks = Vec::new();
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
        let mut tracks = BTreeMap::<u32, Vec<Vec<(f32, f32)>>>::new();
        for (index, (edge, start, end, obstructed, lower, reverse)) in down.iter().enumerate() {
            let column: Vec<_> = down
                .iter()
                .enumerate()
                .filter(|(_, (_, _, _, blocked, other_lower, _))| {
                    *blocked
                        && (self.cards[lower].center().x - self.cards[other_lower].center().x).abs()
                            < 1.0
                })
                .map(|(i, _)| i)
                .collect();
            let fraction = (column.iter().position(|i| *i == index).unwrap_or(0) + 1) as f32
                / (column.len() + 1) as f32;
            let x = if *obstructed {
                let card = self.cards[lower];
                let left = self
                    .groups
                    .iter()
                    .find(|g| g.members.contains(lower))
                    .is_some_and(|g| card.center().x < g.bounds.center().x);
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
        self.nic_paths = paths;
    }
}

fn cable_track(tracks: &mut Vec<Vec<(f32, f32)>>, a: f32, b: f32) -> usize {
    let span = (a.min(b) - 6.0, a.max(b) + 6.0);
    let track = tracks
        .iter()
        .position(|used| {
            used.iter()
                .all(|other| span.1 < other.0 || span.0 > other.1)
        })
        .unwrap_or(tracks.len());
    if track == tracks.len() {
        tracks.push(Vec::new());
    }
    tracks[track].push(span);
    track
}
