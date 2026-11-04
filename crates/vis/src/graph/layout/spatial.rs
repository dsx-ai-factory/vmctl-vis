// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use eframe::egui::Rect;

/// Two interval trees choose the more selective axis before checking rectangles.
/// This handles long clear cable gutters without walking every row of the grid.
pub(crate) struct RectIndex {
    rectangles: Vec<Rect>,
    axes: [Axis; 2],
}

struct Axis {
    order: Vec<usize>,
    starts: Vec<f32>,
    ends: Vec<f32>,
    max_end: Vec<f32>,
    leaf_count: usize,
}

impl Axis {
    fn new(rectangles: &[Rect], axis: usize) -> Self {
        let mut order: Vec<_> = (0..rectangles.len()).collect();
        order.sort_by(|&a, &b| {
            rectangles[a].min[axis]
                .total_cmp(&rectangles[b].min[axis])
                .then(a.cmp(&b))
        });
        let starts = order.iter().map(|&i| rectangles[i].min[axis]).collect();
        let mut ends: Vec<_> = rectangles.iter().map(|r| r.max[axis]).collect();
        ends.sort_by(f32::total_cmp);
        let leaf_count = order.len().max(1).next_power_of_two();
        let mut max_end = vec![f32::NEG_INFINITY; leaf_count * 2];
        for (i, &rect) in order.iter().enumerate() {
            max_end[leaf_count + i] = rectangles[rect].max[axis];
        }
        for i in (1..leaf_count).rev() {
            max_end[i] = max_end[i * 2].max(max_end[i * 2 + 1]);
        }
        Self {
            order,
            starts,
            ends,
            max_end,
            leaf_count,
        }
    }

    fn candidates(&self, low: f32, high: f32) -> (usize, usize) {
        let end = self.starts.partition_point(|&start| start <= high);
        (end, end - self.ends.partition_point(|&end| end < low))
    }

    fn any(
        &self,
        node: usize,
        range: std::ops::Range<usize>,
        end: usize,
        low: f32,
        test: &mut impl FnMut(usize) -> bool,
    ) -> bool {
        if range.start >= end || self.max_end[node] < low {
            return false;
        }
        if range.len() == 1 {
            return test(self.order[range.start]);
        }
        let middle = range.start + range.len() / 2;
        self.any(node * 2, range.start..middle, end, low, test)
            || self.any(node * 2 + 1, middle..range.end, end, low, test)
    }
}

impl RectIndex {
    pub fn new(rectangles: impl IntoIterator<Item = Rect>) -> Self {
        let rectangles: Vec<_> = rectangles.into_iter().collect();
        let axes = [Axis::new(&rectangles, 0), Axis::new(&rectangles, 1)];
        Self { rectangles, axes }
    }

    pub fn any(&self, query: Rect, mut test: impl FnMut(usize) -> bool) -> bool {
        let ranges = [
            self.axes[0].candidates(query.left(), query.right()),
            self.axes[1].candidates(query.top(), query.bottom()),
        ];
        let axis = usize::from(ranges[1].1 < ranges[0].1);
        let (end, count) = ranges[axis];
        if count == 0 {
            return false;
        }
        self.axes[axis].any(
            1,
            0..self.axes[axis].leaf_count,
            end,
            query.min[axis],
            &mut |i| self.rectangles[i].intersects(query) && test(i),
        )
    }

    pub fn intersects(&self, query: Rect) -> bool {
        self.any(query, |_| true)
    }
}

/// Logarithmic immutable batches support incremental placement without rescans
/// or rebuilding an entire index each time a card is inserted.
#[derive(Default)]
pub(crate) struct PlacementIndex {
    levels: Vec<Option<RectIndex>>,
}

impl PlacementIndex {
    pub fn insert(&mut self, rect: Rect) {
        let mut rectangles = vec![rect];
        let mut level = 0;
        loop {
            if level == self.levels.len() {
                self.levels.push(None);
            }
            if let Some(index) = self.levels[level].take() {
                rectangles.extend(index.rectangles);
                level += 1;
            } else {
                self.levels[level] = Some(RectIndex::new(rectangles));
                break;
            }
        }
    }

    pub fn intersection_bottom(&self, rect: Rect) -> Option<f32> {
        let mut bottom: Option<f32> = None;
        for index in self.levels.iter().flatten() {
            index.any(rect, |i| {
                let next = index.rectangles[i].bottom();
                bottom = Some(bottom.map_or(next, |bottom| bottom.max(next)));
                false
            });
        }
        bottom
    }

    pub fn intersects(&self, rect: Rect) -> bool {
        self.levels
            .iter()
            .flatten()
            .any(|index| index.intersects(rect))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    #[test]
    fn indexed_and_incremental_intersections_match_exhaustive_rectangles() {
        let rectangles: Vec<_> = (0..300)
            .map(|i| {
                Rect::from_min_size(
                    pos2(((i * 71) % 83) as f32 - 41.0, ((i * 19) % 97) as f32 - 48.0),
                    vec2((i % 13) as f32, (i % 17) as f32),
                )
            })
            .collect();
        let index = RectIndex::new(rectangles.iter().copied());
        let mut placement = PlacementIndex::default();
        for (i, &rect) in rectangles.iter().enumerate() {
            assert_eq!(
                placement.intersects(rect),
                rectangles[..i].iter().any(|r| r.intersects(rect))
            );
            placement.insert(rect);
        }
        for i in 0..500 {
            let query = Rect::from_min_size(
                pos2(
                    ((i * 17) % 123) as f32 - 60.0,
                    ((i * 13) % 137) as f32 - 65.0,
                ),
                vec2((i % 5) as f32, (i % 7) as f32),
            );
            let mut actual = Vec::new();
            index.any(query, |i| {
                actual.push(i);
                false
            });
            actual.sort_unstable();
            let expected: Vec<_> = rectangles
                .iter()
                .enumerate()
                .filter(|(_, r)| r.intersects(query))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(actual, expected);
            assert_eq!(placement.intersects(query), !expected.is_empty());
        }
    }

    #[test]
    fn clear_gutters_and_sparse_rows_do_not_visit_all_cards() {
        for count in [100, 350, 700] {
            let rectangles: Vec<_> = (0..count)
                .map(|i| {
                    Rect::from_min_size(
                        pos2((i % 3) as f32 * 300.0, (i / 3) as f32 * 150.0),
                        vec2(210.0, 84.0),
                    )
                })
                .collect();
            let index = RectIndex::new(rectangles);
            let mut visits = 0;
            assert!(!index.any(
                Rect::from_min_max(pos2(250.0, -100.0), pos2(250.0, 100_000.0)),
                |_| {
                    visits += 1;
                    false
                }
            ));
            assert_eq!(visits, 0);
            index.any(
                Rect::from_min_size(pos2(300.0, 0.0), vec2(10.0, 10.0)),
                |_| {
                    visits += 1;
                    false
                },
            );
            assert_eq!(visits, 1);
        }
    }
}
