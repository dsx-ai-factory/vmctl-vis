// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use vmctl_vis_core::{Document, ResourceId, ResourceKind, manifest, schema};

#[test]
fn wrapped_layout_controls_keep_group_columns_and_value_together() {
    for width in [260., 360., 600., 900.] {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut graph = Graph::default();
        let mut labels = Vec::new();
        for _ in 0..3 {
            labels = crate::test_support::frame(&ctx, vec2(width, 400.), vec![], |ui| {
                ui.horizontal_wrapped(|ui| {
                    graph.layout_control(ui);
                });
            });
        }
        let heading = labels.iter().find(|l| l.text == "Group columns").unwrap();
        let value = labels.iter().find(|l| l.text == "3").unwrap();
        assert!(
            (heading.rect.center().y - value.rect.center().y).abs() < 2.,
            "split group at {width}: {:?} vs {:?}",
            heading.rect,
            value.rect
        );
        assert!(value.rect.right() < width, "clipped group at {width}");
    }
}

#[test]
fn selected_nic_labels_include_network_and_avoid_cards_and_each_other() {
    let topology = manifest::topology(&crate::test_support::document());
    for size in [vec2(600., 480.), vec2(1400., 900.)] {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut graph = Graph::default();
        graph.select_resource(
            Some(&ResourceId::new(ResourceKind::Vm, "controller")),
            &topology,
        );
        graph.fit = true;
        let mut canvas = Rect::NOTHING;
        let mut labels = Vec::new();
        for _ in 0..3 {
            labels = crate::test_support::frame(&ctx, size, vec![], |ui| {
                canvas = ui.available_rect_before_wrap();
                graph.show(ui, &topology, &topology.nic_counts(), "");
            });
        }
        let view = View {
            zoom: graph.zoom,
            center: canvas.center() + graph.pan,
        };
        let scene = graph.scene(&topology, &topology.nic_counts());
        let labels: Vec<_> = ["admin · NIC 0", "fabric · NIC 1"]
            .into_iter()
            .map(|expected| {
                labels
                    .iter()
                    .find(|l| l.text == expected)
                    .unwrap_or_else(|| panic!("Missing {expected}"))
            })
            .collect();
        for label in &labels {
            assert!(canvas.contains_rect(label.rect), "label outside canvas");
            assert!(
                scene
                    .cards
                    .values()
                    .all(|card| !view.rect(*card).intersects(label.rect)),
                "label overlaps a card"
            );
        }
        assert!(!labels[0].rect.intersects(labels[1].rect));
        graph
            .set_resources_links_visible(&[ResourceId::new(ResourceKind::Vm, "controller")], false);
        let labels = crate::test_support::frame(&ctx, size, vec![], |ui| {
            graph.show(ui, &topology, &topology.nic_counts(), "");
        });
        assert!(
            !labels
                .iter()
                .any(|l| l.text == "admin · NIC 0" || l.text == "fabric · NIC 1")
        );
    }
}

fn demo() -> Topology {
    manifest::topology(&crate::test_support::document())
}

#[test]
fn bus_filter_counts_distinct_vms_and_updates_after_edits_and_visibility_changes() {
    let mut doc = fixture();
    let mut t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.set_network_layout(NetworkLayout::Buses);
    g.sync(&t, &t.nic_counts());
    assert!(!g.show_all_networks);
    assert_eq!(g.scene(&t, &t.nic_counts()).bands.len(), 2);
    assert!(g.scene(&t, &t.nic_counts()).rect("network:empty").is_none());
    let positions = g.positions.clone();
    g.set_show_all_networks(true);
    assert!(
        g.scene(&t, &t.nic_counts())
            .bands
            .contains_key("network:empty")
    );
    g.set_show_all_networks(false);
    assert_eq!(g.positions, positions);

    // The alias is a second NIC on the same actual network, not another VM.
    let z = ResourceId::new(ResourceKind::Vm, "z");
    let mut value = doc.resource(&z).unwrap();
    value["nics"] = serde_json::json!([]);
    doc.replace_resource(&z, value).unwrap();
    t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert!(g.scene(&t, &t.nic_counts()).rect("network:admin").is_none());
    g.set_show_all_networks(true);
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.network_owners["network:admin"], "vm:a");
    assert!(!scene.bands.contains_key("network:admin"));
    assert_eq!(
        t.edges
            .iter()
            .filter(|e| e.to == "network:admin" && scene.nic_path(e).is_some())
            .count(),
        2
    );

    // A second distinct member promotes the card back to a bus.
    doc.undo();
    t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert!(
        g.scene(&t, &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    assert!(
        !g.scene(&t, &t.nic_counts())
            .cards
            .contains_key("network:admin")
    );
    // Visibility and external networks obey the same rule.
    g.set_visible(&ResourceId::new(ResourceKind::Vm, "b"), false);
    let visible = g.visible_topology(&t);
    g.sync(&visible, &t.nic_counts());
    assert_eq!(
        g.scene(&visible, &t.nic_counts()).network_owners["network:fabric"],
        "vm:a"
    );
    g.set_show_all_networks(false);
    assert!(
        g.scene(&visible, &t.nic_counts())
            .rect("network:fabric")
            .is_none()
    );
    let resource = ResourceId::new(ResourceKind::Network, "fabric");
    g.select_resource(Some(&resource), &t);
    assert_eq!(g.selected_resource(&t, None), Some(resource));
    g.focus("network:fabric", &visible);
    g.sync(&visible, &t.nic_counts());
    assert!(
        g.scene(&visible, &t.nic_counts())
            .bands
            .contains_key("network:fabric")
    );
    assert!(
        g.scene(&visible, &t.nic_counts())
            .cards
            .contains_key("vm:a")
    );
    g.overview();
    assert!(!g.show_all_networks);
    assert!(
        g.scene(&visible, &t.nic_counts())
            .rect("network:fabric")
            .is_none()
    );
}

#[test]
fn large_bus_view_defaults_to_six_shared_networks_and_can_reveal_all_forty_one() {
    let t = manifest::topology(
        &Document::from_upload(
            "large.yaml",
            include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
        )
        .unwrap(),
    );
    let mut g = Graph::default();
    g.set_network_layout(NetworkLayout::Buses);
    g.sync(&t, &t.nic_counts());
    let shared = g.scene(&t, &t.nic_counts());
    assert_eq!(shared.bands.len(), 6);
    assert!(shared.network_owners.is_empty());
    let positions = g.positions.clone();
    g.set_show_all_networks(true);
    let all = g.scene(&t, &t.nic_counts());
    assert_eq!(all.bands.len(), 6);
    assert_eq!(all.network_owners.len(), 35);
    assert_eq!(g.positions, positions);
    g.set_show_all_networks(false);
    assert_eq!(g.scene(&t, &t.nic_counts()).cards, shared.cards);
    assert_eq!(g.scene(&t, &t.nic_counts()).bands, shared.bands);
}

#[test]
fn single_vm_network_cards_select_focus_and_drag_with_their_vm() {
    let t = demo();
    let mut g = Graph::default();
    g.set_network_layout(NetworkLayout::Buses);
    g.set_show_all_networks(true);
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let scene = g.scene(&t, &t.nic_counts());
    let (id, owner) = scene.network_owners.iter().next().unwrap();
    let before = g.positions.clone();
    let center = scene.cards[id].center();
    let point = h.point(&g, center);
    h.click(&mut g, &t, point);
    assert_eq!(g.selected.as_ref(), Some(id));
    let pan = g.pan;
    h.time += 1.0;
    h.frame(&mut g, &t, vec![Harness::button(point, true)]);
    h.frame(
        &mut g,
        &t,
        vec![egui::Event::PointerMoved(point + vec2(30.0, 0.0))],
    );
    h.frame(
        &mut g,
        &t,
        vec![Harness::button(point + vec2(30.0, 0.0), false)],
    );
    assert_eq!(g.pan, pan);
    let delta = g.positions[owner] - before[owner];
    assert!(delta.x > 0.0);
    assert!((g.scene(&t, &t.nic_counts()).cards[id].center() - center - delta).length() < 0.01);
    if let Some(group) = scene.groups.iter().find(|g| g.members.contains(owner)) {
        for member in &group.members {
            assert!((g.positions[member] - before[member] - delta).length() < 0.01);
        }
    }
    let point = h.point(&g, g.scene(&t, &t.nic_counts()).cards[id].center());
    h.time += 1.0;
    h.click(&mut g, &t, point);
    h.click(&mut g, &t, point);
    assert_eq!(g.focused.as_ref(), Some(id));
    g.overview();
    assert_eq!(g.scene(&t, &t.nic_counts()).network_owners[id], *owner);
}

#[test]
fn buses_preserve_cards_and_racks_and_route_every_nic_to_its_declared_network() {
    for t in [
        demo(),
        grouped_topology(),
        manifest::topology(&fixture()),
        manifest::topology(
            &Document::from_upload(
                "large.yaml",
                include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
            )
            .unwrap(),
        ),
    ] {
        let mut g = Graph::default();
        g.sync(&t, &t.nic_counts());
        let positions = g.positions.clone();
        let compact = g.scene(&t, &t.nic_counts());
        assert_eq!(g.network_layout, NetworkLayout::Compact);
        g.set_network_layout(NetworkLayout::Buses);
        g.set_show_all_networks(true);
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        assert_eq!(g.positions, positions);
        assert!(scene.presidents.is_empty());
        assert_eq!(scene.cards.len() + scene.bands.len(), t.nodes.len());
        for (id, rect) in &scene.cards {
            if !is_network(t.node(id).unwrap().kind) {
                assert_eq!(*rect, compact.cards[id]);
            }
            for (other, other_rect) in &scene.cards {
                assert!(
                    id == other || !rect.intersects(*other_rect),
                    "{id} overlaps {other}"
                );
            }
        }
        for network in t.nodes.iter().filter(|n| is_network(n.kind)) {
            let single = layout::members(&t, &network.id).len() == 1;
            assert_eq!(scene.cards.contains_key(&network.id), single);
            assert_eq!(scene.bands.contains_key(&network.id), !single);
        }
        assert_eq!(scene.groups.len(), compact.groups.len());
        for (a, b) in scene.groups.iter().zip(&compact.groups) {
            assert_eq!(a.members, b.members);
            assert_eq!(a.bounds, b.bounds);
        }
        let floor = scene
            .cards
            .values()
            .chain(scene.groups.iter().map(|g| &g.bounds))
            .map(Rect::bottom)
            .fold(f32::NEG_INFINITY, f32::max);
        for (id, band) in &scene.bands {
            assert!(band.top() > floor);
            assert_eq!(scene.endpoint(id), id);
            assert_eq!(scene.rect(id), Some(*band));
            for (other, rect) in &scene.bands {
                assert!(other == id || !band.intersects(*rect));
            }
            for dark in [true, false] {
                let colors = Palette::for_theme(if dark {
                    egui::Theme::Dark
                } else {
                    egui::Theme::Light
                });
                assert_eq!(
                    scene.network_color(colors, id),
                    compact.network_color(colors, id)
                );
            }
        }
        for e in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
            let points = scene.nic_path(e).unwrap();
            assert!(scene.cards[&e.from].contains(points[0]));
            assert!(scene.rect(&e.to).unwrap().contains(*points.last().unwrap()));
            for pair in points.windows(2) {
                assert!(pair[0].x == pair[1].x || pair[0].y == pair[1].y);
                for (id, rect) in &scene.cards {
                    assert!(
                        id == &e.from
                            || id == &e.to
                            || !rect.intersects(Rect::from_two_pos(pair[0], pair[1]).expand(0.1)),
                        "{} crosses {id}: {points:?}",
                        e.id
                    );
                }
            }
            for other in t.edges.iter().filter(|other| {
                other.kind == EdgeKind::Nic && other.id != e.id && other.from == e.from
            }) {
                assert_ne!(points[0], scene.nic_path(other).unwrap()[0]);
            }
        }
        g.set_network_layout(NetworkLayout::Compact);
        g.sync(&t, &t.nic_counts());
        assert_eq!(g.positions, positions);
        assert_eq!(g.scene(&t, &t.nic_counts()).cards, compact.cards);
        assert!(g.scene(&t, &t.nic_counts()).bands.is_empty());
    }
}

#[test]
fn bus_selection_visibility_focus_and_edits_keep_declared_endpoints() {
    let mut doc = fixture();
    let mut t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.set_network_layout(NetworkLayout::Buses);
    g.sync(&t, &t.nic_counts());
    let positions = g.positions.clone();
    let scene = g.scene(&t, &t.nic_counts());
    let z = t
        .edges
        .iter()
        .find(|e| e.from == "vm:z" && e.kind == EdgeKind::Nic)
        .unwrap();
    assert!(!scene.edge_active(z, Some("vm:a")));
    assert!(scene.edge_active(z, Some("network:admin")));
    g.set_links_visible(&ResourceId::new(ResourceKind::Vm, "a"), false);
    assert!(g.scene_edge_visible(z, &t, &scene));
    assert_eq!(g.positions, positions);
    g.focus("network:admin", &t);
    g.sync(&t, &t.nic_counts());
    let focus_positions = g.focus_positions.clone();
    g.set_network_layout(NetworkLayout::Compact);
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.focus_positions, focus_positions);
    g.set_network_layout(NetworkLayout::Buses);
    g.overview();
    assert_eq!(g.positions, positions);
    let resource = ResourceId::new(ResourceKind::Network, "admin");
    g.set_visible(&resource, false);
    // The alias still declares this shared network until it too is hidden.
    let alias = ResourceId::new(ResourceKind::Network, "alias");
    assert!(
        g.scene(&g.visible_topology(&t), &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    g.set_visible(&alias, false);
    let visible = g.visible_topology(&t);
    g.sync(&visible, &t.nic_counts());
    assert!(
        !g.scene(&visible, &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    g.select_resource(Some(&resource), &t);
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.selected.as_deref(), Some("network:admin"));
    assert!(
        g.scene(&t, &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    g.move_network("network:admin", vec2(0.0, 100.0));
    doc.rename(&resource, "renamed").unwrap();
    g.remap("network:admin", "network:renamed");
    t = manifest::topology(&doc);
    t = g.visible_topology(&t);
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.bus_offsets["network:renamed"], 100.0);
    assert!(
        !g.scene(&t, &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    assert!(
        g.scene(&t, &t.nic_counts())
            .bands
            .contains_key("network:renamed")
    );
    g.reset();
    assert!(g.bus_offsets.is_empty());
}

#[test]
fn bus_headers_select_focus_and_drag_without_moving_cards_or_camera() {
    let t = demo();
    let mut g = Graph::default();
    g.set_network_layout(NetworkLayout::Buses);
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let old_positions = g.positions.clone();
    let old_pan = g.pan;
    let band = g.scene(&t, &t.nic_counts()).bands["network:admin"];
    let point = h.point(&g, band.min + vec2(70.0, 25.0));
    h.click(&mut g, &t, point);
    assert_eq!(
        g.selected_resource(&t, None),
        Some(ResourceId::new(ResourceKind::Network, "admin"))
    );
    h.frame(&mut g, &t, vec![Harness::button(point, true)]);
    h.frame(
        &mut g,
        &t,
        vec![egui::Event::PointerMoved(point + vec2(0.0, 30.0))],
    );
    h.frame(
        &mut g,
        &t,
        vec![Harness::button(point + vec2(0.0, 30.0), false)],
    );
    assert_eq!(g.pan, old_pan);
    assert_eq!(g.positions, old_positions);
    assert!(g.scene(&t, &t.nic_counts()).bands["network:admin"].top() > band.top());
    // Moving cards still keeps the entire bus stack below every resource.
    g.positions.get_mut("vm:isolated").unwrap().y += 900.0;
    h.warm(&mut g, &t);
    let scene = g.scene(&t, &t.nic_counts());
    assert!(
        scene
            .bands
            .values()
            .all(|band| scene.cards.values().all(|card| band.top() > card.bottom()))
    );
    g.fit = true;
    h.warm(&mut g, &t);
    let band = g.scene(&t, &t.nic_counts()).bands["network:admin"];
    let point = h.point(&g, band.min + vec2(70.0, 25.0));
    h.time += 1.0;
    h.click(&mut g, &t, point);
    h.click(&mut g, &t, point);
    assert_eq!(g.focused.as_deref(), Some("network:admin"));
    g.overview();
    assert_eq!(g.network_layout, NetworkLayout::Buses);
}

/// CPU-only benchmark for the shared native/Wasm graph code. No GPU required.
/// Run with `cargo test -p vmctl-vis-ui profile_nico_navigation -- --ignored --nocapture`.
#[test]
#[ignore]
fn profile_nico_navigation() {
    #[cfg(feature = "profile")]
    let _capture = crate::performance::native_capture().unwrap();
    use std::time::Instant;
    let doc = Document::from_upload(
        "nico-dpf.yaml",
        include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
    )
    .unwrap();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    let ctx = egui::Context::default();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 800.0));
    for phase in ["pan-fit", "zoom", "pan-zoomed"] {
        let mut samples = Vec::new();
        let mut uploads = 0;
        for i in 0..120 {
            if phase == "zoom" {
                g.zoom *= 1.025;
            } else {
                g.pan.x += 1.0;
            }
            let start = Instant::now();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    let nic_counts = t.nic_counts();
                    g.controls(ui, &t, &nic_counts);
                    g.show(ui, &t, &nic_counts, "");
                },
            );
            uploads += output.textures_delta.set.len();
            output.textures_delta.clear();
            std::hint::black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
            if i > 5 {
                samples.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "{phase}: median {:.2} ms, p95 {:.2} ms, texture updates {uploads}",
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100]
        );
    }
}

#[test]
fn smooth_zoom_reuses_rasterized_glyphs_and_keeps_text_anchored() {
    let ctx = egui::Context::default();
    let anchor = pos2(150.0, 80.0);
    let mut uploads = 0;
    for i in 0..60 {
        let zoom = 1.1 + i as f32 / 600.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            View {
                zoom,
                center: Pos2::ZERO,
            }
            .text(
                ui.painter(),
                ui.clip_rect(),
                anchor,
                Align2::CENTER_CENTER,
                "nico-local-dpf-tor",
                FontId::proportional(14.0 * zoom),
                Color32::WHITE,
            );
        });
        uploads += output.textures_delta.set.len();
        output.textures_delta.clear();
        let text = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            })
            .unwrap();
        let center = text.pos + text.galley.size() / 2.0;
        assert!(center.distance(anchor) < 0.01);
    }
    // Continuous camera motion within a raster-size bucket must not upload a
    // new glyph atlas every frame. This used to issue 60 updates.
    assert!(uploads <= 2, "continuous zoom uploaded {uploads} textures");
}

#[test]
fn fitting_labels_batch_with_canvas_but_overflow_stays_clipped() {
    let ctx = egui::Context::default();
    for zoom in [0.4, 1.0, 2.75] {
        let mut clips = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let view = View {
                zoom,
                center: Pos2::ZERO,
            };
            for (anchor, width) in [(pos2(150.0, 80.0), 240.0), (pos2(150.0, 150.0), 8.0)] {
                let clip = Rect::from_center_size(anchor, vec2(width, 60.0));
                clips.push(clip.intersect(ui.clip_rect()));
                view.text(
                    ui.painter(),
                    clip,
                    anchor,
                    Align2::CENTER_CENTER,
                    "Graph label",
                    FontId::proportional(14.0 * zoom),
                    Color32::WHITE,
                );
            }
        });
        let text: Vec<_> = output
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Text(_)))
            .collect();
        assert_eq!(text.len(), 2);
        // A fitting label keeps the parent scissor; an overflowing label must
        // still be clipped to its card, including at fractional text scales.
        assert_ne!(text[0].clip_rect, clips[0]);
        assert!(text[0].clip_rect.contains_rect(clips[0]));
        assert_eq!(text[1].clip_rect, clips[1]);
        output.textures_delta.clear();
    }
}

#[test]
fn offscreen_graph_labels_do_not_rasterize_during_zoom() {
    let t = demo();
    let ctx = egui::Context::default();
    let mut graph = Graph {
        fit: false,
        pan: vec2(1e6, 1e6),
        ..Default::default()
    };
    for i in 0..20 {
        graph.zoom = 1.1 + i as f32 * 0.07;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            graph.show(ui, &t, &t.nic_counts(), "");
        });
        let uploads = output.textures_delta.set.len();
        output.textures_delta.clear();
        if i > 0 {
            assert_eq!(uploads, 0, "offscreen labels updated the atlas");
        }
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Text(_)))
        );
    }
}
fn fixture() -> Document {
    Document::new(
        schema::from_yaml(
            r#"
version: "0.6"
name: test
networks:
  admin: {}
  alias: {name: admin}
  fabric: {external: true}
  empty: {}
vms:
  a: {image: base, nics: [{network: admin}, {network: alias}, {network: fabric}]}
  z: {image: base, nics: [{network: admin}]}
  b: {image: base, nics: [{network: fabric}]}
  isolated: {image: base, nics: []}
"#,
        )
        .unwrap(),
        "/tmp".into(),
    )
}

#[test]
fn overview_routes_members_to_presidents_without_network_bands() {
    for t in [
        demo(),
        grouped_topology(),
        manifest::topology(
            &Document::from_upload(
                "nico.yaml",
                include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
            )
            .unwrap(),
        ),
    ] {
        let mut g = Graph::default();
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        assert!(scene.bands.is_empty());
        assert_eq!(scene.cards.len() + scene.presidents.len(), t.nodes.len());
        for (id, a) in &scene.cards {
            for (other, b) in &scene.cards {
                if id != other {
                    assert!(!a.intersects(*b));
                }
            }
        }
        for e in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
            let president = &scene.presidents[&e.to];
            if president == &e.from {
                assert!(scene.nic_path(e).is_none(), "presidents have no self-cable");
                continue;
            }
            let points = scene.nic_path(e).unwrap();
            assert!(scene.cards[&e.from].contains(points[0]));
            assert!(scene.cards[president].contains(*points.last().unwrap()));
            for pair in points.windows(2) {
                assert!(pair[0].x == pair[1].x || pair[0].y == pair[1].y);
                let segment = Rect::from_two_pos(pair[0], pair[1]).expand(0.1);
                for (id, card) in &scene.cards {
                    if id != &e.from && id != president {
                        assert!(!card.intersects(segment), "{} crosses {id}", e.id);
                    }
                }
            }
        }
    }
}

#[test]
fn additions_keep_columns_and_reserve_space_for_cable_tracks() {
    let mut doc = crate::test_support::document();
    let mut g = Graph::default();
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    let before = g.positions.clone();
    for _ in 0..4 {
        doc.create(ResourceKind::Vm).unwrap();
    }
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    for (id, p) in before {
        assert_eq!(g.positions[&id].x, p.x);
        assert!(g.positions[&id].y >= p.y);
    }
    let scene = g.scene(&t, &t.nic_counts());
    for (id, a) in &scene.cards {
        for (other, b) in &scene.cards {
            if id != other {
                assert!(!a.expand(12.0).intersects(*b));
            }
        }
    }
}

#[test]
fn alias_memberships_duplicate_nics_and_disconnected_resources_remain_distinct() {
    let t = manifest::topology(&fixture());
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert!(scene.bands.is_empty());
    assert_eq!(scene.cards.len(), 5);
    assert!(scene.cards.contains_key("network:empty"));
    assert_eq!(scene.presidents["network:admin"], "vm:a");
    let paths: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Nic && e.to == "network:admin" && e.from == "vm:a")
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.iter().all(|e| scene.nic_path(e).is_none()));
    g.focus("network:admin", &t);
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.cards.len(), 2);
    assert!(scene.cards.contains_key("vm:a"));
    assert!(scene.cards.contains_key("vm:z"));
    assert_eq!(scene.ports.len(), 4);
    assert!(
        scene
            .cards
            .values()
            .all(|r| scene.bands["network:admin"].contains_rect(*r))
    );
    assert!(
        scene
            .ports
            .iter()
            .all(|p| scene.bands["network:admin"].contains_rect(p.rect))
    );
    assert_eq!(
        scene
            .ports
            .iter()
            .filter(|p| p.network == "network:fabric")
            .count(),
        1
    );
    g.focus("network:empty", &t);
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert!(scene.cards.is_empty());
    assert!(scene.bounds().is_finite());
}

#[test]
fn auxiliary_connections_do_not_cross_unrelated_cards() {
    for t in [
        demo(),
        grouped_topology(),
        manifest::topology(
            &Document::from_upload(
                "nico.yaml",
                include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
            )
            .unwrap(),
        ),
    ] {
        let mut g = Graph::default();
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        for e in t.edges.iter().filter(|e| e.kind != EdgeKind::Nic) {
            let path = scene.attachment_path(&t, e).unwrap();
            for points in path.windows(2) {
                assert!(points[0].x == points[1].x || points[0].y == points[1].y);
                let segment = Rect::from_two_pos(points[0], points[1]).expand(0.1);
                for (id, card) in &scene.cards {
                    if id != scene.endpoint(&e.from) && id != scene.endpoint(&e.to) {
                        assert!(!segment.intersects(*card), "{} crosses {id}", e.id);
                    }
                }
            }
        }
    }
}

#[test]
fn president_election_counts_all_nics_and_breaks_ties_by_id() {
    let doc = Document::from_upload(
        "election.yaml",
        br#"
version: '0.6'
networks: {shared: {}, other: {}, third: {}, empty: {}}
vms:
  a: {image: base, nics: [{network: shared}, {network: other}]}
  b: {image: base, nics: [{network: shared}, {network: shared}, {network: shared}]}
  c: {image: base, nics: [{network: other}, {network: third}]}
  outside: {image: base, nics: [{network: third}, {network: third}, {network: third}, {network: third}]}
"#,
    )
    .unwrap();
    let mut t = manifest::topology(&doc);
    let elected = layout::presidents(&t, &t.nic_counts());
    assert_eq!(elected["network:shared"], "vm:b");
    assert_eq!(elected["network:other"], "vm:a");
    assert_eq!(elected["network:third"], "vm:outside");
    assert!(!elected.contains_key("network:empty"));
    t.nodes.reverse();
    t.edges.reverse();
    assert_eq!(layout::presidents(&t, &t.nic_counts()), elected);
}

#[test]
fn singleton_networks_do_not_expand_the_diagram_or_change_the_document() {
    let mut config = schema::StackConfig::default();
    for i in 0..33 {
        config
            .networks
            .insert(format!("uplink-{i:02}"), Default::default());
    }
    config.vms.insert(
        "tor".into(),
        schema::VmConfig {
            nics: Some(
                (0..33)
                    .map(|i| schema::Nic {
                        network: format!("uplink-{:02}", (i * 7) % 33),
                        ..Default::default()
                    })
                    .collect(),
            ),
            ..Default::default()
        },
    );
    let doc = Document::new(config, "/tmp".into());
    let before = doc.config.clone();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.cards.len(), 1);
    assert_eq!(scene.presidents.len(), 33);
    assert_eq!(scene.bounds().size(), layout::CARD_SIZE);
    assert!(t.edges.iter().all(|e| scene.nic_path(e).is_none()));
    assert_eq!(doc.config, before);
    assert_eq!(t.edges[1].label, "NIC 1");
    assert_eq!(t.edges[1].to, "network:uplink-07");
}

#[test]
fn parallel_cables_keep_distinct_endpoints_and_follow_dragged_presidents() {
    let mut doc = fixture();
    doc.config
        .vms
        .get_mut("z")
        .unwrap()
        .nics
        .as_mut()
        .unwrap()
        .push(schema::Nic {
            network: "admin".into(),
            ..Default::default()
        });
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let before = g.scene(&t, &t.nic_counts());
    let edges: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Nic && e.from == "vm:z")
        .collect();
    assert_eq!(edges.len(), 2);
    let first = before.nic_path(edges[0]).unwrap();
    let second = before.nic_path(edges[1]).unwrap();
    assert_ne!(first[0], second[0]);
    assert_ne!(first.last(), second.last());
    let delta = vec2(71.0, 39.0);
    *g.positions.get_mut("vm:a").unwrap() += delta;
    let after = g.scene(&t, &t.nic_counts());
    for edge in edges {
        let moved = after.nic_path(edge).unwrap();
        assert_ne!(moved, before.nic_path(edge).unwrap());
        assert!(after.cards["vm:a"].contains(*moved.last().unwrap()));
    }
}

#[test]
fn adding_resources_preserves_columns_and_keeps_cards_separate() {
    let mut doc = fixture();
    let mut g = Graph::default();
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    let before = g.positions.clone();
    for _ in 0..12 {
        doc.create(ResourceKind::Vm).unwrap();
    }
    for _ in 0..5 {
        doc.create(ResourceKind::Volume).unwrap();
    }
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    for (id, p) in before {
        assert_eq!(g.positions[&id].x, p.x);
        assert!(g.positions[&id].y >= p.y);
    }
    for (id, card) in &scene.cards {
        for (other, rect) in &scene.cards {
            if id != other {
                assert!(!card.intersects(*rect));
            }
        }
    }
}

#[test]
fn growing_a_focused_members_nic_list_keeps_other_cards_and_ports_visible() {
    let mut doc = crate::test_support::document();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    g.focus("network:admin", &t);
    g.sync(&t, &t.nic_counts());
    let nics = doc
        .config
        .vms
        .get_mut("worker-01")
        .unwrap()
        .nics
        .as_mut()
        .unwrap();
    let extra = nics[0].clone();
    nics.extend(vec![extra; 12]);
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    for port in &scene.ports {
        let edge = t.edges.iter().find(|e| e.id == port.edge).unwrap();
        for (id, card) in &scene.cards {
            if id != &edge.from {
                assert!(!port.rect.intersects(*card));
            }
        }
        for other in &scene.ports {
            if other.edge != port.edge {
                assert!(!port.rect.intersects(other.rect));
            }
        }
    }
}

#[test]
fn focus_and_group_drag_preserve_document_and_overview_layout() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let doc = fixture();
        let before = doc.config.clone();
        let t = manifest::topology(&doc);
        let mut g = Graph::default();
        g.set_network_layout(mode);
        g.sync(&t, &t.nic_counts());
        g.zoom = 0.7;
        g.pan = vec2(24.0, -9.0);
        let overview = g.positions.clone();
        g.focus("network:admin", &t);
        g.sync(&t, &t.nic_counts());
        let positions = g.focus_positions.clone();
        g.move_network("network:admin", vec2(71.0, 39.0));
        for (id, p) in positions {
            assert_eq!(g.focus_positions[&id], p + vec2(71.0, 39.0));
        }
        g.focus("network:fabric", &t);
        g.sync(&t, &t.nic_counts());
        g.overview();
        assert_eq!(g.positions, overview);
        assert_eq!(g.zoom, 0.7);
        assert_eq!(g.pan, vec2(24.0, -9.0));
        assert_eq!(doc.config, before);
    }
}

#[test]
fn rename_delete_and_sidebar_selection_keep_focus_valid() {
    let mut doc = crate::test_support::document();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    g.focus("network:admin", &t);
    g.sync(&t, &t.nic_counts());
    doc.rename(
        &ResourceId::new(ResourceKind::Network, "admin"),
        "management",
    )
    .unwrap();
    g.remap("network:admin", "network:management");
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.focused.as_deref(), Some("network:management"));
    g.selected = Some("vm:isolated".into());
    g.reveal_selection(&t);
    assert!(g.focused.is_none());
    let id = doc.create(ResourceKind::Network).unwrap();
    let t = manifest::topology(&doc);
    let network = t
        .nodes
        .iter()
        .find(|n| n.resources.contains(&id))
        .unwrap()
        .id
        .clone();
    g.focus(&network, &t);
    g.sync(&t, &t.nic_counts());
    doc.delete(&id).unwrap();
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert!(g.focused.is_none());
    assert!(g.selected.is_none());
    doc.undo();
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert!(g.positions.contains_key(&network));
}

struct Harness {
    ctx: egui::Context,
    time: f64,
    canvas: Rect,
    selection_clicked: bool,
}

#[test]
fn offscreen_resources_and_cables_do_not_intercept_toolbar_clicks() {
    let t = demo();
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let ctx = egui::Context::default();
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        graph.sync(&t, &t.nic_counts());
        graph.fit = false;
        let mut toolbar = Rect::NOTHING;
        let mut canvas = Rect::NOTHING;
        let mut time = 0.;
        let mut draw = |graph: &mut Graph, events| {
            time += 0.05;
            let mut clicked = false;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 1000.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let button = ui.button("Export diagram");
                    toolbar = button.rect;
                    clicked = button.clicked();
                    canvas = ui.available_rect_before_wrap();
                    graph.show(ui, &t, &t.nic_counts(), "");
                },
            );
            output.textures_delta.clear();
            (clicked, toolbar, canvas)
        };
        let (_, toolbar, canvas) = draw(&mut graph, vec![]);
        // Put a VM behind the toolbar, then a NIC cable behind it. Neither is
        // visible there, so both must leave the toolbar's hit area untouched.
        let scene = graph.scene(&t, &t.nic_counts());
        let cable = t.edges.iter().find_map(|e| scene.nic_path(e)).unwrap();
        let segment = cable
            .windows(2)
            .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
            .unwrap();
        for world in [
            scene.cards["vm:controller"].center(),
            segment[0].lerp(segment[1], 0.5),
        ] {
            let point = toolbar.center();
            graph.pan = point - canvas.center() - world.to_vec2() * graph.zoom;
            draw(&mut graph, vec![]);
            draw(&mut graph, vec![]);
            draw(
                &mut graph,
                vec![
                    egui::Event::PointerMoved(point),
                    Harness::button(point, true),
                ],
            );
            assert!(
                draw(&mut graph, vec![Harness::button(point, false)]).0,
                "{mode:?}"
            );
            assert!(graph.selected.is_none());
        }
    }
}
impl Harness {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            canvas: Rect::NOTHING,
            selection_clicked: false,
        }
    }
    fn frame(&mut self, g: &mut Graph, t: &Topology, events: Vec<egui::Event>) {
        self.frame_with_modifiers(g, t, events, egui::Modifiers::NONE);
    }
    fn frame_with_modifiers(
        &mut self,
        g: &mut Graph,
        t: &Topology,
        mut events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        self.time += 0.05;
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                self.canvas = ui.available_rect_before_wrap();
                self.selection_clicked = g.show(ui, t, &t.nic_counts(), "");
            });
        });
        output.textures_delta.clear();
    }
    fn warm(&mut self, g: &mut Graph, t: &Topology) {
        self.frame(g, t, vec![]);
        self.frame(g, t, vec![]);
    }
    fn point(&self, g: &Graph, p: Pos2) -> Pos2 {
        self.canvas.center() + g.pan + p.to_vec2() * g.zoom
    }
    fn button(p: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    fn click(&mut self, g: &mut Graph, t: &Topology, p: Pos2) {
        self.frame(
            g,
            t,
            vec![egui::Event::PointerMoved(p), Self::button(p, true)],
        );
        self.frame(g, t, vec![Self::button(p, false)]);
    }
}

#[test]
fn modifier_clicks_toggle_focus_members_without_replacing_the_set_on_inspection() {
    let t = demo();
    for modifiers in [
        egui::Modifiers::CTRL,
        egui::Modifiers::COMMAND,
        egui::Modifiers::SHIFT,
    ] {
        let mut graph = Graph::default();
        let mut h = Harness::new();
        h.warm(&mut graph, &t);
        let scene = graph.scene(&t, &t.nic_counts());
        let first = h.point(&graph, scene.cards["vm:controller"].center());
        let second = h.point(&graph, scene.cards["vm:worker-01"].center());
        h.click(&mut graph, &t, first);
        for pressed in [true, false] {
            h.frame_with_modifiers(
                &mut graph,
                &t,
                vec![
                    egui::Event::PointerMoved(second),
                    egui::Event::PointerButton {
                        pos: second,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
                modifiers,
            );
        }
        assert!(graph.node_active("vm:controller", &t));
        assert!(graph.node_active("vm:worker-01", &t));
        h.time += 1.;
        h.click(&mut graph, &t, first);
        assert!(graph.node_active("vm:worker-01", &t));
        assert_eq!(graph.selected.as_deref(), Some("vm:controller"));
    }
}

#[test]
fn sidebar_selection_reveals_hidden_resources_and_frames_their_graph_bounds() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let t = demo();
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        let mut h = Harness::new();
        h.warm(&mut graph, &t);
        let resource = ResourceId::new(ResourceKind::Vm, "isolated");
        graph.set_visible(&resource, false);
        graph.focus("network:admin", &graph.visible_topology(&t));
        graph.select_resource(Some(&resource), &t);
        assert!(graph.is_visible(&resource));
        assert_eq!(graph.selected.as_deref(), Some("vm:isolated"));
        assert!(graph.focused.is_none());
        graph.zoom = 0.08;
        graph.pan = vec2(-9000.0, 5000.0);
        h.frame(&mut graph, &t, vec![]);
        let bounds = graph.scene(&t, &t.nic_counts()).cards["vm:isolated"];
        assert!(h.point(&graph, bounds.center()).distance(h.canvas.center()) < 0.1);
        assert!(graph.zoom > 1.0);
        assert!(h.canvas.contains(h.point(&graph, bounds.left_top())));
        assert!(h.canvas.contains(h.point(&graph, bounds.right_bottom())));

        // The camera request is consumed once, so panning remains available.
        graph.pan += vec2(50.0, 30.0);
        let pan = graph.pan;
        h.frame(&mut graph, &t, vec![]);
        assert_eq!(graph.pan, pan);

        graph.select_resource(Some(&ResourceId::new(ResourceKind::Network, "admin")), &t);
        h.frame(&mut graph, &t, vec![]);
        let bounds = graph
            .scene(&t, &t.nic_counts())
            .rect("network:admin")
            .unwrap();
        assert!(h.point(&graph, bounds.center()).distance(h.canvas.center()) < 0.1);
        assert!(h.canvas.contains(h.point(&graph, bounds.left_top())));
        assert!(h.canvas.contains(h.point(&graph, bounds.right_bottom())));
    }
}

#[test]
fn framing_nodes_centers_the_union_and_refits_after_panel_resize() {
    let t = demo();
    let ctx = egui::Context::default();
    let mut graph = Graph::default();
    graph.sync(&t, &t.nic_counts());
    let positions = graph.positions.clone();
    graph.focus("network:admin", &t);
    for nodes in [vec!["vm:isolated"], vec!["vm:controller", "vm:isolated"]] {
        graph.frame_nodes(nodes.iter().map(|id| (*id).into()).collect());
        assert!(graph.focused.is_none());
        for size in [vec2(1800., 900.), vec2(1100., 400.)] {
            let mut canvas = Rect::NOTHING;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ui| {
                    canvas = ui.available_rect_before_wrap();
                    graph.show(ui, &t, &t.nic_counts(), "");
                },
            );
            output.textures_delta.clear();
            let scene = graph.scene(&t, &t.nic_counts());
            let bounds = nodes
                .iter()
                .map(|id| scene.rect(id).unwrap())
                .fold(Rect::NOTHING, Rect::union);
            let view = View {
                zoom: graph.zoom,
                center: canvas.center() + graph.pan,
            };
            let framed = view.rect(bounds);
            assert!(framed.center().distance(canvas.center()) < 0.1);
            assert!(canvas.contains_rect(framed));
            if nodes.len() == 1 {
                assert!(graph.zoom > 1.4);
            }
        }
    }
    assert_eq!(graph.positions, positions);
}

#[test]
fn graph_clicks_resolve_sidebar_selection_even_when_reselecting_the_same_resource() {
    let t = demo();
    let mut graph = Graph::default();
    let mut h = Harness::new();
    h.warm(&mut graph, &t);
    let resource = ResourceId::new(ResourceKind::Vm, "controller");
    let point = h.point(
        &graph,
        graph.scene(&t, &t.nic_counts()).cards["vm:controller"].center(),
    );
    for _ in 0..2 {
        h.click(&mut graph, &t, point);
        assert!(h.selection_clicked);
        assert_eq!(graph.selected_resource(&t, None), Some(resource.clone()));
    }
}

#[test]
fn network_headers_borders_and_member_cards_select_their_own_resource() {
    let t = demo();
    let mut g = Graph::default();
    g.focus("network:admin", &t);
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let band = g.scene(&t, &t.nic_counts()).bands["network:admin"];
    let header = h.point(&g, band.left_top() + vec2(60.0, 25.0));
    h.click(&mut g, &t, header);
    assert_eq!(g.selected.as_deref(), Some("network:admin"));
    // The bus interior remains canvas; only its header and border select the group.
    let interior = h.point(&g, pos2(band.right() - 25.0, band.top() + 80.0));
    h.click(&mut g, &t, interior);
    assert!(g.selected.is_none());
    let border = h.point(&g, pos2(band.center().x, band.bottom() - 1.0));
    h.click(&mut g, &t, border);
    assert_eq!(g.selected.as_deref(), Some("network:admin"));
    g.focus("network:admin", &t);
    h.warm(&mut g, &t);
    let scene = g.scene(&t, &t.nic_counts());
    let member = h.point(&g, scene.cards["vm:controller"].center());
    h.click(&mut g, &t, member);
    assert_eq!(g.selected.as_deref(), Some("vm:controller"));
    let port = scene
        .ports
        .iter()
        .find(|p| p.network == "network:fabric")
        .unwrap();
    let point = h.point(&g, port.rect.center());
    h.click(&mut g, &t, point);
    assert_eq!(g.selected.as_deref(), Some("network:fabric"));
    assert_eq!(g.focused.as_deref(), Some("network:admin"));
}

#[test]
fn double_click_focuses_and_dragging_a_header_does_not_pan_the_canvas() {
    let t = demo();
    let mut g = Graph::default();
    g.focus("network:admin", &t);
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let band = g.scene(&t, &t.nic_counts()).bands["network:admin"];
    let point = h.point(&g, band.min + vec2(70.0, 25.0));
    let old_pan = g.pan;
    let old = g.focus_positions.clone();
    h.frame(
        &mut g,
        &t,
        vec![
            egui::Event::PointerMoved(point),
            Harness::button(point, true),
        ],
    );
    h.frame(
        &mut g,
        &t,
        vec![egui::Event::PointerMoved(point + vec2(0.0, 40.0))],
    );
    h.frame(
        &mut g,
        &t,
        vec![Harness::button(point + vec2(0.0, 40.0), false)],
    );
    assert_eq!(g.pan, old_pan);
    assert!(g.focus_positions.iter().all(|(id, p)| p.y > old[id].y));
    let scene = g.scene(&t, &t.nic_counts());
    let port = scene
        .ports
        .iter()
        .find(|p| p.network == "network:fabric")
        .unwrap();
    let point = h.point(&g, port.rect.center());
    h.click(&mut g, &t, point);
    h.click(&mut g, &t, point);
    assert_eq!(g.focused.as_deref(), Some("network:fabric"));
}

#[test]
fn cables_select_networks_and_double_click_opens_focus() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let t = manifest::topology(&fixture());
        let mut g = Graph::default();
        g.set_network_layout(mode);
        let mut h = Harness::new();
        h.warm(&mut g, &t);
        let scene = g.scene(&t, &t.nic_counts());
        let edge = t
            .edges
            .iter()
            .find(|e| e.kind == EdgeKind::Nic && e.from == "vm:z")
            .unwrap();
        let path = scene.nic_path(edge).unwrap();
        let segment = path
            .windows(2)
            .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
            .unwrap();
        let point = h.point(&g, segment[0].lerp(segment[1], 0.5));
        h.click(&mut g, &t, point);
        assert!(h.selection_clicked);
        assert_eq!(g.selected.as_deref(), Some("network:admin"));
        h.click(&mut g, &t, point);
        assert_eq!(g.focused.as_deref(), Some("network:admin"));
    }
}

#[test]
fn elections_update_after_edits_and_hiding_a_president() {
    let mut doc = fixture();
    let mut g = Graph::default();
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    assert_eq!(
        g.scene(&t, &t.nic_counts()).presidents["network:admin"],
        "vm:a"
    );
    g.set_visible(&ResourceId::new(ResourceKind::Vm, "a"), false);
    let visible = g.visible_topology(&t);
    g.sync(&visible, &t.nic_counts());
    assert_eq!(
        g.scene(&visible, &t.nic_counts()).presidents["network:admin"],
        "vm:z"
    );
    g.set_visible(&ResourceId::new(ResourceKind::Vm, "a"), true);
    doc.config.vms.get_mut("z").unwrap().nics = Some(vec![
        schema::Nic {
            network: "admin".into(),
            ..Default::default()
        };
        4
    ]);
    let t = manifest::topology(&doc);
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.presidents["network:admin"], "vm:z");
    assert!(scene.related(&t, Some("vm:z"), "vm:a"));
    let edge = t
        .edges
        .iter()
        .find(|e| e.from == "vm:a" && e.to == "network:admin")
        .unwrap();
    g.set_links_visible(&ResourceId::new(ResourceKind::Vm, "z"), false);
    assert!(!g.scene_edge_visible(edge, &t, &scene));
    assert_eq!(
        g.scene(&t, &t.nic_counts()).presidents["network:admin"],
        "vm:z"
    );
}

#[test]
fn native_uplinks_belong_to_devices_and_hidden_networks_do_not_change_the_president() {
    let doc = Document::from_upload(
        "uplinks.yaml",
        br#"
version: '0.6'
networks: {shared: {}, other: {}}
devices:
  switch: {image: device}
vms:
  a: {image: base, nics: [{network: shared}]}
  b:
    image: base
    nics: [{network: shared}]
    devices: {uplink: {source: switch, port: port0, network: other}}
"#,
    )
    .unwrap();
    let mut t = manifest::topology(&doc);
    for node in &mut t.nodes {
        node.fields.clear();
    }
    let counts = t.nic_counts();
    assert_eq!(counts["device:switch"], 1);
    assert_eq!(counts["vm:b"], 1);
    assert_eq!(
        layout::presidents(&t, &counts)["network:other"],
        "device:switch"
    );
    assert_eq!(layout::presidents(&t, &counts)["network:shared"], "vm:a");
    let mut graph = Graph::default();
    graph.set_visible(&ResourceId::new(ResourceKind::Network, "other"), false);
    let visible = graph.visible_topology(&t);
    assert_eq!(
        layout::presidents(&visible, &counts)["network:shared"],
        "vm:a"
    );
    assert_eq!(visible.nic_counts()["vm:b"], 1);
    graph.sync(&visible, &counts);
    assert_eq!(
        graph.scene(&visible, &counts).presidents["network:shared"],
        "vm:a"
    );
    graph.focus("network:shared", &visible);
    graph.sync(&visible, &counts);
    assert!(graph.focus_positions["vm:a"].y < graph.focus_positions["vm:b"].y);

    graph.set_visible(&ResourceId::new(ResourceKind::Vm, "b"), false);
    let visible = graph.visible_topology(&t);
    assert_eq!(
        layout::presidents(&visible, &counts)["network:shared"],
        "vm:a"
    );
}

#[test]
fn every_network_has_a_distinct_color_in_both_themes_and_focus() {
    let mut config = schema::StackConfig::default();
    for i in 0..128 {
        config
            .networks
            .insert(format!("network-{i}"), Default::default());
    }
    let mut t = manifest::topology(&Document::new(config, "/tmp".into()));
    let overview = Scene::overview(&t, &t.nic_counts(), &BTreeMap::new());
    let focus = Scene::focused(&t, "network:network-0", &BTreeMap::new());
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let palette = Palette::for_theme(theme);
        let mut seen = BTreeSet::new();
        for network in &t.nodes {
            let color = overview.network_color(palette, &network.id);
            assert!(
                seen.insert(color.to_array()),
                "duplicate color for {}",
                network.id
            );
            assert_eq!(focus.network_color(palette, &network.id), color);
        }
        t.nodes.reverse();
        let reordered = Scene::overview(&t, &t.nic_counts(), &BTreeMap::new());
        for network in &t.nodes {
            assert_eq!(
                overview.network_color(palette, &network.id),
                reordered.network_color(palette, &network.id)
            );
        }
    }
}

#[test]
fn president_order_is_row_major_and_layout_is_idempotent() {
    let t = demo();
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let elected = layout::presidents(&t, &t.nic_counts());
    let mut leaders: Vec<_> = elected
        .values()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    leaders.sort_by(|a, b| {
        g.positions[*a]
            .y
            .total_cmp(&g.positions[*b].y)
            .then(g.positions[*a].x.total_cmp(&g.positions[*b].x))
    });
    let assert_rank = |g: &Graph| {
        assert!(g.positions.values().all(|p| p.y >= 0.0));
        assert!(leaders.windows(2).all(|pair| {
            let a = g.positions[pair[0]];
            let b = g.positions[pair[1]];
            a.y < b.y || (a.y == b.y && a.x < b.x)
        }));
    };
    assert_rank(&g);
    let initial = g.positions.clone();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, initial);
    // Changing the leader order requests a reflow; later grid rows retain
    // their vertical offset instead of forcing every president to y = 0.
    for (id, other) in leaders.iter().zip(leaders.iter().rev()) {
        g.positions.insert((*id).clone(), initial[*other]);
    }
    g.sync(&t, &t.nic_counts());
    assert_rank(&g);
    g.reset();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, initial);
    g.focus("network:admin", &t);
    g.sync(&t, &t.nic_counts());
    let leader_y = g.focus_positions[&elected["network:admin"]].y;
    assert!(
        g.focus_positions
            .iter()
            .all(|(id, p)| id == &elected["network:admin"] || p.y > leader_y)
    );
}

#[test]
fn cable_tracks_never_merge_horizontal_segments_of_different_nics() {
    let t = manifest::topology(
        &Document::from_upload(
            "nico.yaml",
            include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
        )
        .unwrap(),
    );
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    let paths: Vec<_> = t
        .edges
        .iter()
        .filter_map(|e| scene.nic_path(e).map(|path| (e, path)))
        .collect();
    for (i, (a, path_a)) in paths.iter().enumerate() {
        for (b, path_b) in &paths[i + 1..] {
            for p in path_a.windows(2) {
                for q in path_b.windows(2) {
                    if p[0].y == p[1].y && q[0].y == q[1].y && p[0].y == q[0].y {
                        let overlap = p[0].x.min(p[1].x).max(q[0].x.min(q[1].x))
                            < p[0].x.max(p[1].x).min(q[0].x.max(q[1].x));
                        assert!(!overlap, "{} and {} share a track", a.id, b.id);
                    }
                }
            }
        }
    }
}

#[test]
fn compact_groups_keep_egress_below_all_resources_after_edits() {
    let mut doc = crate::test_support::document();
    let mut g = Graph::default();
    for _ in 0..2 {
        let t = manifest::topology(&doc);
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        for (id, a) in &scene.cards {
            if t.node(id).unwrap().kind != NodeKind::Egress {
                continue;
            }
            for (other, b) in &scene.cards {
                if t.node(other).unwrap().kind != NodeKind::Egress {
                    assert!(a.top() > b.bottom(), "{id} must be below {other}");
                }
            }
        }
        assert!(scene.tier_labels.is_empty());
        let positions = g.positions.clone();
        g.sync(&t, &t.nic_counts());
        assert_eq!(g.positions, positions);
        doc.create(ResourceKind::Vm).unwrap();
        doc.create(ResourceKind::Volume).unwrap();
    }
}

fn grouped_topology() -> Topology {
    manifest::topology(
        &Document::from_upload(
            "groups.yaml",
            br#"
version: '0.6'
networks: {a: {}, b: {}}
devices: {shared: {image: device}, separate: {image: device}}
vms:
  z-hub:
    image: base
    nics: [{network: a}, {network: a}, {network: a}, {network: a}]
  a-hub:
    image: base
    nics: [{network: b}, {network: b}, {network: b}]
  one:
    image: base
    nics: [{network: a}]
    devices: {port: {source: shared, port: one}}
  one-control:
    image: base
    nics: [{network: b}]
    power_target: one
  two:
    image: base
    nics: [{network: b}]
    devices: {port: {source: shared, port: two}}
  two-control:
    image: base
    nics: [{network: a}]
    power_target: two
  three:
    image: base
    nics: [{network: a}]
    devices: {port: {source: separate, port: three}}
    allow_egress: true
  three-control:
    image: base
    nics: [{network: b}]
    power_target: three
"#,
        )
        .unwrap(),
    )
}

#[test]
fn display_fields_do_not_change_layout_priority_or_group_labels() {
    let original = grouped_topology();
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        for focus in [None, Some("network:a")] {
            let scene = |t: &Topology| {
                let mut graph = Graph::default();
                graph.set_network_layout(mode);
                if let Some(network) = focus {
                    graph.focus(network, t);
                }
                let counts = t.nic_counts();
                graph.sync(t, &counts);
                graph.scene(t, &counts)
            };
            let expected = scene(&original);
            for field in [
                None,
                Some(vmctl_vis_core::Field::new("NICs", "999")),
                Some(vmctl_vis_core::Field::new("Managed NICs", "999")),
                Some(vmctl_vis_core::Field::new("Managed NICs", "unknown")),
            ] {
                let mut changed = original.clone();
                for node in &mut changed.nodes {
                    node.fields = field.iter().cloned().collect();
                }
                let actual = scene(&changed);
                assert_eq!(actual.presidents, expected.presidents);
                assert_eq!(actual.cards, expected.cards);
                assert_eq!(actual.bands, expected.bands);
                let groups = |s: &Scene| {
                    s.groups
                        .iter()
                        .map(|g| (g.label.clone(), g.members.clone(), g.bounds))
                        .collect::<Vec<_>>()
                };
                assert_eq!(groups(&actual), groups(&expected));
            }
        }
    }
}

#[test]
fn power_pairs_and_shared_devices_override_different_network_affiliations() {
    let mut t = grouped_topology();
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let positions = g.positions.clone();
    for host in ["one", "two", "three"] {
        let p = positions[&format!("vm:{host}")];
        let controller = positions[&format!("vm:{host}-control")];
        assert_eq!(p.x, controller.x);
        assert!(p.y < controller.y);
        for device in t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Device && e.from == format!("vm:{host}"))
        {
            assert!(
                positions[&device.to].y < controller.y,
                "device traffic must stay above the power controller"
            );
        }
    }
    let one = positions["vm:one"];
    let two = positions["vm:two"];
    assert_eq!(one.y, two.y);
    assert_eq!((one.x - two.x).abs(), 2.0 * layout::COLUMN);
    let shared = positions["device:shared"];
    assert!(shared.x > one.x.max(two.x));
    assert!(shared.y - one.y <= 2.0 * 170.0);
    let scene = g.scene(&t, &t.nic_counts());
    for (id, a) in &scene.cards {
        for (other, b) in &scene.cards {
            if id != other {
                assert!(!a.expand(12.0).intersects(*b), "{id} overlaps {other}");
            }
        }
    }
    // Layout identity cannot depend on manifest order or hash-map iteration.
    t.nodes.reverse();
    t.edges.reverse();
    g.reset();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, positions);
}

#[test]
fn top_row_uses_total_nic_count_and_keeps_order_after_drags_and_edits() {
    let mut t = grouped_topology();
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    // Repeated NICs outrank alphabetic IDs, as they do in the election.
    assert!(g.positions["vm:z-hub"].x < g.positions["vm:a-hub"].x);
    g.positions.get_mut("vm:z-hub").unwrap().x = 2000.0;
    g.positions.get_mut("vm:z-hub").unwrap().y = 500.0;
    g.sync(&t, &t.nic_counts());
    assert!(g.positions["vm:z-hub"].x < g.positions["vm:a-hub"].x);
    assert!(g.positions["vm:z-hub"].y < 0.0);
    let nic = t
        .edges
        .iter()
        .find(|e| e.kind == EdgeKind::Nic && e.from == "vm:a-hub")
        .unwrap()
        .clone();
    for i in 0..6 {
        let mut extra = nic.clone();
        extra.id = format!("extra-nic:{i}");
        t.edges.push(extra);
    }
    g.sync(&t, &t.nic_counts());
    assert!(g.positions["vm:a-hub"].x < g.positions["vm:z-hub"].x);
    let positions = g.positions.clone();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, positions);
}

#[test]
fn groups_without_networks_and_power_cycles_remain_finite_and_separate() {
    let mut t = grouped_topology();
    t.nodes.retain(|n| !layout::is_network(n.kind));
    t.edges.retain(|e| e.kind != EdgeKind::Nic);
    let mut cycle = t
        .edges
        .iter()
        .find(|e| e.kind == EdgeKind::Power)
        .unwrap()
        .clone();
    cycle.id = "cycle".into();
    std::mem::swap(&mut cycle.from, &mut cycle.to);
    t.edges.push(cycle);
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions.len(), t.nodes.len());
    let scene = g.scene(&t, &t.nic_counts());
    assert!(scene.bounds().is_finite());
    for (id, a) in &scene.cards {
        for (other, b) in &scene.cards {
            if id != other {
                assert!(!a.intersects(*b));
            }
        }
    }
}

fn assert_rack_boxes(scene: &Scene) {
    let mut seen = BTreeSet::new();
    for group in &scene.groups {
        assert!(scene.bounds().contains_rect(group.bounds));
        for id in &group.members {
            assert!(seen.insert(id), "{id} belongs to more than one group");
            assert!(group.bounds.contains_rect(scene.cards[id]));
        }
        for (id, card) in &scene.cards {
            if !group.members.contains(id) {
                assert!(
                    !group.bounds.intersects(*card),
                    "{} encloses unrelated {id}",
                    group.label
                );
            }
        }
    }
    for (i, a) in scene.groups.iter().enumerate() {
        for b in &scene.groups[i + 1..] {
            assert!(
                !a.bounds.intersects(b.bounds),
                "{} overlaps {}",
                a.label,
                b.label
            );
        }
    }
}

#[test]
fn rack_boxes_enclose_only_complete_power_and_device_components() {
    for t in [
        demo(),
        grouped_topology(),
        manifest::topology(
            &Document::from_upload(
                "nico.yaml",
                include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
            )
            .unwrap(),
        ),
    ] {
        let mut g = Graph::default();
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        assert_rack_boxes(&scene);
        for edge in t
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeKind::Power | EdgeKind::Device))
        {
            let group = scene
                .groups
                .iter()
                .find(|group| group.members.contains(&edge.from))
                .unwrap();
            assert!(
                group.members.contains(&edge.to),
                "{} leaves its group",
                edge.id
            );
        }
    }
}

#[test]
fn recursive_rack_groups_keep_multiple_hubs_inside_one_box_and_reflow_on_edits() {
    let mut t = grouped_topology();
    // A power chain joins a hub to a controller, whose target shares a device
    // with another host/controller pair. A second hub joins via that device.
    t.edges.push(Edge {
        id: "chain".into(),
        from: "vm:z-hub".into(),
        to: "vm:one-control".into(),
        kind: EdgeKind::Power,
        label: "power target".into(),
        fields: vec![],
    });
    t.edges.push(Edge {
        id: "bridge".into(),
        from: "vm:a-hub".into(),
        to: "device:shared".into(),
        kind: EdgeKind::Device,
        label: "port".into(),
        fields: vec![],
    });
    let mut cycle = t.edges.iter().find(|e| e.id == "chain").unwrap().clone();
    cycle.id = "cycle".into();
    std::mem::swap(&mut cycle.from, &mut cycle.to);
    t.edges.push(cycle);
    // An unrelated hub would sort between this rack's two hubs without the
    // indivisible-group constraint.
    let mut middle = t.node("vm:a-hub").unwrap().clone();
    middle.id = "vm:0-middle".into();
    middle.name = "middle".into();
    t.nodes.push(middle);
    let mut network = t.node("network:a").unwrap().clone();
    network.id = "network:c".into();
    network.name = "c".into();
    t.nodes.push(network);
    for i in 0..3 {
        t.edges.push(Edge {
            id: format!("middle-{i}"),
            from: "vm:0-middle".into(),
            to: "network:c".into(),
            kind: EdgeKind::Nic,
            label: format!("NIC {i}"),
            fields: vec![],
        });
    }
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_rack_boxes(&scene);
    assert!(g.positions["vm:a-hub"].x < g.positions["vm:0-middle"].x);
    let rack = scene
        .groups
        .iter()
        .find(|group| group.members.contains("vm:z-hub"))
        .unwrap();
    assert_eq!(
        rack.members,
        BTreeSet::from(
            [
                "vm:z-hub",
                "vm:a-hub",
                "vm:one",
                "vm:one-control",
                "vm:two",
                "vm:two-control",
                "device:shared"
            ]
            .map(str::to_owned)
        )
    );
    for id in ["vm:z-hub", "vm:a-hub"] {
        assert_eq!(g.positions[id].y, 0.0);
    }
    let before = g.positions.clone();
    g.move_rack_group(rack, &scene, vec2(15.0, 100.0));
    for id in &rack.members {
        assert_eq!(g.positions[id], before[id] + vec2(15.0, 0.0));
    }
    assert_eq!(g.positions["vm:three"], before["vm:three"]);
    g.sync(&t, &t.nic_counts());
    assert_rack_boxes(&g.scene(&t, &t.nic_counts()));
    // Editing only relationships (no node count change) must split the box.
    t.edges.retain(|e| e.id != "bridge");
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_rack_boxes(&scene);
    assert!(
        !scene
            .groups
            .iter()
            .any(|group| group.members.contains("vm:a-hub"))
    );
    t.nodes.reverse();
    t.edges.reverse();
    let before = g.positions.clone();
    g.reset();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, before);
}

#[test]
fn dragging_rack_header_moves_its_members_without_panning() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let t = demo();
        let mut g = Graph::default();
        g.set_network_layout(mode);
        let mut h = Harness::new();
        h.warm(&mut g, &t);
        let scene = g.scene(&t, &t.nic_counts());
        let group = &scene.groups[0];
        let point = h.point(&g, group.bounds.min + vec2(60.0, 13.0));
        let old = g.positions.clone();
        let pan = g.pan;
        h.frame(
            &mut g,
            &t,
            vec![
                egui::Event::PointerMoved(point),
                Harness::button(point, true),
            ],
        );
        h.frame(
            &mut g,
            &t,
            vec![egui::Event::PointerMoved(point + vec2(20.0, 30.0))],
        );
        h.frame(
            &mut g,
            &t,
            vec![Harness::button(point + vec2(20.0, 30.0), false)],
        );
        assert_eq!(g.pan, pan);
        for id in &group.members {
            assert!(g.positions[id].x > old[id].x);
            assert_eq!(g.positions[id].y, old[id].y);
        }
    }
}

#[test]
fn nico_racks_put_shared_devices_right_of_machines_and_management_below() {
    let t = manifest::topology(
        &Document::from_upload(
            "nico.yaml",
            include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
        )
        .unwrap(),
    );
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.groups.len(), 2);
    assert_rack_boxes(&scene);
    for group in &scene.groups {
        assert!(group.bounds.height() <= 300.0);
        assert!(group.bounds.width() <= 4.0 * layout::COLUMN);
    }
    for index in [1, 2] {
        let host = scene.cards[&format!("vm:nico-local-dpf-host-{index}")];
        let dpu = scene.cards[&format!("vm:nico-local-dpf-dpu-{index}")];
        assert_eq!(host.top(), dpu.top());
        let device = scene.cards[&format!("device:mlx5nic-{index}")];
        assert!(device.top() >= host.top());
        assert!(device.bottom() <= host.bottom());
        assert!(dpu.right() < device.left());
        assert!(host.right() < device.left());
        for edge in t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Device && e.to == format!("device:mlx5nic-{index}"))
        {
            let path = scene.attachment_path(&t, edge).unwrap();
            assert!(path.len() >= 2);
        }
        for name in ["host", "dpu"] {
            let target = scene.cards[&format!("vm:nico-local-dpf-{name}-{index}")];
            let bmc = scene.cards[&format!("vm:nico-local-dpf-{name}-bmc-{index}")];
            assert_eq!(target.center().x, bmc.center().x);
            assert!(bmc.top() > device.bottom());
        }
    }
}

#[test]
fn device_routes_avoid_cards_after_dragging_to_another_row() {
    let t = grouped_topology();
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let right = g.positions.values().map(|p| p.x).fold(0.0, f32::max) + 2.0 * layout::COLUMN;
    for y in [-128.0, 0.0, 240.0] {
        g.positions.insert("device:shared".into(), pos2(right, y));
        let scene = g.scene(&t, &t.nic_counts());
        for edge in t
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Device && e.to == "device:shared")
        {
            let path = scene.attachment_path(&t, edge).unwrap();
            assert!(scene.cards[&edge.from].contains(path[0]));
            assert!(scene.cards[&edge.to].contains(*path.last().unwrap()));
            for pair in path.windows(2) {
                assert!(pair[0].x == pair[1].x || pair[0].y == pair[1].y);
                for (id, card) in &scene.cards {
                    if id != &edge.from && id != &edge.to {
                        assert!(
                            !card.intersects(Rect::from_two_pos(pair[0], pair[1])),
                            "{} crosses {id} after dragging: {path:?}",
                            edge.id
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn device_traffic_has_clear_separate_routes_in_both_network_layouts() {
    let t = manifest::topology(
        &Document::from_upload(
            "nico.yaml",
            include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
        )
        .unwrap(),
    );
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut g = Graph::default();
        g.set_network_layout(mode);
        g.sync(&t, &t.nic_counts());
        let scene = g.scene(&t, &t.nic_counts());
        let paths: Vec<_> = t
            .edges
            .iter()
            .filter_map(|e| {
                if e.kind == EdgeKind::Nic {
                    scene.nic_path(e).map(|p| (e, p.to_vec()))
                } else if matches!(e.kind, EdgeKind::Device | EdgeKind::Power) {
                    scene.attachment_path(&t, e).map(|p| (e, p))
                } else {
                    None
                }
            })
            .collect();
        for (edge, path) in paths.iter().filter(|(e, _)| e.kind == EdgeKind::Device) {
            assert!(scene.cards[&edge.from].contains(path[0]));
            assert!(scene.cards[&edge.to].contains(*path.last().unwrap()));
            for segment in path.windows(2) {
                assert!(segment[0].x == segment[1].x || segment[0].y == segment[1].y);
                for (id, card) in &scene.cards {
                    if id != &edge.from && id != &edge.to {
                        assert!(
                            !card
                                .expand(8.0)
                                .intersects(Rect::from_two_pos(segment[0], segment[1])),
                            "{} obscured by {id}",
                            edge.id
                        );
                    }
                }
                for (other, other_path) in &paths {
                    if edge.id == other.id {
                        continue;
                    }
                    for peer in other_path.windows(2) {
                        let (a, b) = (
                            Rect::from_two_pos(segment[0], segment[1]),
                            Rect::from_two_pos(peer[0], peer[1]),
                        );
                        let horizontal = a.height() == 0.0
                            && b.height() == 0.0
                            && a.left().max(b.left()) < a.right().min(b.right())
                            && (a.top() - b.top()).abs() < 8.0;
                        let vertical = a.width() == 0.0
                            && b.width() == 0.0
                            && a.top().max(b.top()) < a.bottom().min(b.bottom())
                            && (a.left() - b.left()).abs() < 8.0;
                        assert!(
                            !horizontal && !vertical,
                            "{} merges with {}: {segment:?} / {peer:?}",
                            edge.id,
                            other.id
                        );
                    }
                }
            }
        }
        // Topology iteration order must not reshuffle the cables.
        let mut reversed = t.clone();
        reversed.nodes.reverse();
        reversed.edges.reverse();
        let reordered = g.scene(&reversed, &reversed.nic_counts());
        for (edge, path) in paths.iter().filter(|(e, _)| e.kind == EdgeKind::Device) {
            assert_eq!(reordered.attachment_path(&t, edge).as_ref(), Some(path));
        }
    }
}

#[test]
fn upstream_tier_uses_group_connectivity_instead_of_names_or_singleton_presidencies() {
    let mut t = manifest::topology(
        &Document::from_upload(
            "nico.yaml",
            include_bytes!("../../../../tests/fixtures/large-topology.yaml"),
        )
        .unwrap(),
    );
    let mapping: BTreeMap<_, _> = t
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, format!("node-{i:03}")))
        .collect();
    let tor = mapping["vm:nico-local-dpf-tor"].clone();
    let service = mapping["vm:nico-local-dpf-nico"].clone();
    for node in &mut t.nodes {
        node.id = mapping[&node.id].clone();
        node.name = node.id.clone();
    }
    for edge in &mut t.edges {
        edge.from = mapping[&edge.from].clone();
        edge.to = mapping[&edge.to].clone();
    }
    let presidents = layout::presidents(&t, &t.nic_counts());
    assert!(
        presidents.values().any(|id| id == &service),
        "singleton presidency remains valid"
    );
    assert_eq!(
        layout::upstream_nodes(&t, &presidents),
        BTreeSet::from([tor.clone(), service.clone()])
    );
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    for group in &scene.groups {
        assert!(scene.cards[&tor].bottom() < group.bounds.top());
        assert!(scene.cards[&service].bottom() < group.bounds.top());
        assert!(!group.bounds.contains(scene.cards[&service].center()));
    }
    assert_eq!(scene.cards[&service].top(), scene.cards[&tor].top());
    assert_rack_boxes(&scene);
}

#[test]
fn multiple_upstream_hubs_sort_by_nics_and_work_with_a_single_rack() {
    let mut t = grouped_topology();
    let keep = BTreeSet::from([
        "vm:z-hub",
        "vm:a-hub",
        "vm:one",
        "vm:one-control",
        "device:shared",
        "network:a",
        "network:b",
    ]);
    t.nodes.retain(|n| keep.contains(n.id.as_str()));
    t.edges
        .retain(|e| keep.contains(e.from.as_str()) && keep.contains(e.to.as_str()));
    let mut g = Graph::default();
    g.sync(&t, &t.nic_counts());
    let scene = g.scene(&t, &t.nic_counts());
    assert_eq!(scene.groups.len(), 1);
    assert_eq!(
        g.upstream_nodes,
        BTreeSet::from(["vm:a-hub".into(), "vm:z-hub".into()])
    );
    assert_eq!(g.positions["vm:z-hub"].y, g.positions["vm:a-hub"].y);
    assert!(g.positions["vm:z-hub"].x < g.positions["vm:a-hub"].x);
    assert!(scene.cards["vm:a-hub"].bottom() < scene.groups[0].bounds.top());
    let positions = g.positions.clone();
    t.nodes.reverse();
    t.edges.reverse();
    g.reset();
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.positions, positions);
    // A network membership edit removes the only grouped member on network b.
    // Its hub still leads a singleton network, but must leave the upstream tier.
    t.edges
        .retain(|e| !(e.kind == EdgeKind::Nic && e.from == "vm:one-control"));
    g.sync(&t, &t.nic_counts());
    assert_eq!(g.upstream_nodes, BTreeSet::from(["vm:z-hub".into()]));
    assert_eq!(g.positions["vm:a-hub"].y, 0.0);
    assert!(g.positions["vm:z-hub"].y < g.positions["vm:a-hub"].y);
    let scene = g.scene(&t, &t.nic_counts());
    assert_rack_boxes(&scene);
    g.set_visible(&ResourceId::new(ResourceKind::Device, "shared"), false);
    g.set_visible(&ResourceId::new(ResourceKind::Vm, "one-control"), false);
    let visible = g.visible_topology(&t);
    g.sync(&visible, &t.nic_counts());
    assert!(
        g.upstream_nodes.is_empty(),
        "no rack remains to justify an upstream tier"
    );
    assert_eq!(g.positions["vm:z-hub"].y, 0.0);
}

#[test]
fn single_host_devices_stack_to_the_right_with_short_connections() {
    for count in [1, 2, 3, 8] {
        let mut source = String::from("version: '0.6'\ndevices:\n");
        for i in 0..count {
            source.push_str(&format!("  board-{i}: {{image: device}}\n"));
        }
        source.push_str("vms:\n  host:\n    image: base\n    devices:\n");
        for i in 0..count {
            source.push_str(&format!("      port-{i}: {{source: board-{i}, port: p}}\n"));
        }
        let t = manifest::topology(&Document::from_upload("row.yaml", source.as_bytes()).unwrap());
        for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
            let mut g = Graph::default();
            g.set_network_layout(mode);
            g.sync(&t, &t.nic_counts());
            // Both restored layouts and cached updates must repair displaced devices.
            for cached in [false, true] {
                g.positions.insert("vm:host".into(), pos2(125.0, 245.0));
                for i in 0..count {
                    g.positions
                        .insert(format!("device:board-{i}"), pos2(-900.0, 800.0));
                }
                if !cached {
                    g.sync_cache = None;
                }
                g.sync(&t, &t.nic_counts());
                let scene = g.scene(&t, &t.nic_counts());
                let host = scene.cards["vm:host"];
                for i in 0..count {
                    let device = scene.cards[&format!("device:board-{i}")];
                    assert!(host.right() < device.left());
                    assert!(device.top() >= host.top());
                    assert!(device.bottom() <= host.bottom());
                }
            }
            let scene = g.scene(&t, &t.nic_counts());
            let host = scene.cards["vm:host"];
            let mut previous: Option<Rect> = None;
            for i in 0..count {
                let id = format!("device:board-{i}");
                let device = scene.cards[&id];
                assert!(host.right() < device.left());
                assert!(device.top() >= host.top());
                assert!(device.bottom() <= host.bottom());
                if let Some(previous) = previous {
                    assert_eq!(previous.left(), device.left());
                    assert!(previous.bottom() < device.top());
                }
                let edge = t
                    .edges
                    .iter()
                    .find(|e| e.kind == EdgeKind::Device && e.to == id)
                    .unwrap();
                let path = scene.attachment_path(&t, edge).unwrap();
                assert_eq!(path.len(), 2);
                assert_eq!(path[0].y, path[1].y);
                assert_eq!(path[0].x, host.right());
                assert_eq!(path[1].x, device.left());
                assert!(path[1].x - path[0].x <= 50.0);
                previous = Some(device);
            }
            assert_rack_boxes(&scene);
        }
    }
}

#[test]
fn shared_devices_follow_the_rightmost_host_after_restore_and_drag() {
    let t = manifest::topology(&Document::from_upload("shared.yaml", b"version: '0.6'\ndevices:\n  board: {image: device}\nvms:\n  one:\n    image: base\n    devices:\n      port: {source: board, port: a}\n  two:\n    image: base\n    devices:\n      port: {source: board, port: b}\n").unwrap());
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        graph.sync(&t, &t.nic_counts());
        for cached in [false, true] {
            for host in ["vm:one", "vm:two"] {
                graph.positions.get_mut(host).unwrap().x += 2000.0;
                graph
                    .positions
                    .insert("device:board".into(), pos2(-900.0, -900.0));
                if !cached {
                    graph.sync_cache = None;
                }
                graph.sync(&t, &t.nic_counts());
                let scene = graph.scene(&t, &t.nic_counts());
                for owner in ["vm:one", "vm:two"] {
                    assert!(scene.cards["device:board"].left() > scene.cards[owner].right());
                }
            }
        }
    }
}
