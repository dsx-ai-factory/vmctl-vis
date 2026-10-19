//! Application control boundary. Drivers supply policy; this adapter invokes
//! the same typed document, terminal, and capture operations as the UI.
use crate::{App, live, manifest, workspace};
use anyhow::{Result, ensure};
use eframe::egui;
use serde_json::Value;
use vmctl_viz_api::NetworkSnapshot;
use vmctl_viz_core::ResourceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalId(pub(crate) u64);
#[derive(Clone, Copy, Debug)]
pub enum Panel {
    Resources,
    Properties,
    Topology,
    Yaml,
    Activity,
    Terminal,
    Network,
}
#[derive(Clone, Debug, Default)]
pub struct TrafficFilter {
    pub network: String,
    pub protocol: String,
    pub vni: Option<u32>,
    pub search: String,
}

pub trait Controls {
    fn focus(&mut self, resource: &ResourceId) -> Result<()>;
    fn fit(&mut self);
    fn panel(&mut self, panel: Panel);
    fn resource(&self, resource: &ResourceId) -> Option<Value>;
    fn replace_resource(&mut self, resource: &ResourceId, value: Value) -> Result<()>;
    /// Only fresh backend observations are returned.
    fn resource_state(&self, resource: &ResourceId) -> Option<String>;
    /// None means the backend or VM is not ready yet.
    fn terminal_open(&mut self, resource: &ResourceId) -> Result<Option<TerminalId>>;
    fn terminal_ready(&self, terminal: TerminalId) -> Result<bool>;
    fn terminal_focus(&mut self, terminal: TerminalId) -> Result<()>;
    fn terminal_cursor(&self, terminal: TerminalId) -> Result<u64>;
    fn terminal_output(&self, terminal: TerminalId, after: u64) -> Result<&[u8]>;
    fn terminal_send(&mut self, terminal: TerminalId, bytes: &[u8]) -> Result<()>;
    fn terminal_key(
        &mut self,
        terminal: TerminalId,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Result<()>;
    fn terminal_close(&mut self, terminal: TerminalId);
    fn terminal_transcript(&self, terminal: TerminalId) -> String;
    fn capture_start(&mut self) -> Result<bool>;
    fn capture_stop(&mut self);
    fn capture_stopped(&self) -> Result<bool>;
    fn capture_snapshot(&self) -> Result<Option<&NetworkSnapshot>>;
    fn capture_filter(&mut self, filter: &TrafficFilter);
    fn capture_close(&mut self);
    /// Wait for released sessions, including late terminal/capture creation replies.
    fn cleanup_complete(&self) -> Result<bool>;
}

/// An optional driver is supplied by a composition root. The normal app never
/// constructs one, loads executable instructions, or starts a recorder.
pub trait Driver {
    fn tick(&mut self, controls: &mut dyn Controls, ui: &mut egui::Ui);
    /// Compact controls hosted at the right of the app footer, in RTL layout.
    fn controls(&mut self, ui: &mut egui::Ui);
    fn cancel(&mut self);
    fn finished(&self) -> bool;
}
pub struct Options {
    pub viewport: [u32; 2],
    pub theme: egui::Theme,
    pub driver: Box<dyn Driver>,
}

pub(crate) struct AppControls<'a> {
    pub app: &'a mut App,
    pub ctx: egui::Context,
    pub live: live::State,
}
impl Controls for AppControls<'_> {
    fn focus(&mut self, id: &ResourceId) -> Result<()> {
        ensure!(
            self.app.doc.resource(id).is_some(),
            "resource not found: {}",
            id.name
        );
        self.app.workspace.open(workspace::Panel::Topology);
        self.app
            .select(Some(id.clone()), &manifest::topology(&self.app.doc));
        self.app.sidebar_reveal = Some(id.clone());
        Ok(())
    }
    fn fit(&mut self) {
        self.app.graph.fit = true;
        self.app.workspace.open(workspace::Panel::Topology);
    }
    fn panel(&mut self, panel: Panel) {
        self.app.workspace.open(match panel {
            Panel::Resources => workspace::Panel::Resources,
            Panel::Properties => workspace::Panel::Properties,
            Panel::Topology => workspace::Panel::Topology,
            Panel::Yaml => workspace::Panel::Yaml,
            Panel::Activity => workspace::Panel::Activity,
            Panel::Terminal => workspace::Panel::Terminals,
            Panel::Network => workspace::Panel::Network,
        });
    }
    fn resource(&self, id: &ResourceId) -> Option<Value> {
        self.app.doc.resource(id)
    }
    fn replace_resource(&mut self, id: &ResourceId, value: Value) -> Result<()> {
        self.app.doc.replace_resource(id, value)?;
        self.app
            .select(Some(id.clone()), &manifest::topology(&self.app.doc));
        self.app.workspace.open(workspace::Panel::Properties);
        Ok(())
    }
    fn resource_state(&self, id: &ResourceId) -> Option<String> {
        self.live
            .resources
            .get(id)
            .filter(|_| self.live.fresh)
            .map(|r| r.state().to_owned())
    }
    fn terminal_open(&mut self, resource: &ResourceId) -> Result<Option<TerminalId>> {
        ensure!(
            resource.kind == vmctl_viz_core::ResourceKind::Vm,
            "terminal requires a VM"
        );
        if !self.live.fresh {
            return Ok(None);
        }
        let Some(stack) = &self.live.stack else {
            return Ok(None);
        };
        if !stack
            .resources
            .iter()
            .any(|r| r.name == resource.name && r.has_terminal())
        {
            return Ok(None);
        }
        let id = self.app.live.terminal.automation_open(
            &self.ctx,
            &self.app.launcher.client(),
            stack,
            &resource.name,
            true,
        )?;
        self.app.workspace.open(workspace::Panel::Terminals);
        Ok(Some(TerminalId(id)))
    }
    fn terminal_ready(&self, id: TerminalId) -> Result<bool> {
        self.app.live.terminal.automation_ready(id.0)
    }
    fn terminal_focus(&mut self, id: TerminalId) -> Result<()> {
        self.app.workspace.open(workspace::Panel::Terminals);
        self.app.live.terminal.automation_focus(&self.ctx, id.0)
    }
    fn terminal_cursor(&self, id: TerminalId) -> Result<u64> {
        self.app.live.terminal.automation_cursor(id.0)
    }
    fn terminal_output(&self, id: TerminalId, after: u64) -> Result<&[u8]> {
        self.app.live.terminal.automation_output(id.0, after)
    }
    fn terminal_send(&mut self, id: TerminalId, bytes: &[u8]) -> Result<()> {
        self.app.live.terminal.automation_send(id.0, bytes)
    }
    fn terminal_key(
        &mut self,
        id: TerminalId,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Result<()> {
        self.app.live.terminal.automation_key(id.0, key, modifiers)
    }
    fn terminal_close(&mut self, id: TerminalId) {
        self.app.live.terminal.automation_close(&self.ctx, id.0);
    }
    fn terminal_transcript(&self, id: TerminalId) -> String {
        self.app.live.terminal.automation_transcript(id.0)
    }
    fn capture_start(&mut self) -> Result<bool> {
        if !self.live.fresh {
            return Ok(false);
        }
        let Some(stack) = &self.live.stack else {
            return Ok(false);
        };
        self.app
            .live
            .network
            .start(&self.ctx, &self.app.launcher.client(), stack)?;
        self.app.workspace.open(workspace::Panel::Network);
        Ok(true)
    }
    fn capture_stop(&mut self) {
        self.app.live.network.stop(&self.ctx);
    }
    fn capture_stopped(&self) -> Result<bool> {
        self.app.live.network.automation_stopped()
    }
    fn capture_snapshot(&self) -> Result<Option<&NetworkSnapshot>> {
        self.app
            .live
            .network
            .automation_snapshot(self.ctx.input(|i| i.time))
    }
    fn capture_filter(&mut self, filter: &TrafficFilter) {
        self.app.live.network.automation_filter(filter);
        self.app.workspace.open(workspace::Panel::Network);
    }
    fn capture_close(&mut self) {
        self.app.live.network.reset(&self.ctx);
    }
    fn cleanup_complete(&self) -> Result<bool> {
        Ok(self.app.live.terminal.automation_cleanup()?
            && self.app.live.network.automation_cleanup()?)
    }
}
