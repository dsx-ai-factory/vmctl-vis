// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Offline interaction audit; no backend, launcher, or provisioning actions.
use super::*;
use std::time::Instant;
use vmctl_vis_api::{NetworkEndpoint, NetworkFlow};
use vmctl_vis_core::{Document, ResourceKind, manifest};

fn frame(
    ctx: &egui::Context,
    graph: &mut Graph,
    source: &Arc<Topology>,
    counts: &BTreeMap<String, usize>,
    time: &mut f64,
) -> serde_json::Value {
    let begin = Instant::now();
    let visible = graph.cached_visible_topology_shared(source);
    *time += 0.05;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))),
            time: Some(*time),
            ..Default::default()
        },
        |ui| {
            graph.show(ui, &visible, counts, "");
        },
    );
    let paint_ms = begin.elapsed().as_secs_f64() * 1000.0;
    let tessellation = Instant::now();
    let primitives = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
    let tessellation_ms = tessellation.elapsed().as_secs_f64() * 1000.0;
    output.textures_delta.clear();
    serde_json::json!({"paint_ms":paint_ms,"tessellation_ms":tessellation_ms,"total_ms":paint_ms+tessellation_ms,"primitives":primitives.len(),"visible_nodes":visible.nodes.len(),"traffic_lines":graph.traffic_lines.len()})
}

fn rates(t: &Topology, limit: usize) -> Vec<crate::network::TrafficRate> {
    let nodes: std::collections::HashMap<_, _> = t
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    t.edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Nic)
        .filter_map(|edge| {
            let vm = nodes.get(edge.from.as_str())?;
            let network = nodes.get(edge.to.as_str())?;
            (vm.kind == NodeKind::Machine && is_network(network.kind)).then_some((*vm, *network))
        })
        .take(limit)
        .enumerate()
        .map(|(index, (vm, network))| {
            let endpoint = NetworkEndpoint {
                vm: Some(vm.name.clone()),
                binding: None,
                mac: String::new(),
                ip: None,
                port: None,
            };
            crate::network::TrafficRate {
                flow: NetworkFlow {
                    id: index as u64,
                    network: network.name.clone(),
                    first_seen_ms: 0,
                    last_seen_ms: 1000,
                    source: endpoint.clone(),
                    destination: endpoint,
                    protocol: "TCP".into(),
                    vni: Some(5000 + (index % 16) as u32),
                    outer_source: None,
                    outer_destination: None,
                    packets: 100,
                    bytes: 100_000,
                },
                related: None,
                bytes_per_second: 1_000_000.0,
                packets_per_second: 1000.0,
            }
        })
        .collect()
}

#[test]
#[ignore]
fn profile_stack_interactions() {
    #[cfg(feature = "profile")]
    let _capture = crate::performance::native_capture();
    let path = std::env::var("VMCTL_VIS_PROFILE_STACK").expect("VMCTL_VIS_PROFILE_STACK");
    let frames: usize = std::env::var("VMCTL_VIS_PROFILE_FRAMES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5)
        .clamp(2, 30);
    let document = Document::load(std::path::Path::new(&path)).unwrap();
    let source = Arc::new(manifest::topology(&document));
    let counts = source.nic_counts();
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut base = Graph::default();
    base.prepare_topology(&source);
    let initial = frame(&ctx, &mut base, &source, &counts, &mut time);
    let machine = source
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Machine)
        .unwrap()
        .id
        .clone();
    let resources: Vec<_> = source
        .nodes
        .iter()
        .flat_map(|node| &node.resources)
        .filter(|id| id.kind == ResourceKind::Vm)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let network = source
        .edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Nic)
        .fold(BTreeMap::<String, usize>::new(), |mut n, edge| {
            *n.entry(edge.to.clone()).or_default() += 1;
            n
        })
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .unwrap()
        .0;
    let flows = rates(&source, 700);
    let mut cases = Vec::new();
    for name in [
        "fit",
        "selected-visible",
        "regex-dim",
        "regex-inverse-hide",
        "multiselect",
        "links-hidden",
        "dependencies",
        "buses",
        "buses-all",
        "buses-regex-hide",
        "buses-all-regex-hide",
        "network-focused",
        "rack-drag",
        "traffic-one",
        "traffic-sparse",
        "traffic-bulk",
        "traffic-afterglow",
    ] {
        let mut graph = base.clone();
        let started = Instant::now();
        match name {
            "selected-visible" => {
                graph.selected = Some(machine.clone());
                graph.reveal = Some(machine.clone());
            }
            "regex-dim" => graph.select_names("dpu-[0-9]+$", OtherNodes::Dim, false),
            "regex-inverse-hide" => graph.select_names("bmc", OtherNodes::Hide, true),
            "multiselect" => graph
                .select_resources(&resources, OtherNodes::Dim, false, &source)
                .unwrap(),
            "links-hidden" => graph.set_resources_links_visible(&resources, false),
            "dependencies" => graph.show_dependencies = true,
            "buses" | "buses-all" => {
                graph.set_network_layout(NetworkLayout::Buses);
                graph.set_show_all_networks(name == "buses-all");
            }
            "buses-regex-hide" | "buses-all-regex-hide" => {
                graph.set_network_layout(NetworkLayout::Buses);
                graph.set_show_all_networks(name == "buses-all-regex-hide");
                graph.select_names("^(dpu|host|data|fabric)", OtherNodes::Hide, false);
            }
            "network-focused" => graph.focus(&network, &source),
            "traffic-one" | "traffic-sparse" | "traffic-bulk" | "traffic-afterglow" => {
                graph.traffic = flows[..flows.len().min(match name {
                    "traffic-one" => 1,
                    "traffic-sparse" => 16,
                    _ => 700,
                })]
                    .to_vec()
            }
            _ => {}
        }
        let transition_frame = frame(&ctx, &mut graph, &source, &counts, &mut time);
        let transition_ms = started.elapsed().as_secs_f64() * 1000.0;
        if name == "traffic-afterglow" {
            // Warm visible pulse opacity before removing the observed rates.
            frame(&ctx, &mut graph, &source, &counts, &mut time);
            assert!(!graph.traffic_lines.is_empty());
            graph.traffic.clear();
        }
        let mut samples = Vec::new();
        for _ in 0..frames {
            profiling::scope!("benchmark.interaction_frame", name);
            if name == "rack-drag" {
                let scene = graph.scene(&source, &counts);
                graph.move_rack_group(
                    &scene.groups[scene.groups.len() / 2],
                    &scene,
                    vec2(2.0, 0.0),
                );
            } else {
                graph.pan.x += 1.0;
            }
            samples.push(frame(&ctx, &mut graph, &source, &counts, &mut time));
        }
        let visibility_started = Instant::now();
        let visible_resources = resources
            .iter()
            .filter(|id| graph.resource_visible(id, &source))
            .count();
        cases.push(serde_json::json!({"case":name,"transition_ms":transition_ms,"transition_frame":transition_frame,"frames":samples,"resource_visibility_ms":visibility_started.elapsed().as_secs_f64()*1000.0,"visible_resources":visible_resources}));
    }
    println!(
        "{}",
        serde_json::json!({"manifest":path,"nodes":source.nodes.len(),"edges":source.edges.len(),"initial":initial,"cases":cases})
    );
}

#[test]
#[ignore]
fn profile_stack_exports() {
    let path = std::env::var("VMCTL_VIS_PROFILE_STACK").expect("VMCTL_VIS_PROFILE_STACK");
    let document = Document::load(std::path::Path::new(&path)).unwrap();
    let t = Arc::new(manifest::topology(&document));
    let counts = t.nic_counts();
    let mut graph = Graph::default();
    graph.prepare_topology(&t);
    graph.sync(&t, &counts);
    graph.scene(&t, &counts);
    let directory = std::env::var("VMCTL_VIS_PROFILE_EXPORT_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    if let Some(directory) = &directory {
        std::fs::create_dir_all(directory).unwrap();
    }
    let mut results = Vec::new();
    for format in [
        export::Format::Mermaid,
        export::Format::Svg,
        export::Format::Png,
    ] {
        let start = Instant::now();
        let output = graph.render(&t, format, export::Options::default());
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        match output {
            Ok(bytes) => {
                assert!(!bytes.is_empty());
                if let Some(directory) = &directory {
                    std::fs::write(
                        directory.join(format!("graph.{}", format.extension())),
                        &bytes,
                    )
                    .unwrap();
                }
                results
                    .push(serde_json::json!({"format":format.label(),"ms":ms,"bytes":bytes.len()}));
            }
            Err(error) => {
                let error = error.to_string();
                assert!(
                    format == export::Format::Png && error.contains("64 megapixels"),
                    "unexpected export failure: {error}"
                );
                results.push(serde_json::json!({"format":format.label(),"ms":ms,"error":error}));
            }
        }
    }
    println!(
        "{}",
        serde_json::json!({"manifest":path,"nodes":t.nodes.len(),"edges":t.edges.len(),"exports":results})
    );
}
