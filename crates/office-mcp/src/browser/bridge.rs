//! The side of the app: it takes comments from the extension and gives them to the agents.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use office_core::ids::{AgentId, FloorId};
use office_core::state::{Folders, StateLock};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::install::BrowserFolders;
use super::prompt::{self, Capture};
use super::{
    ADDRESS_FILE, Address, FRAME_MAX, HELLO, HELLO_MAX, LOCK_FILE, TOKEN_LENGTH, key, read_frame,
    state_folder, write_frame,
};

const CLIENT_LIMIT: usize = 8;
const SEND_LIMIT: usize = 64;
const CLAIM_INTERVAL: Duration = Duration::from_secs(2);
const DELIVERY_INTERVAL: Duration = Duration::from_millis(100);
const HELLO_TIME: Duration = Duration::from_secs(5);
const NONCE_LENGTH: usize = 36;
const APP: &str = "Office";
/// Clanker and the Office can have the same folder and the same agent ID. With this bit in the ID of a folder, each app
/// refuses the pins of the other app.
const OFFICE_WORKSPACE: u32 = 0x4000_0000;

const ISSUE_OTHER_APP: &str = "Another app has browser review.";
#[cfg(not(windows))]
const ISSUE_UNAVAILABLE: &str = "Browser review is not available.";
#[cfg(windows)]
const ISSUE_UNAVAILABLE: &str = "Browser review is not available on Windows.";
const ERROR_INVALID: &str = "The app rejected the request.";
const ERROR_AGENT: &str =
    "The pinned agent is not in the connected app. Choose an agent for this tab again.";
const ERROR_STOPPED: &str = "The pinned agent is not running.";
const ERROR_DELIVERY: &str = "The app could not deliver the message.";
const ERROR_CAPTURE: &str = "The app could not save the screenshot.";
const ERROR_BUSY: &str = "The app has too many browser messages in progress.";

/// An agent that the extension can choose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReviewAgent {
    pub id: AgentId,
    pub name: String,
    /// The agent can take a message. A sleeping agent can, because the message wakes it.
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFloor {
    pub id: FloorId,
    pub path: PathBuf,
    pub agents: Vec<ReviewAgent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// The agent works.
    Waiting,
    /// The agent waits for an answer of the user.
    Question,
    /// The agent has the message, but its command line tool did not confirm it yet.
    Sending,
    Sent,
    Failed,
}

impl Delivery {
    const fn is_settled(self) -> bool {
        matches!(self, Self::Sent | Self::Failed)
    }
}

/// The live floors, as the bridge sees them.
pub trait ReviewHost: Send + Sync {
    fn floors(&self) -> Vec<ReviewFloor>;
    /// Save an image in the state folder of the floor. The name has no folder parts.
    fn save_capture(&self, floor: FloorId, name: &str, data: &[u8]) -> Result<PathBuf, String>;
    /// Move one message on. `started` is true after this function gave `Sending`.
    fn deliver(&self, floor: FloorId, agent: AgentId, prompt: &str, started: bool) -> Delivery;
}

pub struct BridgeOptions {
    pub folders: Folders,
    /// `None`: this system has no browser review.
    pub browsers: Option<BrowserFolders>,
    pub host: Arc<dyn ReviewHost>,
    /// It gets problems with the files for the browsers.
    pub notify: Arc<dyn Fn(String) + Send + Sync>,
}

/// Browser review ends when this value goes away.
pub struct Bridge {
    issue: Arc<Mutex<Option<&'static str>>>,
    task: JoinHandle<()>,
}

impl Bridge {
    /// It must run in a tokio runtime.
    pub fn start(options: BridgeOptions) -> Self {
        let issue = Arc::new(Mutex::new(Some(ISSUE_OTHER_APP)));
        let task = tokio::spawn(run(options, Arc::clone(&issue)));
        Self { issue, task }
    }

    /// Why this app has no browser review.
    pub fn issue(&self) -> Option<&'static str> {
        *self.issue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Claim {
    listener: TcpListener,
    token: String,
    /// Other apps see from it that this app has the connection.
    _lock: StateLock,
}

fn new_token() -> Result<String, String> {
    let mut bytes = [0; TOKEN_LENGTH / 2];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// `None` if another app has the connection.
async fn claim(
    options: &BridgeOptions,
    browsers: &BrowserFolders,
) -> Result<Option<Claim>, String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let folder = state_folder(&options.folders).map_err(|error| text(&error))?;
    let Some(lock) = folder.try_lock(LOCK_FILE).map_err(|error| text(&error))? else {
        return Ok(None);
    };
    // The app with the connection registers its files. The other app can be gone later.
    for problem in browsers.install() {
        (options.notify)(problem);
    }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| text(&error))?;
    let port = listener.local_addr().map_err(|error| text(&error))?.port();
    let token = new_token()?;
    let address = Address {
        port,
        token: token.clone(),
    };
    let data = serde_json::to_vec(&address).map_err(|error| text(&error))?;
    folder
        .replace(ADDRESS_FILE, &data)
        .map_err(|error| text(&error))?;
    Ok(Some(Claim {
        listener,
        token,
        _lock: lock,
    }))
}

async fn run(options: BridgeOptions, issue: Arc<Mutex<Option<&'static str>>>) {
    let report = |text| *issue.lock().unwrap_or_else(PoisonError::into_inner) = text;
    let Some(browsers) = &options.browsers else {
        return report(Some(ISSUE_UNAVAILABLE));
    };
    let claim = loop {
        match claim(&options, browsers).await {
            Ok(Some(claim)) => break claim,
            Ok(None) => tokio::time::sleep(CLAIM_INTERVAL).await,
            Err(error) => {
                (options.notify)(format!("Could not start browser review: {error}"));
                return report(Some(ISSUE_UNAVAILABLE));
            }
        }
    };
    report(None);
    let mut office = Office {
        host: options.host,
        clients: HashMap::new(),
        sends: Vec::new(),
    };
    let (sender, mut events) = mpsc::channel(CLIENT_LIMIT);
    let token: Arc<str> = claim.token.into();
    let mut last_client = 0;
    let mut tick = tokio::time::interval(DELIVERY_INTERVAL);
    loop {
        tokio::select! {
            connection = claim.listener.accept() => {
                if let Ok((stream, _)) = connection && office.clients.len() < CLIENT_LIMIT {
                    last_client += 1;
                    let (outgoing, messages) = mpsc::unbounded_channel();
                    let task = serve(stream, Arc::clone(&token), last_client, sender.clone(), messages);
                    office.clients.insert(last_client, Client {
                        outgoing,
                        task: tokio::spawn(task),
                    });
                }
            }
            // This task keeps one sender, so the channel stays open.
            Some((client, frame)) = events.recv() => match frame {
                Some(frame) => office.receive(client, &frame).await,
                None => {
                    office.clients.remove(&client);
                }
            },
            _ = tick.tick() => office.deliver(),
        }
    }
}

type ClientId = u64;

struct Client {
    outgoing: mpsc::UnboundedSender<Value>,
    task: JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn is_hello(frame: &[u8], token: &str) -> bool {
    let Ok(message) = serde_json::from_slice::<Value>(frame) else {
        return false;
    };
    let given = message[key::TOKEN].as_str().unwrap_or_default();
    let differences = given
        .bytes()
        .zip(token.bytes())
        .fold(0, |sum, (a, b)| sum | (a ^ b));
    message[key::TYPE] == HELLO && given.len() == token.len() && differences == 0
}

/// Move the frames of one client. The event without a frame is the last one.
async fn serve(
    stream: TcpStream,
    token: Arc<str>,
    client: ClientId,
    events: mpsc::Sender<(ClientId, Option<Vec<u8>>)>,
    mut messages: mpsc::UnboundedReceiver<Value>,
) {
    let (mut input, mut output) = stream.into_split();
    let read = async {
        let first = tokio::time::timeout(HELLO_TIME, read_frame(&mut input, HELLO_MAX)).await;
        if !matches!(first, Ok(Ok(Some(frame))) if is_hello(&frame, &token)) {
            return;
        }
        while let Ok(Some(frame)) = read_frame(&mut input, FRAME_MAX).await {
            if events.send((client, Some(frame))).await.is_err() {
                return;
            }
        }
    };
    let write = async {
        while let Some(message) = messages.recv().await {
            if write_frame(&mut output, &message).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = read => {}
        () = write => {}
    }
    let _ = events.send((client, None)).await;
}

/// One comment. It stays in the list after its delivery, so that a second try does not reach the agent again.
struct Comment {
    nonce: String,
    floor: FloorId,
    agent: AgentId,
    client: ClientId,
    prompt: String,
    state: Delivery,
    error: Option<&'static str>,
}

impl Comment {
    fn status(&self) -> Value {
        status(&self.nonce, self.state, self.error)
    }
}

fn status(nonce: &str, state: Delivery, error: Option<&str>) -> Value {
    let mut message = json!({key::TYPE: "status", "nonce": nonce, "status": state});
    if state == Delivery::Failed {
        message[key::ERROR] = json!(error.unwrap_or(ERROR_DELIVERY));
    }
    message
}

struct Office {
    host: Arc<dyn ReviewHost>,
    clients: HashMap<ClientId, Client>,
    sends: Vec<Comment>,
}

fn is_nonce(text: &str) -> bool {
    text.len() == NONCE_LENGTH
        && text
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

fn number(message: &Value, key: &str) -> Option<u32> {
    message[key]
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
}

impl Office {
    fn send(&self, client: ClientId, message: Value) {
        if let Some(client) = self.clients.get(&client) {
            // A closed client is removed with its last event.
            let _ = client.outgoing.send(message);
        }
    }

    async fn receive(&mut self, client: ClientId, frame: &[u8]) {
        let message: Value = serde_json::from_slice(frame).unwrap_or_default();
        match message[key::TYPE].as_str() {
            Some("agents") => self.send(client, self.agents()),
            Some("send") if message["nonce"].as_str().is_some_and(is_nonce) => {
                let answer = self.accept(client, message).await;
                self.send(client, answer);
            }
            // The extension never sends this.
            _ => {
                self.clients.remove(&client);
            }
        }
    }

    fn agents(&self) -> Value {
        let workspaces: Vec<Value> = self
            .host
            .floors()
            .into_iter()
            .map(|floor| {
                json!({
                    "id": floor.id.get() | OFFICE_WORKSPACE,
                    "path": floor.path.to_string_lossy(),
                    "agents": floor.agents,
                })
            })
            .collect();
        json!({key::TYPE: "agents", "app": APP, "workspaces": workspaces})
    }

    /// Take a new comment. The result is its status.
    async fn accept(&mut self, client: ClientId, message: Value) -> Value {
        let nonce = message["nonce"].as_str().unwrap_or_default().to_owned();
        if let Some(known) = self.sends.iter_mut().find(|send| send.nonce == nonce) {
            known.client = client;
            return known.status();
        }
        let refuse = |error| status(&nonce, Delivery::Failed, Some(error));
        let (Some(workspace), Some(agent), true) = (
            number(&message, "workspace"),
            number(&message, "agent").and_then(AgentId::new),
            message["target"].is_object(),
        ) else {
            return refuse(ERROR_INVALID);
        };
        let floor = FloorId::new(workspace ^ OFFICE_WORKSPACE).filter(|id| {
            self.host.floors().iter().any(|floor| {
                floor.id == *id
                    && message["path"].as_str() == Some(floor.path.to_string_lossy().as_ref())
                    && floor.agents.iter().any(|known| known.id == agent)
            })
        });
        let Some(floor) = floor else {
            return refuse(ERROR_AGENT);
        };
        if !self.make_room() {
            return refuse(ERROR_BUSY);
        }
        let capture = match prompt::capture(&message) {
            Capture::None => None,
            Capture::Invalid => return refuse(ERROR_INVALID),
            Capture::Damaged => return refuse(ERROR_CAPTURE),
            Capture::Png(data) => {
                let host = Arc::clone(&self.host);
                let name = format!("browser-{nonce}.png");
                let saved =
                    tokio::task::spawn_blocking(move || host.save_capture(floor, &name, &data))
                        .await;
                match saved {
                    Ok(Ok(path)) => Some(path),
                    _ => return refuse(ERROR_CAPTURE),
                }
            }
        };
        let Some(prompt) = prompt::compose(&message, capture.as_deref()) else {
            return refuse(ERROR_INVALID);
        };
        let comment = Comment {
            nonce: nonce.clone(),
            floor,
            agent,
            client,
            prompt,
            state: Delivery::Waiting,
            error: None,
        };
        let answer = comment.status();
        self.sends.push(comment);
        answer
    }

    /// Forget the oldest comment that ended. The others keep their order.
    fn make_room(&mut self) -> bool {
        if self.sends.len() < SEND_LIMIT {
            return true;
        }
        let ended = self.sends.iter().position(|send| send.state.is_settled());
        ended.map(|i| self.sends.remove(i)).is_some()
    }

    fn deliver(&mut self) {
        // One agent gets its comments one after the other.
        let mut busy: Vec<(FloorId, AgentId)> = Vec::new();
        let mut changes = Vec::new();
        for send in &mut self.sends {
            let target = (send.floor, send.agent);
            if send.state.is_settled() || busy.contains(&target) {
                continue;
            }
            let started = send.state == Delivery::Sending;
            let state = self
                .host
                .deliver(send.floor, send.agent, &send.prompt, started);
            if !state.is_settled() {
                busy.push(target);
            }
            if state == send.state {
                continue;
            }
            send.state = state;
            if state == Delivery::Failed {
                send.error = Some(failure(self.host.as_ref(), send));
            }
            changes.push((send.client, send.status()));
        }
        for (client, message) in changes {
            self.send(client, message);
        }
    }
}

fn failure(host: &dyn ReviewHost, send: &Comment) -> &'static str {
    let floors = host.floors();
    let agent = floors
        .iter()
        .find(|floor| floor.id == send.floor)
        .and_then(|floor| floor.agents.iter().find(|agent| agent.id == send.agent));
    match agent {
        None => ERROR_AGENT,
        Some(agent) if !agent.running => ERROR_STOPPED,
        Some(_) => ERROR_DELIVERY,
    }
}
