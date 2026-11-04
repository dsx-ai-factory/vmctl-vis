// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Portable scenario contract. Files are resolved by the launch adapter.
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use vmctl_viz_core::{ResourceId, ResourceKind};

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(transparent)]
pub struct Seconds(pub f64);
impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let (number, scale) = if let Some(s) = text.strip_suffix("ms") {
            (s, 0.001)
        } else if let Some(s) = text.strip_suffix('s') {
            (s, 1.)
        } else if let Some(s) = text.strip_suffix('m') {
            (s, 60.)
        } else {
            return Err(serde::de::Error::custom(
                "use a duration such as 250ms, 5s, or 2m",
            ));
        };
        let value = number.parse::<f64>().map_err(serde::de::Error::custom)? * scale;
        if !value.is_finite() || !(0. ..=86400.).contains(&value) {
            return Err(serde::de::Error::custom(
                "duration must be between 0s and 24h",
            ));
        }
        Ok(Self(value))
    }
}
fn timeout() -> Seconds {
    Seconds(30.)
}
fn yes() -> bool {
    true
}
fn fps() -> u32 {
    30
}
fn capture_fps() -> u32 {
    60
}
fn viewport() -> [u32; 2] {
    [1500, 960]
}
fn output() -> String {
    "artifacts/scenarios".into()
}
fn interpreter() -> Vec<String> {
    vec!["sh".into(), "-c".into()]
}
fn packets() -> u64 {
    1
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub presentation: Presentation,
    #[serde(default)]
    pub recording: Recording,
    #[serde(default)]
    pub defaults: Defaults,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    pub timeout: Seconds,
    pub terminal_clear: bool,
}
impl Default for Defaults {
    fn default() -> Self {
        Self {
            timeout: timeout(),
            terminal_clear: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Pacing {
    #[default]
    Demo,
    Test,
}
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Presentation {
    pub viewport: [u32; 2],
    pub fullscreen: bool,
    pub bottom_height: f32,
    pub scale: f32,
    pub theme: Theme,
    pub pacing: Pacing,
    pub start_paused: bool,
}
impl Default for Presentation {
    fn default() -> Self {
        Self {
            viewport: viewport(),
            fullscreen: true,
            bottom_height: 0.42,
            scale: 1.0,
            theme: Theme::default(),
            pacing: Pacing::default(),
            start_paused: false,
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    pub enabled: bool,
    pub auto_start: bool,
    pub fps: u32,
    pub capture_fps: u32,
    pub output: String,
}
impl Default for Recording {
    fn default() -> Self {
        Self {
            enabled: yes(),
            auto_start: true,
            fps: fps(),
            capture_fps: capture_fps(),
            output: output(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Step {
    pub id: Option<String>,
    pub timeout: Option<Seconds>,
    pub breakpoint: bool,
    pub action: Action,
}
impl<'de> Deserialize<'de> for Step {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut fields = serde_json::Map::<String, Value>::deserialize(d)?;
        let id = fields
            .remove("id")
            .map(serde_json::from_value)
            .transpose()
            .map_err(serde::de::Error::custom)?;
        let timeout = fields
            .remove("timeout")
            .map(serde_json::from_value)
            .transpose()
            .map_err(serde::de::Error::custom)?;
        let breakpoint = fields
            .remove("break")
            .map(serde_json::from_value)
            .transpose()
            .map_err(serde::de::Error::custom)?
            .unwrap_or(false);
        if fields.len() != 1 {
            return Err(serde::de::Error::custom(
                "each step requires exactly one action",
            ));
        }
        let action =
            serde_json::from_value(Value::Object(fields)).map_err(serde::de::Error::custom)?;
        Ok(Self {
            id,
            timeout,
            breakpoint,
            action,
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
pub enum Action {
    #[serde(rename = "recording.start")]
    StartRecording(Empty),
    #[serde(rename = "chapter")]
    Chapter(Chapter),
    #[serde(rename = "slide")]
    Slide(Slide),
    #[serde(rename = "view.focus")]
    Focus(Resource),
    #[serde(rename = "view.select")]
    Select(Selection),
    #[serde(rename = "view.deselect")]
    Deselect(Empty),
    #[serde(rename = "view.fit")]
    Fit(Fit),
    #[serde(rename = "panel.open")]
    Panel(Panel),
    #[serde(rename = "panel.close")]
    ClosePanel(Panel),
    #[serde(rename = "panel.maximize")]
    MaximizePanel(Panel),
    #[serde(rename = "panel.restore")]
    RestorePanel(Empty),
    #[serde(rename = "property.set")]
    SetProperty(PropertySet),
    #[serde(rename = "property.expect")]
    ExpectProperty(PropertyExpect),
    #[serde(rename = "wait")]
    Wait(ResourceWait),
    #[serde(rename = "terminal.open")]
    OpenTerminal(TerminalOpen),
    #[serde(rename = "terminal.run")]
    RunTerminal(TerminalRun),
    #[serde(rename = "terminal.send")]
    SendTerminal(TerminalSend),
    #[serde(rename = "terminal.key")]
    KeyTerminal(TerminalKey),
    #[serde(rename = "terminal.expect")]
    ExpectTerminal(TerminalExpect),
    #[serde(rename = "terminal.wait")]
    WaitTerminal(String),
    #[serde(rename = "terminal.close")]
    CloseTerminal(String),
    #[serde(rename = "network.capture.start")]
    StartCapture(CaptureStart),
    #[serde(rename = "network.capture.stop")]
    StopCapture(String),
    #[serde(rename = "network.show")]
    ShowNetwork(NetworkShow),
    #[serde(rename = "network.expect")]
    ExpectNetwork(NetworkExpect),
    #[serde(rename = "network.snapshot")]
    SnapshotNetwork(NetworkSnapshot),
    #[serde(rename = "hold")]
    Hold(Seconds),
    #[serde(rename = "screenshot")]
    Screenshot(String),
}
impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Self::StartRecording(_) => "recording.start",
            Self::Chapter(_) => "chapter",
            Self::Slide(_) => "slide",
            Self::Focus(_) => "view.focus",
            Self::Select(_) => "view.select",
            Self::Deselect(_) => "view.deselect",
            Self::Fit(_) => "view.fit",
            Self::Panel(_) => "panel.open",
            Self::ClosePanel(_) => "panel.close",
            Self::MaximizePanel(_) => "panel.maximize",
            Self::RestorePanel(_) => "panel.restore",
            Self::SetProperty(_) => "property.set",
            Self::ExpectProperty(_) => "property.expect",
            Self::Wait(_) => "wait",
            Self::OpenTerminal(_) => "terminal.open",
            Self::RunTerminal(_) => "terminal.run",
            Self::SendTerminal(_) => "terminal.send",
            Self::KeyTerminal(_) => "terminal.key",
            Self::ExpectTerminal(_) => "terminal.expect",
            Self::WaitTerminal(_) => "terminal.wait",
            Self::CloseTerminal(_) => "terminal.close",
            Self::StartCapture(_) => "network.capture.start",
            Self::StopCapture(_) => "network.capture.stop",
            Self::ShowNetwork(_) => "network.show",
            Self::ExpectNetwork(_) => "network.expect",
            Self::SnapshotNetwork(_) => "network.snapshot",
            Self::Hold(_) => "hold",
            Self::Screenshot(_) => "screenshot",
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chapter {
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(skip)]
    pub(crate) prepared_image: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slide {
    pub title: Option<String>,
    #[serde(default)]
    pub body: String,
    pub image: Option<String>,
    #[serde(skip)]
    pub(crate) prepared_image: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub resource: Selector,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fit {
    #[serde(default)]
    pub resources: Vec<Selector>,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub resources: Vec<Selector>,
    #[serde(default)]
    pub others: vmctl_viz_vis::automation::OtherNodes,
    #[serde(default)]
    pub inverse: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    pub kind: Kind,
    pub name: String,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Vm,
    Network,
    Device,
    Volume,
    Image,
}
impl Selector {
    pub fn id(&self) -> ResourceId {
        ResourceId::new(
            match self.kind {
                Kind::Vm => ResourceKind::Vm,
                Kind::Network => ResourceKind::Network,
                Kind::Device => ResourceKind::Device,
                Kind::Volume => ResourceKind::Volume,
                Kind::Image => ResourceKind::Image,
            },
            &self.name,
        )
    }
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Resources,
    Properties,
    Topology,
    Yaml,
    Activity,
    Terminal,
    Network,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertySet {
    pub resource: Selector,
    pub path: String,
    pub value: Value,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyExpect {
    pub resource: Selector,
    pub path: String,
    pub equals: Value,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceWait {
    pub resource: Selector,
    pub state: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalOpen {
    pub resource: Selector,
    #[serde(rename = "as")]
    pub alias: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRun {
    pub terminal: String,
    pub clear: Option<bool>,
    pub command: Option<String>,
    pub script: Option<String>,
    pub file: Option<String>,
    #[serde(default = "interpreter")]
    pub interpreter: Vec<String>,
    #[serde(default)]
    pub expect_exit: i32,
    #[serde(default = "yes")]
    pub wait: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSend {
    pub terminal: String,
    pub text: String,
    #[serde(default = "yes")]
    pub focus: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalKey {
    pub terminal: String,
    pub key: Key,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Enter,
    Tab,
    Escape,
    CtrlC,
    CtrlD,
    Up,
    Down,
    Left,
    Right,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalExpect {
    pub terminal: String,
    pub contains: String,
    pub source: Option<TerminalExpectSource>,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalExpectSource {
    Command,
    Terminal,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureStart {
    #[serde(rename = "as")]
    pub alias: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkFilter {
    pub network: String,
    pub protocol: String,
    pub vni: vmctl_viz_vis::automation::VniFilter,
    pub search: String,
    pub include_related: bool,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkColor {
    Network,
    Vni,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkShow {
    pub capture: String,
    pub color_by: Option<NetworkColor>,
    #[serde(default)]
    pub filter: NetworkFilter,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkExpect {
    pub capture: String,
    pub since: Option<String>,
    pub network: Option<String>,
    pub protocol: Option<String>,
    pub source_vm: Option<String>,
    pub destination_vm: Option<String>,
    pub source_ip: Option<String>,
    pub destination_ip: Option<String>,
    pub destination_port: Option<u16>,
    pub vni: Option<u32>,
    #[serde(default = "packets")]
    pub min_packets: u64,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkSnapshot {
    pub capture: String,
    pub name: String,
}

impl Config {
    pub fn parse(yaml: &str) -> Result<Self> {
        // JSON conversion keeps the on-disk representation ordinary mappings,
        // independent of serde_yaml's enum tags.
        let value: Value = serde_yaml_ng::from_str(yaml)?;
        let config: Self = serde_json::from_value(value)?;
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported scenario version {}",
            self.version
        );
        ensure!(
            !self.name.trim().is_empty() && !self.source.is_empty(),
            "name and source are required"
        );
        ensure!(!self.steps.is_empty(), "scenario has no steps");
        ensure!(
            self.defaults.timeout.0 > 0.,
            "default timeout must be positive"
        );
        ensure!(
            (1..=60).contains(&self.recording.fps),
            "recording fps must be 1–60"
        );
        ensure!(
            (1..=120).contains(&self.recording.capture_fps)
                && self.recording.capture_fps >= self.recording.fps,
            "capture_fps must be between recording fps and 120"
        );
        let starts = self
            .steps
            .iter()
            .filter(|step| matches!(step.action, Action::StartRecording(_)))
            .count();
        ensure!(starts <= 1, "recording.start may appear only once");
        ensure!(
            self.recording.auto_start || !self.recording.enabled || starts == 1,
            "recording.auto_start: false requires a recording.start step"
        );
        let [w, h] = self.presentation.viewport;
        ensure!(
            (0.75..=2.0).contains(&self.presentation.scale),
            "scale must be between 0.75 and 2.0"
        );
        ensure!(
            (0.15..=0.75).contains(&self.presentation.bottom_height),
            "bottom_height must be between 0.15 and 0.75"
        );
        ensure!(
            (1050..=3840).contains(&w) && (700..=2160).contains(&h) && w % 2 == 0 && h % 2 == 0,
            "viewport must have even dimensions between 1050×700 and 3840×2160"
        );
        let mut ids = BTreeSet::new();
        let mut terminals = BTreeSet::new();
        let mut screenshots = BTreeSet::from(["final.png".to_string(), "failure.png".to_string()]);
        let mut capture = None;
        let mut snapshots = BTreeSet::new();
        for (index, step) in self.steps.iter().enumerate() {
            if let Some(id) = &step.id {
                ensure!(
                    !id.is_empty() && ids.insert(id),
                    "duplicate or empty step id: {id}"
                );
            }
            ensure!(
                step.timeout.is_none_or(|t| t.0 > 0.),
                "step {} timeout must be positive",
                index + 1
            );
            let terminal = match &step.action {
                Action::Chapter(v) => {
                    ensure!(
                        !v.title.trim().is_empty()
                            && v.title.chars().count() <= 120
                            && v.subtitle.chars().count() <= 240
                            && !v
                                .title
                                .chars()
                                .chain(v.subtitle.chars())
                                .any(char::is_control),
                        "chapter requires a single-line title up to 120 characters and subtitle up to 240 characters"
                    );
                    None
                }
                Action::Slide(v) => {
                    ensure!(
                        v.title.is_some() != v.image.is_some(),
                        "slide requires either title and optional body, or image"
                    );
                    if let Some(title) = &v.title {
                        ensure!(
                            !title.trim().is_empty()
                                && title.chars().count() <= 120
                                && v.body.chars().count() <= 2000
                                && !title
                                    .chars()
                                    .chain(v.body.chars())
                                    .any(|c| { c.is_control() && c != '\n' && c != '\t' }),
                            "slide requires a title up to 120 characters and body up to 2000 characters, without control characters"
                        );
                    }
                    if let Some(image) = &v.image {
                        ensure!(
                            !image.trim().is_empty() && v.body.is_empty(),
                            "image slides require a PNG path and no body"
                        );
                    }
                    None
                }
                Action::OpenTerminal(v) => {
                    ensure!(
                        matches!(v.resource.kind, Kind::Vm),
                        "terminal.open requires a VM"
                    );
                    ensure!(
                        !v.alias.is_empty() && terminals.insert(v.alias.clone()),
                        "duplicate or empty terminal: {}",
                        v.alias
                    );
                    None
                }
                Action::RunTerminal(v) => {
                    ensure!(
                        [v.command.is_some(), v.script.is_some(), v.file.is_some()]
                            .into_iter()
                            .filter(|v| *v)
                            .count()
                            == 1,
                        "terminal.run requires exactly one of command, script, file"
                    );
                    ensure!(
                        !v.interpreter.is_empty()
                            && v.interpreter
                                .iter()
                                .all(|s| !s.is_empty() && !s.contains('\0')),
                        "interpreter must be a nonempty argument list"
                    );
                    ensure!(
                        (0..=255).contains(&v.expect_exit),
                        "expect_exit must be 0–255"
                    );
                    if let Some(text) = v.command.as_ref().or(v.script.as_ref()) {
                        ensure!(
                            !text.contains('\0') && text.len() <= 128 * 1024,
                            "terminal script must be UTF-8 text without NUL, at most 128 KiB"
                        );
                    }
                    Some(&v.terminal)
                }
                Action::SendTerminal(v) => Some(&v.terminal),
                Action::KeyTerminal(v) => Some(&v.terminal),
                Action::ExpectTerminal(v) => {
                    ensure!(
                        !v.contains.is_empty(),
                        "terminal.expect contains must not be empty"
                    );
                    Some(&v.terminal)
                }
                Action::WaitTerminal(v) => Some(v),
                Action::CloseTerminal(v) => {
                    ensure!(terminals.remove(v), "unknown terminal: {v}");
                    None
                }
                Action::StartCapture(v) => {
                    ensure!(
                        capture.is_none() && !v.alias.is_empty(),
                        "only one named capture may run at a time"
                    );
                    capture = Some(&v.alias);
                    snapshots.clear();
                    None
                }
                Action::StopCapture(v) => {
                    ensure!(capture == Some(v), "unknown capture: {v}");
                    capture = None;
                    None
                }
                Action::ShowNetwork(v) => {
                    ensure!(
                        capture == Some(&v.capture),
                        "unknown capture: {}",
                        v.capture
                    );
                    None
                }
                Action::ExpectNetwork(v) => {
                    ensure!(
                        capture == Some(&v.capture),
                        "unknown capture: {}",
                        v.capture
                    );
                    ensure!(v.min_packets > 0, "min_packets must be positive");
                    if let Some(name) = &v.since {
                        ensure!(snapshots.contains(name), "unknown network snapshot: {name}");
                    }
                    None
                }
                Action::SnapshotNetwork(v) => {
                    ensure!(
                        capture == Some(&v.capture),
                        "unknown capture: {}",
                        v.capture
                    );
                    ensure!(
                        !v.name.trim().is_empty() && snapshots.insert(v.name.clone()),
                        "duplicate or empty network snapshot: {}",
                        v.name
                    );
                    None
                }
                Action::Screenshot(name) => {
                    validate_screenshot(name)?;
                    ensure!(
                        screenshots.insert(name.clone()),
                        "duplicate or reserved screenshot: {name}"
                    );
                    None
                }
                _ => None,
            };
            if let Some(alias) = terminal {
                ensure!(terminals.contains(alias), "unknown terminal: {alias}");
            }
        }
        Ok(())
    }
}
pub fn validate_screenshot(name: &str) -> Result<()> {
    if !name.ends_with(".png")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
        || name == ".png"
    {
        bail!("screenshot must be a .png filename without directories");
    }
    Ok(())
}
