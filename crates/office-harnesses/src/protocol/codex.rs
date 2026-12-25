//! The Codex app server. It uses JSON-RPC without the `jsonrpc` field.

use office_core::harness::Harness;
use office_core::session::SessionId;
use office_core::transcript::ToolState;
use serde_json::{Value, json};

use super::{
    Action, Backend, Core, MCP_AUTHORIZATION, MCP_NAME, MCP_TIMEOUT_SECONDS, METHOD_INITIALIZE,
    METHOD_NOT_FOUND, OpenSession, Phase, TYPE_TEXT, ToolParts, TurnEnd, TurnNote, key,
    mcp_tool_name,
};
use crate::json as read;

const CLIENT_VERSION: &str = "1.0.0";
const THREAD_ID: &str = "threadId";
const TURN_ID: &str = "turnId";
const TURN: &str = "turn";
const ITEM: &str = "item";
const EXCLUDE_TURNS: &str = "excludeTurns";
const SANDBOX_READ_ONLY: &str = "read-only";
pub(crate) const SANDBOX_FULL_ACCESS: &str = "danger-full-access";

mod method {
    pub const INITIALIZED: &str = "initialized";
    pub const THREAD_START: &str = "thread/start";
    pub const THREAD_RESUME: &str = "thread/resume";
    pub const THREAD_FORK: &str = "thread/fork";
    pub const TURN_START: &str = "turn/start";
    pub const TURN_INTERRUPT: &str = "turn/interrupt";
    pub const COMPACT: &str = "thread/compact/start";
    pub const TURN_STARTED: &str = "turn/started";
    pub const TURN_COMPLETED: &str = "turn/completed";
    pub const ITEM_STARTED: &str = "item/started";
    pub const ITEM_COMPLETED: &str = "item/completed";
    pub const MESSAGE_DELTA: &str = "item/agentMessage/delta";
    pub const USAGE: &str = "thread/tokenUsage/updated";
}

mod item {
    pub const MESSAGE: &str = "agentMessage";
    pub const COMPACTION: &str = "contextCompaction";
    pub const COMMAND: &str = "commandExecution";
    pub const FILE: &str = "fileChange";
    pub const MCP: &str = "mcpToolCall";
    pub const SEARCH: &str = "webSearch";
}

/// The names of the built-in tools in the chat. They match the names of the other harnesses.
mod tool_name {
    pub const SHELL: &str = "bash";
    pub const PATCH: &str = "apply_patch";
    pub const SEARCH: &str = "web_search";
}

mod status {
    pub const COMPLETED: &str = "completed";
    pub const INTERRUPTED: &str = "interrupted";
    pub const FAILED: &str = "failed";
    pub const DECLINED: &str = "declined";
}

#[derive(Default)]
pub struct Codex {
    thread: String,
    turn: Option<String>,
    /// The message that streams now.
    message: Option<String>,
    interrupt: Option<u64>,
    /// Codex reported the usage during a compaction.
    compact_usage: bool,
}

fn request(core: &mut Core, method: &str, params: Value) -> u64 {
    let id = core.next_request();
    core.send(&json!({key::METHOD: method, key::ID: id, key::PARAMS: params}));
    id
}

fn error_text(frame: &Value) -> Option<&str> {
    read::text(frame.get(key::ERROR)?, key::MESSAGE)
}

fn open_thread(core: &mut Core) {
    let fork = core.is_fork();
    let config = &core.options.config;
    let mut settings = json!({"model_reasoning_effort": config.thinking().id()});
    if let Some(mcp) = &core.options.mcp {
        settings[format!("mcp_servers.{MCP_NAME}")] = json!({
            key::URL: mcp.url,
            "default_tools_approval_mode": "approve",
            "http_headers": {MCP_AUTHORIZATION: mcp.credential.authorization()},
            "tool_timeout_sec": MCP_TIMEOUT_SECONDS,
        });
    }
    let mut params = json!({
        key::CWD: core.options.cwd.to_string_lossy(),
        key::MODEL: config.model(),
        "modelProvider": config.model_provider(),
        "approvalPolicy": "never",
        "sandbox": if fork { SANDBOX_READ_ONLY } else { SANDBOX_FULL_ACCESS },
    });
    if fork {
        params["ephemeral"] = true.into();
    }
    params["config"] = settings;
    let (method, source) = match &core.options.session {
        OpenSession::New { .. } => (method::THREAD_START, None),
        OpenSession::Resume { id } => (method::THREAD_RESUME, Some(id)),
        OpenSession::Fork { source, .. } => (method::THREAD_FORK, source.as_ref()),
    };
    if let Some(source) = source {
        params[THREAD_ID] = source.as_str().into();
        params[EXCLUDE_TURNS] = true.into();
    }
    core.send(&json!({key::METHOD: method::INITIALIZED}));
    core.phase = Phase::OpenSession;
    request(core, method, params);
}

impl Codex {
    fn clear_turn(&mut self) {
        self.turn = None;
        self.message = None;
        self.interrupt = None;
    }

    fn turn_known(&mut self, core: &mut Core, id: &str) {
        self.turn = Some(id.to_owned());
        if core.cancelling {
            self.cancel(core);
        }
    }

    fn thread_opened(&mut self, core: &mut Core, result: &Value) {
        let id = result
            .get("thread")
            .and_then(|thread| read::text(thread, key::ID));
        let session = id
            .and_then(|id| SessionId::parse(Harness::Codex, id).ok())
            .filter(|id| match &core.options.session {
                OpenSession::New { .. } => true,
                OpenSession::Resume { id: saved } => id == saved,
                OpenSession::Fork { source, .. } => Some(id) != source.as_ref(),
            });
        let Some(session) = session else {
            return core.fail("Codex returned an invalid session ID");
        };
        self.thread = session.as_str().to_owned();
        core.push(Action::Session(session));
        core.ready();
    }

    fn response(&mut self, core: &mut Core, frame: &Value) {
        let Some(id) = read::count(frame, key::ID) else {
            return;
        };
        let result = read::present(frame, key::RESULT);
        let error = error_text(frame);
        if self.interrupt == Some(id) {
            self.interrupt = None;
            if result.is_none() {
                core.cancel_rejected(error.unwrap_or("Codex rejected the interrupt."));
            }
            return;
        }
        if id != core.request {
            return;
        }
        match (core.phase, result) {
            (Phase::Initialize, Some(_)) => open_thread(core),
            (Phase::OpenSession, Some(result)) => self.thread_opened(core, result),
            (Phase::Turn, Some(result)) if self.turn.is_none() => {
                match result.get(TURN).and_then(|turn| read::text(turn, key::ID)) {
                    Some(id) => self.turn_known(core, id),
                    None => core.fail("Codex did not report a turn ID"),
                }
            }
            (Phase::Compact, None) => {
                self.clear_turn();
                core.compacted(false, Some(error.unwrap_or("Codex rejected compaction.")));
            }
            (Phase::Idle, _) | (_, Some(_)) => {}
            (_, None) => core.fail(error.unwrap_or("Codex rejected the request.")),
        }
    }

    fn turn_completed(&mut self, core: &mut Core, turn: &Value) {
        let status = read::text(turn, key::STATUS);
        let error = error_text(turn);
        self.clear_turn();
        if core.phase == Phase::Compact {
            if !core.compact_confirmed || status != Some(status::COMPLETED) {
                return core.compacted(
                    false,
                    Some(error.unwrap_or("Codex did not confirm compaction.")),
                );
            }
            if !self.compact_usage {
                core.usage(None, Some(core.before_compact.capacity));
            }
            let missing = "Codex did not report the compacted context size.";
            return core.compacted(true, (!self.compact_usage).then_some(missing));
        }
        core.end_turn(match status {
            Some(status::COMPLETED) => TurnEnd::Completed(TurnNote::Normal),
            Some(status::INTERRUPTED) => TurnEnd::Cancelled,
            _ => TurnEnd::Failed(error.unwrap_or("Codex turn failed.").to_owned()),
        });
    }

    fn tool(core: &mut Core, item: &Value, kind: &str, completed: bool) {
        let mut parts = ToolParts {
            id: read::text(item, key::ID),
            duration: item.get("durationMs"),
            ..ToolParts::default()
        };
        let mcp_name;
        match kind {
            item::COMMAND => {
                parts.name = Some(tool_name::SHELL);
                // The command starts with the path of the shell. One action has only the text of the agent.
                let action = match read::items(item, "commandActions") {
                    [action] => read::text(action, key::COMMAND),
                    _ => None,
                };
                parts.preview = action.or_else(|| read::text(item, key::COMMAND));
                parts.output = item.get("aggregatedOutput");
                parts.extra = Some(item);
            }
            item::FILE => {
                parts.name = Some(tool_name::PATCH);
                parts.output = item.get("changes");
            }
            item::MCP => {
                let (Some(server), Some(tool)) =
                    (read::text(item, "server"), read::text(item, "tool"))
                else {
                    return;
                };
                mcp_name = mcp_tool_name(server, tool);
                parts.name = Some(&mcp_name);
                parts.input = item.get("arguments");
                parts.output =
                    read::present(item, key::RESULT).or_else(|| read::present(item, key::ERROR));
            }
            item::SEARCH => {
                parts.name = Some(tool_name::SEARCH);
                parts.preview = read::text(item, key::QUERY);
                parts.output = item.get("results");
            }
            _ => return,
        }
        let failed = matches!(
            read::text(item, key::STATUS),
            Some(status::FAILED | status::DECLINED)
        ) || parts
            .output
            .is_some_and(|output| read::flag(output, "isError"));
        let state = match (completed, failed) {
            (false, _) => ToolState::Running,
            (true, false) => ToolState::Done,
            (true, true) => ToolState::Failed,
        };
        core.tool(state, parts);
    }

    fn item(&mut self, core: &mut Core, item: &Value, completed: bool) {
        let Some(kind) = read::text(item, key::TYPE) else {
            return;
        };
        if kind == item::COMPACTION && completed {
            core.compact_confirmed = true;
        }
        if core.phase != Phase::Turn {
            return;
        }
        if kind == item::MESSAGE {
            let streamed =
                self.message.is_some() && read::text(item, key::ID) == self.message.as_deref();
            if completed
                && !streamed
                && let Some(text) = read::text(item, key::TEXT)
            {
                core.text(text, false);
            }
        } else {
            Self::tool(core, item, kind, completed);
        }
    }

    fn notification(&mut self, core: &mut Core, method: &str, params: &Value) {
        if !matches!(core.phase, Phase::Turn | Phase::Compact)
            || read::text(params, THREAD_ID) != Some(&self.thread)
        {
            return;
        }
        let turn = params.get(TURN);
        let id = match turn {
            Some(turn) => read::text(turn, key::ID),
            None => read::text(params, TURN_ID),
        };
        if self.turn.is_none()
            && method == method::TURN_STARTED
            && let Some(id) = id
        {
            return self.turn_known(core, id);
        }
        if id != self.turn.as_deref() {
            return;
        }
        match method {
            method::TURN_COMPLETED => self.turn_completed(core, turn.unwrap_or(&Value::Null)),
            method::USAGE => {
                let Some(usage) = params.get("tokenUsage") else {
                    return;
                };
                let used = usage
                    .get("last")
                    .and_then(|last| read::count(last, "totalTokens"));
                if let (Some(used), Some(capacity)) =
                    (used, read::count(usage, "modelContextWindow"))
                {
                    core.usage(Some(used), Some(capacity));
                    self.compact_usage |= core.phase == Phase::Compact;
                }
            }
            method::MESSAGE_DELTA if core.phase == Phase::Turn => {
                let Some(id) = read::text(params, "itemId") else {
                    return;
                };
                if self.message.as_deref() != Some(id) {
                    self.message = Some(id.to_owned());
                    core.streaming = false;
                }
                core.delta(read::text(params, "delta"));
            }
            method::ITEM_STARTED | method::ITEM_COMPLETED => {
                if let Some(item) = params.get(ITEM) {
                    self.item(core, item, method == method::ITEM_COMPLETED);
                }
            }
            _ => {}
        }
    }
}

impl Backend for Codex {
    fn start(&mut self, core: &mut Core) {
        core.phase = Phase::Initialize;
        request(
            core,
            METHOD_INITIALIZE,
            json!({"clientInfo": {key::NAME: MCP_NAME, "version": CLIENT_VERSION}}),
        );
    }

    fn prompt(&mut self, core: &mut Core, text: &str, phase: Phase) {
        core.phase = phase;
        let input = json!([{key::TYPE: TYPE_TEXT, key::TEXT: text}]);
        request(
            core,
            method::TURN_START,
            json!({THREAD_ID: self.thread, "input": input}),
        );
    }

    fn cancel(&mut self, core: &mut Core) {
        // Without an ID, wait. The start of the turn gives it.
        if let Some(turn) = &self.turn {
            let params = json!({THREAD_ID: self.thread, TURN_ID: turn});
            self.interrupt = Some(request(core, method::TURN_INTERRUPT, params));
        }
    }

    fn compact(&mut self, core: &mut Core, _instructions: Option<&str>) {
        self.compact_usage = false;
        core.phase = Phase::Compact;
        request(core, method::COMPACT, json!({THREAD_ID: self.thread}));
    }

    fn frame(&mut self, core: &mut Core, frame: &Value) {
        let Some(method) = read::text(frame, key::METHOD) else {
            return self.response(core, frame);
        };
        match frame.get(key::ID) {
            None => self.notification(core, method, frame.get(key::PARAMS).unwrap_or(&Value::Null)),
            // Give no approval and no credential to a request of the server.
            Some(id) => core.send(&json!({
                key::ID: id,
                key::ERROR: {key::CODE: METHOD_NOT_FOUND, key::MESSAGE: "Clanker does not handle this Codex request"},
            })),
        }
    }
}
