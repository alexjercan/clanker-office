//! Claude Code with `stream-json`.

use office_core::transcript::ToolState;
use serde_json::{Value, json};

use super::{Backend, Core, Phase, ROLE_USER, TYPE_TEXT, ToolParts, TurnEnd, TurnNote, key};
use crate::json as read;

const PARENT_TOOL: &str = "parent_tool_use_id";
const REQUEST_ID: &str = "request_id";
const SUBTYPE: &str = "subtype";
const SUCCESS: &str = "success";
const IS_ERROR: &str = "is_error";
const USAGE: &str = "usage";
const RESPONSE: &str = "response";

mod frame {
    pub const USER: &str = "user";
    pub const ASSISTANT: &str = "assistant";
    pub const SYSTEM: &str = "system";
    pub const RESULT: &str = "result";
    pub const STREAM_EVENT: &str = "stream_event";
    pub const CONTROL_REQUEST: &str = "control_request";
    pub const CONTROL_RESPONSE: &str = "control_response";
}

mod control {
    pub const INTERRUPT: &str = "interrupt";
    pub const CONTEXT_USAGE: &str = "get_context_usage";
}

mod event {
    pub const MESSAGE_START: &str = "message_start";
    pub const BLOCK_START: &str = "content_block_start";
    pub const BLOCK_DELTA: &str = "content_block_delta";
    pub const TEXT_DELTA: &str = "text_delta";
}

const TOOL_USE: &str = "tool_use";
const TOOL_RESULT: &str = "tool_result";
const COMPACT_BOUNDARY: &str = "compact_boundary";
const ABORTED: [&str; 2] = ["aborted_streaming", "aborted_tools"];
const RESULT_ERROR_PREFIX: &str = "Error:";

/// The tokens of the last main message.
struct MessageUsage {
    model: String,
    used: u64,
}

#[derive(Default)]
pub struct Claude {
    usage: Option<MessageUsage>,
}

fn control(core: &mut Core, subtype: &str) {
    let id = core.next_request().to_string();
    core.send(
        &json!({key::TYPE: frame::CONTROL_REQUEST, REQUEST_ID: id, "request": {SUBTYPE: subtype}}),
    );
}

/// The total of a result can span many model calls. One assistant message has the tokens of one context,
/// with the cached input.
fn message_usage(message: &Value) -> Option<MessageUsage> {
    let model = read::text(message, key::MODEL)?.to_owned();
    let usage = message.get(USAGE)?;
    let mut used =
        read::count(usage, "input_tokens")?.checked_add(read::count(usage, "output_tokens")?)?;
    for cache in ["cache_read_input_tokens", "cache_creation_input_tokens"] {
        if read::present(usage, cache).is_some() {
            used = used.checked_add(read::count(usage, cache)?)?;
        }
    }
    Some(MessageUsage { model, used })
}

fn tool_start(core: &mut Core, block: &Value) {
    let parts = ToolParts {
        id: read::text(block, key::ID),
        name: read::text(block, key::NAME),
        input: block.get("input"),
        ..ToolParts::default()
    };
    core.tool(ToolState::Running, parts);
}

fn assistant_message(core: &mut Core, message: &Value) {
    for block in read::items(message, key::CONTENT) {
        match read::text(block, key::TYPE) {
            Some(TOOL_USE) => tool_start(core, block),
            Some(TYPE_TEXT) if !core.streaming => {
                if let Some(text) = read::text(block, key::TEXT) {
                    core.text(text, false);
                }
            }
            _ => {}
        }
    }
}

fn tool_results(core: &mut Core, frame: &Value) {
    let Some(message) = frame.get(key::MESSAGE) else {
        return;
    };
    let results = || {
        read::items(message, key::CONTENT)
            .iter()
            .filter(|block| read::text(block, key::TYPE) == Some(TOOL_RESULT))
    };
    // The report has no ID of a call, so it is only clear for one result.
    let report = read::present(frame, "tool_use_result").filter(|_| results().count() == 1);
    for block in results() {
        let state = if read::flag(block, IS_ERROR) {
            ToolState::Failed
        } else {
            ToolState::Done
        };
        let parts = ToolParts {
            id: read::text(block, "tool_use_id"),
            output: block.get(key::CONTENT),
            extra: report,
            ..ToolParts::default()
        };
        core.tool(state, parts);
    }
}

fn result_error(frame: &Value) -> &str {
    let errors = frame.get("errors");
    let first = errors.and_then(|errors| errors.as_str().or_else(|| errors.get(0)?.as_str()));
    read::text(frame, key::RESULT)
        .or(first.filter(|text| !text.is_empty()))
        .unwrap_or("Claude request failed")
}

fn is_success(frame: &Value) -> bool {
    read::text(frame, SUBTYPE) == Some(SUCCESS) && !read::flag(frame, IS_ERROR)
}

impl Claude {
    /// The answer to a request for the context usage.
    fn context(core: &mut Core, frame: &Value) {
        match read::text(frame, key::TYPE) {
            Some(frame::RESULT) if read::flag(frame, IS_ERROR) => core.fail(result_error(frame)),
            Some(frame::CONTROL_RESPONSE) => {
                let Some(response) = frame.get(RESPONSE) else {
                    return;
                };
                if !core.is_last_request(read::text(response, REQUEST_ID)) {
                    return;
                }
                let usage = response
                    .get(RESPONSE)
                    .filter(|_| read::text(response, SUBTYPE) == Some(SUCCESS));
                let numbers = usage.and_then(|usage| {
                    let capacity =
                        read::count(usage, "maxTokens").filter(|capacity| *capacity > 0)?;
                    Some((read::count(usage, "totalTokens")?, capacity))
                });
                if let Some((used, capacity)) = numbers {
                    core.usage(Some(used), Some(capacity));
                }
                if core.phase == Phase::CompactContext {
                    let missing = "Claude did not report the compacted context size.";
                    core.compacted(true, numbers.is_none().then_some(missing));
                } else if numbers.is_some() {
                    core.ready();
                } else {
                    core.fail(
                        read::text(response, key::ERROR)
                            .unwrap_or("Claude did not report context usage."),
                    );
                }
            }
            _ => {}
        }
    }

    fn compact_result(core: &mut Core, frame: &Value) {
        if !is_success(frame) {
            core.compacted(false, Some(result_error(frame)));
        } else if core.compact_confirmed {
            core.phase = Phase::CompactContext;
            control(core, control::CONTEXT_USAGE);
        } else {
            let error =
                read::text(frame, key::RESULT).filter(|text| text.starts_with(RESULT_ERROR_PREFIX));
            core.compacted(
                false,
                Some(error.unwrap_or("Claude did not confirm compaction.")),
            );
        }
    }

    fn turn_result(&self, core: &mut Core, frame: &Value) {
        let aborted =
            read::text(frame, "terminal_reason").is_some_and(|reason| ABORTED.contains(&reason));
        if core.cancelling && aborted {
            core.end_turn(TurnEnd::Cancelled);
        } else if !is_success(frame) {
            core.fail(result_error(frame));
        } else {
            let used = self.usage.as_ref().map(|usage| usage.used);
            let capacity = self.usage.as_ref().and_then(|usage| {
                read::count(
                    frame.get("modelUsage")?.get(&usage.model)?,
                    key::CONTEXT_WINDOW,
                )
            });
            core.usage(used, capacity);
            if !core.turn_has_text
                && let Some(text) = read::text(frame, key::RESULT)
            {
                core.text(text, false);
            }
            core.end_turn(TurnEnd::Completed(TurnNote::Normal));
        }
    }

    fn stream_event(core: &mut Core, event: &Value) {
        match read::text(event, key::TYPE) {
            Some(event::MESSAGE_START) => core.streaming = false,
            Some(event::BLOCK_START) => {
                if let Some(block) = event.get("content_block")
                    && read::text(block, key::TYPE) == Some(TOOL_USE)
                {
                    tool_start(core, block);
                }
            }
            Some(event::BLOCK_DELTA) => {
                if let Some(delta) = event.get("delta")
                    && read::text(delta, key::TYPE) == Some(event::TEXT_DELTA)
                {
                    core.delta(read::text(delta, key::TEXT));
                }
            }
            _ => {}
        }
    }
}

impl Backend for Claude {
    fn start(&mut self, core: &mut Core) {
        core.phase = Phase::StartContext;
        control(core, control::CONTEXT_USAGE);
    }

    fn prompt(&mut self, core: &mut Core, text: &str, phase: Phase) {
        self.usage = None;
        core.phase = phase;
        core.send(&json!({
            key::TYPE: frame::USER,
            key::MESSAGE: {key::ROLE: ROLE_USER, key::CONTENT: text},
            PARENT_TOOL: null,
        }));
    }

    fn cancel(&mut self, core: &mut Core) {
        control(core, control::INTERRUPT);
    }

    fn frame(&mut self, core: &mut Core, frame: &Value) {
        if matches!(core.phase, Phase::StartContext | Phase::CompactContext) {
            return Self::context(core, frame);
        }
        if !matches!(core.phase, Phase::Turn | Phase::Compact) {
            return;
        }
        let kind = read::text(frame, key::TYPE);
        if kind == Some(frame::SYSTEM) && read::text(frame, SUBTYPE) == Some(COMPACT_BOUNDARY) {
            self.usage = None;
            core.usage(None, None);
            core.compact_confirmed |= core.phase == Phase::Compact;
            return;
        }
        if core.phase == Phase::Compact {
            if kind == Some(frame::RESULT) {
                Self::compact_result(core, frame);
            }
            return;
        }
        match kind {
            Some(frame::CONTROL_RESPONSE) if core.cancelling => {
                if let Some(response) = frame.get(RESPONSE)
                    && core.is_last_request(read::text(response, REQUEST_ID))
                    && read::text(response, SUBTYPE) != Some(SUCCESS)
                {
                    core.cancel_rejected(
                        read::text(response, key::ERROR).unwrap_or("Claude rejected the interrupt"),
                    );
                }
            }
            Some(frame::STREAM_EVENT) => {
                if let Some(event) = frame.get("event") {
                    Self::stream_event(core, event);
                }
            }
            Some(frame::ASSISTANT) => {
                let Some(message) = frame.get(key::MESSAGE) else {
                    return;
                };
                if read::present(frame, PARENT_TOOL).is_none() {
                    self.usage = message_usage(message);
                }
                assistant_message(core, message);
            }
            Some(frame::USER) => tool_results(core, frame),
            Some(frame::RESULT) => self.turn_result(core, frame),
            _ => {}
        }
    }
}
