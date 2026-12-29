//! The side of the app: it makes a ticket from each comment of the extension and from each report of a game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use office_core::api::DictationEvent;
use office_core::ids::{FileId, FloorId, TicketId, TodoId};
use office_core::printer::NewFile;
use office_core::state::{Folders, StateLock};
use office_core::ticket::{TicketForm, TicketOrigin, TicketSource};
use office_core::todo::TodoFields;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::batch::Batch;
use super::comment;
use super::install::BrowserFolders;
use super::push::{self, Action, Push, TodoFiles};
use super::{
    ADDRESS_FILE, Address, FRAME_MAX, HELLO, HELLO_MAX, LOCK_FILE, TOKEN_LENGTH, key, read_frame,
    state_folder, write_payload,
};

const CLIENT_LIMIT: usize = 8;
const CLAIM_INTERVAL: Duration = Duration::from_secs(2);
const HELLO_TIME: Duration = Duration::from_secs(5);
const NONCE_LENGTH: usize = 36;

const ISSUE_OTHER_APP: &str = "Another app has browser review.";
const ISSUE_UNAVAILABLE: &str = "Browser review is not available.";
pub const ERROR_INVALID: &str = "The app rejected the request.";
const ERROR_OUTDATED: &str =
    "This extension does not fit the app. Reload the extension in the browser.";
const ERROR_FLOOR: &str = "The office of this tab is not open. Open it, or choose another office.";

/// The types of the messages.
mod kind {
    pub const FLOORS: &str = "floors.list";
    pub const SEND: &str = "browser.send";
    pub const BATCH: &str = "browser.batch";
    pub const FILE: &str = "ticket.file";
    pub const STATUS: &str = "status";
    /// A game starts the microphone. The texts and the end have the same type.
    pub const VOICE: &str = "voice";
    pub const VOICE_START: &str = "voice.start";
    pub const VOICE_STOP: &str = "voice.stop";
}

/// The result of a comment or a report.
mod result {
    pub const CREATED: &str = "created";
    pub const FAILED: &str = "failed";
}

/// An office that the extension can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFloor {
    pub id: FloorId,
    pub path: PathBuf,
}

/// The live floors, as the bridge sees them. The bridge calls the functions with files on threads that can wait.
pub trait ReviewHost: Send + Sync {
    fn floors(&self) -> Vec<ReviewFloor>;
    /// Make a ticket, and wait until it is on the disk. The same comment or report gives the same ticket again.
    fn create_ticket(
        &self,
        floor: FloorId,
        form: TicketForm,
        source: TicketSource,
        origin: TicketOrigin,
    ) -> Result<TicketId, String>;
    fn push_todo(
        &self,
        floor: FloorId,
        nonce: String,
        fields: TodoFields,
        parent: Option<TodoId>,
        files: TodoFiles,
    ) -> Result<TodoId, String>;
    fn push_file(
        &self,
        floor: FloorId,
        nonce: String,
        file: NewFile,
        source: String,
        keep: bool,
    ) -> Result<FileId, String>;
    fn action(&self, floor: FloorId, action: Action) -> Result<Value, String>;
    fn settings(&self, action: push::Control) -> Result<Value, String>;
    /// Start the microphone with the settings of the user. The channel closes after the last text.
    fn start_speech(&self) -> Result<Speech, String>;
}

/// A recording for a game. It ends early when `recording` goes away.
pub struct Speech {
    pub recording: Box<dyn Recording>,
    pub events: mpsc::UnboundedReceiver<DictationEvent>,
}

pub trait Recording: Send {
    /// End the recording. The rest of the text still comes.
    fn stop(&self);
}

pub struct BridgeOptions {
    pub folders: Folders,
    /// `None`: the user has no folder for the files. Only games can then make tickets.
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
    /// Another Office sees from it that this app has the connection.
    _lock: StateLock,
}

fn new_token() -> Result<String, String> {
    let mut bytes = [0; TOKEN_LENGTH / 2];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// `None` if another Office has the connection.
async fn claim(options: &BridgeOptions) -> Result<Option<Claim>, String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let folder = state_folder(&options.folders).map_err(|error| text(&error))?;
    let Some(lock) = folder.try_lock(LOCK_FILE).map_err(|error| text(&error))? else {
        return Ok(None);
    };
    // The app with the connection registers its files. The other Office can be gone later.
    if let Some(browsers) = options.browsers.clone() {
        let install = tokio::task::spawn_blocking(move || browsers.install());
        for problem in install.await.map_err(|error| text(&error))? {
            (options.notify)(problem);
        }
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
    let claim = loop {
        match claim(&options).await {
            Ok(Some(claim)) => break claim,
            Ok(None) => tokio::time::sleep(CLAIM_INTERVAL).await,
            Err(error) => {
                (options.notify)(format!("Could not start browser review: {error}"));
                return report(Some(ISSUE_UNAVAILABLE));
            }
        }
    };
    report(options.browsers.is_none().then_some(ISSUE_UNAVAILABLE));
    let (sender, mut events) = mpsc::channel(CLIENT_LIMIT);
    let mut office = Office {
        host: options.host,
        clients: HashMap::new(),
        events: sender.clone(),
    };
    let token: Arc<str> = claim.token.into();
    let mut last_client = 0;
    loop {
        tokio::select! {
            connection = claim.listener.accept() => {
                if let Ok((stream, _)) = connection && office.clients.len() < CLIENT_LIMIT {
                    last_client += 1;
                    let (outgoing, messages) = mpsc::unbounded_channel();
                    let task = serve(stream, Arc::clone(&token), last_client, sender.clone(), messages);
                    office.clients.insert(last_client, Client {
                        outgoing,
                        submission: None,
                        voice: None,
                        task: tokio::spawn(task),
                    });
                }
            }
            // This task keeps one sender, so the channel stays open.
            Some((client, event)) = events.recv() => match event {
                ClientEvent::Frame(frame) => office.receive(client, &frame),
                ClientEvent::SpeechStarted(result) => office.speech_started(client, result),
                ClientEvent::SpeechFinished => {
                    if let Some(client) = office.clients.get_mut(&client) {
                        client.voice = None;
                        let _ = client.outgoing.send(json!({key::TYPE: kind::VOICE}));
                    }
                }
                ClientEvent::Closed => {
                    office.clients.remove(&client);
                }
            },
        }
    }
}

type ClientId = u64;
type ClientEvents = mpsc::Sender<(ClientId, ClientEvent)>;

enum ClientEvent {
    Frame(Vec<u8>),
    SpeechStarted(Result<Speech, String>),
    SpeechFinished,
    Closed,
}

enum Voice {
    Starting { stop_requested: bool },
    Recording(Box<dyn Recording>),
}

struct Client {
    outgoing: mpsc::UnboundedSender<Value>,
    /// The submission whose files arrive now.
    submission: Option<Submission>,
    /// One for each connection. The game closes the connection to cancel.
    voice: Option<Voice>,
    task: JoinHandle<()>,
}

enum Submission {
    Browser(Batch),
    Push(Push),
}

impl Submission {
    fn nonce(&self) -> &str {
        match self {
            Self::Browser(batch) => &batch.page.nonce,
            Self::Push(push) => &push.nonce,
        }
    }

    fn add(&mut self, message: &Value) -> Result<(), String> {
        match self {
            Self::Browser(batch) => batch.add(message),
            Self::Push(push) => push.add(message),
        }
    }

    fn is_complete(&self) -> bool {
        match self {
            Self::Browser(batch) => batch.is_complete(),
            Self::Push(push) => push.is_complete(),
        }
    }

    fn accept(self, host: &dyn ReviewHost, nonce: &str) -> Value {
        match self {
            Self::Push(push) => push.accept(host),
            Self::Browser(batch) => status(
                nonce,
                accept_browser(host, batch.floor, &batch.path, batch.form, batch.page),
            ),
        }
    }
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
    events: ClientEvents,
    mut messages: mpsc::UnboundedReceiver<Value>,
) {
    let (mut input, mut output) = stream.into_split();
    let read = async {
        let first = tokio::time::timeout(HELLO_TIME, read_frame(&mut input, HELLO_MAX)).await;
        if !matches!(first, Ok(Ok(Some(frame))) if is_hello(&frame, &token)) {
            return;
        }
        while let Ok(Some(frame)) = read_frame(&mut input, FRAME_MAX).await {
            if events
                .send((client, ClientEvent::Frame(frame)))
                .await
                .is_err()
            {
                return;
            }
        }
    };
    let write = async {
        while let Some(message) = messages.recv().await {
            let text = message.to_string();
            let text = if text.len() > FRAME_MAX {
                oversized_reply(&message).to_string()
            } else {
                text
            };
            if write_payload(&mut output, &text).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = read => {}
        () = write => {}
    }
    let _ = events.send((client, ClientEvent::Closed)).await;
}

fn oversized_reply(message: &Value) -> Value {
    let error = "The response exceeds the 12 MiB bridge frame limit.";
    if message[key::TYPE] != kind::STATUS {
        return json!({key::TYPE: key::ERROR, key::ERROR: error});
    }
    let mut reply = json!({key::TYPE: kind::STATUS, "status": result::FAILED, key::ERROR: error});
    if let Some(nonce) = message.get("nonce") {
        reply["nonce"] = nonce.clone();
    }
    reply
}

struct Office {
    host: Arc<dyn ReviewHost>,
    clients: HashMap<ClientId, Client>,
    events: ClientEvents,
}

fn is_nonce(text: &str) -> bool {
    text.len() == NONCE_LENGTH
        && text.bytes().enumerate().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == b'-',
            _ => matches!(c, b'0'..=b'9' | b'a'..=b'f'),
        })
}

impl Office {
    fn receive(&mut self, id: ClientId, frame: &[u8]) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        let outgoing = client.outgoing.clone();
        let message: Value = serde_json::from_slice(frame).unwrap_or_default();
        let supplied = message["nonce"].as_str();
        let nonce = supplied.filter(|nonce| is_nonce(nonce));
        let answer = match (message[key::TYPE].as_str(), nonce) {
            (Some(kind::FLOORS), _) => floors(self.host.as_ref()),
            (Some(action), valid)
                if push::is_action(action)
                    && (message.get("nonce").is_none() || valid.is_some()) =>
            {
                let host = Arc::clone(&self.host);
                let action = action.to_owned();
                let nonce = valid.map(str::to_owned);
                tokio::task::spawn_blocking(move || {
                    let result =
                        push::accept_action(host.as_ref(), &action, nonce.as_deref(), &message);
                    let _ = outgoing.send(result);
                });
                return;
            }
            (Some(action), _) if push::is_action(action) => status(
                supplied
                    .filter(|nonce| nonce.len() <= NONCE_LENGTH)
                    .unwrap_or_default(),
                Err(ERROR_INVALID.to_owned()),
            ),
            (Some(kind::SEND), Some(nonce)) => {
                let (host, nonce) = (Arc::clone(&self.host), nonce.to_owned());
                // It waits for the disk. The other clients do not wait with it.
                tokio::task::spawn_blocking(move || {
                    let created = accept(host.as_ref(), &nonce, &message);
                    // The tab can be closed already. The ticket stays.
                    let _ = outgoing.send(status(&nonce, created));
                });
                return;
            }
            (
                Some(kind @ (kind::BATCH | kind::FILE | push::TICKET | push::TODO | push::FILE)),
                Some(nonce),
            ) => {
                let submission = if kind != kind::FILE {
                    if client.submission.is_some() {
                        // A repeated header invalidates that submission. Keep a different report.
                        let _ = client
                            .submission
                            .take_if(|pending| pending.nonce() == nonce);
                        Err(ERROR_INVALID.to_owned())
                    } else if kind == kind::BATCH {
                        Batch::read(nonce, &message).map(Submission::Browser)
                    } else {
                        Push::read(kind, nonce, &message).map(Submission::Push)
                    }
                } else if let Some(mut pending) = client
                    .submission
                    .take_if(|pending| pending.nonce() == nonce)
                {
                    pending.add(&message).map(|()| pending)
                } else {
                    Err(ERROR_INVALID.to_owned())
                };
                match submission {
                    Ok(submission) if submission.is_complete() => {
                        let (host, nonce) = (Arc::clone(&self.host), nonce.to_owned());
                        tokio::task::spawn_blocking(move || {
                            let _ = outgoing.send(submission.accept(host.as_ref(), &nonce));
                        });
                        return;
                    }
                    Ok(submission) => {
                        client.submission = Some(submission);
                        return;
                    }
                    Err(error) => status(nonce, Err(error)),
                }
            }
            (Some(kind::VOICE_START), _) if client.voice.is_none() => {
                client.voice = Some(Voice::Starting {
                    stop_requested: false,
                });
                let host = Arc::clone(&self.host);
                let events = self.events.clone();
                tokio::task::spawn_blocking(move || {
                    let result = host.start_speech();
                    let _ = events.blocking_send((id, ClientEvent::SpeechStarted(result)));
                });
                return;
            }
            (Some(kind::VOICE_START), _) => {
                json!({key::TYPE: kind::VOICE, key::ERROR: "A recording is already in progress."})
            }
            (Some(kind::VOICE_STOP), _) => {
                match &mut client.voice {
                    Some(Voice::Starting { stop_requested }) => *stop_requested = true,
                    Some(Voice::Recording(recording)) => recording.stop(),
                    None => {}
                }
                return;
            }
            (Some(kind::BATCH | kind::FILE | push::TICKET | push::TODO | push::FILE), _) => {
                let Some(nonce) = supplied.filter(|nonce| nonce.len() <= NONCE_LENGTH) else {
                    self.clients.remove(&id);
                    return;
                };
                status(nonce, Err(ERROR_INVALID.to_owned()))
            }
            (Some(kind::SEND) | None, _) => {
                self.clients.remove(&id);
                return;
            }
            // For example the extension of an earlier version.
            (Some(_), _) => json!({key::TYPE: key::ERROR, key::ERROR: ERROR_OUTDATED}),
        };
        // A closed client is removed with its last event.
        let _ = outgoing.send(answer);
    }

    fn speech_started(&mut self, id: ClientId, result: Result<Speech, String>) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        let Some(Voice::Starting { stop_requested }) = client.voice.take() else {
            return;
        };
        match result {
            Ok(Speech { recording, events }) => {
                if stop_requested {
                    recording.stop();
                }
                client.voice = Some(Voice::Recording(recording));
                tokio::spawn(send_speech(
                    events,
                    client.outgoing.clone(),
                    self.events.clone(),
                    id,
                ));
            }
            Err(error) => {
                let _ = client
                    .outgoing
                    .send(json!({key::TYPE: kind::VOICE, key::ERROR: error}));
            }
        }
    }
}

/// The last message has no text and no error.
async fn send_speech(
    mut events: mpsc::UnboundedReceiver<DictationEvent>,
    outgoing: mpsc::UnboundedSender<Value>,
    bridge_events: ClientEvents,
    id: ClientId,
) {
    while let Some(event) = events.recv().await {
        let (key, text) = match event {
            DictationEvent::Text(text) => ("text", text),
            DictationEvent::Error(error) => (key::ERROR, error),
        };
        let _ = outgoing.send(json!({key::TYPE: kind::VOICE, key: text}));
    }
    let _ = bridge_events.send((id, ClientEvent::SpeechFinished)).await;
}

fn floors(host: &dyn ReviewHost) -> Value {
    let floors: Vec<Value> = host
        .floors()
        .into_iter()
        .map(|floor| {
            json!({
                "id": floor.id,
                "path": floor.path.to_string_lossy(),
                "name": office_name(&floor.path),
            })
        })
        .collect();
    json!({key::TYPE: kind::FLOORS, "floors": floors})
}

/// The name of an office is the last folder of its path.
pub(super) fn office_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

struct Created {
    ticket: TicketId,
    office: String,
}

fn status(nonce: &str, created: Result<Created, String>) -> Value {
    let mut message = json!({key::TYPE: kind::STATUS, "nonce": nonce});
    match created {
        Ok(created) => {
            message["status"] = json!(result::CREATED);
            message["ticket"] = json!(created.ticket);
            message["office"] = json!(created.office);
        }
        Err(error) => {
            message["status"] = json!(result::FAILED);
            message[key::ERROR] = json!(error);
        }
    }
    message
}

fn accept(host: &dyn ReviewHost, nonce: &str, message: &Value) -> Result<Created, String> {
    let (form, page) = comment::read(nonce, message)?;
    let (Some(id), Some(path)) = (message["floor"].as_u64(), message["path"].as_str()) else {
        return Err(ERROR_INVALID.to_owned());
    };
    accept_browser(host, id, path, form, page)
}

fn accept_browser(
    host: &dyn ReviewHost,
    id: u64,
    path: &str,
    form: TicketForm,
    page: office_core::ticket::BrowserPage,
) -> Result<Created, String> {
    // Another project can have the number after a restart of the app.
    let floor = host
        .floors()
        .into_iter()
        .find(|floor| u64::from(floor.id.get()) == id && floor.path.to_string_lossy() == path)
        .ok_or(ERROR_FLOOR)?;
    let ticket = host.create_ticket(
        floor.id,
        form,
        TicketSource::browser(page),
        TicketOrigin::Browser,
    )?;
    Ok(Created {
        ticket,
        office: office_name(&floor.path),
    })
}
