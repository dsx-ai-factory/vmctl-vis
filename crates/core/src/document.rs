// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use crate::schema::*;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    io::{Read, Write},
    time::Duration,
};
#[cfg(not(target_arch = "wasm32"))]
use tokio::{process::Command, time::timeout};

const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;

/// Read a local manifest without trusting its reported size or special-file type.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_manifest(path: &Path) -> Result<Vec<u8>> {
    // Reject special paths before opening them (notably Windows devices/pipes).
    ensure!(
        std::fs::metadata(path)?.is_file(),
        "manifest must be a regular file"
    );
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // A path can become a FIFO between metadata and open. Nonblocking open lets
    // the descriptor check reject that replacement without waiting for a writer.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "manifest must be a regular file");
    ensure!(
        metadata.len() <= MAX_MANIFEST_BYTES,
        "manifest exceeds 16 MiB"
    );
    read_manifest_bytes(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_manifest_bytes(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST_BYTES,
        "manifest exceeds 16 MiB"
    );
    Ok(bytes)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod file_read_tests {
    use super::*;

    #[test]
    fn actual_read_limit_stops_a_growing_file_or_unbounded_source() {
        let mut source = std::io::repeat(b' ').take(MAX_MANIFEST_BYTES + 128);
        let error = read_manifest_bytes(&mut source).unwrap_err();
        assert_eq!(error.to_string(), "manifest exceeds 16 MiB");
        assert_eq!(source.limit(), 127, "read beyond the manifest limit");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ResourceKind {
    Vm,
    Network,
    Device,
    Volume,
    Image,
}
impl ResourceKind {
    pub const ALL: [Self; 5] = [
        Self::Vm,
        Self::Network,
        Self::Device,
        Self::Volume,
        Self::Image,
    ];
    pub fn collection(self) -> &'static str {
        match self {
            Self::Vm => "vms",
            Self::Network => "networks",
            Self::Device => "devices",
            Self::Volume => "volumes",
            Self::Image => "images",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Vm => "VM",
            Self::Network => "Network",
            Self::Device => "Device",
            Self::Volume => "Volume",
            Self::Image => "Image (0.1)",
        }
    }
    pub fn schema_name(self) -> &'static str {
        match self {
            Self::Vm => "VmConfig",
            Self::Network => "NetworkConfig",
            Self::Device => "DeviceConfig",
            Self::Volume => "VolumeConfig",
            Self::Image => "ImageConfig",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ResourceId {
    pub kind: ResourceKind,
    pub name: String,
}
impl ResourceId {
    pub fn new(kind: ResourceKind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
        }
    }
}

pub struct Document {
    pub config: StackConfig,
    pub source: Option<PathBuf>,
    pub base: PathBuf,
    baseline: StackConfig,
    undo: VecDeque<StackConfig>,
    redo: Vec<StackConfig>,
}
impl Document {
    pub fn new(config: StackConfig, base: PathBuf) -> Self {
        profiling::scope!("document.new");
        Self {
            baseline: config.clone(),
            config,
            base,
            source: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(file: &Path) -> Result<Self> {
        profiling::scope!("document.load");
        let source = std::fs::canonicalize(file)
            .with_context(|| format!("cannot open {}", file.display()))?;
        let bytes = read_manifest(&source)?;
        let config = from_yaml(std::str::from_utf8(&bytes).context("manifest must be UTF-8 text")?)
            .context("unsupported or invalid stack schema")?;
        let mut doc = Self::new(
            config,
            source.parent().context("file has no parent")?.into(),
        );
        doc.source = Some(source);
        Ok(doc)
    }
    /// Import a browser file without filesystem access or path resolution.
    /// The filename supplies a display name only; relative paths stay untouched.
    pub fn from_upload(filename: &str, bytes: &[u8]) -> Result<Self> {
        profiling::scope!("document.from_upload");
        ensure!(
            bytes.len() as u64 <= MAX_MANIFEST_BYTES,
            "YAML files must be 16 MiB or smaller"
        );
        let filename = filename.rsplit(['/', '\\']).next().unwrap_or("stack.yaml");
        let path = Path::new(filename);
        ensure!(
            path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml")
            }),
            "Choose a .yaml or .yml stack config"
        );
        let text = std::str::from_utf8(bytes).context("stack config must be UTF-8 text")?;
        let config = from_yaml(text.trim_start_matches('\u{feff}'))
            .context("unsupported or invalid stack schema")?;
        let mut doc = Self::new(config, PathBuf::from(path.file_stem().unwrap_or_default()));
        doc.source = Some(path.into());
        Ok(doc)
    }

    pub fn name(&self) -> String {
        self.config
            .name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                self.base
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
    }
    pub fn dirty(&self) -> bool {
        self.config != self.baseline
    }
    pub fn commit(&mut self, config: StackConfig) {
        if config == self.config {
            return;
        }
        self.undo
            .push_back(std::mem::replace(&mut self.config, config));
        if self.undo.len() > 100 {
            self.undo.pop_front();
        }
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(c) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.config, c));
        }
    }
    pub fn redo(&mut self) {
        if let Some(c) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(&mut self.config, c));
        }
    }
    pub fn mark_exported(&mut self, config: StackConfig) {
        self.baseline = config;
    }
    pub fn resources(&self) -> Vec<ResourceId> {
        profiling::scope!("document.resources");
        // Enumerating names must not serialize every VM and nested property.
        ResourceKind::ALL
            .into_iter()
            .flat_map(|kind| {
                let names: Vec<_> = match kind {
                    ResourceKind::Vm => self.config.vms.keys().collect(),
                    ResourceKind::Network => self.config.networks.keys().collect(),
                    ResourceKind::Device => self.config.devices.keys().collect(),
                    ResourceKind::Volume => self.config.volumes.keys().collect(),
                    ResourceKind::Image => self.config.images.keys().collect(),
                };
                names
                    .into_iter()
                    .map(move |name| ResourceId::new(kind, name))
            })
            .collect()
    }
    pub fn resource(&self, id: &ResourceId) -> Option<serde_json::Value> {
        profiling::scope!("document.resource");
        // Only the selected resource is needed by the property form.
        match id.kind {
            ResourceKind::Vm => serde_json::to_value(self.config.vms.get(&id.name)?),
            ResourceKind::Network => serde_json::to_value(self.config.networks.get(&id.name)?),
            ResourceKind::Device => serde_json::to_value(self.config.devices.get(&id.name)?),
            ResourceKind::Volume => serde_json::to_value(self.config.volumes.get(&id.name)?),
            ResourceKind::Image => serde_json::to_value(self.config.images.get(&id.name)?),
        }
        .ok()
    }
    pub fn replace_resource(&mut self, id: &ResourceId, value: serde_json::Value) -> Result<()> {
        profiling::scope!("document.replace_resource");
        // Deserialize the edited resource once. Serializing the whole stack
        // through a JSON tree made a single-field edit scale with every field.
        let mut config = self.config.clone();
        match id.kind {
            ResourceKind::Vm => {
                *config
                    .vms
                    .get_mut(&id.name)
                    .context("resource no longer exists")? = serde_json::from_value(value)?
            }
            ResourceKind::Network => {
                *config
                    .networks
                    .get_mut(&id.name)
                    .context("resource no longer exists")? = serde_json::from_value(value)?
            }
            ResourceKind::Device => {
                *config
                    .devices
                    .get_mut(&id.name)
                    .context("resource no longer exists")? = serde_json::from_value(value)?
            }
            ResourceKind::Volume => {
                *config
                    .volumes
                    .get_mut(&id.name)
                    .context("resource no longer exists")? = serde_json::from_value(value)?
            }
            ResourceKind::Image => {
                *config
                    .images
                    .get_mut(&id.name)
                    .context("resource no longer exists")? = serde_json::from_value(value)?
            }
        }
        self.commit(config);
        Ok(())
    }
    pub fn create(&mut self, kind: ResourceKind) -> Result<ResourceId> {
        let mut root = serde_json::to_value(&self.config)?;
        let collection = kind.collection();
        let stem = match kind {
            ResourceKind::Vm => "vm",
            ResourceKind::Network => "network",
            ResourceKind::Device => "device",
            ResourceKind::Volume => "volume",
            ResourceKind::Image => "image",
        };
        let mut i = 1;
        while root[collection].get(format!("{stem}-{i}")).is_some() {
            i += 1;
        }
        let name = format!("{stem}-{i}");
        let value = match kind {
            ResourceKind::Vm => serde_json::to_value(VmConfig::default())?,
            ResourceKind::Network => serde_json::json!({"mtu":1500}),
            ResourceKind::Device => {
                serde_json::json!({"image":"registry.example.com/devices/example:latest"})
            }
            ResourceKind::Volume => serde_json::json!({"size":"20GiB"}),
            ResourceKind::Image => serde_json::json!({"build":"."}),
        };
        if root.get(collection).is_none() {
            root[collection] = serde_json::json!({});
        }
        root[collection][&name] = value;
        self.commit(serde_json::from_value(root)?);
        Ok(ResourceId::new(kind, name))
    }
    /// Rename declarations and explicit references together. External network
    /// names are left alone; only stack-local aliases are rewritten.
    pub fn rename(&mut self, id: &ResourceId, new_name: &str) -> Result<ResourceId> {
        ensure!(!new_name.trim().is_empty(), "name cannot be empty");
        if new_name == id.name {
            return Ok(id.clone());
        }
        ensure!(
            id.kind != ResourceKind::Network || new_name != "default",
            "default is reserved for implicit NIC references; choose another network alias"
        );
        let mut root = serde_json::to_value(&self.config)?;
        let map = root[id.kind.collection()]
            .as_object_mut()
            .context("resource not found")?;
        ensure!(
            !map.contains_key(new_name),
            "that resource name already exists"
        );
        let value = map.remove(&id.name).context("resource not found")?;
        map.insert(new_name.into(), value);
        let mut next: StackConfig = serde_json::from_value(root)?;
        for vm in next.vms.values_mut() {
            match id.kind {
                ResourceKind::Vm => {
                    for dep in &mut vm.depends_on {
                        if *dep == id.name {
                            *dep = new_name.into();
                        }
                    }
                    if vm.power_target.as_deref() == Some(&id.name) {
                        vm.power_target = Some(new_name.into());
                    }
                }
                ResourceKind::Network => {
                    if id.name != "default" {
                        if let Some(nics) = &mut vm.nics {
                            for nic in nics {
                                if nic.network == id.name {
                                    nic.network = new_name.into();
                                }
                            }
                        }
                        for binding in vm.devices.values_mut() {
                            if binding.network.as_deref() == Some(&id.name) {
                                binding.network = Some(new_name.into());
                            }
                        }
                    }
                }
                ResourceKind::Device => {
                    for b in vm.devices.values_mut() {
                        if b.source == id.name {
                            b.source = new_name.into();
                        }
                    }
                }
                ResourceKind::Volume => {
                    for b in &mut vm.volumes {
                        if b.source == id.name {
                            b.source = new_name.into();
                        }
                    }
                }
                ResourceKind::Image => {
                    if let VmImage::Tag(t) = &mut vm.image
                        && *t == id.name
                    {
                        *t = new_name.into();
                    }
                }
            }
        }
        self.commit(next);
        Ok(ResourceId::new(id.kind, new_name))
    }
    /// Prevent dangling declarations. Detach via the typed VM properties first.
    pub fn delete(&mut self, id: &ResourceId) -> Result<()> {
        for (name, vm) in &self.config.vms {
            let used = match id.kind {
                ResourceKind::Vm => {
                    vm.depends_on.contains(&id.name) || vm.power_target.as_deref() == Some(&id.name)
                }
                ResourceKind::Network => {
                    id.name != "default"
                        && (vm
                            .nics
                            .as_ref()
                            .is_some_and(|n| n.iter().any(|n| n.network == id.name))
                            || vm
                                .devices
                                .values()
                                .any(|b| b.network.as_deref() == Some(&id.name)))
                }
                ResourceKind::Device => vm.devices.values().any(|b| b.source == id.name),
                ResourceKind::Volume => vm.volumes.iter().any(|b| b.source == id.name),
                ResourceKind::Image => matches!(&vm.image,VmImage::Tag(t) if *t==id.name),
            };
            if used {
                bail!(
                    "{} is referenced by VM {name}; remove that attachment/reference first",
                    id.name
                );
            }
        }
        let mut root = serde_json::to_value(&self.config)?;
        root[id.kind.collection()]
            .as_object_mut()
            .context("resource not found")?
            .remove(&id.name)
            .context("resource not found")?;
        self.commit(serde_json::from_value(root)?);
        Ok(())
    }
    pub fn export_job(&self) -> ExportJob {
        ExportJob {
            config: self.config.clone(),
            base: self.base.clone(),
            name: self.name(),
        }
    }
}

#[derive(Clone)]
pub struct ExportJob {
    pub config: StackConfig,
    pub base: PathBuf,
    pub name: String,
}
impl ExportJob {
    /// Keep relative file references and implicit stack names stable when the
    /// output lives in a different directory. Never resolve host env references.
    pub fn for_directory(&self, dir: &Path) -> StackConfig {
        let mut c = self.config.clone();
        if c.name.as_deref().is_none_or(str::is_empty) {
            c.name = Some(self.name.clone());
        }
        if dir == self.base {
            return c;
        }
        let rebase = |s: &mut String| {
            if !s.is_empty() && Path::new(s).is_relative() {
                *s = self.base.join(&*s).display().to_string();
            }
        };
        for image in c.images.values_mut() {
            rebase(&mut image.build);
        }
        for device in c.devices.values_mut() {
            if let DeviceConfig::Build(d) = device {
                rebase(&mut d.build);
            }
        }
        for vm in c.vms.values_mut() {
            if let VmImage::Build(b) = &mut vm.image {
                rebase(&mut b.build.path);
            }
            if let Some(Firmware::Path(p)) = &mut vm.firmware {
                rebase(p);
            }
        }
        c
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn validate(&self, vm_bin: &Path, deadline: Duration) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut file = tempfile::Builder::new()
            .prefix(".vmctl-viz-check-")
            .suffix(".yaml")
            .tempfile_in(dir.path())?;
        file.write_all(serde_yaml_ng::to_string(&self.for_directory(dir.path()))?.as_bytes())?;
        validate_file(file.path(), vm_bin, deadline).await
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn export(
        &self,
        destination: &Path,
        vm_bin: &Path,
        deadline: Duration,
    ) -> Result<PathBuf> {
        let absolute = std::path::absolute(destination)?;
        let dir = std::fs::canonicalize(absolute.parent().context("output has no directory")?)
            .context("output directory does not exist")?;
        let output = dir.join(absolute.file_name().context("output needs a filename")?);
        ensure!(
            !output.exists(),
            "{} already exists; choose a new filename",
            output.display()
        );
        let yaml = serde_yaml_ng::to_string(&self.for_directory(&dir))?;
        let mut file = tempfile::Builder::new()
            .prefix(".vmctl-viz-export-")
            .suffix(".yaml")
            .tempfile_in(&dir)?;
        file.write_all(yaml.as_bytes())?;
        file.as_file_mut().sync_all()?;
        validate_file(file.path(), vm_bin, deadline).await?;
        file.persist_noclobber(&output)
            .map_err(|e| anyhow::anyhow!("could not create {}: {}", output.display(), e.error))?;
        Ok(output)
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub async fn validate_file(path: &Path, vm_bin: &Path, deadline: Duration) -> Result<()> {
    let output = timeout(
        deadline,
        Command::new(vm_bin)
            .args(["stack", "validate", "-f"])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("vm stack validate timed out")?
    .with_context(|| {
        format!(
            "cannot run {}; install vm or set --vm-bin",
            vm_bin.display()
        )
    })?;
    ensure!(
        output.status.success(),
        "vmctl validation failed: {}{}",
        String::from_utf8_lossy(&output.stderr).trim(),
        String::from_utf8_lossy(&output.stdout).trim()
    );
    Ok(())
}
