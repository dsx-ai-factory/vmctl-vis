// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use vmctl_vis_core::{Document, ResourceKind, manifest, schema};

#[test]
fn name_regex_removes_matches_and_orphans_and_reflows_both_layouts() {
    let doc = crate::test_support::document();
    let t = manifest::topology(&doc);
    for mode in [NetworkLayout::Compact, NetworkLayout::Buses] {
        let mut graph = Graph::default();
        graph.set_network_layout(mode);
        graph.sync(&t, &t.nic_counts());
        graph.selected = Some("vm:gateway".into());
        for position in graph.positions.values_mut() {
            *position += vec2(4000.0, 2000.0);
        }
        graph.hide_names("^gateway$|^worker-".into());
        let visible = graph.visible_topology(&t);
        visible.validate().unwrap();
        assert!(visible.node("vm:gateway").is_none());
        assert!(visible.node("egress:gateway").is_none());
        assert!(visible.node("vm:worker-01").is_none());
        assert!(visible.node("vm:controller").is_some());
        graph.sync(&visible, &t.nic_counts());
        assert!(graph.selected.is_none());
        assert!(graph.fit);
        let mut expected = Graph::default();
        expected.set_network_layout(mode);
        expected.sync(&visible, &t.nic_counts());
        assert_eq!(graph.positions, expected.positions);
        graph.hide_names(String::new());
        let restored = graph.visible_topology(&t);
        assert_eq!(restored.nodes.len(), t.nodes.len());
        assert_eq!(restored.edges.len(), t.edges.len());
    }
    assert!(!doc.dirty());
    assert!(!doc.can_undo());
}

#[test]
fn name_regex_invalid_edits_preserve_last_valid_filter_and_manual_hiding() {
    let t = manifest::topology(&crate::test_support::document());
    let mut graph = Graph::default();
    graph.set_visible(&ResourceId::new(ResourceKind::Vm, "controller"), false);
    graph.hide_names("gateway".into());
    graph.hide_names("[".into());
    assert!(graph.visible_topology(&t).node("vm:gateway").is_none());
    graph.hide_names(String::new());
    let visible = graph.visible_topology(&t);
    assert!(visible.node("vm:gateway").is_some());
    assert!(visible.node("vm:controller").is_none());

    graph.hide_names(".*".into());
    let empty = graph.visible_topology(&t);
    empty.validate().unwrap();
    assert!(empty.nodes.is_empty());
    assert!(empty.edges.is_empty());
    graph.clear_document();
    assert_eq!(graph.visible_topology(&t).nodes.len(), t.nodes.len());
}

#[test]
fn name_regex_matches_names_including_derived_nodes_and_new_resources() {
    let mut doc = crate::test_support::document();
    let original = manifest::topology(&doc);
    let mut graph = Graph::default();
    // Resource IDs and fields are not part of a name match.
    graph.hide_names("^vm:|VM declaration".into());
    assert_eq!(
        graph.visible_topology(&original).nodes.len(),
        original.nodes.len()
    );
    graph.hide_names("GATEWAY".into());
    assert!(
        graph
            .visible_topology(&original)
            .node("vm:gateway")
            .is_some()
    );
    graph.hide_names("(?i)GATEWAY".into());
    assert!(
        graph
            .visible_topology(&original)
            .node("vm:gateway")
            .is_none()
    );

    let id = doc.create(ResourceKind::Vm).unwrap();
    let renamed = doc.rename(&id, "new-bmc").unwrap();
    graph.hide_names("bmc".into());
    let t = manifest::topology(&doc);
    assert!(graph.visible_topology(&t).node("vm:new-bmc").is_none());
    assert!(!graph.resource_visible(&renamed, &t));

    let derived = original
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Egress)
        .unwrap();
    graph.hide_names(format!("^{}$", regex::escape(&derived.name)));
    let visible = graph.visible_topology(&original);
    visible.validate().unwrap();
    assert!(visible.node(&derived.id).is_none());
    assert!(visible.node("vm:gateway").is_some());
}

#[test]
fn name_regex_preserves_explicit_reveal_until_filter_changes_and_exits_hidden_focus() {
    let t = manifest::topology(&crate::test_support::document());
    let mut graph = Graph::default();
    let resource = ResourceId::new(ResourceKind::Vm, "controller");
    graph.hide_names("controller".into());
    assert!(!graph.resource_visible(&resource, &t));
    graph.select_resource(Some(&resource), &t);
    assert_eq!(graph.selected.as_deref(), Some("vm:controller"));
    assert!(graph.resource_visible(&resource, &t));
    graph.set_visible(&resource, false);
    assert!(graph.visible_topology(&t).node("vm:controller").is_none());
    graph.set_resource_visible(&resource, true, &t);
    assert!(graph.visible_topology(&t).node("vm:controller").is_some());
    graph.hide_names("^controller$".into());
    assert!(!graph.resource_visible(&resource, &t));
    let visible = graph.visible_topology(&t);
    graph.sync(&visible, &t.nic_counts());
    graph.positions.get_mut("vm:gateway").unwrap().x += 200.0;
    let positions = graph.positions.clone();
    graph.fit = false;
    graph.select_resource(Some(&ResourceId::new(ResourceKind::Vm, "gateway")), &t);
    assert_eq!(graph.positions, positions);
    assert!(!graph.fit);
    graph.focus("network:admin", &t);
    graph.hide_names("^admin$".into());
    let visible = graph.visible_topology(&t);
    graph.sync(&visible, &t.nic_counts());
    assert!(graph.focused.is_none());
    assert!(graph.fit);
}

#[test]
fn name_regex_matches_network_names_and_keeps_alias_controls_consistent() {
    let doc = Document::new(
        schema::from_yaml(
            r#"
version: "0.6"
name: aliases
networks:
  management: {name: bmc, link: {interface: eth0}}
  other: {link: {interface: eth0}}
vms:
  machine: {image: base, nics: [{network: management}, {network: other}]}
"#,
        )
        .unwrap(),
        "/tmp".into(),
    );
    let t = manifest::topology(&doc);
    let alias = ResourceId::new(ResourceKind::Network, "management");
    let mut graph = Graph::default();
    graph.hide_names("^bmc$".into());
    let visible = graph.visible_topology(&t);
    visible.validate().unwrap();
    assert!(visible.node("network:bmc").is_none());
    assert!(visible.node("interface:eth0").is_some());
    assert!(!graph.resource_visible(&alias, &t));
    graph.set_resource_visible(&alias, true, &t);
    assert!(graph.resource_visible(&alias, &t));
    assert!(graph.visible_topology(&t).node("network:bmc").is_some());
    graph.hide_names("^eth0$".into());
    assert!(graph.resource_visible(&alias, &t));
    assert!(graph.visible_topology(&t).node("interface:eth0").is_none());
}

#[test]
fn hiding_resources_reflows_the_remaining_graph_and_restores_connections() {
    let mut doc = crate::test_support::document();
    let before = doc.config.clone();
    let t = manifest::topology(&doc);
    let mut graph = Graph::default();
    graph.sync(&t, &t.nic_counts());
    // A visibility change must discard even manually positioned gaps.
    for p in graph.positions.values_mut() {
        *p += vec2(4000.0, 2000.0);
    }
    let id = ResourceId::new(ResourceKind::Vm, "gateway");
    graph.selected = Some("vm:gateway".into());
    graph.set_visible(&id, false);
    let visible = graph.visible_topology(&t);
    visible.validate().unwrap();
    assert!(visible.node("vm:gateway").is_none());
    assert!(visible.node("egress:gateway").is_none());
    assert!(
        visible
            .edges
            .iter()
            .all(|e| e.from != "vm:gateway" && e.to != "vm:gateway")
    );
    graph.sync(&visible, &t.nic_counts());
    assert!(graph.selected.is_none());
    let mut expected = Graph::default();
    expected.sync(&visible, &t.nic_counts());
    assert_eq!(graph.positions, expected.positions);
    assert!(graph.fit);

    graph.set_visible(&id, true);
    let restored = graph.visible_topology(&t);
    assert_eq!(restored.nodes.len(), t.nodes.len());
    assert_eq!(restored.edges.len(), t.edges.len());
    graph.sync(&restored, &t.nic_counts());
    assert!(
        graph
            .scene(&restored, &t.nic_counts())
            .cards
            .contains_key("vm:gateway")
    );
    for resource in doc.resources() {
        graph.set_visible(&resource, false);
    }
    let empty = graph.visible_topology(&t);
    empty.validate().unwrap();
    assert!(empty.nodes.is_empty());
    assert!(empty.edges.is_empty());
    graph.sync(&empty, &t.nic_counts());
    assert!(graph.positions.is_empty());
    assert_eq!(doc.config, before);
    assert!(!doc.dirty());
    assert!(!doc.can_undo());

    // New declarations remain visible; hiding does not edit document history.
    let new = doc.create(ResourceKind::Vm).unwrap();
    assert!(graph.is_visible(&new));
}

#[test]
fn hiding_focus_members_and_networks_reflows_both_views() {
    let t = manifest::topology(&crate::test_support::document());
    let mut graph = Graph::default();
    graph.sync(&t, &t.nic_counts());
    graph.focus("network:admin", &t);
    graph.sync(&t, &t.nic_counts());
    graph.set_visible(&ResourceId::new(ResourceKind::Vm, "controller"), false);
    let visible = graph.visible_topology(&t);
    graph.sync(&visible, &t.nic_counts());
    assert_eq!(graph.focused.as_deref(), Some("network:admin"));
    let scene = graph.scene(&visible, &t.nic_counts());
    assert!(!scene.cards.contains_key("vm:controller"));
    assert!(
        scene
            .ports
            .iter()
            .all(|p| !p.edge.starts_with("nic:controller:"))
    );
    let mut expected = Graph::default();
    expected.focus("network:admin", &visible);
    expected.sync(&visible, &t.nic_counts());
    assert_eq!(graph.focus_positions, expected.focus_positions);

    graph.set_visible(&ResourceId::new(ResourceKind::Network, "admin"), false);
    let visible = graph.visible_topology(&t);
    graph.sync(&visible, &t.nic_counts());
    assert!(graph.focused.is_none());
    assert!(graph.selected.is_none());
    assert!(
        !graph
            .scene(&visible, &t.nic_counts())
            .bands
            .contains_key("network:admin")
    );
    assert!(graph.fit);
    let mut expected = Graph::default();
    expected.sync(&visible, &t.nic_counts());
    assert_eq!(graph.positions, expected.positions);
}

#[test]
fn aliases_and_shared_host_interfaces_follow_remaining_visible_owners() {
    let mut doc = Document::new(
        schema::from_yaml(
            r#"
version: "0.6"
name: visibility
networks:
  first: {link: {interface: eth0}}
  second: {link: {interface: eth0}}
  alias: {name: first}
vms:
  machine: {image: base, nics: [{network: first}, {network: second}]}
"#,
        )
        .unwrap(),
        "/tmp".into(),
    );
    let t = manifest::topology(&doc);
    let mut graph = Graph::default();
    let first = ResourceId::new(ResourceKind::Network, "first");
    graph.set_visible(&first, false);
    assert!(graph.visible_topology(&t).node("network:first").is_some());
    graph.set_visible(&ResourceId::new(ResourceKind::Network, "alias"), false);
    let visible = graph.visible_topology(&t);
    visible.validate().unwrap();
    assert!(visible.node("network:first").is_none());
    assert!(visible.node("interface:eth0").is_some());
    graph.selected = Some("interface:eth0".into());
    assert_eq!(
        graph.selected_resource(&visible, Some(&first)),
        Some(ResourceId::new(ResourceKind::Network, "second"))
    );
    assert!(
        visible
            .edges
            .iter()
            .any(|e| e.from == "network:second" && e.to == "interface:eth0")
    );
    graph.set_visible(&ResourceId::new(ResourceKind::Network, "second"), false);
    assert!(graph.visible_topology(&t).node("interface:eth0").is_none());

    let renamed = doc.rename(&first, "renamed").unwrap();
    graph.remap_resource(&first, &renamed);
    assert!(!graph.is_visible(&renamed));
    assert!(
        graph
            .visible_topology(&manifest::topology(&doc))
            .node("network:renamed")
            .is_none()
    );
    graph.set_visible(&renamed, true);
    assert!(
        graph
            .visible_topology(&manifest::topology(&doc))
            .node("network:renamed")
            .is_some()
    );
}

#[test]
fn connection_visibility_filters_both_endpoints_and_every_edge_kind_without_relayout() {
    let doc = Document::new(
        schema::from_yaml(
            r#"
version: "0.1"
name: connections
networks:
  admin: {link: {interface: eth0}}
  fabric: {}
images:
  base: {build: .}
devices:
  switch: {image: device}
volumes:
  data: {size: 1GiB}
vms:
  router:
    image: base
    nics: [{network: admin}, {network: fabric}]
    devices:
      uplink: {source: switch, port: port0, network: fabric}
    volumes: [{source: data}]
    depends_on: [worker]
    power_target: worker
    allow_egress: true
  worker: {image: base, nics: []}
"#,
        )
        .unwrap(),
        "/tmp".into(),
    );
    let t = manifest::topology(&doc);
    let mut graph = Graph {
        show_dependencies: true,
        ..Graph::default()
    };
    graph.sync(&t, &t.nic_counts());
    graph.positions.get_mut("vm:router").unwrap().x += 123.0;
    graph.sync(&t, &t.nic_counts());
    graph.fit = false;
    let positions = graph.positions.clone();
    for (kind, name, node) in [
        (ResourceKind::Vm, "router", "vm:router"),
        (ResourceKind::Vm, "worker", "vm:worker"),
        (ResourceKind::Network, "admin", "network:admin"),
        (ResourceKind::Device, "switch", "device:switch"),
        (ResourceKind::Volume, "data", "volume:data"),
        (ResourceKind::Image, "base", "image:base"),
    ] {
        let resource = ResourceId::new(kind, name);
        graph.set_links_visible(&resource, false);
        assert!(t.edges.iter().any(|e| e.from == node || e.to == node));
        for edge in &t.edges {
            assert_eq!(
                graph.edge_visible(edge, &t),
                edge.from != node && edge.to != node,
                "{name}: {}",
                edge.id
            );
        }
        let visible = graph.visible_topology(&t);
        assert_eq!(visible.nodes.len(), t.nodes.len());
        assert_eq!(visible.edges.len(), t.edges.len());
        graph.sync(&visible, &t.nic_counts());
        assert_eq!(graph.positions, positions);
        assert!(!graph.fit);
        graph.set_links_visible(&resource, true);
        assert!(t.edges.iter().all(|e| graph.edge_visible(e, &t)));
    }
    assert!(!doc.dirty());
    assert!(!doc.can_undo());
}

#[test]
fn connection_visibility_combines_endpoint_controls_and_survives_rename() {
    let mut doc = crate::test_support::document();
    let t = manifest::topology(&doc);
    let mut graph = Graph::default();
    let vm = ResourceId::new(ResourceKind::Vm, "controller");
    let network = ResourceId::new(ResourceKind::Network, "admin");
    let edge = t
        .edges
        .iter()
        .find(|e| e.from == "vm:controller" && e.to == "network:admin")
        .unwrap();
    graph.set_links_visible(&vm, false);
    graph.set_links_visible(&network, false);
    graph.set_links_visible(&vm, true);
    assert!(!graph.edge_visible(edge, &t));
    graph.set_links_visible(&network, true);
    assert!(graph.edge_visible(edge, &t));

    graph.set_links_visible(&vm, false);
    graph.set_visible(&vm, false);
    graph.select_resource(Some(&vm), &t);
    assert!(graph.is_visible(&vm));
    assert!(!graph.links_visible(&vm));
    let renamed = doc.rename(&vm, "renamed").unwrap();
    graph.remap_resource(&vm, &renamed);
    assert!(!graph.links_visible(&renamed));
    let t = manifest::topology(&doc);
    assert!(
        t.edges
            .iter()
            .filter(|e| e.from == "vm:renamed" || e.to == "vm:renamed")
            .all(|e| !graph.edge_visible(e, &t))
    );
}

#[test]
fn hiding_alias_connections_does_not_hide_other_networks_shared_host_links() {
    let doc = Document::new(
        schema::from_yaml(
            r#"
version: "0.6"
name: shared
networks:
  first: {link: {interface: eth0}}
  second: {link: {interface: eth0}}
  alias: {name: first}
vms:
  machine: {image: base, nics: [{network: first}, {network: second}]}
"#,
        )
        .unwrap(),
        "/tmp".into(),
    );
    let t = manifest::topology(&doc);
    let mut graph = Graph::default();
    for name in ["first", "alias"] {
        let resource = ResourceId::new(ResourceKind::Network, name);
        graph.set_links_visible(&resource, false);
        for edge in &t.edges {
            assert_eq!(
                graph.edge_visible(edge, &t),
                edge.from != "network:first" && edge.to != "network:first"
            );
        }
        graph.set_links_visible(&resource, true);
    }
}
