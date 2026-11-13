// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Portable diagram exports. Rendering needs neither a display nor a GPU.
mod svg;

use super::Graph;
use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{self, Pos2, Rect, Vec2, vec2};
use resvg::{tiny_skia, usvg};
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::{io::Write, path::PathBuf};
use vmctl_vis_core::{Topology, mermaid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Svg,
    Png,
    Mermaid,
}

impl Format {
    pub fn from_path(path: &Path) -> Result<Self> {
        match path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            "mmd" | "mermaid" => Ok(Self::Mermaid),
            _ => bail!("diagram path must end in .svg, .png, .mmd, or .mermaid"),
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Mermaid => "mmd",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Svg => "SVG",
            Self::Png => "PNG",
            Self::Mermaid => "Mermaid",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub dark: bool,
    /// Pixels per diagram point. Used only for PNG; valid range is 0.25–4.
    pub png_scale: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dark: true,
            png_scale: 2.0,
        }
    }
}

fn png_dimensions(size: Vec2, scale: f32) -> Result<(u32, u32)> {
    ensure!(
        scale.is_finite() && (0.25..=4.0).contains(&scale),
        "PNG scale must be between 0.25 and 4"
    );
    let width = (size.x * scale).ceil() as u32;
    let height = (size.y * scale).ceil() as u32;
    ensure!(
        u64::from(width) * u64::from(height) <= 64_000_000,
        "PNG exceeds 64 megapixels; reduce PNG scale or export SVG"
    );
    Ok((width, height))
}

/// Export the complete topology using its default layout. Never replaces a file.
#[cfg(not(target_arch = "wasm32"))]
pub fn write(t: &Topology, path: &Path, options: Options) -> Result<PathBuf> {
    Graph::default().export(t, path, options)
}

impl Graph {
    /// Render a snapshot to memory for either browser downloads or native files.
    pub(crate) fn render(&self, t: &Topology, format: Format, options: Options) -> Result<Vec<u8>> {
        profiling::scope!("graph.export", format.label());
        t.validate()?;
        let bytes = match format {
            Format::Mermaid => mermaid::render(&self.visible_topology(t)).into_bytes(),
            Format::Svg | Format::Png => {
                let source = self.svg_source(t, format, options)?;
                let mut svg_options = usvg::Options::default();
                // Use the editor's bundled fonts, even on machines without fonts installed.
                for font in egui::FontDefinitions::default().font_data.values() {
                    svg_options.fontdb_mut().load_font_data(font.font.to_vec());
                }
                svg_options.fontdb_mut().set_sans_serif_family("Ubuntu");
                svg_options.fontdb_mut().set_monospace_family("Hack");
                let tree = usvg::Tree::from_str(&source, &svg_options)
                    .context("could not parse the generated SVG")?;
                if format == Format::Svg {
                    // Outlined text travels with the SVG; no local fonts are required to view it.
                    tree.to_string(&usvg::WriteOptions::default()).into_bytes()
                } else {
                    let (width, height) = png_dimensions(
                        vec2(tree.size().width(), tree.size().height()),
                        options.png_scale,
                    )?;
                    let mut pixmap = tiny_skia::Pixmap::new(width, height)
                        .context("cannot allocate PNG image")?;
                    resvg::render(
                        &tree,
                        tiny_skia::Transform::from_scale(options.png_scale, options.png_scale),
                        &mut pixmap.as_mut(),
                    );
                    pixmap.encode_png().context("cannot encode PNG")?
                }
            }
        };
        Ok(bytes)
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Export a snapshot of the active layout/focus, independent of its camera.
    pub(crate) fn export(&self, t: &Topology, path: &Path, options: Options) -> Result<PathBuf> {
        t.validate()?;
        let format = Format::from_path(path)?;
        ensure!(
            !path.exists(),
            "destination already exists: {}",
            path.display()
        );
        let bytes = self.render(t, format, options)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("cannot create export in {}", parent.display()))?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path).with_context(|| {
            format!(
                "cannot export to {} (existing files are never overwritten)",
                path.display()
            )
        })?;
        Ok(path.to_path_buf())
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn svg(&self, t: &Topology, options: Options) -> Result<String> {
        self.svg_source(t, Format::Svg, options)
    }

    fn svg_source(&self, t: &Topology, format: Format, options: Options) -> Result<String> {
        let nic_counts = t.nic_counts();
        let visible = self.visible_topology(t);
        let t = &visible;
        let mut graph = self.clone();
        graph.sync(t, &nic_counts);
        graph.selected = None;
        graph.reveal = None;
        let scene = graph.scene(t, &nic_counts);
        let edge_visibility = graph
            .scene_cache
            .borrow()
            .as_ref()
            .unwrap()
            .edge_visibility(&graph);
        let mut bounds = scene.bounds();
        // Include routed edges outside the card/band bounds, including self-loops.
        if graph.focused.is_none() {
            for (edge, _) in t
                .edges
                .iter()
                .zip(edge_visibility.iter())
                .filter(|(_, visible)| **visible)
            {
                if let Some(path) = scene.attachment_points(edge) {
                    for point in path {
                        bounds.extend_with(*point);
                    }
                }
                if let Some(path) = scene.nic_path(edge) {
                    for point in path {
                        bounds.extend_with(*point);
                    }
                }
            }
        }
        if !bounds.is_finite() {
            bounds = Rect::from_min_size(Pos2::ZERO, vec2(480.0, 240.0));
        }
        bounds = bounds.expand(40.0);
        let size = bounds.size().ceil();
        ensure!(
            size.x <= 100_000.0 && size.y <= 100_000.0,
            "diagram is too large; reset the layout before exporting"
        );
        if format == Format::Png {
            // These integer point dimensions become the SVG width/height
            // attributes unchanged. Reject oversized rasters before painting
            // the full graph, serializing shapes, or outlining every label.
            png_dimensions(size, options.png_scale)?;
        }
        graph.fit = false;
        graph.zoom = 1.0;
        graph.pan = -bounds.min.to_vec2() - size / 2.0;
        let ctx = egui::Context::default();
        ctx.set_theme(if options.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    graph.show_canvas(ui, t, &nic_counts, "", false);
                });
        });
        output.textures_delta.clear();
        svg::render(
            size,
            &output.shapes,
            crate::theme::Palette::for_theme(ctx.theme()).canvas,
        )
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use vmctl_vis_core::{Document, NodeKind, manifest, schema};

    fn demo() -> Topology {
        manifest::topology(&crate::test_support::document())
    }

    #[test]
    fn exports_ignore_nic_display_fields_with_hidden_networks() {
        let original = demo();
        let mut changed = original.clone();
        for node in &mut changed.nodes {
            node.fields = vec![vmctl_vis_core::Field::new("Managed NICs", "999")];
        }
        for mode in [
            super::super::NetworkLayout::Compact,
            super::super::NetworkLayout::Buses,
        ] {
            for focus in [None, Some("network:admin")] {
                let mut graph = Graph::default();
                graph.set_network_layout(mode);
                graph.set_visible(
                    &vmctl_vis_core::ResourceId::new(
                        vmctl_vis_core::ResourceKind::Network,
                        "fabric",
                    ),
                    false,
                );
                if let Some(network) = focus {
                    graph.focus(network, &original);
                }
                assert_eq!(
                    graph.svg(&changed, Options::default()).unwrap(),
                    graph.svg(&original, Options::default()).unwrap()
                );
            }
        }
    }

    #[test]
    fn bus_exports_respect_network_filter_and_connection_visibility() {
        let t = demo();
        let mut graph = Graph {
            show_dependencies: true,
            ..Graph::default()
        };
        graph.sync(&t, &t.nic_counts());
        let compact = graph.svg(&t, Options::default()).unwrap();
        graph.set_network_layout(crate::graph::NetworkLayout::Buses);
        let positions = graph.positions.clone();
        let labels = |source: &str| {
            usvg::roxmltree::Document::parse(source)
                .unwrap()
                .descendants()
                .filter(|n| n.has_tag_name("text"))
                .filter_map(|n| n.text())
                .collect::<String>()
        };
        let paths = |source: &str| {
            usvg::roxmltree::Document::parse(source)
                .unwrap()
                .descendants()
                .filter(|n| n.has_tag_name("polyline"))
                .count()
        };
        let shared = graph.svg(&t, Options::default()).unwrap();
        for network in t.nodes.iter().filter(|n| crate::graph::is_network(n.kind)) {
            assert_eq!(
                labels(&shared).contains(t.short_name(&network.name)),
                crate::graph::layout::members(&t, &network.id).len() > 1
            );
        }
        graph.set_show_all_networks(true);
        for dark in [false, true] {
            let options = Options {
                dark,
                png_scale: 0.5,
            };
            let buses = graph.svg(&t, options).unwrap();
            for network in t.nodes.iter().filter(|n| crate::graph::is_network(n.kind)) {
                assert!(labels(&buses).contains(t.short_name(&network.name)));
            }
            // Every connection is a cable except a binding docked into its host.
            let scene = graph.scene(&t, &t.nic_counts());
            let docked = t.edges.iter().filter(|e| scene.joint(e).is_some()).count();
            assert!(docked > 0);
            assert_eq!(paths(&buses), t.edges.len() - docked);
            assert_ne!(buses, compact);
            assert_eq!(graph.positions, positions);
            let png = graph.render(&t, Format::Png, options).unwrap();
            assert!(tiny_skia::Pixmap::decode_png(&png).is_ok());
            let resource =
                vmctl_vis_core::ResourceId::new(vmctl_vis_core::ResourceKind::Network, "admin");
            graph.set_links_visible(&resource, false);
            let hidden = graph.svg(&t, options).unwrap();
            assert!(paths(&hidden) < paths(&buses));
            assert_eq!(labels(&hidden), labels(&buses));
            assert_eq!(graph.positions, positions);
            graph.set_links_visible(&resource, true);
            assert_eq!(graph.svg(&t, options).unwrap(), buses);
        }
        graph.set_show_all_networks(false);
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), shared);
        graph.set_network_layout(crate::graph::NetworkLayout::Compact);
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), compact);
    }

    #[test]
    fn svg_and_png_render_the_same_portable_drawing() {
        let dir = tempfile::tempdir().unwrap();
        let t = demo();
        for dark in [false, true] {
            let options = Options {
                dark,
                png_scale: 0.5,
            };
            let svg = dir.path().join(format!("{dark}.svg"));
            let png = dir.path().join(format!("{dark}.png"));
            write(&t, &svg, options).unwrap();
            write(&t, &png, options).unwrap();
            let source = std::fs::read_to_string(svg).unwrap();
            assert!(
                !source.contains("<text"),
                "text should be outlined for portability"
            );
            assert!(!source.contains("<image"), "SVG must stay vector");
            let tree = usvg::Tree::from_str(&source, &usvg::Options::default()).unwrap();
            let actual = tiny_skia::Pixmap::load_png(png).unwrap();
            assert_eq!(actual.width(), (tree.size().width() * 0.5).ceil() as u32);
            assert_eq!(actual.height(), (tree.size().height() * 0.5).ceil() as u32);
            let mut expected = tiny_skia::Pixmap::new(actual.width(), actual.height()).unwrap();
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(0.5, 0.5),
                &mut expected.as_mut(),
            );
            // Serialized paths can round at a subpixel level; the visual result should agree.
            let mean_error = actual
                .data()
                .iter()
                .zip(expected.data())
                .map(|(a, b)| a.abs_diff(*b) as u64)
                .sum::<u64>() as f64
                / actual.data().len() as f64;
            assert!(mean_error < 0.2, "SVG/PNG pixel difference: {mean_error}");
            let bg = actual.pixel(0, 0).unwrap();
            let expected_bg = crate::theme::Palette::for_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            })
            .canvas;
            assert_eq!(
                [bg.red(), bg.green(), bg.blue()],
                [expected_bg.r(), expected_bg.g(), expected_bg.b()]
            );
            assert!(
                actual.pixels().iter().any(|p| *p != bg),
                "export should not be blank"
            );
        }
    }

    #[test]
    fn snapshot_preserves_layout_and_focus_without_camera_or_selection() {
        let t = demo();
        let mut g = Graph::default();
        g.sync(&t, &t.nic_counts());
        let original = g.svg(&t, Options::default()).unwrap();
        g.zoom = 0.08;
        g.pan = vec2(8000.0, -2000.0);
        g.selected = Some(t.nodes[0].id.clone());
        g.reveal_selection(&t);
        assert_eq!(original, g.svg(&t, Options::default()).unwrap());
        let moved = t
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Machine)
            .unwrap();
        g.positions.get_mut(&moved.id).unwrap().x -= 500.0;
        let positions = g.positions.clone();
        assert_ne!(original, g.svg(&t, Options::default()).unwrap());
        assert_eq!(g.positions, positions);
        let network = t
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Network)
            .unwrap();
        g.focus(&network.id, &t);
        let focused = g.svg(&t, Options::default()).unwrap();
        assert_ne!(original, focused);
        let xml = usvg::roxmltree::Document::parse(&focused).unwrap();
        let text = xml
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect::<String>();
        assert!(text.contains("NIC"));
        assert!(!text.contains("Host interface"));
        assert_eq!(g.focused.as_deref(), Some(network.id.as_str()));
    }

    #[test]
    fn hiding_network_group_connections_preserves_resources_layout_and_other_connections() {
        let doc = crate::test_support::document();
        let t = manifest::topology(&doc);
        let networks: Vec<_> = doc
            .resources()
            .into_iter()
            .filter(|id| id.kind == vmctl_vis_core::ResourceKind::Network)
            .collect();
        let mut graph = Graph {
            show_dependencies: true,
            ..Graph::default()
        };
        graph.sync(&t, &t.nic_counts());
        let positions = graph.positions.clone();
        let visible = graph.svg(&t, Options::default()).unwrap();
        for resource in &networks {
            graph.set_links_visible(resource, false);
        }
        let hidden = graph.svg(&t, Options::default()).unwrap();
        let xml = usvg::roxmltree::Document::parse(&hidden).unwrap();
        let paths = xml
            .descendants()
            .filter(|n| n.has_tag_name("polyline"))
            .count();
        let scene = graph.scene(&t, &t.nic_counts());
        let attachments = t
            .edges
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    crate::graph::EdgeKind::Device
                        | crate::graph::EdgeKind::Volume
                        | crate::graph::EdgeKind::Dependency
                        | crate::graph::EdgeKind::Power
                        | crate::graph::EdgeKind::Image
                        | crate::graph::EdgeKind::Egress
                )
            })
            // A binding docked into its host is a joint, not a cable.
            .filter(|e| scene.joint(e).is_none())
            .count();
        assert!(attachments > 0);
        assert_eq!(
            paths, attachments,
            "connections to hidden networks should be omitted; other connections, including egress, remain"
        );
        let text = xml
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect::<String>();
        let original_xml = usvg::roxmltree::Document::parse(&visible).unwrap();
        let original_text = original_xml
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect::<String>();
        assert_eq!(
            text, original_text,
            "all resource labels and membership counts must remain visible"
        );
        assert_eq!(graph.positions, positions);
        for resource in &networks {
            graph.set_links_visible(resource, true);
        }
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), visible);
    }

    #[test]
    fn resource_connection_toggles_affect_exports_without_removing_nodes() {
        let t = demo();
        let mut graph = Graph {
            show_dependencies: true,
            ..Graph::default()
        };
        graph.sync(&t, &t.nic_counts());
        let positions = graph.positions.clone();
        let original = graph.svg(&t, Options::default()).unwrap();
        let labels = |source: &str| {
            usvg::roxmltree::Document::parse(source)
                .unwrap()
                .descendants()
                .filter(|n| n.has_tag_name("text"))
                .filter_map(|n| n.text())
                .collect::<String>()
        };
        for (kind, name, node) in [
            (
                vmctl_vis_core::ResourceKind::Vm,
                "controller",
                "vm:controller",
            ),
            (
                vmctl_vis_core::ResourceKind::Network,
                "admin",
                "network:admin",
            ),
        ] {
            let resource = vmctl_vis_core::ResourceId::new(kind, name);
            graph.set_links_visible(&resource, false);
            let hidden = graph.svg(&t, Options::default()).unwrap();
            let xml = usvg::roxmltree::Document::parse(&hidden).unwrap();
            let paths = xml
                .descendants()
                .filter(|n| n.has_tag_name("polyline"))
                .count();
            let scene = graph.scene(&t, &t.nic_counts());
            let remaining = t
                .edges
                .iter()
                .filter(|e| {
                    e.from != node
                        && e.to != node
                        && scene.endpoint(&e.from) != node
                        && scene.endpoint(&e.to) != node
                        && (e.kind != crate::graph::EdgeKind::Nic || scene.nic_path(e).is_some())
                        && scene.joint(e).is_none()
                })
                .count();
            assert_eq!(paths, remaining);
            assert_eq!(labels(&hidden), labels(&original));
            assert_eq!(graph.positions, positions);
            graph.set_links_visible(&resource, true);
            assert_eq!(graph.svg(&t, Options::default()).unwrap(), original);
        }
    }

    #[test]
    fn hiding_connections_in_network_focus_hides_ports_but_keeps_members_and_layout() {
        let doc = crate::test_support::document();
        let t = manifest::topology(&doc);
        let mut graph = Graph::default();
        graph.focus("network:admin", &t);
        graph.sync(&t, &t.nic_counts());
        let positions = graph.focus_positions.clone();
        let original = graph.svg(&t, Options::default()).unwrap();
        let resources = doc.resources();
        let networks: Vec<_> = resources
            .iter()
            .filter(|id| id.kind == vmctl_vis_core::ResourceKind::Network)
            .collect();
        for resource in &networks {
            graph.set_links_visible(resource, false);
        }
        let hidden = graph.svg(&t, Options::default()).unwrap();
        let xml = usvg::roxmltree::Document::parse(&hidden).unwrap();
        let labels: String = xml
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect();
        assert!(!labels.contains("NIC0"));
        for member in ["controller", "gateway", "worker-01", "worker-02"] {
            assert!(labels.contains(member));
        }
        assert_eq!(graph.focus_positions, positions);
        assert_eq!(graph.focused.as_deref(), Some("network:admin"));
        for resource in networks {
            graph.set_links_visible(resource, true);
        }
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), original);
    }

    #[test]
    fn exports_empty_topology_and_escapes_labels() {
        let dir = tempfile::tempdir().unwrap();
        let t = manifest::topology(&Document::new(
            schema::StackConfig::default(),
            dir.path().into(),
        ));
        for ext in ["svg", "png", "mmd"] {
            write(
                &t,
                &dir.path().join(format!("empty.{ext}")),
                Options::default(),
            )
            .unwrap();
        }
        let mut t = demo();
        t.nodes[0].name = "<&\"\nUnicode λ".into();
        let source = Graph::default().svg(&t, Options::default()).unwrap();
        usvg::roxmltree::Document::parse(&source).unwrap();
    }

    #[test]
    fn svg_respects_resource_visibility_and_restores_hidden_resources() {
        let t = demo();
        let mut graph = Graph::default();
        let resource =
            vmctl_vis_core::ResourceId::new(vmctl_vis_core::ResourceKind::Vm, "controller");
        let labels = |source: &str| {
            usvg::roxmltree::Document::parse(source)
                .unwrap()
                .descendants()
                .filter(|n| n.has_tag_name("text"))
                .filter_map(|n| n.text())
                .collect::<String>()
        };
        let original = graph.svg(&t, Options::default()).unwrap();
        assert!(labels(&original).contains("controller"));
        graph.set_visible(&resource, false);
        let hidden = graph.svg(&t, Options::default()).unwrap();
        assert!(!labels(&hidden).contains("controller"));
        assert!(labels(&hidden).contains("worker-01"));
        graph.set_visible(&resource, true);
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), original);
        graph.hide_names("^controller$".into());
        assert!(!labels(&graph.svg(&t, Options::default()).unwrap()).contains("controller"));
        let mermaid = graph
            .render(&t, Format::Mermaid, Options::default())
            .unwrap();
        assert!(!String::from_utf8(mermaid).unwrap().contains("controller"));
        graph.hide_names(String::new());
        assert_eq!(graph.svg(&t, Options::default()).unwrap(), original);
    }

    #[test]
    fn png_size_guard_rejects_before_svg_paint_and_preserves_pixel_rounding() {
        assert_eq!(
            png_dimensions(vec2(8000.0, 8000.0), 1.0).unwrap(),
            (8000, 8000)
        );
        assert!(png_dimensions(vec2(8001.0, 8000.0), 1.0).is_err());
        assert_eq!(
            png_dimensions(vec2(101.0, 103.0), 1.25).unwrap(),
            (127, 129)
        );
        for scale in [0.0, -1.0, 5.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                png_dimensions(vec2(100.0, 100.0), scale)
                    .unwrap_err()
                    .to_string(),
                "PNG scale must be between 0.25 and 4"
            );
        }
        let t = demo();
        let mut graph = Graph::default();
        graph.sync(&t, &t.nic_counts());
        let machine = t
            .nodes
            .iter()
            .find(|node| node.kind == NodeKind::Machine)
            .unwrap();
        *graph.positions.get_mut(&machine.id).unwrap() += vec2(12_000.0, 12_000.0);
        let error = graph
            .svg_source(&t, Format::Png, Options::default())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "PNG exceeds 64 megapixels; reduce PNG scale or export SVG"
        );
        // SVG keeps the same large canvas and remains available for export.
        assert!(graph.svg(&t, Options::default()).is_ok());
    }

    #[test]
    fn rejects_invalid_exports_and_never_clobbers_files() {
        let dir = tempfile::tempdir().unwrap();
        let t = demo();
        for ext in ["svg", "png", "mmd", "mermaid"] {
            let path = dir.path().join(format!("existing.{ext}"));
            std::fs::write(&path, "keep me").unwrap();
            assert!(write(&t, &path, Options::default()).is_err());
            assert_eq!(std::fs::read_to_string(path).unwrap(), "keep me");
        }
        for scale in [0.0, -1.0, 5.0, f32::NAN, f32::INFINITY] {
            let path = dir.path().join("invalid.png");
            assert!(
                write(
                    &t,
                    &path,
                    Options {
                        png_scale: scale,
                        ..Options::default()
                    }
                )
                .is_err()
            );
            assert!(!path.exists());
        }
        assert!(write(&t, &dir.path().join("bad.txt"), Options::default()).is_err());
        assert!(write(&t, &dir.path().join("missing/out.svg"), Options::default()).is_err());
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            4,
            "failed exports must leave no temporary files"
        );
    }
}
