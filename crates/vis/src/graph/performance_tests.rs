// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use vmctl_viz_core::{Document, ResourceKind, manifest};

fn topology() -> Topology {
    manifest::topology(
        &Document::from_upload(
            "cache.yaml",
            br#"
version: '0.6'
name: cache
networks:
  lan: {}
  spare: {}
vms:
  a: {image: fixture, nics: [{network: lan}, {network: spare}]}
  b: {image: fixture, nics: [{network: lan}]}
  bmc: {image: fixture, power_target: b}
"#,
        )
        .unwrap(),
    )
}

#[test]
fn camera_and_selection_frames_reuse_layout_and_scene() {
    let t = topology();
    let counts = t.nic_counts();
    let mut graph = Graph::default();
    graph.sync(&t, &counts);
    let snapshot = Arc::clone(graph.sync_cache.as_ref().unwrap());
    let scene = graph.scene(&t, &counts);
    for frame in 0..10 {
        graph.pan += vec2(12.0, -3.0);
        graph.zoom += 0.05;
        graph.selected = Some(if frame % 2 == 0 { "vm:a" } else { "vm:b" }.into());
        graph.sync(&t, &counts);
        assert!(Arc::ptr_eq(&snapshot, graph.sync_cache.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&scene, &graph.scene(&t, &counts)));
    }
    graph.selected = Some("missing".into());
    graph.sync(&t, &counts);
    assert!(graph.selected.is_none());
}

#[test]
fn dim_focus_changes_reuse_geometry_when_network_visibility_is_fixed() {
    let source = Arc::new(topology());
    let counts = source.nic_counts();
    for (layout, show_all) in [
        (NetworkLayout::Compact, false),
        (NetworkLayout::Buses, true),
    ] {
        let mut graph = Graph::default();
        graph.set_network_layout(layout);
        graph.set_show_all_networks(show_all);
        let visible = graph.cached_visible_topology_shared(&source);
        graph.sync(&visible, &counts);
        let scene = graph.scene(&visible, &counts);

        graph.select_names("^a$", OtherNodes::Dim, false);
        let visible = graph.cached_visible_topology_shared(&source);
        graph.sync(&visible, &counts);
        assert!(Arc::ptr_eq(&scene, &graph.scene(&visible, &counts)));
        assert!(graph.node_active("vm:a", &visible));
        assert!(!graph.node_active("vm:b", &visible));

        graph
            .select_resources(
                &[ResourceId::new(ResourceKind::Vm, "b")],
                OtherNodes::Dim,
                true,
                &source,
            )
            .unwrap();
        let visible = graph.cached_visible_topology_shared(&source);
        graph.sync(&visible, &counts);
        assert!(Arc::ptr_eq(&scene, &graph.scene(&visible, &counts)));
        assert!(graph.node_active("vm:a", &visible));
        assert!(!graph.node_active("vm:b", &visible));

        graph.clear_focus_set();
        let visible = graph.cached_visible_topology_shared(&source);
        graph.sync(&visible, &counts);
        assert!(Arc::ptr_eq(&scene, &graph.scene(&visible, &counts)));
        assert!(!graph.node_active("vm:a", &visible));

        // Hide still changes the projected topology and must rebuild geometry.
        graph.select_names("^a$", OtherNodes::Hide, false);
        let visible = graph.cached_visible_topology_shared(&source);
        graph.sync(&visible, &counts);
        let isolated = graph.scene(&visible, &counts);
        assert!(!Arc::ptr_eq(&scene, &isolated));
        assert!(isolated.cards.contains_key("vm:a"));
        assert!(!isolated.cards.contains_key("vm:b"));
    }
}

#[test]
fn dim_focus_rebuilds_bus_geometry_when_it_reveals_a_network() {
    let source = Arc::new(topology());
    let counts = source.nic_counts();
    let mut graph = Graph::default();
    graph.set_network_layout(NetworkLayout::Buses);
    let visible = graph.cached_visible_topology_shared(&source);
    graph.sync(&visible, &counts);
    let original = graph.scene(&visible, &counts);
    assert!(original.rect("network:spare").is_none());

    graph.select_names("^spare$", OtherNodes::Dim, false);
    let visible = graph.cached_visible_topology_shared(&source);
    graph.sync(&visible, &counts);
    let revealed = graph.scene(&visible, &counts);
    assert!(!Arc::ptr_eq(&original, &revealed));
    assert!(revealed.cards.contains_key("network:spare"));
    assert_eq!(revealed.network_owners["network:spare"], "vm:a");

    graph.select_names("^spare$", OtherNodes::Dim, true);
    let visible = graph.cached_visible_topology_shared(&source);
    graph.sync(&visible, &counts);
    let inverse = graph.scene(&visible, &counts);
    assert!(!Arc::ptr_eq(&revealed, &inverse));
    assert!(inverse.rect("network:spare").is_none());
    assert!(graph.node_active("vm:a", &visible));
    assert!(!graph.node_active("network:spare", &visible));
}

#[test]
fn overview_constraint_cache_reuses_moves_and_invalidates_for_input_mutations() {
    fn compare_with_full_sync(graph: &mut Graph, t: &Topology, counts: &BTreeMap<String, usize>) {
        let mut full = graph.clone();
        full.sync_cache = None;
        graph.sync(t, counts);
        full.sync(t, counts);
        assert_eq!(graph.positions, full.positions);
        assert_eq!(graph.focus_positions, full.focus_positions);
        assert_eq!(graph.rack_memberships, full.rack_memberships);
        assert_eq!(graph.upstream_nodes, full.upstream_nodes);
    }

    let mut t = topology();
    let mut counts = t.nic_counts();
    let mut graph = Graph::default();
    compare_with_full_sync(&mut graph, &t, &counts);
    let original = Arc::clone(&graph.sync_cache.as_ref().unwrap().overview_constraints);
    graph.positions.get_mut("vm:bmc").unwrap().x += 17.375;
    compare_with_full_sync(&mut graph, &t, &counts);
    assert!(Arc::ptr_eq(
        &original,
        &graph.sync_cache.as_ref().unwrap().overview_constraints
    ));

    for mutation in 0..5 {
        let previous = Arc::clone(&graph.sync_cache.as_ref().unwrap().overview_constraints);
        match mutation {
            0 => {
                // Same allocation and vector sizes must still invalidate.
                t.nodes[0].name.push_str("-renamed");
            }
            1 => {
                t.edges
                    .iter_mut()
                    .find(|edge| edge.kind == EdgeKind::Nic && edge.from == "vm:b")
                    .unwrap()
                    .to = "network:spare".into();
            }
            2 => {
                counts.insert("vm:b".into(), 100);
            }
            3 => {
                t.nodes.retain(|node| node.id != "vm:b");
                t.edges
                    .retain(|edge| edge.from != "vm:b" && edge.to != "vm:b");
                counts = t.nic_counts();
            }
            4 => graph.set_group_columns(2),
            _ => unreachable!(),
        }
        compare_with_full_sync(&mut graph, &t, &counts);
        assert!(!Arc::ptr_eq(
            &previous,
            &graph.sync_cache.as_ref().unwrap().overview_constraints
        ));
    }
}

#[test]
fn shared_visible_topology_retains_immutable_source_and_tracks_copy_on_write_edits() {
    let mut source = Arc::new(topology());
    let graph = Graph::default();
    let visible = graph.cached_visible_topology_shared(&source);
    assert!(Arc::ptr_eq(&source, &visible));
    assert!(Arc::ptr_eq(
        &visible,
        &graph.cached_visible_topology_shared(&source)
    ));
    Arc::make_mut(&mut source).nodes[0].name.push_str("-edited");
    let changed = graph.cached_visible_topology_shared(&source);
    assert!(Arc::ptr_eq(&source, &changed));
    assert!(!Arc::ptr_eq(&visible, &changed));
    assert_ne!(visible.nodes[0].name, changed.nodes[0].name);
}

#[test]
fn edge_visibility_cache_tracks_controls_projection_and_missing_endpoints() {
    let mut t = topology();
    for (index, (from, to)) in [("absent", "vm:a"), ("vm:b", "absent")]
        .into_iter()
        .enumerate()
    {
        let mut edge = t.edges[0].clone();
        edge.id = format!("missing-{index}");
        edge.kind = EdgeKind::Dependency;
        edge.from = from.into();
        edge.to = to.into();
        t.edges.push(edge);
    }
    let counts = t.nic_counts();
    for layout in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut graph = Graph::default();
        graph.set_network_layout(layout);
        graph.sync(&t, &counts);
        let scene = graph.scene(&t, &counts);
        let flags = |graph: &Graph| {
            let cache = graph.scene_cache.borrow();
            let flags = cache.as_ref().unwrap().edge_visibility(graph);
            let expected: Vec<_> = t
                .edges
                .iter()
                .map(|edge| graph.scene_edge_visible(edge, &t, &scene))
                .collect();
            assert_eq!(flags.as_ref(), expected);
            assert!(!flags[flags.len() - 1]);
            assert!(!flags[flags.len() - 2]);
            flags
        };
        let original = flags(&graph);
        graph.pan.x += 10.0;
        graph.selected = Some("vm:b".into());
        assert!(Arc::ptr_eq(&original, &flags(&graph)));
        for node in &t.nodes {
            for id in &node.resources {
                graph.set_links_visible(id, false);
                let hidden = flags(&graph);
                assert!(!Arc::ptr_eq(&original, &hidden));
                assert!(Arc::ptr_eq(&scene, &graph.scene(&t, &counts)));
                graph.set_links_visible(id, true);
                assert_eq!(flags(&graph).as_ref(), original.as_ref());
            }
        }
        graph.show_dependencies = true;
        let dependencies = flags(&graph);
        assert!(!Arc::ptr_eq(&original, &dependencies));
        assert!(Arc::ptr_eq(&dependencies, &flags(&graph)));
    }
}

#[test]
fn scene_cache_tracks_positions_focus_layout_offsets_and_full_nic_counts() {
    let t = topology();
    let mut counts = t.nic_counts();
    let mut graph = Graph::default();
    graph.sync(&t, &counts);
    let mut previous = graph.scene(&t, &counts);
    graph.positions.get_mut("vm:b").unwrap().x += 17.0;
    let moved = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&previous, &moved));
    assert_eq!(
        moved.cards["vm:b"].left() - previous.cards["vm:b"].left(),
        17.0
    );
    previous = moved;

    graph.focus("network:lan", &t);
    graph.sync(&t, &counts);
    let focused = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&previous, &focused));
    assert!(focused.bands.contains_key("network:lan"));
    graph.move_network("network:lan", vec2(11.0, 13.0));
    assert!(!Arc::ptr_eq(&focused, &graph.scene(&t, &counts)));
    graph.overview();
    graph.set_network_layout(NetworkLayout::Buses);
    graph.sync(&t, &counts);
    previous = graph.scene(&t, &counts);
    graph.set_show_all_networks(true);
    let show_all = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&previous, &show_all));
    graph.move_network("network:lan", vec2(0.0, 29.0));
    let moved_bus = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&show_all, &moved_bus));
    assert_eq!(
        moved_bus.bands["network:lan"].top() - show_all.bands["network:lan"].top(),
        29.0
    );

    counts.insert("vm:b".into(), 10);
    graph.sync(&t, &counts);
    let changed_counts = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&moved_bus, &changed_counts));
    graph.reset();
    graph.sync(&t, &counts);
    assert!(!Arc::ptr_eq(&changed_counts, &graph.scene(&t, &counts)));
}

#[test]
fn group_column_changes_reflow_and_invalidate_caches_and_persist() {
    #[derive(Default)]
    struct Storage(BTreeMap<String, String>);
    impl eframe::Storage for Storage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }
    let t = topology();
    let counts = t.nic_counts();
    let mut graph = Graph::default();
    assert_eq!(graph.group_columns, 3);
    graph.sync(&t, &counts);
    let original = graph.scene(&t, &counts);
    graph.fit = false;
    graph.set_group_columns(2);
    assert!(graph.positions.is_empty());
    assert!(graph.fit);
    graph.sync(&t, &counts);
    let changed = graph.scene(&t, &counts);
    assert!(!Arc::ptr_eq(&original, &changed));
    graph.set_group_columns(2);
    graph.sync(&t, &counts);
    assert!(Arc::ptr_eq(&changed, &graph.scene(&t, &counts)));
    let mut storage = Storage::default();
    graph.save_preferences(&mut storage);
    assert_eq!(Graph::restore(Some(&storage)).group_columns, 2);
    graph.clear_document();
    assert_eq!(graph.group_columns, 2);
    graph.set_group_columns(99);
    assert_eq!(graph.group_columns, 12);
    graph.set_group_columns(0);
    assert_eq!(graph.group_columns, 1);
}

#[test]
fn same_size_topology_edits_and_visibility_invalidate_snapshots() {
    let mut t = topology();
    let counts = t.nic_counts();
    let mut graph = Graph::default();
    let visible = graph.cached_visible_topology(&t);
    assert!(Arc::ptr_eq(&visible, &graph.cached_visible_topology(&t)));
    graph.sync(&visible, &counts);
    let scene = graph.scene(&visible, &counts);

    // Equal lengths and stable allocations must not hide field or edge edits.
    t.nodes[0].name.push_str("-edited");
    t.nodes[0]
        .fields
        .push(vmctl_viz_core::Field::new("State", "Changed"));
    let changed = graph.cached_visible_topology(&t);
    assert!(!Arc::ptr_eq(&visible, &changed));
    assert_eq!(changed.nodes[0].name, t.nodes[0].name);
    graph.sync(&changed, &counts);
    assert!(!Arc::ptr_eq(&scene, &graph.scene(&changed, &counts)));

    let first = graph.scene(&changed, &counts);
    t.edges
        .iter_mut()
        .find(|edge| edge.kind == EdgeKind::Nic && edge.from == "vm:b")
        .unwrap()
        .to = "network:spare".into();
    graph.sync(&t, &counts);
    assert!(!Arc::ptr_eq(&first, &graph.scene(&t, &counts)));

    let vm = ResourceId::new(ResourceKind::Vm, "b");
    graph.set_visible(&vm, false);
    let hidden = graph.cached_visible_topology(&t);
    assert!(hidden.node("vm:b").is_none());
    graph.sync(&hidden, &counts);
    assert!(!graph.scene(&hidden, &counts).cards.contains_key("vm:b"));
    graph.set_visible(&vm, true);
    assert!(graph.cached_visible_topology(&t).node("vm:b").is_some());
    graph
        .select_resources(&[vm], OtherNodes::Hide, false, &t)
        .unwrap();
    assert_eq!(graph.cached_visible_topology(&t).nodes.len(), 1);
    graph.clear_focus_set();
    assert_eq!(graph.cached_visible_topology(&t).nodes.len(), t.nodes.len());
}

#[test]
fn indexed_lookup_remains_correct_after_unannounced_vector_edits() {
    let mut t = topology();
    let counts = t.nic_counts();
    let mut graph = Graph::default();
    graph.sync(&t, &counts);
    graph.scene(&t, &counts);
    let lookups = Arc::clone(graph.scene_cache.borrow().as_ref().unwrap().lookups());
    t.nodes.reverse();
    t.edges.reverse();
    for node in &t.nodes {
        assert_eq!(graph.indexed_node(&t, &node.id), Some(node));
    }
    for edge in &t.edges {
        assert_eq!(lookups.edge(&t, &edge.id), Some(edge));
    }
    t.nodes.retain(|node| node.id != "vm:b");
    assert!(graph.indexed_node(&t, "vm:b").is_none());
    assert!(graph.indexed_node(&t, "never-present").is_none());
}

#[test]
fn subpixel_labels_do_not_format_or_rasterize_text() {
    struct Unreadable;
    impl std::fmt::Display for Unreadable {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            panic!("subpixel labels must be culled before formatting");
        }
    }
    let ctx = egui::Context::default();
    for pixels_per_point in [1.0, 2.0] {
        ctx.set_pixels_per_point(pixels_per_point);
        for physical_size in [vec2(1.9, 40.0), vec2(100.0, 1.9)] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let clip = Rect::from_min_size(
                    pos2(20.0, 20.0),
                    physical_size / ui.painter().pixels_per_point(),
                );
                View {
                    zoom: 0.001,
                    center: Pos2::ZERO,
                }
                .text(
                    ui.painter(),
                    clip,
                    clip.center(),
                    Align2::CENTER_CENTER,
                    Unreadable,
                    FontId::proportional(9.0),
                    Color32::WHITE,
                );
            });
            assert!(
                !output
                    .shapes
                    .iter()
                    .any(|shape| matches!(shape.shape, egui::Shape::Text(_)))
            );
            output.textures_delta.clear();
        }
    }
}

#[test]
fn wheel_zoom_from_large_topology_fit_does_not_jump_to_eight_percent() {
    let t = topology();
    let counts = t.nic_counts();
    let ctx = egui::Context::default();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let mut graph = Graph {
        fit: false,
        zoom: 0.004,
        ..Default::default()
    };
    for (frame, events) in [
        vec![egui::Event::PointerMoved(viewport.center())],
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 5.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }],
    ]
    .into_iter()
    .enumerate()
    {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                time: Some((frame + 1) as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                graph.show(ui, &t, &counts, "");
            },
        );
        output.textures_delta.clear();
    }
    assert!(graph.zoom > 0.004, "wheel should zoom in");
    assert!(
        graph.zoom < 0.008,
        "small wheel input must preserve the fitted scale"
    );
}

#[test]
fn active_card_drag_continues_after_card_leaves_viewport() {
    let document = Document::from_upload(
        "drag.yaml",
        br#"
version: '0.6'
name: drag
vms:
  only: {image: fixture}
"#,
    )
    .unwrap();
    let t = manifest::topology(&document);
    let counts = t.nic_counts();
    let ctx = egui::Context::default();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let mut graph = Graph::default();
    graph.sync(&t, &counts);
    graph.fit = false;
    graph.pan = -graph.scene(&t, &counts).cards["vm:only"].center().to_vec2();
    let pan = graph.pan;
    let mut time = 0.0;
    let mut frame = |graph: &mut Graph, events| {
        time += 1.0 / 60.0;
        let mut canvas = Rect::NOTHING;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                canvas = ui.available_rect_before_wrap();
                graph.show(ui, &t, &counts, "");
            },
        );
        output.textures_delta.clear();
        canvas
    };
    let canvas = frame(&mut graph, vec![]);
    let point = canvas.center();
    frame(
        &mut graph,
        vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame(
        &mut graph,
        vec![egui::Event::PointerMoved(point + vec2(10.0, 0.0))],
    );
    frame(
        &mut graph,
        vec![egui::Event::PointerMoved(point + vec2(800.0, 0.0))],
    );
    let outside = graph.positions["vm:only"];
    assert!(
        !canvas.intersects(
            View {
                zoom: graph.zoom,
                center: canvas.center() + graph.pan
            }
            .rect(layout::card(outside))
        )
    );
    frame(
        &mut graph,
        vec![egui::Event::PointerMoved(point + vec2(825.0, 0.0))],
    );
    assert_eq!(graph.positions["vm:only"].x, outside.x + 25.0);
    assert_eq!(graph.pan, pan);
    assert_eq!(graph.selected.as_deref(), Some("vm:only"));
}

/// CPU graph preparation, interaction, painting and tessellation for an explicit
/// local fixture. This loads YAML only; no backend or VM lifecycle is involved.
#[test]
#[ignore]
fn profile_stack_navigation() {
    use std::time::Instant;
    #[cfg(feature = "profile")]
    let _capture = crate::performance::native_capture().unwrap();
    let path = std::env::var("VMCTL_VIZ_PROFILE_STACK")
        .expect("Set VMCTL_VIZ_PROFILE_STACK to a local YAML fixture");
    let frames = std::env::var("VMCTL_VIZ_PROFILE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(2, 240);
    let started = Instant::now();
    let document = Document::load(std::path::Path::new(&path)).unwrap();
    let topology = manifest::topology(&document);
    let parse_and_topology_ms = started.elapsed().as_secs_f64() * 1000.0;
    let counts = topology.nic_counts();
    let ctx = egui::Context::default();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
    let mut graph = Graph::default();
    let mut elapsed_time = 0.0;
    let mut frame = |graph: &mut Graph| {
        profiling::scope!("benchmark.navigation_frame");
        elapsed_time += 1.0 / 60.0;
        let started = Instant::now();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                time: Some(elapsed_time),
                ..Default::default()
            },
            |ui| {
                let visible = graph.cached_visible_topology(&topology);
                graph.controls(ui, &visible, &counts);
                graph.show(ui, &visible, &counts, "");
            },
        );
        let paint_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        {
            profiling::scope!("benchmark.tessellation");
            std::hint::black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
        }
        output.textures_delta.clear();
        let tessellation_ms = started.elapsed().as_secs_f64() * 1000.0;
        profiling::finish_frame!();
        (paint_ms, tessellation_ms)
    };
    let initial = frame(&mut graph);
    let machine = topology
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Machine)
        .map(|node| node.id.clone())
        .expect("navigation fixture must contain a machine");
    let mut phases = Vec::new();
    for phase in ["pan-fit", "zoom", "pan-zoomed", "pan-selected"] {
        profiling::scope!("benchmark.phase", phase);
        if phase == "pan-zoomed" {
            graph.zoom = 0.5;
            let anchor = graph.scene(&topology, &counts).cards[&machine].center();
            graph.pan = -anchor.to_vec2() * graph.zoom;
        }
        if phase == "pan-selected" {
            graph.selected = Some(machine.clone());
        }
        let mut samples = Vec::new();
        for _ in 0..frames {
            if phase == "zoom" {
                graph.zoom *= 1.08;
            } else {
                graph.pan.x += 4.0;
            }
            let (paint_ms, tessellation_ms) = frame(&mut graph);
            samples.push(serde_json::json!({
                "paint_ms": paint_ms,
                "tessellation_ms": tessellation_ms,
                "total_ms": paint_ms + tessellation_ms,
            }));
        }
        phases.push(serde_json::json!({"phase": phase, "frames": samples}));
    }
    println!(
        "{}",
        serde_json::json!({
            "nodes": topology.nodes.len(), "edges": topology.edges.len(),
            "parse_and_topology_ms": parse_and_topology_ms,
            "initial_paint_ms": initial.0, "initial_tessellation_ms": initial.1,
            "phases": phases,
        })
    );
}
