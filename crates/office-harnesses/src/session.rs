//! One process of a harness with its protocol.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use office_core::harness::{AgentConfig, ContextUsage};
use office_core::resources::Resources;
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::environment::Environment;
use crate::launch::{self, LaunchError};
use crate::process::{EXIT_CHECK, ErrorOutput, Process};
use crate::protocol::{
    Action, Failure, McpAccess, OpenSession, Protocol, ProtocolOptions, RequestError, SteerId,
};
use crate::usage::Family;

/// A tool that is silent this long during work has failed.
pub const SILENCE_LIMIT: Duration = Duration::from_secs(600);
/// A line above this size is not a sane message, and it must not fill the memory.
pub const LINE_LIMIT: usize = 64 * 1024 * 1024;
const READ_SIZE: usize = 64 * 1024;
/// The process waits when the caller does not read its lines.
const LINE_QUEUE: usize = 64;

#[derive(Clone, Debug)]
pub struct SessionOptions {
    pub config: AgentConfig,
    /// The absolute path of the project.
    pub cwd: PathBuf,
    pub open: OpenSession,
    /// `None` only for a fork.
    pub mcp: Option<McpAccess>,
    pub resources: Resources,
    pub environment: Environment,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum StartError {
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("Cannot start {harness}: {reason}")]
    Process {
        harness: &'static str,
        reason: String,
    },
}

/// Why the lines of a process ended.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum StreamEnd {
    #[error("CLI exited; check the terminal")]
    Exited,
    #[error("CLI message exceeded the input budget")]
    LineTooLong,
    #[error("CLI input closed")]
    InputClosed,
    #[error("{0}")]
    Read(String),
}

/// News from the process. Give it to `Session::receive`.
#[derive(Debug)]
pub enum ProcessEvent {
    /// A line as JSON, or `None` if it is not valid JSON.
    Frame(Option<Value>),
    End(StreamEnd),
}

/// Split the output into lines. The exit of the process ends it, also if a child still has the output open.
async fn read_lines(
    mut output: ChildStdout,
    mut exited: impl FnMut() -> bool,
    events: &mpsc::Sender<ProcessEvent>,
) -> StreamEnd {
    let mut line = Vec::new();
    let mut buffer = vec![0; READ_SIZE];
    loop {
        let count = match tokio::time::timeout(EXIT_CHECK, output.read(&mut buffer)).await {
            Err(_) if exited() => return StreamEnd::Exited,
            Err(_) => continue,
            Ok(Ok(0)) => return StreamEnd::Exited,
            Ok(Ok(count)) => count,
            Ok(Err(error)) => return StreamEnd::Read(error.to_string()),
        };
        let mut rest = &buffer[..count];
        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            line.extend_from_slice(&rest[..end]);
            rest = &rest[end + 1..];
            if !line.is_empty() {
                // A line can be large, so the caller must not parse it while it holds a lock.
                let frame = serde_json::from_slice(&line).ok();
                line.clear();
                // Without a receiver, the session stops soon.
                let _ = events.send(ProcessEvent::Frame(frame)).await;
            }
        }
        if line.len() + rest.len() > LINE_LIMIT {
            return StreamEnd::LineTooLong;
        }
        line.extend_from_slice(rest);
    }
}

/// Write the lines in order. It ends only if the process does not read any more.
async fn write_lines(
    mut input: ChildStdin,
    mut lines: mpsc::UnboundedReceiver<String>,
) -> StreamEnd {
    while let Some(mut line) = lines.recv().await {
        line.push('\n');
        if input.write_all(line.as_bytes()).await.is_err() {
            // An exit also closes the input. Let the reader find it first, because it can still have lines.
            tokio::time::sleep(EXIT_CHECK * 2).await;
            return StreamEnd::InputClosed;
        }
    }
    std::future::pending().await
}

/// The caller owns the state, and the process has its own tasks. No function here waits.
pub struct Session {
    protocol: Protocol,
    /// `None` after a failure.
    lines: Option<mpsc::UnboundedSender<String>>,
    /// Drop it to end the process.
    stop: Option<oneshot::Sender<()>>,
    finished: JoinHandle<()>,
    last_output: Instant,
}

/// A new session, its first actions, and its events.
pub struct Started {
    pub session: Session,
    pub actions: Vec<Action>,
    pub events: mpsc::Receiver<ProcessEvent>,
    /// The processes of the harness.
    pub family: Option<Family>,
}

impl Session {
    /// Start the process and open the session. It must run in a tokio runtime.
    pub fn start(options: SessionOptions) -> Result<Started, StartError> {
        let SessionOptions {
            config,
            cwd,
            open,
            mcp,
            resources,
            environment,
        } = options;
        let harness = config.harness();
        let launch = launch::session(&config, &open, mcp.as_ref(), &resources, &environment)?;
        let failed = |reason: String| StartError::Process {
            harness: harness.id(),
            reason,
        };
        let mut process = Process::start(&launch, &cwd, ErrorOutput::Inherit)
            .map_err(|error| failed(error.to_string()))?;
        let (Some(input), Some(output)) = (process.take_input(), process.take_output()) else {
            return Err(failed("the process has no pipes".to_owned()));
        };
        let family = process.family();
        let (event_sender, events) = mpsc::channel(LINE_QUEUE);
        let (lines, line_receiver) = mpsc::unbounded_channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let finished = tokio::spawn(async move {
            let streams = async {
                let end = tokio::select! {
                    end = read_lines(output, || process.has_exited(), &event_sender) => end,
                    end = write_lines(input, line_receiver) => end,
                };
                // Without a receiver, nobody needs the end.
                let _ = event_sender.send(ProcessEvent::End(end)).await;
            };
            tokio::select! {
                () = streams => {}
                _ = stopped => {}
            }
            process.stop().await;
        });
        let (protocol, actions) = Protocol::start(ProtocolOptions {
            config,
            cwd,
            session: open,
            mcp,
        });
        let mut session = Self {
            protocol,
            lines: Some(lines),
            stop: Some(stop),
            finished,
            last_output: Instant::now(),
        };
        let actions = session.deliver(actions);
        Ok(Started {
            session,
            actions,
            events,
            family,
        })
    }

    /// Send the lines for the tool. The other actions are for the caller, so it never sees the credential.
    fn deliver(&mut self, actions: Vec<Action>) -> Vec<Action> {
        let mut rest = Vec::with_capacity(actions.len());
        for action in actions {
            match action {
                Action::Send(line) => {
                    if let Some(lines) = &self.lines {
                        // A closed channel means that the process ended. The end event follows.
                        let _ = lines.send(line);
                    }
                }
                Action::Failed(failure) => {
                    self.end();
                    rest.push(Action::Failed(failure));
                }
                action => rest.push(action),
            }
        }
        rest
    }

    fn end(&mut self) {
        self.lines = None;
        self.stop = None;
    }

    /// Work on news from the process.
    pub fn receive(&mut self, event: ProcessEvent) -> Vec<Action> {
        if self.lines.is_none() {
            return Vec::new();
        }
        self.last_output = Instant::now();
        match event {
            ProcessEvent::Frame(frame) => {
                let actions = self.protocol.frame(frame.as_ref());
                self.deliver(actions)
            }
            ProcessEvent::End(end) => {
                self.deliver(vec![Action::Failed(Failure::new(end.to_string()))])
            }
        }
    }

    /// Call it at times while the tool has work. A silent tool gives a failure.
    pub fn check_silence(&mut self, now: Instant) -> Option<Action> {
        let silent = now.saturating_duration_since(self.last_output) >= SILENCE_LIMIT;
        if !silent || self.lines.is_none() {
            return None;
        }
        self.deliver(vec![Action::Failed(Failure::new(
            "Timed out waiting for the CLI",
        ))])
        .pop()
    }

    fn requested(&mut self, actions: Vec<Action>) -> Vec<Action> {
        self.last_output = Instant::now();
        self.deliver(actions)
    }

    pub fn is_idle(&self) -> bool {
        self.protocol.is_idle()
    }

    pub fn prompt(&mut self, text: &str) -> Result<Vec<Action>, RequestError> {
        let actions = self.protocol.prompt(text)?;
        Ok(self.requested(actions))
    }

    pub fn can_steer(&self) -> bool {
        self.protocol.can_steer()
    }

    pub fn steer(&mut self, text: &str) -> Result<SteerId, RequestError> {
        let (id, actions) = self.protocol.steer(text)?;
        self.requested(actions);
        Ok(id)
    }

    pub fn cancel(&mut self) -> Result<Vec<Action>, RequestError> {
        let actions = self.protocol.cancel()?;
        Ok(self.requested(actions))
    }

    pub fn can_compact(&self) -> bool {
        self.protocol.can_compact()
    }

    pub fn compact(
        &mut self,
        instructions: Option<&str>,
        usage: ContextUsage,
    ) -> Result<Vec<Action>, RequestError> {
        let actions = self.protocol.compact(instructions, usage)?;
        Ok(self.requested(actions))
    }

    /// End the process: a request, then a kill after 300 ms. The result ends when the process is gone.
    pub fn stop(mut self) -> JoinHandle<()> {
        self.end();
        self.finished
    }

    pub(crate) fn fork_file(&self) -> Option<&str> {
        self.protocol.fork_file()
    }
}
