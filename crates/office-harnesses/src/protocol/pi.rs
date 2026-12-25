//! Pi with its RPC mode.

use std::collections::VecDeque;

use office_core::transcript::ToolState;
use serde_json::{Value, json};

use super::{
    Action, Backend, Core, OpenSession, Phase, ROLE_USER, SteerId, TYPE_TEXT, ToolParts, TurnEnd,
    TurnNote, key,
};
use crate::json as read;

const ROLE_ASSISTANT: &str = "assistant";
const DATA: &str = "data";
const SESSION_FILE: &str = "sessionFile";
/// The first character of a command or a prompt template. Pi can replace such a text.
const COMMAND_MARK: char = '/';

mod command {
    pub const STATE: &str = "get_state";
    pub const STATS: &str = "get_session_stats";
    pub const PROMPT: &str = "prompt";
    pub const STEER: &str = "steer";
    pub const ABORT: &str = "abort";
    pub const CLEAR_QUEUE: &str = "clear_queue";
    pub const COMPACT: &str = "compact";
}

mod event {
    pub const RESPONSE: &str = "response";
    pub const MESSAGE_START: &str = "message_start";
    pub const MESSAGE_UPDATE: &str = "message_update";
    pub const MESSAGE_END: &str = "message_end";
    pub const TEXT_DELTA: &str = "text_delta";
    pub const TOOL_START: &str = "tool_execution_start";
    pub const TOOL_UPDATE: &str = "tool_execution_update";
    pub const TOOL_END: &str = "tool_execution_end";
    pub const SETTLED: &str = "agent_settled";
}

/// A text that Pi can have in its queue.
struct Steer {
    id: SteerId,
    text: String,
}

#[derive(Default)]
pub struct Pi {
    /// The error text of the last assistant message.
    error: Option<String>,
    /// The next user message is the prompt.
    prompt_expected: bool,
    cancelled: bool,
    steers: VecDeque<Steer>,
    /// Steer requests without a reply.
    steer_replies: Vec<SteerId>,
    /// Clear requests without a reply.
    clears: u32,
    session_file: Option<String>,
}

fn query(core: &mut Core, command: &str) {
    let id = core.next_request().to_string();
    core.send(&json!({key::TYPE: command, key::ID: id}));
}

fn control(core: &mut Core, command: &str) {
    core.send(&json!({key::TYPE: command}));
}

fn succeeded(frame: &Value) -> bool {
    read::flag(frame, "success")
}

/// Pi used the text without a turn.
fn was_handled(frame: &Value) -> bool {
    frame
        .get(DATA)
        .and_then(|data| read::text(data, "disposition"))
        == Some("handled")
}

/// The text of a message. `None` if the message has no text blocks.
fn message_text(message: &Value) -> Option<String> {
    let content = message.get(key::CONTENT)?;
    if let Some(text) = content.as_str() {
        return Some(text.to_owned());
    }
    let blocks = content
        .as_array()?
        .iter()
        .filter(|block| read::text(block, key::TYPE) == Some(TYPE_TEXT));
    let texts: Vec<_> = blocks
        .filter_map(|block| read::text(block, key::TEXT))
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

impl Pi {
    fn clear_queue(&mut self, core: &mut Core) {
        self.clears += 1;
        control(core, command::CLEAR_QUEUE);
    }

    fn finish_turn(&mut self, core: &mut Core, cancelled: bool) {
        core.phase = Phase::TurnContext;
        self.cancelled = cancelled;
        self.end_turn(core);
    }

    /// Pi keeps a text that comes after the turn, and adds it to the next prompt. Take it back, so that the
    /// caller can send it. An open steer request can still add its text to the queue.
    fn end_turn(&mut self, core: &mut Core) {
        if core.phase != Phase::TurnContext || !self.steer_replies.is_empty() || self.clears > 0 {
            return;
        }
        if self.steers.is_empty() {
            // Give the usage before the caller can start more work.
            query(core, command::STATS);
        } else {
            self.clear_queue(core);
        }
    }

    fn session_state(&mut self, core: &mut Core, frame: &Value) {
        let expected = match &core.options.session {
            OpenSession::Resume { id } | OpenSession::Fork { copy: id, .. } => Some(id.as_str()),
            OpenSession::New { .. } => None,
        };
        let data = frame.get(DATA).unwrap_or(&Value::Null);
        let file = read::text(data, SESSION_FILE);
        let opened = core.is_last_request(read::text(frame, key::ID))
            && read::text(frame, key::COMMAND) == Some(command::STATE)
            && succeeded(frame)
            && read::text(data, "sessionId") == expected
            && file.is_some();
        if !opened {
            return core.fail("Pi did not open the saved session");
        }
        if core.is_fork() {
            self.session_file = file.map(str::to_owned);
        }
        core.phase = Phase::StartContext;
        query(core, command::STATS);
    }

    fn session_stats(&mut self, core: &mut Core, frame: &Value) {
        if !core.is_last_request(read::text(frame, key::ID)) {
            return;
        }
        let usage = frame
            .get(DATA)
            .and_then(|data| data.get("contextUsage"))
            .filter(|_| succeeded(frame));
        let mut used = usage.and_then(|usage| read::count(usage, "tokens"));
        let capacity = usage
            .and_then(|usage| read::count(usage, key::CONTEXT_WINDOW))
            .filter(|count| *count > 0);
        if core.phase == Phase::CompactContext {
            used = used.or(core.before_compact.used);
        }
        core.usage(used, capacity);
        match core.phase {
            Phase::StartContext => core.ready(),
            Phase::TurnContext => core.end_turn(if self.cancelled {
                TurnEnd::Cancelled
            } else {
                TurnEnd::Completed(TurnNote::Normal)
            }),
            Phase::CompactContext => {
                let known = used.is_some() && capacity.is_some();
                core.compacted(
                    true,
                    (!known).then_some("Pi did not report the compacted context size."),
                );
            }
            _ => {}
        }
    }

    fn compact_reply(&mut self, core: &mut Core, frame: &Value) {
        if core.phase != Phase::Compact || !core.is_last_request(read::text(frame, key::ID)) {
            return;
        }
        if !succeeded(frame) {
            return core.compacted(
                false,
                Some(read::text(frame, key::ERROR).unwrap_or("Pi compaction failed.")),
            );
        }
        core.before_compact.used = frame
            .get(DATA)
            .and_then(|data| read::count(data, "estimatedTokensAfter"));
        core.phase = Phase::CompactContext;
        query(core, command::STATS);
    }

    fn steer_reply(&mut self, core: &mut Core, frame: &Value) {
        let id = read::text(frame, key::ID)
            .and_then(|id| id.parse().ok())
            .map(SteerId);
        if let Some(id) = id.filter(|id| self.steer_replies.contains(id)) {
            self.steer_replies.retain(|open| *open != id);
            if !succeeded(frame) || was_handled(frame) {
                self.steers.retain(|steer| steer.id != id);
                core.push(if succeeded(frame) {
                    Action::SteerHandled(id)
                } else {
                    Action::SteerReturned(vec![id])
                });
            }
        }
        if !succeeded(frame) {
            core.warn(read::text(frame, key::ERROR).unwrap_or("Pi rejected steering"));
        }
        self.end_turn(core);
    }

    fn clear_reply(&mut self, core: &mut Core, frame: &Value) {
        self.clears = self.clears.saturating_sub(1);
        if succeeded(frame) {
            // A text without a reply can still come to the queue.
            let open = &self.steer_replies;
            let (kept, returned) = self
                .steers
                .drain(..)
                .partition(|steer| open.contains(&steer.id));
            self.steers = kept;
            let returned: VecDeque<Steer> = returned;
            if !returned.is_empty() {
                core.push(Action::SteerReturned(
                    returned.into_iter().map(|steer| steer.id).collect(),
                ));
            }
        } else {
            let error =
                read::text(frame, key::ERROR).unwrap_or("Pi could not clear queued messages");
            if core.phase == Phase::TurnContext {
                return core.fail(error); // Pi would add the text to a later prompt.
            }
            core.warn(error);
        }
        self.end_turn(core);
    }

    fn user_message(&mut self, core: &mut Core, message: &Value) {
        if std::mem::take(&mut self.prompt_expected) {
            return;
        }
        // Pi gives no request ID here. A message of an extension must not count as a steer, so compare the text.
        let index = match message_text(message) {
            Some(text) => self
                .steers
                .iter()
                .position(|steer| steer.text.trim() == text.trim())
                .or_else(|| {
                    self.steers
                        .iter()
                        .position(|steer| steer.text.starts_with(COMMAND_MARK))
                }),
            None => Some(0),
        };
        if let Some(steer) = index.and_then(|index| self.steers.remove(index)) {
            core.push(Action::SteerDelivered(steer.id));
        }
    }

    fn message_end(&mut self, core: &mut Core, message: &Value) {
        let failed = read::text(message, "stopReason") == Some("error");
        self.error = failed.then(|| {
            read::text(message, "errorMessage")
                .unwrap_or("Pi turn failed")
                .to_owned()
        });
        if !failed && !core.streaming {
            if !message.get(key::CONTENT).is_some_and(Value::is_array) {
                return core.fail("Expected assistant message content blocks");
            }
            if let Some(text) = message_text(message) {
                core.text(&text, false);
            }
        }
        core.streaming = false;
    }

    fn turn_frame(&mut self, core: &mut Core, kind: &str, frame: &Value) {
        let message = frame.get(key::MESSAGE).unwrap_or(&Value::Null);
        let role = read::text(message, key::ROLE);
        match kind {
            event::MESSAGE_START if role == Some(ROLE_ASSISTANT) => core.streaming = false,
            event::MESSAGE_START if role == Some(ROLE_USER) => self.user_message(core, message),
            event::MESSAGE_UPDATE => {
                if let Some(update) = frame.get("assistantMessageEvent")
                    && read::text(update, key::TYPE) == Some(event::TEXT_DELTA)
                {
                    core.delta(read::text(update, "delta"));
                }
            }
            event::MESSAGE_END if role == Some(ROLE_ASSISTANT) => self.message_end(core, message),
            event::TOOL_START | event::TOOL_UPDATE | event::TOOL_END => {
                let ended = kind == event::TOOL_END;
                let state = match (ended, read::flag(frame, "isError")) {
                    (false, _) => ToolState::Running,
                    (true, false) => ToolState::Done,
                    (true, true) => ToolState::Failed,
                };
                let parts = ToolParts {
                    id: read::text(frame, key::TOOL_CALL_ID),
                    name: read::text(frame, "toolName"),
                    input: frame.get(key::ARGS),
                    output: frame.get(if ended { key::RESULT } else { "partialResult" }),
                    duration: frame.get("durationMs"),
                    ..ToolParts::default()
                };
                core.tool(state, parts);
            }
            event::SETTLED => {
                let aborted = read::flag(frame, "aborted");
                match self.error.take() {
                    Some(error) if !aborted => core.fail(&error),
                    _ => self.finish_turn(core, aborted),
                }
            }
            _ => {}
        }
    }

    fn response(&mut self, core: &mut Core, frame: &Value) {
        if core.phase == Phase::VerifySession {
            return self.session_state(core, frame);
        }
        match read::text(frame, key::COMMAND) {
            Some(command::STATS) => self.session_stats(core, frame),
            Some(command::COMPACT) => self.compact_reply(core, frame),
            Some(command::STEER) => self.steer_reply(core, frame),
            Some(command::CLEAR_QUEUE) => self.clear_reply(core, frame),
            Some(command::ABORT) if core.cancelling && !succeeded(frame) => {
                core.cancel_rejected(
                    read::text(frame, key::ERROR).unwrap_or("Pi rejected the abort"),
                );
            }
            Some(command::PROMPT) if core.phase == Phase::Turn => {
                if !succeeded(frame) {
                    core.fail(read::text(frame, key::ERROR).unwrap_or("Pi rejected the prompt"));
                } else if was_handled(frame) {
                    self.finish_turn(core, false);
                }
            }
            _ => {}
        }
    }
}

impl Backend for Pi {
    fn start(&mut self, core: &mut Core) {
        if matches!(core.options.session, OpenSession::New { .. }) {
            core.phase = Phase::StartContext;
            query(core, command::STATS);
        } else {
            core.phase = Phase::VerifySession;
            query(core, command::STATE);
        }
    }

    fn prompt(&mut self, core: &mut Core, text: &str, phase: Phase) {
        self.prompt_expected = true;
        core.phase = phase;
        core.send(&json!({key::TYPE: command::PROMPT, key::MESSAGE: text}));
    }

    fn cancel(&mut self, core: &mut Core) {
        // Pi can continue with a queued text after the abort, so clear the queue first.
        self.clear_queue(core);
        control(core, command::ABORT);
    }

    fn compact(&mut self, core: &mut Core, instructions: Option<&str>) {
        let id = core.next_request().to_string();
        let mut frame = json!({key::TYPE: command::COMPACT, key::ID: id});
        if let Some(instructions) = instructions {
            frame["customInstructions"] = instructions.into();
        }
        core.phase = Phase::Compact;
        core.send(&frame);
    }

    fn steer(&mut self, core: &mut Core, text: &str) -> Option<SteerId> {
        let id = SteerId(core.next_request());
        self.steers.push_back(Steer {
            id,
            text: text.to_owned(),
        });
        self.steer_replies.push(id);
        core.send(
            &json!({key::TYPE: command::STEER, key::ID: id.0.to_string(), key::MESSAGE: text}),
        );
        Some(id)
    }

    fn frame(&mut self, core: &mut Core, frame: &Value) {
        match read::text(frame, key::TYPE) {
            Some(event::RESPONSE) => self.response(core, frame),
            Some(kind) if core.phase == Phase::Turn => self.turn_frame(core, kind, frame),
            _ => {}
        }
    }

    fn fork_file(&self) -> Option<&str> {
        self.session_file.as_deref()
    }
}
