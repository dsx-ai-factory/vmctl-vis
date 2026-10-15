//! HTTP contract shared by the native launcher, browser, and host service.
//! Observations deliberately do not modify the editable stack schema.
use serde::{Deserialize, Serialize};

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
    pub manifest_status: String,
    pub manifest_error: Option<String>,
    pub state: String,
    pub resources: Vec<Resource>,
    pub job: Option<Job>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Resource {
    pub kind: String,
    pub name: String,
    pub state: String,
    pub detail: String,
    pub declared: bool,
}
impl Resource {
    pub fn supports(&self, action: Action) -> bool {
        self.kind == "VM"
            && match action {
                Action::Up => self.state == "stopped",
                Action::Down | Action::Stop => self.state == "running",
                Action::Restart => matches!(self.state.as_str(), "running" | "stopped"),
            }
    }
    pub fn has_terminal(&self) -> bool {
        self.kind == "VM" && self.state == "running"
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
pub struct RegisterRequest {
    pub path: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegisterResponse {
    pub id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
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
    pub state: String,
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
