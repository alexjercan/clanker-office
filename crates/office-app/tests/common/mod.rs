//! Fixture data in place of the engine. The tests and the capture tool use it.

#![allow(dead_code, reason = "each user needs a part of this module")]

pub mod station;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

use office_core::account::AccountView;
use office_core::agent::{AgentSummary, Avatar, Desk, ProcessState, TurnState};
use office_core::api::{
    AgentView, CloseResult, Command, DictationEvent, DictationState, FileChange, FloorApi,
    FloorEntry, FloorView, FloorWork, FolderContents, MailChange, OfficeApi, OpenAnswer, OpenId,
    OpenState, Outcome, SettingsApi, TicketChange, VoiceCheck, VoiceView, WorkChange,
};
use office_core::content::{Prompt, Skill};
use office_core::event::{Activity, AgentEvent, EventBatch, TicketEvent};
use office_core::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use office_core::ids::{
    AgentId, CommandId, CommentId, FileId, FloorId, JobId, MailId, TicketId, TodoId,
};
use office_core::job::{JobOutput, JobState, JobView};
use office_core::machine::{Bay, Inspector, MachineStatus, MachineView, MachinesView, Sprite};
use office_core::mail::{MailAuthor, MailError, MailForm, MailList, MailsView, Topic, ended_work};
use office_core::models::{Model, ModelCatalog};
use office_core::printer::{
    FileData, FileError, FileList, FileOwner, NewFile, PrinterView, StoredFile,
};
use office_core::rack::{CommandForm, CommandRow, JobKey, JobProfile, RackJob, SavedCommand};
use office_core::repository::{GitHub, GitHubProblem, History, PushPlan, RemoteBranch};
use office_core::settings::{LookProblems, LookSettings, VoiceSettings};
use office_core::state::sha256_hex;
use office_core::ticket::{
    AttachmentData, NewAttachment, TicketError, TicketForm, TicketHandler, TicketList,
    TicketSource, TicketsView,
};
use office_core::todo::{
    TodoChange, TodoFields, TodoFile, TodoForm, TodoRecord, TodoStatus, TodoTarget, TodoTree,
};
use office_core::transcript::{Record, RecordBody, TranscriptView};
use office_core::utilization::UtilizationView;
use office_core::work::{
    Approval, ChangePart, Changes, FileChange as ChangedFile, FileLines, FileMode, WorkRecord,
    WorkReply, WorkSource, WorkState, branch_name,
};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const TEST_MODEL: &str = "test/gpt";
/// The commit of all works.
pub const COMMIT: &str = "0123456789012345678901234567890123456789";

/// A 16-bit WAV file. `volume` gives the loudness, from 0 to 1, at a time in seconds.
pub fn wav(rate: u32, channels: u16, seconds: f32, volume: impl Fn(f32) -> f32) -> Vec<u8> {
    let frames = (seconds * rate as f32) as u32;
    let size = frames * u32::from(channels) * 2;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * u32::from(channels) * 2).to_le_bytes());
    bytes.extend((channels * 2).to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    for i in 0..frames {
        let time = i as f32 / rate as f32;
        let wave = (time * 220.0 * std::f32::consts::TAU).sin();
        let sample = (wave * volume(time) * f32::from(i16::MAX)) as i16;
        for _ in 0..channels {
            bytes.extend(sample.to_le_bytes());
        }
    }
    bytes
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap()
}

pub fn agent_id(id: u32) -> AgentId {
    AgentId::new(id).unwrap()
}

pub fn floor_id(id: u32) -> FloorId {
    FloorId::new(id).unwrap()
}

/// An idle agent. The desk also selects the face.
pub fn agent(id: u32, name: &str, desk: u8) -> AgentView {
    AgentView {
        summary: AgentSummary {
            id: agent_id(id),
            name: name.into(),
            config: AgentConfig::new(Harness::Pi, TEST_MODEL, Thinking::Minimal).unwrap(),
            desk: Desk::new(desk).unwrap(),
            avatar: Avatar::new(desk).unwrap(),
            parent: None,
            reporting_to: None,
            acting_lead: false,
            collapsed: false,
            process: ProcessState::Running,
            turn: TurnState::Idle,
            away: None,
            checking: false,
            waiting: false,
            side_question: false,
            context: ContextUsage::default(),
            compact_threshold: 0,
            auto_claim_todos: false,
            background_active: 0,
            queued_messages: 0,
            status: String::new(),
        },
        question: None,
        initial_prompt: String::new(),
        skills: Vec::new(),
        jobs: Vec::new(),

        opening_queued: false,
        has_unsent: false,
    }
}

/// A machine that works, without tools.
pub fn machine(bay: Bay, sprite: Sprite) -> MachineView {
    MachineView {
        id: format!("machine-{bay}").parse().unwrap(),
        name: format!("Machine {bay}"),
        sprite,
        bay: Some(bay),
        inspector: Inspector::Generic,
        status: MachineStatus::Ready,
        tools: Vec::new(),
        calls: Vec::new(),
        approval: None,
        secrets: Vec::new(),
    }
}

/// Records of a transcript from their JSON bodies.
pub fn records(bodies: &[Value]) -> TranscriptView {
    let record = |(i, body): (usize, &Value)| {
        let mut body = body.clone();
        body["id"] = json!(i + 1);
        Arc::new(serde_json::from_value::<Record>(body).unwrap())
    };
    TranscriptView {
        revision: 1,
        records: bodies.iter().enumerate().map(record).collect(),
    }
}

pub fn user(text: &str) -> Value {
    json!({"type": "user", "text": text})
}

pub fn assistant(text: &str) -> Value {
    json!({"type": "assistant", "text": text})
}

/// The number, the title, the state, the parent and the agent of a to-do.
pub type Task<'a> = (u32, &'a str, TodoStatus, Option<u32>, Option<u32>);

pub fn todos(list: &[Task]) -> TodoTree {
    let id = |id| TodoId::new(id).unwrap();
    let tasks = list
        .iter()
        .map(|(number, title, status, parent, agent)| TodoRecord {
            id: id(*number),
            title: (*title).into(),
            status: *status,
            priority: Default::default(),
            tags: Vec::new(),
            parent_id: parent.map(id),
            assigned_to: agent.map(agent_id),
            description: String::new(),
            created_by: None,
            collapsed: false,
            work: None,
            files: Vec::new(),
            history: Vec::new(),
        });
    TodoTree::load(TodoFile {
        last_id: list.iter().map(|task| id(task.0)).max(),
        collapsed: false,
        tasks: tasks.collect(),
        ..TodoFile::default()
    })
    .unwrap()
}

/// The jobs and the saved commands of the server rack.
#[derive(Default)]
pub struct Rack {
    pub jobs: Vec<RackJob>,
    pub commands: Vec<CommandRow>,
    /// Why the saved commands are not readable.
    pub problem: Option<String>,
}

/// What the window asked the server rack to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RackCall {
    Start(CommandId),
    Stop(JobKey),
    Delete(CommandId),
}

#[derive(Default)]
struct FloorState {
    rack: Rack,
    rack_calls: Vec<RackCall>,
    transcripts: BTreeMap<AgentId, TranscriptView>,
    drafts: BTreeMap<AgentId, String>,
    events: Vec<AgentEvent>,
    notices: Vec<String>,
    commands: Vec<Command>,
    todo_forms: Vec<(TodoTarget, TodoForm)>,
    /// The next command fails with this error.
    error: Option<String>,
    unsent: Option<String>,
    outputs: BTreeMap<(AgentId, JobId), JobOutput>,

    answers: Option<Answers>,
    tickets: TicketList,
    mails: MailList,
    ticket_events: Vec<TicketEvent>,
    files: Arc<FileList>,
    /// It has the copies of the printer.
    folder: Option<TempDir>,

    /// The time of the next change of a ticket. Without it, it is noon.
    ticket_time: Option<i64>,
    /// A test ends the saves of tickets and replies by itself.
    holds_saves: bool,
    held_save: Option<(Option<TicketId>, TicketForm, Sender<Saved>)>,
    held_reply: Option<(MailId, MailForm, Sender<Replied>)>,
    held_mail: Option<(AgentId, String, MailForm, Sender<Sent>)>,
    held_todo: Option<(TodoTarget, TodoForm, Sender<Changed>)>,

    changes: HashMap<WorkSource, Result<Changes, String>>,
    lines: HashMap<(WorkSource, PathBuf, FileMode), FileLines>,
    /// The number of times that the window asked for changes.
    change_requests: usize,
    /// A test ends the changes of works by itself.
    holds_works: bool,
    held_work: Option<(TodoId, WorkChange, Sender<Replied>)>,

    user_outputs: BTreeMap<JobId, JobOutput>,
    utilization: Arc<UtilizationView>,
    scans: usize,
    history: Option<Result<Option<History>, String>>,
    commit_files: BTreeMap<String, Vec<ChangedFile>>,
    push_plan: Option<Result<PushPlan, String>>,
    github: Option<Result<GitHub, String>>,
    github_requests: usize,
    syncs: Vec<(String, RemoteBranch)>,
    pushes: Vec<PushPlan>,
}

type Saved = Result<TicketId, String>;
type Replied = Result<(), String>;
type Sent = Result<MailId, String>;
type Changed = Result<TodoId, String>;

/// The answer of an agent to a prompt: its name, the number of the turn and the prompt. The turn runs on
/// without an answer.
pub type Answers = fn(&str, usize, &str) -> Option<String>;

pub struct FakeFloor {
    view: Mutex<Arc<FloorView>>,
    state: Mutex<FloorState>,
}

/// Noon in the app tests.
const NOON: i64 = 43_200;

impl FakeFloor {
    pub fn new(id: u32, path: &str) -> Arc<Self> {
        Arc::new(Self {
            view: Mutex::new(Arc::new(FloorView {
                floor: floor_id(id),
                path: path.into(),
                revision: 0,
                selected: None,
                agents: Vec::new(),
                todos: Arc::new(TodoTree::default()),
                tickets: Arc::new(TicketsView::default()),
                mails: Arc::new(MailsView::default()),
                printer: Arc::new(PrinterView::default()),
                presets: Vec::new(),
                browser_issue: None,
                availability_checks: false,
                machines: Arc::new(MachinesView::default()),
                restart_offer: Vec::new(),
            })),
            state: Mutex::default(),
        })
    }

    pub fn change(&self, change: impl FnOnce(&mut FloorView)) {
        let mut view = lock(&self.view);
        let view = Arc::make_mut(&mut view);
        view.revision += 1;
        change(view);
    }

    pub fn change_agent(&self, id: u32, change: impl FnOnce(&mut AgentView)) {
        self.change(|view| {
            let mut agents = view.agents.iter_mut();
            change(
                agents
                    .find(|agent| agent.summary.id == agent_id(id))
                    .unwrap(),
            );
        });
    }

    pub fn set_transcript(&self, agent: u32, bodies: &[Value]) {
        let mut state = lock(&self.state);
        let old = state.transcripts.get(&agent_id(agent));
        let revision = old.map_or(0, |old| old.revision) + 1;
        let view = TranscriptView {
            revision,
            ..records(bodies)
        };
        state.transcripts.insert(agent_id(agent), view);
    }

    /// Each prompt gets an answer at once.
    pub fn set_answers(&self, answers: Answers) {
        lock(&self.state).answers = Some(answers);
    }

    fn prompt(&self, agent: AgentId, text: &str) -> Result<(), String> {
        let Some(answers) = lock(&self.state).answers else {
            return Ok(());
        };
        let view = self.view();
        let summary = &view.agent(agent).expect("the agent works here").summary;
        if summary.waiting {
            return Err("Answer the question first.".into());
        }
        let (id, name) = (agent.get(), &summary.name);
        self.add_record(id, user(text));
        let records = self.transcript(agent, None).unwrap().records;
        let is_user = |record: &&Arc<Record>| matches!(record.body, RecordBody::User { .. });
        let turn = records.iter().filter(is_user).count();
        match answers(name, turn, text) {
            Some(answer) => self.add_record(id, assistant(&answer)),
            None => self.change_agent(id, |agent| agent.summary.turn = TurnState::Active),
        }
        Ok(())
    }

    /// Add a record to the conversation.
    pub fn add_record(&self, agent: u32, body: Value) {
        let mut state = lock(&self.state);
        let view = state.transcripts.entry(agent_id(agent)).or_default();
        let mut body = body;
        body["id"] = json!(view.records.len() + 1);
        view.records
            .push(Arc::new(serde_json::from_value(body).unwrap()));
        view.revision += 1;
    }

    /// Copy a file to the printer, as the engine does.
    pub fn store(&self, new: &NewFile, owner: FileOwner, at: i64) -> Result<FileId, String> {
        let (data, path) = match &new.data {
            FileData::Bytes(data) => (data.clone(), None),
            FileData::Path(path) => {
                let data = std::fs::read(path);
                let data = data.map_err(|error| {
                    format!(
                        "The printer could not take {}: {error} ({})",
                        new.name,
                        path.display()
                    )
                })?;
                (data, Some(path.clone()))
            }
        };
        let mut state = lock(&self.state);
        let mut file = StoredFile {
            id: state.files.next_id(None).unwrap(),
            name: new.name.clone(),
            size: data.len() as u64,
            hash: sha256_hex(&data),
            owner,
            at,
            path,
            kept: false,
            dangling_since: Some(at),
        };
        let twin = state.files.twin(&file).map(|twin| twin.id);
        let list = Arc::make_mut(&mut state.files);
        if let Some(twin) = twin {
            list.renew(twin, at).unwrap();
            file.id = twin;
        } else {
            list.add(file.clone());
        }
        drop(state);
        self.change_tickets(|_| {});
        std::fs::write(self.copy(file.id), data).unwrap();
        Ok(file.id)
    }

    /// An agent presents a file.
    pub fn present(&self, agent: u32, path: &Path, at: i64) -> FileId {
        let owner = FileOwner::Agent {
            id: agent_id(agent),
            name: self
                .view()
                .agent(agent_id(agent))
                .unwrap()
                .summary
                .name
                .clone(),
        };
        self.store(&NewFile::from_path(path.to_owned()), owner, at)
            .unwrap()
    }

    /// The copy of a file in the printer.
    pub fn copy(&self, file: FileId) -> PathBuf {
        self.view().printer.get(file).unwrap().path.clone()
    }

    fn change_file(&self, change: FileChange) -> Result<(), String> {
        let printer = self.view().printer.clone();
        let mut state = lock(&self.state);
        let now = state.ticket_time.unwrap_or(NOON);
        let list = Arc::make_mut(&mut state.files);
        let result = match change {
            FileChange::Delete { file } => match printer.get(file) {
                Some(view) if view.is_used() => Err(FileError::InUse),
                _ => list.delete(file),
            },
            FileChange::Keep { file, kept } => list.keep(file, kept, now),
        };
        drop(state);
        self.change_tickets(|_| {});
        result.map_err(|error| error.to_string())
    }

    pub fn set_draft(&self, agent: u32, text: &str) {
        lock(&self.state)
            .drafts
            .insert(agent_id(agent), text.into());
    }

    pub fn event(&self, agent: u32, activity: Activity) {
        lock(&self.state).events.push(AgentEvent {
            agent: agent_id(agent),
            activity,
        });
    }

    pub fn notice(&self, text: &str) {
        lock(&self.state).notices.push(text.into());
    }

    pub fn fail_next(&self, error: &str) {
        lock(&self.state).error = Some(error.into());
    }

    pub fn set_output(&self, agent: u32, job: u32, text: &str, truncated: bool) {
        let mut state = lock(&self.state);
        let key = (agent_id(agent), JobId::new(job).unwrap());
        let revision = state.outputs.get(&key).map_or(0, |old| old.revision) + 1;
        let output = JobOutput {
            text: text.into(),
            truncated,
            revision,
        };
        state.outputs.insert(key, output);
    }

    pub fn change_rack(&self, change: impl FnOnce(&mut Rack)) {
        change(&mut lock(&self.state).rack);
    }

    pub fn take_rack_calls(&self) -> Vec<RackCall> {
        std::mem::take(&mut lock(&self.state).rack_calls)
    }

    /// Add a saved command.
    pub fn add_command(&self, form: CommandForm) -> CommandId {
        self.save_form_of_command(None, form).unwrap()
    }

    fn save_form_of_command(
        &self,
        command: Option<CommandId>,
        form: CommandForm,
    ) -> Result<CommandId, String> {
        let next = lock(&self.state).rack.commands.len() as u32 + 1;
        let id = command.unwrap_or_else(|| CommandId::new(next).unwrap());
        let saved = SavedCommand::from_form(id, form)?;
        self.change_rack(|rack| {
            let old = rack.commands.iter_mut().find(|row| row.command.id == id);
            match old {
                Some(row) => row.command = saved,
                None => rack.commands.push(CommandRow {
                    command: saved,
                    active: Vec::new(),
                    result: None,
                }),
            }
        });
        Ok(id)
    }

    /// A command runs, or waits for another job.
    pub fn run_command(&self, command: CommandId, job: JobView, waits_for: Option<&str>) {
        self.change_rack(|rack| {
            let mut commands = rack.commands.iter_mut();
            let row = commands.find(|row| row.command.id == command).unwrap();
            row.active.push(job.id);
            rack.jobs.push(RackJob {
                key: JobKey {
                    agent: None,
                    id: job.id,
                },
                description: row.command.description.clone(),
                profile: row.command.profile(),
                queued_at: job.started_at,
                waits_for: waits_for.map(Into::into),
                command_id: Some(command),
                job,
            });
        });
    }

    /// What the queue knows about the job of an agent.
    pub fn describe_job(
        &self,
        agent: u32,
        id: u32,
        text: &str,
        queued: Option<(i64, Option<&str>)>,
    ) {
        let agent = agent_id(agent);
        let id = JobId::new(id).unwrap();
        let view = self.view();
        let mut jobs = view.agent(agent).unwrap().jobs.iter();
        let job = jobs.find(|job| job.id == id).unwrap().clone();
        self.change_rack(|rack| {
            rack.jobs.push(RackJob {
                key: JobKey {
                    agent: Some(agent),
                    id,
                },
                job,
                description: text.into(),
                profile: JobProfile::default(),
                queued_at: queued.map(|(at, _)| at),
                waits_for: queued.and_then(|(_, name)| name).map(Into::into),
                command_id: None,
            });
        });
    }

    pub fn set_user_output(&self, job: u32, text: &str) {
        let mut state = lock(&self.state);
        let job = JobId::new(job).unwrap();
        let revision = state.user_outputs.get(&job).map_or(0, |old| old.revision) + 1;
        let output = JobOutput {
            text: text.into(),
            truncated: false,
            revision,
        };
        state.user_outputs.insert(job, output);
    }

    pub fn set_utilization(&self, view: UtilizationView) {
        lock(&self.state).utilization = Arc::new(view);
    }

    pub fn scans(&self) -> usize {
        lock(&self.state).scans
    }

    pub fn set_history(&self, history: Result<Option<History>, String>) {
        lock(&self.state).history = Some(history);
    }

    pub fn set_push_plan(&self, plan: Result<PushPlan, String>) {
        lock(&self.state).push_plan = Some(plan);
    }

    pub fn set_commit_files(&self, commit: &str, files: Vec<ChangedFile>) {
        lock(&self.state).commit_files.insert(commit.into(), files);
    }

    pub fn set_github(&self, github: Result<GitHub, String>) {
        lock(&self.state).github = Some(github);
    }

    pub fn github_requests(&self) -> usize {
        lock(&self.state).github_requests
    }

    pub fn take_syncs(&self) -> Vec<(String, RemoteBranch)> {
        std::mem::take(&mut lock(&self.state).syncs)
    }

    pub fn take_pushes(&self) -> Vec<PushPlan> {
        std::mem::take(&mut lock(&self.state).pushes)
    }

    /// Change the to-dos, as a tool of an agent does.
    pub fn change_todos(&self, change: TodoChange) -> Result<Option<TodoId>, String> {
        let mut result = Ok(None);
        self.change(|view| {
            let todos = Arc::make_mut(&mut view.todos);
            result = todos.apply(change).map_err(|error| error.to_string());
        });
        self.change_tickets(|_| {});
        result
    }

    /// Change the tickets, and show the result.
    pub fn change_tickets(&self, change: impl FnOnce(&mut TicketList)) {
        self.change_office(|tickets, _| change(tickets));
    }

    /// Change the tickets and the mails, and show the result.
    pub fn change_office(&self, change: impl FnOnce(&mut TicketList, &mut MailList)) {
        let todos = self.view().todos.clone();
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        change(&mut state.tickets, &mut state.mails);
        let time = state.ticket_time.unwrap_or(NOON);
        state.tickets.log(&todos, time);
        let list = state.tickets.clone();
        let mails = state.mails.clone();

        let newest = state.files.iter().map(|file| file.at).max();
        let time = time.max(newest.unwrap_or_default());
        state.files.settle(&list, &mails, &todos, time);
        let folder = state
            .folder
            .get_or_insert_with(|| tempfile::tempdir().unwrap());
        let folder = folder.path().to_owned();
        let printer = PrinterView::with_todos(&state.files, &list, &mails, &todos, &folder);
        drop(guard);
        self.change(|view| {
            // The lead is the agent at the lowest desk.
            let lead = view.agents.iter().min_by_key(|agent| agent.summary.desk);
            let lead = lead.map(|agent| agent.summary.id);
            let handler = match list.handler {
                TicketHandler::Nobody => None,
                TicketHandler::TeamLead => lead,
                TicketHandler::Agent(agent) => Some(agent),
            };
            let tickets = TicketsView::new(&list, &view.todos, &mails, &printer, handler, lead);
            view.mails = Arc::new(MailsView::new(&mails, &printer));
            view.tickets = Arc::new(tickets);
            view.printer = Arc::new(printer);
        });
    }

    /// The next tickets have this time.
    pub fn set_ticket_time(&self, at: i64) {
        lock(&self.state).ticket_time = Some(at);
    }

    /// Add a ticket, or change a new one.
    pub fn save(&self, ticket: Option<TicketId>, form: TicketForm, source: TicketSource) -> Saved {
        let state = lock(&self.state);
        let text = |error: TicketError| error.to_string();
        state.tickets.check(ticket, &form).map_err(text)?;
        let id = ticket.map_or_else(|| state.tickets.next_id(None), Ok);
        let id = id.map_err(text)?;
        let time = state.ticket_time.unwrap_or(NOON);
        drop(state);
        use office_core::ticket::{BROWSER_SOURCE, GAME_SOURCE, TicketOrigin, USER_SOURCE};
        let origin = match source.source.as_str() {
            USER_SOURCE if source.nonce.is_none() => TicketOrigin::User,
            BROWSER_SOURCE => TicketOrigin::Browser,
            GAME_SOURCE => TicketOrigin::Game,
            _ => TicketOrigin::External,
        };
        let owner = if origin == TicketOrigin::User {
            FileOwner::User
        } else {
            FileOwner::Source(source.source.clone())
        };
        let files = self.attach(&form.attach, &owner, time)?;
        self.change_tickets(|list| {
            match ticket {
                None => list.create(id, form, files, source, time),
                Some(id) => list.edit(id, form, files),
            }
            .unwrap();
        });
        if ticket.is_none() {
            let event = TicketEvent { ticket: id, origin };
            lock(&self.state).ticket_events.push(event);
        }
        Ok(id)
    }

    fn attach(
        &self,
        files: &[NewAttachment],
        owner: &FileOwner,
        at: i64,
    ) -> Result<Vec<FileId>, String> {
        let store = |file: &NewAttachment| match &file.data {
            AttachmentData::Printer(id) => Ok(*id),
            AttachmentData::New(data) => {
                let new = NewFile {
                    name: file.name.clone(),
                    data: data.clone(),
                };
                self.store(&new, owner.clone(), at)
            }
        };
        files.iter().map(store).collect()
    }

    fn author(&self, agent: u32) -> MailAuthor {
        let id = agent_id(agent);
        let name = self.view().agent(id).unwrap().summary.name.clone();
        MailAuthor::Agent { id, name }
    }

    /// An agent starts a mail. A question about a ticket stops the ticket. Another mail about ended work is
    /// its report.
    pub fn mail(
        &self,
        agent: u32,
        ticket: Option<u32>,
        subject: &str,
        form: MailForm,
        at: i64,
    ) -> MailId {
        let author = self.author(agent);
        let owner = FileOwner::Agent {
            id: agent_id(agent),
            name: author.label().into(),
        };
        let files = self.attach(&form.attach, &owner, at).unwrap();
        let ticket = ticket.map(|ticket| TicketId::new(ticket).unwrap());
        let topic = ticket.map(Topic::Ticket);
        let todos = self.view().todos.clone();
        let mut sent = None;
        self.change_office(|tickets, mails| {
            let asks = form.needs_answer;
            let id = mails
                .send(subject.into(), topic, form, files, author, at)
                .unwrap();
            sent = Some(id);
            let mut ended = ended_work(tickets, &todos).into_iter();
            let ended = ended.find(|work| Some(work.topic) == topic);
            if let Some(ticket) = ticket.filter(|_| asks) {
                let agent = agent_id(agent);
                tickets.ask(ticket, agent, id, subject, at).unwrap();
            } else if let Some(work) = ended {
                mails.end_report(&work, Some(id));
            }
        });
        sent.unwrap()
    }

    /// An agent refuses its ticket. The reason is a mail.
    pub fn decline(&self, agent: u32, ticket: u32, reason: &str, at: i64) -> MailId {
        let id = TicketId::new(ticket).unwrap();
        let title = self.view().tickets.get(id).unwrap().ticket.title.clone();
        let form = MailForm {
            body: reason.into(),
            ..MailForm::default()
        };
        let mail = self.mail(agent, Some(ticket), &title, form, at);
        self.change_tickets(|list| {
            list.decline(id, agent_id(agent), reason.into(), Some(mail), at)
                .unwrap();
        });
        mail
    }

    /// An agent writes in a mail again.
    pub fn add_message(&self, agent: u32, mail: MailId, form: MailForm, at: i64) {
        let author = self.author(agent);
        self.change_office(|tickets, mails| {
            let asks = form.needs_answer;
            mails.reply(mail, form, Vec::new(), author, at).unwrap();
            let mail = mails.get(mail).unwrap();
            if let Some(ticket) = mail.ticket().filter(|_| asks) {
                let agent = agent_id(agent);
                tickets
                    .ask(ticket, agent, mail.id, &mail.subject, at)
                    .unwrap();
            }
        });
    }

    /// The user answers.
    pub fn answer(&self, mail: MailId, form: MailForm, at: i64) -> Result<(), String> {
        let text = |error: MailError| error.to_string();
        form.check().map_err(text)?;
        let files = self.attach(&form.attach, &FileOwner::User, at)?;
        let mut result = Ok(());
        self.change_office(|tickets, mails| {
            result = mails.reply(mail, form, files, MailAuthor::User, at);
            let ticket = mails.get(mail).and_then(|mail| mail.ticket());
            if let Some(ticket) = ticket.filter(|ticket| tickets.get(*ticket).is_some()) {
                tickets.answer(ticket, mail, None, at).unwrap();
            }
        });
        result.map_err(text)
    }

    pub fn finish_reply(&self, error: Option<&str>) {
        let mut state = lock(&self.state);
        state.holds_saves = false;
        let (mail, form, sender) = state.held_reply.take().expect("a reply is on its way");
        let time = state.ticket_time.unwrap_or(NOON);
        drop(state);
        let result = match error {
            Some(error) => Err(error.to_owned()),
            None => self.answer(mail, form, time),
        };
        sender.send(result).unwrap();
    }

    /// Keep the next save or reply until `finish_save`, `finish_todo` or `finish_reply`.
    pub fn hold_saves(&self) {
        lock(&self.state).holds_saves = true;
    }

    fn start_mail(&self, to: AgentId, subject: String, form: MailForm) -> Result<MailId, String> {
        self.inbound_mail(to, subject, form, MailAuthor::User)
    }

    /// The user or an external tool writes to an agent.
    pub fn inbound_mail(
        &self,
        to: AgentId,
        subject: String,
        form: MailForm,
        author: MailAuthor,
    ) -> Result<MailId, String> {
        let time = {
            let mut state = lock(&self.state);
            if let Some(error) = state.error.take() {
                return Err(error);
            }
            state.ticket_time.unwrap_or(NOON)
        };
        let view = self.view();
        let agent = view.agent(to).ok_or("Unknown agent")?;
        let recipient = office_core::mail::MailRecipient {
            id: to,
            name: agent.summary.name.clone(),
        };
        office_core::mail::check_subject(&subject).map_err(|error| error.to_string())?;
        form.check().map_err(|error| error.to_string())?;
        let owner = match &author {
            MailAuthor::External(name) => FileOwner::Source(name.clone()),
            _ => FileOwner::User,
        };
        let files = self.attach(&form.attach, &owner, time)?;
        let mut result = Err("Could not save the mails.".to_owned());
        self.change_office(|_, mails| {
            result = mails
                .send_inbound(subject, recipient, form, files, author, time)
                .map_err(|error| error.to_string());
        });
        result
    }

    /// The new mail of the user is saved, or it fails.
    pub fn finish_new_mail(&self, error: Option<&str>) {
        let mut state = lock(&self.state);
        state.holds_saves = false;
        let (to, subject, form, sender) = state.held_mail.take().expect("a mail is on its way");
        drop(state);
        let result = match error {
            Some(error) => Err(error.to_owned()),
            None => self.start_mail(to, subject, form),
        };
        sender.send(result).unwrap();
    }

    fn save_form(&self, target: TodoTarget, form: TodoForm) -> Result<TodoId, String> {
        let time = lock(&self.state).ticket_time.unwrap_or(NOON);
        let view = self.view();
        let present = match target {
            TodoTarget::New { .. } => &[][..],
            TodoTarget::Todo(id) => &view.todos.get(id).ok_or("To-do not found.")?.record.files,
        };
        form.check(present).map_err(|error| error.to_string())?;
        let ids = self.attach(&form.attach, &FileOwner::User, time)?;
        let change = form.change(target, present, ids, None);
        let id = self.change_todos(change)?.ok_or("No to-do changed.")?;
        self.change_office(|_, _| {});
        Ok(id)
    }

    pub fn finish_todo(&self, error: Option<&str>) {
        let mut state = lock(&self.state);
        state.holds_saves = false;
        let (target, form, sender) = state.held_todo.take().expect("a save runs");
        drop(state);
        let result = match error {
            Some(error) => Err(error.to_owned()),
            None => self.save_form(target, form),
        };
        sender.send(result).unwrap();
    }

    pub fn finish_save(&self, error: Option<&str>) {
        let mut state = lock(&self.state);
        state.holds_saves = false;
        let (ticket, form, sender) = state.held_save.take().expect("a save runs");
        drop(state);
        let result = match error {
            Some(error) => Err(error.to_owned()),
            None => self.save(ticket, form, TicketSource::user()),
        };
        sender.send(result).unwrap();
    }

    /// Do what a command changes in the view.
    fn apply(&self, command: Command) -> Result<Outcome, String> {
        match command {
            Command::Todo(change) => return self.change_todos(change).map(Outcome::Todo),
            Command::File(change) => self.change_file(change)?,
            Command::RemoveJob { agent, job } => self.change_agent(agent.get(), |agent| {
                agent.jobs.retain(|other| other.id != job);
            }),
            Command::StopJob { agent, job } => self.change_agent(agent.get(), |agent| {
                let mut jobs = agent.jobs.iter_mut();
                if let Some(job) = jobs.find(|other| other.id == job) {
                    job.state = JobState::Cancelling;
                }
            }),
            Command::Prompt { agent, text } => self.prompt(agent, &text)?,
            Command::Mail(change) => {
                let mut result = Ok(());
                let time = lock(&self.state).ticket_time.unwrap_or(NOON);
                self.change_office(|tickets, mails| {
                    result = match change {
                        MailChange::Read { mail } => mails.read(mail),
                        MailChange::Archive { mail, archived } => mails.archive(mail, archived),
                        MailChange::Delete { mail } => mails.delete(mail).map(|_| {
                            let next = |ticket| {
                                let next = mails.question(ticket)?;
                                Some((next.id, next.subject.clone()))
                            };
                            tickets.forget_mail(mail, next, time);
                        }),
                    };
                });
                result.map_err(|error| error.to_string())?;
            }
            Command::Ticket(change) => {
                let todos = self.view().todos.clone();
                let time = lock(&self.state).ticket_time.unwrap_or(NOON);
                let mut result = Ok(());
                self.change_tickets(|list| {
                    result = match change {
                        TicketChange::Delete { ticket } => list.delete(ticket).map(|_| ()),
                        TicketChange::Retry { ticket } => list.retry(ticket, &todos, time),
                        TicketChange::SetHandler(handler) => {
                            list.handler = handler;
                            Ok(())
                        }
                    };
                });
                result.map_err(|error| error.to_string())?;
            }
            _ => {}
        }
        Ok(Outcome::Done)
    }

    pub fn return_text(&self, agent: u32, text: &str) {
        lock(&self.state).unsent = Some(text.into());
        self.change_agent(agent, |agent| agent.has_unsent = true);
    }

    /// Set the changes of a work, or of the project.
    pub fn set_changes(&self, source: WorkSource, changes: Result<Changes, String>) {
        lock(&self.state).changes.insert(source, changes);
    }

    /// Set what the window shows of a file.
    pub fn set_lines(&self, source: WorkSource, file: &str, mode: FileMode, lines: FileLines) {
        let key = (source, file.into(), mode);
        lock(&self.state).lines.insert(key, lines);
    }

    pub fn change_requests(&self) -> usize {
        lock(&self.state).change_requests
    }

    /// Change the work of a to-do. A to-do without work gets one.
    pub fn edit_work(&self, todo: u32, change: impl FnOnce(&mut WorkRecord)) {
        let id = TodoId::new(todo).unwrap();
        self.change(|view| {
            let todos = Arc::make_mut(&mut view.todos);
            let edit = |record: &mut TodoRecord| {
                let new = || {
                    let branch = branch_name(id, &record.title, 1);
                    WorkRecord::new(branch, "master".into(), COMMIT.into())
                };
                change(record.work.get_or_insert_with(new));
            };
            todos.edit(id, edit).unwrap();
        });
    }

    /// The agent hands the work in.
    pub fn submit(&self, todo: u32) {
        self.edit_work(todo, |work| {
            work.state = WorkState::ReadyForReview;
            work.head = Some(COMMIT.into());
        });
    }

    /// An agent answers a comment.
    pub fn reply_comment(&self, agent: u32, todo: u32, comment: u32, text: &str, at: i64) {
        let reply = WorkReply {
            author: self.author(agent),
            at,
            text: text.into(),
        };
        let comment = CommentId::new(comment).unwrap();
        self.edit_work(todo, |work| work.reply(comment, reply).unwrap());
    }

    fn apply_work(&self, todo: TodoId, change: WorkChange) -> Replied {
        let at = lock(&self.state).ticket_time.unwrap_or(NOON);
        let mut result = Ok(());
        let is_approval = change == WorkChange::Approve;
        self.edit_work(todo.get(), |work| {
            result = match change {
                WorkChange::Comment { place, text } => work
                    .add_comment(MailAuthor::User, at, place, text)
                    .map(|_| ()),
                WorkChange::EditComment { comment, text } => work.change_comment(comment, text),
                WorkChange::SendBack { text } => work.send_back(MailAuthor::User, text),
                WorkChange::Approve => {
                    work.state = WorkState::Approved;
                    work.approval = Some(Approval {
                        by: MailAuthor::User,
                        at,
                        authority: None,
                    });
                    Ok(())
                }
            };
        });
        if is_approval {
            let fields = TodoFields {
                status: Some(TodoStatus::Completed),
                ..TodoFields::default()
            };
            self.change_todos(TodoChange::Update { id: todo, fields })?;
        }
        result.map_err(|error| error.to_string())
    }

    /// Keep the next change of a work until `finish_work`.
    pub fn hold_works(&self) {
        lock(&self.state).holds_works = true;
    }

    pub fn finish_work(&self, error: Option<&str>) {
        let mut state = lock(&self.state);
        state.holds_works = false;
        let (todo, change, sender) = state.held_work.take().expect("a change is on its way");
        drop(state);
        let result = match error {
            Some(error) => Err(error.to_owned()),
            None => self.apply_work(todo, change),
        };
        sender.send(result).unwrap();
    }

    pub fn take_commands(&self) -> Vec<Command> {
        std::mem::take(&mut lock(&self.state).commands)
    }

    /// What the form of the whiteboard saved, also after an error.
    pub fn take_todo_forms(&self) -> Vec<(TodoTarget, TodoForm)> {
        std::mem::take(&mut lock(&self.state).todo_forms)
    }
}

/// An answer that is there at once.
fn answer<T>(result: Result<T, String>) -> Receiver<Result<T, String>> {
    let (sender, receiver) = channel();
    sender.send(result).unwrap();
    receiver
}

impl FloorApi for FakeFloor {
    fn id(&self) -> FloorId {
        lock(&self.view).floor
    }

    fn view(&self) -> Arc<FloorView> {
        lock(&self.view).clone()
    }

    fn transcript(&self, agent: AgentId, known: Option<u64>) -> Option<TranscriptView> {
        let view = lock(&self.state).transcripts.get(&agent).cloned();
        let view = view.unwrap_or_default();
        (known != Some(view.revision)).then_some(view)
    }

    fn execute(&self, command: Command) -> Result<Outcome, String> {
        if let Command::TakeUnsent { agent } = command {
            let text = lock(&self.state).unsent.take();
            self.change_agent(agent.get(), |agent| agent.has_unsent = false);
            return Ok(Outcome::Unsent(text));
        }
        let mut state = lock(&self.state);
        state.commands.push(command.clone());
        if let Some(error) = state.error.take() {
            return Err(error);
        }
        drop(state);
        self.apply(command)
    }

    fn save_ticket(
        &self,
        ticket: Option<TicketId>,
        form: TicketForm,
    ) -> Receiver<Result<TicketId, String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        if state.holds_saves {
            state.held_save = Some((ticket, form, sender));
        } else {
            let error = state.error.take();
            drop(state);
            let result = error.map_or_else(|| self.save(ticket, form, TicketSource::user()), Err);
            sender.send(result).unwrap();
        }
        receiver
    }

    fn save_todo(&self, target: TodoTarget, form: TodoForm) -> Receiver<Result<TodoId, String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        state.todo_forms.push((target, form.clone()));
        if state.holds_saves {
            state.held_todo = Some((target, form, sender));
        } else {
            let error = state.error.take();
            drop(state);
            let result = error.map_or_else(|| self.save_form(target, form), Err);
            sender.send(result).unwrap();
        }
        receiver
    }

    fn send_user_mail(
        &self,
        to: AgentId,
        subject: String,
        form: MailForm,
    ) -> Receiver<Result<MailId, String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        if state.holds_saves {
            state.held_mail = Some((to, subject, form, sender));
        } else {
            drop(state);
            sender.send(self.start_mail(to, subject, form)).unwrap();
        }
        receiver
    }

    fn reply_mail(&self, mail: MailId, form: MailForm) -> Receiver<Result<(), String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        if state.holds_saves {
            state.held_reply = Some((mail, form, sender));
        } else {
            let time = state.ticket_time.unwrap_or(NOON);
            let error = state.error.take();
            drop(state);
            let result = error.map_or_else(|| self.answer(mail, form, time), Err);
            sender.send(result).unwrap();
        }
        receiver
    }

    fn add_files(&self, files: Vec<NewFile>) -> Receiver<Result<Vec<FileId>, String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        let time = state.ticket_time.unwrap_or(NOON);
        let error = state.error.take();
        drop(state);
        let store = |file: &NewFile| self.store(file, FileOwner::User, time);
        let result = error.map_or_else(|| files.iter().map(store).collect(), Err);
        sender.send(result).unwrap();
        receiver
    }

    fn work_changes(&self, source: WorkSource) -> Receiver<Result<Changes, String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        state.change_requests += 1;
        let changes = state.changes.get(&source).cloned();
        let changes = changes.unwrap_or_else(|| Ok(Changes::default()));
        sender.send(changes).unwrap();
        receiver
    }

    fn work_file(
        &self,
        source: WorkSource,
        _: ChangePart,
        file: ChangedFile,
        mode: FileMode,
    ) -> Receiver<Result<FileLines, String>> {
        let (sender, receiver) = channel();
        let lines = lock(&self.state)
            .lines
            .get(&(source, file.path, mode))
            .cloned();
        let lines = lines.ok_or_else(|| "The file does not exist.".to_owned());
        sender.send(lines).unwrap();
        receiver
    }

    fn change_work(&self, todo: TodoId, change: WorkChange) -> Receiver<Result<(), String>> {
        let (sender, receiver) = channel();
        let mut state = lock(&self.state);
        if state.holds_works {
            state.held_work = Some((todo, change, sender));
        } else {
            let error = state.error.take();
            drop(state);
            let result = error.map_or_else(|| self.apply_work(todo, change), Err);
            sender.send(result).unwrap();
        }
        receiver
    }

    fn drain_events(&self) -> EventBatch {
        let mut state = lock(&self.state);
        EventBatch {
            events: std::mem::take(&mut state.events),
            tickets: std::mem::take(&mut state.ticket_events),
            lost: 0,
        }
    }

    fn drain_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.state).notices)
    }

    fn draft(&self, agent: AgentId) -> String {
        lock(&self.state)
            .drafts
            .get(&agent)
            .cloned()
            .unwrap_or_default()
    }

    fn save_draft(&self, agent: AgentId, text: &str) {
        lock(&self.state).drafts.insert(agent, text.into());
    }

    fn job_output(&self, agent: AgentId, job: JobId, known: Option<u64>) -> Option<JobOutput> {
        let output = lock(&self.state).outputs.get(&(agent, job)).cloned()?;
        (known != Some(output.revision)).then_some(output)
    }

    fn rack_commands(&self) -> Result<Vec<CommandRow>, String> {
        let state = lock(&self.state);
        match &state.rack.problem {
            Some(problem) => Err(problem.clone()),
            None => Ok(state.rack.commands.clone()),
        }
    }

    fn rack_jobs(&self) -> Vec<RackJob> {
        lock(&self.state).rack.jobs.clone()
    }

    fn save_command(
        &self,
        command: Option<CommandId>,
        form: CommandForm,
    ) -> Receiver<Result<CommandId, String>> {
        let error = lock(&self.state).error.take();
        answer(error.map_or_else(|| self.save_form_of_command(command, form), Err))
    }

    fn delete_command(&self, command: CommandId) -> Receiver<Result<(), String>> {
        let mut state = lock(&self.state);
        state.rack_calls.push(RackCall::Delete(command));
        if let Some(error) = state.error.take() {
            return answer(Err(error));
        }
        state.rack.commands.retain(|row| row.command.id != command);
        answer(Ok(()))
    }

    fn start_command(&self, command: CommandId) -> Receiver<Result<JobId, String>> {
        let mut state = lock(&self.state);
        state.rack_calls.push(RackCall::Start(command));
        if let Some(error) = state.error.take() {
            return answer(Err(error));
        }
        let mut commands = state.rack.commands.iter();
        let row = commands.find(|row| row.command.id == command).unwrap();
        let job = JobView {
            id: JobId::new(100 + command.get()).unwrap(),
            state: JobState::Running,
            argv: row.command.command.clone(),
            error: None,
            exit_code: None,
            started_at: Some(NOON),
            ended_at: None,
            duration_ms: Some(0),
            output_revision: 0,
        };
        drop(state);
        let id = job.id;
        self.run_command(command, job, None);
        answer(Ok(id))
    }

    fn rack_stop(&self, key: JobKey) -> Result<JobView, String> {
        let mut state = lock(&self.state);
        state.rack_calls.push(RackCall::Stop(key));
        if let Some(error) = state.error.take() {
            return Err(error);
        }
        let mut jobs = state.rack.jobs.iter_mut();
        let entry = jobs.find(|entry| entry.key == key).ok_or("Unknown job.")?;
        entry.job.state = JobState::Cancelling;
        Ok(entry.job.clone())
    }

    fn rack_delete(&self, _: JobKey) -> Result<(), String> {
        Err("Unknown job.".into())
    }

    fn rack_output(&self, key: JobKey, known: Option<u64>) -> Option<JobOutput> {
        assert_eq!(
            key.agent, None,
            "the window reads the jobs of agents with `job_output`"
        );
        let output = lock(&self.state).user_outputs.get(&key.id).cloned()?;
        (known != Some(output.revision)).then_some(output)
    }

    fn job_log(&self, _: AgentId, _: JobId) -> Option<PathBuf> {
        None
    }

    fn utilization(&self) -> Arc<UtilizationView> {
        lock(&self.state).utilization.clone()
    }

    fn scan_disk(&self) {
        lock(&self.state).scans += 1;
    }

    fn history(&self, limit: usize) -> Receiver<Result<Option<History>, String>> {
        let mut history = lock(&self.state).history.clone().unwrap_or(Ok(None));
        if let Ok(Some(history)) = &mut history {
            history.more |= history.commits.len() > limit;
            history.commits.truncate(limit);
        }
        answer(history)
    }

    fn commit_files(&self, hash: String) -> Receiver<Result<Vec<ChangedFile>, String>> {
        let files = lock(&self.state).commit_files.get(&hash).cloned();
        answer(Ok(files.unwrap_or_default()))
    }

    fn sync(&self, branch: String, from: RemoteBranch) -> Receiver<Result<(), String>> {
        let mut state = lock(&self.state);
        state.syncs.push((branch, from));
        answer(state.error.take().map_or(Ok(()), Err))
    }

    fn push_plan(&self) -> Receiver<Result<PushPlan, String>> {
        let plan = lock(&self.state).push_plan.clone();
        answer(plan.unwrap_or_else(|| Err("The project is not a Git repository.".into())))
    }

    fn push(&self, plan: PushPlan) -> Receiver<Result<(), String>> {
        let mut state = lock(&self.state);
        state.pushes.push(plan);
        answer(state.error.take().map_or(Ok(()), Err))
    }

    fn github(&self) -> Receiver<Result<GitHub, String>> {
        let mut state = lock(&self.state);
        state.github_requests += 1;
        let nothing = || Ok(GitHub::Disconnected(GitHubProblem::NoRepository));
        answer(state.github.clone().unwrap_or_else(nothing))
    }
}

#[derive(Default)]
struct OfficeState {
    floors: Vec<Arc<FakeFloor>>,
    /// Known projects that are not open.
    closed: Vec<(FloorId, PathBuf)>,
    /// What `opening` tells for a folder without a floor.
    opening: Option<OpenState>,
    /// The office is still busy with a floor of the list.
    holds_openings: bool,
    opened: Vec<PathBuf>,
    answers: Vec<OpenAnswer>,
    notices: Vec<String>,
    /// The subfolders of a folder. A folder that is not here does not exist.
    folders: BTreeMap<PathBuf, Vec<String>>,
}

/// `open` finds the floors of the list at once, or after `hold_openings(false)`.
#[derive(Default)]
pub struct FakeOffice(Mutex<OfficeState>);

impl FakeOffice {
    pub fn new(floors: &[Arc<FakeFloor>]) -> Arc<Self> {
        let office = Self::default();
        lock(&office.0).floors = floors.to_vec();
        Arc::new(office)
    }

    pub fn set_opening(&self, state: OpenState) {
        lock(&self.0).opening = Some(state);
    }

    pub fn hold_openings(&self, holds: bool) {
        lock(&self.0).holds_openings = holds;
    }

    /// Open the window without a floor.
    pub fn close_all(&self) {
        lock(&self.0).floors.clear();
    }

    pub fn add_floor(&self, floor: &Arc<FakeFloor>) {
        lock(&self.0).floors.push(floor.clone());
    }

    /// Add a known project that is not open.
    pub fn add_closed(&self, floor: u32, path: &str) {
        lock(&self.0).closed.push((floor_id(floor), path.into()));
    }

    pub fn set_folder(&self, path: &str, names: &[&str]) {
        let names = names.iter().map(|name| (*name).to_owned()).collect();
        lock(&self.0).folders.insert(path.into(), names);
    }

    pub fn opened(&self) -> Vec<PathBuf> {
        lock(&self.0).opened.clone()
    }

    pub fn answers(&self) -> Vec<OpenAnswer> {
        lock(&self.0).answers.clone()
    }

    fn work(floor: &FakeFloor) -> FloorWork {
        let view = floor.view();
        let busy = |agent: &&AgentView| agent.summary.turn.is_busy();
        FloorWork {
            working_agents: view.agents.iter().filter(busy).count() as u32,
            background_jobs: view
                .agents
                .iter()
                .map(|agent| agent.summary.background_active)
                .sum(),
            questions: view
                .agents
                .iter()
                .filter(|agent| agent.question.is_some())
                .count() as u32,
        }
    }
}

impl OfficeApi for FakeOffice {
    fn floors(&self) -> Vec<FloorEntry> {
        let state = lock(&self.0);
        let live = state.floors.iter().map(|floor| FloorEntry {
            floor: floor.id(),
            path: floor.view().path.clone(),
            live: Some(Self::work(floor)),
        });
        let closed = state.closed.iter().map(|(floor, path)| FloorEntry {
            floor: *floor,
            path: path.clone(),
            live: None,
        });
        live.chain(closed).collect()
    }

    fn floor(&self, floor: FloorId) -> Option<Arc<dyn FloorApi>> {
        let state = lock(&self.0);
        let found = state.floors.iter().find(|other| other.id() == floor)?;
        Some(found.clone())
    }

    fn open(&self, project: &Path) -> OpenId {
        let mut state = lock(&self.0);
        state.opened.push(project.to_owned());
        OpenId(state.opened.len() as u64)
    }

    fn opening(&self, id: OpenId) -> OpenState {
        let state = lock(&self.0);
        let path = &state.opened[id.0 as usize - 1];
        let mut floors = state.floors.iter();
        match floors.find(|floor| floor.view().path == *path) {
            Some(floor) if !state.holds_openings => OpenState::Ready(floor.id()),
            _ => state.opening.clone().unwrap_or(OpenState::Opening),
        }
    }

    fn answer(&self, _: OpenId, answer: OpenAnswer) {
        lock(&self.0).answers.push(answer);
    }

    fn close(&self, floor: FloorId, force: bool) -> CloseResult {
        let mut state = lock(&self.0);
        let Some(index) = state.floors.iter().position(|other| other.id() == floor) else {
            return CloseResult::NotOpen;
        };
        let work = Self::work(&state.floors[index]);
        if work.is_working() && !force {
            return CloseResult::Working(work);
        }
        let closed = state.floors.remove(index);
        let path = closed.view().path.clone();
        state.closed.push((floor, path));
        CloseResult::Closing
    }

    fn forget(&self, floor: FloorId) {
        lock(&self.0).closed.retain(|(other, _)| *other != floor);
    }

    fn list_folder(&self, folder: &Path) -> Receiver<FolderContents> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let contents = match lock(&self.0).folders.get(folder) {
            Some(names) => FolderContents::Folders(names.iter().map(Into::into).collect()),
            None => FolderContents::Missing,
        };
        sender.send(contents).unwrap();
        receiver
    }

    fn drain_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.0).notices)
    }
}

/// What the settings window asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsCall {
    RefreshAccounts,
    RefreshContent,
    SaveVoice(VoiceSettings),
    CheckVoice(VoiceSettings),
    CheckMicrophone,
    StartDictation,
    StopDictation,
    CancelDictation,
}

fn default_voice() -> VoiceView {
    VoiceView {
        settings: VoiceSettings::default(),
        warning: None,
        check: VoiceCheck::Ready,
        recorder: "test",
        recorder_unavailable: None,
        microphone: VoiceCheck::Ready,
    }
}

#[derive(Default)]
struct SettingsState {
    look: LookSettings,
    look_problems: LookProblems,
    accounts: Vec<AccountView>,
    voice: Option<VoiceView>,
    calls: Vec<SettingsCall>,

    dictation: DictationState,
    events: Vec<DictationEvent>,
    /// The next start fails with this error.
    error: Option<String>,
    problems: BTreeMap<Harness, String>,
    models: Arc<ModelCatalog>,
    models_warning: Option<String>,
    skills: Arc<Vec<Skill>>,
    prompts: Arc<Vec<Prompt>>,
    content_problem: Option<String>,
}

#[derive(Default)]
pub struct FakeSettings(Mutex<SettingsState>);

impl FakeSettings {
    /// The CLIs of all harnesses exist.
    pub fn new() -> Arc<Self> {
        let settings = Self::default();
        lock(&settings.0).models = Arc::new(ModelCatalog::defaults());
        Arc::new(settings)
    }

    pub fn set_theme(&self, theme: &str) {
        lock(&self.0).look.theme = Some(theme.into());
    }

    pub fn set_sounds(&self, sounds: bool) {
        lock(&self.0).look.sounds = sounds;
    }

    /// Why the saved sound setting is not usable.
    pub fn set_sounds_problem(&self, problem: &str) {
        lock(&self.0).look_problems.sounds = Some(problem.into());
    }

    pub fn set_problem(&self, harness: Harness, problem: &str) {
        lock(&self.0).problems.insert(harness, problem.into());
    }

    pub fn set_models(&self, models: ModelCatalog) {
        lock(&self.0).models = Arc::new(models);
    }

    pub fn set_models_warning(&self, warning: Option<&str>) {
        lock(&self.0).models_warning = warning.map(Into::into);
    }

    pub fn set_skills(&self, ids: &[&str]) {
        let skill = |id: &&str| Skill {
            id: id.parse().unwrap(),
            description: String::new(),
            text: String::new(),
        };
        lock(&self.0).skills = Arc::new(ids.iter().map(skill).collect());
    }

    pub fn set_prompts(&self, prompts: &[(&str, &str)]) {
        let prompt = |(name, text): &(&str, &str)| Prompt {
            name: (*name).into(),
            text: (*text).into(),
        };
        lock(&self.0).prompts = Arc::new(prompts.iter().map(prompt).collect());
    }

    pub fn set_content_problem(&self, problem: Option<&str>) {
        lock(&self.0).content_problem = problem.map(Into::into);
    }

    pub fn set_accounts(&self, accounts: Vec<AccountView>) {
        lock(&self.0).accounts = accounts;
    }

    pub fn change_voice(&self, change: impl FnOnce(&mut VoiceView)) {
        change(lock(&self.0).voice.get_or_insert_with(default_voice));
    }

    pub fn take_calls(&self) -> Vec<SettingsCall> {
        std::mem::take(&mut lock(&self.0).calls)
    }

    fn call(&self, call: SettingsCall) {
        lock(&self.0).calls.push(call);
    }

    /// The service sends text.
    pub fn say(&self, text: &str) {
        let mut state = lock(&self.0);
        state.dictation.heard = true;
        state.events.push(DictationEvent::Text(text.into()));
    }

    pub fn fail_next(&self, error: &str) {
        lock(&self.0).error = Some(error.into());
    }

    /// A problem of the recording.
    pub fn fail(&self, error: &str) {
        let event = DictationEvent::Error(error.into());
        lock(&self.0).events.push(event);
    }

    /// The last text arrived.
    pub fn finish(&self) {
        let mut state = lock(&self.0);
        state.dictation.recording = false;
        state.dictation.transcribing = false;
    }
}

impl SettingsApi for FakeSettings {
    fn look(&self) -> LookSettings {
        lock(&self.0).look.clone()
    }

    fn save_theme(&self, theme: &str) {
        let mut state = lock(&self.0);
        state.look.theme = Some(theme.into());
        state.look_problems.theme = None;
    }

    fn save_sounds(&self, on: bool) {
        let mut state = lock(&self.0);
        state.look.sounds = on;
        state.look_problems.sounds = None;
    }

    fn save_report_floor(&self, project: &Path) {
        lock(&self.0).look.report_floor = Some(project.to_owned());
    }

    fn look_problem(&self) -> Option<String> {
        lock(&self.0).look_problems.text()
    }

    fn accounts(&self) -> Vec<AccountView> {
        lock(&self.0).accounts.clone()
    }

    fn refresh_accounts(&self) {
        self.call(SettingsCall::RefreshAccounts);
    }

    fn harness_problem(&self, harness: Harness) -> Option<String> {
        lock(&self.0).problems.get(&harness).cloned()
    }

    fn models(&self) -> Arc<ModelCatalog> {
        lock(&self.0).models.clone()
    }

    fn models_warning(&self) -> Option<String> {
        lock(&self.0).models_warning.clone()
    }

    fn add_model(&self, harness: Harness, model: Model) -> Result<(), String> {
        let models = &mut lock(&self.0).models;
        let result = Arc::make_mut(models).add(harness, model);
        result.map_err(|error| error.to_string())
    }

    fn remove_model(&self, harness: Harness, id: &str) -> Result<(), String> {
        let models = &mut lock(&self.0).models;
        Arc::make_mut(models).remove(harness, id);
        Ok(())
    }

    fn skills(&self) -> Arc<Vec<Skill>> {
        lock(&self.0).skills.clone()
    }

    fn prompts(&self) -> Arc<Vec<Prompt>> {
        lock(&self.0).prompts.clone()
    }

    fn content_problem(&self) -> Option<String> {
        lock(&self.0).content_problem.clone()
    }

    fn refresh_content(&self) {
        self.call(SettingsCall::RefreshContent);
    }

    fn voice(&self) -> VoiceView {
        lock(&self.0).voice.clone().unwrap_or_else(default_voice)
    }

    fn save_voice(&self, settings: VoiceSettings) -> Result<(), String> {
        settings.check().map_err(|error| error.to_string())?;
        self.call(SettingsCall::SaveVoice(settings.clone()));
        self.change_voice(|voice| voice.settings = settings);
        Ok(())
    }

    fn check_voice(&self, settings: VoiceSettings) {
        self.call(SettingsCall::CheckVoice(settings));
    }

    fn check_microphone(&self) {
        self.call(SettingsCall::CheckMicrophone);
    }

    fn start_dictation(&self) -> Result<(), String> {
        self.call(SettingsCall::StartDictation);
        let mut state = lock(&self.0);
        if let Some(error) = state.error.take() {
            return Err(error);
        }
        state.dictation = DictationState {
            recording: true,
            ..DictationState::default()
        };
        Ok(())
    }

    fn stop_dictation(&self) {
        self.call(SettingsCall::StopDictation);
        let mut state = lock(&self.0);
        state.dictation.recording = false;
        state.dictation.transcribing = true;
    }

    fn cancel_dictation(&self) {
        self.call(SettingsCall::CancelDictation);
        let mut state = lock(&self.0);
        state.dictation = DictationState::default();
        state.events.clear();
    }

    fn dictation(&self) -> DictationState {
        lock(&self.0).dictation
    }

    fn drain_dictation(&self) -> Vec<DictationEvent> {
        std::mem::take(&mut lock(&self.0).events)
    }
}
