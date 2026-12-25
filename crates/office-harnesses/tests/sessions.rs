//! All five harnesses against fake command line tools.

mod common;

use std::time::Instant;

use common::{Chat, Fakes, assert_ended, config, messages, resources, session_id, until};
use office_core::harness::{ContextUsage, Harness, Thinking};
use office_core::session::SessionId;
use office_core::transcript::ToolState;
use office_harnesses::launch::{self, Unavailable};
use office_harnesses::protocol::{
    Action, FailureKind, OpenSession, RequestError, ToolUpdate, TurnEnd, TurnNote,
};
use office_harnesses::session::{SILENCE_LIMIT, SessionOptions, StartError};
use serde_json::{Value, json};

fn tools(actions: &[Action]) -> Vec<&ToolUpdate> {
    actions
        .iter()
        .filter_map(|action| {
            if let Action::Tool(tool) = action {
                Some(&**tool)
            } else {
                None
            }
        })
        .collect()
}

fn last_usage(actions: &[Action]) -> Option<ContextUsage> {
    actions.iter().rev().find_map(|action| {
        if let Action::Usage(usage) = action {
            Some(*usage)
        } else {
            None
        }
    })
}

/// The ID that the tool has now. Clanker chose it, or the tool told it.
fn opened_id(open: &OpenSession, actions: &[Action]) -> SessionId {
    match open {
        OpenSession::New { id: Some(id) } => id.clone(),
        _ => session_id(actions).expect("the tool tells its session ID"),
    }
}

/// Open a session with one turn, and end the process.
async fn saved_session(fakes: &Fakes, harness: Harness) -> SessionId {
    let open = OpenSession::new(harness).unwrap();
    let mut chat = fakes.start(harness, open.clone()).unwrap();
    let actions = chat.until(|action| *action == Action::Ready).await;
    let id = opened_id(&open, &actions);
    chat.turn("remember this").await;
    chat.session.stop().await.unwrap();
    id
}

#[tokio::test]
async fn a_turn_streams_text_and_reports_the_usage() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        for prompt in ["hello", "and \"more\"\nlines \u{1f600}"] {
            let actions = chat.turn(prompt).await;
            assert_eq!(
                messages(&actions),
                [format!("Echo: {prompt}")],
                "{harness:?}"
            );
            let parts = actions
                .iter()
                .filter(|action| matches!(action, Action::Text { .. }))
                .count();
            assert_eq!(parts, 2, "{harness:?} streams");
            let usage = last_usage(&actions).unwrap();
            assert!(
                usage.capacity >= 100_000 && usage.used.is_some_and(|used| used >= 1000),
                "{harness:?} {usage:?}"
            );
        }
        assert!(chat.session.is_idle());
        chat.session.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_prompt_has_no_size_limit() {
    let fakes = Fakes::all();
    let prompt = "0123456789abcdef".repeat(128 * 1024);
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        assert!(
            messages(&chat.turn(&prompt).await) == [format!("Echo: {prompt}")],
            "{harness:?}"
        );
    }
}

#[tokio::test]
async fn a_saved_session_opens_again() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let id = saved_session(&fakes, harness).await;
        let mut chat = fakes
            .start(harness, OpenSession::Resume { id: id.clone() })
            .unwrap();
        let actions = chat.until(|action| *action == Action::Ready).await;
        assert!(
            session_id(&actions).is_none_or(|opened| opened == id),
            "{harness:?}"
        );
        assert_eq!(
            messages(&chat.turn("recall").await),
            ["First: remember this"],
            "{harness:?}"
        );
    }
}

#[tokio::test]
async fn a_lost_session_is_an_error() {
    let fakes = Fakes::all();
    for (harness, message) in [
        (Harness::Claude, "No conversation found with session ID"),
        (Harness::Pi, "Pi did not open the saved session"),
        (Harness::Codex, "no rollout found"),
        (Harness::Agy, "AGY session/resume failed"),
        (Harness::Copilot, "Copilot session/load failed"),
    ] {
        let id = SessionId::random().unwrap();
        let mut chat = fakes.start(harness, OpenSession::Resume { id }).unwrap();
        assert_eq!(chat.failure().await, message, "{harness:?}");
        let damaged = SessionId::from_saved("not an id");
        let error = fakes
            .start(harness, OpenSession::Resume { id: damaged })
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "Saved provider session ID is missing or invalid",
            "{harness:?}"
        );
    }
}

#[tokio::test]
async fn tool_calls_have_a_preview_and_a_report() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        let actions = chat.turn("tools").await;
        let tools = tools(&actions);
        let last = |id: &str| *tools.iter().rev().find(|tool| tool.id == id).unwrap();
        let first = tools.iter().find(|tool| tool.id == "t1").unwrap();
        assert_eq!(first.state, ToolState::Running, "{harness:?}");
        let name = match harness {
            Harness::Claude => "Bash",
            Harness::Pi | Harness::Codex => "bash",
            Harness::Agy | Harness::Copilot => "run_command",
        };
        assert_eq!(first.name.as_deref(), Some(name), "{harness:?}");
        assert!(
            tools
                .iter()
                .any(|tool| tool.id == "t1" && tool.preview.as_deref() == Some("ls -l")),
            "{harness:?}"
        );
        assert_eq!(last("t1").state, ToolState::Done, "{harness:?}");
        assert!(
            last("t1")
                .output
                .as_ref()
                .unwrap()
                .to_string()
                .contains("file.txt"),
            "{harness:?}"
        );
        assert_eq!(last("t2").state, ToolState::Failed, "{harness:?}");
        let has_time = matches!(harness, Harness::Pi | Harness::Codex);
        assert_eq!(
            last("t1").duration_ms,
            has_time.then_some(25),
            "{harness:?}"
        );
        if matches!(harness, Harness::Codex | Harness::Agy | Harness::Copilot) {
            let mcp = last("t3");
            assert_eq!(
                mcp.name.as_deref(),
                Some("mcp__clanker__list_agents"),
                "{harness:?}"
            );
            assert_eq!(
                (mcp.preview.as_deref(), &mcp.input),
                (Some("all"), &Some(json!({"query": "all"})))
            );
        }
        assert_eq!(
            messages(&actions).last().unwrap(),
            "Echo: tools",
            "{harness:?}"
        );
        if harness == Harness::Codex {
            // Codex asked for an approval, and Clanker refused it. The fake reads the answer after the turn.
            let answer = || {
                fakes
                    .records(harness, "input")
                    .into_iter()
                    .find(|frame| frame["id"] == 900)
            };
            until(|| answer().is_some()).await;
            assert_eq!(answer().unwrap()["error"]["code"], -32601);
        }
    }
}

#[tokio::test]
async fn a_cancelled_turn_keeps_the_session() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        chat.hold().await;
        assert!(chat.session.prompt("too early").is_err());
        let actions = chat.session.cancel().unwrap();
        chat.actions.extend(actions);
        assert_eq!(
            chat.session.cancel(),
            Err(RequestError::NoTurn),
            "{harness:?}"
        );
        assert_eq!(
            chat.end_of_turn().await.1,
            TurnEnd::Cancelled,
            "{harness:?}"
        );
        assert_eq!(
            messages(&chat.turn("next").await),
            ["Echo: next"],
            "{harness:?}"
        );
    }
}

#[tokio::test]
async fn a_refused_cancel_can_be_sent_again() {
    let fakes = Fakes::with_mode("reject-cancel");
    for harness in [Harness::Claude, Harness::Pi, Harness::Codex] {
        let mut chat = fakes.open(harness).await;
        chat.hold().await;
        for _ in 0..2 {
            chat.session.cancel().unwrap();
            chat.until(|action| *action == Action::CancelRejected("Interrupt refused".to_owned()))
                .await;
        }
    }
}

#[tokio::test]
async fn pi_takes_text_during_a_turn() {
    let fakes = Fakes::all();
    let mut chat = fakes.open(Harness::Pi).await;
    chat.hold().await;
    // Pi reports a message of an extension before the steer. Only the real text counts.
    let id = chat.session.steer("more work").unwrap();
    let (actions, end) = chat.end_of_turn().await;
    assert_eq!(end, TurnEnd::Completed(TurnNote::Normal));
    let delivered = actions
        .iter()
        .position(|action| *action == Action::SteerDelivered(id))
        .unwrap();
    assert_eq!(messages(&actions[delivered..]), ["Echo: more work"]);

    // Pi refuses one text, and uses another one as a command.
    chat.hold().await;
    let refused = chat.session.steer("refused").unwrap();
    chat.until(|action| *action == Action::SteerReturned(vec![refused]))
        .await;
    chat.until(|action| *action == Action::Warning("Queue is full".to_owned()))
        .await;
    let command = chat.session.steer("/command").unwrap();
    chat.until(|action| *action == Action::SteerHandled(command))
        .await;

    // The turn ends before Pi takes the text, so the text comes back.
    let late = chat.session.steer("late").unwrap();
    let (actions, _) = chat.end_of_turn().await;
    assert!(
        actions.contains(&Action::SteerReturned(vec![late])),
        "{actions:?}"
    );
    assert_eq!(messages(&chat.turn("next").await), ["Echo: next"]);

    // A command without a turn ends at once.
    assert!(messages(&chat.turn("/handled").await).is_empty());
    for harness in Harness::ALL
        .into_iter()
        .filter(|harness| *harness != Harness::Pi)
    {
        let mut chat = fakes.open(harness).await;
        chat.hold().await;
        assert_eq!(
            chat.session.steer("more"),
            Err(RequestError::CannotSteer),
            "{harness:?}"
        );
    }
}

async fn compact(
    chat: &mut Chat,
    instructions: Option<&str>,
) -> (Vec<Action>, bool, Option<String>) {
    let before = last_usage(&chat.turn("work").await).unwrap();
    let actions = chat.session.compact(instructions, before).unwrap();
    chat.actions.extend(actions);
    let mut actions = chat
        .until(|action| matches!(action, Action::Compacted { .. }))
        .await;
    let Some(Action::Compacted { confirmed, detail }) = actions.pop() else {
        unreachable!()
    };
    (actions, confirmed, detail)
}

#[tokio::test]
async fn a_compaction_gives_the_new_usage() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        let (actions, confirmed, detail) = compact(&mut chat, None).await;
        assert_eq!((confirmed, detail), (true, None), "{harness:?}");
        assert!(
            last_usage(&actions)
                .unwrap()
                .used
                .is_some_and(|used| (50..=80).contains(&used)),
            "{harness:?}"
        );
        assert_eq!(
            messages(&chat.turn("next").await),
            ["Echo: next"],
            "{harness:?}"
        );
        let with_text = chat
            .session
            .compact(Some("keep the plan"), ContextUsage::default());
        match harness {
            Harness::Claude | Harness::Pi => {
                with_text.unwrap();
                chat.until(|action| {
                    matches!(
                        action,
                        Action::Compacted {
                            confirmed: true,
                            ..
                        }
                    )
                })
                .await;
                let sent = fakes.records(harness, "input");
                assert!(
                    sent.iter()
                        .any(|frame| frame.to_string().contains("keep the plan")),
                    "{harness:?}"
                );
            }
            Harness::Codex => {
                assert_eq!(with_text, Err(RequestError::CompactInstructions("Codex")))
            }
            Harness::Agy => assert_eq!(with_text, Err(RequestError::CompactInstructions("AGY"))),
            Harness::Copilot => {
                assert_eq!(with_text, Err(RequestError::CompactInstructions("Copilot")))
            }
        }
    }
}

#[tokio::test]
async fn an_unconfirmed_compaction_keeps_the_session() {
    let fakes = Fakes::with_mode("no-compact");
    for (harness, message) in [
        (Harness::Claude, "Error: Not enough messages to compact."),
        (Harness::Pi, "Nothing to compact"),
        (Harness::Codex, "Nothing to compact"),
    ] {
        let mut chat = fakes.open(harness).await;
        let (_, confirmed, detail) = compact(&mut chat, None).await;
        assert_eq!(
            (confirmed, detail.as_deref()),
            (false, Some(message)),
            "{harness:?}"
        );
        assert_eq!(
            messages(&chat.turn("next").await),
            ["Echo: next"],
            "{harness:?}"
        );
    }
    let mut chat = fakes.open(Harness::Agy).await;
    chat.turn("work").await;
    let error = chat
        .session
        .compact(None, ContextUsage::default())
        .unwrap_err();
    assert_eq!(error.to_string(), "AGY did not advertise live compaction.");

    let fakes = Fakes::with_mode("same-size");
    let mut chat = fakes.open(Harness::Copilot).await;
    let (_, confirmed, detail) = compact(&mut chat, None).await;
    assert_eq!(
        detail.as_deref(),
        Some("The provider did not confirm a reduction in context usage.")
    );
    assert!(!confirmed);
}

#[tokio::test]
async fn a_failed_turn_shows_the_error_of_the_provider() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        chat.session.prompt("fail").unwrap();
        if harness == Harness::Codex {
            // Codex keeps its session.
            assert_eq!(
                chat.end_of_turn().await.1,
                TurnEnd::Failed("Test provider error".to_owned())
            );
            assert_eq!(messages(&chat.turn("next").await), ["Echo: next"]);
        } else {
            assert_eq!(chat.failure().await, "Test provider error", "{harness:?}");
            assert_eq!(
                chat.session.prompt("next"),
                Err(RequestError::NotIdle),
                "{harness:?}"
            );
        }
    }
}

#[tokio::test]
async fn an_exit_ends_the_session() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        chat.session.prompt("exit").unwrap();
        assert_eq!(
            chat.failure().await,
            "CLI exited; check the terminal",
            "{harness:?}"
        );
    }
    let fakes = Fakes::with_mode("exit-at-start");
    for harness in Harness::ALL {
        let mut chat = fakes
            .start(harness, OpenSession::new(harness).unwrap())
            .unwrap();
        assert_eq!(
            chat.failure().await,
            "CLI exited; check the terminal",
            "{harness:?}"
        );
    }
    let fakes = Fakes::with_mode("garbage");
    let mut chat = fakes
        .start(Harness::Codex, OpenSession::new(Harness::Codex).unwrap())
        .unwrap();
    assert_eq!(chat.failure().await, "Backend returned invalid JSON object");
}

#[tokio::test]
async fn a_silent_tool_times_out() {
    let fakes = Fakes::all();
    let mut chat = fakes.open(Harness::Claude).await;
    chat.hold().await;
    assert_eq!(chat.session.check_silence(Instant::now()), None);
    let failure = chat
        .session
        .check_silence(Instant::now() + SILENCE_LIMIT)
        .unwrap();
    let Action::Failed(failure) = failure else {
        panic!("{failure:?}")
    };
    assert_eq!(failure.message, "Timed out waiting for the CLI");
}

#[tokio::test]
async fn a_missing_tool_says_how_to_install_it() {
    let fakes = Fakes::empty();
    for (harness, missing) in [
        (Harness::Claude, Unavailable::Claude),
        (Harness::Pi, Unavailable::Pi),
        (Harness::Codex, Unavailable::Codex),
        (Harness::Agy, Unavailable::Agy),
        (Harness::Copilot, Unavailable::Copilot),
    ] {
        assert_eq!(
            launch::check(harness, &resources(), &fakes.environment),
            Err(missing)
        );
        let error = fakes
            .start(harness, OpenSession::new(harness).unwrap())
            .err()
            .unwrap();
        assert_eq!(error, StartError::Launch(missing.into()));
        assert!(error.to_string().starts_with("Install "), "{error}");
    }
}

#[tokio::test]
async fn a_tool_that_cannot_start_gives_the_reason() {
    let fakes = Fakes::empty();
    fakes.install_file("claude", "#!/nonexistent/python\n");
    let error = fakes
        .start(Harness::Claude, OpenSession::new(Harness::Claude).unwrap())
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "Cannot start claude: No such file or directory (os error 2)"
    );
}

#[tokio::test]
async fn the_credential_is_never_shown() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let mut chat = fakes.open(harness).await;
        let credential = chat.credential.clone().unwrap();
        let actions = chat.turn("leak").await;
        assert!(!credential.is_in(&format!("{actions:?}")), "{harness:?}");
        // The fake splits the message in the middle of the token.
        assert_eq!(
            messages(&actions),
            [format!("It is Bearer {} ok", "*".repeat(64))],
            "{harness:?}"
        );
        let tool = tools(&actions).last().copied().unwrap().clone();
        assert!(
            tool.output.unwrap().to_string().contains("****"),
            "{harness:?}"
        );

        chat.session.prompt("leak-error").unwrap();
        let hidden = "Backend error contains a private MCP credential";
        if harness == Harness::Codex {
            assert_eq!(
                chat.end_of_turn().await.1,
                TurnEnd::Failed(hidden.to_owned())
            );
        } else {
            assert_eq!(chat.failure().await, hidden, "{harness:?}");
        }
        // The tool really had the credential, or this test shows nothing.
        let given = [
            fakes.records(harness, "argv"),
            fakes.records(harness, "env"),
            fakes.records(harness, "input"),
        ];
        assert!(
            given
                .concat()
                .iter()
                .any(|value| credential.is_in(&value.to_string())),
            "{harness:?}"
        );
    }
}

fn arguments(fakes: &Fakes, harness: Harness) -> Vec<String> {
    serde_json::from_value(fakes.records(harness, "argv").pop().unwrap()).unwrap()
}

#[tokio::test]
async fn the_commands_are_exact() {
    let fakes = Fakes::all();
    let root = resources();
    let path = |relative: &str| root.path(relative).to_str().unwrap().to_owned();
    let words = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();

    let id = saved_session(&fakes, Harness::Claude).await;
    let mut expected = words(&format!(
        "--print --verbose --dangerously-skip-permissions --session-id {id} --input-format stream-json \
         --output-format stream-json --include-partial-messages --model fake-model --effort medium --disallowed-tools \
         AskUserQuestion,Agent,TeamCreate,SendMessage,Workflow,Skill,Monitor --strict-mcp-config --mcp-config"
    ));
    let mut found = arguments(&fakes, Harness::Claude);
    let config: Value = serde_json::from_str(&found.pop().unwrap()).unwrap();
    assert_eq!(found, expected);
    assert_eq!(config["mcpServers"]["clanker"]["type"], "http");
    assert_eq!(
        config["mcpServers"]["clanker"]["url"],
        "http://127.0.0.1:9/mcp"
    );
    let variables =
        json!({"CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1", "CLAUDE_CODE_DISABLE_AGENT_VIEW": "1"});
    assert_eq!(fakes.records(Harness::Claude, "env"), [variables]);
    let mut chat = fakes
        .start(Harness::Claude, OpenSession::Resume { id: id.clone() })
        .unwrap();
    chat.until(|action| *action == Action::Ready).await;
    expected[3] = "--resume".to_owned();
    found = arguments(&fakes, Harness::Claude);
    found.pop();
    assert_eq!(found, expected);

    let id = saved_session(&fakes, Harness::Pi).await;
    let expected = words(&format!(
        "--mode rpc --no-extensions --session-id {id} -e builtin:mcp -e {} --provider local --model fake-model \
         --thinking minimal",
        path("assets/agent/agent-mcp.ts")
    ));
    assert_eq!(arguments(&fakes, Harness::Pi), expected);
    let variables = fakes.records(Harness::Pi, "env").pop().unwrap();
    assert_eq!(variables["CLANKER_MCP_URL"], "http://127.0.0.1:9/mcp");

    let mut chat = fakes.open(Harness::Codex).await;
    chat.turn("hello").await;
    let expected = [
        "app-server",
        "--stdio",
        "--config",
        "sandbox_mode=\"danger-full-access\"",
    ];
    assert_eq!(arguments(&fakes, Harness::Codex), expected);
    let filter = "error,codex_app_server::legacy_cli=warn,codex_core::tools::router=off";
    assert_eq!(
        fakes.records(Harness::Codex, "env"),
        [json!({"RUST_LOG": filter})]
    );
    let sent = fakes.records(Harness::Codex, "input");
    let methods: Vec<_> = sent
        .iter()
        .map(|frame| frame["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        ["initialize", "initialized", "thread/start", "turn/start"]
    );
    let authorization = chat.credential.unwrap().authorization();
    assert_eq!(
        sent[2]["params"],
        json!({
            "cwd": fakes.project(), "model": "fake-model", "modelProvider": "openai", "approvalPolicy": "never",
            "sandbox": "danger-full-access",
            "config": {"model_reasoning_effort": "medium", "mcp_servers.clanker": {
                "url": "http://127.0.0.1:9/mcp", "default_tools_approval_mode": "approve",
                "http_headers": {"Authorization": authorization}, "tool_timeout_sec": 150}},
        })
    );

    let chat = fakes.open(Harness::Agy).await;
    let policy = path("assets/agent/agy-policy/linux");
    let expected = words(&format!(
        "acp --stdio --sandbox=false --dangerously-skip-permissions --add-dir {policy}"
    ));
    assert_eq!(arguments(&fakes, Harness::Agy), expected);
    let sent = fakes.records(Harness::Agy, "input");
    let authorization = chat.credential.unwrap().authorization();
    assert_eq!(
        sent[1]["params"],
        json!({"cwd": fakes.project(), "mcpServers": [{"type": "http", "url": "http://127.0.0.1:9/mcp",
               "name": "clanker", "headers": [{"name": "Authorization", "value": authorization}]}]})
    );
    let set = |index: usize| {
        (
            sent[index]["params"]["configId"].clone(),
            sent[index]["params"]["value"].clone(),
        )
    };
    assert_eq!(set(2), (json!("model"), json!("fake-model")));
    assert_eq!(set(3), (json!("thought_level"), json!("medium")));

    fakes.open(Harness::Copilot).await;
    let base = "--acp --stdio --allow-all-tools --allow-all-paths --model fake-model";
    assert_eq!(
        arguments(&fakes, Harness::Copilot),
        words(&format!("{base} --effort low"))
    );
}

#[tokio::test]
async fn copilot_has_its_own_rules() {
    let fakes = Fakes::all();
    let id = saved_session(&fakes, Harness::Copilot).await;
    // A resume with the default level must reset the old level.
    let options = SessionOptions {
        config: config(Harness::Copilot, Thinking::Default),
        ..fakes.options(Harness::Copilot, OpenSession::Resume { id })
    };
    let mut chat = Chat::start(options).unwrap();
    chat.until(|action| *action == Action::Ready).await;
    assert!(!arguments(&fakes, Harness::Copilot).contains(&"--effort".to_owned()));
    let reset = fakes.records(Harness::Copilot, "input").pop().unwrap();
    assert_eq!(reset["params"]["configId"], "reasoning_effort");
    assert_eq!(reset["params"]["value"], "default");

    let fakes = Fakes::with_mode("signed-out");
    let mut chat = fakes
        .start(
            Harness::Copilot,
            OpenSession::new(Harness::Copilot).unwrap(),
        )
        .unwrap();
    let actions = chat
        .until(|action| matches!(action, Action::Failed(_)))
        .await;
    let Some(Action::Failed(failure)) = actions.last() else {
        unreachable!()
    };
    assert_eq!(
        (failure.kind, failure.message.as_str()),
        (FailureKind::SignedOut, "Sign in with copilot login.")
    );
}

#[tokio::test]
async fn acp_turns_can_end_in_other_ways() {
    let fakes = Fakes::all();
    for (harness, label) in [(Harness::Agy, "AGY"), (Harness::Copilot, "Copilot")] {
        let mut chat = fakes.open(harness).await;
        let actions = chat.turn("ask").await;
        let refused = format!(
            "Permission: \"cancelled\"\n[{label} requested permission; chat did not grant it.]"
        );
        assert_eq!(messages(&actions), [refused]);
        for (prompt, note) in [
            ("empty", TurnNote::Empty),
            ("unusual", TurnNote::UnusualStop),
        ] {
            chat.session.prompt(prompt).unwrap();
            let (actions, end) = chat.end_of_turn().await;
            assert_eq!(end, TurnEnd::Completed(note), "{harness:?}");
            if note == TurnNote::UnusualStop {
                assert_eq!(
                    messages(&actions),
                    [format!("Echo: unusual\n[{label} stopped: budget]")]
                );
            }
        }
    }
    let fakes = Fakes::with_mode("wrong-model");
    let mut chat = fakes
        .start(Harness::Agy, OpenSession::new(Harness::Agy).unwrap())
        .unwrap();
    assert_eq!(chat.failure().await, "AGY did not apply the model");
}

#[tokio::test]
async fn a_stopped_session_leaves_no_process() {
    let fakes = Fakes::empty();
    // The tool and its child ignore the request to end.
    fakes.install(
        "claude",
        "import os, pathlib, signal, sys, time\n\
         signal.signal(signal.SIGTERM, signal.SIG_IGN)\n\
         child = os.fork()\n\
         if child:\n    \
             state = pathlib.Path(os.environ['FAKE_STATE'])\n    \
             (state / 'new').write_text(f'{os.getpid()} {child}')\n    \
             (state / 'new').rename(state / 'pids')\n\
         while True:\n    time.sleep(1)\n",
    );
    let chat = fakes
        .start(Harness::Claude, OpenSession::new(Harness::Claude).unwrap())
        .unwrap();
    let file = fakes.state().join("pids");
    until(|| file.exists()).await;
    let pids = std::fs::read_to_string(file).unwrap();
    chat.session.stop().await.unwrap();
    assert_ended(&pids).await;
}
