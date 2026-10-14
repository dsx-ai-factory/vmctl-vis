use super::*;
use vmctl_viz_core::{Document, ResourceKind, manifest, schema};

#[test]
fn hiding_resources_reflows_the_remaining_graph_and_restores_connections() {
    let mut doc = vmctl_viz_core::demo().unwrap();
    let before = doc.config.clone();
    let t = manifest::topology(&doc);
    let mut graph = Graph::default();
    graph.sync(&t);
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
    graph.sync(&visible);
    assert!(graph.selected.is_none());
    let mut expected = Graph::default();
    expected.sync(&visible);
    assert_eq!(graph.positions, expected.positions);
    assert!(graph.fit);

    graph.set_visible(&id, true);
    let restored = graph.visible_topology(&t);
    assert_eq!(restored.nodes.len(), t.nodes.len());
    assert_eq!(restored.edges.len(), t.edges.len());
    graph.sync(&restored);
    assert!(graph.scene(&restored).cards.contains_key("vm:gateway"));
    for resource in doc.resources() {
        graph.set_visible(&resource, false);
    }
    let empty = graph.visible_topology(&t);
    empty.validate().unwrap();
    assert!(empty.nodes.is_empty());
    assert!(empty.edges.is_empty());
    graph.sync(&empty);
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
    let t = manifest::topology(&vmctl_viz_core::demo().unwrap());
    let mut graph = Graph::default();
    graph.sync(&t);
    graph.focus("network:admin", &t);
    graph.sync(&t);
    graph.set_visible(&ResourceId::new(ResourceKind::Vm, "controller"), false);
    let visible = graph.visible_topology(&t);
    graph.sync(&visible);
    assert_eq!(graph.focused.as_deref(), Some("network:admin"));
    let scene = graph.scene(&visible);
    assert!(!scene.cards.contains_key("vm:controller"));
    assert!(
        scene
            .ports
            .iter()
            .all(|p| !p.edge.starts_with("nic:controller:"))
    );
    let mut expected = Graph::default();
    expected.focus("network:admin", &visible);
    expected.sync(&visible);
    assert_eq!(graph.focus_positions, expected.focus_positions);

    graph.set_visible(&ResourceId::new(ResourceKind::Network, "admin"), false);
    let visible = graph.visible_topology(&t);
    graph.sync(&visible);
    assert!(graph.focused.is_none());
    assert!(graph.selected.is_none());
    assert!(!graph.scene(&visible).bands.contains_key("network:admin"));
    assert!(graph.fit);
    let mut expected = Graph::default();
    expected.sync(&visible);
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
