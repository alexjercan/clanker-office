//! The credential of an agent must not be in a place that the user or a file can show.

mod common;

use std::fs;
use std::path::Path;

use common::{World, until};
use office_core::agent::AgentState;
use office_core::api::{Command, OfficeApi};
use office_core::harness::Harness;
use serde_json::json;

fn search(folder: &Path, tokens: &[String], files: &mut usize) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            search(&path, tokens, files);
            continue;
        }
        *files += 1;
        let data = fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&data);
        for token in tokens {
            assert!(!text.contains(token), "{}: {text}", path.display());
        }
    }
}

#[test]
fn no_transcript_log_state_file_or_error_has_a_credential() {
    let mut world = World::new();
    let floor = world.open();
    let mut shown = String::new();
    let mut ids = Vec::new();
    for harness in Harness::ALL {
        let id = floor.hire(harness.label(), harness, None);
        ids.push(id);
        let mcp = world.mcp(harness);
        let token = mcp.token.trim_start_matches("Bearer ").to_owned();
        let reply = floor.turn(id, "leak");
        assert!(
            reply.starts_with("It is ") && reply.ends_with(" ok"),
            "{reply}"
        );
        // The model can also give it to a tool.
        for (tool, arguments) in [
            (
                "background_start",
                json!({"description": "Check environment redaction", "argv": ["sh", "-c", "env; exit 1"]}),
            ),
            ("no_such_tool", json!({})),
            ("todo_get", json!({"id": 99})),
        ] {
            let params = json!({"name": tool, "arguments": arguments});
            let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
            shown += &mcp.post(&call).1;
        }
        floor.wait_reply(id, "background job #1 exited");
        floor.wait_state(id, AgentState::Idle);
        floor.prompt(id, "leak-error");
        // The adapter hides the credential, or the complete error.
        let failed = floor.until("the error", id, |agent| {
            let status = &agent.summary.status;
            let known = status.contains("Bad header") || status.contains("private MCP credential");
            known && !agent.summary.checking
        });
        shown += &failed.summary.status;
        world.set(harness, "mode", "exit-at-start");
        floor.run(Command::Reset { agent: id });
        shown += &format!("{:?}", floor.wait_away(id));
        assert!(!token.is_empty());
    }
    for id in &ids {
        shown += &format!("{:?}", floor.records(*id));
    }
    shown += &format!("{:?}{:?}", floor.view(), floor.api.drain_events());
    shown += &format!("{:?}", floor.api.drain_notices());
    shown += &format!("{:?}", world.office().drain_notices());
    drop(floor);
    world.shutdown();

    let mut tokens = Vec::new();
    for harness in Harness::ALL {
        for record in world.records(harness, "mcp") {
            let token = record["token"].as_str().unwrap();
            tokens.push(token.trim_start_matches("Bearer ").to_owned());
        }
    }
    assert!(tokens.len() >= Harness::ALL.len());
    for token in &tokens {
        assert!(token.len() >= 32 && !shown.contains(token), "{shown}");
    }
    let mut files = 0;
    for folder in ["state", "tmp", "project"] {
        search(&world.path(folder), &tokens, &mut files);
    }
    // floor.json, and a transcript and a log for each agent.
    assert!(files > 2 * Harness::ALL.len(), "{files}");
}

#[test]
fn a_result_that_is_too_large_does_not_end_the_session() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let large = |size: usize| {
        floor
            .todo(office_core::todo::TodoFields {
                description: Some("a".repeat(size)),
                ..Default::default()
            })
            .get()
    };
    let mcp = world.mcp(Harness::Claude);
    let result = mcp.ok("todo_get", json!({"id": large(3 << 20)}));
    assert!(result.to_string().len() > 3 << 20);
    let error = mcp.error("todo_get", json!({"id": large(9 << 20)}));
    assert!(error.contains("16 MiB"), "{error}");
    mcp.ok("list_agents", json!({}));
    assert_eq!(floor.turn(ada, "hello"), "Echo: hello");
    assert_eq!(floor.turn(ada, "long").len(), 20_000);
    until("no restart", || {
        (world.starts(Harness::Claude) == 1).then_some(())
    });
}
