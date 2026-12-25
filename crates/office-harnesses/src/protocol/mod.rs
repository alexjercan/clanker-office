//! The wire protocols of the command line tools.
//!
//! A protocol is a pure state machine. The caller gives it the lines of the tool and gets a list of
//! actions. It never does I/O, so a test can replay recorded lines.

mod acp;
mod claude;
mod codex;
mod pi;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use office_core::credential::Credential;
use office_core::harness::{AgentConfig, ContextUsage, Harness};
use office_core::session::SessionId;
use office_core::transcript::ToolState;
use serde_json::Value;
use thiserror::Error;

use crate::json;

pub(crate) use codex::SANDBOX_FULL_ACCESS as CODEX_FULL_ACCESS;

/// The name of the Clanker MCP server in each tool.
pub const MCP_NAME: &str = "clanker";
pub(crate) const MCP_AUTHORIZATION: &str = "Authorization";
/// The tool waits this long for an MCP result.
const MCP_TIMEOUT_SECONDS: u32 = 150;
const COMPACT_COMMAND: &str = "/compact";
/// A longer text in the report of a tool call is cut. The harness has the full text.
pub const TOOL_TEXT_LIMIT: usize = 1024 * 1024;

/// Keys that more than one protocol uses.
mod key {
    pub const ID: &str = "id";
    pub const TYPE: &str = "type";
    pub const TEXT: &str = "text";
    pub const MESSAGE: &str = "message";
    pub const CONTENT: &str = "content";
    pub const ROLE: &str = "role";
    pub const ERROR: &str = "error";
    pub const MODEL: &str = "model";
    pub const NAME: &str = "name";
    pub const TOOL_CALL_ID: &str = "toolCallId";
    pub const ARGS: &str = "args";
    pub const COMMAND: &str = "command";
    pub const QUERY: &str = "query";
    pub const URL: &str = "url";
    pub const STATUS: &str = "status";
    pub const METHOD: &str = "method";
    pub const PARAMS: &str = "params";
    pub const RESULT: &str = "result";
    pub const CODE: &str = "code";
    pub const CWD: &str = "cwd";
    pub const CONTEXT_WINDOW: &str = "contextWindow";
}

const TYPE_TEXT: &str = "text";
const ROLE_USER: &str = "user";
const METHOD_INITIALIZE: &str = "initialize";
const METHOD_NOT_FOUND: i32 = -32601;

/// The argument that explains a tool call best, in this order.
const PREVIEW_KEYS: [&str; 10] = [
    key::COMMAND,
    "file_path",
    "filePath",
    "path",
    key::QUERY,
    "pattern",
    key::URL,
    "description",
    "CommandLine",
    "Path",
];

/// Where the tool finds the MCP server of its agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpAccess {
    pub url: String,
    pub credential: Credential,
}

/// Which conversation a tool opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenSession {
    /// Claude and Pi need the ID that Clanker chose. The other tools return one.
    New {
        id: Option<SessionId>,
    },
    Resume {
        id: SessionId,
    },
    /// A temporary copy without tools for one question. The source does not change.
    /// Copilot cannot copy, so it opens an empty session: put the conversation in the prompt.
    Fork {
        source: Option<SessionId>,
        copy: SessionId,
    },
}

impl OpenSession {
    pub fn new(harness: Harness) -> Result<Self, getrandom::Error> {
        let id = harness
            .needs_client_session()
            .then(SessionId::random)
            .transpose()?;
        Ok(Self::New { id })
    }

    pub fn is_fork(&self) -> bool {
        matches!(self, Self::Fork { .. })
    }
}

/// All that a protocol needs to open a session.
#[derive(Clone, Debug)]
pub struct ProtocolOptions {
    pub config: AgentConfig,
    /// The absolute path of the project.
    pub cwd: PathBuf,
    pub session: OpenSession,
    /// A fork has no MCP server.
    pub mcp: Option<McpAccess>,
}

/// One text that Clanker added to a running turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SteerId(u64);

#[derive(Clone, Debug, PartialEq)]
pub struct ToolUpdate {
    /// The ID of the harness. Updates with the same ID are one call.
    pub id: String,
    /// `None` keeps the name of the earlier update.
    pub name: Option<String>,
    pub state: ToolState,
    /// The most useful argument, with all its lines.
    pub preview: Option<String>,
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub extra: Option<Value>,
    pub duration_ms: Option<u64>,
}

/// A completed turn that can hide a failure. Only the caller knows if it matters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnNote {
    #[default]
    Normal,
    /// No text, no refused permission and no refusal.
    Empty,
    /// The harness gave a stop reason that is not in its protocol.
    UnusualStop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    Completed(TurnNote),
    Cancelled,
    /// The turn failed, but the session is still open.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Other,
    /// The harness has no account.
    SignedOut,
}

/// The session ended. A new process is necessary.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Other,
            message: message.into(),
        }
    }
}

/// What the caller must do after a line or a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Write this line, and a newline, to the tool. It can have the credential.
    Send(String),
    /// The harness told the ID of the session.
    Session(SessionId),
    /// The first prompt can go.
    Ready,
    /// `append` adds to the last assistant message.
    Text {
        text: String,
        append: bool,
    },
    Tool(Box<ToolUpdate>),
    /// Zero capacity means that the harness does not know the usage now.
    Usage(ContextUsage),
    /// The harness added this text to the turn.
    SteerDelivered(SteerId),
    /// The harness used the text without a turn, for example as a command.
    SteerHandled(SteerId),
    /// The harness does not have these texts any more. Send them in a new turn.
    SteerReturned(Vec<SteerId>),
    TurnEnded(TurnEnd),
    Compacted {
        confirmed: bool,
        detail: Option<String>,
    },
    /// The turn continues.
    CancelRejected(String),
    /// Something failed, but the turn and the session continue.
    Warning(String),
    /// No action follows.
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RequestError {
    #[error("Could not send this prompt to the provider CLI.")]
    NotIdle,
    #[error("No turn is active.")]
    NoTurn,
    #[error("The provider cannot take text during a turn.")]
    CannotSteer,
    #[error("The provider is not ready to compact.")]
    NotReadyToCompact,
    #[error("{0} did not advertise live compaction.")]
    CompactNotAdvertised(&'static str),
    #[error("{0} /compact does not accept instructions.")]
    CompactInstructions(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Initialize,
    OpenSession,
    SetModel,
    SetThinking,
    VerifySession,
    StartContext,
    Idle,
    Turn,
    TurnContext,
    CloseSession,
    Compact,
    CompactContext,
    Failed,
}

/// The state that all protocols share.
struct Core {
    options: ProtocolOptions,
    phase: Phase,
    request: u64,
    streaming: bool,
    turn_has_text: bool,
    cancelling: bool,
    compact_confirmed: bool,
    /// The usage at the start of a compaction.
    before_compact: ContextUsage,
    /// Text that can be the start of the credential.
    held: String,
    held_appends: bool,
    actions: Vec<Action>,
}

fn cut_long_texts(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.len() > TOOL_TEXT_LIMIT {
                *text = office_core::text::truncate(text, TOOL_TEXT_LIMIT).into_owned();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(cut_long_texts),
        Value::Object(fields) => fields.values_mut().for_each(cut_long_texts),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn preview(input: Option<&Value>) -> Option<&str> {
    let input = input?;
    PREVIEW_KEYS
        .iter()
        .filter_map(|key| json::text(input, key))
        .map(str::trim_start)
        .find(|text| !text.is_empty())
}

fn mcp_tool_name(server: &str, tool: &str) -> String {
    format!("mcp__{server}__{tool}")
}

/// The parts of a tool call that differ between the protocols.
#[derive(Default)]
struct ToolParts<'a> {
    id: Option<&'a str>,
    name: Option<&'a str>,
    /// It replaces the preview from the input.
    preview: Option<&'a str>,
    input: Option<&'a Value>,
    output: Option<&'a Value>,
    extra: Option<&'a Value>,
    duration: Option<&'a Value>,
}

impl Core {
    fn harness(&self) -> Harness {
        self.options.config.harness()
    }

    fn credential(&self) -> Option<&Credential> {
        self.options.mcp.as_ref().map(|mcp| &mcp.credential)
    }

    fn is_fork(&self) -> bool {
        self.options.session.is_fork()
    }

    fn next_request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    /// Is this the ID of the last request, in its text form?
    fn is_last_request(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| id == self.request.to_string())
    }

    fn push(&mut self, action: Action) {
        // These actions can come in the middle of a message, so the start of the credential must stay held.
        let in_message = matches!(
            action,
            Action::Send(_) | Action::Usage(_) | Action::Warning(_) | Action::CancelRejected(_)
        );
        if !in_message {
            self.release_text(0);
        }
        self.actions.push(action);
    }

    fn send(&mut self, frame: &Value) {
        self.push(Action::Send(frame.to_string()));
    }

    /// Emit the held text, except for this number of bytes at its end.
    fn release_text(&mut self, keep: usize) {
        let ready = self.held.len() - keep;
        if ready == 0 {
            return;
        }
        let rest = self.held.split_off(ready);
        let text = std::mem::replace(&mut self.held, rest);
        self.actions.push(Action::Text {
            text,
            append: self.held_appends,
        });
        self.held_appends = true;
    }

    fn text(&mut self, text: &str, append: bool) {
        if text.is_empty() {
            return;
        }
        self.turn_has_text = true;
        if !append {
            self.release_text(0);
        }
        if self.held.is_empty() {
            self.held_appends = append;
        }
        self.held.push_str(text);
        let mut keep = 0;
        if let Some(mcp) = &self.options.mcp {
            self.held = mcp.credential.redact(&self.held).into_owned();
            keep = mcp.credential.open_end(&self.held);
        }
        self.release_text(keep);
    }

    /// A part of a streamed message.
    fn delta(&mut self, text: Option<&str>) {
        if let Some(text) = text {
            self.text(text, self.streaming);
            self.streaming = true;
        }
    }

    fn tool(&mut self, state: ToolState, parts: ToolParts<'_>) {
        let Some(id) = parts.id.filter(|id| !id.is_empty()) else {
            return;
        };
        let safe = |text: &str| match self.credential() {
            Some(credential) => credential.redact(text).into_owned(),
            None => text.to_owned(),
        };
        let safe_value = |value: &Value| {
            let mut value = value.clone();
            if let Some(credential) = self.credential() {
                credential.redact_json(&mut value);
            }
            cut_long_texts(&mut value);
            value
        };
        let update = ToolUpdate {
            id: id.to_owned(),
            name: parts.name.map(safe),
            state,
            preview: parts.preview.or_else(|| preview(parts.input)).map(safe),
            input: parts.input.map(safe_value),
            output: parts.output.map(safe_value),
            extra: parts.extra.map(safe_value),
            duration_ms: parts.duration.and_then(Value::as_u64),
        };
        self.push(Action::Tool(Box::new(update)));
    }

    fn usage(&mut self, used: Option<u64>, capacity: Option<u64>) {
        let usage = match capacity {
            Some(capacity) if capacity > 0 => ContextUsage { used, capacity },
            _ => ContextUsage::default(),
        };
        self.push(Action::Usage(usage));
    }

    /// An error text must not show the credential, and also not a part of it.
    fn safe_error(&self, message: &str) -> String {
        match self.credential() {
            Some(credential) if credential.is_in(message) => {
                "Backend error contains a private MCP credential".to_owned()
            }
            _ => message.to_owned(),
        }
    }

    fn fail_as(&mut self, kind: FailureKind, message: &str) {
        self.phase = Phase::Failed;
        let message = self.safe_error(message);
        self.push(Action::Failed(Failure { kind, message }));
    }

    fn fail(&mut self, message: &str) {
        self.fail_as(FailureKind::Other, message);
    }

    fn ready(&mut self) {
        self.phase = Phase::Idle;
        self.push(Action::Ready);
    }

    fn end_turn(&mut self, end: TurnEnd) {
        self.phase = Phase::Idle;
        self.cancelling = false;
        let end = match end {
            TurnEnd::Failed(message) => TurnEnd::Failed(self.safe_error(&message)),
            end => end,
        };
        self.push(Action::TurnEnded(end));
    }

    fn compacted(&mut self, confirmed: bool, detail: Option<&str>) {
        self.phase = Phase::Idle;
        let detail = detail.map(|detail| self.safe_error(detail));
        self.push(Action::Compacted { confirmed, detail });
    }

    fn cancel_rejected(&mut self, message: &str) {
        self.cancelling = false;
        let message = self.safe_error(message);
        self.push(Action::CancelRejected(message));
    }

    fn warn(&mut self, message: &str) {
        let message = self.safe_error(message);
        self.push(Action::Warning(message));
    }
}

/// One harness. Each function adds its actions to the core.
trait Backend: Send {
    fn start(&mut self, core: &mut Core);
    /// `phase` is a turn or a compaction.
    fn prompt(&mut self, core: &mut Core, text: &str, phase: Phase);
    fn cancel(&mut self, core: &mut Core);
    fn frame(&mut self, core: &mut Core, frame: &Value);

    fn can_compact(&self) -> bool {
        true
    }

    fn compact(&mut self, core: &mut Core, instructions: Option<&str>) {
        let command = match instructions {
            Some(instructions) => format!("{COMPACT_COMMAND} {instructions}"),
            None => COMPACT_COMMAND.to_owned(),
        };
        self.prompt(core, &command, Phase::Compact);
    }

    fn steer(&mut self, _core: &mut Core, _text: &str) -> Option<SteerId> {
        None
    }

    /// The file of a copied session. Remove it after the process ended.
    fn fork_file(&self) -> Option<&str> {
        None
    }
}

/// The conversation with one process of a harness.
pub struct Protocol {
    core: Core,
    backend: Box<dyn Backend>,
}

impl Protocol {
    /// The actions open the session. The first prompt must wait for `Action::Ready`.
    pub fn start(options: ProtocolOptions) -> (Self, Vec<Action>) {
        let backend: Box<dyn Backend> = match options.config.harness() {
            Harness::Claude => Box::<claude::Claude>::default(),
            Harness::Pi => Box::<pi::Pi>::default(),
            Harness::Codex => Box::<codex::Codex>::default(),
            Harness::Agy => Box::new(acp::Acp::new(acp::Dialect::Agy)),
            Harness::Copilot => Box::new(acp::Acp::new(acp::Dialect::Copilot)),
        };
        let mut protocol = Self {
            core: Core {
                options,
                phase: Phase::Initialize,
                request: 0,
                streaming: false,
                turn_has_text: false,
                cancelling: false,
                compact_confirmed: false,
                before_compact: ContextUsage::default(),
                held: String::new(),
                held_appends: false,
                actions: Vec::new(),
            },
            backend,
        };
        protocol.backend.start(&mut protocol.core);
        let actions = protocol.take();
        (protocol, actions)
    }

    fn take(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.core.actions)
    }

    pub fn is_idle(&self) -> bool {
        self.core.phase == Phase::Idle
    }

    /// Start a turn.
    pub fn prompt(&mut self, text: &str) -> Result<Vec<Action>, RequestError> {
        if !self.is_idle() {
            return Err(RequestError::NotIdle);
        }
        self.core.streaming = false;
        self.core.turn_has_text = false;
        self.backend.prompt(&mut self.core, text, Phase::Turn);
        Ok(self.take())
    }

    pub fn can_steer(&self) -> bool {
        self.core.harness() == Harness::Pi
            && self.core.phase == Phase::Turn
            && !self.core.cancelling
    }

    /// Add text to the running turn. Only Pi can do it.
    pub fn steer(&mut self, text: &str) -> Result<(SteerId, Vec<Action>), RequestError> {
        if !self.can_steer() {
            return Err(RequestError::CannotSteer);
        }
        let id = self
            .backend
            .steer(&mut self.core, text)
            .ok_or(RequestError::CannotSteer)?;
        Ok((id, self.take()))
    }

    /// Stop the turn. `Action::TurnEnded` or `Action::CancelRejected` follows.
    pub fn cancel(&mut self) -> Result<Vec<Action>, RequestError> {
        if self.core.phase != Phase::Turn || self.core.cancelling {
            return Err(RequestError::NoTurn);
        }
        self.core.cancelling = true;
        self.backend.cancel(&mut self.core);
        Ok(self.take())
    }

    pub fn can_compact(&self) -> bool {
        self.backend.can_compact()
    }

    /// `usage` is the last known usage. ACP needs it to confirm the compaction.
    pub fn compact(
        &mut self,
        instructions: Option<&str>,
        usage: ContextUsage,
    ) -> Result<Vec<Action>, RequestError> {
        let label = match self.core.harness() {
            Harness::Agy => Some("AGY"),
            Harness::Copilot => Some("Copilot"),
            Harness::Codex => Some("Codex"),
            Harness::Claude | Harness::Pi => None,
        };
        if !self.is_idle() {
            return Err(RequestError::NotReadyToCompact);
        }
        let instructions = instructions.filter(|text| !text.is_empty());
        if let Some(label) = label {
            if !self.can_compact() {
                return Err(RequestError::CompactNotAdvertised(label));
            }
            if instructions.is_some() {
                return Err(RequestError::CompactInstructions(label));
            }
        }
        self.core.streaming = false;
        self.core.turn_has_text = false;
        self.core.compact_confirmed = false;
        self.core.before_compact = usage;
        self.backend.compact(&mut self.core, instructions);
        Ok(self.take())
    }

    /// Read one line of the tool. `None` is a line that is not valid JSON.
    pub fn frame(&mut self, frame: Option<&Value>) -> Vec<Action> {
        if self.core.phase == Phase::Failed {
            return Vec::new();
        }
        match frame {
            Some(frame) if frame.is_object() => self.backend.frame(&mut self.core, frame),
            _ => self.core.fail("Backend returned invalid JSON object"),
        }
        self.take()
    }

    pub fn fork_file(&self) -> Option<&str> {
        self.backend.fork_file()
    }
}
