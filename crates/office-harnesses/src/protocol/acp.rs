//! The Agent Client Protocol of AGY and Copilot.

use office_core::harness::{Harness, Thinking};
use office_core::session::SessionId;
use office_core::transcript::ToolState;
use serde_json::{Value, json};

use super::{
    Action, Backend, Core, FailureKind, MCP_AUTHORIZATION, MCP_NAME, METHOD_INITIALIZE,
    METHOD_NOT_FOUND, OpenSession, Phase, TYPE_TEXT, ToolParts, TurnEnd, TurnNote, key,
    mcp_tool_name,
};
use crate::json as read;

const JSONRPC: &str = "jsonrpc";
const JSONRPC_VERSION: &str = "2.0";
const PROTOCOL_VERSION: u64 = 1;
const SESSION_ID: &str = "sessionId";
const COMMAND_COMPACT: &str = "compact";
const VALUE: &str = "value";

mod method {
    pub const NEW: &str = "session/new";
    pub const RESUME: &str = "session/resume";
    pub const LOAD: &str = "session/load";
    pub const FORK: &str = "session/fork";
    pub const CLOSE: &str = "session/close";
    pub const SET_CONFIG: &str = "session/set_config_option";
    pub const PROMPT: &str = "session/prompt";
    pub const CANCEL: &str = "session/cancel";
    pub const UPDATE: &str = "session/update";
    pub const PERMISSION: &str = "session/request_permission";
}

mod option {
    pub const MODEL: &str = "model";
    pub const THINKING: &str = "thought_level";
    pub const COPILOT_EFFORT: &str = "reasoning_effort";
}

mod update {
    pub const MESSAGE: &str = "agent_message_chunk";
    pub const USAGE: &str = "usage_update";
    pub const COMMANDS: &str = "available_commands_update";
    pub const TOOL_CALL: &str = "tool_call";
    pub const TOOL_UPDATE: &str = "tool_call_update";
}

mod outcome {
    pub const KEY: &str = "outcome";
    pub const CANCELLED: &str = "cancelled";
    pub const SELECTED: &str = "selected";
    pub const REJECT_ONCE: &str = "reject_once";
}

mod stop {
    pub const END_TURN: &str = "end_turn";
    pub const REFUSAL: &str = "refusal";
    pub const MAX_TOKENS: &str = "max_tokens";
    pub const MAX_REQUESTS: &str = "max_turn_requests";
    pub const CANCELLED: &str = "cancelled";
}

/// AGY calls each MCP tool through this tool.
const AGY_MCP_TOOL: &str = "call_mcp_tool";
const COPILOT_AUTH_REQUIRED: &str = "Authentication required";
const COPILOT_EFFORT_UNSUPPORTED: &str = "does not support reasoning effort configuration";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Agy,
    Copilot,
}

impl Dialect {
    const fn label(self) -> &'static str {
        match self {
            Self::Agy => "AGY",
            Self::Copilot => "Copilot",
        }
    }

    const fn harness(self) -> Harness {
        match self {
            Self::Agy => Harness::Agy,
            Self::Copilot => Harness::Copilot,
        }
    }
}

pub struct Acp {
    dialect: Dialect,
    session: String,
    /// The tool listed the command `/compact`.
    compact_available: bool,
    /// The tool asked for a permission in this turn.
    permission_refused: bool,
}

fn request(core: &mut Core, phase: Phase, method: &str, params: Value) {
    core.phase = phase;
    let id = core.next_request();
    core.send(
        &json!({JSONRPC: JSONRPC_VERSION, key::ID: id, key::METHOD: method, key::PARAMS: params}),
    );
}

fn current_value<'a>(result: &'a Value, id: &str) -> Option<&'a str> {
    let option = read::items(result, "configOptions")
        .iter()
        .find(|option| read::text(option, key::ID) == Some(id))?;
    read::text(option, "currentValue")
}

impl Acp {
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            session: String::new(),
            compact_available: false,
            permission_refused: false,
        }
    }

    fn set_option(&self, core: &mut Core, phase: Phase, id: &str, value: &str) {
        let params = json!({SESSION_ID: self.session, "configId": id, VALUE: value});
        request(core, phase, method::SET_CONFIG, params);
    }

    /// The method that opens the session, and the saved session for it.
    fn open_method(
        &self,
        core: &Core,
        capabilities: &Value,
    ) -> Result<(&'static str, Option<SessionId>), &'static str> {
        match (&core.options.session, self.dialect) {
            (OpenSession::New { .. }, _) | (OpenSession::Fork { .. }, Dialect::Copilot) => {
                Ok((method::NEW, None))
            }
            (OpenSession::Fork { source, .. }, Dialect::Agy) => {
                let can_fork = capabilities
                    .get("sessionCapabilities")
                    .and_then(|list| read::present(list, "fork"));
                can_fork.ok_or("AGY did not advertise support for forking sessions")?;
                Ok((method::FORK, source.clone()))
            }
            (OpenSession::Resume { id }, Dialect::Agy) => Ok((method::RESUME, Some(id.clone()))),
            (OpenSession::Resume { id }, Dialect::Copilot) => {
                if !read::flag(capabilities, "loadSession") {
                    return Err("Copilot did not advertise support for loading sessions");
                }
                Ok((method::LOAD, Some(id.clone())))
            }
        }
    }

    fn initialized(&self, core: &mut Core, result: &Value) {
        if read::count(result, "protocolVersion") != Some(PROTOCOL_VERSION) {
            return core.fail("The provider did not negotiate ACP version 1");
        }
        let capabilities = result.get("agentCapabilities").unwrap_or(&Value::Null);
        let (method, saved) = match self.open_method(core, capabilities) {
            Ok(open) => open,
            Err(message) => return core.fail(message),
        };
        let servers: Vec<_> = core
            .options
            .mcp
            .iter()
            .map(|mcp| {
                json!({
                    key::TYPE: "http",
                    key::URL: mcp.url,
                    key::NAME: MCP_NAME,
                    "headers": [{key::NAME: MCP_AUTHORIZATION, VALUE: mcp.credential.authorization()}],
                })
            })
            .collect();
        let mut params =
            json!({"mcpServers": servers, key::CWD: core.options.cwd.to_string_lossy()});
        if let Some(saved) = saved {
            params[SESSION_ID] = saved.as_str().into();
        }
        request(core, Phase::OpenSession, method, params);
    }

    fn opened(&mut self, core: &mut Core, result: &Value) {
        let returned = read::present(result, SESSION_ID);
        let session = match (&core.options.session, returned) {
            // The answer to `session/load` has no ID.
            (OpenSession::Resume { id }, None) if self.dialect == Dialect::Copilot => {
                Some(id.clone())
            }
            (open, _) => read::text(result, SESSION_ID)
                .and_then(|id| SessionId::parse(self.dialect.harness(), id).ok())
                .filter(|id| match open {
                    OpenSession::New { .. } => true,
                    OpenSession::Resume { id: saved } => id == saved,
                    OpenSession::Fork { source, .. } => Some(id) != source.as_ref(),
                }),
        };
        let Some(session) = session else {
            let label = self.dialect.label();
            return core.fail(&format!(
                "{label} returned a missing, invalid, or mismatched session ID"
            ));
        };
        self.session = session.as_str().to_owned();
        let resumed = matches!(core.options.session, OpenSession::Resume { .. });
        core.push(Action::Session(session));
        let config = core.options.config.clone();
        match self.dialect {
            Dialect::Agy => self.set_option(core, Phase::SetModel, option::MODEL, config.model()),
            // Copilot restores the old effort when `--effort` is missing, so reset it.
            Dialect::Copilot
                if resumed
                    && config.thinking() == Thinking::Default
                    && current_value(result, option::COPILOT_EFFORT).is_some() =>
            {
                self.set_option(
                    core,
                    Phase::SetThinking,
                    option::COPILOT_EFFORT,
                    Thinking::Default.id(),
                );
            }
            Dialect::Copilot => core.ready(),
        }
    }

    fn thinking_set(&self, core: &mut Core, result: &Value) {
        match self.dialect {
            Dialect::Copilot if current_value(result, option::COPILOT_EFFORT).is_none() => {
                core.fail("Copilot did not reset the thinking level to Default.");
            }
            Dialect::Agy
                if current_value(result, option::THINKING)
                    != Some(core.options.config.thinking().id()) =>
            {
                core.fail("AGY did not apply the thinking level");
            }
            _ => core.ready(),
        }
    }

    fn turn_result(&self, core: &mut Core, result: &Value) {
        let Some(reason) = read::text(result, "stopReason") else {
            return core.fail("The provider did not return a stop reason");
        };
        let label = self.dialect.label();
        let cancelled = reason == stop::CANCELLED;
        let empty = !core.turn_has_text && !self.permission_refused && reason != stop::REFUSAL;
        let note = match reason {
            stop::END_TURN | stop::REFUSAL | stop::MAX_TOKENS | stop::MAX_REQUESTS if empty => {
                TurnNote::Empty
            }
            stop::END_TURN | stop::REFUSAL | stop::MAX_TOKENS | stop::MAX_REQUESTS => {
                TurnNote::Normal
            }
            _ => TurnNote::UnusualStop,
        };
        if self.permission_refused && !core.is_fork() {
            core.text(
                &format!("\n[{label} requested permission; chat did not grant it.]"),
                true,
            );
        }
        if !cancelled && reason != stop::END_TURN {
            let reason = core.safe_error(reason);
            core.text(&format!("\n[{label} stopped: {reason}]"), true);
        }
        if cancelled {
            core.end_turn(TurnEnd::Cancelled);
        } else if core.is_fork() {
            request(
                core,
                Phase::CloseSession,
                method::CLOSE,
                json!({SESSION_ID: self.session}),
            );
        } else {
            core.end_turn(TurnEnd::Completed(note));
        }
    }

    fn failed(&self, core: &mut Core, message: Option<&str>) {
        let opening = core.phase == Phase::OpenSession;
        if self.dialect == Dialect::Copilot {
            if message == Some(COPILOT_AUTH_REQUIRED) {
                return core.fail_as(FailureKind::SignedOut, "Sign in with copilot login.");
            }
            if opening && message.is_some_and(|text| text.contains(COPILOT_EFFORT_UNSUPPORTED)) {
                return core.fail("Select Default thinking for this Copilot model.");
            }
        }
        if !opening {
            return core.fail(message.unwrap_or("Invalid or failed ACP response"));
        }
        // The error of an open request can have the request with its headers, so do not show it.
        core.fail(match (&core.options.session, self.dialect) {
            (OpenSession::Fork { .. }, Dialect::Agy) => "AGY session/fork failed",
            (OpenSession::Resume { .. }, Dialect::Agy) => "AGY session/resume failed",
            (OpenSession::New { .. }, Dialect::Agy) => "AGY session/new failed",
            (OpenSession::Resume { .. }, Dialect::Copilot) => "Copilot session/load failed",
            (_, Dialect::Copilot) => "Copilot session/new failed",
        });
    }

    fn response(&mut self, core: &mut Core, frame: &Value) {
        // Only one request is open at a time.
        if core.phase == Phase::Idle || read::count(frame, key::ID) != Some(core.request) {
            let label = self.dialect.label();
            return core.fail(&format!("{label} sent a response with an unexpected id"));
        }
        let error = read::present(frame, key::ERROR);
        let message = error.and_then(|error| read::text(error, key::MESSAGE));
        let result = frame.get(key::RESULT).unwrap_or(&Value::Null);
        match core.phase {
            Phase::Compact => {
                if error.is_some() {
                    core.compacted(
                        false,
                        Some(message.unwrap_or("Provider compaction failed.")),
                    );
                } else if read::text(result, "stopReason") == Some(stop::END_TURN)
                    && core.compact_confirmed
                {
                    core.compacted(true, None);
                } else {
                    core.compacted(
                        false,
                        Some("The provider did not confirm a reduction in context usage."),
                    );
                }
            }
            Phase::CloseSession => {
                // The answer is complete, and the tool stops after this.
                if error.is_some() {
                    core.warn(message.unwrap_or("Could not close the forked session"));
                }
                core.end_turn(TurnEnd::Completed(TurnNote::Normal));
            }
            _ if error.is_some() || !result.is_object() => self.failed(core, message),
            Phase::Initialize => self.initialized(core, result),
            Phase::OpenSession => self.opened(core, result),
            Phase::SetModel => {
                if current_value(result, option::MODEL) == Some(core.options.config.model()) {
                    let thinking = core.options.config.thinking().id();
                    self.set_option(core, Phase::SetThinking, option::THINKING, thinking);
                } else {
                    core.fail("AGY did not apply the model");
                }
            }
            Phase::SetThinking => self.thinking_set(core, result),
            Phase::Turn => self.turn_result(core, result),
            _ => {}
        }
    }

    fn server_request(&mut self, core: &mut Core, method: &str, id: &Value, params: &Value) {
        if method != method::PERMISSION {
            let error = json!({key::CODE: METHOD_NOT_FOUND, key::MESSAGE: "Method not supported"});
            return core.send(&json!({JSONRPC: JSONRPC_VERSION, key::ID: id, key::ERROR: error}));
        }
        self.permission_refused |= core.phase == Phase::Turn;
        // A cancelled request can end the turn. A rejected request lets a fork still answer.
        let reject = read::items(params, "options")
            .iter()
            .filter(|_| core.is_fork())
            .find(|option| read::text(option, "kind") == Some(outcome::REJECT_ONCE))
            .and_then(|option| read::text(option, "optionId"));
        let outcome = match reject {
            Some(reject) => json!({outcome::KEY: outcome::SELECTED, "optionId": reject}),
            None => json!({outcome::KEY: outcome::CANCELLED}),
        };
        core.send(
            &json!({JSONRPC: JSONRPC_VERSION, key::ID: id, key::RESULT: {outcome::KEY: outcome}}),
        );
    }

    fn tool(core: &mut Core, kind: &str, update: &Value) {
        let state = match read::text(update, key::STATUS) {
            Some("completed") => ToolState::Done,
            Some("failed") => ToolState::Failed,
            _ => ToolState::Running,
        };
        let mut parts = ToolParts {
            id: read::text(update, key::TOOL_CALL_ID),
            name: read::text(update, key::NAME).or_else(|| read::text(update, "title")),
            input: read::present(update, "rawInput").or_else(|| read::present(update, key::ARGS)),
            output: update.get("rawOutput"),
            extra: update.get(key::CONTENT),
            ..ToolParts::default()
        };
        let mcp_name;
        if parts.name == Some(AGY_MCP_TOOL) {
            let field = |key| parts.input.and_then(|input| read::text(input, key));
            if let (Some(server), Some(tool)) = (field("ServerName"), field("ToolName")) {
                mcp_name = mcp_tool_name(server, tool);
                parts.name = Some(&mcp_name);
                parts.input = parts.input.and_then(|input| input.get("Arguments"));
            } else if kind == update::TOOL_UPDATE {
                parts.name = None; // Keep the name from the start of the call.
            }
        }
        core.tool(state, parts);
    }

    fn session_update(&mut self, core: &mut Core, update: &Value) {
        let Some(kind) = read::text(update, "sessionUpdate") else {
            return;
        };
        match kind {
            update::USAGE => {
                let (used, size) = (read::count(update, "used"), read::count(update, "size"));
                if core.phase == Phase::Compact {
                    let before = core.before_compact;
                    core.compact_confirmed = size == Some(before.capacity)
                        && used.is_some_and(|used| {
                            used > 0 && before.used.is_some_and(|before| used < before)
                        });
                }
                core.usage(used, size);
            }
            update::COMMANDS => {
                if let Some(commands) = update.get("availableCommands").and_then(Value::as_array) {
                    self.compact_available = commands
                        .iter()
                        .any(|command| read::text(command, key::NAME) == Some(COMMAND_COMPACT));
                }
            }
            update::TOOL_CALL | update::TOOL_UPDATE if core.phase == Phase::Turn => {
                Self::tool(core, kind, update)
            }
            update::MESSAGE if core.phase == Phase::Turn => {
                if let Some(content) = update.get(key::CONTENT)
                    && read::text(content, key::TYPE) == Some(TYPE_TEXT)
                    && let Some(text) = read::text(content, key::TEXT)
                {
                    core.text(text, true);
                }
            }
            _ => {}
        }
    }
}

impl Backend for Acp {
    fn start(&mut self, core: &mut Core) {
        let params = json!({"protocolVersion": PROTOCOL_VERSION, "clientCapabilities": {}});
        request(core, Phase::Initialize, METHOD_INITIALIZE, params);
    }

    fn prompt(&mut self, core: &mut Core, text: &str, phase: Phase) {
        self.permission_refused = false;
        let blocks = json!([{key::TYPE: TYPE_TEXT, key::TEXT: text}]);
        request(
            core,
            phase,
            method::PROMPT,
            json!({SESSION_ID: self.session, "prompt": blocks}),
        );
    }

    fn cancel(&mut self, core: &mut Core) {
        let params = json!({SESSION_ID: self.session});
        core.send(
            &json!({JSONRPC: JSONRPC_VERSION, key::METHOD: method::CANCEL, key::PARAMS: params}),
        );
    }

    fn can_compact(&self) -> bool {
        self.compact_available
    }

    fn frame(&mut self, core: &mut Core, frame: &Value) {
        if read::text(frame, JSONRPC) != Some(JSONRPC_VERSION) {
            return core.fail(&format!("Invalid {} ACP frame", self.dialect.label()));
        }
        let Some(method) = read::text(frame, key::METHOD) else {
            return self.response(core, frame);
        };
        let params = frame.get(key::PARAMS).unwrap_or(&Value::Null);
        if let Some(id) = frame.get(key::ID) {
            self.server_request(core, method, id, params);
        } else if method == method::UPDATE
            && !self.session.is_empty()
            && read::text(params, SESSION_ID) == Some(&self.session)
            && let Some(update) = params.get("update")
        {
            self.session_update(core, update);
        }
    }
}
