// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared network segments sit below the existing card layout. Show all adds
//! single-member networks as cards beside their VM. Every NIC terminates at its declared
//! network, never at a VM elected to stand in for the network.
use super::{layout::HEADER_WIDTH, *};

const BUS_HEIGHT: f32 = 64.0;
const BUS_GAP: f32 = 16.0;

impl Scene {
    pub(super) fn buses(
        t: &Topology,
        nic_counts: &BTreeMap<String, usize>,
        positions: &BTreeMap<String, Pos2>,
        offsets: &BTreeMap<String, f32>,
        show_network: impl Fn(&str) -> bool,
    ) -> Self {
        profiling::scope!("layout.buses");
        let members = layout::network_members(t);
        let mut scene = Self::overview_cards(t, nic_counts, positions);
        scene.presidents.clear();
        let network_ids: BTreeSet<_> = t
            .nodes
            .iter()
            .filter(|node| is_network(node.kind))
            .map(|node| node.id.as_str())
            .collect();
        scene
            .cards
            .retain(|id, _| !network_ids.contains(id.as_str()));
        scene.place_local_networks(&members, &show_network);
        let bounds = scene.bounds();
        let bounds = if bounds.is_finite() {
            bounds
        } else {
            Rect::from_min_max(pos2(-105.0, -42.0), pos2(105.0, 42.0))
        };
        let left = bounds.left() - HEADER_WIDTH - 30.0;
        let right = bounds.right() + 70.0;
        let mut top = bounds.bottom() + 100.0;
        let mut networks: Vec<_> = scene.network_indices.iter().collect();
        networks.sort_by_key(|(_, index)| **index);
        for (id, _) in networks {
            if scene.network_owners.contains_key(id)
                || (!show_network(id) && members.get(id.as_str()).map_or(0, BTreeSet::len) < 2)
            {
                continue;
            }
            top += offsets.get(id).copied().unwrap_or(0.0);
            scene.bands.insert(
                id.clone(),
                Rect::from_min_max(pos2(left, top), pos2(right, top + BUS_HEIGHT)),
            );
            top += BUS_HEIGHT + BUS_GAP;
        }
        scene.plan_dock_ports(t);
        scene.route_local_nics(t);
        scene.route_bus_nics(t);
        scene.join_bindings(t);
        scene.cache_attachment_paths(t);
        scene.index_related(t);
        scene
    }

    fn place_local_networks(
        &mut self,
        members: &BTreeMap<&str, BTreeSet<&str>>,
        show_network: &impl Fn(&str) -> bool,
    ) {
        profiling::scope!("layout.place_local_networks");
        let mut local = BTreeMap::<String, Vec<String>>::new();
        for id in self.network_indices.keys() {
            if !show_network(id) {
                continue;
            }
            let Some(members) = members.get(id.as_str()) else {
                continue;
            };
            if members.len() == 1 {
                let owner = *members.first().unwrap();
                self.network_owners.insert(id.clone(), owner.into());
                local.entry(owner.into()).or_default().push(id.clone());
            }
        }
        let mut local: Vec<_> = local.into_iter().collect();
        local.sort_by(|(a, _), (b, _)| {
            self.cards[a]
                .center()
                .y
                .total_cmp(&self.cards[b].center().y)
                .then(
                    self.cards[a]
                        .center()
                        .x
                        .total_cmp(&self.cards[b].center().x),
                )
                .then(a.cmp(b))
        });
        let rectangles: Vec<_> = self
            .cards
            .values()
            .copied()
            .chain(self.groups.iter().map(|g| g.bounds))
            .collect();
        let center_x = rectangles
            .iter()
            .copied()
            .fold(Rect::NOTHING, Rect::union)
            .center()
            .x;
        let mut occupied = layout::PlacementIndex::default();
        for rect in rectangles {
            occupied.insert(rect.expand(24.0));
        }
        let group_bounds: BTreeMap<_, _> = self
            .groups
            .iter()
            .flat_map(|group| {
                group
                    .members
                    .iter()
                    .map(move |id| (id.as_str(), group.bounds))
            })
            .collect();
        for (owner, networks) in local {
            let vm = self.cards[&owner];
            let anchor = group_bounds.get(owner.as_str()).copied().unwrap_or(vm);
            // A compact block keeps many local segments beside their VM rather
            // than creating another tall stack or moving existing resources.
            let columns = (networks.len() as f32).sqrt().ceil().min(4.0) as usize;
            let rows = networks.len().div_ceil(columns);
            let size = vec2(
                (columns - 1) as f32 * layout::COLUMN + layout::CARD_SIZE.x,
                (rows - 1) as f32 * 128.0 + layout::CARD_SIZE.y,
            );
            let candidate = |right: bool| {
                let x = if right {
                    anchor.right() + 40.0
                } else {
                    anchor.left() - 40.0 - size.x
                };
                let mut block =
                    Rect::from_min_size(pos2(x, vm.top() - (rows / 2) as f32 * 128.0), size);
                while occupied.intersects(block) {
                    block = block.translate(vec2(
                        if right {
                            layout::COLUMN
                        } else {
                            -layout::COLUMN
                        },
                        0.0,
                    ));
                }
                block
            };
            // Keep the block on the outward side while its owner moves. A
            // nearest-free-side comparison can suddenly flip across the rack
            // when dragging changes the width of an adjacent grid gutter.
            let block = candidate(anchor.center().x >= center_x);
            for (index, network) in networks.into_iter().enumerate() {
                let min = block.min
                    + vec2(
                        (index % columns) as f32 * layout::COLUMN,
                        (index / columns) as f32 * 128.0,
                    );
                self.cards
                    .insert(network, Rect::from_min_size(min, layout::CARD_SIZE));
            }
            occupied.insert(block.expand(24.0));
        }
    }

    fn route_bus_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_bus_nics");
        let mut cables: Vec<_> = t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Nic && self.bands.contains_key(&e.to))
            .collect();
        cables.sort_by(|a, b| {
            a.from
                .cmp(&b.from)
                .then(a.to.cmp(&b.to))
                .then(a.id.cmp(&b.id))
        });
        let mut ports = BTreeMap::<&str, Vec<&str>>::new();
        for edge in &cables {
            ports
                .entry(self.member_card(edge))
                .or_default()
                .push(&edge.id);
        }
        let ports: BTreeMap<_, _> = ports
            .into_values()
            .flat_map(|ports| {
                let count = ports.len();
                ports
                    .into_iter()
                    .enumerate()
                    .map(move |(slot, id)| (id, (slot, count)))
            })
            .collect();
        let lanes = layout::blocked_column_fractions(
            &cables
                .iter()
                .map(|edge| {
                    let card = self.cards.get(self.member_card(edge));
                    (card.map_or(0.0, |card| card.center().x), card.is_some())
                })
                .collect::<Vec<_>>(),
        );
        let card_ids: Vec<_> = self.cards.keys().collect();
        let obstacles = layout::RectIndex::new(self.cards.values().copied());
        let mut right_boundaries: Vec<_> = self.cards.values().map(Rect::right).collect();
        let mut left_boundaries: Vec<_> = self.cards.values().map(Rect::left).collect();
        for boundaries in [&mut right_boundaries, &mut left_boundaries] {
            boundaries.sort_by(f32::total_cmp);
            boundaries.dedup();
        }
        // A cable looking for a free channel keeps off the lanes of others.
        let planned = self.lanes();
        let in_lane = |x: f32| {
            planned
                .get(planned.partition_point(|lane| *lane < x - 3.0))
                .is_some_and(|lane| *lane <= x + 3.0)
        };
        let mut paths = BTreeMap::new();
        for (index, edge) in cables.iter().enumerate() {
            let from = self.member_card(edge);
            let (Some(card), Some(bus)) = (self.cards.get(from), self.bands.get(&edge.to)) else {
                continue;
            };
            let (slot, port_count) = ports[edge.id.as_str()];
            // A drop may pass behind the rail of a bar on a lower row.
            let clear = |a: Pos2, b: Pos2| {
                let segment = Rect::from_two_pos(a, b).expand(1.0);
                !obstacles.any(segment, |index| {
                    card_ids[index] != from
                        && !(a.x == b.x && self.behind_rail(card_ids[index], a.x))
                })
            };
            let end_y = bus.center().y;
            // A docked device's cable leaves its right edge and drops along
            // its own lane beside the dock.
            if let Some(port) = self.dock_port(from, &edge.id) {
                let turn = pos2(port.lane, port.at.y);
                let x = if clear(turn, pos2(port.lane, end_y)) {
                    port.lane
                } else {
                    // A blocked lane moves to the nearest free channel right
                    // of the dock. Each cable keeps its own offset there, so
                    // the cables of one column still run apart.
                    let gutter = 10.0 + port.lane - card.right() - layout::DOCK_GUTTER;
                    nearest_channels(&right_boundaries, &left_boundaries, gutter, port.lane)
                        .find(|x| {
                            *x > bus.left() + HEADER_WIDTH + 12.0
                                && *x < bus.right() - 14.0
                                && *x > card.right() + 2.0
                                && clear(turn, pos2(*x, turn.y))
                                && clear(pos2(*x, turn.y), pos2(*x, end_y))
                        })
                        .unwrap_or(port.lane)
                };
                paths.insert(
                    edge.id.clone(),
                    vec![port.at, pos2(x, turn.y), pos2(x, end_y)],
                );
                continue;
            }
            let spacing = 14.0_f32.min((card.width() - 32.0) / port_count as f32);
            let start = pos2(
                card.center().x + (slot as f32 - (port_count - 1) as f32 / 2.0) * spacing,
                card.bottom(),
            );
            // Give every cable in a column a separate gutter track, including
            // repeated NICs and machines stacked above one another.
            let lane = lanes[index];
            let gutter = 10.0 + lane * 28.0;
            let y = start.y + 10.0 + (1.0 - (slot + 1) as f32 / (port_count + 1) as f32) * 16.0;
            let x = if !in_lane(start.x) && clear(start, pos2(start.x, end_y)) {
                start.x
            } else if !clear(start, pos2(start.x, y)) {
                // Every alternative begins with this segment. A blocked stub
                // makes all channels fail, so keep the existing fallback now.
                card.right() + gutter
            } else {
                // Off-grid upstream cards or manual drags may block the usual
                // gutter. Search alternatives only when the direct route is blocked.
                nearest_channels(&right_boundaries, &left_boundaries, gutter, start.x)
                    .find(|x| {
                        *x > bus.left() + HEADER_WIDTH + 12.0
                            && *x < bus.right() - 14.0
                            && !in_lane(*x)
                            && clear(pos2(start.x, y), pos2(*x, y))
                            && clear(pos2(*x, y), pos2(*x, end_y))
                    })
                    .unwrap_or(card.right() + gutter)
            };
            paths.insert(
                edge.id.clone(),
                vec![start, pos2(start.x, y), pos2(x, y), pos2(x, end_y)],
            );
        }
        self.nic_paths.extend(paths);
    }

    fn route_local_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_local_nics");
        let obstacles: Vec<_> = self.cards.values().map(|r| r.expand(6.0)).collect();
        let router = OrthogonalRouter::new(&obstacles);
        let blocked_cards = layout::RectIndex::new(self.cards.values().map(|r| r.expand(2.0)));
        let card_ids: Vec<_> = self.cards.keys().collect();
        let mut edges: Vec<_> = t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Nic && self.network_owners.contains_key(&e.to))
            .collect();
        edges.sort_by(|a, b| {
            a.from
                .cmp(&b.from)
                .then(a.to.cmp(&b.to))
                .then(a.id.cmp(&b.id))
        });
        let right =
            |e: &Edge| self.cards[&e.to].center().x > self.cards[self.member_card(e)].center().x;
        let mut peers = BTreeMap::<(&str, bool), Vec<&str>>::new();
        let mut attachments = BTreeMap::<&str, Vec<&str>>::new();
        for edge in &edges {
            peers
                .entry((self.member_card(edge), right(edge)))
                .or_default()
                .push(&edge.id);
            attachments.entry(&edge.to).or_default().push(&edge.id);
        }
        let ranks = |groups: Vec<Vec<&str>>| -> BTreeMap<String, (usize, usize)> {
            groups
                .into_iter()
                .flat_map(|ids| {
                    let count = ids.len();
                    ids.into_iter()
                        .enumerate()
                        .map(move |(index, id)| (id.to_owned(), (index, count)))
                })
                .collect()
        };
        let peers = ranks(peers.into_values().collect());
        let attachments = ranks(attachments.into_values().collect());
        let hosts: BTreeSet<_> = self.docks.values().map(String::as_str).collect();
        let mut paths = BTreeMap::new();
        for edge in &edges {
            let from = self.member_card(edge);
            let vm = self.cards[from];
            let network = self.cards[&edge.to];
            let side = right(edge);
            let (slot, peer_count) = peers[&edge.id];
            let spacing = 8.0_f32.min((vm.height() - 24.0) / peer_count as f32);
            let (attachment, attachment_count) = attachments[&edge.id];
            let end_spacing = 8.0_f32.min((network.height() - 24.0) / attachment_count as f32);
            let start = pos2(
                if side { vm.right() } else { vm.left() },
                vm.center().y + (slot as f32 - (peer_count - 1) as f32 / 2.0) * spacing,
            );
            let end = pos2(
                if side {
                    network.left()
                } else {
                    network.right()
                },
                network.center().y
                    + (attachment as f32 - (attachment_count - 1) as f32 / 2.0) * end_spacing,
            );
            let direction = if side { 1.0 } else { -1.0 };
            let dock = self.dock_port(from, &edge.id);
            // A docked device's left edge is its host: always leave by the right.
            let start = dock.map_or(start, |port| port.at);
            let start_stub = match dock {
                Some(port) => pos2(port.lane, start.y),
                None => {
                    start
                        + vec2(
                            direction * (10.0 + (slot + 1) as f32 / (peer_count + 1) as f32 * 18.0),
                            0.0,
                        )
                }
            };
            let end_stub = end - vec2(direction * 10.0, 0.0);
            let mut path = vec![start, start_stub, pos2(start_stub.x, end.y), end];
            // A dock covers its host's right edge: that cable leaves by the
            // top instead and passes over the dock, or by the bottom and
            // under it where bars cover the top.
            let (start, start_stub) = if side && hosts.contains(from) {
                let (edge, away) = if self.covered(from) {
                    (vm.bottom(), -1.0)
                } else {
                    (vm.top(), 1.0)
                };
                let start = pos2(vm.right() - 16.0 - slot as f32 * spacing, edge);
                let stub = start - vec2(0.0, away * (start_stub.x - vm.right()));
                path = vec![
                    start,
                    stub,
                    pos2(end_stub.x, stub.y),
                    pos2(end_stub.x, end.y),
                    end,
                ];
                (start, stub)
            } else {
                (start, start_stub)
            };
            let blocked = path.windows(2).any(|pair| {
                blocked_cards.any(Rect::from_two_pos(pair[0], pair[1]), |index| {
                    card_ids[index] != from && card_ids[index] != &edge.to
                })
            });
            if blocked && let Some(route) = router.route(start_stub, end_stub) {
                path = std::iter::once(start)
                    .chain(route)
                    .chain(std::iter::once(end))
                    .collect();
            }
            paths.insert(edge.id.clone(), path);
        }
        self.nic_paths.extend(paths);
    }
}

fn nearest_channels<'a>(
    rights: &'a [f32],
    lefts: &'a [f32],
    gutter: f32,
    start: f32,
) -> impl Iterator<Item = f32> + 'a {
    let sides = [(rights, gutter), (lefts, -gutter)];
    let mut before =
        sides.map(|(values, offset)| values.partition_point(|value| *value + offset < start));
    let mut after = before;
    let mut previous = None;
    std::iter::from_fn(move || {
        loop {
            let candidate = (0..4)
                .filter_map(|stream| {
                    let side = stream / 2;
                    let index = if stream % 2 == 0 {
                        before[side].checked_sub(1)?
                    } else {
                        after[side]
                    };
                    sides[side]
                        .0
                        .get(index)
                        .map(|value| (stream, *value + sides[side].1))
                })
                .min_by(|a, b| {
                    (a.1 - start)
                        .abs()
                        .total_cmp(&(b.1 - start).abs())
                        .then(a.1.total_cmp(&b.1))
                });
            let (stream, value) = candidate?;
            if stream % 2 == 0 {
                before[stream / 2] -= 1;
            } else {
                after[stream / 2] += 1;
            }
            if previous == Some(value) {
                continue;
            }
            previous = Some(value);
            return Some(value);
        }
    })
}

/// Grids of at most this many cells keep the state of every cell in flat
/// arrays and mark every blocked step before searching. Larger grids keep
/// only the cells they reach and test each step as they come to it.
const DENSE_CELLS: usize = 1 << 18;

/// Shared obstacle boundaries and collision index for all routes in a scene.
pub(super) struct OrthogonalRouter {
    xs: Vec<f32>,
    ys: Vec<f32>,
    obstacles: layout::RectIndex,
    /// The rectangles of `obstacles`, in the order given.
    rectangles: Vec<Rect>,
    #[cfg(test)]
    visited_states: std::cell::Cell<usize>,
    #[cfg(test)]
    reverse_states: std::cell::Cell<usize>,
}

/// Merge two route endpoints into shared coordinates without copying the grid.
struct Coordinates<'a> {
    base: &'a [f32],
    extras: Vec<(usize, f32)>,
}

impl<'a> Coordinates<'a> {
    fn new(base: &'a [f32], first: f32, last: f32) -> Self {
        let mut values = vec![first, last];
        values.sort_by(f32::total_cmp);
        values.dedup();
        values.retain(|value| {
            base.binary_search_by(|other| other.partial_cmp(value).unwrap())
                .is_err()
        });
        let extras = values
            .into_iter()
            .enumerate()
            .map(|(offset, value)| (base.partition_point(|other| *other < value) + offset, value))
            .collect();
        Self { base, extras }
    }

    fn len(&self) -> usize {
        self.base.len() + self.extras.len()
    }

    fn value(&self, index: usize) -> f32 {
        let mut offset = 0;
        for &(position, value) in &self.extras {
            if position == index {
                return value;
            }
            if position < index {
                offset += 1;
            }
        }
        self.base[index - offset]
    }

    /// Every coordinate, in order.
    fn values(&self) -> Vec<f32> {
        let mut values = Vec::with_capacity(self.len());
        values.extend_from_slice(self.base);
        // Each extra's position already counts the extras before it.
        for &(position, value) in &self.extras {
            values.insert(position, value);
        }
        values
    }

    fn index(&self, value: f32) -> usize {
        if let Some(&(index, _)) = self.extras.iter().find(|(_, extra)| *extra == value) {
            return index;
        }
        self.base
            .binary_search_by(|other| other.partial_cmp(&value).unwrap())
            .unwrap()
            + self
                .extras
                .iter()
                .filter(|(_, extra)| *extra < value)
                .count()
    }
}

/// The best known cost of each grid cell a search has reached, and the cell
/// it was reached from.
trait Reached {
    fn get(&self, cell: usize) -> Option<(f32, usize)>;
    fn set(&mut self, cell: usize, cost: f32, from: usize);
    fn len(&self) -> usize;
}

impl Reached for std::collections::HashMap<usize, (f32, usize)> {
    fn get(&self, cell: usize) -> Option<(f32, usize)> {
        std::collections::HashMap::get(self, &cell).copied()
    }

    fn set(&mut self, cell: usize, cost: f32, from: usize) {
        self.insert(cell, (cost, from));
    }

    fn len(&self) -> usize {
        std::collections::HashMap::len(self)
    }
}

/// Every cell of a small grid. Both arrays start zeroed, which costs
/// nothing for the cells a search never touches.
struct DenseReached {
    costs: Vec<f32>,
    /// One more than the cell each cell was reached from; zero if unreached.
    from: Vec<u32>,
    len: usize,
}

impl DenseReached {
    fn new(cells: usize) -> Self {
        Self {
            costs: vec![0.0; cells],
            from: vec![0; cells],
            len: 0,
        }
    }
}

impl Reached for DenseReached {
    fn get(&self, cell: usize) -> Option<(f32, usize)> {
        let from = self.from[cell];
        (from != 0).then(|| (self.costs[cell], from as usize - 1))
    }

    fn set(&mut self, cell: usize, cost: f32, from: usize) {
        self.len += usize::from(self.from[cell] == 0);
        self.costs[cell] = cost;
        // The first cell has no predecessor, and nothing reads the one
        // stored for it: it stands for itself.
        self.from[cell] = if from == usize::MAX { cell } else { from } as u32 + 1;
    }

    fn len(&self) -> usize {
        self.len
    }
}

/// The steps between adjacent cells of a grid that an obstacle blocks: one
/// bit per step along a row, and one per step along a column. A step is
/// blocked exactly when its segment intersects an obstacle, edges included.
struct Steps {
    width: usize,
    height: usize,
    /// Row by row: `width - 1` steps along each row.
    across: Vec<u64>,
    /// Column by column: `height - 1` steps along each column.
    along: Vec<u64>,
}

impl Steps {
    fn new(obstacles: &[Rect], xs: &[f32], ys: &[f32]) -> Self {
        fn fill(bits: &mut [u64], start: usize, end: usize) {
            let (first, last) = (start / 64, (end - 1) / 64);
            let head = u64::MAX << (start % 64);
            let tail = u64::MAX >> (63 - (end - 1) % 64);
            if first == last {
                bits[first] |= head & tail;
            } else {
                bits[first] |= head;
                bits[first + 1..last].fill(u64::MAX);
                bits[last] |= tail;
            }
        }
        let (width, height) = (xs.len(), ys.len());
        let mut steps = Self {
            width,
            height,
            across: vec![0; ((width - 1) * height).div_ceil(64)],
            along: vec![0; (width * (height - 1)).div_ceil(64)],
        };
        for obstacle in obstacles {
            // The grid lines within the obstacle, its own edges included.
            let columns = xs.partition_point(|x| *x < obstacle.left())
                ..xs.partition_point(|x| *x <= obstacle.right());
            let rows = ys.partition_point(|y| *y < obstacle.top())
                ..ys.partition_point(|y| *y <= obstacle.bottom());
            // A step meets the obstacle when it ends on or past the near
            // edge and starts on or before the far one.
            let (start, end) = (columns.start.max(1) - 1, columns.end.min(width - 1));
            if start < end {
                for row in rows.clone() {
                    fill(
                        &mut steps.across,
                        row * (width - 1) + start,
                        row * (width - 1) + end,
                    );
                }
            }
            let (start, end) = (rows.start.max(1) - 1, rows.end.min(height - 1));
            if start < end {
                for column in columns {
                    fill(
                        &mut steps.along,
                        column * (height - 1) + start,
                        column * (height - 1) + end,
                    );
                }
            }
        }
        steps
    }

    /// Whether the step between two adjacent cells is blocked. `down` tells
    /// a step along a column from one along a row.
    fn blocked(&self, a: usize, b: usize, down: bool) -> bool {
        let cell = a.min(b);
        let (bits, step) = if down {
            (
                &self.along,
                cell % self.width * (self.height - 1) + cell / self.width,
            )
        } else {
            (
                &self.across,
                cell / self.width * (self.width - 1) + cell % self.width,
            )
        };
        bits[step / 64] >> (step % 64) & 1 == 1
    }
}

impl OrthogonalRouter {
    pub fn new(obstacles: &[Rect]) -> Self {
        let mut xs: Vec<_> = obstacles
            .iter()
            .flat_map(|r| [r.left(), r.right()])
            .collect();
        let mut ys: Vec<_> = obstacles
            .iter()
            .flat_map(|r| [r.top(), r.bottom()])
            .collect();
        xs.sort_by(f32::total_cmp);
        ys.sort_by(f32::total_cmp);
        xs.dedup();
        ys.dedup();
        let rectangles: Vec<_> = obstacles.iter().map(|r| r.shrink(0.1)).collect();
        Self {
            xs,
            ys,
            obstacles: layout::RectIndex::new(rectangles.iter().copied()),
            rectangles,
            #[cfg(test)]
            visited_states: std::cell::Cell::new(0),
            #[cfg(test)]
            reverse_states: std::cell::Cell::new(0),
        }
    }

    fn small_disconnected_component(
        &self,
        first: usize,
        last: usize,
        width: usize,
        height: usize,
        point: &impl Fn(usize) -> Pos2,
    ) -> bool {
        use std::collections::HashSet;
        // This work limit bounds an optional proof, never the route search.
        // Exhausting a small destination component proves disconnection; a
        // larger component simply falls through to the original exact A*.
        const LIMIT: usize = 64;
        let mut seen = HashSet::from([last]);
        let mut pending = vec![last];
        while let Some(current) = pending.pop() {
            for next in grid_neighbors(current, width, height).into_iter().flatten() {
                if seen.contains(&next)
                    || self
                        .obstacles
                        .intersects(Rect::from_two_pos(point(current), point(next)))
                {
                    continue;
                }
                seen.insert(next);
                if next == first || seen.len() >= LIMIT {
                    #[cfg(test)]
                    self.reverse_states.set(seen.len());
                    return false;
                }
                pending.push(next);
            }
        }
        #[cfg(test)]
        self.reverse_states.set(seen.len());
        true
    }

    /// A* visits the same coordinate grid and keeps the previous tie-breaks,
    /// but stores only visited cells instead of allocating |X|×|Y| per cable,
    /// unless the grid is small. Unreachable routes can still visit the full
    /// Cartesian grid; this is an exact search, with no budget cutoff that
    /// would silently miss a path.
    pub fn route(&self, start: Pos2, end: Pos2) -> Option<Vec<Pos2>> {
        let xs = Coordinates::new(&self.xs, start.x, end.x);
        let ys = Coordinates::new(&self.ys, start.y, end.y);
        self.route_with(start, end, xs.len() * ys.len() <= DENSE_CELLS)
    }

    /// Both ways of keeping the search's state find the same route through
    /// the same cells: `dense` only trades memory for time.
    fn route_with(&self, start: Pos2, end: Pos2, dense: bool) -> Option<Vec<Pos2>> {
        profiling::scope!("layout.orthogonal_route");
        #[cfg(test)]
        {
            self.visited_states.set(0);
            self.reverse_states.set(0);
        }
        // Every incident segment contains its endpoint. A blocked endpoint
        // therefore proves failure without exploring the free exterior.
        // Preserve the zero-length route behavior even inside an obstacle.
        if start != end
            && [start, end]
                .into_iter()
                .any(|point| self.obstacles.intersects(Rect::from_min_max(point, point)))
        {
            return None;
        }
        let xs = Coordinates::new(&self.xs, start.x, end.x);
        let ys = Coordinates::new(&self.ys, start.y, end.y);
        let (width, height) = (xs.len(), ys.len());
        let ends = [start, end].map(|p| ys.index(p.y) * width + xs.index(p.x));
        if dense {
            let (xs, ys) = (xs.values(), ys.values());
            let steps = Steps::new(&self.rectangles, &xs, &ys);
            self.search(
                [start, end],
                ends,
                [width, height],
                (&|column: usize| xs[column], &|row: usize| ys[row]),
                DenseReached::new(width * height),
                |from, to, down| steps.blocked(from, to, down),
            )
        } else {
            let point = |i: usize| pos2(xs.value(i % width), ys.value(i / width));
            self.search(
                [start, end],
                ends,
                [width, height],
                (&|column: usize| xs.value(column), &|row: usize| {
                    ys.value(row)
                }),
                std::collections::HashMap::new(),
                |from, to, _| {
                    self.obstacles
                        .intersects(Rect::from_two_pos(point(from), point(to)))
                },
            )
        }
    }

    /// `x` and `y` give the coordinate of each column and row of the grid.
    fn search(
        &self,
        [start, end]: [Pos2; 2],
        [first, last]: [usize; 2],
        [width, height]: [usize; 2],
        (x, y): (&impl Fn(usize) -> f32, &impl Fn(usize) -> f32),
        mut visited: impl Reached,
        blocked: impl Fn(usize, usize, bool) -> bool,
    ) -> Option<Vec<Pos2>> {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let point = |i: usize| pos2(x(i % width), y(i / width));
        visited.set(first, 0.0, usize::MAX);
        let mut reachability_checked = false;
        let distance = |a: Pos2, b: Pos2| (a.x - b.x).abs() + (a.y - b.y).abs();
        // All priorities are nonnegative finite floats: their bit order matches
        // numeric order, so the heap needs no external ordered-float dependency.
        let mut queue = BinaryHeap::from([Reverse((distance(point(first), end).to_bits(), first))]);
        while let Some(Reverse((priority, current))) = queue.pop() {
            let current_cost = visited.get(current).unwrap().0;
            let (column, row) = (current % width, current / width);
            let here = pos2(x(column), y(row));
            if priority != (current_cost + distance(here, end)).to_bits() {
                continue;
            }
            if current == last {
                let mut path = vec![end];
                let mut cursor = last;
                while cursor != first {
                    cursor = visited.get(cursor).unwrap().1;
                    path.push(point(cursor));
                }
                path.reverse();
                let mut simplified: Vec<Pos2> = Vec::new();
                for p in path {
                    if simplified.len() >= 2 {
                        let a = simplified[simplified.len() - 2];
                        let b = simplified[simplified.len() - 1];
                        if (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y) {
                            simplified.pop();
                        }
                    }
                    simplified.push(p);
                }
                #[cfg(test)]
                self.visited_states.set(visited.len());
                return Some(simplified);
            }
            if !reachability_checked && visited.len() > 128 {
                reachability_checked = true;
                let segment_clear = |a, b| !self.obstacles.intersects(Rect::from_two_pos(a, b));
                let simple_route = [pos2(start.x, end.y), pos2(end.x, start.y)]
                    .into_iter()
                    .any(|bend| segment_clear(start, bend) && segment_clear(bend, end));
                if !simple_route
                    && self.small_disconnected_component(first, last, width, height, &point)
                {
                    #[cfg(test)]
                    self.visited_states.set(visited.len());
                    return None;
                }
            }
            // Left, right, up, down: the order of `grid_neighbors`. Each
            // neighbor shares a coordinate with this cell.
            let neighbors = [
                (column > 0).then(|| (current - 1, pos2(x(column - 1), here.y))),
                (column + 1 < width).then(|| (current + 1, pos2(x(column + 1), here.y))),
                (row > 0).then(|| (current - width, pos2(here.x, y(row - 1)))),
                (row + 1 < height).then(|| (current + width, pos2(here.x, y(row + 1)))),
            ];
            for (side, neighbor) in neighbors.into_iter().enumerate() {
                let Some((next, there)) = neighbor else {
                    continue;
                };
                if blocked(current, next, side >= 2) {
                    continue;
                }
                let cost = current_cost + distance(there, here);
                if visited
                    .get(next)
                    .is_none_or(|(previous, _)| cost < previous)
                {
                    visited.set(next, cost, current);
                    queue.push(Reverse(((cost + distance(there, end)).to_bits(), next)));
                }
            }
        }
        #[cfg(test)]
        self.visited_states.set(visited.len());
        None
    }
}

fn grid_neighbors(current: usize, width: usize, height: usize) -> [Option<usize>; 4] {
    let x = current % width;
    let y = current / width;
    [
        (x > 0).then(|| current - 1),
        (x + 1 < width).then_some(current + 1),
        (y > 0).then(|| current - width),
        (y + 1 < height).then_some(current + width),
    ]
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn nearest_bus_channels_preserve_distance_order_and_duplicates() {
        let rights = [-24.0, -12.0, 0.0, 12.0, 40.0];
        let lefts = [-40.0, -12.0, 0.0, 12.0, 24.0];
        for gutter in [0.0, 3.0, 12.0] {
            for start in [-100.0, -12.0, 0.0, 0.5, 12.0, 100.0] {
                let mut expected: Vec<f32> = rights
                    .iter()
                    .map(|x| x + gutter)
                    .chain(lefts.iter().map(|x| x - gutter))
                    .collect();
                expected.sort_by(|a, b| {
                    (*a - start)
                        .abs()
                        .total_cmp(&(*b - start).abs())
                        .then(a.total_cmp(b))
                });
                expected.dedup();
                assert_eq!(
                    nearest_channels(&rights, &lefts, gutter, start).collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }

    #[test]
    fn sparse_routes_match_exhaustive_grid_paths() {
        let mut state = 41u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as u32
        };
        for case in 0..80 {
            let obstacles: Vec<_> = (0..case % 12)
                .map(|_| {
                    let x = (next() % 100) as f32 - 50.0;
                    let y = (next() % 100) as f32 - 50.0;
                    Rect::from_min_size(
                        pos2(x, y),
                        vec2((next() % 20 + 1) as f32, (next() % 20 + 1) as f32),
                    )
                })
                .collect();
            let start = pos2((next() % 100) as f32 - 50.0, (next() % 100) as f32 - 50.0);
            let end = pos2((next() % 100) as f32 - 50.0, (next() % 100) as f32 - 50.0);
            let router = OrthogonalRouter::new(&obstacles);
            let expected = exhaustive_route(start, end, &obstacles);
            assert_eq!(router.route(start, end), expected, "case {case}");
            // Flat arrays and visited-only state search the same cells.
            for dense in [true, false] {
                assert_eq!(
                    router.route_with(start, end, dense),
                    expected,
                    "case {case}"
                );
                let visited = router.visited_states.get();
                assert_eq!(router.route_with(start, end, !dense), expected);
                assert_eq!(router.visited_states.get(), visited, "case {case}");
            }
        }
    }

    #[test]
    fn marked_steps_match_obstacle_tests_on_shared_edges_and_corners() {
        let mut state = 7u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as u32
        };
        for case in 0..200 {
            // Small coordinates make shared edges, touching corners and
            // obstacles barely wider than their margin common. An obstacle
            // narrower than its margin never arises: cards are far wider.
            let obstacles: Vec<_> = (0..case % 9)
                .map(|_| {
                    let x = (next() % 12) as f32 / 4.0;
                    let y = (next() % 12) as f32 / 4.0;
                    Rect::from_min_size(
                        pos2(x, y),
                        vec2((next() % 8 + 2) as f32 / 8.0, (next() % 8 + 2) as f32 / 8.0),
                    )
                })
                .collect();
            let router = OrthogonalRouter::new(&obstacles);
            let start = pos2((next() % 16) as f32 / 4.0, (next() % 16) as f32 / 4.0);
            let end = pos2((next() % 16) as f32 / 4.0, (next() % 16) as f32 / 4.0);
            let xs = Coordinates::new(&router.xs, start.x, end.x).values();
            let ys = Coordinates::new(&router.ys, start.y, end.y).values();
            assert!(xs.is_sorted() && ys.is_sorted());
            let (width, height) = (xs.len(), ys.len());
            let steps = Steps::new(&router.rectangles, &xs, &ys);
            let point = |i: usize| pos2(xs[i % width], ys[i / width]);
            for cell in 0..width * height {
                for (side, other) in grid_neighbors(cell, width, height).into_iter().enumerate() {
                    let Some(other) = other else {
                        continue;
                    };
                    assert_eq!(
                        steps.blocked(cell, other, side >= 2),
                        router
                            .obstacles
                            .intersects(Rect::from_two_pos(point(cell), point(other))),
                        "case {case}: {:?} to {:?}",
                        point(cell),
                        point(other)
                    );
                }
            }
            assert_eq!(
                router.route_with(start, end, true),
                router.route_with(start, end, false),
                "case {case}"
            );
        }
    }

    #[test]
    fn enclosed_destination_proves_disconnection_in_a_small_reverse_component() {
        // Four joined walls enclose the destination. Independent obstacle x/y
        // coordinates outside the enclosure previously forced an unsuccessful
        // search over the growing exterior grid. The reverse component is tiny.
        for count in [6, 12, 24] {
            let mut obstacles = vec![
                Rect::from_min_max(pos2(-3.0, -3.0), pos2(3.0, -1.0)),
                Rect::from_min_max(pos2(-3.0, 1.0), pos2(3.0, 3.0)),
                Rect::from_min_max(pos2(-3.0, -3.0), pos2(-1.0, 3.0)),
                Rect::from_min_max(pos2(1.0, -3.0), pos2(3.0, 3.0)),
            ];
            obstacles.extend((0..count).map(|i| {
                let coordinate = 10.0 + i as f32 * 5.0;
                Rect::from_min_size(pos2(coordinate, coordinate), vec2(1.0, 1.0))
            }));
            let router = OrthogonalRouter::new(&obstacles);
            let start = pos2(5.0, 5.0);
            let end = Pos2::ZERO;
            assert_eq!(
                router.route(start, end),
                exhaustive_route(start, end, &obstacles)
            );
            assert!(router.route(start, end).is_none());
            assert!(router.visited_states.get() <= 132);
            assert!(router.reverse_states.get() <= 16);
        }
    }
    #[test]
    fn blocked_endpoints_are_rejected_without_changing_zero_length_routes() {
        let obstacles = [Rect::from_min_max(pos2(-2.0, -2.0), pos2(2.0, 2.0))];
        let router = OrthogonalRouter::new(&obstacles);
        for (start, end) in [(Pos2::ZERO, pos2(5.0, 5.0)), (pos2(5.0, 5.0), Pos2::ZERO)] {
            assert_eq!(
                router.route(start, end),
                exhaustive_route(start, end, &obstacles)
            );
            assert_eq!(router.visited_states.get(), 0);
        }
        assert_eq!(router.route(Pos2::ZERO, Pos2::ZERO), Some(vec![Pos2::ZERO]));
    }

    #[test]
    fn bounded_reverse_proof_preserves_successful_detour_paths() {
        let mut checked_large_component = false;
        for count in [8, 16, 24] {
            let obstacles: Vec<_> = (0..count)
                .map(|i| {
                    let x = 10.0 + i as f32 * 10.0;
                    let y = if i % 2 == 0 { -20.0 } else { -5.0 };
                    Rect::from_min_size(pos2(x, y), vec2(2.0, 25.0))
                })
                .collect();
            let start = Pos2::ZERO;
            let end = pos2(20.0 + count as f32 * 10.0, 0.0);
            let router = OrthogonalRouter::new(&obstacles);
            let path = router.route(start, end);
            assert!(path.is_some());
            assert_eq!(path, exhaustive_route(start, end, &obstacles));
            checked_large_component |= router.reverse_states.get() == 64;
        }
        assert!(
            checked_large_component,
            "exercise the proof limit and full-search fallback"
        );
    }

    fn exhaustive_route(start: Pos2, end: Pos2, obstacles: &[Rect]) -> Option<Vec<Pos2>> {
        profiling::scope!("layout.orthogonal_route");
        use std::{cmp::Reverse, collections::BinaryHeap};
        let mut xs = vec![start.x, end.x];
        let mut ys = vec![start.y, end.y];
        for r in obstacles {
            xs.extend([r.left(), r.right()]);
            ys.extend([r.top(), r.bottom()]);
        }
        xs.sort_by(f32::total_cmp);
        ys.sort_by(f32::total_cmp);
        xs.dedup();
        ys.dedup();
        let width = xs.len();
        let point = |i: usize| pos2(xs[i % width], ys[i / width]);
        let index = |p: Pos2| {
            ys.binary_search_by(|v| v.total_cmp(&p.y)).unwrap() * width
                + xs.binary_search_by(|v| v.total_cmp(&p.x)).unwrap()
        };
        let first = index(start);
        let last = index(end);
        let mut costs = vec![f32::INFINITY; width * ys.len()];
        let mut previous = vec![usize::MAX; costs.len()];
        let distance = |a: Pos2, b: Pos2| (a.x - b.x).abs() + (a.y - b.y).abs();
        let heuristic = |i| distance(point(i), end);
        costs[first] = 0.0;
        // All priorities are nonnegative finite floats: their bit order matches
        // numeric order, so the heap needs no external ordered-float dependency.
        let mut queue = BinaryHeap::from([Reverse((heuristic(first).to_bits(), first))]);
        while let Some(Reverse((priority, current))) = queue.pop() {
            if priority != (costs[current] + heuristic(current)).to_bits() {
                continue;
            }
            if current == last {
                let mut path = vec![end];
                let mut cursor = last;
                while cursor != first {
                    cursor = previous[cursor];
                    path.push(point(cursor));
                }
                path.reverse();
                let mut simplified: Vec<Pos2> = Vec::new();
                for p in path {
                    if simplified.len() >= 2 {
                        let a = simplified[simplified.len() - 2];
                        let b = simplified[simplified.len() - 1];
                        if (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y) {
                            simplified.pop();
                        }
                    }
                    simplified.push(p);
                }
                return Some(simplified);
            }
            let x = current % width;
            let y = current / width;
            for next in [
                (x > 0).then(|| current - 1),
                (x + 1 < width).then_some(current + 1),
                (y > 0).then(|| current - width),
                (y + 1 < ys.len()).then_some(current + width),
            ]
            .into_iter()
            .flatten()
            {
                let segment = Rect::from_two_pos(point(current), point(next));
                if obstacles.iter().any(|r| r.shrink(0.1).intersects(segment)) {
                    continue;
                }
                let cost = costs[current] + distance(point(next), point(current));
                if cost < costs[next] {
                    costs[next] = cost;
                    previous[next] = current;
                    queue.push(Reverse(((cost + heuristic(next)).to_bits(), next)));
                }
            }
        }
        None
    }
}
