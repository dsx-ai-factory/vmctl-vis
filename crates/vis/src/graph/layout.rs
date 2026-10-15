use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::{BTreeMap, BTreeSet};
use vmctl_viz_core::{EdgeKind, Node, NodeKind, Topology};

pub(super) const CARD_SIZE: Vec2 = vec2(210.0, 104.0);
pub(super) const COLUMN: f32 = 290.0;
pub(super) const HEADER_WIDTH: f32 = 250.0;
pub(super) const BAND_HEIGHT: f32 = 64.0;
const ROW: f32 = 170.0;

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

// A deterministic nearest-neighbour ordering puts machines with shared networks
// beside one another. NIC multiplicity must not influence membership similarity.
fn machine_order(t: &Topology) -> Vec<&Node> {
    let networks: BTreeMap<_, BTreeSet<_>> = t
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine)
        .map(|n| {
            (
                n.id.as_str(),
                t.edges
                    .iter()
                    .filter(|e| e.kind == EdgeKind::Nic && e.from == n.id)
                    .map(|e| e.to.as_str())
                    .collect(),
            )
        })
        .collect();
    let mut remaining: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine)
        .collect();
    remaining.sort_by(|a, b| {
        networks[b.id.as_str()]
            .len()
            .cmp(&networks[a.id.as_str()].len())
            .then(a.id.cmp(&b.id))
    });
    let mut ordered: Vec<&Node> = Vec::new();
    while !remaining.is_empty() {
        if let Some(last) = ordered.last() {
            let previous = &networks[last.id.as_str()];
            let similarity = |n: &Node| {
                let next = &networks[n.id.as_str()];
                previous.intersection(next).count() as f32
                    / previous.union(next).count().max(1) as f32
            };
            remaining.sort_by(|a, b| {
                similarity(b)
                    .total_cmp(&similarity(a))
                    .then(
                        networks[b.id.as_str()]
                            .len()
                            .cmp(&networks[a.id.as_str()].len()),
                    )
                    .then(a.id.cmp(&b.id))
            });
        }
        ordered.push(remaining.remove(0));
    }
    ordered
}

pub(super) fn sync_overview(t: &Topology, positions: &mut BTreeMap<String, Pos2>) {
    profiling::scope!("layout.sync_overview");
    positions.retain(|id, _| t.node(id).is_some());
    // Camera changes do not need the placement heuristics. Existing positions
    // are intentionally preserved even when attachments are edited.
    if positions.len() == t.nodes.len() {
        return;
    }
    let machines = machine_order(t);
    let columns = (machines.len() as f32).sqrt().ceil().clamp(1.0, 4.0) as usize;
    for (i, n) in machines.iter().enumerate() {
        if !positions.contains_key(&n.id) {
            let mut p = pos2((i % columns) as f32 * COLUMN, (i / columns) as f32 * ROW);
            // Edits preserve the current drawing. If a new row would land on an
            // existing bus, put the new machine in a free column at the top.
            if positions.iter().any(|(id, q)| {
                is_network(t.node(id).unwrap().kind) && card(p).bottom() + 24.0 >= q.y
            }) {
                p.y = 0.0;
            }
            while positions.iter().any(|(id, q)| {
                !is_network(t.node(id).unwrap().kind) && card(*q).expand(24.0).intersects(card(p))
            }) {
                p.x += COLUMN;
            }
            positions.insert(n.id.clone(), p);
        }
    }
    // Supporting resources follow their connected machines. Empty columns and
    // extra rows handle resources shared by several machines without duplicates.
    let mut resources: Vec<_> = t
        .nodes
        .iter()
        .filter(|n| n.kind != NodeKind::Machine && !is_network(n.kind))
        .collect();
    resources.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.id.cmp(&b.id)));
    let resources_top = machines
        .iter()
        .filter_map(|n| positions.get(&n.id))
        .map(|p| p.y)
        .fold(0.0, f32::max)
        + ROW;
    for n in resources {
        if positions.contains_key(&n.id) {
            continue;
        }
        let neighbors: Vec<_> = t
            .edges
            .iter()
            .filter_map(|e| {
                let id = if e.from == n.id {
                    &e.to
                } else if e.to == n.id {
                    &e.from
                } else {
                    return None;
                };
                t.node(id)
                    .filter(|node| node.kind == NodeKind::Machine)
                    .and_then(|_| positions.get(id))
                    .copied()
            })
            .collect();
        let x = if neighbors.is_empty() {
            0.0
        } else {
            neighbors.iter().map(|p| p.x).sum::<f32>() / neighbors.len() as f32
        };
        let mut p = pos2((x / COLUMN).round() * COLUMN, resources_top);
        let has_bands = positions
            .keys()
            .any(|id| is_network(t.node(id).unwrap().kind));
        if positions
            .iter()
            .any(|(id, q)| is_network(t.node(id).unwrap().kind) && card(p).bottom() + 24.0 >= q.y)
        {
            p.y = resources_top - ROW;
        }
        while positions.iter().any(|(id, q)| {
            !is_network(t.node(id).unwrap().kind) && card(*q).expand(24.0).intersects(card(p))
        }) {
            p.x += COLUMN;
            if !has_bands && p.x > (columns - 1) as f32 * COLUMN {
                p.x = 0.0;
                p.y += ROW;
            }
        }
        positions.insert(n.id.clone(), p);
    }
    let bottom = positions
        .iter()
        .filter(|(id, _)| !is_network(t.node(id).unwrap().kind))
        .map(|(_, p)| p.y + CARD_SIZE.y / 2.0)
        .fold(52.0, f32::max);
    let mut networks: Vec<_> = t.nodes.iter().filter(|n| is_network(n.kind)).collect();
    // Broad shared segments first, then local links; ties follow member position.
    let rank = |n: &Node| {
        let members = members(t, &n.id);
        let x = members
            .iter()
            .filter_map(|id| positions.get(*id))
            .map(|p| p.x)
            .sum::<f32>()
            / members.len().max(1) as f32;
        (members.len(), x)
    };
    networks.sort_by(|a, b| {
        let ra = rank(a);
        let rb = rank(b);
        rb.0.cmp(&ra.0)
            .then(ra.1.total_cmp(&rb.1))
            .then(a.id.cmp(&b.id))
    });
    for (i, n) in networks.iter().enumerate() {
        if positions.contains_key(&n.id) {
            continue;
        }
        // Network positions store their header's top-left corner.
        let mut p = pos2(
            -CARD_SIZE.x / 2.0 - HEADER_WIDTH - 30.0,
            bottom + 100.0 + i as f32 * 80.0,
        );
        while positions
            .iter()
            .any(|(id, q)| is_network(t.node(id).unwrap().kind) && (p.y - q.y).abs() < 78.0)
        {
            p.y += 80.0;
        }
        positions.insert(n.id.clone(), p);
    }
}

pub(super) fn sync_focus(t: &Topology, network: &str, positions: &mut BTreeMap<String, Pos2>) {
    profiling::scope!("layout.sync_focus");
    let members = members(t, network);
    positions.retain(|id, _| members.contains(id.as_str()));
    let machines: Vec<_> = machine_order(t)
        .into_iter()
        .filter(|n| members.contains(n.id.as_str()))
        .collect();
    let mut y = 0.0;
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

pub(super) struct Scene {
    pub cards: BTreeMap<String, Rect>,
    pub bands: BTreeMap<String, Rect>,
    pub ports: Vec<Port>,
    nic_paths: BTreeMap<String, [Pos2; 4]>,
}

impl Scene {
    pub fn overview(t: &Topology, positions: &BTreeMap<String, Pos2>) -> Self {
        profiling::scope!("layout.overview");
        let cards: BTreeMap<_, _> = t
            .nodes
            .iter()
            .filter(|n| !is_network(n.kind))
            .map(|n| (n.id.clone(), card(positions[&n.id])))
            .collect();
        let right = cards
            .values()
            .map(|r| r.right() + 70.0)
            .fold(450.0, f32::max);
        let bands = t
            .nodes
            .iter()
            .filter(|n| is_network(n.kind))
            .map(|n| {
                let p = positions[&n.id];
                (
                    n.id.clone(),
                    Rect::from_min_size(
                        p,
                        vec2((right - p.x).max(HEADER_WIDTH + 220.0), BAND_HEIGHT),
                    ),
                )
            })
            .collect();
        let mut scene = Self {
            cards,
            bands,
            ports: Vec::new(),
            nic_paths: BTreeMap::new(),
        };
        scene.route_nics(t);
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
            ports,
            nic_paths: BTreeMap::new(),
        }
    }

    pub fn bounds(&self) -> Rect {
        self.cards
            .values()
            .chain(self.bands.values())
            .copied()
            .fold(Rect::NOTHING, Rect::union)
    }

    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.cards.get(id).or_else(|| self.bands.get(id)).copied()
    }

    pub fn attachment_path(&self, t: &Topology, edge: &vmctl_viz_core::Edge) -> Option<Vec<Pos2>> {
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
            let y = a.top().min(b.top()) - 16.0 - fraction * 30.0;
            return Some(vec![
                a.center_top(),
                pos2(a.center().x, y),
                pos2(b.center().x, y),
                b.center_top(),
            ]);
        }
        // Stay in the source column's gutter and approach the destination from
        // its row gap, avoiding unrelated cards between the two endpoints.
        let (upper, lower) = if a.center().y < b.center().y {
            (a, b)
        } else {
            (b, a)
        };
        let x = upper.right() + 4.0 + fraction * 6.0;
        let y = lower.top() - 16.0 - fraction * 30.0;
        let mut path = vec![
            upper.right_center(),
            pos2(x, upper.center().y),
            pos2(x, y),
            pos2(lower.center().x, y),
            lower.center_top(),
        ];
        if a.center().y > b.center().y {
            path.reverse();
        }
        Some(path)
    }

    pub fn nic_path(&self, edge: &vmctl_viz_core::Edge) -> Option<[Pos2; 4]> {
        self.nic_paths.get(&edge.id).copied()
    }

    fn route_nics(&mut self, t: &Topology) {
        profiling::scope!("layout.route_nics");
        // Compute a source's column ordering once for all its NICs. Previously
        // the 33-NIC TOR in the DPF example repeated the same sort 33 times.
        for (id, machine) in &self.cards {
            if !t
                .edges
                .iter()
                .any(|e| e.kind == EdgeKind::Nic && e.from == *id)
            {
                continue;
            }
            // Every NIC in a column gets its own track, including NICs belonging to
            // different rows. Sharing a track would falsely imply a connection.
            let mut column_nics: Vec<_> = t
                .edges
                .iter()
                .filter(|e| {
                    e.kind == EdgeKind::Nic
                        && self.bands.contains_key(&e.to)
                        && self
                            .cards
                            .get(&e.from)
                            .is_some_and(|r| (r.center().x - machine.center().x).abs() < 1.0)
                })
                .collect();
            // Follow the destinations' current positions, including dragged bands.
            // Stable sorting keeps parallel NICs in declaration order. Only drawing
            // positions change; the edge identity and NIC slot labels stay intact.
            column_nics.sort_by(|a, b| {
                self.bands[&a.to]
                    .center()
                    .y
                    .total_cmp(&self.bands[&b.to].center().y)
                    .then(a.to.cmp(&b.to))
            });
            let count = column_nics.iter().filter(|e| e.from == *id).count();
            let mut slot = 0;
            for (track, edge) in column_nics.iter().enumerate() {
                if edge.from != *id {
                    continue;
                }
                let network = self.bands[&edge.to];
                let fraction = (slot + 1) as f32 / (count + 1) as f32;
                slot += 1;
                let start = pos2(
                    machine.left() + 20.0 + (machine.width() - 40.0) * fraction,
                    machine.bottom(),
                );
                let gutter = machine.right()
                    + 12.0
                    + (track + 1) as f32 / (column_nics.len() + 1) as f32 * 56.0;
                let x = gutter.clamp(network.left() + HEADER_WIDTH + 16.0, network.right() - 12.0);
                // Rightmost exits turn first, so their vertical stubs stop before the
                // horizontal runs from the left. This nests the fan without crossings.
                let y = start.y + 18.0 + (1.0 - fraction) * 28.0;
                // An initial stub, a turn into the gutter, then a drop to the bus.
                self.nic_paths.insert(
                    edge.id.clone(),
                    [
                        start,
                        pos2(start.x, y),
                        pos2(x, y),
                        pos2(x, network.center().y),
                    ],
                );
            }
        }
    }
}
