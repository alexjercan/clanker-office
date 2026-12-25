//! The client side of MCP over standard input and output: one JSON object for each line.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, watch};

pub const PROTOCOL_VERSION: &str = "2025-11-25";
const CLIENT_NAME: &str = "clanker-office";
/// The time for the start, and for the list of the tools.
pub const START_TIME: Duration = Duration::from_secs(30);
/// The time for one tool call.
pub const CALL_TIME: Duration = Duration::from_secs(120);
const LINE_MAX: u64 = 16 << 20;
const ERROR_LINE_MAX: u64 = 4096;
const TOOL_PAGES_MAX: usize = 100;

mod method {
    pub const INITIALIZE: &str = "initialize";
    pub const INITIALIZED: &str = "notifications/initialized";
    pub const CANCELLED: &str = "notifications/cancelled";
    pub const TOOLS_CHANGED: &str = "notifications/tools/list_changed";
    pub const TOOLS_LIST: &str = "tools/list";
    pub const TOOLS_CALL: &str = "tools/call";
    pub const PING: &str = "ping";
}
const METHOD_NOT_FOUND: i32 = -32601;

type Answer = Result<Value, String>;

#[derive(Default)]
struct Waiting {
    /// `None` after the end of the output.
    answers: Option<HashMap<u64, oneshot::Sender<Answer>>>,
    last_id: u64,
}

struct Inner {
    waiting: Mutex<Waiting>,
    outgoing: mpsc::UnboundedSender<String>,
    tools_changed: watch::Sender<u64>,
}

/// The connection to one machine. The process belongs to the caller.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

const CLOSED: &str = "The machine stopped.";

impl Inner {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, message: &Value) {
        // After the end of the machine nobody reads the queue. The reader reports the end.
        let _ = self.outgoing.send(format!("{message}\n"));
    }

    fn receive(&self, message: Value) {
        let id = message.get("id");
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            let answer = match (message.get("error"), message.get("result")) {
                (Some(error), _) => Err(error["message"]
                    .as_str()
                    .unwrap_or("The machine sent an error without a text.")
                    .to_owned()),
                (None, Some(result)) => Ok(result.clone()),
                (None, None) => Err("The machine sent an answer without a result.".to_owned()),
            };
            let sender = id.and_then(Value::as_u64).and_then(|id| {
                self.waiting()
                    .answers
                    .as_mut()
                    .and_then(|answers| answers.remove(&id))
            });
            if let Some(sender) = sender {
                // The caller can be gone after its time limit.
                let _ = sender.send(answer);
            }
            return;
        };
        match (method, id) {
            (method::TOOLS_CHANGED, None) => self.tools_changed.send_modify(|count| *count += 1),
            (method::PING, Some(id)) => {
                self.send(&json!({"jsonrpc": "2.0", "id": id, "result": {}}));
            }
            (_, Some(id)) => self.send(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": METHOD_NOT_FOUND, "message": "Method not found"},
            })),
            // Logs and progress have no use here.
            (_, None) => {}
        }
    }

    fn close(&self, reason: &str) {
        let answers = self.waiting().answers.take().unwrap_or_default();
        for sender in answers.into_values() {
            let _ = sender.send(Err(reason.to_owned()));
        }
    }
}

/// Remove a call that nobody waits for, also when its future is dropped.
struct Ticket<'a> {
    client: &'a Client,
    id: u64,
    open: bool,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if !self.open {
            return;
        }
        if let Some(answers) = self.client.0.waiting().answers.as_mut() {
            answers.remove(&self.id);
        }
        self.client
            .notify(method::CANCELLED, json!({"requestId": self.id}));
    }
}

impl Client {
    /// Start the reader and the writer. The receiver gets the reason when the output ends.
    pub fn start(input: ChildStdin, output: ChildStdout) -> (Self, oneshot::Receiver<String>) {
        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        let inner = Arc::new(Inner {
            waiting: Mutex::new(Waiting {
                answers: Some(HashMap::new()),
                last_id: 0,
            }),
            outgoing,
            tools_changed: watch::Sender::new(0),
        });
        tokio::spawn(async move {
            let mut input = input;
            while let Some(line) = queue.recv().await {
                if input.write_all(line.as_bytes()).await.is_err() {
                    break; // The machine ended. The reader sees the same.
                }
            }
        });
        let (end, ended) = oneshot::channel();
        // The reader must not keep the client alive: its end closes the input of the machine.
        let reader = Arc::downgrade(&inner);
        tokio::spawn(async move {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            let reason = loop {
                line.clear();
                match (&mut output)
                    .take(LINE_MAX + 1)
                    .read_until(b'\n', &mut line)
                    .await
                {
                    Ok(0) => break CLOSED.to_owned(),
                    Err(error) => {
                        break format!("Could not read the output of the machine: {error}.");
                    }
                    Ok(_) if line.len() as u64 > LINE_MAX => {
                        break "The machine sent a line of more than 16 MiB.".to_owned();
                    }
                    Ok(_) if line.trim_ascii().is_empty() => continue,
                    Ok(_) => {}
                }
                let Some(inner) = reader.upgrade() else {
                    return;
                };
                match serde_json::from_slice(&line) {
                    Ok(message @ Value::Object(_)) => inner.receive(message),
                    _ => break "The machine sent a line that is not a JSON object.".to_owned(),
                }
            };
            if let Some(inner) = reader.upgrade() {
                inner.close(&reason);
            }
            let _ = end.send(reason);
        });
        (Self(inner), ended)
    }

    fn notify(&self, method: &str, params: Value) {
        self.0
            .send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    async fn request(&self, method: &str, params: Value, time: Duration) -> Answer {
        let (sender, receiver) = oneshot::channel();
        let id = {
            let mut waiting = self.0.waiting();
            waiting.last_id += 1;
            let id = waiting.last_id;
            let Some(answers) = waiting.answers.as_mut() else {
                return Err(CLOSED.to_owned());
            };
            answers.insert(id, sender);
            id
        };
        let mut ticket = Ticket {
            client: self,
            id,
            open: true,
        };
        self.0
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        match tokio::time::timeout(time, receiver).await {
            Ok(answer) => {
                ticket.open = false;
                answer.unwrap_or_else(|_| Err(CLOSED.to_owned()))
            }
            Err(_) => Err(format!(
                "The machine did not answer in {} seconds.",
                time.as_secs()
            )),
        }
    }

    pub async fn initialize(&self) -> Result<(), String> {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION")},
        });
        let result = self.request(method::INITIALIZE, params, START_TIME).await?;
        if !result["protocolVersion"].is_string() {
            return Err("The machine did not send its MCP version.".to_owned());
        }
        self.notify(method::INITIALIZED, json!({}));
        Ok(())
    }

    /// The definitions of all tools.
    pub async fn tools(&self) -> Result<Vec<Value>, String> {
        let mut tools = Vec::new();
        let mut params = json!({});
        for _ in 0..TOOL_PAGES_MAX {
            let mut page = self.request(method::TOOLS_LIST, params, START_TIME).await?;
            match page["tools"].take() {
                Value::Array(items) => tools.extend(items),
                _ => return Err("The machine sent no list of tools.".to_owned()),
            }
            match page["nextCursor"].take() {
                Value::Null => return Ok(tools),
                cursor => params = json!({"cursor": cursor}),
            }
        }
        Err("The list of tools does not end.".to_owned())
    }

    pub async fn call(&self, tool: &str, arguments: Value, time: Duration) -> Answer {
        let result = self
            .request(
                method::TOOLS_CALL,
                json!({"name": tool, "arguments": arguments}),
                time,
            )
            .await?;
        if result["content"].is_array() {
            Ok(result)
        } else {
            Err("The machine sent a result without content.".to_owned())
        }
    }

    /// It changes when the machine reports a new list of tools.
    pub fn tools_changed(&self) -> watch::Receiver<u64> {
        self.0.tools_changed.subscribe()
    }
}

/// Keep the last line of the error output. It can tell why a machine stopped.
pub fn read_errors(errors: ChildStderr) -> Arc<Mutex<String>> {
    let last = Arc::new(Mutex::new(String::new()));
    let target = Arc::clone(&last);
    tokio::spawn(async move {
        let mut errors = BufReader::new(errors);
        let mut line = Vec::new();
        loop {
            line.clear();
            // A longer line comes in parts.
            match (&mut errors)
                .take(ERROR_LINE_MAX)
                .read_until(b'\n', &mut line)
                .await
            {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&line);
            if !text.trim().is_empty() {
                *target.lock().unwrap_or_else(PoisonError::into_inner) = text.trim().to_owned();
            }
        }
    });
    last
}
