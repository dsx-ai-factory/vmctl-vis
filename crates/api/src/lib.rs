// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! HTTP contract shared by the native launcher, browser, and host service.
//! Observations deliberately do not modify the editable stack schema.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ResourceKind {
    Device,
    Image,
    Network,
    #[serde(rename = "VM")]
    Vm,
    Volume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Succeeded,
    Failed,
    Interrupted,
}

impl JobState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn is_finished(self) -> bool {
        match self {
            Self::Running => false,
            Self::Succeeded | Self::Failed | Self::Interrupted => true,
        }
    }
}

/// Status reported by vmctl, plus NotApplied for registered, undeployed stacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestStatus {
    Current,
    Changed,
    Missing,
    Unavailable,
    Unregistered,
    Deleting,
    #[serde(rename = "not applied")]
    NotApplied,
    /// A newer vmctl status or failed observation cannot imply a current manifest.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    PayloadTooLarge,
    Unauthorized,
    NotFound,
    Conflict,
    Unavailable,
    Internal,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub observed_at: u64,
    pub age_seconds: u64,
    pub stacks: Vec<Stack>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stack {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub discovered: bool,
    pub manifest_status: ManifestStatus,
    pub manifest_error: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    pub state: String,
    pub resources: Vec<Resource>,
    pub job: Option<Job>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Resource {
    pub kind: ResourceKind,
    pub name: String,
    pub state: String,
    pub detail: String,
    pub declared: bool,
    /// Some confirms inventory presence, even when no comparable fields exist.
    /// Only allowlisted display properties cross this boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<BTreeMap<String, String>>,
}
impl Resource {
    pub fn supports(&self, action: Action) -> bool {
        self.kind == ResourceKind::Vm
            && match action {
                Action::Up => self.state == "stopped",
                Action::Down | Action::Stop => self.state == "running",
                Action::Restart => matches!(self.state.as_str(), "running" | "stopped"),
            }
    }
    pub fn has_terminal(&self) -> bool {
        self.kind == ResourceKind::Vm && self.state == "running"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Up,
    Stop,
    Restart,
    Down,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Down => "Down",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRequest {
    pub action: Action,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyRequest {
    pub yaml: String,
    pub expected_revision: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterRequest {
    pub path: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegisterResponse {
    pub id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub code: ErrorCode,
    pub error: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub path: String,
    pub yaml: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    pub state: JobState,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub output: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceActionRequest {
    pub name: String,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub rows: u16,
    pub cols: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalCreate {
    pub name: String,
    pub size: TerminalSize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerminalSession {
    pub id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalInput {
    pub data: Vec<u8>,
    pub size: Option<TerminalSize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerminalOutput {
    pub data: Vec<u8>,
    pub next_offset: u64,
    pub truncated: bool,
    pub running: bool,
    pub exit_code: Option<u32>,
    pub error: Option<String>,
}

/// A capture is scoped to the observed networks of one stack. No packet payloads
/// or arbitrary interface/process arguments cross the API.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkCapture {
    pub id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub observed_at_ms: u64,
    pub links: Vec<NetworkLink>,
    pub flows: Vec<NetworkFlow>,
    pub evicted_flows: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkLink {
    pub network: String,
    pub interface: String,
    pub state: String,
    pub detail: String,
    pub packets: u64,
    pub bytes: u64,
    pub undecoded: u64,
    /// Recently observed VNIs, never a claim about configured reachability.
    pub vnis: Vec<ObservedVni>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObservedVni {
    pub vni: u32,
    pub last_seen_ms: u64,
}

/// Directional metadata aggregated into one-second buckets on each bridge.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkFlow {
    pub id: u64,
    pub network: String,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub source: NetworkEndpoint,
    pub destination: NetworkEndpoint,
    pub protocol: String,
    pub vni: Option<u32>,
    pub outer_source: Option<String>,
    pub outer_destination: Option<String>,
    pub packets: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkEndpoint {
    /// VM at the captured bridge's outer Ethernet endpoint, when identifiable.
    pub vm: Option<String>,
    /// Native-device binding measured at this endpoint, when present.
    #[serde(default)]
    pub binding: Option<String>,
    pub mac: String,
    /// Inner IP/port for VXLAN; ordinary IP/port for unencapsulated packets.
    pub ip: Option<String>,
    pub port: Option<u16>,
}
