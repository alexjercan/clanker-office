//! A small Claude Code without a model, for tests of the Windows package. It answers each prompt with its text.

use std::io::{BufRead, Write, stdin, stdout};

use serde_json::{Value, json};

/// `claude auth status` tells about the account.
const ACCOUNT_COMMAND: &str = "auth";

fn send(value: &Value) {
    let mut output = stdout().lock();
    writeln!(output, "{value}")
        .and_then(|()| output.flush())
        .expect("the office reads");
}

/// The text of a prompt. It is one text or a list of parts.
fn text(frame: &Value) -> String {
    let content = &frame["message"]["content"];
    content.as_str().map_or_else(
        || {
            let parts = content.as_array().into_iter().flatten();
            parts.filter_map(|part| part["text"].as_str()).collect()
        },
        str::to_owned,
    )
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some(ACCOUNT_COMMAND) {
        send(&json!({"loggedIn": true}));
        return;
    }
    for line in stdin().lock().lines() {
        let frame: Value = serde_json::from_str(&line.expect("text")).expect("JSON");
        match frame["type"].as_str() {
            Some("control_request") => send(&json!({
                "type": "control_response",
                "response": {
                    "subtype": "success", "request_id": frame["request_id"],
                    // The answer to a question about the context.
                    "response": {"totalTokens": 100, "maxTokens": 200_000}
                }
            })),
            Some("user") => {
                let answer = format!("Echo: {}", text(&frame));
                let usage = json!({"input_tokens": 100, "output_tokens": 20});
                let content = json!([{"type": "text", "text": answer}]);
                send(
                    &json!({"type": "assistant", "parent_tool_use_id": null, "message": {
                        "model": "fake-model", "usage": usage, "content": content
                    }}),
                );
                send(&json!({
                    "type": "result", "subtype": "success", "is_error": false, "result": "",
                    "modelUsage": {"fake-model": {"contextWindow": 200_000}}
                }));
            }
            _ => {}
        }
    }
}
