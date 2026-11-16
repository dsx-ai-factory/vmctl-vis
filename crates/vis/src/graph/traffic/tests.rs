// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use crate::network::TrafficRate;
use vmctl_vis_api::{NetworkEndpoint, NetworkFlow};
use vmctl_vis_core::{Document, manifest};

fn topology() -> Topology {
    manifest::topology(
        &Document::from_upload(
            "traffic.yaml",
            br#"
version: '0.6'
name: traffic
networks:
  fabric: {}
  other: {}
vms:
  a: {image: fixture, nics: [{network: fabric}]}
  b: {image: fixture, nics: [{network: fabric}]}
"#,
        )
        .unwrap(),
    )
}

fn rate(bytes: f64, vni: Option<u32>) -> TrafficRate {
    let endpoint = |vm: &str| NetworkEndpoint {
        vm: Some(vm.into()),
        binding: None,
        mac: String::new(),
        ip: None,
        port: None,
    };
    TrafficRate {
        flow: NetworkFlow {
            id: 1,
            network: "fabric".into(),
            first_seen_ms: 0,
            last_seen_ms: 0,
            source: endpoint("a"),
            destination: endpoint("b"),
            protocol: "TCP".into(),
            vni,
            outer_source: None,
            outer_destination: None,
            packets: 10,
            bytes: 1000,
        },
        related: None,
        bytes_per_second: bytes,
        packets_per_second: 10.,
    }
}

fn frame(ctx: &egui::Context, graph: &mut Graph, topology: &Topology, time: f64) {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
            time: Some(time),
            ..Default::default()
        },
        |ui| {
            graph.show(ui, topology, &topology.nic_counts(), "");
        },
    );
    output.textures_delta.clear();
}

#[test]
fn related_traffic_uses_vni_color_and_keeps_its_provenance_and_measured_attachments() {
    let t = topology();
    let ctx = egui::Context::default();
    let mut graph = Graph::default();
    graph.set_network_layout(NetworkLayout::Buses);
    graph.traffic_color_mode = TrafficColorMode::Vni;
    let observed = rate(1000., Some(5001));
    let mut related = rate(2000., None);
    related.related = Some(crate::network::RelatedVni {
        vni: 5001,
        evidence_flow_id: 1,
    });
    graph.traffic = vec![observed, related];
    frame(&ctx, &mut graph, &t, 0.);
    assert_eq!(graph.traffic_lines.len(), 4);
    for (key, line) in &graph.traffic_lines {
        assert_eq!(key.vni, Some(5001));
        assert_eq!(line.bytes, if key.related { 2000. } else { 1000. });
    }
    assert_eq!(graph.traffic[1].flow.vni, None);
    // Only a related observation may remain after filtering; its color must
    // still be registered before painting.
    graph.traffic.remove(0);
    graph.vni_colors = Default::default();
    frame(&ctx, &mut graph, &t, 0.4);
    let colors = Palette::for_theme(egui::Theme::Dark);
    assert_ne!(
        graph.vni_colors.color(colors, 5001),
        colors.untagged_traffic()
    );
}

#[test]
fn global_color_toggle_recolors_pulses_without_changing_motion_or_network_colors() {
    let mut t = topology();
    let other_nics: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Nic)
        .map(|e| {
            let mut edge = e.clone();
            edge.id.push_str("-other");
            edge.to = "network:other".into();
            edge
        })
        .collect();
    t.edges.extend(other_nics);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for layout in [NetworkLayout::Compact, NetworkLayout::Buses] {
            let ctx = egui::Context::default();
            ctx.set_theme(theme);
            let colors = Palette::for_theme(theme);
            let mut graph = Graph::default();
            graph.set_network_layout(layout);
            let vnis = [None, Some(0), Some(0xff_ffff)]
                .into_iter()
                .chain((5001..=5012).map(Some));
            for vni in vnis {
                for network in ["fabric", "other"] {
                    let mut flow = rate(RATE_CEILING, vni);
                    flow.flow.network = network.into();
                    graph.traffic.push(flow);
                }
            }
            graph
                .vni_colors
                .observe(graph.traffic.iter().filter_map(|rate| rate.flow.vni));
            let paint = |graph: &mut Graph, time| {
                graph.sync(&t, &t.nic_counts());
                let scene = graph.scene(&t, &t.nic_counts());
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600., 1000.))),
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        let painter = ui.painter().with_clip_rect(Rect::EVERYTHING);
                        graph.draw_traffic(
                            ui,
                            &painter,
                            &t,
                            &scene,
                            View {
                                zoom: 1.,
                                center: pos2(400., 400.),
                            },
                        );
                    },
                );
                output.textures_delta.clear();
                output
                    .shapes
                    .into_iter()
                    .filter_map(|shape| match shape.shape {
                        egui::Shape::Mesh(mesh) => Some(mesh),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            paint(&mut graph, 0.);
            let network_meshes = paint(&mut graph, 30.);
            let scene = graph.scene(&t, &t.nic_counts());
            assert_eq!(network_meshes.len(), graph.traffic_lines.len());
            assert!(!network_meshes.is_empty());
            for (mesh, key) in network_meshes.iter().zip(graph.traffic_lines.keys()) {
                assert!(
                    mesh.vertices
                        .iter()
                        .any(|v| v.color == scene.network_color(colors, &key.to))
                );
            }
            let phases: Vec<_> = graph
                .traffic_lines
                .values()
                .map(|line| line.phase)
                .collect();
            graph.traffic_color_mode = TrafficColorMode::Vni;
            let vni_meshes = paint(&mut graph, 30.);
            assert_eq!(vni_meshes.len(), network_meshes.len());
            let mut distinct_vnis = BTreeMap::new();
            for ((mesh, original), key) in vni_meshes
                .iter()
                .zip(&network_meshes)
                .zip(graph.traffic_lines.keys())
            {
                assert_eq!(mesh.indices, original.indices);
                assert_eq!(
                    mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(),
                    original.vertices.iter().map(|v| v.pos).collect::<Vec<_>>()
                );
                let expected = key.vni.map_or_else(
                    || colors.untagged_traffic(),
                    |vni| {
                        let color = graph.vni_colors.color(colors, vni);
                        assert!(
                            color.r() != color.g() || color.g() != color.b(),
                            "VNI {vni} must not use gray"
                        );
                        distinct_vnis.insert(vni, color.to_array());
                        color
                    },
                );
                assert!(mesh.vertices.iter().any(|v| v.color == expected));
            }
            assert_eq!(
                distinct_vnis.values().collect::<BTreeSet<_>>().len(),
                distinct_vnis.len()
            );
            assert_eq!(
                phases,
                graph
                    .traffic_lines
                    .values()
                    .map(|line| line.phase)
                    .collect::<Vec<_>>()
            );
            graph.traffic_color_mode = TrafficColorMode::Network;
            assert_eq!(paint(&mut graph, 30.), network_meshes);
            graph.traffic_color_mode = TrafficColorMode::Vni;
            graph.clear_document();
            assert_eq!(graph.traffic_color_mode, TrafficColorMode::Vni);
            assert!(graph.traffic.is_empty());
        }
    }
}

#[test]
fn buses_animate_both_observed_endpoints_with_direction_vni_and_visibility() {
    let t = topology();
    let mut graph = Graph::default();
    graph.set_network_layout(NetworkLayout::Buses);
    graph.sync(&t, &t.nic_counts());
    let request = rate(1000., Some(42));
    let mut response = rate(2000., Some(42));
    std::mem::swap(&mut response.flow.source, &mut response.flow.destination);
    graph.traffic = vec![request, response, rate(500., Some(43))];
    let scene = graph.scene(&t, &t.nic_counts());
    let targets = graph.traffic_targets(&t, &scene);
    assert_eq!(targets.len(), 6);
    for (key, line) in targets {
        let edge = t.edges.iter().find(|e| e.id == key.edge).unwrap();
        assert_eq!(line.path, scene.nic_path(edge).unwrap());
        assert!(scene.cards[&key.from].contains(line.path[0]));
        assert!(scene.bands[&key.to].contains(*line.path.last().unwrap()));
        assert_eq!(
            line.bytes,
            if key.vni == Some(43) {
                500.
            } else if (key.from == "vm:a") == (key.direction == Direction::Outbound) {
                1000.
            } else {
                2000.
            }
        );
    }
    graph.set_links_visible(
        &ResourceId::new(vmctl_vis_core::ResourceKind::Vm, "a"),
        false,
    );
    let targets = graph.traffic_targets(&t, &scene);
    assert_eq!(targets.len(), 3);
    assert!(targets.keys().all(|key| key.from == "vm:b"));
    graph.set_links_visible(
        &ResourceId::new(vmctl_vis_core::ResourceKind::Network, "fabric"),
        false,
    );
    assert!(graph.traffic_targets(&t, &scene).is_empty());
}

#[test]
fn bus_filter_preserves_capture_and_never_leaves_hidden_network_afterglows() {
    let shared = topology();
    let mut single = shared.clone();
    single
        .edges
        .retain(|e| e.from != "vm:b" || e.kind != EdgeKind::Nic);
    let ctx = egui::Context::default();
    let paint = |graph: &mut Graph, t: &Topology, time| {
        graph.sync(t, &t.nic_counts());
        let scene = graph.scene(t, &t.nic_counts());
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                // This checks stream membership independently of viewport culling.
                let mut painter = ui.painter().clone();
                painter.set_clip_rect(Rect::EVERYTHING);
                graph.draw_traffic(
                    ui,
                    &painter,
                    t,
                    &scene,
                    View {
                        zoom: 1.,
                        center: Pos2::ZERO,
                    },
                );
            },
        );
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
            .count()
    };
    let mut graph = Graph::default();
    graph.set_network_layout(NetworkLayout::Buses);
    let mut observed = rate(1000., Some(42));
    observed.flow.destination.vm = None;
    graph.traffic = vec![observed];
    assert_eq!(paint(&mut graph, &single, 0.), 0);
    assert!(graph.traffic_lines.is_empty());
    graph.set_show_all_networks(true);
    paint(&mut graph, &single, 1.);
    assert_eq!(paint(&mut graph, &single, 2.), 1);
    let (key, line) = graph.traffic_lines.iter().next().unwrap();
    assert_eq!(key.from, "vm:a");
    assert_eq!(key.vni, Some(42));
    assert_eq!(key.direction, Direction::Outbound);
    assert!(
        graph.scene(&single, &single.nic_counts()).cards["network:fabric"]
            .contains(*line.path.last().unwrap())
    );
    graph.set_show_all_networks(false);
    assert_eq!(paint(&mut graph, &single, 3.), 0);
    assert!(graph.traffic_lines.is_empty());
    assert_eq!(graph.traffic[0].bytes_per_second, 1000.);
    // Filtered networks still show their traffic when explicitly focused.
    graph.focus("network:fabric", &single);
    paint(&mut graph, &single, 4.);
    assert_eq!(paint(&mut graph, &single, 5.), 1);
    graph.overview();
    paint(&mut graph, &shared, 6.);
    assert_eq!(paint(&mut graph, &shared, 7.), 1);
    let line = graph.traffic_lines.values().next().unwrap();
    assert!(
        graph.scene(&shared, &shared.nic_counts()).bands["network:fabric"]
            .contains(*line.path.last().unwrap())
    );
    // Removing the second member hides the bus immediately, even as the old
    // observed stream fades internally. No dangling pulse should be painted.
    assert_eq!(paint(&mut graph, &single, 7.1), 0);
    assert!(graph.traffic_lines.values().any(|l| l.opacity > 0.));
    graph.set_show_all_networks(true);
    paint(&mut graph, &single, 8.);
    assert_eq!(paint(&mut graph, &single, 9.), 1);
    graph.set_links_visible(
        &ResourceId::new(vmctl_vis_core::ResourceKind::Network, "fabric"),
        false,
    );
    assert_eq!(paint(&mut graph, &single, 9.1), 0);
}

#[test]
fn changed_filter_clears_previous_test_afterglow() {
    let t = topology();
    let ctx = egui::Context::default();
    let mut graph = Graph {
        traffic: vec![rate(1000., Some(3))],
        ..Default::default()
    };
    frame(&ctx, &mut graph, &t, 0.);
    frame(&ctx, &mut graph, &t, 2.);
    assert!(!graph.traffic_lines.is_empty());
    graph.clear_traffic();
    graph.traffic = vec![rate(100., Some(8))];
    frame(&ctx, &mut graph, &t, 2.1);
    assert!(graph.traffic_lines.keys().all(|key| key.vni == Some(8)));
    frame(&ctx, &mut graph, &t, 3.);
    assert!(graph.traffic_lines.values().any(|line| line.opacity > 0.));
}

#[test]
fn switching_network_modes_replaces_old_routes_but_preserves_capture_rates() {
    let t = topology();
    let ctx = egui::Context::default();
    let mut graph = Graph {
        traffic: vec![rate(1000., Some(42))],
        ..Default::default()
    };
    frame(&ctx, &mut graph, &t, 0.);
    frame(&ctx, &mut graph, &t, 2.);
    assert_eq!(graph.traffic_lines.len(), 1);
    graph.set_network_layout(NetworkLayout::Buses);
    frame(&ctx, &mut graph, &t, 2.1);
    assert_eq!(graph.traffic_lines.len(), 2);
    let scene = graph.scene(&t, &t.nic_counts());
    assert!(
        graph
            .traffic_lines
            .values()
            .all(|line| scene.bands["network:fabric"].contains(*line.path.last().unwrap()))
    );
    graph.focus("network:fabric", &t);
    frame(&ctx, &mut graph, &t, 2.2);
    assert!(
        graph
            .traffic_lines
            .values()
            .all(|line| line.path.len() == 2)
    );
    graph.overview();
    frame(&ctx, &mut graph, &t, 2.3);
    assert_eq!(graph.traffic_lines.len(), 2);
    graph.set_network_layout(NetworkLayout::Compact);
    frame(&ctx, &mut graph, &t, 2.4);
    assert_eq!(graph.traffic_lines.len(), 1);
    assert_eq!(graph.traffic[0].bytes_per_second, 1000.);
}

#[test]
fn rate_controls_pulse_size_speed_and_density_while_fades_are_continuous() {
    let mut light = TrafficLine::default();
    let mut heavy = TrafficLine::default();
    light.advance(1024., 1., 2.);
    heavy.advance(10. * 1024. * 1024., 1., 2.);
    assert!(light.pulse_width() > 2.5);
    assert!(heavy.pulse_width() > light.pulse_width());
    assert!(heavy.pulse_length(1.) > light.pulse_length(1.));
    assert!(light.screen_width(0.25) < light.screen_width(0.5));
    assert!(light.screen_width(0.5) < light.screen_width(1.));
    assert!(heavy.pulse_speed() > light.pulse_speed() * 2.);
    assert!(heavy.pulse_density() > light.pulse_density());
    assert!(light.opacity > 0.6);
    let (strength, opacity) = (heavy.strength, heavy.opacity);
    heavy.advance(0., 0., 0.);
    assert_eq!((heavy.strength, heavy.opacity), (strength, opacity));
    heavy.advance(0., 0., 0.9);
    assert!((heavy.opacity - opacity / 2.).abs() < 0.0001);
    assert!((heavy.strength - strength / 2.).abs() < 0.0001);
    let midway = heavy.opacity;
    heavy.advance(10. * 1024. * 1024., 1., 0.016);
    assert!(heavy.opacity > midway && heavy.opacity < midway + 0.03);
    heavy.advance(0., 0., 6.);
    assert!(heavy.opacity < 0.01);
    assert_eq!(heavy.bytes, 0.);
}

#[test]
fn easing_is_frame_rate_independent() {
    for hz in [15, 30, 60, 144] {
        let mut line = TrafficLine::default();
        for _ in 0..hz * 2 {
            line.advance(1_000_000., 100., 1. / hz as f32);
        }
        let mut reference = TrafficLine::default();
        reference.advance(1_000_000., 100., 2.);
        assert!((line.strength - reference.strength).abs() < 0.0001);
        assert!((line.opacity - reference.opacity).abs() < 0.0001);
    }
}

#[test]
fn flows_sum_per_attachment_vni_and_direction() {
    let t = topology();
    let mut graph = Graph::default();
    graph.sync(&t, &t.nic_counts());
    graph.traffic = vec![
        rate(1000., Some(42)),
        rate(3000., Some(42)),
        rate(500., Some(43)),
    ];
    let targets = graph.traffic_targets(&t, &graph.scene(&t, &t.nic_counts()));
    assert_eq!(targets.len(), 2);
    for (key, line) in targets {
        assert_eq!(line.bytes, if key.vni == Some(42) { 4000. } else { 500. });
    }
    graph.traffic = vec![rate(1000., None)];
    graph.traffic[0].flow.source = graph.traffic[0].flow.destination.clone();
    let targets = graph.traffic_targets(&t, &graph.scene(&t, &t.nic_counts()));
    assert_eq!(targets.len(), 2);
    assert!(targets.values().all(|line| line.bytes == 1000.));
    assert_eq!(
        targets
            .keys()
            .map(|key| key.direction)
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
}

#[test]
fn simultaneous_request_and_response_keep_their_own_direction_and_rate() {
    let t = topology();
    let mut graph = Graph::default();
    graph.sync(&t, &t.nic_counts());
    let request = rate(1000., Some(42));
    let mut response = rate(1_000_000., Some(42));
    std::mem::swap(&mut response.flow.source, &mut response.flow.destination);
    graph.traffic = vec![request, response];
    let targets = graph.traffic_targets(&t, &graph.scene(&t, &t.nic_counts()));
    assert_eq!(targets.len(), 2);
    for (key, line) in targets {
        let request = (key.from == "vm:a") == (key.direction == Direction::Outbound);
        assert_eq!(line.bytes, if request { 1000. } else { 1_000_000. });
    }
}

#[test]
fn pulses_do_not_jump_when_throughput_changes_and_motion_is_frame_rate_independent() {
    let mut line = TrafficLine::default();
    line.advance(1000., 1., 2.);
    line.travel(500., 0.5, 1.);
    let phase = line.phase;
    line.advance(RATE_CEILING, 10000., 0.016);
    assert_eq!(line.phase, phase);
    line.travel(500., 0.016, 1.);
    assert!(line.phase > phase && line.phase - phase < 0.02);
    let mut reference = line.clone();
    reference.travel(500., 2., 1.);
    for hz in [15, 30, 60, 144] {
        let mut at_rate = line.clone();
        for _ in 0..hz * 2 {
            at_rate.travel(500., 1. / hz as f32, 1.);
        }
        assert!((at_rate.phase - reference.phase).abs() < 0.0001);
    }
}

#[test]
fn pulse_mesh_skips_offscreen_pulses_without_changing_visible_geometry() {
    let path = PulsePath::new(&[pos2(0., 0.), pos2(300., 0.)]);
    let line = TrafficLine {
        opacity: 1.,
        phase: 0.5,
        ..Default::default()
    };
    let full = pulse_mesh(&path, &line, Color32::WHITE, 0.08, Rect::EVERYTHING);
    assert!(full.is_valid() && !full.vertices.is_empty());
    assert_eq!(full.vertices.len(), 125);
    let far = Rect::from_min_size(pos2(250., -20.), vec2(40., 40.));
    assert!(
        pulse_mesh(&path, &line, Color32::WHITE, 0.08, far)
            .vertices
            .is_empty()
    );
    let touching = full.calc_bounds().expand(0.1);
    let clipped = pulse_mesh(&path, &line, Color32::WHITE, 0.08, touching);
    assert_eq!(clipped.vertices, full.vertices);
    assert_eq!(clipped.indices, full.indices);
}

#[test]
fn clipped_pulses_keep_every_visible_triangle_exactly() {
    // Covers bends entering the viewport with both endpoints outside, the
    // shoulder/fringe, both directions, zoom, density, and wraparound.
    let points = [pos2(-20., 0.), pos2(0., 0.), pos2(0., 20.), pos2(30., 20.)];
    for reversed in [false, true] {
        let mut points = points.to_vec();
        if reversed {
            points.reverse();
        }
        let path = PulsePath::new(&points);
        for zoom in [0.08, 0.25, 1., 3.] {
            for phase in [0., 0.01, 0.25, 0.5, 0.75, 0.99] {
                let line = TrafficLine {
                    opacity: 0.8,
                    strength: 0.7,
                    phase,
                    ..Default::default()
                };
                let full = pulse_mesh(&path, &line, Color32::LIGHT_BLUE, zoom, Rect::EVERYTHING);
                for clip in [
                    Rect::from_min_max(pos2(-2., -2.), pos2(2., 2.)),
                    Rect::from_min_max(pos2(-4., 5.), pos2(-1., 15.)),
                    Rect::from_min_max(pos2(-5., 15.), pos2(35., 25.)),
                ] {
                    let visible = |mesh: &egui::Mesh| -> Vec<_> {
                        mesh.indices
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .map(|i| {
                                [
                                    mesh.vertices[i[0] as usize],
                                    mesh.vertices[i[1] as usize],
                                    mesh.vertices[i[2] as usize],
                                ]
                            })
                            .filter(|v| clip.intersects(Rect::from_points(&v.map(|v| v.pos))))
                            .collect()
                    };
                    let clipped = pulse_mesh(&path, &line, Color32::LIGHT_BLUE, zoom, clip);
                    assert_eq!(visible(&clipped), visible(&full));
                }
            }
        }
    }
}

#[test]
fn nodule_is_local_centered_on_the_cable_and_invisible_at_wrap() {
    let path = PulsePath::new(&[pos2(0., 0.), pos2(300., 0.)]);
    let mut line = TrafficLine {
        opacity: 1.,
        phase: 0.5,
        ..Default::default()
    };
    let mesh = pulse_mesh(&path, &line, Color32::WHITE, 1., Rect::EVERYTHING);
    assert!(mesh.is_valid());
    let left = mesh
        .vertices
        .iter()
        .map(|v| v.pos.x)
        .fold(f32::INFINITY, f32::min);
    let right = mesh
        .vertices
        .iter()
        .map(|v| v.pos.x)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(right - left <= line.pulse_length(1.) + 0.01);
    assert!(left > 0. && right < path.length);
    let alphas: BTreeSet<_> = mesh.vertices.iter().map(|v| v.color.a()).collect();
    assert!(alphas.len() > 2);
    assert!(alphas.contains(&0));
    // Each cross-section widens symmetrically around the cable centerline;
    // only the edge antialiasing fades, while the belly stays solid.
    for row in mesh.vertices.as_chunks::<5>().0 {
        assert_eq!(row[2].pos.y, 0.);
        assert!((row[0].pos.y + row[4].pos.y).abs() < 0.001);
        assert!((row[1].pos.y + row[3].pos.y).abs() < 0.001);
    }
    assert!(mesh.vertices.iter().any(|v| v.color.a() == 255));
    line.phase = 0.;
    assert!(
        pulse_mesh(&path, &line, Color32::WHITE, 1., Rect::EVERYTHING)
            .vertices
            .is_empty()
    );
    line.phase = 0.99999;
    assert!(
        pulse_mesh(&path, &line, Color32::WHITE, 1., Rect::EVERYTHING)
            .vertices
            .iter()
            .all(|v| v.color.a() == 0)
    );
}

#[test]
fn pulse_motion_follows_corners_in_both_directions_and_ignores_zero_length_segments() {
    let points = [pos2(0., 0.), pos2(0., 0.), pos2(0., 10.), pos2(30., 10.)];
    let outgoing = PulsePath::new(&points);
    let incoming = PulsePath::new(&points.into_iter().rev().collect::<Vec<_>>());
    assert_eq!(outgoing.length, 40.);
    assert_eq!(outgoing.sample(25.).unwrap().0, pos2(15., 10.));
    assert_eq!(incoming.sample(5.).unwrap().0, pos2(25., 10.));
    assert_eq!(incoming.sample(35.).unwrap().0, pos2(0., 5.));
    assert!(PulsePath::new(&points[..2]).sample(0.).is_none());
    let mesh = pulse_mesh(
        &outgoing,
        &TrafficLine {
            opacity: 1.,
            phase: 0.25,
            ..Default::default()
        },
        Color32::WHITE,
        1.,
        Rect::EVERYTHING,
    );
    assert!(mesh.is_valid());
    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
    assert!(mesh.vertices.iter().any(|v| v.pos == points[2]));
}

#[test]
fn ambiguous_nics_and_unknown_endpoints_are_never_invented() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut t = topology();
        let mut duplicate = t
            .edges
            .iter()
            .find(|e| e.from == "vm:a" && e.kind == EdgeKind::Nic)
            .unwrap()
            .clone();
        duplicate.id.push_str("-duplicate");
        t.edges.push(duplicate);
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        graph.sync(&t, &t.nic_counts());
        graph.traffic = vec![rate(1000., None)];
        let targets = graph.traffic_targets(&t, &graph.scene(&t, &t.nic_counts()));
        assert_eq!(targets.len(), 1);
        assert_eq!(targets.keys().next().unwrap().from, "vm:b");
        graph.traffic[0].flow.destination.vm = None;
        assert!(
            graph
                .traffic_targets(&t, &graph.scene(&t, &t.nic_counts()))
                .is_empty()
        );
    }
}

#[test]
fn removed_connections_drain_without_moving_old_traffic_to_new_network() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut t = topology();
        let ctx = egui::Context::default();
        let mut graph = Graph {
            traffic: vec![rate(1_000_000., Some(42))],
            ..Graph::default()
        };
        graph.set_network_layout(mode);
        frame(&ctx, &mut graph, &t, 0.);
        assert!(graph.traffic_lines.values().all(|l| l.opacity == 0.));
        frame(&ctx, &mut graph, &t, 2.);
        let (key, old) = graph
            .traffic_lines
            .iter()
            .find(|(k, _)| k.from == "vm:b")
            .unwrap();
        let (key, old) = (key.clone(), old.clone());
        let edge = t.edges.iter_mut().find(|e| e.id == key.edge).unwrap();
        edge.to = "network:other".into();
        frame(&ctx, &mut graph, &t, 2.1);
        let faded = &graph.traffic_lines[&key];
        assert_eq!(faded.path, old.path);
        assert!(faded.opacity > old.opacity * 0.9 && faded.opacity < old.opacity);
        assert_eq!(faded.bytes, 0.);
        assert!(graph.traffic_lines.keys().all(|k| k.to != "network:other"));
        graph.traffic.clear();
        frame(&ctx, &mut graph, &t, 12.);
        assert!(graph.traffic_lines.is_empty());
    }
}

#[test]
fn focus_and_visibility_respect_declared_links() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let t = topology();
        let mut graph = Graph {
            traffic: vec![rate(1000., None)],
            ..Graph::default()
        };
        graph.set_network_layout(mode);
        graph.focus("network:fabric", &t);
        graph.sync(&t, &t.nic_counts());
        let targets = graph.traffic_targets(&t, &graph.scene(&t, &t.nic_counts()));
        assert_eq!(targets.len(), 2);
        assert!(targets.values().all(|line| line.path.len() == 2));
        graph.set_links_visible(
            &ResourceId::new(vmctl_vis_core::ResourceKind::Vm, "a"),
            false,
        );
        assert_eq!(
            graph
                .traffic_targets(&t, &graph.scene(&t, &t.nic_counts()))
                .len(),
            1
        );
        graph.focus("network:other", &t);
        graph.sync(&t, &t.nic_counts());
        assert!(
            graph
                .traffic_targets(&t, &graph.scene(&t, &t.nic_counts()))
                .is_empty()
        );
    }
}

#[test]
fn selection_only_paints_highlighted_traffic_including_during_afterglow() {
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut t = manifest::topology(
            &Document::from_upload(
                "selection.yaml",
                br#"
    version: '0.6'
    name: selection
    networks:
      fabric: {}
      other: {}
    vms:
      a: {image: fixture, nics: [{network: fabric}]}
      b: {image: fixture, nics: [{network: fabric}]}
      c: {image: fixture, nics: [{network: fabric}]}
      d: {image: fixture, nics: [{network: other}]}
      e: {image: fixture, nics: [{network: other}]}
      isolated: {image: fixture}
    "#,
            )
            .unwrap(),
        );
        let ctx = egui::Context::default();
        // Render just the traffic layer so each submitted mesh is one stream.
        let paint = |graph: &mut Graph, t: &Topology, time| {
            graph.sync(t, &t.nic_counts());
            let scene = graph.scene(t, &t.nic_counts());
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    // This checks stream membership independently of viewport culling.
                    let mut painter = ui.painter().clone();
                    painter.set_clip_rect(Rect::EVERYTHING);
                    graph.draw_traffic(
                        ui,
                        &painter,
                        t,
                        &scene,
                        View {
                            zoom: 1.,
                            center: Pos2::ZERO,
                        },
                    );
                },
            );
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
                .count()
        };
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        let (total, fabric, other) = if mode == NetworkLayout::Buses {
            (10, 6, 4)
        } else {
            (6, 4, 2)
        };
        for (vm, network) in [
            ("a", "fabric"),
            ("b", "fabric"),
            ("c", "fabric"),
            ("d", "other"),
            ("e", "other"),
        ] {
            let mut traffic = rate(1_000_000., None);
            traffic.flow.network = network.into();
            traffic.flow.source.vm = Some(vm.into());
            traffic.flow.destination = traffic.flow.source.clone();
            graph.traffic.push(traffic);
        }
        paint(&mut graph, &t, 0.);
        assert_eq!(paint(&mut graph, &t, 2.), total);
        let representative = graph
            .scene(&t, &t.nic_counts())
            .endpoint("network:fabric")
            .to_owned();
        let member = ["vm:a", "vm:b", "vm:c"]
            .into_iter()
            .find(|id| *id != representative)
            .unwrap();
        let previous = graph.traffic_lines.clone();
        for (selected, count) in [
            (Some(member), 2),
            (Some(representative.as_str()), fabric),
            (Some("network:fabric"), fabric),
            (Some("network:other"), other),
            (Some("vm:isolated"), 0),
            (None, total),
        ] {
            graph.selected = selected.map(str::to_owned);
            assert_eq!(paint(&mut graph, &t, 2.1), count, "selection: {selected:?}");
            assert_eq!(graph.traffic_lines.len(), total);
        }
        // Selection only changes rendering: hidden streams still advance.
        for (key, line) in &graph.traffic_lines {
            assert_eq!(line.bytes, previous[key].bytes);
            assert_ne!(line.phase, previous[key].phase);
        }
        graph
            .select_resources(
                &[
                    ResourceId::new(
                        vmctl_vis_core::ResourceKind::Vm,
                        member.trim_start_matches("vm:"),
                    ),
                    ResourceId::new(vmctl_vis_core::ResourceKind::Network, "fabric"),
                ],
                super::super::OtherNodes::Dim,
                false,
                &t,
            )
            .unwrap();
        // A set highlights only its own attachments, even on a shared fabric.
        // Inspecting another node must not replace the set's traffic selection.
        graph.selected = Some("vm:isolated".into());
        assert_eq!(paint(&mut graph, &t, 2.15), 2);
        assert_eq!(graph.traffic_lines.len(), total);
        graph
            .select_resources(
                &[ResourceId::new(
                    vmctl_vis_core::ResourceKind::Network,
                    "fabric",
                )],
                super::super::OtherNodes::Dim,
                true,
                &t,
            )
            .unwrap();
        // Inversion excludes every fabric stream, including its current afterglow.
        assert_eq!(paint(&mut graph, &t, 2.16), other);
        assert_eq!(graph.traffic_lines.len(), total);
        graph.traffic.clear();
        assert_eq!(paint(&mut graph, &t, 2.17), other);
        graph.clear_focus_set();
        graph.selected = Some(member.into());
        assert_eq!(paint(&mut graph, &t, 2.2), 2);
        assert!(
            graph
                .traffic_lines
                .values()
                .all(|line| line.bytes == 0. && line.opacity > 0.)
        );
        t.edges.retain(|edge| edge.from != member);
        assert_eq!(paint(&mut graph, &t, 2.3), 0);
    }
}

#[test]
fn hover_uses_the_cable_segment_distance() {
    let points = [pos2(0., 0.), pos2(0., 10.), pos2(20., 10.)];
    assert_eq!(segment_distance(pos2(4., 5.), points[0], points[1]), 4.);
    assert_eq!(byte_rate(1024. * 1024.), "1.0 MiB/s");
}

#[test]
fn offscreen_traffic_skips_meshes_but_preserves_motion_and_afterglow() {
    let t = topology();
    let ctx = egui::Context::default();
    let mut graph = Graph {
        traffic: vec![rate(1_000_000.0, None)],
        ..Default::default()
    };
    graph.set_network_layout(NetworkLayout::Buses);
    let paint = |graph: &mut Graph, time| {
        graph.sync(&t, &t.nic_counts());
        let scene = graph.scene(&t, &t.nic_counts());
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 400.0))),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                let painter = ui.painter().clone();
                graph.draw_traffic(
                    ui,
                    &painter,
                    &t,
                    &scene,
                    View {
                        zoom: 1.0,
                        center: pos2(50_000.0, 50_000.0),
                    },
                );
            },
        );
        assert!(
            !output
                .shapes
                .iter()
                .any(|shape| matches!(shape.shape, egui::Shape::Mesh(_)))
        );
        output.textures_delta.clear();
    };
    paint(&mut graph, 0.0);
    paint(&mut graph, 0.5);
    assert_eq!(graph.traffic_lines.len(), 2);
    let before = graph.traffic_lines.clone();
    graph.traffic.clear();
    paint(&mut graph, 0.6);
    for (key, line) in &graph.traffic_lines {
        assert_ne!(line.phase, before[key].phase);
        assert!(line.opacity > 0.0 && line.opacity < before[key].opacity);
        assert_eq!(line.bytes, 0.0);
    }
    paint(&mut graph, 30.0);
    assert!(graph.traffic_lines.is_empty());
}

#[test]
fn client_traffic_reaches_the_server_through_its_network_device() {
    let t = manifest::topology(
        &Document::from_upload(
            "device-network.yaml",
            br#"
version: '0.6'
networks: {management: {}, data: {}}
devices: {bluefield: {image: fixture}}
vms:
  client:
    image: fixture
    nics: [{network: management}, {network: data}]
  server:
    image: fixture
    nics: [{network: management}]
    devices: {ethernet: {source: bluefield, port: dpu, network: data}}
"#,
        )
        .unwrap(),
    );
    t.validate().unwrap();
    let counts = t.nic_counts();
    assert_eq!(
        layout::members(&t, "network:data"),
        BTreeSet::from(["vm:client", "device:bluefield"])
    );
    let uplink = t
        .edges
        .iter()
        .find(|edge| edge.id == "device-nic:server:ethernet")
        .unwrap();
    let binding = t
        .edges
        .iter()
        .find(|edge| edge.id == "binding:server:ethernet")
        .unwrap();
    assert_eq!(uplink.from, "device:bluefield");
    assert_eq!(binding.from, "vm:server");
    assert_eq!(binding.to, uplink.from);

    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        graph.sync(&t, &counts);
        let scene = graph.scene(&t, &counts);
        let path = scene.nic_path(uplink).unwrap();
        assert!(scene.cards["device:bluefield"].contains(path[0]));
        // The data cable must route around the server, not terminate on or
        // pass through its card on the way to the BlueField.
        for pair in path.windows(2) {
            assert!(
                !scene.cards["vm:server"]
                    .shrink(1.)
                    .intersects(Rect::from_two_pos(pair[0], pair[1]))
            );
        }
        if mode == NetworkLayout::Compact {
            assert_eq!(scene.endpoint("network:data"), "vm:client");
            assert!(scene.cards["vm:client"].contains(*path.last().unwrap()));
        }

        let mut request = rate(1000., None);
        request.flow.network = "data".into();
        request.flow.source.vm = Some("client".into());
        request.flow.destination.vm = Some("server".into());
        request.flow.destination.binding = Some("ethernet".into());
        graph.traffic = vec![request];
        for direction in [Direction::Inbound, Direction::Outbound] {
            if direction == Direction::Outbound {
                let flow = &mut graph.traffic[0].flow;
                std::mem::swap(&mut flow.source, &mut flow.destination);
            }
            let targets = graph.traffic_targets(&t, &scene);
            assert_eq!(
                targets.len(),
                if mode == NetworkLayout::Compact { 2 } else { 3 }
            );
            for edge in [uplink, binding] {
                let (key, line) = targets.iter().find(|(key, _)| key.edge == edge.id).unwrap();
                assert_eq!(key.direction, direction);
                assert_eq!(line.path, traffic_path(&t, edge, &scene, false).unwrap());
                assert_eq!(line.bytes, 1000.);
            }
            assert!(
                targets
                    .keys()
                    .all(|key| key.from != "vm:server" || key.edge == binding.id)
            );
        }

        graph.focus("network:data", &t);
        graph.sync(&t, &counts);
        let focused = graph.scene(&t, &counts);
        assert!(focused.cards.contains_key("device:bluefield"));
        assert!(focused.cards.contains_key("vm:client"));
        assert!(!focused.cards.contains_key("vm:server"));
        assert_eq!(graph.traffic_targets(&t, &focused).len(), 2);
    }
}

#[test]
fn measured_device_binding_selects_its_own_uplink_on_a_shared_network() {
    let t = manifest::topology(
        &Document::from_upload(
            "parallel-device-ports.yaml",
            br#"
version: '0.6'
networks: {fabric: {}}
devices: {bluefield: {image: fixture}}
vms:
  server:
    image: fixture
    nics: [{network: fabric}]
    devices:
      first: {source: bluefield, port: port0, network: fabric}
      second: {source: bluefield, port: port1, network: fabric}
"#,
        )
        .unwrap(),
    );
    let mut graph = Graph::default();
    graph.set_network_layout(NetworkLayout::Buses);
    graph.sync(&t, &t.nic_counts());
    let scene = graph.scene(&t, &t.nic_counts());
    let mut flow = rate(1000., None);
    flow.flow.source.vm = None;
    flow.flow.destination.vm = Some("server".into());
    graph.traffic = vec![flow];
    for binding in ["first", "second"] {
        graph.traffic[0].flow.destination.binding = Some(binding.into());
        let targets = graph.traffic_targets(&t, &scene);
        assert_eq!(targets.len(), 2);
        assert!(
            targets
                .keys()
                .any(|key| key.edge == format!("device-nic:server:{binding}"))
        );
        assert!(
            targets
                .keys()
                .any(|key| key.edge == format!("binding:server:{binding}"))
        );
    }
    for binding in [None, Some("unknown".into())] {
        graph.traffic[0].flow.destination.binding = binding;
        assert!(graph.traffic_targets(&t, &scene).is_empty());
    }
}

#[test]
fn native_bindings_animate_only_measured_ports_in_both_layouts() {
    let t = manifest::topology(
        &Document::from_upload(
            "native.yaml",
            br#"
version: '0.6'
name: native
networks: {fabric: {}}
devices: {mlx: {image: fixture}}
vms:
  tor: {image: fixture, nics: [{network: fabric}]}
  dpu:
    image: fixture
    devices: {uplink: {source: mlx, port: dpu, network: fabric}}
  host:
    image: fixture
    devices: {nic: {source: mlx, port: host}}
"#,
        )
        .unwrap(),
    );
    for mode in [NetworkLayout::Buses, NetworkLayout::Compact] {
        let mut g = Graph::default();
        g.set_network_layout(mode);
        g.sync(&t, &t.nic_counts());
        let mut uplink = rate(1000., Some(3));
        uplink.flow.source.vm = None;
        uplink.flow.destination.vm = Some("dpu".into());
        uplink.flow.destination.binding = Some("uplink".into());
        g.traffic = vec![uplink];
        let scene = g.scene(&t, &t.nic_counts());
        let targets = g.traffic_targets(&t, &scene);
        // Compact mode collapses the fabric into its representative device.
        let initial = if mode == NetworkLayout::Buses { 2 } else { 1 };
        assert_eq!(targets.len(), initial);
        assert!(targets.keys().any(|k| k.edge == "binding:dpu:uplink"));
        assert!(targets.keys().all(|k| match k.edge.as_str() {
            "binding:dpu:uplink" => k.from == "vm:dpu" && k.to == "device:mlx",
            "device-nic:dpu:uplink" => k.from == "device:mlx" && k.to == "network:fabric",
            _ => false,
        }));
        let mut host = rate(500., None);
        host.flow.network = "mlx".into();
        host.flow.protocol = "NIC counters".into();
        host.flow.source.vm = None;
        host.flow.destination.vm = Some("host".into());
        host.flow.destination.binding = Some("nic".into());
        g.traffic.push(host);
        let targets = g.traffic_targets(&t, &scene);
        assert_eq!(targets.len(), initial + 1);
        let (key, line) = targets.iter().find(|(k, _)| k.from == "vm:host").unwrap();
        assert_eq!(key.direction, Direction::Inbound);
        let edge = t.edges.iter().find(|e| e.id == key.edge).unwrap();
        assert_eq!(edge.kind, EdgeKind::Device);
        // The host's binding is docked: its traffic crosses the joint itself.
        assert!(scene.attachment_path(&t, edge).is_none());
        assert_eq!(line.path, scene.joint(edge).unwrap());
        assert_eq!(line.bytes, 500.);
        // The same measured native binding now carries real plain TCP metadata.
        // Its inferred VNI must color only this host edge, in either direction.
        g.traffic[1].flow.protocol = "TCP".into();
        g.traffic[1].related = Some(crate::network::RelatedVni {
            vni: 3,
            evidence_flow_id: 1,
        });
        for direction in [Direction::Inbound, Direction::Outbound] {
            if direction == Direction::Outbound {
                let flow = &mut g.traffic[1].flow;
                std::mem::swap(&mut flow.source, &mut flow.destination);
            }
            let targets = g.traffic_targets(&t, &scene);
            let (key, _) = targets.iter().find(|(k, _)| k.from == "vm:host").unwrap();
            assert_eq!(key.direction, direction);
            assert_eq!(key.vni, Some(3));
            assert!(key.related);
            assert_eq!(targets.len(), initial + 1);
        }
        let flow = &mut g.traffic[1].flow;
        std::mem::swap(&mut flow.source, &mut flow.destination);
        g.traffic[1].flow.destination.binding = Some("nonexistent".into());
        assert_eq!(g.traffic_targets(&t, &scene).len(), initial);
        // A packet received internally by the DPU need never reach the fabric.
        // Render only that measured native binding, without inventing an uplink.
        g.traffic.truncate(1);
        g.traffic[0].flow.network = "native/mlx".into();
        g.traffic[0].flow.vni = None;
        let targets = g.traffic_targets(&t, &scene);
        assert_eq!(targets.len(), 1);
        let key = targets.keys().next().unwrap();
        assert_eq!(key.edge, "binding:dpu:uplink");
        assert_eq!(key.direction, Direction::Inbound);
        assert_eq!(key.vni, None);
    }
}
