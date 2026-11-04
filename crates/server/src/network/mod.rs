// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Stack-wide bridge capture, with bounded metadata and explicit coverage.
mod counters;
mod guest;
mod packet;
pub(crate) mod worker;
use super::*;
use std::{collections::VecDeque, sync::Mutex as StdMutex};
use tokio::{io::AsyncReadExt, task::JoinHandle};

const FLOW_LIMIT: usize = 2048;
const LINK_LIMIT: usize = 128;
const VNI_LIMIT: usize = 256;
const IDLE_SECONDS: u64 = 60;
const SNAPLEN: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Attachment {
    vm: String,
    binding: Option<String>,
    mac: String,
    generation: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    network: String,
    bridge: String,
    namespace: Option<u32>,
    // Only unique MAC identities are used to attribute bridge endpoints.
    members: BTreeMap<String, Option<String>>,
    attachment: Option<Attachment>,
    guest: bool,
    peer_capture: Option<PeerCapture>,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
struct PeerCapture {
    pci_address: String,
    peer_macs: Vec<String>,
}
#[derive(Default)]
pub(super) struct Captures(Mutex<BTreeMap<String, Capture>>);
struct Capture {
    stack: String,
    targets: Vec<Target>,
    output: Arc<StdMutex<Output>>,
    workers: Vec<JoinHandle<()>>,
    stop: CancellationToken,
    touched: u64,
}
impl Capture {
    async fn configure(&mut self, service: &Service, targets: Vec<Target>) {
        if targets == self.targets {
            return;
        }
        // Await cancellation before changing indexed link state, so a retired
        // worker cannot publish into a replacement worker's slot.
        self.stop.cancel();
        for worker in self.workers.drain(..) {
            if let Err(error) = worker.await
                && !error.is_cancelled()
            {
                eprintln!("capture worker stopped unexpectedly: {error}");
            }
        }
        {
            let mut output = self.output.lock().unwrap();
            let mut links = Output::new(&targets).links;
            for link in &mut links {
                if let Some(old) = output
                    .links
                    .iter()
                    .find(|old| old.network == link.network && old.interface == link.interface)
                {
                    link.packets = old.packets;
                    link.bytes = old.bytes;
                    link.undecoded = old.undecoded;
                    link.vnis = old.vnis.clone();
                }
            }
            output.links = links;
        }
        self.stop = service.stop.child_token();
        self.workers = targets
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, t)| t.namespace.is_some() || t.guest)
            .map(|(i, t)| {
                service.tasks.spawn(collect(
                    service.config.clone(),
                    t,
                    i,
                    self.output.clone(),
                    self.stop.clone(),
                ))
            })
            .collect();
        self.targets = targets;
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Captures {
    pub async fn shutdown(&self) {
        self.0.lock().await.clear();
    }
    pub async fn reconcile(
        &self,
        service: &Service,
        stacks: &[Stack],
        machines: &[serde_json::Value],
        networks: &str,
    ) {
        for capture in self.0.lock().await.values_mut() {
            let targets = stacks
                .iter()
                .find(|s| s.id == capture.stack)
                .map(|stack| targets(stack, machines, networks))
                .unwrap_or_else(|| Ok(vec![]));
            match targets {
                Ok(targets) => capture.configure(service, targets).await,
                Err(error) => {
                    // Do not silently retain obsolete attribution after a bad inventory.
                    capture.configure(service, vec![]).await;
                    let mut output = capture.output.lock().unwrap();
                    output.links.clear();
                    output.links.push(NetworkLink {
                        network: "Inventory".into(),
                        interface: String::new(),
                        state: "error".into(),
                        detail: format!("Cannot refresh capture targets: {error:#}"),
                        packets: 0,
                        bytes: 0,
                        undecoded: 0,
                        vnis: vec![],
                    });
                }
            }
        }
    }
    pub async fn reap(&self) {
        self.0
            .lock()
            .await
            .retain(|_, c| now().saturating_sub(c.touched) < IDLE_SECONDS);
    }
}
struct Output {
    links: Vec<NetworkLink>,
    flows: VecDeque<NetworkFlow>,
    sequence: u64,
    evicted: u64,
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Output {
    fn new(targets: &[Target]) -> Self {
        Self {
            links: targets
                .iter()
                .map(|t| NetworkLink {
                    network: t.network.clone(),
                    interface: t.bridge.clone(),
                    state: if t.namespace.is_some() || t.guest {
                        "starting"
                    } else {
                        "unavailable"
                    }
                    .into(),
                    detail: if t.guest {
                        "Opening guest NIC packet capture"
                    } else if t.namespace.is_some() {
                        "Opening bridge capture"
                    } else {
                        "Waiting for a running VM to expose this network's namespace"
                    }
                    .into(),
                    packets: 0,
                    bytes: 0,
                    undecoded: 0,
                    vnis: vec![],
                })
                .collect(),
            flows: VecDeque::new(),
            sequence: 0,
            evicted: 0,
        }
    }
    #[cfg(test)]
    fn ingest(&mut self, index: usize, target: &Target, data: &[u8], length: u32, time: u64) {
        self.ingest_observation(index, target, data, length, time, None);
    }
    fn ingest_observation(
        &mut self,
        index: usize,
        target: &Target,
        data: &[u8],
        length: u32,
        time: u64,
        inbound: Option<bool>,
    ) {
        let link = &mut self.links[index];
        link.packets += 1;
        link.bytes += u64::from(length);
        let Some(p) = packet::decode(data) else {
            link.undecoded += 1;
            return;
        };
        if let Some(vni) = p.vni {
            link.vnis
                .retain(|v| time.saturating_sub(v.last_seen_ms) < 60_000);
            if let Some(v) = link.vnis.iter_mut().find(|v| v.vni == vni) {
                v.last_seen_ms = time;
            } else {
                if link.vnis.len() == VNI_LIMIT {
                    link.vnis.remove(0);
                }
                link.vnis.push(ObservedVni {
                    vni,
                    last_seen_ms: time,
                });
            }
        }
        let endpoint = |mac: String, ip: Option<String>, port| NetworkEndpoint {
            vm: if target.attachment.is_none() {
                target.members.get(&mac).cloned().flatten()
            } else {
                None
            },
            binding: None,
            mac,
            ip,
            port,
        };
        let mut source = endpoint(p.source_mac, p.source, p.source_port);
        let mut destination = endpoint(p.destination_mac, p.destination, p.destination_port);
        if let (Some(owner), Some(inbound)) = (&target.attachment, inbound) {
            let observed = if inbound {
                &mut destination
            } else {
                &mut source
            };
            observed.vm = Some(owner.vm.clone());
            observed.binding = owner.binding.clone();
        }
        // Keep the lookup bounded to the current second; each row is an actual
        // observed directional flow, not a fabricated packet animation event.
        if let Some(flow) = self
            .flows
            .iter_mut()
            .rev()
            .take_while(|f| f.first_seen_ms / 1000 == time / 1000)
            .find(|f| {
                f.network == target.network
                    && f.source == source
                    && f.destination == destination
                    && f.protocol == p.protocol
                    && f.vni == p.vni
                    && f.outer_source == p.outer_source
                    && f.outer_destination == p.outer_destination
            })
        {
            flow.packets += 1;
            flow.bytes += u64::from(length);
            flow.last_seen_ms = time;
        } else {
            self.sequence += 1;
            if self.flows.len() == FLOW_LIMIT {
                self.flows.pop_front();
                self.evicted += 1;
            }
            self.flows.push_back(NetworkFlow {
                id: self.sequence,
                network: target.network.clone(),
                first_seen_ms: time,
                last_seen_ms: time,
                source,
                destination,
                protocol: p.protocol,
                vni: p.vni,
                outer_source: p.outer_source,
                outer_destination: p.outer_destination,
                packets: 1,
                bytes: u64::from(length),
            });
        }
    }
    fn snapshot(&self) -> NetworkSnapshot {
        let time = now_ms();
        let mut links = self.links.clone();
        for link in &mut links {
            link.vnis
                .retain(|v| time.saturating_sub(v.last_seen_ms) < 60_000);
        }
        NetworkSnapshot {
            observed_at_ms: time,
            links,
            flows: self.flows.iter().cloned().collect(),
            evicted_flows: self.evicted,
        }
    }
}

fn targets(stack: &Stack, machines: &[serde_json::Value], networks: &str) -> Result<Vec<Target>> {
    // Validate the same public table contract as ordinary inventory reads.
    observe::networks(networks).context(ApiError::unavailable("Network inventory unavailable"))?;
    let bridges: BTreeMap<_, _> = networks
        .lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<_> = l.split_whitespace().collect();
            (c.len() == 8).then(|| (c[1].to_owned(), c[2].to_owned()))
        })
        .collect();
    let mut selected: std::collections::BTreeSet<String> = stack
        .resources
        .iter()
        .filter(|r| r.kind == ResourceKind::Network)
        .map(|r| r.name.clone())
        .collect();
    for m in machines
        .iter()
        .filter(|m| m["stack"].as_str() == Some(&stack.name))
    {
        for nic in m["nics"].as_array().into_iter().flatten() {
            if let Some(name) = nic["network_name"].as_str() {
                selected.insert(name.into());
            }
        }
    }
    ensure!(
        selected.len() <= LINK_LIMIT,
        ApiError::conflict(format!(
            "stack exceeds the {LINK_LIMIT}-network capture limit"
        ))
    );
    let mut result = Vec::new();
    for network in selected {
        let mut target = Target {
            bridge: bridges.get(&network).cloned().unwrap_or_default(),
            network,
            namespace: None,
            members: BTreeMap::new(),
            attachment: None,
            guest: false,
            peer_capture: None,
        };
        let mut attachments = Vec::new();
        for m in machines.iter().filter(|m| m["state"] == "running") {
            for nic in m["nics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|n| n["network_name"].as_str() == Some(&target.network))
            {
                if let (Some(mac), Some(name)) = (nic["mac"].as_str(), m["name"].as_str()) {
                    let value = target
                        .members
                        .entry(mac.to_ascii_lowercase())
                        .or_insert_with(|| Some(name.into()));
                    if value.as_deref() != Some(name) {
                        *value = None;
                    }
                }
                let mut runtimes = m["runtime"]["nics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|n| {
                        n["network_id"].is_string()
                            && n["network_id"] == nic["network_id"]
                            && (nic["slot"].is_null() || n["slot"] == nic["slot"])
                    });
                let runtime = runtimes.next().filter(|_| runtimes.next().is_none());
                if let Some(runtime) = runtime {
                    let pid = runtime["namespace_pid"]
                        .as_u64()
                        .filter(|p| *p > 0)
                        .or_else(|| m["runtime"]["namespace_pid"].as_u64());
                    if let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()).filter(|p| *p > 0) {
                        target.namespace = Some(pid);
                        if let (Some(tap), Some(vm)) = (
                            runtime["tap"].as_str().filter(|s| !s.is_empty()),
                            m["name"].as_str(),
                        ) {
                            attachments.push((
                                tap.to_owned(),
                                pid,
                                Attachment {
                                    vm: vm.into(),
                                    binding: nic["native_device"].as_str().map(str::to_owned),
                                    mac: nic["mac"].as_str().unwrap_or_default().into(),
                                    generation: m["runtime"]["generation"]
                                        .as_str()
                                        .unwrap_or_default()
                                        .into(),
                                },
                            ));
                        }
                    }
                }
            }
        }
        if target.bridge.is_empty() {
            target.namespace = None;
        }
        if attachments.is_empty() {
            result.push(target);
        } else {
            for (tap, pid, owner) in attachments {
                let mut t = target.clone();
                t.bridge = tap;
                t.namespace = Some(pid);
                t.attachment = Some(owner);
                result.push(t);
            }
        }
    }
    result.extend(counters::targets(stack, machines));
    ensure!(
        result.len() <= 256,
        ApiError::conflict("stack exceeds 256 capture attachments")
    );
    Ok(result)
}

fn command(config: &Config, target: &Target) -> Result<Command> {
    if target.guest {
        return Ok(guest::command(config, target));
    }
    let executable = config
        .capture_bin
        .clone()
        .map(Ok)
        .unwrap_or_else(std::env::current_exe)?;
    let pid = target.namespace.unwrap();
    let mut c = if pid == std::process::id() {
        // Also permits controlled tests in this process's namespace.
        Command::new(&executable)
    } else {
        let mut c = Command::new("nsenter");
        c.args(["--target", &pid.to_string()]);
        // Root can enter the netns directly; unprivileged vmctl owns a userns.
        #[cfg(unix)]
        if !nix::unistd::geteuid().is_root() {
            c.args(["--user", "--preserve-credentials"]);
        }
        c.args(["--net", "--"]).arg(&executable);
        c
    };
    c.args(["--capture-network-worker", "-i", &target.bridge]);
    if target.attachment.is_some() {
        c.arg("--attachment");
    }
    c.env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    Ok(c)
}

async fn records(
    reader: &mut (impl AsyncRead + Unpin),
    output: &StdMutex<Output>,
    index: usize,
    target: &Target,
) -> Result<()> {
    let mut header = [0; 24];
    tokio::time::timeout(Duration::from_secs(10), reader.read_exact(&mut header))
        .await
        .context("capture startup timed out")?
        .context("no capture header; check capture permissions")?;
    let nanos = matches!(
        &header[..4],
        [0x4d, 0x3c, 0xb2, 0xa1] | [0xa1, 0xb2, 0x3c, 0x4d]
    );
    let little = match &header[..4] {
        [0xd4, 0xc3, 0xb2, 0xa1] | [0x4d, 0x3c, 0xb2, 0xa1] => true,
        [0xa1, 0xb2, 0xc3, 0xd4] | [0xa1, 0xb2, 0x3c, 0x4d] => false,
        _ => bail!("unsupported capture format"),
    };
    let word = |b: &[u8]| {
        let a = b.try_into().unwrap();
        if little {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        }
    };
    let attachment_format = word(&header[20..24]) == 147;
    ensure!(
        word(&header[20..24]) == 1 || (attachment_format && target.attachment.is_some()),
        "capture interface must provide Ethernet frames"
    );
    {
        let mut output = output.lock().unwrap();
        output.links[index].state = "capturing".into();
        output.links[index].detail = if target.peer_capture.is_some() {
            "Native peer unicast packets"
        } else if target.guest {
            "Guest NIC packets"
        } else {
            "Attachment packets"
        }
        .into();
    }
    loop {
        let mut record = [0; 16];
        reader
            .read_exact(&mut record[..1])
            .await
            .context("capture stream ended")?;
        reader
            .read_exact(&mut record[1..])
            .await
            .context("incomplete pcap record")?;
        let size = word(&record[8..12]) as usize;
        let length = word(&record[12..16]);
        ensure!(
            size <= SNAPLEN + usize::from(attachment_format) && size <= length as usize,
            "invalid pcap frame length"
        );
        let mut frame = [0; SNAPLEN + 1];
        reader.read_exact(&mut frame[..size]).await?;
        let (offset, inbound) = if attachment_format {
            ensure!(size > 0 && frame[0] <= 1, "invalid attachment direction");
            (1, Some(frame[0] == 1))
        } else {
            (0, None)
        };
        output.lock().unwrap().ingest_observation(
            index,
            target,
            &frame[offset..size],
            length - offset as u32,
            if target.guest {
                // Guest clocks can drift from the backend. Prefixes arrive over
                // vsock in bounded batches, on the same clock as TAP evidence.
                now_ms()
            } else {
                u64::from(word(&record[..4])) * 1000
                    + u64::from(word(&record[4..8])) / if nanos { 1_000_000 } else { 1000 }
            },
            inbound,
        );
    }
}
async fn collect(
    config: Config,
    target: Target,
    index: usize,
    output: Arc<StdMutex<Output>>,
    stop: CancellationToken,
) {
    let result: Result<()> = async {
        ensure!(!stop.is_cancelled(), "Capture stopped");
        let mut child = command(&config, &target)?.spawn().with_context(|| {
            if target.guest {
                "cannot start vm shell guest packet observer"
            } else {
                "cannot start capture worker/nsenter; install util-linux on the backend host"
            }
        })?;
        let mut stdout = child.stdout.take().context("capture stdout unavailable")?;
        let stderr = child.stderr.take().context("capture stderr unavailable")?;
        // Drain stderr concurrently into a bounded tail, avoiding pipe deadlocks.
        let errors = async {
            let mut reader = stderr;
            let mut tail = Vec::new();
            let mut buf = [0; 1024];
            loop {
                let n = reader.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > 4096 {
                    tail.drain(..tail.len() - 4096);
                }
            }
            Ok::<_, std::io::Error>(String::from_utf8_lossy(&tail).trim().to_owned())
        };
        tokio::pin!(errors);
        let heartbeat = guest::heartbeat(child.stdin.take());
        tokio::pin!(heartbeat);
        let mut ended = None;
        let result = tokio::select! {
            result = &mut heartbeat => result.context("guest capture heartbeat ended"),
            _ = stop.cancelled() => Ok(()),
            result = records(&mut stdout, &output, index, &target) => result,
            error = &mut errors => {
                let detail = error.unwrap_or_else(|e| e.to_string());
                let error = anyhow::anyhow!("capture ended: {detail}");
                ended = Some(detail);
                Err(error)
            },
        };
        // If the parser rejects a stream, stop its producer before reading stderr.
        if let Err(error) = shutdown::stop_child(&mut child).await {
            eprintln!("capture cleanup: {error}");
        }
        let detail = if let Some(detail) = ended {
            detail
        } else {
            tokio::time::timeout(Duration::from_secs(1), &mut errors)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default()
        };
        result.with_context(|| {
            if detail.is_empty() {
                "capture stopped".into()
            } else {
                detail
            }
        })
    }
    .await;
    if stop.is_cancelled() {
        return;
    }
    // A device's aggregate counters cannot substitute for its internal peer
    // interface: that would claim coverage using unrelated uplink traffic.
    if target.guest && target.peer_capture.is_none() {
        let reason = match result {
            Err(error) => format!("{error:#}"),
            Ok(()) => "guest capture ended".into(),
        };
        counters::collect(config, target, index, output, stop, reason).await;
        return;
    }
    let mut data = output.lock().unwrap();
    data.links[index].state = "error".into();
    data.links[index].detail = match result {
        Err(e) => format!("{e:#}"),
        Ok(()) => "Capture ended; restart capture to reconnect".into(),
    };
}

pub(super) async fn create(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<NetworkCapture> {
    let stack = service.stack(&id).await?;
    let (machines, networks) = tokio::join!(
        service.read(&["ps", "--format", "json"]),
        service.read(&["network", "list"])
    );
    let targets = targets(
        &stack,
        &observe::json_list(&machines?, Some("machines"))
            .context(ApiError::unavailable("VM inventory unavailable"))?,
        &networks?,
    )?;
    if targets.is_empty() {
        return Err(ApiError::conflict("this stack has no observed networks"));
    }
    let mut captures = service.captures.0.lock().await;
    if service.stop.is_cancelled() {
        return Err(ApiError::unavailable("Backend is shutting down."));
    }
    captures.retain(|_, c| now().saturating_sub(c.touched) < IDLE_SECONDS);
    if captures.len() >= 4 {
        return Err(ApiError::conflict(
            "four captures are already open; stop an existing capture first",
        ));
    }
    let mut capture = Capture {
        stack: stack.id,
        targets: vec![],
        output: Arc::new(StdMutex::new(Output::new(&[]))),
        workers: vec![],
        stop: service.stop.child_token(),
        touched: now(),
    };
    capture.configure(&service, targets).await;
    let id = uuid::Uuid::new_v4().to_string();
    captures.insert(id.clone(), capture);
    Ok(Json(NetworkCapture { id }))
}
pub(super) async fn read(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<NetworkSnapshot> {
    let mut captures = service.captures.0.lock().await;
    let capture = captures.get_mut(&id).context(ApiError::not_found(
        "capture closed or expired; start capture again",
    ))?;
    capture.touched = now();
    let snapshot = capture.output.lock().unwrap().snapshot();
    Ok(Json(snapshot))
}
pub(super) async fn close(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<serde_json::Value> {
    service.captures.0.lock().await.remove(&id);
    Ok(Json(serde_json::json!({"closed":true})))
}

#[cfg(test)]
mod tests;
