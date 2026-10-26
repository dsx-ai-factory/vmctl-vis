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
        scene
            .cards
            .retain(|id, _| !is_network(t.node(id).unwrap().kind));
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
        scene.route_local_nics(t);
        scene.route_bus_nics(t);
        scene.route_devices(t);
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
        let mut occupied: Vec<_> = self
            .cards
            .values()
            .copied()
            .chain(self.groups.iter().map(|g| g.bounds))
            .collect();
        let center_x = occupied
            .iter()
            .copied()
            .fold(Rect::NOTHING, Rect::union)
            .center()
            .x;
        for (owner, networks) in local {
            let vm = self.cards[&owner];
            let anchor = self
                .groups
                .iter()
                .find(|g| g.members.contains(&owner))
                .map_or(vm, |g| g.bounds);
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
                while occupied.iter().any(|r| r.expand(24.0).intersects(block)) {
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
            occupied.push(block);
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
            ports.entry(&edge.from).or_default().push(&edge.id);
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
        let mut columns = BTreeMap::<u32, BTreeMap<&str, (usize, usize)>>::new();
        for edge in &cables {
            let (Some(card), Some(bus)) = (self.cards.get(&edge.from), self.bands.get(&edge.to))
            else {
                continue;
            };
            let (slot, port_count) = ports[edge.id.as_str()];
            let spacing = 14.0_f32.min((card.width() - 32.0) / port_count as f32);
            let start = pos2(
                card.center().x + (slot as f32 - (port_count - 1) as f32 / 2.0) * spacing,
                card.bottom(),
            );
            // Give every cable in a column a separate gutter track, including
            // repeated NICs and machines stacked above one another.
            let column = columns.entry(card.center().x.to_bits()).or_insert_with(|| {
                let column: Vec<_> = cables
                    .iter()
                    .filter(|e| {
                        self.cards
                            .get(&e.from)
                            .is_some_and(|r| (r.center().x - card.center().x).abs() < 1.0)
                    })
                    .collect();
                let count = column.len();
                column
                    .into_iter()
                    .enumerate()
                    .map(|(index, edge)| (edge.id.as_str(), (index, count)))
                    .collect()
            });
            let (lane_index, lane_count) = column[edge.id.as_str()];
            let lane = (lane_index + 1) as f32 / (lane_count + 1) as f32;
            let gutter = 10.0 + lane * 28.0;
            let y = start.y + 10.0 + (1.0 - (slot + 1) as f32 / (port_count + 1) as f32) * 16.0;
            let clear = |a: Pos2, b: Pos2| {
                let segment = Rect::from_two_pos(a, b).expand(1.0);
                self.cards
                    .iter()
                    .all(|(id, r)| id == &edge.from || !r.intersects(segment))
            };
            let end_y = bus.center().y;
            let x = if clear(start, pos2(start.x, end_y)) {
                start.x
            } else {
                // Off-grid upstream cards or manual drags may block the usual
                // gutter. Search alternatives only when the direct route is blocked.
                let mut channels = vec![card.right() + gutter];
                channels.extend(
                    self.cards
                        .values()
                        .flat_map(|r| [r.right() + gutter, r.left() - gutter]),
                );
                channels.sort_by(|a, b| {
                    (a - start.x)
                        .abs()
                        .total_cmp(&(b - start.x).abs())
                        .then(a.total_cmp(b))
                });
                channels.dedup();
                channels
                    .into_iter()
                    .find(|x| {
                        *x > bus.left() + HEADER_WIDTH + 12.0
                            && *x < bus.right() - 14.0
                            && clear(start, pos2(start.x, y))
                            && clear(pos2(start.x, y), pos2(*x, y))
                            && clear(pos2(*x, y), pos2(*x, end_y))
                    })
                    .unwrap_or(card.right() + gutter)
            };
            self.nic_paths.insert(
                edge.id.clone(),
                vec![start, pos2(start.x, y), pos2(x, y), pos2(x, end_y)],
            );
        }
    }

    fn route_local_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_local_nics");
        let obstacles: Vec<_> = self.cards.values().map(|r| r.expand(6.0)).collect();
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
        let right = |e: &Edge| self.cards[&e.to].center().x > self.cards[&e.from].center().x;
        for edge in &edges {
            let vm = self.cards[&edge.from];
            let network = self.cards[&edge.to];
            let side = right(edge);
            let peers: Vec<_> = edges
                .iter()
                .filter(|e| e.from == edge.from && right(e) == side)
                .collect();
            let slot = peers.iter().position(|e| e.id == edge.id).unwrap();
            let spacing = 8.0_f32.min((vm.height() - 24.0) / peers.len() as f32);
            let attachments: Vec<_> = edges.iter().filter(|e| e.to == edge.to).collect();
            let attachment = attachments.iter().position(|e| e.id == edge.id).unwrap();
            let end_spacing = 8.0_f32.min((network.height() - 24.0) / attachments.len() as f32);
            let start = pos2(
                if side { vm.right() } else { vm.left() },
                vm.center().y + (slot as f32 - (peers.len() - 1) as f32 / 2.0) * spacing,
            );
            let end = pos2(
                if side {
                    network.left()
                } else {
                    network.right()
                },
                network.center().y
                    + (attachment as f32 - (attachments.len() - 1) as f32 / 2.0) * end_spacing,
            );
            let direction = if side { 1.0 } else { -1.0 };
            let start_stub = start
                + vec2(
                    direction * (10.0 + (slot + 1) as f32 / (peers.len() + 1) as f32 * 18.0),
                    0.0,
                );
            let end_stub = end - vec2(direction * 10.0, 0.0);
            let mut path = vec![start, start_stub, pos2(start_stub.x, end.y), end];
            let blocked = path.windows(2).any(|pair| {
                self.cards.iter().any(|(id, r)| {
                    id != &edge.from
                        && id != &edge.to
                        && r.expand(2.0)
                            .intersects(Rect::from_two_pos(pair[0], pair[1]))
                })
            });
            if blocked && let Some(route) = orthogonal_route(start_stub, end_stub, &obstacles) {
                path = std::iter::once(start)
                    .chain(route)
                    .chain(std::iter::once(end))
                    .collect();
            }
            self.nic_paths.insert(edge.id.clone(), path);
        }
    }
}

/// Route around an occupied grid only when the normal cable fan is blocked.
/// Coordinates come from obstacle boundaries, keeping the search independent
/// of pixel resolution, zoom, and the distance between resources.
pub(super) fn orthogonal_route(start: Pos2, end: Pos2, obstacles: &[Rect]) -> Option<Vec<Pos2>> {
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
