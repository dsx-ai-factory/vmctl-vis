// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use std::cmp::Ordering;

#[derive(Clone, Copy)]
struct Gap {
    start: f32,
    end: f32,
    track: usize,
}

impl Gap {
    fn compare(self, other: Self) -> Ordering {
        self.start
            .total_cmp(&other.start)
            .then(self.track.cmp(&other.track))
    }
}

struct Node {
    gap: Gap,
    priority: u64,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
    min_start: f32,
    max_end: f32,
    min_track: usize,
}

impl Node {
    fn new(gap: Gap) -> Box<Self> {
        // Deterministic mixed priorities keep the search tree independent of
        // insertion order without depending on random state or route identity.
        let mut priority =
            u64::from(gap.start.to_bits()) ^ (gap.track as u64).wrapping_mul(0x9e3779b97f4a7c15);
        priority = (priority ^ (priority >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        priority = (priority ^ (priority >> 27)).wrapping_mul(0x94d049bb133111eb);
        priority ^= priority >> 31;
        Box::new(Self {
            gap,
            priority,
            left: None,
            right: None,
            min_start: gap.start,
            max_end: gap.end,
            min_track: gap.track,
        })
    }

    fn refresh(&mut self) {
        self.min_start = self.gap.start;
        self.max_end = self.gap.end;
        self.min_track = self.gap.track;
        for child in [&self.left, &self.right].into_iter().flatten() {
            self.min_start = self.min_start.min(child.min_start);
            self.max_end = self.max_end.max(child.max_end);
            self.min_track = self.min_track.min(child.min_track);
        }
    }

    fn insert(root: Option<Box<Self>>, gap: Gap) -> Box<Self> {
        let Some(mut root) = root else {
            return Self::new(gap);
        };
        if gap.compare(root.gap).is_lt() {
            root.left = Some(Self::insert(root.left.take(), gap));
            if root.left.as_ref().unwrap().priority < root.priority {
                let mut promoted = root.left.take().unwrap();
                root.left = promoted.right.take();
                root.refresh();
                promoted.right = Some(root);
                promoted.refresh();
                return promoted;
            }
        } else {
            root.right = Some(Self::insert(root.right.take(), gap));
            if root.right.as_ref().unwrap().priority < root.priority {
                let mut promoted = root.right.take().unwrap();
                root.right = promoted.left.take();
                root.refresh();
                promoted.left = Some(root);
                promoted.refresh();
                return promoted;
            }
        }
        root.refresh();
        root
    }

    fn merge(left: Option<Box<Self>>, right: Option<Box<Self>>) -> Option<Box<Self>> {
        match (left, right) {
            (None, other) | (other, None) => other,
            (Some(mut left), Some(mut right)) => {
                if left.priority < right.priority {
                    left.right = Self::merge(left.right.take(), Some(right));
                    left.refresh();
                    Some(left)
                } else {
                    right.left = Self::merge(Some(left), right.left.take());
                    right.refresh();
                    Some(right)
                }
            }
        }
    }

    fn remove(root: Option<Box<Self>>, gap: Gap) -> Option<Box<Self>> {
        let mut root = root?;
        match gap.compare(root.gap) {
            Ordering::Less => root.left = Self::remove(root.left.take(), gap),
            Ordering::Greater => root.right = Self::remove(root.right.take(), gap),
            Ordering::Equal => return Self::merge(root.left.take(), root.right.take()),
        }
        root.refresh();
        Some(root)
    }

    fn available(&self, start: f32, end: f32, best: &mut Option<Gap>, visits: &mut usize) {
        *visits += 1;
        if self.min_start >= start
            || self.max_end <= end
            || best.is_some_and(|best| self.min_track >= best.track)
        {
            return;
        }
        if self.gap.start < start
            && self.gap.end > end
            && best.is_none_or(|best| self.gap.track < best.track)
        {
            *best = Some(self.gap);
        }
        let mut children = [self.left.as_deref(), self.right.as_deref()];
        children.sort_by_key(|child| child.map_or(usize::MAX, |child| child.min_track));
        for child in children.into_iter().flatten() {
            child.available(start, end, best, visits);
        }
    }
}

/// First-fit cable lanes indexed by free intervals. A route splits one free
/// gap, avoiding scans of all previously assigned lanes and cable segments.
#[derive(Default)]
pub(super) struct Tracks {
    root: Option<Box<Node>>,
    count: usize,
    #[cfg(test)]
    visits: usize,
}

impl Tracks {
    pub fn reserve(&mut self, a: f32, b: f32) -> usize {
        let (start, end) = (a.min(b) - 6.0, a.max(b) + 6.0);
        let mut gap = None;
        let mut visits = 0;
        if let Some(root) = &self.root {
            root.available(start, end, &mut gap, &mut visits);
        }
        #[cfg(test)]
        {
            self.visits += visits;
        }
        let gap = if let Some(gap) = gap {
            self.root = Node::remove(self.root.take(), gap);
            gap
        } else {
            let gap = Gap {
                start: f32::NEG_INFINITY,
                end: f32::INFINITY,
                track: self.count,
            };
            self.count += 1;
            gap
        };
        self.root = Some(Node::insert(self.root.take(), Gap { end: start, ..gap }));
        self.root = Some(Node::insert(self.root.take(), Gap { start: end, ..gap }));
        gap.track
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_lanes_preserve_first_fit_and_touching_interval_rules() {
        let mut index = Tracks::default();
        let mut exhaustive: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut state = 17u64;
        for i in 0..2000 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let a = (state % 2000) as f32 - 1000.0;
            let b = a + if i % 4 == 0 {
                12.0
            } else {
                (state >> 32) as u32 as f32 % 700.0 - 350.0
            };
            let span = (a.min(b) - 6.0, a.max(b) + 6.0);
            let expected = exhaustive
                .iter()
                .position(|used| {
                    used.iter()
                        .all(|other| span.1 < other.0 || span.0 > other.1)
                })
                .unwrap_or(exhaustive.len());
            if expected == exhaustive.len() {
                exhaustive.push(Vec::new());
            }
            exhaustive[expected].push(span);
            assert_eq!(index.reserve(a, b), expected, "interval {i}");
        }
    }

    #[test]
    fn shared_hub_fans_do_not_scan_every_existing_lane() {
        for count in [100, 350, 700] {
            let mut tracks = Tracks::default();
            for i in 0..count {
                assert_eq!(tracks.reserve(0.0, i as f32 + 10.0), i);
            }
            assert!(
                tracks.visits < count * 40,
                "{count} lanes: {} search visits",
                tracks.visits
            );
        }
    }
}
