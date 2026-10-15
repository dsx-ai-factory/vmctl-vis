use super::*;
use vmctl_viz_core::{Document, ResourceId, ResourceKind, manifest, schema};

fn demo() -> Topology {
    manifest::topology(&vmctl_viz_core::demo().unwrap())
}

/// CPU-only benchmark for the shared native/Wasm graph code. No GPU required.
/// Run with `cargo test -p vmctl-viz-vis profile_nico_navigation -- --ignored --nocapture`.
#[test]
#[ignore]
fn profile_nico_navigation() {
    #[cfg(feature = "profile")]
    let _capture = crate::performance::native_capture().unwrap();
    use std::time::Instant;
    let doc = Document::from_upload(
        "nico-dpf.yaml",
        include_bytes!("../../../../examples/nico-fabric/nico-dpf.yaml"),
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
                    g.controls(ui, &t);
                    g.show(ui, &t, "");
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
            graph.show(ui, &t, "");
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
fn overview_places_each_resource_once_and_networks_below_cards() {
    let t = demo();
    let mut g = Graph::default();
    g.sync(&t);
    let scene = g.scene(&t);
    assert_eq!(scene.cards.len() + scene.bands.len(), t.nodes.len());
    let bottom = scene
        .cards
        .values()
        .map(Rect::bottom)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(scene.bands.values().all(|r| r.top() > bottom));
    for (id, a) in &scene.cards {
        assert!(!is_network(t.node(id).unwrap().kind));
        for (other, b) in &scene.cards {
            if id != other {
                assert!(!a.intersects(*b));
            }
        }
    }
    for e in t.edges.iter().filter(|e| e.kind == EdgeKind::Nic) {
        let points = scene.nic_path(e).unwrap();
        assert!(scene.bands[&e.to].contains(points[3]));
        assert!(points[3].y > points[0].y);
        for pair in points.windows(2) {
            assert!(pair[0].x == pair[1].x || pair[0].y == pair[1].y);
        }
        for (id, card) in &scene.cards {
            if id != &e.from {
                let drop = Rect::from_two_pos(points[2], points[3]).expand(0.1);
                assert!(
                    !card.intersects(drop),
                    "NIC route crosses unrelated card {id}"
                );
            }
        }
    }
}

#[test]
fn additions_do_not_overlap_or_move_existing_nodes() {
    let mut doc = vmctl_viz_core::demo().unwrap();
    let mut g = Graph::default();
    g.sync(&manifest::topology(&doc));
    let before = g.positions.clone();
    for _ in 0..4 {
        doc.create(ResourceKind::Vm).unwrap();
    }
    let t = manifest::topology(&doc);
    g.sync(&t);
    for (id, p) in before {
        assert_eq!(g.positions[&id], p);
    }
    let scene = g.scene(&t);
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
    g.sync(&t);
    let scene = g.scene(&t);
    assert_eq!(scene.bands.len(), 3);
    assert_eq!(scene.cards.len(), 4);
    let paths: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Nic && e.to == "network:admin" && e.from == "vm:a")
        .map(|e| scene.nic_path(e).unwrap())
        .collect();
    assert_eq!(paths.len(), 2);
    assert_ne!(paths[0][3], paths[1][3]);
    g.focus("network:admin", &t);
    g.sync(&t);
    let scene = g.scene(&t);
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
    g.sync(&t);
    let scene = g.scene(&t);
    assert!(scene.cards.is_empty());
    assert!(scene.bounds().is_finite());
}

#[test]
fn auxiliary_connections_do_not_cross_unrelated_cards() {
    let t = demo();
    let mut g = Graph::default();
    g.sync(&t);
    let scene = g.scene(&t);
    for e in t.edges.iter().filter(|e| e.kind != EdgeKind::Nic) {
        let path = scene.attachment_path(&t, e).unwrap();
        for points in path.windows(2) {
            assert!(points[0].x == points[1].x || points[0].y == points[1].y);
            let segment = Rect::from_two_pos(points[0], points[1]).expand(0.1);
            for (id, card) in &scene.cards {
                if id != &e.from && id != &e.to {
                    assert!(!segment.intersects(*card), "{} crosses {id}", e.id);
                }
            }
        }
    }
}

#[test]
fn stacked_machines_do_not_share_nic_tracks() {
    let t = demo();
    let mut g = Graph::default();
    g.sync(&t);
    let scene = g.scene(&t);
    let nics: Vec<_> = t.edges.iter().filter(|e| e.kind == EdgeKind::Nic).collect();
    for (i, a) in nics.iter().enumerate() {
        for b in &nics[i + 1..] {
            assert_ne!(
                scene.nic_path(a).unwrap()[3].x,
                scene.nic_path(b).unwrap()[3].x
            );
        }
    }
}

#[test]
fn dense_nic_fan_follows_destinations_without_crossing_itself() {
    let mut config = schema::StackConfig::default();
    for i in 0..33 {
        config
            .networks
            .insert(format!("uplink-{i:02}"), Default::default());
    }
    config.vms.insert(
        "tor".into(),
        schema::VmConfig {
            // Deliberately scramble declaration order relative to destination order.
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
    g.sync(&t);
    let scene = g.scene(&t);
    let mut paths: Vec<_> = t.edges.iter().map(|e| scene.nic_path(e).unwrap()).collect();
    paths.sort_by(|a, b| a[3].y.total_cmp(&b[3].y));
    for pair in paths.windows(2) {
        assert!(
            pair[0][0].x < pair[1][0].x,
            "exit points must follow destination order"
        );
        assert!(
            pair[0][3].x < pair[1][3].x,
            "lanes must follow destination order"
        );
    }
    // The horizontal elbow of one link must not cross another link's vertical legs.
    for (i, a) in paths.iter().enumerate() {
        for (j, b) in paths.iter().enumerate() {
            if i == j {
                continue;
            }
            for leg in [[b[0], b[1]], [b[2], b[3]]] {
                let crosses = leg[0].x > a[1].x
                    && leg[0].x < a[2].x
                    && a[1].y > leg[0].y.min(leg[1].y)
                    && a[1].y < leg[0].y.max(leg[1].y);
                assert!(!crosses, "links {i} and {j} cross within the fan");
            }
        }
    }
    assert_eq!(doc.config, before);
    assert_eq!(t.edges[1].label, "NIC 1");
    assert_eq!(t.edges[1].to, "network:uplink-07");
}

#[test]
fn column_nic_order_tracks_moved_destinations_and_keeps_parallel_links_distinct() {
    let t = manifest::topology(&fixture());
    let mut g = Graph::default();
    g.sync(&t);
    // Multiple machines share a routing gutter, including two NICs on one network.
    for (i, name) in ["a", "b", "z"].into_iter().enumerate() {
        g.positions
            .insert(format!("vm:{name}"), pos2(0.0, i as f32 * 170.0));
    }
    let before = g.scene(&t);
    let edge = t.edges.iter().find(|e| e.id == "nic:a:2").unwrap();
    let old = before.nic_path(edge).unwrap();
    let top = g.positions["network:admin"].y;
    g.positions.get_mut("network:fabric").unwrap().y = top - 80.0;
    let scene = g.scene(&t);
    let moved = scene.nic_path(edge).unwrap();
    assert!(moved[0].x < old[0].x);
    assert!(moved[3].x < old[3].x);
    let mut paths: Vec<_> = t.edges.iter().map(|e| scene.nic_path(e).unwrap()).collect();
    paths.sort_by(|a, b| a[3].x.total_cmp(&b[3].x));
    for pair in paths.windows(2) {
        assert!(
            pair[0][3].x < pair[1][3].x,
            "parallel links need separate lanes"
        );
        assert!(
            pair[0][3].y <= pair[1][3].y,
            "lanes must follow moved destinations"
        );
    }
    // Stable sorting preserves NIC order when destinations coincide.
    let first = scene.nic_path(&t.edges[0]).unwrap();
    let second = scene.nic_path(&t.edges[1]).unwrap();
    assert!(first[0].x < second[0].x);
}

#[test]
fn adding_resources_keeps_cards_above_existing_network_bands() {
    let mut doc = fixture();
    let mut g = Graph::default();
    g.sync(&manifest::topology(&doc));
    let before = g.positions.clone();
    for _ in 0..12 {
        doc.create(ResourceKind::Vm).unwrap();
    }
    for _ in 0..5 {
        doc.create(ResourceKind::Volume).unwrap();
    }
    let t = manifest::topology(&doc);
    g.sync(&t);
    let scene = g.scene(&t);
    for (id, p) in before {
        assert_eq!(g.positions[&id], p);
    }
    for card in scene.cards.values() {
        assert!(scene.bands.values().all(|band| card.bottom() < band.top()));
    }
}

#[test]
fn growing_a_focused_members_nic_list_keeps_other_cards_and_ports_visible() {
    let mut doc = vmctl_viz_core::demo().unwrap();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t);
    g.focus("network:admin", &t);
    g.sync(&t);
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
    g.sync(&t);
    let scene = g.scene(&t);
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
    let doc = fixture();
    let before = doc.config.clone();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t);
    g.zoom = 0.7;
    g.pan = vec2(24.0, -9.0);
    let overview = g.positions.clone();
    g.focus("network:admin", &t);
    g.sync(&t);
    let positions = g.focus_positions.clone();
    g.move_network("network:admin", vec2(71.0, 39.0));
    for (id, p) in positions {
        assert_eq!(g.focus_positions[&id], p + vec2(71.0, 39.0));
    }
    g.focus("network:fabric", &t);
    g.sync(&t);
    g.overview();
    assert_eq!(g.positions, overview);
    assert_eq!(g.zoom, 0.7);
    assert_eq!(g.pan, vec2(24.0, -9.0));
    assert_eq!(doc.config, before);
}

#[test]
fn rename_delete_and_sidebar_selection_keep_focus_valid() {
    let mut doc = vmctl_viz_core::demo().unwrap();
    let t = manifest::topology(&doc);
    let mut g = Graph::default();
    g.sync(&t);
    g.focus("network:admin", &t);
    g.sync(&t);
    doc.rename(
        &ResourceId::new(ResourceKind::Network, "admin"),
        "management",
    )
    .unwrap();
    g.remap("network:admin", "network:management");
    let t = manifest::topology(&doc);
    g.sync(&t);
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
    g.sync(&t);
    doc.delete(&id).unwrap();
    g.sync(&manifest::topology(&doc));
    assert!(g.focused.is_none());
    assert!(g.selected.is_none());
    doc.undo();
    g.sync(&manifest::topology(&doc));
    assert!(g.positions.contains_key(&network));
}

struct Harness {
    ctx: egui::Context,
    time: f64,
    canvas: Rect,
    selection_clicked: bool,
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
        self.time += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                self.canvas = ui.available_rect_before_wrap();
                self.selection_clicked = g.show(ui, t, "");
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
fn sidebar_selection_reveals_hidden_resources_and_frames_their_graph_bounds() {
    let t = demo();
    let mut graph = Graph::default();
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
    let bounds = graph.scene(&t).cards["vm:isolated"];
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
    let bounds = graph.scene(&t).bands["network:admin"];
    assert!(h.point(&graph, bounds.center()).distance(h.canvas.center()) < 0.1);
    assert!(h.canvas.contains(h.point(&graph, bounds.left_top())));
    assert!(h.canvas.contains(h.point(&graph, bounds.right_bottom())));
}

#[test]
fn graph_clicks_resolve_sidebar_selection_even_when_reselecting_the_same_resource() {
    let t = demo();
    let mut graph = Graph::default();
    let mut h = Harness::new();
    h.warm(&mut graph, &t);
    let resource = ResourceId::new(ResourceKind::Vm, "controller");
    let point = h.point(&graph, graph.scene(&t).cards["vm:controller"].center());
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
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let band = g.scene(&t).bands["network:admin"];
    let header = h.point(&g, band.left_top() + vec2(60.0, 25.0));
    h.click(&mut g, &t, header);
    assert_eq!(g.selected.as_deref(), Some("network:admin"));
    // The bus interior remains canvas; only its header and border select the group.
    let interior = h.point(&g, pos2(band.right() - 25.0, band.top() + 15.0));
    h.click(&mut g, &t, interior);
    assert!(g.selected.is_none());
    let border = h.point(&g, pos2(band.center().x, band.bottom() - 1.0));
    h.click(&mut g, &t, border);
    assert_eq!(g.selected.as_deref(), Some("network:admin"));
    g.focus("network:admin", &t);
    h.warm(&mut g, &t);
    let scene = g.scene(&t);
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
    let mut h = Harness::new();
    h.warm(&mut g, &t);
    let band = g.scene(&t).bands["network:admin"];
    let point = h.point(&g, band.min + vec2(70.0, 25.0));
    let old_pan = g.pan;
    let old = g.positions["network:admin"];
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
    assert!(g.positions["network:admin"].y > old.y);
    let point = h.point(
        &g,
        g.scene(&t).bands["network:fabric"].min + vec2(70.0, 25.0),
    );
    h.click(&mut g, &t, point);
    h.click(&mut g, &t, point);
    assert_eq!(g.focused.as_deref(), Some("network:fabric"));
}
