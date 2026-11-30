// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;

pub(super) fn target() -> Target {
    Target {
        network: "lan".into(),
        bridge: "br-lan".into(),
        namespace: Some(std::process::id()),
        attachment: None,
        guest: false,
        peer_capture: None,
        members: BTreeMap::from([
            ("02:00:00:00:00:01".into(), Some("app".into())),
            ("02:00:00:00:00:02".into(), Some("worker".into())),
        ]),
    }
}
fn frame() -> Vec<u8> {
    let mut b = vec![0; 54];
    b[..6].copy_from_slice(&[2, 0, 0, 0, 0, 2]);
    b[6..12].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
    b[12..14].copy_from_slice(&[8, 0]);
    b[14] = 0x45;
    b[16..18].copy_from_slice(&40u16.to_be_bytes());
    b[23] = 6;
    b[26..30].copy_from_slice(&[10, 0, 0, 1]);
    b[30..34].copy_from_slice(&[10, 0, 0, 2]);
    b[34..38].copy_from_slice(&[0xc0, 0, 0, 80]);
    b
}
#[test]
fn flow_buckets_are_directional_bounded_and_map_outer_endpoints() {
    let t = target();
    let mut out = Output::new(std::slice::from_ref(&t));
    let b = frame();
    out.ingest(0, &t, &b, 80, 1100);
    out.ingest(0, &t, &b, 80, 1200);
    assert_eq!(out.flows.len(), 1);
    assert_eq!(out.flows[0].packets, 2);
    assert_eq!(out.flows[0].bytes, 160);
    assert_eq!(out.flows[0].source.vm.as_deref(), Some("app"));
    assert_eq!(out.flows[0].destination.vm.as_deref(), Some("worker"));
    let mut reverse = b.clone();
    reverse[..6].copy_from_slice(&b[6..12]);
    reverse[6..12].copy_from_slice(&b[..6]);
    out.ingest(0, &t, &reverse, 80, 1300);
    assert_eq!(out.flows.len(), 2);
    for i in 2..FLOW_LIMIT + 10 {
        out.ingest(0, &t, &b, 80, i as u64 * 1000);
    }
    assert_eq!(out.flows.len(), FLOW_LIMIT);
    assert_eq!(out.evicted, 10);
    out.ingest(0, &t, &[], 0, 9_000_000);
    assert_eq!(out.links[0].undecoded, 1);
}
#[test]
fn discovers_every_stack_network_and_leaves_missing_coverage_explicit() {
    let stack = Stack {
        id: "lab".into(),
        name: "lab".into(),
        path: None,
        discovered: true,
        manifest_status: ManifestStatus::Current,
        manifest_error: None,
        revision: None,
        state: "running".into(),
        job: None,
        resources: vec![Resource {
            kind: ResourceKind::Network,
            name: "quiet".into(),
            state: "present".into(),
            detail: String::new(),
            declared: true,
            observed: Some(Default::default()),
        }],
    };
    let machines = serde_json::json!([
        {"name":"app","stack":"lab","state":"running","nics":[{"network_name":"lan","network_id":"n1","mac":"02:00:00:00:00:01"},{"network_name":"fabric","network_id":"n2","mac":"02:00:00:00:00:02"}],"runtime":{"nics":[{"network_id":"n1","namespace_pid":123},{"network_id":"n2","namespace_pid":124}]}},
        {"name":"other","stack":"other","state":"running","nics":[{"network_name":"outside","network_id":"n3","mac":"02:00:00:00:00:03"}],"runtime":{"nics":[{"network_id":"n3","namespace_pid":125}]}}
    ]);
    let table = "ID NAME BRIDGE MTU EXPORT RUNTIME HOST IFACE MAC\n1 lan br-lan 1500 - - - -\n2 fabric br-fabric 1500 - - - -\n3 outside br-other 1500 - - - -\n";
    let ts = targets(&stack, machines.as_array().unwrap(), table).unwrap();
    assert_eq!(
        ts.iter().map(|t| t.network.as_str()).collect::<Vec<_>>(),
        vec!["fabric", "lan", "quiet"]
    );
    assert_eq!(ts[0].namespace, Some(124));
    assert_eq!(ts[1].namespace, Some(123));
    assert_eq!(ts[2].namespace, None);
    assert_eq!(Output::new(&ts).links[2].state, "unavailable");
    let mut machines = machines;
    machines[0]["nics"][0]["mac"] = serde_json::json!("");
    machines[0]["nics"][0]["native_device"] = serde_json::json!("uplink");
    machines[0]["runtime"]["nics"][0]["tap"] = serde_json::json!("tap-app");
    let ts = targets(&stack, machines.as_array().unwrap(), table).unwrap();
    let tap = ts.iter().find(|t| t.bridge == "tap-app").unwrap();
    assert_eq!(tap.attachment.as_ref().unwrap().vm, "app");
    assert_eq!(
        tap.attachment.as_ref().unwrap().binding.as_deref(),
        Some("uplink")
    );
    machines[0]["nics"][0]["slot"] = serde_json::json!(16);
    machines[0]["runtime"]["nics"][0]["slot"] = serde_json::json!(16);
    let mut nic = machines[0]["nics"][0].clone();
    nic["slot"] = serde_json::json!(17);
    machines[0]["nics"].as_array_mut().unwrap().push(nic);
    let mut runtime = machines[0]["runtime"]["nics"][0].clone();
    runtime["slot"] = serde_json::json!(17);
    runtime["tap"] = serde_json::json!("tap-second");
    machines[0]["runtime"]["nics"]
        .as_array_mut()
        .unwrap()
        .push(runtime);
    let ts = targets(&stack, machines.as_array().unwrap(), table).unwrap();
    let lan: Vec<_> = ts
        .iter()
        .filter(|t| t.network == "lan")
        .map(|t| t.bridge.as_str())
        .collect();
    assert_eq!(lan, vec!["tap-app", "tap-second"]);
}
#[tokio::test]
async fn reads_pcap_and_rejects_non_ethernet_or_oversized_records() {
    let t = target();
    let out = StdMutex::new(Output::new(std::slice::from_ref(&t)));
    let b = frame();
    let mut pcap = vec![];
    pcap.extend(0xa1b2c3d4u32.to_le_bytes());
    pcap.extend([2, 0, 4, 0]);
    pcap.extend([0; 8]);
    pcap.extend(256u32.to_le_bytes());
    pcap.extend(1u32.to_le_bytes());
    let header = pcap.clone();
    pcap.extend([0; 8]);
    pcap.extend((b.len() as u32).to_le_bytes());
    pcap.extend((b.len() as u32).to_le_bytes());
    pcap.extend(&b);
    assert!(records(&mut pcap.as_slice(), &out, 0, &t).await.is_err()); // EOF is visible, not silently live.
    assert_eq!(out.lock().unwrap().flows.len(), 1);
    let mut bad = header.clone();
    bad[20..24].copy_from_slice(&113u32.to_le_bytes());
    assert!(
        records(&mut bad.as_slice(), &out, 0, &t)
            .await
            .unwrap_err()
            .to_string()
            .contains("Ethernet")
    );
    let mut huge = header;
    huge.extend([0; 8]);
    huge.extend(100000u32.to_le_bytes());
    huge.extend(100000u32.to_le_bytes());
    assert!(
        records(&mut huge.as_slice(), &out, 0, &t)
            .await
            .unwrap_err()
            .to_string()
            .contains("length")
    );
}
#[tokio::test]
async fn worker_reports_missing_dependency_without_claiming_capture() {
    let t = target();
    let out = Arc::new(StdMutex::new(Output::new(std::slice::from_ref(&t))));
    collect(
        Config {
            capture_bin: Some("/no/such/worker".into()),
            ..Default::default()
        },
        t,
        0,
        out.clone(),
        CancellationToken::new(),
    )
    .await;
    let out = out.lock().unwrap();
    assert_eq!(out.links[0].state, "error");
    assert!(out.links[0].detail.contains("capture worker"));
}

#[tokio::test]
#[cfg(unix)]
async fn capture_reconfigures_when_members_or_namespaces_change() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("capture");
    std::fs::write(&helper, include_str!("../../tests/fake_tcpdump.py")).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let service = Service::new(Config {
        capture_bin: Some(helper),
        ..Default::default()
    })
    .unwrap();
    let mut capture = Capture {
        stack: "lab".into(),
        targets: vec![],
        output: Arc::new(StdMutex::new(Output::new(&[]))),
        workers: vec![],
        stop: service.stop.child_token(),
        touched: now(),
    };
    let mut t = target();
    capture.configure(&service, vec![t.clone()]).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while capture.output.lock().unwrap().flows.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let first = capture.output.lock().unwrap().sequence;
    t.members
        .insert("02:00:00:00:00:01".into(), Some("replacement".into()));
    let mut fabric = t.clone();
    fabric.network = "fabric".into();
    fabric.bridge = "br-fabric".into();
    capture.configure(&service, vec![t.clone(), fabric]).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while !capture.output.lock().unwrap().flows.iter().any(|f| {
            f.id > first && f.network == "fabric" && f.source.vm.as_deref() == Some("replacement")
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(capture.output.lock().unwrap().links.len(), 2);
    t.namespace = None;
    capture.configure(&service, vec![t]).await;
    {
        let output = capture.output.lock().unwrap();
        assert_eq!(output.links.len(), 1);
        assert_eq!(output.links[0].state, "unavailable");
        assert!(!output.flows.is_empty(), "history survives reconnection");
    }
    drop(capture);
    service.shutdown().await.unwrap();
}

#[test]
fn tap_direction_owns_endpoint_even_when_mac_is_missing_or_rewritten() {
    let mut t = target();
    t.members.clear();
    t.attachment = Some(Attachment {
        vm: "dpu".into(),
        binding: Some("uplink".into()),
        mac: String::new(),
        generation: "one".into(),
    });
    let mut out = Output::new(&[t.clone()]);
    out.ingest_observation(0, &t, &frame(), 80, 1100, Some(false));
    out.ingest_observation(0, &t, &frame(), 80, 1200, Some(true));
    assert_eq!(out.flows.len(), 2);
    assert_eq!(out.flows[0].source.vm.as_deref(), Some("dpu"));
    assert_eq!(out.flows[0].source.binding.as_deref(), Some("uplink"));
    assert!(out.flows[0].destination.vm.is_none());
    assert_eq!(out.flows[1].destination.vm.as_deref(), Some("dpu"));
    assert!(out.flows[1].source.vm.is_none());
}

#[test]
fn shared_device_uplink_keeps_internal_peer_capture_and_direction() {
    let stack = Stack {
        id: "lab".into(),
        name: "lab".into(),
        path: None,
        discovered: true,
        manifest_status: ManifestStatus::Current,
        manifest_error: None,
        revision: None,
        state: "running".into(),
        job: None,
        resources: vec![],
    };
    let device = serde_json::json!({"name":"nic", "port":"host", "source":"lab/mlx",
        "parameters":{"mac":"02:00:00:00:00:01"},
        "descriptor":{"ports":{"host":{"pci":{"class_id":512}}}}});
    let mut dpu = device.clone();
    dpu["name"] = serde_json::json!("uplink");
    dpu["pci_address"] = serde_json::json!("0000:03:00.0");
    let machines = serde_json::json!([
        {"name":"host", "stack":"lab", "state":"running", "devices":[device]},
        {"name":"dpu", "stack":"lab", "state":"running", "devices":[dpu],
         "nics":[{"native_device":"uplink","network_name":"fabric","network_id":"n"}],
         "runtime":{"nics":[{"network_id":"n","namespace_pid":123,"tap":"tap-dpu"}]}},
        {"name":"foreign", "stack":"other", "state":"running", "devices":[
            {"name":"nic","source":"lab/mlx","parameters":{"mac":"02:00:00:00:00:ff"}}]}
    ]);
    let ts = targets(
        &stack,
        machines.as_array().unwrap(),
        "ID NAME BRIDGE MTU EXPORT RUNTIME HOST IFACE MAC\n1 fabric br-fabric 1500 - - - -\n",
    )
    .unwrap();
    assert_eq!(ts.len(), 3); // external TAP, host NIC, internal DPU endpoints
    assert!(ts.iter().any(|t| t.bridge == "tap-dpu" && !t.guest));
    let internal = ts.iter().find(|t| t.peer_capture.is_some()).unwrap();
    assert_eq!(
        internal.peer_capture.as_ref().unwrap().peer_macs,
        ["02:00:00:00:00:01"]
    );
    assert_eq!(
        internal.peer_capture.as_ref().unwrap().pci_address,
        "0000:03:00.0"
    );
    assert_eq!(internal.network, "lab/mlx");
    let mut out = Output::new(std::slice::from_ref(internal));
    out.ingest_observation(0, internal, &frame(), 54, 1000, Some(true));
    assert_eq!(out.flows[0].destination.vm.as_deref(), Some("dpu"));
    assert_eq!(out.flows[0].destination.binding.as_deref(), Some("uplink"));
    assert!(out.flows[0].source.vm.is_none()); // do not duplicate host evidence
}

#[tokio::test]
async fn guest_records_preserve_connection_direction_and_use_backend_clock() {
    let mut t = target();
    t.namespace = None;
    t.guest = true;
    t.attachment = Some(Attachment {
        vm: "host-1".into(),
        binding: Some("nic".into()),
        mac: "02:00:00:00:00:02".into(),
        generation: "one".into(),
    });
    let out = StdMutex::new(Output::new(std::slice::from_ref(&t)));
    let b = frame();
    let mut pcap = vec![];
    pcap.extend(0xa1b2c3d4u32.to_le_bytes());
    pcap.extend([2, 0, 4, 0]);
    pcap.extend([0; 8]);
    pcap.extend(257u32.to_le_bytes());
    pcap.extend(147u32.to_le_bytes());
    for inbound in [1, 0] {
        pcap.extend([0; 8]); // Deliberately wrong guest clock.
        pcap.extend((b.len() as u32 + 1).to_le_bytes());
        pcap.extend(62703u32.to_le_bytes()); // GRO length, prefix only.
        pcap.push(inbound);
        pcap.extend(&b);
    }
    let before = now_ms();
    assert!(records(&mut pcap.as_slice(), &out, 0, &t).await.is_err());
    let out = out.lock().unwrap();
    assert_eq!(out.flows.len(), 2);
    for flow in &out.flows {
        assert_eq!(flow.protocol, "TCP");
        assert_eq!(flow.source.ip.as_deref(), Some("10.0.0.1"));
        assert_eq!(flow.destination.port, Some(80));
        assert_eq!(flow.vni, None);
        assert_eq!(flow.bytes, 62702);
        assert!(flow.first_seen_ms >= before && flow.last_seen_ms <= now_ms());
    }
    assert_eq!(out.flows[0].destination.vm.as_deref(), Some("host-1"));
    assert_eq!(out.flows[0].destination.binding.as_deref(), Some("nic"));
    assert!(out.flows[0].source.vm.is_none());
    assert_eq!(out.flows[1].source.vm.as_deref(), Some("host-1"));
    assert_eq!(out.flows[1].source.binding.as_deref(), Some("nic"));
    assert!(out.flows[1].destination.vm.is_none());
}

#[tokio::test]
#[cfg(unix)]
async fn guest_packet_failure_falls_back_to_counters_with_explicit_reason() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let vm = dir.path().join("vm");
    std::fs::write(&vm, r#"#!/bin/sh
if [ "$4" = sudo ]; then
    echo 'sudo: permission denied' >&2
    exit 1
fi
if [ "$4" = ip ]; then
    echo '[{"address":"02:00:00:00:00:02","stats64":{"rx":{"bytes":200,"packets":2},"tx":{"bytes":100,"packets":1}}}]'
    exit 0
fi
exit 2
"#).unwrap();
    std::fs::set_permissions(&vm, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut t = target();
    t.namespace = None;
    t.guest = true;
    t.attachment = Some(Attachment {
        vm: "host".into(),
        binding: Some("nic".into()),
        mac: "02:00:00:00:00:02".into(),
        generation: "one".into(),
    });
    let output = Arc::new(StdMutex::new(Output::new(std::slice::from_ref(&t))));
    let stop = CancellationToken::new();
    let worker = tokio::spawn(collect(
        Config {
            vm_bin: vm,
            ..Default::default()
        },
        t,
        0,
        output.clone(),
        stop.clone(),
    ));
    let ready = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            {
                let out = output.lock().unwrap();
                if out.links[0].state == "capturing" {
                    assert!(out.links[0].detail.contains("NIC counters"));
                    assert!(out.links[0].detail.contains("permission denied"));
                    assert!(
                        out.flows.is_empty(),
                        "fallback first establishes a baseline"
                    );
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap();
    ready.unwrap();
}

#[test]
fn large_capture_keeps_every_network_tap_and_native_attachment() {
    let stack = Stack {
        id: "lab".into(),
        name: "lab".into(),
        path: None,
        discovered: true,
        manifest_status: ManifestStatus::Current,
        manifest_error: None,
        revision: None,
        state: "running".into(),
        job: None,
        resources: (0..129)
            .map(|i| Resource {
                kind: ResourceKind::Network,
                name: format!("lan-{i}"),
                state: "present".into(),
                detail: String::new(),
                declared: true,
                observed: None,
            })
            .collect(),
    };
    let machines: Vec<_> = (0..8193)
        .map(|i| {
            serde_json::json!({
                "name": format!("host-{i}"), "stack": "lab", "state": "running",
                "nics": [{"network_name": "management", "network_id": "n1",
                    "mac": format!("02:00:00:01:{:02x}:{:02x}", i >> 8, i & 255)}],
                "runtime": {"nics": [{"network_id": "n1", "namespace_pid": 123,
                    "tap": format!("tap-{i}")}]},
                "devices": [{"name": "nic", "port": "host", "source": "lab/mlx",
                    "parameters": {"mac": format!("02:00:00:00:{:02x}:{:02x}", i >> 8, i & 255)},
                    "descriptor": {"ports": {"host": {"pci": {"class_id": 512}}}}
                }]
            })
        })
        .collect();
    let table =
        "ID NAME BRIDGE MTU EXPORT RUNTIME HOST IFACE MAC\n1 management br-mgmt 1500 - - - -\n";
    let discovered = targets(&stack, &machines, table).unwrap();
    assert_eq!(
        discovered.iter().filter(|t| t.attachment.is_none()).count(),
        129
    );
    assert_eq!(
        discovered.iter().filter(|t| t.namespace.is_some()).count(),
        8193
    );
    assert_eq!(discovered.iter().filter(|t| t.guest).count(), 8193);
    assert_eq!(Output::new(&discovered).snapshot().links.len(), 16515);
}
