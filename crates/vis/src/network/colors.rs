// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared, stable color assignments for observed VNIs. Assign from the complete
//! capture inventory so filtering never changes an identity's color.
use crate::theme::Palette;
use eframe::egui::{Color32, Rgba, Theme};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
pub(crate) struct VniColors {
    assignments: BTreeMap<u32, usize>,
    next: usize,
}

impl VniColors {
    pub fn observe(&mut self, vnis: impl IntoIterator<Item = u32>) {
        let new: BTreeSet<_> = vnis
            .into_iter()
            .filter(|vni| !self.assignments.contains_key(vni))
            .collect();
        if new.is_empty() {
            return;
        }
        let palettes = [
            Palette::for_theme(Theme::Dark),
            Palette::for_theme(Theme::Light),
        ];
        let mut used = palettes.map(|palette| {
            self.assignments
                .values()
                .map(|&index| palette.traffic_at(index).to_array())
                .collect::<BTreeSet<_>>()
        });
        for vni in new {
            // Do not reuse a quantized RGB color, even beyond the first set of
            // categorical swatches. Check both themes before assigning it.
            while palettes.iter().zip(&used).any(|(palette, used)| {
                let color = palette.traffic_at(self.next);
                used.contains(&color.to_array()) || !usable(color, palette.canvas)
            }) {
                self.next += 1;
                assert!(self.next < 8 + (1 << 24), "VNI color space exhausted");
            }
            self.assignments.insert(vni, self.next);
            for (palette, used) in palettes.iter().zip(&mut used) {
                used.insert(palette.traffic_at(self.next).to_array());
            }
            self.next += 1;
        }
    }

    pub fn color(&self, palette: Palette, vni: u32) -> Color32 {
        // Capture inventory is registered before either view is painted.
        palette.traffic_at(self.assignments[&vni])
    }
}

fn usable(color: Color32, background: Color32) -> bool {
    let channels = [color.r(), color.g(), color.b()];
    // Reserve the whole neutral range, not just one exact RGB gray.
    if channels.iter().max().unwrap() - channels.iter().min().unwrap() < 48 {
        return false;
    }
    let luminance = |color: Color32| {
        let linear = Rgba::from(color);
        0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
    };
    let a = luminance(color);
    let b = luminance(background);
    (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_vnis_keep_distinct_non_gray_colors_across_filters_and_new_arrivals() {
        let mut colors = VniColors::default();
        let vnis: Vec<_> = (0..4096).map(|i| (i * 104729) % (1 << 24)).collect();
        colors.observe(vnis[..64].iter().copied());
        let original = colors.clone();
        // Subsets, reordered inventory, and later arrivals cannot remap colors.
        colors.observe(vnis[..64].iter().rev().copied().step_by(5));
        colors.observe(vnis.iter().copied());
        for theme in [Theme::Dark, Theme::Light] {
            let palette = Palette::for_theme(theme);
            for &vni in &vnis[..64] {
                assert_eq!(colors.color(palette, vni), original.color(palette, vni));
            }
            let mut distinct = BTreeSet::new();
            for &vni in colors.assignments.keys() {
                let color = colors.color(palette, vni);
                assert!(usable(color, palette.canvas));
                assert!(
                    distinct.insert(color.to_array()),
                    "duplicate color for VNI {vni}"
                );
            }
            let gray = palette.untagged_traffic();
            assert_eq!(gray.r(), gray.g());
            assert_eq!(gray.g(), gray.b());
        }
    }
}
