// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! The editable wire schema, mirrored from vmctl's stack/config.go, devices.go,
//! config_yaml.go and domain/probe.go (formats 0.1–0.6). No runtime defaults are
//! materialized here: in particular, omitted NICs and an empty NIC list differ.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Keep serde and the property schema on the same definitions. Every object is
// strict so a newer vmctl field can never disappear silently during export.
macro_rules! object {
    ($(#[$meta:meta])* $name:ident { $($(#[$field:meta])* $key:ident : $ty:ty),* $(,)? }) => {
        $(#[$meta])* #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($(#[$field])* pub $key: $ty),* }
    };
}
macro_rules! choices {
    ($name:ident { $($variant:ident => $wire:literal),* $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        pub enum $name { $(#[serde(rename=$wire)] $variant),* }
    };
}
choices!(Version { V1=>"0.1", V2=>"0.2", V3=>"0.3", V4=>"0.4", V5=>"0.5", V6=>"0.6" });
impl Version {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V1 => "0.1",
            Self::V2 => "0.2",
            Self::V3 => "0.3",
            Self::V4 => "0.4",
            Self::V5 => "0.5",
            Self::V6 => "0.6",
        }
    }
}
choices!(Architecture { Host=>"host", X86_64=>"x86_64", Aarch64=>"aarch64", Amd64=>"amd64", X86=>"x86", Arm64=>"arm64", Aarch=>"aarch" });
choices!(Accelerator { Auto=>"auto", Kvm=>"kvm", Tcg=>"tcg" });
choices!(Protocol { Tcp=>"tcp" });
choices!(Lifecycle { Observe=>"observe", EnsureOn=>"ensure_on" });
choices!(Provider { Ssh=>"ssh", GuestAgent=>"guest-agent", Http=>"http", CloudInit=>"cloud-init" });
choices!(Transport { Vsock=>"vsock", Serial=>"serial" });
choices!(HttpMethod { Get=>"GET", Head=>"HEAD" });
choices!(Disabled { Disabled=>"disabled" });

object!(StackConfig {
    /// Stack format. Omitted means 0.1; new documents use 0.6.
    #[serde(skip_serializing_if="Option::is_none")]
    version: Option<Version>,
    /// Omitted name is derived from the source file's directory.
    #[serde(skip_serializing_if="Option::is_none")]
    name: Option<String>,
    /// Legacy format 0.1 image builds, keyed by image tag.
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    images: BTreeMap<String, ImageConfig>,
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    networks: BTreeMap<String, NetworkConfig>,
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    devices: BTreeMap<String, DeviceConfig>,
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    volumes: BTreeMap<String, VolumeConfig>,
    #[serde(default, skip_serializing_if="BTreeMap::is_empty")]
    vms: BTreeMap<String, VmConfig>,
});
impl Default for StackConfig {
    fn default() -> Self {
        Self {
            version: Some(Version::V6),
            name: Some("untitled".into()),
            images: BTreeMap::new(),
            networks: BTreeMap::new(),
            devices: BTreeMap::new(),
            volumes: BTreeMap::new(),
            vms: BTreeMap::new(),
        }
    }
}
object!(ImageConfig { build: String });
object!(ImageBuild { path: String, #[serde(default,skip_serializing_if="BTreeMap::is_empty")] args: BTreeMap<String,String> });
object!(BuiltImage { #[serde(skip_serializing_if="Option::is_none")] tag: Option<String>, build: ImageBuild });
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum VmImage {
    Tag(String),
    Build(BuiltImage),
}
impl Default for VmImage {
    fn default() -> Self {
        Self::Tag("library/ubuntu:latest".into())
    }
}
impl VmImage {
    pub fn label(&self) -> &str {
        match self {
            Self::Tag(t) => t,
            Self::Build(b) => b.tag.as_deref().unwrap_or(&b.build.path),
        }
    }
}

object!(#[derive(Default)] NetworkConfig {
    /// Actual network name; otherwise the local map key is used.
    #[serde(skip_serializing_if="Option::is_none")] name: Option<String>,
    /// Owned networks default to MTU 1500. External MTU is not discovered.
    #[serde(skip_serializing_if="Option::is_none")] mtu: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] external: Option<bool>,
    /// Export this owned L2 segment through an existing host interface (0.3+).
    #[serde(skip_serializing_if="Option::is_none")] link: Option<NetworkLink>,
    #[serde(skip_serializing_if="Option::is_none")] options: Option<NetworkOptions>,
});
object!(NetworkLink { interface: String });
object!(NetworkOptions {
    #[serde(rename = "forward-lldp", skip_serializing_if = "Option::is_none")]
    forward_lldp: Option<bool>
});
object!(DeviceBuild {
    build: String,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")] parameters: BTreeMap<String,String>,
});
object!(DeviceImage {
    image: String,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")] parameters: BTreeMap<String,String>,
});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DeviceConfig {
    Build(DeviceBuild),
    Image(DeviceImage),
}
object!(VolumeConfig {
    /// Persistent raw disk capacity, e.g. 20GiB (0.4+).
    size: String
});
object!(VolumeBinding { source: String, #[serde(skip_serializing_if="Option::is_none")] read_only: Option<bool> });
object!(DeviceBinding {
    source: String, port: String,
    /// Managed network attached through this native device port.
    #[serde(skip_serializing_if="Option::is_none")] network: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] pci_address: Option<String>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] lifecycle: Vec<Lifecycle>,
});
object!(Nic {
    /// Stack-local network alias or an existing external network name.
    network: String,
    /// Static CIDR intent, e.g. 10.0.0.2/24. This is not an observed address.
    #[serde(skip_serializing_if="Option::is_none")] ip: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] mac: Option<String>,
});
impl Default for Nic {
    fn default() -> Self {
        Self {
            network: "default".into(),
            ip: None,
            mac: None,
        }
    }
}
object!(Smbios {
    #[serde(skip_serializing_if="Option::is_none")] manufacturer: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] product: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] serial: Option<String>,
});
object!(FirmwareImage { image: String });
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Firmware {
    Path(String),
    Image(FirmwareImage),
}
object!(Publication {
    #[schemars(range(min=1,max=65535))] host_port: u16,
    #[schemars(range(min=1,max=65535))] guest_port: u16,
    #[serde(skip_serializing_if="Option::is_none")] protocol: Option<Protocol>,
});
object!(LiteralEnv { value: String });
object!(HostEnv {
    #[serde(rename = "valueFrom")]
    value_from: EnvSource
});
object!(EnvSource { env: String });
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EnvValue {
    Literal(LiteralEnv),
    Host(HostEnv),
}
object!(ProbeConfig {
    #[serde(skip_serializing_if="Option::is_none")] version: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] readiness: Option<Probe>,
    #[serde(skip_serializing_if="Option::is_none")] health: Option<Probe>,
});
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Probe {
    Spec(Box<ProbeSpec>),
    Disabled(Disabled),
}
object!(ProbeSpec {
    provider: Provider,
    /// Go duration, e.g. 30s or 2m.
    #[serde(skip_serializing_if="Option::is_none")] timeout: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] interval: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] attempts: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] reboots: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] user: Option<String>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] command: Vec<String>,
    #[serde(skip_serializing_if="Option::is_none")] transport: Option<Transport>,
    #[serde(skip_serializing_if="Option::is_none")] port: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] path: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] method: Option<HttpMethod>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] success_statuses: Vec<u16>,
    #[serde(skip_serializing_if="Option::is_none")] success_marker: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] failure_marker: Option<String>,
});
object!(#[derive(Default)] VmConfig {
    image: VmImage,
    #[serde(skip_serializing_if="Option::is_none")] arch: Option<Architecture>,
    #[serde(skip_serializing_if="Option::is_none")] accelerator: Option<Accelerator>,
    #[serde(skip_serializing_if="Option::is_none")] machine_type: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] cpu_model: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] smbios: Option<Smbios>,
    #[serde(skip_serializing_if="Option::is_none")] nic_model: Option<String>,
    /// Local firmware path, or OCI firmware image in formats 0.5+.
    #[serde(skip_serializing_if="Option::is_none")] firmware: Option<Firmware>,
    #[serde(skip_serializing_if="Option::is_none")] cpus: Option<u32>,
    #[serde(skip_serializing_if="Option::is_none")] hugetlb_backed: Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] memory_mib: Option<u64>,
    #[serde(skip_serializing_if="Option::is_none")]
    #[schemars(range(min=1,max=33))] max_nic_slots: Option<u8>,
    /// Unset = one default NIC. Set to [] = zero NICs in format 0.6.
    /// List order determines NIC slots; use Up/Down to reorder.
    #[serde(skip_serializing_if="Option::is_none")] nics: Option<Vec<Nic>>,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")] devices: BTreeMap<String,DeviceBinding>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] volumes: Vec<VolumeBinding>,
    #[serde(skip_serializing_if="Option::is_none")] allow_egress: Option<bool>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] publish: Vec<Publication>,
    /// Literal values are preserved; valueFrom.env is never resolved by the editor.
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")] env: BTreeMap<String,EnvValue>,
    #[serde(skip_serializing_if="Option::is_none")] wait_ready: Option<bool>,
    /// Go duration; vmctl defaults to 30m when wait_ready is enabled.
    #[serde(skip_serializing_if="Option::is_none")] ready_timeout: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")] probes: Option<ProbeConfig>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] depends_on: Vec<String>,
    #[serde(skip_serializing_if="Option::is_none")] power_target: Option<String>,
});
impl VmConfig {
    pub fn effective_nics(&self, version: Version) -> Vec<Nic> {
        match &self.nics {
            Some(nics) if !nics.is_empty() || version == Version::V6 => nics.clone(),
            _ => vec![Nic::default()],
        }
    }
}

/// The GUI consumes the generated schema; it does not maintain another list of fields.
pub fn json_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(StackConfig)).expect("schema is JSON")
}

pub fn from_yaml(yaml: &str) -> anyhow::Result<StackConfig> {
    profiling::scope!("document.parse_yaml");
    // Going through a YAML value prevents serde_yaml's permissive scalar-to-string
    // coercions. JSON decoding enforces the wire scalar types at every depth.
    let value: serde_yaml_ng::Value = {
        profiling::scope!("document.parse_yaml.value");
        serde_yaml_ng::from_str(yaml)?
    };
    let value = {
        profiling::scope!("document.parse_yaml.json");
        serde_json::to_value(value)?
    };
    profiling::scope!("document.parse_yaml.typed");
    Ok(serde_json::from_value(value)?)
}
