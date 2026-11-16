// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};
use vmctl_vis_core::{Document, ResourceId, ResourceKind, manifest, schema::*};
fn fixture() -> Document {
    Document::new(
        from_yaml(include_str!("fixtures/complete.yaml")).unwrap(),
        PathBuf::from("/project"),
    )
}
#[test]
fn tutorial_manifests_parse_and_topologies_validate() {
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut checked = 0;
    for entry in std::fs::read_dir(examples).unwrap() {
        let path = entry.unwrap().path().join("vm.yaml");
        if path.is_file() {
            let document = Document::load(&path).unwrap();
            manifest::topology(&document).validate().unwrap();
            checked += 1;
        }
    }
    assert!(checked > 0, "no tutorial manifests found");
}
#[test]
fn resource_reads_preserve_wire_values_and_order_without_whole_document_serialization() {
    let mut doc = fixture();
    // Ensure every resource kind participates, including legacy images.
    for kind in ResourceKind::ALL {
        doc.create(kind).unwrap();
    }
    let wire = serde_json::to_value(&doc.config).unwrap();
    let expected: Vec<_> = ResourceKind::ALL
        .into_iter()
        .flat_map(|kind| {
            wire[kind.collection()]
                .as_object()
                .unwrap()
                .keys()
                .map(move |name| ResourceId::new(kind, name))
        })
        .collect();
    assert_eq!(doc.resources(), expected);
    for id in expected {
        assert_eq!(
            doc.resource(&id).unwrap(),
            wire[id.kind.collection()][&id.name]
        );
    }
    for kind in ResourceKind::ALL {
        assert!(
            doc.resource(&ResourceId::new(kind, "not-present"))
                .is_none()
        );
    }
}

#[test]
fn typed_resource_edits_are_atomic_preserve_other_fields_and_support_history() {
    for (kind, value) in [
        (
            ResourceKind::Vm,
            serde_json::json!({"image":"updated", "nics":[], "cpus":4}),
        ),
        (ResourceKind::Network, serde_json::json!({"mtu":9000})),
        (
            ResourceKind::Device,
            serde_json::json!({"image":"updated", "parameters":{"ports":"32"}}),
        ),
        (ResourceKind::Volume, serde_json::json!({"size":"9GiB"})),
        (
            ResourceKind::Image,
            serde_json::json!({"build":"./updated"}),
        ),
    ] {
        let mut doc = fixture();
        let id = doc.create(kind).unwrap();
        let before = doc.config.clone();
        let mut expected = serde_json::to_value(&before).unwrap();
        expected[kind.collection()][&id.name] = value.clone();
        let expected: StackConfig = serde_json::from_value(expected).unwrap();
        doc.replace_resource(&id, value).unwrap();
        assert_eq!(doc.config, expected);
        doc.undo();
        assert_eq!(doc.config, before);
        assert!(doc.replace_resource(&id, serde_json::json!(true)).is_err());
        assert_eq!(doc.config, before);
        assert!(doc.can_redo(), "failed edit must preserve redo history");
        doc.redo();
        assert_eq!(doc.config, expected);
        assert!(
            doc.replace_resource(&ResourceId::new(kind, "missing"), serde_json::json!({}))
                .is_err()
        );
        assert_eq!(doc.config, expected);
    }
}
#[test]
fn complete_wire_schema_round_trips_without_field_loss() {
    let yaml = include_str!("fixtures/complete.yaml");
    let typed = from_yaml(yaml).unwrap();
    let exported = vmctl_vis_core::document_yaml(&typed).unwrap();
    assert_eq!(typed, from_yaml(&exported).unwrap());
    let before: serde_yaml_ng::Value = serde_yaml_ng::from_str(yaml).unwrap();
    let after: serde_yaml_ng::Value = serde_yaml_ng::from_str(&exported).unwrap();
    assert_eq!(before, after);
    let vm = &typed.vms["main"];
    assert!(matches!(vm.image, VmImage::Build(_)));
    assert!(matches!(vm.env["TOKEN"], EnvValue::Host(_)));
    assert!(matches!(
        vm.probes.as_ref().unwrap().health,
        Some(Probe::Disabled(_))
    ));
    assert_eq!(typed.vms["other"].nics, Some(vec![]));
}
#[test]
fn legacy_images_and_string_unions_round_trip() {
    let c = from_yaml(
        "images: {app: {build: ./image}}\nvms: {host: {image: app, firmware: ./fw.fd}}\n",
    )
    .unwrap();
    assert_eq!(
        c,
        from_yaml(&vmctl_vis_core::document_yaml(&c).unwrap()).unwrap()
    );
}
#[test]
fn native_device_uplinks_round_trip_and_appear_in_topology() {
    let yaml = include_str!("fixtures/native-uplinks.yaml");
    let config = from_yaml(yaml).unwrap();
    let exported = vmctl_vis_core::document_yaml(&config).unwrap();
    assert_eq!(
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(yaml).unwrap(),
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&exported).unwrap()
    );
    let t = manifest::topology(&Document::new(config, PathBuf::from("/lab")));
    t.validate().unwrap();
    let uplinks: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.kind == vmctl_vis_core::EdgeKind::Nic)
        .collect();
    assert_eq!(uplinks.len(), 3);
    assert_eq!(
        uplinks.iter().filter(|e| e.to == "network:fabric").count(),
        2
    );
    assert!(
        uplinks
            .iter()
            .all(|e| e.from.starts_with("device:") && !e.label.starts_with("NIC "))
    );
    let primary = uplinks
        .iter()
        .find(|e| e.id == "device-nic:dpu:primary")
        .unwrap();
    assert_eq!(primary.from, "device:built");
    assert!(
        t.edges
            .iter()
            .any(|e| e.id == "binding:dpu:primary" && e.from == "vm:dpu" && e.to == "device:built")
    );
    assert_eq!(t.nic_counts()["vm:dpu"], 0);
    assert_eq!(t.nic_counts()["device:built"], 2);
    assert_eq!(t.nic_counts()["device:packaged"], 1);
    assert!(
        primary
            .fields
            .iter()
            .any(|f| f.label == "Device" && f.value == "built")
    );
    assert!(
        primary
            .fields
            .iter()
            .any(|f| f.label == "Port" && f.value == "dpu")
    );
    assert_eq!(
        t.node("network:outside").unwrap().kind,
        vmctl_vis_core::NodeKind::ExternalNetwork
    );
}
#[test]
fn nic_counts_and_display_include_connections_without_counting_other_edges() {
    let doc = Document::from_upload(
        "counts.yaml",
        br#"
version: '0.6'
networks: {shared: {}}
devices: {switch: {image: device}}
volumes: {data: {size: 1G}}
vms:
  idle: {image: base, nics: []}
  connected:
    image: base
    nics: [{network: shared}, {network: shared}]
    devices:
      uplink: {source: switch, port: port0, network: outside}
      bare: {source: switch, port: port1}
      empty: {source: switch, port: port2, network: ''}
    volumes: [{source: data}]
    depends_on: [idle]
    power_target: idle
    allow_egress: true
"#,
    )
    .unwrap();
    let t = manifest::topology(&doc);
    t.validate().unwrap();
    let counts = t.nic_counts();
    for node in &t.nodes {
        let expected = match node.id.as_str() {
            "vm:connected" => 2,
            "device:switch" => 1,
            _ => 0,
        };
        assert_eq!(counts[&node.id], expected, "{}", node.id);
        if node.kind == vmctl_vis_core::NodeKind::Machine {
            let field = node
                .fields
                .iter()
                .find(|f| f.label == "Managed NICs")
                .unwrap();
            assert_eq!(field.value, expected.to_string());
        }
    }
}

#[test]
fn native_device_uplinks_participate_in_network_edits() {
    let config = from_yaml(include_str!("fixtures/native-uplinks.yaml")).unwrap();
    let mut doc = Document::new(config, PathBuf::from("/lab"));
    let before = doc.config.clone();
    let id = ResourceId::new(ResourceKind::Network, "uplink");
    assert!(doc.delete(&id).is_err());
    let renamed = doc.rename(&id, "renamed").unwrap();
    let vm = doc
        .resource(&ResourceId::new(ResourceKind::Vm, "dpu"))
        .unwrap();
    assert_eq!(vm["devices"]["primary"]["network"], "renamed");
    assert_eq!(vm["devices"]["secondary"]["network"], "renamed");
    assert_eq!(vm["devices"]["external"]["network"], "outside");
    assert!(doc.delete(&renamed).is_err());
    doc.undo();
    assert_eq!(doc.config, before);
}
#[test]
fn nic_slot_editor_accepts_the_33_port_tor() {
    let schema = json_schema();
    assert_eq!(
        schema["$defs"]["VmConfig"]["properties"]["max_nic_slots"]["maximum"],
        33
    );
}
#[test]
fn unknown_fields_bad_unions_and_coerced_strings_are_rejected() {
    for yaml in [
        "name: test\nfuture: 1",
        "vms: {host: {image: tag, future: true}}",
        "vms: {host: {image: {build: {path: ., unknown: true}}}}",
        "vms: {host: {image: tag, env: {KEY: {value: x, valueFrom: {env: HOST}}}}}",
        "vms: {host: {image: tag, env: {KEY: {value: true}}}}",
        "devices: {device: {image: a, build: .}}",
        "devices: {device: {image: a, parameters: {num_vfs: 16}}}",
        "devices: {device: {build: ., parameters: {enabled: true}}}",
        "vms: {host: {image: tag, devices: {nic: {source: a, port: dpu, network: true}}}}",
        "version: 0.6",
        "name: a\n---\nname: b",
        "vms: {host: {image: tag, firmware: {image: fw, typo: x}}}",
    ] {
        assert!(from_yaml(yaml).is_err(), "accepted {yaml}");
    }
}
#[test]
fn nil_and_empty_nics_follow_format_specific_rules() {
    for (version, field, expected) in [
        ("0.6", "", 1),
        ("0.6", ", nics: null", 1),
        ("0.6", ", nics: []", 0),
        ("0.5", ", nics: []", 1),
    ] {
        let c = from_yaml(&format!(
            "version: '{version}'\nvms: {{host: {{image: tag{field}}}}}"
        ))
        .unwrap();
        let d = Document::new(c, PathBuf::from("/lab"));
        let t = manifest::topology(&d);
        assert_eq!(t.edges.len(), expected);
        assert_eq!(
            t.nodes.iter().filter(|n| n.id == "network:default").count(),
            expected
        );
    }
}
#[test]
fn topology_preserves_aliases_slots_resource_types_and_missing_refs() {
    let d = fixture();
    let t = manifest::topology(&d);
    t.validate().unwrap();
    assert!(t.node("network:shared").is_some());
    assert!(t.node("network:ext").is_none());
    assert!(
        t.edges
            .iter()
            .any(|e| e.id == "nic:main:1" && e.to == "network:shared")
    );
    for id in [
        "device:built",
        "volume:disk",
        "interface:eth9",
        "egress:main",
    ] {
        assert!(t.node(id).is_some());
    }
    assert!(!serde_json::to_string(&t).unwrap().contains("HOST_TOKEN"));
    let mut d = fixture();
    d.config
        .vms
        .get_mut("main")
        .unwrap()
        .depends_on
        .push("missing".into());
    let t = manifest::topology(&d);
    assert!(!t.diagnostics.is_empty());
    assert_eq!(
        t.node("vm:missing").unwrap().kind,
        vmctl_vis_core::NodeKind::Missing
    );
    t.validate().unwrap();
}
#[test]
fn default_network_is_never_resolved_through_a_local_alias() {
    let c=from_yaml("version: '0.6'\nnetworks: {default: {name: custom, external: true}}\nvms: {host: {image: tag}}\n").unwrap();
    let t = manifest::topology(&Document::new(c, PathBuf::from("/lab")));
    assert!(t.node("network:custom").is_some());
    assert_eq!(t.edges[0].to, "network:default");
}
#[test]
fn edits_rename_references_and_undo_as_one_transaction() {
    let mut d = fixture();
    let before = d.config.clone();
    d.rename(&ResourceId::new(ResourceKind::Network, "local"), "admin")
        .unwrap();
    assert_eq!(
        d.config.vms["main"].nics.as_ref().unwrap()[0].network,
        "admin"
    );
    assert!(!d.config.networks.contains_key("local"));
    assert!(d.dirty());
    d.undo();
    assert_eq!(d.config, before);
    assert!(!d.dirty());
    d.redo();
    assert!(d.config.networks.contains_key("admin"));
    d.rename(&ResourceId::new(ResourceKind::Vm, "other"), "target")
        .unwrap();
    assert_eq!(d.config.vms["main"].depends_on, vec!["target"]);
    assert_eq!(d.config.vms["main"].power_target.as_deref(), Some("target"));
}
#[test]
fn deleting_referenced_resources_is_blocked_and_unreferenced_is_undoable() {
    let mut d = fixture();
    for (kind, key) in [
        (ResourceKind::Vm, "other"),
        (ResourceKind::Device, "built"),
        (ResourceKind::Volume, "disk"),
        (ResourceKind::Network, "local"),
    ] {
        assert!(d.delete(&ResourceId::new(kind, key)).is_err());
    }
    for kind in ResourceKind::ALL {
        let id = d.create(kind).unwrap();
        let snapshot = d.config.clone();
        d.delete(&id).unwrap();
        assert!(d.resource(&id).is_none());
        d.undo();
        assert_eq!(d.config, snapshot);
    }
}
#[test]
fn moving_export_preserves_name_paths_and_host_env_references() {
    let mut d = fixture();
    d.config.name = None;
    let c = d
        .export_job()
        .for_directory(std::path::Path::new("/elsewhere"));
    assert_eq!(c.name.as_deref(), Some("project"));
    assert!(
        matches!(&c.devices["built"],DeviceConfig::Build(b) if std::path::Path::new(&b.build)==std::path::Path::new("/project/./device"))
    );
    assert!(
        matches!(&c.vms["main"].image,VmImage::Build(b) if std::path::Path::new(&b.build.path)==std::path::Path::new("/project/./image"))
    );
    assert!(
        matches!(&c.vms["other"].firmware,Some(Firmware::Path(p)) if std::path::Path::new(p)==std::path::Path::new("/project/./firmware.fd"))
    );
    assert_eq!(c.vms["main"].env, d.config.vms["main"].env);
}
#[tokio::test]
async fn validation_failure_never_creates_an_output() {
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::new(StackConfig::default(), dir.path().into());
    let path = dir.path().join("new.yaml");
    assert!(
        doc.export_job()
            .export(
                &path,
                std::path::Path::new("/nonexistent/vmctl-vis-test"),
                Duration::from_secs(1)
            )
            .await
            .is_err()
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[tokio::test]
async fn existing_export_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep.yaml");
    std::fs::write(&path, "keep this").unwrap();
    let doc = Document::new(StackConfig::default(), dir.path().into());
    assert!(
        doc.export_job()
            .export(
                &path,
                std::path::Path::new("unused"),
                Duration::from_secs(1)
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "keep this");
}
/// Run with VMCTL_BIN=/path/to/vm cargo test -p vmctl-vis-core -- --include-ignored
#[tokio::test]
#[ignore = "requires an installed vm executable"]
async fn real_vmctl_accepts_export_and_normalized_semantics_match() {
    let vm = PathBuf::from(std::env::var_os("VMCTL_BIN").unwrap_or_else(|| "vm".into()));
    let doc = vmctl_vis_core::demo().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stack.yaml");
    let exported = doc
        .export_job()
        .export(&path, &vm, Duration::from_secs(20))
        .await
        .unwrap();
    let reopened = Document::load(&exported).unwrap();
    assert_eq!(reopened.config, doc.config);
    let output = std::process::Command::new(vm)
        .args(["stack", "config", "-f"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let normalized = from_yaml(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    let t = manifest::topology(&Document::new(normalized, dir.path().into()));
    let before = manifest::topology(&doc);
    assert_eq!(
        t.edges
            .iter()
            .map(|e| (&e.from, &e.to, &e.kind))
            .collect::<Vec<_>>(),
        before
            .edges
            .iter()
            .map(|e| (&e.from, &e.to, &e.kind))
            .collect::<Vec<_>>()
    );
}

#[test]
fn empty_network_options_preserve_unset_lldp() {
    let c = from_yaml("version: '0.6'\nnetworks: {admin: {options: {}}}\n").unwrap();
    assert_eq!(
        c.networks["admin"].options.as_ref().unwrap().forward_lldp,
        None
    );
    assert_eq!(
        c,
        from_yaml(&vmctl_vis_core::document_yaml(&c).unwrap()).unwrap()
    );
}
