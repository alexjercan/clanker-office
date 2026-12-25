//! Replay the lines of the tools. The integration tests in `tests/` cover complete sessions.

use serde_json::json;

use office_core::harness::Thinking;

use super::*;

const SESSION: &str = "11111111-2222-4333-8444-555555555555";

struct Replay {
    protocol: Protocol,
    credential: Credential,
}

impl Replay {
    fn start(harness: Harness) -> Self {
        Self::open(
            harness,
            OpenSession::New {
                id: Some(SessionId::parse(harness, SESSION).unwrap()),
            },
        )
        .0
    }

    fn open(harness: Harness, session: OpenSession) -> (Self, Vec<Action>) {
        let credential = Credential::issue().unwrap();
        let model = if harness == Harness::Pi {
            "local/model"
        } else {
            "model"
        };
        let options = ProtocolOptions {
            config: AgentConfig::new(harness, model, Thinking::Low).unwrap(),
            cwd: "/project".into(),
            mcp: (!session.is_fork()).then(|| McpAccess {
                url: "http://127.0.0.1:1/mcp".into(),
                credential: credential.clone(),
            }),
            session,
        };
        let (protocol, actions) = Protocol::start(options);
        (
            Self {
                protocol,
                credential,
            },
            actions,
        )
    }

    fn line(&mut self, frame: Value) -> Vec<Action> {
        self.lines([frame])
    }

    /// Join the parts of a message. The credential is random, and the last letters of a part can be its start.
    /// Then these letters come later.
    fn lines(&mut self, frames: impl IntoIterator<Item = Value>) -> Vec<Action> {
        let mut joined: Vec<Action> = Vec::new();
        for frame in frames {
            for action in self.protocol.frame(Some(&frame)) {
                match (joined.last_mut(), action) {
                    (
                        Some(Action::Text { text, .. }),
                        Action::Text {
                            text: part,
                            append: true,
                        },
                    ) => text.push_str(&part),
                    (_, action) => joined.push(action),
                }
            }
        }
        joined
    }

    /// A session that is ready for a prompt.
    fn ready(harness: Harness) -> Self {
        let mut replay = Self::start(harness);
        let actions = match harness {
            Harness::Claude => replay.line(claude_context("1", 10)),
            Harness::Codex => replay.lines([
                json!({"id": 1, "result": {}}),
                json!({"id": 2, "result": {"thread": {"id": SESSION}}}),
            ]),
            Harness::Copilot => replay.lines([
                json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}),
                json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": SESSION}}),
            ]),
            Harness::Pi | Harness::Agy => unreachable!("no test needs it"),
        };
        assert_eq!(actions.last(), Some(&Action::Ready), "{actions:?}");
        replay
    }

    fn turn(harness: Harness) -> Self {
        let mut replay = Self::ready(harness);
        replay.protocol.prompt("work").unwrap();
        replay
    }
}

fn claude_context(id: &str, used: u64) -> Value {
    let usage = json!({"totalTokens": used, "maxTokens": 1000});
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": usage}})
}

fn text(text: &str, append: bool) -> Action {
    Action::Text {
        text: text.to_owned(),
        append,
    }
}

fn failed(message: &str) -> Vec<Action> {
    vec![Action::Failed(Failure::new(message))]
}

fn session_update(update: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION, "update": update}})
}

fn chunk(text: &str) -> Value {
    session_update(
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
    )
}

#[test]
fn only_json_objects_are_frames() {
    for line in ["", "null", "[]", "{", "{} {}", "{\"a\":\"\u{0}\"}"] {
        for harness in Harness::ALL {
            let mut replay = Replay::start(harness);
            assert_eq!(
                replay
                    .protocol
                    .frame(serde_json::from_str(line).ok().as_ref()),
                failed("Backend returned invalid JSON object"),
                "{line}"
            );
            assert_eq!(
                replay
                    .protocol
                    .frame(serde_json::from_str(line).ok().as_ref()),
                [],
                "a failed session is quiet"
            );
        }
    }
}

#[test]
fn a_split_credential_stays_hidden_between_other_actions() {
    let mut replay = Replay::turn(Harness::Copilot);
    let token = replay.credential.authorization();
    let (start, end) = token.split_at(token.len() / 2);
    let usage = session_update(json!({"sessionUpdate": "usage_update", "used": 5, "size": 100}));
    let request = json!({"jsonrpc": "2.0", "id": 9, "method": "fs/read_text_file", "params": {}});
    let actions = replay.lines([chunk(start), usage, request, chunk(end), chunk(" ok")]);
    let shown: String = actions
        .iter()
        .filter_map(|action| {
            if let Action::Text { text, .. } = action {
                Some(&**text)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(shown, format!("Bearer {} ok", "*".repeat(64)));
    let refused =
        r#"{"jsonrpc":"2.0","id":9,"error":{"code":-32601,"message":"Method not supported"}}"#;
    assert!(
        actions.contains(&Action::Send(refused.to_owned())),
        "{actions:?}"
    );

    // Text that only looks like the start of the token comes with the end of the turn.
    let actions = replay.lines([
        chunk(start),
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}),
    ]);
    let half = token[..token.len() / 2].trim_start_matches("Bearer ");
    let shown: String = actions
        .iter()
        .filter_map(|action| {
            if let Action::Text { text, .. } = action {
                Some(&**text)
            } else {
                None
            }
        })
        .collect();
    assert!(shown.ends_with(half));
    assert_eq!(
        actions.last(),
        Some(&Action::TurnEnded(TurnEnd::Completed(TurnNote::Normal)))
    );
}

#[test]
fn claude_counts_only_its_main_messages() {
    let mut replay = Replay::turn(Harness::Claude);
    let message = |used: u64, parent: Option<&str>| {
        let usage = json!({"input_tokens": used, "output_tokens": 1});
        json!({"type": "assistant", "parent_tool_use_id": parent, "message": {
            "model": "m", "usage": usage, "content": [{"type": "text", "text": "hi"}]}})
    };
    assert_eq!(
        replay.lines([message(40, None), message(900, Some("t1"))]),
        [text("hi", false), text("hi", false)]
    );
    let result = json!({"type": "result", "subtype": "success", "is_error": false, "result": "ignored",
                        "modelUsage": {"m": {"contextWindow": 1000}}});
    let usage = ContextUsage {
        used: Some(41),
        capacity: 1000,
    };
    let end = Action::TurnEnded(TurnEnd::Completed(TurnNote::Normal));
    assert_eq!(replay.line(result), [Action::Usage(usage), end.clone()]);

    // A turn without a message shows its result, and its usage is unknown.
    replay.protocol.prompt("again").unwrap();
    let result = json!({"type": "result", "subtype": "success", "result": "Done"});
    assert_eq!(
        replay.line(result),
        [
            Action::Usage(ContextUsage::default()),
            text("Done", false),
            end
        ]
    );
}

#[test]
fn claude_needs_a_clear_abort() {
    let aborted = json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
                         "terminal_reason": "aborted_streaming", "errors": ["Request was aborted."]});
    let mut replay = Replay::turn(Harness::Claude);
    assert_eq!(
        replay.line(aborted.clone()),
        failed("Request was aborted."),
        "nobody cancelled it"
    );

    let mut replay = Replay::turn(Harness::Claude);
    replay.protocol.cancel().unwrap();
    assert_eq!(
        replay.line(aborted),
        [Action::TurnEnded(TurnEnd::Cancelled)]
    );

    // The turn can also end before the interrupt.
    replay.protocol.prompt("again").unwrap();
    replay.protocol.cancel().unwrap();
    let actions = replay.line(json!({"type": "result", "subtype": "success", "result": "Done"}));
    assert_eq!(
        actions.last(),
        Some(&Action::TurnEnded(TurnEnd::Completed(TurnNote::Normal)))
    );
}

#[test]
fn claude_start_errors_have_a_reason() {
    let mut replay = Replay::start(Harness::Claude);
    assert_eq!(
        replay.line(claude_context("7", 1)),
        [],
        "the answer to another request"
    );
    let error = json!({"type": "control_response", "response": {"subtype": "error", "request_id": "1", "error": "Bad"}});
    assert_eq!(replay.line(error), failed("Bad"));
    let mut replay = Replay::start(Harness::Claude);
    let error =
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": "1"}});
    assert_eq!(
        replay.line(error),
        failed("Claude did not report context usage.")
    );
}

fn codex_event(method: &str, turn: &str, fields: Value) -> Value {
    let mut params = json!({"threadId": SESSION, "turnId": turn});
    params
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    json!({"method": method, "params": params})
}

#[test]
fn codex_ignores_other_threads_and_turns() {
    let mut replay = Replay::turn(Harness::Codex);
    let item =
        |id: &str, text: &str| json!({"item": {"type": "agentMessage", "id": id, "text": text}});
    assert_eq!(
        replay.line(codex_event(
            "item/completed",
            "old",
            item("a", "before the turn")
        )),
        []
    );
    assert_eq!(
        replay.line(json!({"id": 3, "result": {"turn": {"id": "t"}}})),
        []
    );
    let mut other = codex_event("item/completed", "t", item("b", "other thread"));
    other["params"]["threadId"] = "other".into();
    assert_eq!(
        replay.lines([
            other,
            codex_event("item/completed", "old", item("c", "old turn"))
        ]),
        []
    );
    let delta = |id: &str, text: &str| {
        codex_event(
            "item/agentMessage/delta",
            "t",
            json!({"itemId": id, "delta": text}),
        )
    };
    let actions = replay.lines([
        delta("d", "one"),
        delta("d", " two"),
        codex_event("item/completed", "t", item("d", "one two")),
        delta("e", "three"),
        codex_event("item/completed", "t", item("f", "four")),
    ]);
    assert_eq!(
        actions,
        [
            text("one two", false),
            text("three", false),
            text("four", false)
        ]
    );
}

#[test]
fn codex_cancels_when_it_knows_the_turn() {
    let mut replay = Replay::turn(Harness::Codex);
    assert_eq!(
        replay.protocol.cancel().unwrap(),
        [],
        "the turn has no ID yet"
    );
    let actions = replay.line(json!({"id": 3, "result": {"turn": {"id": "t"}}}));
    let interrupt = json!({"method": "turn/interrupt", "id": 4, "params": {"threadId": SESSION, "turnId": "t"}});
    assert_eq!(actions, [Action::Send(interrupt.to_string())]);
}

#[test]
fn codex_can_compact_without_a_usage() {
    let mut replay = Replay::ready(Harness::Codex);
    replay
        .protocol
        .compact(
            None,
            ContextUsage {
                used: Some(90),
                capacity: 100,
            },
        )
        .unwrap();
    let turn = |status: &str| json!({"turn": {"id": "t", "status": status}});
    let actions = replay.lines([
        codex_event("turn/started", "t", turn("inProgress")),
        json!({"id": 3, "result": {}}),
        codex_event(
            "item/completed",
            "t",
            json!({"item": {"type": "contextCompaction", "id": "c"}}),
        ),
        codex_event("turn/completed", "t", turn("completed")),
    ]);
    let detail = Some("Codex did not report the compacted context size.".to_owned());
    let unknown = Action::Usage(ContextUsage {
        used: None,
        capacity: 100,
    });
    assert_eq!(
        actions,
        [
            unknown,
            Action::Compacted {
                confirmed: true,
                detail
            }
        ]
    );
}

#[test]
fn acp_checks_the_order_of_the_answers() {
    let mut replay = Replay::ready(Harness::Copilot);
    let answer = json!({"jsonrpc": "2.0", "id": 2, "result": {}});
    assert_eq!(
        replay.line(answer),
        failed("Copilot sent a response with an unexpected id")
    );
    let mut replay = Replay::ready(Harness::Copilot);
    assert_eq!(
        replay.line(json!({"id": 2, "result": {}})),
        failed("Invalid Copilot ACP frame")
    );
    let mut replay = Replay::start(Harness::Agy);
    let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 2}});
    assert_eq!(
        replay.line(answer),
        failed("The provider did not negotiate ACP version 1")
    );
}

#[test]
fn acp_uses_the_session_that_it_asked_for() {
    let id = SessionId::parse(Harness::Agy, SESSION).unwrap();
    let copy = SessionId::random().unwrap();
    let mismatch = "AGY returned a missing, invalid, or mismatched session ID";
    let cases = [
        (
            OpenSession::Resume { id: id.clone() },
            "session/resume",
            "other-session",
        ),
        (
            OpenSession::Fork {
                source: Some(id),
                copy,
            },
            "session/fork",
            SESSION,
        ),
    ];
    for (open, method, returned) in cases {
        let (mut replay, _) = Replay::open(Harness::Agy, open);
        let capabilities = json!({"sessionCapabilities": {"fork": {}}});
        let actions = replay
            .line(json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentCapabilities": capabilities}}));
        let [Action::Send(sent)] = &actions[..] else {
            panic!("{actions:?}")
        };
        let sent: Value = serde_json::from_str(sent).unwrap();
        assert_eq!(
            (
                sent["method"].as_str(),
                sent["params"]["sessionId"].as_str()
            ),
            (Some(method), Some(SESSION))
        );
        let answer = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": returned}});
        assert_eq!(replay.line(answer), failed(mismatch));
    }
}

#[test]
fn copilot_explains_an_unsupported_level() {
    let mut replay = Replay::start(Harness::Copilot);
    replay.line(json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}));
    let message = "Model x does not support reasoning effort configuration";
    let error = json!({"jsonrpc": "2.0", "id": 2, "error": {"code": 1, "message": message}});
    assert_eq!(
        replay.line(error),
        failed("Select Default thinking for this Copilot model.")
    );
}

#[test]
fn a_long_tool_text_is_cut() {
    let mut replay = Replay::turn(Harness::Claude);
    let long = "x".repeat(TOOL_TEXT_LIMIT + 10);
    let result = json!({"type": "tool_result", "tool_use_id": "t", "content": long});
    let actions = replay.line(json!({"type": "user", "message": {"content": [result]}}));
    let [Action::Tool(tool)] = &actions[..] else {
        panic!("{actions:?}")
    };
    let expected = format!("{}\n[Truncated]", "x".repeat(TOOL_TEXT_LIMIT));
    assert_eq!(tool.output.as_ref().unwrap().as_str(), Some(&*expected));
}
