//! JSON-RPC messages of MCP.

use std::sync::Arc;

use office_core::host::FloorHost;
use office_core::ids::AgentId;
use office_machines::tool::NAME_MAX;
use office_machines::{Call, Machines, Reply};
use serde_json::{Map, Value, json};

use crate::http::{RESPONSE_MAX, Status};
use crate::tools;

const VERSION: &str = "2.0";
const PROTOCOL_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const LATEST_VERSION: &str = "2025-11-25";
const SERVER_NAME: &str = "clanker";
const SERVER_VERSION: &str = "1.0.0";
const METHOD_MAX: usize = 64;
const ID_MAX: usize = 128;
const DEPTH_MAX: usize = 16;

/// The server sends this message after a change of the machines.
pub const TOOLS_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;

/// Clients can send these messages. They have no effect.
const NOTIFICATIONS: [&str; 3] = [
    "notifications/initialized",
    "notifications/cancelled",
    "notifications/roots/list_changed",
];

#[derive(Clone, Copy)]
enum Problem {
    Parse,
    Request,
    Method,
    Params,
    Tool,
    Protocol,
}

impl Problem {
    const fn parts(self) -> (i32, &'static str) {
        match self {
            Self::Parse => (-32700, "Parse error"),
            Self::Request => (-32600, "Invalid request"),
            Self::Method => (-32601, "Method not found"),
            Self::Params => (-32602, "Invalid params"),
            Self::Tool => (-32602, "Invalid tool name or arguments"),
            Self::Protocol => (-32602, "Invalid protocol version"),
        }
    }
}

pub fn is_supported_version(version: &str) -> bool {
    PROTOCOL_VERSIONS.contains(&version)
}

/// What the tools work on.
#[derive(Clone)]
pub struct Floor {
    pub host: Arc<dyn FloorHost>,
    pub machines: Arc<Machines>,
}

pub struct Answer {
    pub status: Status,
    pub body: Option<Vec<u8>>,
}

fn bytes(value: &Value) -> Vec<u8> {
    value.to_string().into_bytes()
}

fn success(id: &Value, result: Value) -> Answer {
    Answer {
        status: Status::Ok,
        body: Some(bytes(
            &json!({"jsonrpc": VERSION, "id": id, "result": result}),
        )),
    }
}

fn failure(id: &Value, problem: Problem) -> Answer {
    let (code, message) = problem.parts();
    let error = json!({"code": code, "message": message});
    Answer {
        status: Status::Ok,
        body: Some(bytes(
            &json!({"jsonrpc": VERSION, "id": id, "error": error}),
        )),
    }
}

fn is_deeper(value: &Value, limit: usize) -> bool {
    let deeper = |item: &Value| limit == 0 || is_deeper(item, limit - 1);
    match value {
        Value::Array(items) => limit == 0 || items.iter().any(deeper),
        Value::Object(fields) => limit == 0 || fields.values().any(deeper),
        _ => false,
    }
}

fn is_id(id: &Value) -> bool {
    match id {
        Value::Number(number) => !number.is_f64(),
        Value::String(text) => (1..=ID_MAX).contains(&text.len()) && !text.contains('\0'),
        _ => false,
    }
}

fn initialize(params: &Map<String, Value>) -> Option<Value> {
    let asked = params.get("protocolVersion")?.as_str()?;
    let version = if is_supported_version(asked) {
        asked
    } else {
        LATEST_VERSION
    };
    Some(json!({
        "protocolVersion": version,
        "instructions": tools::INSTRUCTIONS,
        "capabilities": {"tools": {"listChanged": true}},
        "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
    }))
}

impl Floor {
    pub async fn answer(&self, agent: AgentId, body: &[u8]) -> Answer {
        let message = match serde_json::from_slice::<Value>(body) {
            Ok(message) if !is_deeper(&message, DEPTH_MAX) => message,
            _ => return failure(&Value::Null, Problem::Parse),
        };
        let Value::Object(mut message) = message else {
            return failure(&Value::Null, Problem::Request);
        };
        let id = message.remove("id");
        let method = match message.remove("method") {
            Some(Value::String(method)) if (1..=METHOD_MAX).contains(&method.len()) => method,
            _ => return failure(&Value::Null, Problem::Request),
        };
        let is_known = message.get("jsonrpc").and_then(Value::as_str) == Some(VERSION);
        if !is_known || !id.as_ref().is_none_or(is_id) {
            return failure(&Value::Null, Problem::Request);
        }
        let params = match message.remove("params") {
            None => Map::new(),
            Some(Value::Object(params)) => params,
            Some(_) => return failure(&id.unwrap_or_default(), Problem::Params),
        };
        // A tool call without an ID never runs.
        let Some(id) = id else {
            let status = if NOTIFICATIONS.contains(&method.as_str()) {
                Status::Accepted
            } else {
                Status::BadRequest
            };
            return Answer { status, body: None };
        };
        match method.as_str() {
            "tools/call" => self.call(agent, &id, params).await,
            "initialize" => match initialize(&params) {
                Some(result) => success(&id, result),
                None => failure(&id, Problem::Protocol),
            },
            "ping" => success(&id, json!({})),
            "tools/list" => {
                // Take the version first. A change during the list makes another message.
                let version = *self.machines.tools_changed().borrow();
                let tools: Vec<Value> = tools::list(&self.machines)
                    .into_iter()
                    .map(|tool| tool.definition)
                    .collect();
                self.host.tools_listed(agent, version);
                success(&id, json!({"tools": tools}))
            }
            _ => failure(&id, Problem::Method),
        }
    }

    async fn call(&self, agent: AgentId, id: &Value, mut params: Map<String, Value>) -> Answer {
        let tool = match params.remove("name") {
            Some(Value::String(name)) if name.len() <= NAME_MAX => name,
            _ => return failure(id, Problem::Tool),
        };
        let arguments = match params.remove("arguments") {
            None => Map::new(),
            Some(Value::Object(arguments)) => arguments,
            Some(_) => {
                let error = Reply::error("Invalid arguments: use an object.");
                return success(id, error.into_result());
            }
        };
        let call = Call {
            host: Arc::clone(&self.host),
            agent,
            tool: tool.clone(),
            arguments,
        };
        let Some(reply) = tools::call(&self.machines, call).await else {
            return failure(id, Problem::Tool);
        };
        let answer = success(id, reply.into_result());
        let size = answer.body.as_ref().map_or(0, Vec::len);
        if size <= RESPONSE_MAX {
            return answer;
        }
        let error = Reply::error(format!(
            "The result of {tool} has {size} bytes. The limit is {} MiB. Ask for less data.",
            RESPONSE_MAX >> 20
        ));
        success(id, error.into_result())
    }
}
