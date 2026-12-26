//! The side of the app: it makes a ticket from each comment of the extension.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use office_core::ids::{FloorId, TicketId};
use office_core::state::{Folders, StateLock};
use office_core::ticket::{BrowserPage, TicketForm};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::comment;
use super::install::BrowserFolders;
use super::{
    ADDRESS_FILE, Address, FRAME_MAX, HELLO, HELLO_MAX, LOCK_FILE, TOKEN_LENGTH, key, read_frame,
    state_folder, write_frame,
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
    pub const FLOORS: &str = "floors";
    pub const SEND: &str = "send";
    pub const STATUS: &str = "status";
}

/// The result of a comment.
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
    /// Make a ticket, and wait until it is on the disk. The same comment gives the same ticket again.
    fn create_ticket(
        &self,
        floor: FloorId,
        form: TicketForm,
        page: BrowserPage,
    ) -> Result<TicketId, String>;
}

pub struct BridgeOptions {
    pub folders: Folders,
    /// `None`: browser review is off, or the user has no folder for the files.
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
async fn claim(
    options: &BridgeOptions,
    browsers: &BrowserFolders,
) -> Result<Option<Claim>, String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let folder = state_folder(&options.folders).map_err(|error| text(&error))?;
    let Some(lock) = folder.try_lock(LOCK_FILE).map_err(|error| text(&error))? else {
        return Ok(None);
    };
    // The app with the connection registers its files. The other Office can be gone later.
    let browsers = browsers.clone();
    let install = tokio::task::spawn_blocking(move || browsers.install());
    for problem in install.await.map_err(|error| text(&error))? {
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
    };
    let (sender, mut events) = mpsc::channel(CLIENT_LIMIT);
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
                        task: tokio::spawn(task),
                    });
                }
            }
            // This task keeps one sender, so the channel stays open.
            Some((client, frame)) = events.recv() => match frame {
                Some(frame) => office.receive(client, &frame),
                None => {
                    office.clients.remove(&client);
                }
            },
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

struct Office {
    host: Arc<dyn ReviewHost>,
    clients: HashMap<ClientId, Client>,
}

fn is_nonce(text: &str) -> bool {
    text.len() == NONCE_LENGTH
        && text
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

impl Office {
    fn receive(&mut self, id: ClientId, frame: &[u8]) {
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let outgoing = client.outgoing.clone();
        let message: Value = serde_json::from_slice(frame).unwrap_or_default();
        let nonce = message["nonce"].as_str().filter(|nonce| is_nonce(nonce));
        let answer = match (message[key::TYPE].as_str(), nonce) {
            (Some(kind::FLOORS), _) => floors(self.host.as_ref()),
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
            // The extension never sends this.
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
fn office_name(path: &Path) -> String {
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
    // Another project can have the number after a restart of the app.
    let floor = host
        .floors()
        .into_iter()
        .find(|floor| u64::from(floor.id.get()) == id && floor.path.to_string_lossy() == path)
        .ok_or(ERROR_FLOOR)?;
    let ticket = host.create_ticket(floor.id, form, page)?;
    Ok(Created {
        ticket,
        office: office_name(&floor.path),
    })
}
