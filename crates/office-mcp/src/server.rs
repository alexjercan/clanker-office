//! The MCP server of one floor. It listens on a random port of this computer.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use office_core::host::FloorHost;
use office_machines::Machines;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

use crate::http::{Connection, Kind, PATH, Refusal, Status};
use crate::rpc::{Answer, Floor, TOOLS_CHANGED};

/// Requests at the same time. More clients wait.
const CONNECTION_LIMIT: usize = 32;
/// Clients that listen for a change of the tools at the same time.
const LISTENER_LIMIT: usize = 32;
/// How often to look for the end of the session of a listening client.
const SESSION_CHECK: Duration = Duration::from_secs(1);
/// The wait after the system refused a new connection.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// The port is open from `bind` on, so an agent can start before `serve`.
pub struct Server {
    listener: TcpListener,
    address: String,
}

struct Shared {
    floor: Floor,
    address: String,
    listeners: Semaphore,
}

impl Server {
    /// It must run in a tokio runtime.
    pub async fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?.to_string();
        Ok(Self { listener, address })
    }

    /// The address for the agents.
    pub fn url(&self) -> String {
        format!("http://{}{PATH}", self.address)
    }

    /// Answer requests until the future is dropped. Then the port and all connections close.
    pub async fn serve(self, host: Arc<dyn FloorHost>, machines: Arc<Machines>) {
        let shared = Arc::new(Shared {
            floor: Floor { host, machines },
            address: self.address,
            listeners: Semaphore::new(LISTENER_LIMIT),
        });
        let slots = Arc::new(Semaphore::new(CONNECTION_LIMIT));
        let mut connections = JoinSet::new();
        loop {
            // The semaphore is never closed.
            let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
                return;
            };
            let stream = loop {
                tokio::select! {
                    stream = self.listener.accept() => match stream {
                        Ok((stream, _)) => break stream,
                        Err(_) => tokio::time::sleep(ACCEPT_PAUSE).await,
                    },
                    // Release the memory of connections that ended.
                    Some(_) = connections.join_next() => {}
                }
            };
            let shared = Arc::clone(&shared);
            connections.spawn(async move {
                if let Some((client, authorization)) = shared.request(stream).await {
                    // A listening client stays for a long time, so it gives its slot back.
                    drop(slot);
                    shared.listen(client, &authorization).await;
                }
            });
        }
    }
}

impl Shared {
    /// Answer one request. The result is a client that listens for messages.
    async fn request(&self, stream: TcpStream) -> Option<(Connection, String)> {
        let mut client = Connection::new(stream);
        let answer = match self.read(&mut client).await {
            Ok(Request::Answer(answer)) => answer,
            Ok(Request::Listen(authorization)) => return Some((client, authorization)),
            Err(Refusal::Status(status)) => Answer { status, body: None },
            Err(Refusal::Closed) => return None,
        };
        // After an error the client is gone. Nobody needs the answer.
        let _ = client.answer(answer.status, answer.body).await;
        None
    }

    async fn read(&self, client: &mut Connection) -> Result<Request, Refusal> {
        let head = client.head(&self.address).await?;
        let agent = self
            .floor
            .host
            .authenticate(&head.authorization)
            .ok_or(Status::Unauthorized)?;
        match head.kind {
            Kind::Events => Ok(Request::Listen(head.authorization)),
            Kind::Post(length) => {
                let body = client.body(length).await?;
                Ok(Request::Answer(self.floor.answer(agent, &body).await))
            }
        }
    }

    /// Send a message after each change of the tools, until the client or its session ends.
    async fn listen(&self, mut client: Connection, authorization: &str) {
        let Ok(_slot) = self.listeners.try_acquire() else {
            let _ = client.answer(Status::MethodNotAllowed, None).await;
            return;
        };
        let mut changes: watch::Receiver<u64> = self.floor.machines.tools_changed();
        changes.mark_unchanged();
        if client.start_events().await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                () = client.closed() => return,
                changed = changes.changed() => {
                    if changed.is_err() || client.event(TOOLS_CHANGED).await.is_err() {
                        return;
                    }
                }
                () = tokio::time::sleep(SESSION_CHECK) => {}
            }
            if self.floor.host.authenticate(authorization).is_none() {
                return;
            }
        }
    }
}

enum Request {
    Answer(Answer),
    /// The value has the `Authorization` header.
    Listen(String),
}
