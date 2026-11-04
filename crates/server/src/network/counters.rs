// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Discover native NIC bindings and provide counter fallback when guest packet
//! observation is unavailable. Counters never imply a peer or VNI.
use super::*;

pub(super) fn targets(stack: &Stack, machines: &[serde_json::Value]) -> Vec<Target> {
    let mut targets = vec![];
    for m in machines
        .iter()
        .filter(|m| m["stack"] == stack.name && m["state"] == "running")
    {
        for d in m["devices"].as_array().into_iter().flatten() {
            let Some(binding) = d["name"].as_str() else {
                continue;
            };
            let Some(port) = d["port"].as_str() else {
                continue;
            };
            if d["descriptor"]["ports"][port]["pci"]["class_id"].as_u64() != Some(512) {
                continue;
            }
            let (Some(vm), Some(mac), Some(device)) = (
                m["name"].as_str(),
                d["parameters"]["mac"].as_str().filter(|s| !s.is_empty()),
                d["source"].as_str(),
            ) else {
                continue;
            };
            let uplink = m["nics"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|n| n["native_device"] == binding);
            // External TAPs observe only traffic that reaches an uplink. A
            // shared device can also deliver frames to a guest's native
            // interfaces (including SFs moved into container namespaces).
            let peer_capture = if uplink {
                let Some(pci_address) = d["pci_address"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let peer_macs: std::collections::BTreeSet<_> = machines
                    .iter()
                    .filter(|peer| {
                        peer["stack"] == stack.name
                            && peer["state"] == "running"
                            && peer["name"] != m["name"]
                    })
                    .flat_map(|peer| {
                        peer["devices"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(move |p| {
                                p["source"] == device
                                    && !peer["nics"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .any(|n| n["native_device"] == p["name"])
                            })
                    })
                    .filter_map(|p| p["parameters"]["mac"].as_str().filter(|s| !s.is_empty()))
                    .map(str::to_ascii_lowercase)
                    .collect();
                if peer_macs.is_empty() {
                    continue;
                }
                Some(PeerCapture {
                    pci_address: pci_address.into(),
                    peer_macs: peer_macs.into_iter().collect(),
                })
            } else {
                None
            };
            targets.push(Target {
                network: device.into(),
                bridge: format!("guest:{vm}/{binding}{}", if uplink { "/peers" } else { "" }),
                namespace: None,
                members: BTreeMap::new(),
                guest: true,
                peer_capture,
                attachment: Some(Attachment {
                    vm: vm.into(),
                    binding: Some(binding.into()),
                    mac: mac.to_ascii_lowercase(),
                    generation: m["runtime"]["generation"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                }),
            });
        }
    }
    targets
}

fn sample(text: &str, mac: &str) -> Result<[u64; 4]> {
    let links: Vec<serde_json::Value> = serde_json::from_str(text)?;
    let matches: Vec<_> = links
        .iter()
        .filter(|l| {
            l["address"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(mac))
        })
        .collect();
    ensure!(
        matches.len() == 1,
        "native NIC MAC {mac}: expected one guest interface, found {}",
        matches.len()
    );
    let link = matches[0];
    let stats = if link["stats64"].is_object() {
        &link["stats64"]
    } else {
        &link["stats"]
    };
    let read = |direction: &str, field: &str| {
        stats[direction][field]
            .as_u64()
            .with_context(|| format!("missing NIC {direction} {field} counter"))
    };
    Ok([
        read("rx", "bytes")?,
        read("rx", "packets")?,
        read("tx", "bytes")?,
        read("tx", "packets")?,
    ])
}

async fn read(config: &Config, owner: &Attachment, stop: &CancellationToken) -> Result<[u64; 4]> {
    let mut child = Command::new(&config.vm_bin)
        .args(["shell", &owner.vm, "--", "ip", "-j", "-s", "link"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().context("counter stdout unavailable")?;
    let stderr = child.stderr.take().context("counter stderr unavailable")?;
    let result = tokio::select! {
        _ = stop.cancelled() => Err(anyhow::anyhow!("capture stopped")),
        result = tokio::time::timeout(Duration::from_secs(5), async {
            let mut out = Vec::new(); let mut err = Vec::new();
            let mut stdout = stdout.take(65536); let mut stderr = stderr.take(4096);
            let (status, _, _) = tokio::try_join!(child.wait(), stdout.read_to_end(&mut out), stderr.read_to_end(&mut err))?;
            ensure!(status.success(), "guest counter read failed: {}", String::from_utf8_lossy(&err));
            sample(std::str::from_utf8(&out)?, &owner.mac)
        }) => result.context("guest counter read timed out").and_then(|r|r),
    };
    shutdown::stop_child(&mut child).await?;
    result
}

fn ingest(
    out: &mut Output,
    target: &Target,
    index: usize,
    current: [u64; 4],
    previous: [u64; 4],
    time: u64,
) {
    // Reset or a fresh VM generation establishes a baseline, not a huge delta.
    if current.iter().zip(previous).any(|(a, b)| *a < b) {
        return;
    }
    let owner = target.attachment.as_ref().unwrap();
    for (offset, inbound) in [(0, true), (2, false)] {
        let bytes = current[offset] - previous[offset];
        let packets = current[offset + 1] - previous[offset + 1];
        if bytes == 0 && packets == 0 {
            continue;
        }
        let observed = NetworkEndpoint {
            vm: Some(owner.vm.clone()),
            binding: owner.binding.clone(),
            mac: owner.mac.clone(),
            ip: None,
            port: None,
        };
        let unknown = NetworkEndpoint {
            vm: None,
            binding: None,
            mac: String::new(),
            ip: None,
            port: None,
        };
        let (source, destination) = if inbound {
            (unknown, observed)
        } else {
            (observed, unknown)
        };
        out.sequence += 1;
        if out.flows.len() == FLOW_LIMIT {
            out.flows.pop_front();
            out.evicted += 1;
        }
        out.flows.push_back(NetworkFlow {
            id: out.sequence,
            network: target.network.clone(),
            first_seen_ms: time,
            last_seen_ms: time,
            source,
            destination,
            protocol: "NIC counters".into(),
            vni: None,
            outer_source: None,
            outer_destination: None,
            packets,
            bytes,
        });
        out.links[index].packets += packets;
        out.links[index].bytes += bytes;
    }
}

pub(super) async fn collect(
    config: Config,
    target: Target,
    index: usize,
    output: Arc<StdMutex<Output>>,
    stop: CancellationToken,
    packet_error: String,
) {
    let owner = target.attachment.as_ref().unwrap();
    let mut previous = None;
    loop {
        let result = read(&config, owner, &stop).await;
        if stop.is_cancelled() {
            return;
        }
        {
            let mut out = output.lock().unwrap();
            match result {
                Ok(current) => {
                    out.links[index].state = "capturing".into();
                    out.links[index].detail =
                        format!("Guest NIC counters · packet capture unavailable: {packet_error}");
                    if let Some(previous) = previous {
                        ingest(&mut out, &target, index, current, previous, now_ms());
                    }
                    previous = Some(current);
                }
                Err(e) => {
                    previous = None;
                    out.links[index].state = "unavailable".into();
                    out.links[index].detail = format!(
                        "Native NIC counters unavailable: {e:#} · packet capture unavailable: {packet_error}"
                    );
                }
            }
        }
        tokio::select! { _ = stop.cancelled() => return, _ = tokio::time::sleep(Duration::from_secs(2)) => {} }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_unique_nic_and_does_not_animate_resets() {
        let json = r#"[{"address":"02:00:00:00:00:01","stats64":{"rx":{"bytes":200,"packets":2},"tx":{"bytes":100,"packets":1}}}]"#;
        assert_eq!(sample(json, "02:00:00:00:00:01").unwrap(), [200, 2, 100, 1]);
        assert!(sample(json, "02:00:00:00:00:02").is_err());
        let mut t = super::super::tests::target();
        t.attachment = Some(Attachment {
            vm: "host".into(),
            binding: Some("nic".into()),
            mac: "02:00:00:00:00:01".into(),
            generation: "one".into(),
        });
        let mut out = Output::new(&[t.clone()]);
        ingest(&mut out, &t, 0, [200, 2, 100, 1], [100, 1, 50, 0], 1000);
        assert_eq!(out.flows.len(), 2);
        assert_eq!(out.flows[0].destination.binding.as_deref(), Some("nic"));
        assert_eq!(out.flows[0].bytes, 100);
        assert_eq!(out.flows[1].source.vm.as_deref(), Some("host"));
        ingest(&mut out, &t, 0, [1, 0, 0, 0], [200, 2, 100, 1], 2000);
        assert_eq!(out.flows.len(), 2);
    }
}
