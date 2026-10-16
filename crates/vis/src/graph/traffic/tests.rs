use super::*;
use crate::network::TrafficRate;
use vmctl_viz_api::{NetworkEndpoint, NetworkFlow};
use vmctl_viz_core::{Document, manifest};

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
            graph.show(ui, topology, "");
        },
    );
    output.textures_delta.clear();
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
    graph.sync(&t);
    graph.traffic = vec![
        rate(1000., Some(42)),
        rate(3000., Some(42)),
        rate(500., Some(43)),
    ];
    let targets = graph.traffic_targets(&t, &graph.scene(&t));
    assert_eq!(targets.len(), 2);
    for (key, line) in targets {
        assert_eq!(line.bytes, if key.vni == Some(42) { 4000. } else { 500. });
    }
    graph.traffic = vec![rate(1000., None)];
    graph.traffic[0].flow.source = graph.traffic[0].flow.destination.clone();
    let targets = graph.traffic_targets(&t, &graph.scene(&t));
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
    graph.sync(&t);
    let request = rate(1000., Some(42));
    let mut response = rate(1_000_000., Some(42));
    std::mem::swap(&mut response.flow.source, &mut response.flow.destination);
    graph.traffic = vec![request, response];
    let targets = graph.traffic_targets(&t, &graph.scene(&t));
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
fn nodule_is_local_centered_on_the_cable_and_invisible_at_wrap() {
    let path = PulsePath::new(&[pos2(0., 0.), pos2(300., 0.)]);
    let mut line = TrafficLine {
        opacity: 1.,
        phase: 0.5,
        ..Default::default()
    };
    let mesh = pulse_mesh(&path, &line, Color32::WHITE, 1.);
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
    for row in mesh.vertices.chunks_exact(5) {
        assert_eq!(row[2].pos.y, 0.);
        assert!((row[0].pos.y + row[4].pos.y).abs() < 0.001);
        assert!((row[1].pos.y + row[3].pos.y).abs() < 0.001);
    }
    assert!(mesh.vertices.iter().any(|v| v.color.a() == 255));
    line.phase = 0.;
    assert!(
        pulse_mesh(&path, &line, Color32::WHITE, 1.)
            .vertices
            .is_empty()
    );
    line.phase = 0.99999;
    assert!(
        pulse_mesh(&path, &line, Color32::WHITE, 1.)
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
    );
    assert!(mesh.is_valid());
    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
    assert!(mesh.vertices.iter().any(|v| v.pos == points[2]));
}

#[test]
fn ambiguous_nics_and_unknown_endpoints_are_never_invented() {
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
    graph.sync(&t);
    graph.traffic = vec![rate(1000., None)];
    let targets = graph.traffic_targets(&t, &graph.scene(&t));
    assert_eq!(targets.len(), 1);
    assert_eq!(targets.keys().next().unwrap().from, "vm:b");
    graph.traffic[0].flow.destination.vm = None;
    assert!(graph.traffic_targets(&t, &graph.scene(&t)).is_empty());
}

#[test]
fn removed_connections_drain_without_moving_old_traffic_to_new_network() {
    let mut t = topology();
    let ctx = egui::Context::default();
    let mut graph = Graph::default();
    graph.traffic = vec![rate(1_000_000., Some(42))];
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

#[test]
fn focus_and_visibility_respect_declared_links() {
    let t = topology();
    let mut graph = Graph::default();
    graph.traffic = vec![rate(1000., None)];
    graph.focus("network:fabric", &t);
    graph.sync(&t);
    let targets = graph.traffic_targets(&t, &graph.scene(&t));
    assert_eq!(targets.len(), 2);
    assert!(targets.values().all(|line| line.path.len() == 2));
    graph.set_links_visible(
        &ResourceId::new(vmctl_viz_core::ResourceKind::Vm, "a"),
        false,
    );
    assert_eq!(graph.traffic_targets(&t, &graph.scene(&t)).len(), 1);
    graph.focus("network:other", &t);
    graph.sync(&t);
    assert!(graph.traffic_targets(&t, &graph.scene(&t)).is_empty());
}

#[test]
fn selection_only_paints_highlighted_traffic_including_during_afterglow() {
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
        graph.sync(t);
        let scene = graph.scene(t);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                let painter = ui.painter().clone();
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
    assert_eq!(paint(&mut graph, &t, 2.), 6);
    let representative = graph.scene(&t).endpoint("network:fabric").to_owned();
    let member = ["vm:a", "vm:b", "vm:c"]
        .into_iter()
        .find(|id| *id != representative)
        .unwrap();
    let previous = graph.traffic_lines.clone();
    for (selected, count) in [
        (Some(member), 2),
        (Some(representative.as_str()), 4),
        (Some("network:fabric"), 4),
        (Some("network:other"), 2),
        (Some("vm:isolated"), 0),
        (None, 6),
    ] {
        graph.selected = selected.map(str::to_owned);
        assert_eq!(paint(&mut graph, &t, 2.1), count, "selection: {selected:?}");
        assert_eq!(graph.traffic_lines.len(), 6);
    }
    // Selection only changes rendering: hidden streams still advance.
    for (key, line) in &graph.traffic_lines {
        assert_eq!(line.bytes, previous[key].bytes);
        assert_ne!(line.phase, previous[key].phase);
    }
    graph.traffic.clear();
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

#[test]
fn hover_uses_the_cable_segment_distance() {
    let points = [pos2(0., 0.), pos2(0., 10.), pos2(20., 10.)];
    assert_eq!(segment_distance(pos2(4., 5.), points[0], points[1]), 4.);
    assert_eq!(byte_rate(1024. * 1024.), "1.0 MiB/s");
}
