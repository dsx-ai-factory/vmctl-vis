// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Gruvbox-inspired hard-contrast palettes, shared by widgets and canvas painting.
//! Includes palette values from Gruvbox by Pavel Pertsev (morhetz), declared MIT.
//! Pinned reference and complete license terms: see NOTICE and compliance/manual-assets.json.
use eframe::egui::{self, Color32, Stroke};
use vmctl_vis_core::NodeKind;

pub const STORAGE_KEY: &str = "color_theme";

#[derive(Clone, Copy)]
pub struct Palette {
    pub canvas: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub grid: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub warning: Color32,
    pub red: Color32,
    pub green: Color32,
    pub yellow: Color32,
    pub blue: Color32,
    pub purple: Color32,
    pub aqua: Color32,
    pub orange: Color32,
}

const fn hex(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

impl Palette {
    pub fn for_theme(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Dark => Self {
                canvas: hex(0x1d2021),
                panel: hex(0x282828),
                raised: hex(0x3c3836),
                border: hex(0x7c6f64),
                grid: hex(0x3c3836),
                text: hex(0xfbf1c7),
                muted: hex(0xbdae93),
                accent: hex(0xfabd2f),
                on_accent: hex(0x1d2021),
                warning: hex(0xfe8019),
                red: hex(0xff6b59), // Lifted red keeps small error labels readable.
                green: hex(0xb8bb26),
                yellow: hex(0xfabd2f),
                blue: hex(0x83a598),
                purple: hex(0xd3869b),
                aqua: hex(0x8ec07c),
                orange: hex(0xfe8019),
            },
            egui::Theme::Light => Self {
                canvas: hex(0xf9f5d7),
                panel: hex(0xfbf1c7),
                raised: hex(0xebdbb2),
                border: hex(0x928374),
                grid: hex(0xd5c4a1),
                text: hex(0x282828),
                muted: hex(0x665c54),
                accent: hex(0xaf3a03),
                on_accent: hex(0xfbf1c7),
                warning: hex(0xaf3a03),
                red: hex(0x9d0006),
                green: hex(0x66680d),
                yellow: hex(0x805400), // Deeper accents keep small labels legible on ivory.
                blue: hex(0x076678),
                purple: hex(0x8f3f71),
                aqua: hex(0x356a46),
                orange: hex(0xaf3a03),
            },
        }
    }

    pub fn of(ui: &egui::Ui) -> Self {
        Self::for_theme(egui::Theme::from_dark_mode(ui.visuals().dark_mode))
    }

    pub fn node(self, kind: NodeKind) -> Color32 {
        match kind {
            NodeKind::Machine => self.blue,
            NodeKind::Network => self.green,
            NodeKind::ExternalNetwork => self.aqua,
            NodeKind::Device => self.purple,
            NodeKind::Volume => self.yellow,
            NodeKind::Interface => self.muted,
            NodeKind::Egress => self.aqua,
            NodeKind::Image => self.orange,
            NodeKind::Missing => self.red,
        }
    }

    /// Spread neighboring network assignments around the hue wheel instead of
    /// cycling through the six UI accent colors. Alternate brightness as the
    /// palette grows so nearby hues remain easier to distinguish.
    pub fn network_at(self, index: usize) -> Color32 {
        let hue = ((0.07 + index as f64 * 0.618_033_988_749_895) % 1.0) as f32;
        let dark = self.canvas.r() < 128;
        let alternate = (index / 12) % 2 == 1;
        egui::ecolor::Hsva::new(
            hue,
            if dark { 0.65 } else { 0.85 },
            match (dark, alternate) {
                (true, false) => 0.95,
                (true, true) => 0.78,
                (false, false) => 0.66,
                (false, true) => 0.50,
            },
            1.0,
        )
        .into()
    }

    /// Widely separated categorical colors for the first observed overlays.
    /// Further candidates walk the RGB space; the shared allocator rejects
    /// reused colors, low contrast, and neutral colors in both themes.
    pub fn traffic_at(self, index: usize) -> Color32 {
        let swatches = if self.canvas.r() < 128 {
            [
                0x56c8ff, 0xffaf45, 0xd995ff, 0x65d6a0, 0xff708b, 0xdbd75b, 0x84a7ff, 0xe8b389,
            ]
        } else {
            [
                0x006b9e, 0xa34f00, 0x8b35ac, 0x007c52, 0xb52949, 0x756900, 0x385fb3, 0x86512d,
            ]
        };
        if let Some(&rgb) = swatches.get(index) {
            return hex(rgb);
        }
        // An odd multiplier permutes the 24-bit space without short cycles.
        let rgb = ((index - swatches.len()) as u32)
            .wrapping_mul(0x9e_3779)
            .wrapping_add(0x56_c8ff)
            & 0xff_ffff;
        let color = hex(rgb);
        if self.canvas.r() < 128 {
            color
        } else {
            Color32::from_rgb(
                (u16::from(color.r()) * 3 / 5) as u8,
                (u16::from(color.g()) * 3 / 5) as u8,
                (u16::from(color.b()) * 3 / 5) as u8,
            )
        }
    }

    /// Neutral gray is reserved for packets without a VNI in VNI color mode.
    pub fn untagged_traffic(self) -> Color32 {
        Color32::from_gray(if self.canvas.r() < 128 { 160 } else { 100 })
    }

    fn visuals(self, theme: egui::Theme) -> egui::Visuals {
        let mut visuals = theme.default_visuals();
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.panel;
        visuals.extreme_bg_color = self.canvas;
        visuals.code_bg_color = self.canvas;
        visuals.faint_bg_color = self.raised;
        visuals.weak_text_color = Some(self.muted);
        visuals.hyperlink_color = self.blue;
        visuals.warn_fg_color = self.warning;
        visuals.error_fg_color = self.red;
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.selection.bg_fill = tint(self.panel, self.accent, 0.18);
        // Egui also uses this color for selected text and checkbox marks.
        visuals.selection.stroke = Stroke::new(1.5, self.text);
        visuals.text_cursor.stroke = Stroke::new(2.0, self.accent);
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.bg_fill = self.raised;
            widget.weak_bg_fill = self.raised;
            widget.bg_stroke = Stroke::new(1.0, self.border);
            widget.fg_stroke = Stroke::new(1.0, self.text);
            widget.corner_radius = egui::CornerRadius::same(4);
        }
        visuals.widgets.noninteractive.bg_fill = self.panel;
        visuals.widgets.noninteractive.weak_bg_fill = self.panel;
        visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0, tint(self.panel, self.border, 0.55));
        for widget in [
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.bg_fill = tint(self.raised, self.accent, 0.12);
            widget.weak_bg_fill = widget.bg_fill;
            widget.bg_stroke = Stroke::new(1.5, self.accent);
        }
        visuals
    }
}

/// Opaque tints keep node and label backgrounds readable over crossing edges.
pub fn tint(background: Color32, foreground: Color32, amount: f32) -> Color32 {
    let channel = |b: u8, f: u8| (b as f32 + (f as f32 - b as f32) * amount).round() as u8;
    Color32::from_rgb(
        channel(background.r(), foreground.r()),
        channel(background.g(), foreground.g()),
        channel(background.b(), foreground.b()),
    )
}

pub fn install(ctx: &egui::Context) {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut style = (*ctx.style_of(theme)).clone();
        style.visuals = Palette::for_theme(theme).visuals(theme);
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(9.0, 5.0);
        ctx.set_style_of(theme, style);
    }
}

pub fn restore(storage: Option<&dyn eframe::Storage>) -> egui::Theme {
    match storage.and_then(|s| s.get_string(STORAGE_KEY)).as_deref() {
        Some("light") => egui::Theme::Light,
        _ => egui::Theme::Dark,
    }
}

pub fn save(storage: &mut dyn eframe::Storage, theme: egui::Theme) {
    storage.set_string(
        STORAGE_KEY,
        match theme {
            egui::Theme::Dark => "dark",
            egui::Theme::Light => "light",
        }
        .into(),
    );
}
