//! Fake command line tools in a private folder. No test can start a real tool, because `PATH` has only fakes.

#![allow(dead_code, reason = "each test file uses a part of this module")]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use office_core::credential::Credential;
use office_core::harness::{AgentConfig, Harness, Thinking};
use office_core::resources::Resources;
use office_core::session::SessionId;
use office_harnesses::environment::Environment;
use office_harnesses::protocol::{Action, McpAccess, OpenSession, TurnEnd, TurnNote};
use office_harnesses::session::{ProcessEvent, Session, SessionOptions, StartError, Started};
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::mpsc;

/// A test that waits longer has failed.
pub const LIMIT: Duration = Duration::from_secs(10);

pub struct Fakes {
    pub folder: TempDir,
    pub environment: Environment,
}

impl Fakes {
    /// An empty `bin` folder is the only entry of `PATH`.
    pub fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["bin", "state", "project"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        let mut environment = Environment::default();
        environment.set("PATH", folder.path().join("bin"));
        environment.set("HOME", folder.path());
        environment.set("FAKE_STATE", folder.path().join("state"));
        Self {
            folder,
            environment,
        }
    }

    /// Install a Python script as a tool.
    pub fn install(&self, name: &str, script: &str) {
        let python = Environment::inherit()
            .find_program("python3")
            .expect("the tests need python3 on PATH");
        self.install_file(name, &format!("#!{}\n{script}", python.display()));
    }

    /// Another test can fork while this process has the file open for writing, and then the start of the file
    /// fails with ETXTBSY. So a child process writes the file.
    pub fn install_file(&self, name: &str, text: &str) {
        let mut writer = Command::new(Environment::inherit().find_program("sh").unwrap())
            .args(["-c", "cat > \"$1\" && chmod 700 \"$1\"", "sh"])
            .arg(self.folder.path().join("bin").join(name))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        assert!(writer.wait().unwrap().success());
    }

    pub fn all() -> Self {
        let fakes = Self::empty();
        for harness in Harness::ALL {
            fakes.install(harness.id(), include_str!("../fixtures/fake_cli.py"));
        }
        fakes
    }

    pub fn with_mode(mode: &str) -> Self {
        let mut fakes = Self::all();
        fakes.environment.set("FAKE_MODE", mode);
        fakes
    }

    pub fn state(&self) -> PathBuf {
        self.folder.path().join("state")
    }

    pub fn project(&self) -> PathBuf {
        self.folder.path().join("project")
    }

    /// The JSON lines that a fake recorded.
    pub fn records(&self, harness: Harness, kind: &str) -> Vec<Value> {
        let text = fs::read_to_string(self.state().join(format!("{}.{kind}", harness.id())))
            .unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub fn options(&self, harness: Harness, open: OpenSession) -> SessionOptions {
        let mcp = (!open.is_fork()).then(|| McpAccess {
            url: "http://127.0.0.1:9/mcp".to_owned(),
            credential: Credential::issue().unwrap(),
        });
        SessionOptions {
            config: config(harness, harness.levels()[1]),
            cwd: self.project(),
            open,
            mcp,
            resources: resources(),
            environment: self.environment.clone(),
        }
    }

    pub fn start(&self, harness: Harness, open: OpenSession) -> Result<Chat, StartError> {
        Chat::start(self.options(harness, open))
    }

    /// Open a new session and wait until it is ready.
    pub async fn open(&self, harness: Harness) -> Chat {
        let mut chat = self
            .start(harness, OpenSession::new(harness).unwrap())
            .unwrap();
        chat.until(|action| *action == Action::Ready).await;
        chat
    }
}

pub fn resources() -> Resources {
    Resources::at(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))).unwrap()
}

pub fn config(harness: Harness, thinking: Thinking) -> AgentConfig {
    let model = if harness == Harness::Pi {
        "local/fake-model"
    } else {
        "fake-model"
    };
    AgentConfig::new(harness, model, thinking).unwrap()
}

/// A session and all its actions.
pub struct Chat {
    pub session: Session,
    pub events: mpsc::Receiver<ProcessEvent>,
    pub credential: Option<Credential>,
    pub actions: Vec<Action>,
}

impl Chat {
    pub fn start(options: SessionOptions) -> Result<Self, StartError> {
        let credential = options.mcp.as_ref().map(|mcp| mcp.credential.clone());
        let Started {
            session,
            actions,
            events,
            family: _,
        } = Session::start(options)?;
        Ok(Self {
            session,
            events,
            credential,
            actions,
        })
    }

    /// Wait for an action. The result has it and all earlier actions since the last call.
    pub async fn until(&mut self, found: impl Fn(&Action) -> bool) -> Vec<Action> {
        let wait = async {
            loop {
                if let Some(end) = self.actions.iter().position(&found) {
                    return self.actions.drain(..=end).collect();
                }
                let event = self.events.recv().await.expect("the events ended");
                let actions = self.session.receive(event);
                self.actions.extend(actions);
            }
        };
        match tokio::time::timeout(LIMIT, wait).await {
            Ok(actions) => actions,
            Err(_) => panic!("no such action: {:#?}", self.actions),
        }
    }

    pub async fn end_of_turn(&mut self) -> (Vec<Action>, TurnEnd) {
        let mut actions = self
            .until(|action| matches!(action, Action::TurnEnded(_) | Action::Failed(_)))
            .await;
        match actions.pop() {
            Some(Action::TurnEnded(end)) => (actions, end),
            last => panic!("the session failed: {last:?} after {actions:#?}"),
        }
    }

    /// Run a complete turn.
    pub async fn turn(&mut self, prompt: &str) -> Vec<Action> {
        let first = self.session.prompt(prompt).unwrap();
        self.actions.extend(first);
        let (actions, end) = self.end_of_turn().await;
        assert_eq!(end, TurnEnd::Completed(TurnNote::Normal), "{actions:#?}");
        actions
    }

    pub async fn failure(&mut self) -> String {
        match self
            .until(|action| matches!(action, Action::Failed(_)))
            .await
            .pop()
        {
            Some(Action::Failed(failure)) => failure.message,
            _ => unreachable!(),
        }
    }

    /// Start the prompt `wait`, and wait for its tool call.
    pub async fn hold(&mut self) {
        let first = self.session.prompt("wait").unwrap();
        self.actions.extend(first);
        self.until(|action| matches!(action, Action::Tool(_))).await;
    }
}

/// The messages of a list of actions, with their parts joined.
pub fn messages(actions: &[Action]) -> Vec<String> {
    let mut messages: Vec<String> = Vec::new();
    let mut open = false;
    for action in actions {
        match action {
            Action::Text { text, append: true } if open => {
                messages.last_mut().unwrap().push_str(text)
            }
            Action::Text { text, .. } => {
                messages.push(text.clone());
                open = true;
            }
            Action::Tool(_) => open = false,
            _ => {}
        }
    }
    messages
}

pub fn session_id(actions: &[Action]) -> Option<SessionId> {
    actions.iter().find_map(|action| match action {
        Action::Session(id) => Some(id.clone()),
        _ => None,
    })
}

/// Wait until each process of this list ended.
pub async fn assert_ended(pids: &str) {
    // A zombie of the init process also ended.
    let ended = |pid: &str| match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .unwrap()
            .trim_start()
            .starts_with(['Z', 'X']),
        Err(_) => true,
    };
    until(|| pids.split_whitespace().all(ended)).await;
}

pub async fn until(done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LIMIT, wait)
        .await
        .expect("this must be true before the time limit");
}
