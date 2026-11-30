// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::{BTreeMap, CARD_SIZE, COLUMN, Pos2, ROW, Rect, card, pos2};

// Ordered keys make each forbidden center interval exact in f32 space. Merely
// adding half the card height to obstacle bounds can round across a valid row.
fn key(value: f32) -> u32 {
    let bits = value.to_bits();
    if bits & 0x8000_0000 == 0 {
        bits ^ 0x8000_0000
    } else {
        !bits
    }
}

fn value(key: u32) -> f32 {
    f32::from_bits(if key & 0x8000_0000 == 0 {
        !key
    } else {
        key ^ 0x8000_0000
    })
}

const FIRST_FINITE: u32 = 0x0080_0000;
const AFTER_FINITE: u32 = 0xff80_0000;

fn first_center(mut test: impl FnMut(f32) -> bool) -> u32 {
    let (mut first, mut end) = (FIRST_FINITE, AFTER_FINITE);
    while first < end {
        let middle = first + (end - first) / 2;
        if test(value(middle)) {
            end = middle;
        } else {
            first = middle + 1;
        }
    }
    first
}

fn forbidden_centers(rect: Rect) -> Option<(u32, u32)> {
    let first = first_center(|y| y + CARD_SIZE.y * 0.5 >= rect.top());
    let after = first_center(|y| y - CARD_SIZE.y * 0.5 > rect.bottom());
    (first < after).then(|| (first, after - 1))
}

#[derive(Default)]
struct BlockedCenters(BTreeMap<u32, u32>);

impl BlockedCenters {
    fn insert(&mut self, mut first: u32, mut end: u32) {
        if let Some((&previous, &previous_end)) = self.0.range(..=first).next_back()
            && previous_end.saturating_add(1) >= first
        {
            first = previous;
            end = end.max(previous_end);
            self.0.remove(&previous);
        }
        while let Some((&next, &next_end)) = self.0.range(first..).next() {
            if next > end.saturating_add(1) {
                break;
            }
            end = end.max(next_end);
            self.0.remove(&next);
        }
        self.0.insert(first, end);
    }

    fn containing_end(&self, center: f32) -> Option<u32> {
        let center = key(center);
        self.0
            .range(..=center)
            .next_back()
            .and_then(|(_, &end)| (end >= center).then_some(end))
    }
}

/// Incremental occupied intervals for each placement column. Dense stacks merge
/// into one interval, so placing another disconnected resource does not revisit
/// every previous row. Each rectangle touches only the columns it overlaps.
pub(super) struct Vacancies {
    rectangles: Vec<Rect>,
    xs: Vec<f32>,
    blocked: Vec<BlockedCenters>,
    #[cfg(test)]
    queries: usize,
}

impl Vacancies {
    pub(super) fn new(positions: &BTreeMap<String, Pos2>, reserved: &[Rect]) -> Self {
        Self {
            rectangles: positions
                .values()
                .map(|&p| card(p).expand(24.0))
                .chain(reserved.iter().map(|r| r.expand(12.0)))
                .collect(),
            xs: Vec::new(),
            blocked: Vec::new(),
            #[cfg(test)]
            queries: 0,
        }
    }

    fn block(&mut self, rect: Rect) {
        let Some((first_y, last_y)) = forbidden_centers(rect) else {
            return;
        };
        let first = self
            .xs
            .partition_point(|&x| card(pos2(x, 0.0)).right() < rect.left());
        let end = self
            .xs
            .partition_point(|&x| card(pos2(x, 0.0)).left() <= rect.right());
        for column in &mut self.blocked[first..end] {
            column.insert(first_y, last_y);
        }
    }

    fn prepare(&mut self, columns: usize) {
        if self.xs.len() == columns {
            return;
        }
        self.xs = (0..columns).map(|column| column as f32 * COLUMN).collect();
        self.blocked = (0..columns).map(|_| BlockedCenters::default()).collect();
        for i in 0..self.rectangles.len() {
            self.block(self.rectangles[i]);
        }
    }

    fn free_row(&mut self, column: usize, preferred: f32, last: usize) -> Option<f32> {
        let y = |row: usize| preferred + row as f32 * ROW;
        let mut row = 0;
        while row <= last {
            #[cfg(test)]
            {
                self.queries += 1;
            }
            let center = y(row);
            let Some(end) = self.blocked[column].containing_end(center) else {
                return Some(center);
            };
            // Find the first candidate outside the whole merged interval. Test
            // the original f32 row expression rather than dividing distances.
            let (mut first, mut after) = (row + 1, last + 1);
            while first < after {
                let middle = first + (after - first) / 2;
                if key(y(middle)) <= end {
                    first = middle + 1;
                } else {
                    after = middle;
                }
            }
            row = first;
        }
        None
    }

    pub(super) fn place(
        &mut self,
        positions: &mut BTreeMap<String, Pos2>,
        id: &str,
        preferred: Pos2,
        columns: usize,
    ) {
        profiling::scope!("layout.place_near");
        self.prepare(columns);
        let score = |p: Pos2| (p.x - preferred.x).abs() + (p.y - preferred.y) * 2.0;
        let compare = |a: Pos2, b: Pos2| {
            score(a)
                .total_cmp(&score(b))
                .then(a.y.total_cmp(&b.y))
                .then(a.x.total_cmp(&b.x))
        };
        let mut columns: Vec<_> = (0..columns).collect();
        columns.sort_by(|&a, &b| {
            (self.xs[a] - preferred.x)
                .abs()
                .total_cmp(&(self.xs[b] - preferred.x).abs())
                .then(self.xs[a].total_cmp(&self.xs[b]))
        });
        let mut best = None;
        for column in columns {
            let x = self.xs[column];
            if best.is_some_and(|best| score(pos2(x, preferred.y)) > score(best)) {
                break;
            }
            if let Some(y) = self.free_row(column, preferred.y, positions.len() * 2 + 1) {
                let candidate = pos2(x, y);
                if best.is_none_or(|best| compare(candidate, best).is_lt()) {
                    best = Some(candidate);
                }
            }
        }
        let position = best.unwrap();
        positions.insert(id.to_owned(), position);
        let rect = card(position).expand(24.0);
        self.rectangles.push(rect);
        self.block(rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_placement_preserves_reserved_fractional_and_extreme_rows() {
        for origin in [-16_777_200.0, -2_975_970.0, -128.375, 0.375, 16_777_200.0] {
            let mut positions: BTreeMap<_, _> = (0..8)
                .map(|i| {
                    (
                        format!("seed-{i}"),
                        pos2(0.0, origin - (i + 1) as f32 * ROW),
                    )
                })
                .collect();
            let reserved = [
                // Its expanded top touches the candidate card's bottom exactly.
                Rect::from_min_max(pos2(-80.0, origin + 54.0), pos2(80.0, origin + 140.0)),
                Rect::from_min_max(
                    pos2(COLUMN - 130.0, origin + ROW * 3.0),
                    pos2(COLUMN * 3.0 + 130.0, origin + ROW * 5.0),
                ),
            ];
            let mut vacancies = Vacancies::new(&positions, &reserved);
            for step in 0..32 {
                // Rebuilding the column index must retain every previous obstacle.
                let columns = [1, 3, 2, 6][step / 4 % 4];
                let preferred = pos2(
                    [0.0, COLUMN * 0.5, COLUMN * 1.5, -0.375][step % 4],
                    origin + [0.0, 0.375, ROW * 0.5, -ROW][step % 4],
                );
                let score = |p: Pos2| (p.x - preferred.x).abs() + (p.y - preferred.y) * 2.0;
                let expected = (0..=positions.len() * 2 + 1)
                    .flat_map(|row| {
                        (0..columns).map(move |column| {
                            pos2(column as f32 * COLUMN, preferred.y + row as f32 * ROW)
                        })
                    })
                    .filter(|&p| {
                        positions
                            .values()
                            .all(|&q| !card(q).expand(24.0).intersects(card(p)))
                            && reserved.iter().all(|r| !r.expand(12.0).intersects(card(p)))
                    })
                    .min_by(|a, b| {
                        score(*a)
                            .total_cmp(&score(*b))
                            .then(a.y.total_cmp(&b.y))
                            .then(a.x.total_cmp(&b.x))
                    })
                    .unwrap();
                let id = format!("new-{step}");
                vacancies.place(&mut positions, &id, preferred, columns);
                assert_eq!(positions[&id], expected, "origin={origin}, step={step}");
            }
        }
    }

    #[test]
    fn disconnected_network_stacks_skip_merged_occupied_rows() {
        for count in [301, 1051, 2101] {
            let mut positions = BTreeMap::new();
            let mut vacancies = Vacancies::new(&positions, &[]);
            for i in 0..count {
                vacancies.place(&mut positions, &i.to_string(), Pos2::ZERO, 1);
                assert_eq!(positions[&i.to_string()], pos2(0.0, i as f32 * ROW));
            }
            assert!(
                vacancies.queries <= count * 2,
                "{count} resources: {} candidate queries",
                vacancies.queries
            );
        }
    }

    #[test]
    fn forbidden_float_intervals_match_original_rectangle_predicates() {
        for center in [
            -16_777_200.0,
            -2_975_970.0,
            -128.375,
            -0.0,
            0.0,
            0.375,
            128.5,
            1_396_467.0 + 0.75,
            16_777_200.0,
        ] {
            for margin in [0.0, 12.0, 24.0] {
                let rect = card(pos2(0.0, center)).expand(margin);
                let (first, last) = forbidden_centers(rect).unwrap();
                for candidate in [
                    first - 1,
                    first,
                    first + 1,
                    last - 1,
                    last,
                    last + 1,
                    key(center),
                ] {
                    let y = value(candidate);
                    assert_eq!(
                        (first..=last).contains(&candidate),
                        rect.intersects(card(pos2(0.0, y))),
                        "center={center}, margin={margin}, y={y}"
                    );
                }
            }
        }
    }
}
