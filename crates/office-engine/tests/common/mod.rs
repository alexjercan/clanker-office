//! An office in a private folder, with fakes for the five harnesses. No test can start a real tool.

#![allow(dead_code, reason = "each test file uses a part of this module")]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use office_core::agent::{AgentState, Avatar, ProcessState};
use office_core::api::{
    AgentForm, AgentView, Command, FloorApi, FloorView, OfficeApi, OpenAnswer, OpenId, OpenState,
    Outcome, TicketChange,
};
use office_core::harness::{AgentConfig, Harness};
use office_core::ids::{AgentId, FloorId, TicketId, TodoId};
use office_core::printer::FILES_FOLDER;
use office_core::resources::Resources;
use office_core::state::{Folders, StateFolder};
use office_core::ticket::{TicketForm, TicketHandler, TicketStatus, TicketView};
use office_core::todo::{TodoChange, TodoFields, TodoStatus};
use office_core::transcript::{Record, RecordBody, TICKET_RECEIVED, ToolState};
use office_engine::{Office, OfficeOptions};
use office_harnesses::environment::Environment;
use office_mcp::browser::install::BrowserFolders;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Runtime;

/// A test that waits longer has failed.
pub const LIMIT: Duration = Duration::from_secs(20);
/// No agent sleeps during a normal test.
pub const NO_SLEEP: Duration = Duration::from_secs(600);

/// The settings of the user for Git, in the home folder.
const GIT_SETTINGS: &str = ".gitconfig";

const FAKE: &str = concat!(
    include_str!("../fixtures/fake_accounts.py"),
    include_str!("../../../office-harnesses/tests/fixtures/fake_cli.py")
);

pub fn until<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + LIMIT;
    loop {
        if let Some(value) = found() {
            return value;
        }
        assert!(Instant::now() < end, "not in time: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub struct World {
    office: Option<Office>,
    pub runtime: Runtime,
    pub environment: Environment,
    pub idle_sleep: Duration,
    /// Browser review is off in most tests.
    pub browsers: Option<BrowserFolders>,
    pub settings: Option<Arc<office_engine::Settings>>,
    pub folder: TempDir,
}

impl World {
    pub fn new() -> Self {
        Self::with_sleep(NO_SLEEP)
    }

    pub fn with_sleep(idle_sleep: Duration) -> Self {
        Self::with_options(idle_sleep, false)
    }

    pub fn with_settings() -> Self {
        Self::with_options(NO_SLEEP, true)
    }

    fn with_options(idle_sleep: Duration, settings: bool) -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["bin", "fake", "project", "tmp"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        let environment = environment(folder.path());
        let mut world = Self {
            office: None,
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
            environment,
            idle_sleep,
            browsers: None,
            settings: None,
            folder,
        };
        let python = Environment::inherit().find_program("python3").unwrap();
        for harness in Harness::ALL {
            world.install(harness.id(), &format!("#!{}\n{FAKE}", python.display()));
        }
        for tool in ["sh", "sleep", "python3"] {
            world.link(tool);
        }
        if settings {
            world.settings = Some(Arc::new(
                office_engine::Settings::start(
                    world.folders(),
                    resources(),
                    world.environment.clone(),
                    world.runtime.handle().clone(),
                )
                .unwrap(),
            ));
        }
        world.start();
        world
    }

    /// A child process writes the file, because another test can fork while a writer has it open.
    pub fn install(&self, name: &str, text: &str) {
        let mut writer = Process::new(Environment::inherit().find_program("sh").unwrap())
            .args(["-c", "cat > \"$1\" && chmod 700 \"$1\"", "sh"])
            .arg(self.path("bin").join(name))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = writer.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        assert!(writer.wait().unwrap().success());
    }

    pub fn link(&self, tool: &str) {
        let program = Environment::inherit().find_program(tool).unwrap();
        std::os::unix::fs::symlink(program, self.path("bin").join(tool)).unwrap();
    }

    /// Run Git with the settings of `repository`.
    pub fn git(&self, folder: &Path, arguments: &[&str]) -> String {
        let output = Process::new("git")
            .args(arguments)
            .current_dir(folder)
            .env("GIT_CONFIG_GLOBAL", self.path(GIT_SETTINGS))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{arguments:?}: {text}{output:?}");
        text.trim_end().to_owned()
    }

    pub fn commit(&self, folder: &Path, title: &str) {
        self.git(folder, &["add", "-A"]);
        self.git(folder, &["commit", "-q", "-m", title]);
    }

    /// Make the project a repository with one commit. `home` is the home folder of the office.
    pub fn repository(&self, home: &Path) {
        self.link("git");
        let settings = "[user]\n\tname = Test User\n\temail = test@example.com\n[init]\n\tdefaultBranch = main\n";
        for folder in [self.folder.path(), home] {
            fs::write(folder.join(GIT_SETTINGS), settings).unwrap();
        }
        self.git(&self.project(), &["init", "-q"]);
        fs::write(self.project().join("app.txt"), "one\ntwo\nthree\n").unwrap();
        self.commit(&self.project(), "First");
    }

    pub fn uninstall(&self, harness: Harness) {
        fs::remove_file(self.path("bin").join(harness.id())).unwrap();
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub fn project(&self) -> PathBuf {
        self.path("project")
    }

    pub fn folders(&self) -> Folders {
        Folders::new(self.path("state"), self.path("config"))
    }

    /// The state folder of a project.
    pub fn state(&self, project: &Path) -> PathBuf {
        self.folders().floor(&project.canonicalize().unwrap())
    }

    pub fn start(&mut self) {
        let office = Office::start(OfficeOptions {
            folders: self.folders(),
            resources: resources(),
            environment: self.environment.clone(),
            runtime: self.runtime.handle().clone(),
            idle_sleep: self.idle_sleep,
            browsers: self.browsers.clone(),
            settings: self.settings.clone().map(|settings| settings as _),
        });
        self.office = Some(office);
    }

    pub fn office(&self) -> &Office {
        self.office.as_ref().unwrap()
    }

    pub fn shutdown(&mut self) {
        if let Some(office) = self.office.take() {
            office.shutdown();
        }
    }

    /// End the app and start it again.
    pub fn restart(&mut self) {
        self.shutdown();
        self.start();
    }

    pub fn opened(&self, id: OpenId) -> OpenState {
        until("the project opens", || {
            Some(self.office().opening(id)).filter(|state| *state != OpenState::Opening)
        })
    }

    pub fn answer(&self, id: OpenId, answer: OpenAnswer) -> OpenState {
        self.office().answer(id, answer);
        self.opened(id)
    }

    pub fn open(&self) -> Floor<'_> {
        self.open_at(&self.project())
    }

    pub fn open_at(&self, project: &Path) -> Floor<'_> {
        match self.opened(self.office().open(project)) {
            OpenState::Ready(id) => self.floor(id),
            state => panic!("the project did not open: {state:?}"),
        }
    }

    pub fn floor(&self, id: FloorId) -> Floor<'_> {
        Floor {
            world: self,
            api: self.office().floor(id).unwrap(),
        }
    }

    pub fn fake(&self, harness: Harness, kind: &str) -> PathBuf {
        self.path("fake").join(format!("{}.{kind}", harness.id()))
    }

    pub fn set(&self, harness: Harness, kind: &str, value: &str) {
        fs::write(self.fake(harness, kind), value).unwrap();
    }

    pub fn records(&self, harness: Harness, kind: &str) -> Vec<Value> {
        let text = fs::read_to_string(self.fake(harness, kind)).unwrap_or_default();
        let complete = text.rsplit_once('\n').map_or("", |(lines, _)| lines);
        complete
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// How often a harness started with a session.
    pub fn starts(&self, harness: Harness) -> usize {
        self.records(harness, "mcp").len()
    }

    /// A new folder for one more project.
    pub fn add_project(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir(&path).unwrap();
        path
    }

    /// The connection of the newest process of a harness.
    pub fn mcp(&self, harness: Harness) -> Mcp {
        let record = until("a harness has the MCP server", || {
            self.records(harness, "mcp").pop()
        });
        Mcp {
            url: record["url"].as_str().unwrap().to_owned(),
            token: record["token"].as_str().unwrap().to_owned(),
        }
    }
}

/// The variables of the app and of its tools.
pub fn environment(folder: &Path) -> Environment {
    let mut environment = Environment::default();
    environment.set("PATH", folder.join("bin"));
    environment.set("HOME", folder);
    environment.set("TMPDIR", folder.join("tmp"));
    environment.set("FAKE_STATE", folder.join("fake"));
    environment
}

impl Drop for World {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn resources() -> Resources {
    Resources::at(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))).unwrap()
}

pub fn config(harness: Harness) -> AgentConfig {
    let model = if harness == Harness::Pi {
        "local/fake-model"
    } else {
        "fake-model"
    };
    AgentConfig::new(harness, model, harness.levels()[1]).unwrap()
}

pub fn form(name: &str, harness: Harness, parent: Option<AgentId>) -> AgentForm {
    AgentForm {
        name: name.into(),
        config: config(harness),
        avatar: Avatar::FIRST,
        parent,
        compact_threshold: 0,
        auto_claim_todos: false,
        initial_prompt: String::new(),
        skills: Vec::new(),
    }
}

/// A live floor and its world.
pub struct Floor<'a> {
    pub world: &'a World,
    pub api: Arc<dyn FloorApi>,
}

impl Floor<'_> {
    pub fn view(&self) -> Arc<FloorView> {
        self.api.view()
    }

    pub fn agent(&self, id: AgentId) -> AgentView {
        self.view().agent(id).expect("the agent exists").clone()
    }

    /// The names of all files in the folder of the printer.
    pub fn copies(&self) -> Vec<String> {
        let folder = StateFolder::open(self.state_folder().join(FILES_FOLDER));
        let mut names = folder.unwrap().expect("the folder exists").names().unwrap();
        names.sort();
        names
    }

    pub fn run(&self, command: Command) -> Outcome {
        self.api.execute(command).unwrap()
    }

    pub fn error(&self, command: Command) -> String {
        self.api.execute(command).unwrap_err()
    }

    /// Hire an agent. The result does not wait for its start.
    pub fn hire_form(&self, form: AgentForm) -> AgentId {
        match self.run(Command::Hire { desk: None, form }) {
            Outcome::Hired(id) => id,
            outcome => panic!("{outcome:?}"),
        }
    }

    pub fn free_look(&self) -> Avatar {
        let agents = self.view().agents.clone();
        let is_free = |look: &Avatar| agents.iter().all(|agent| agent.summary.avatar != *look);
        Avatar::all().find(is_free).expect("a look is free")
    }

    pub fn hire(&self, name: &str, harness: Harness, parent: Option<AgentId>) -> AgentId {
        let id = self.hire_form(AgentForm {
            avatar: self.free_look(),
            ..form(name, harness, parent)
        });
        self.wait_state(id, AgentState::Idle);
        id
    }

    pub fn until(&self, what: &str, id: AgentId, found: impl Fn(&AgentView) -> bool) -> AgentView {
        let end = Instant::now() + LIMIT;
        loop {
            let agent = self.agent(id);
            if found(&agent) {
                return agent;
            }
            assert!(
                Instant::now() < end,
                "not in time: {what}\n{agent:#?}\n{:#?}\n{:?}",
                self.records(id),
                self.api.drain_notices()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn wait_state(&self, id: AgentId, state: AgentState) -> AgentView {
        let what = format!("agent {id} is {}", state.id());
        self.until(&what, id, |agent| agent.summary.state() == state)
    }

    pub fn wait_asleep(&self, id: AgentId) -> AgentView {
        self.until("the agent sleeps", id, |agent| {
            agent.summary.process == ProcessState::Sleeping
        })
    }

    pub fn wait_away(&self, id: AgentId) -> AgentView {
        self.wait_state(id, AgentState::Away)
    }

    pub fn prompt(&self, agent: AgentId, text: &str) {
        self.run(Command::Prompt {
            agent,
            text: text.into(),
        });
    }

    /// Run a turn to its end. The result is the last reply.
    pub fn turn(&self, agent: AgentId, text: &str) -> String {
        self.prompt(agent, text);
        self.wait_state(agent, AgentState::Idle);
        self.replies(agent).pop().expect("the turn has a reply")
    }

    /// Start a turn that waits for a cancel.
    pub fn hold(&self, agent: AgentId) {
        self.prompt(agent, "wait");
        until("the tool of the turn runs", || {
            self.records(agent)
                .iter()
                .any(|record| {
                    matches!(&record.body, RecordBody::Tool(call) if call.state == ToolState::Running)
                })
                .then_some(())
        });
    }

    pub fn records(&self, agent: AgentId) -> Vec<Arc<Record>> {
        self.api
            .transcript(agent, None)
            .map_or_else(Vec::new, |view| view.records)
    }

    pub fn replies(&self, agent: AgentId) -> Vec<String> {
        self.texts(agent, |body| match body {
            RecordBody::Assistant { text } => Some(text.clone()),
            _ => None,
        })
    }

    pub fn prompts(&self, agent: AgentId) -> Vec<String> {
        self.texts(agent, |body| match body {
            RecordBody::User { text } => Some(text.clone()),
            _ => None,
        })
    }

    pub fn texts(
        &self,
        agent: AgentId,
        text: impl Fn(&RecordBody) -> Option<String>,
    ) -> Vec<String> {
        let records = self.records(agent);
        records
            .iter()
            .filter_map(|record| text(&record.body))
            .collect()
    }

    pub fn wait_reply(&self, agent: AgentId, part: &str) {
        self.until(&format!("a reply with {part:?}"), agent, |_| {
            self.replies(agent).iter().any(|text| text.contains(part))
        });
    }

    pub fn todo(&self, fields: TodoFields) -> TodoId {
        let change = TodoChange::Create {
            parent: None,
            created_by: None,
            fields: TodoFields {
                title: fields.title.or(Some("A task".into())),
                ..fields
            },
        };
        match self.run(Command::Todo(change)) {
            Outcome::Todo(Some(id)) => id,
            outcome => panic!("{outcome:?}"),
        }
    }

    pub fn state_folder(&self) -> PathBuf {
        self.world.state(&self.view().path)
    }
}

/// One agent as a client of the MCP server.
#[derive(Clone, Debug)]
pub struct Mcp {
    pub url: String,
    pub token: String,
}

impl Mcp {
    /// The status line and the body.
    pub fn post(&self, body: &Value) -> (String, String) {
        let host = self.url.strip_prefix("http://").unwrap();
        let (host, path) = host.split_once('/').unwrap();
        let body = body.to_string();
        let request = format!(
            "POST /{path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        );
        let mut stream = TcpStream::connect(host).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let status = head.lines().next().unwrap().to_owned();
        (status, body.to_owned())
    }

    pub fn rpc(&self, method: &str, params: Value) -> Value {
        let (status, body) =
            self.post(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}));
        assert_eq!(status, "HTTP/1.1 200 OK", "{body}");
        let answer: Value = serde_json::from_str(&body).unwrap();
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    pub fn call(&self, tool: &str, arguments: Value) -> Value {
        self.rpc("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    pub fn ok(&self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments);
        assert!(result["isError"].is_null(), "{tool}: {result}");
        result["structuredContent"].clone()
    }

    pub fn error(&self, tool: &str, arguments: Value) -> String {
        let result = self.call(tool, arguments);
        assert_eq!(result["isError"], true, "{tool}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }
}

/// All fakes work until the test removes the file.
pub struct Hold<'a>(&'a World);

impl<'a> Hold<'a> {
    pub fn new(world: &'a World) -> Self {
        Self::on(world, "")
    }

    /// Only the prompts with this text wait.
    pub fn on(world: &'a World, text: &str) -> Self {
        let hold = Self(world);
        hold.only(text);
        hold
    }

    pub fn only(&self, text: &str) {
        // The fakes read the file all the time, so the change is one step.
        let part = self.0.path("fake/hold.part");
        fs::write(&part, text).unwrap();
        fs::rename(part, self.0.path("fake/hold")).unwrap();
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        fs::remove_file(self.0.path("fake/hold")).unwrap();
    }
}

pub fn number(id: u32) -> TicketId {
    TicketId::new(id).unwrap()
}

pub fn change(floor: &Floor<'_>, change: TicketChange) {
    floor.run(Command::Ticket(change));
}

pub fn ticket_form(title: &str) -> TicketForm {
    TicketForm {
        title: title.into(),
        body: format!("About {title}"),
        ..TicketForm::default()
    }
}

/// The result comes after the ticket is on the disk.
pub fn save(
    floor: &Floor<'_>,
    ticket: Option<TicketId>,
    form: TicketForm,
) -> Result<TicketId, String> {
    let result = floor.api.save_ticket(ticket, form);
    result.recv_timeout(LIMIT).unwrap()
}

pub fn create(floor: &Floor<'_>, title: &str) -> TicketId {
    save(floor, None, ticket_form(title)).unwrap()
}

pub fn set_handler(floor: &Floor<'_>, handler: TicketHandler) {
    change(floor, TicketChange::SetHandler(handler));
}

pub fn ticket(floor: &Floor<'_>, id: TicketId) -> TicketView {
    let view = floor.view().tickets.clone();
    let found = view.tickets.iter().find(|view| view.ticket.id == id);
    found.expect("the ticket exists").clone()
}

pub fn wait_status(floor: &Floor<'_>, id: TicketId, status: TicketStatus) -> TicketView {
    until(&format!("ticket #{id} is {status}"), || {
        Some(ticket(floor, id)).filter(|view| view.status == status)
    })
}

/// The rows of the transcript for tickets.
pub fn rows(floor: &Floor<'_>, agent: AgentId) -> Vec<String> {
    named_rows(floor, agent, TICKET_RECEIVED)
}

/// The previews of all rows with this name.
pub fn named_rows(floor: &Floor<'_>, agent: AgentId, name: &str) -> Vec<String> {
    floor.texts(agent, |body| match body {
        RecordBody::Tool(call) if call.name == name => Some(call.preview.clone()),
        _ => None,
    })
}

pub fn wait_row(floor: &Floor<'_>, agent: AgentId, row: &str) {
    until(&format!("the agent has {row:?}"), || {
        rows(floor, agent)
            .iter()
            .any(|text| text == row)
            .then_some(())
    });
}

/// The texts that a fake got.
pub fn inputs(world: &World, harness: Harness) -> Vec<String> {
    let records = world.records(harness, "input");
    records.iter().map(Value::to_string).collect()
}

pub fn set_todo(floor: &Floor<'_>, id: u32, status: TodoStatus) {
    floor.run(Command::Todo(TodoChange::Update {
        id: TodoId::new(id).unwrap(),
        fields: TodoFields {
            status: Some(status),
            ..TodoFields::default()
        },
    }));
}
