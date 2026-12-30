//! The hook that denies the tools of AGY that Clanker replaces, on Linux and Windows.

use std::fs;
use std::path::PathBuf;

use serde_json::Value;

const DENIED: [&str; 11] = [
    "ask_question",
    "define_subagent",
    "invoke_subagent",
    "manage_subagents",
    "manage_task",
    "run_workflow",
    "schedule",
    "send_message",
    "start_subagent",
    "swarm",
    "update_steps",
];

fn file(system: &str, name: &str) -> String {
    let policy = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/agent/agy-policy");
    let path = PathBuf::from(policy)
        .join(system)
        .join(".agents")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Each denied tool with the answer of its hook, in the order of the names.
fn denied(system: &str, answer: impl Fn(&str) -> String) -> Vec<(String, Value)> {
    let hooks: Value = serde_json::from_str(&file(system, "hooks.json")).unwrap();
    let mut denied = Vec::new();
    for group in hooks["clanker-tools"]["PreToolUse"].as_array().unwrap() {
        let command = group["hooks"][0]["command"].as_str().unwrap();
        let answer: Value = serde_json::from_str(&answer(command)).unwrap();
        let matcher = group["matcher"].as_str().unwrap();
        let tools = matcher
            .strip_prefix("^(")
            .and_then(|tools| tools.strip_suffix(")$"))
            .unwrap();
        denied.extend(
            tools
                .split('|')
                .map(|tool| (tool.to_owned(), answer.clone())),
        );
    }
    denied.sort_by(|a, b| a.0.cmp(&b.0));
    denied
}

fn windows() -> Vec<(String, Value)> {
    denied("windows", |command| {
        file("windows", command.strip_prefix("type ").unwrap())
    })
}

#[test]
fn the_hook_denies_each_tool_that_clanker_replaces() {
    let denied = windows();
    let names: Vec<_> = denied.iter().map(|(tool, _)| tool.as_str()).collect();
    assert_eq!(names, DENIED);
    for (tool, answer) in &denied {
        assert_eq!(answer["decision"], "deny", "{tool}");
        let reason = answer["reason"].as_str().unwrap();
        assert!(
            reason.starts_with("Use the Clanker MCP tools for "),
            "{tool}: {reason}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_linux_commands_answer_the_same() {
    let linux = denied("linux", |command| {
        let output = std::process::Command::new("sh")
            .args(["-c", command])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    });
    assert_eq!(linux, windows());
}
