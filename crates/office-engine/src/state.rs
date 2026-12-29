//! The state of one floor. The floor holds it behind a mutex, so no function here waits or does I/O.
//! Work that needs I/O is an `Effect`: the floor runs it after it released the lock.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use office_core::agent::{Desk, ProcessState};
use office_core::api::{AgentView, FileChange, FloorView, FloorWork};
use office_core::content::Prompt;
use office_core::credential::Credential;
use office_core::event::{Activity, EventQueue};
use office_core::floor::{AgentRecord, FloorFile, VERSION, draft_file, job_log_file, unsent_file};
use office_core::harness::{AgentConfig, Harness};
use office_core::ids::{AgentId, FileId, FloorId, MessageId, QuestionId, TicketId, TodoId};
use office_core::machine::MachinesView;
use office_core::mail::{Mail, MailAuthor, MailList, MailsView};
use office_core::printer::{FileError, FileList, FileOwner, PrinterView};
use office_core::ticket::{
    Attachment, AttachmentData, NewAttachment, TicketList, TicketsView, attachment_name,
};
use office_core::time;
use office_core::todo::{
    TodoAssignee, TodoChange, TodoError, TodoEvent, TodoEventKind, TodoFile, TodoForm, TodoRecord,
    TodoStatus, TodoTarget, TodoTree,
};
use office_core::transcript::{RecordBody, RecordId, ToolState, UnsavedRecords};
use office_core::work::WorkRecord;
use office_harnesses::protocol::OpenSession;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::agent::Agent;
use crate::files::Copied;
use crate::hooks::{self, Event as HookEvent, Hook};
use crate::mails::ReportsKey;
use crate::text;

/// A running turn changes its last record all the time, so it is not saved with each change.
const TRANSCRIPT_INTERVAL: Duration = Duration::from_secs(2);
/// The user interface can be hidden for a long time.
const NOTICE_LIMIT: usize = 64;

/// Agents with the same key share one account check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProbeKey {
    pub harness: Harness,
    /// Only for Pi, because each of its models can have its own provider.
    pub model: Option<String>,
}

impl ProbeKey {
    pub fn new(config: &AgentConfig) -> Self {
        let model = (config.harness() == Harness::Pi).then(|| config.model().to_owned());
        Self {
            harness: config.harness(),
            model,
        }
    }
}

pub(crate) struct StartRequest {
    pub agent: AgentId,
    pub run: u64,
    pub config: AgentConfig,
    pub open: OpenSession,
    pub credential: Credential,
    /// The end of the old process.
    pub after: Option<JoinHandle<()>>,
}

pub(crate) struct SideRequest {
    pub agent: AgentId,
    pub record: RecordId,
    pub config: AgentConfig,
    pub open: OpenSession,
    pub text: String,
    pub cancelled: oneshot::Receiver<()>,
}

pub(crate) enum Effect {
    Start(StartRequest),
    Probe(ProbeKey),
    Side(SideRequest),
    /// Remove these works after the change with the mark is on the disk.
    RemoveWork {
        works: Vec<WorkRecord>,
        mark: u64,
    },
}

/// A change that must be on the disk before the next step.
#[derive(Debug)]
struct SaveMark {
    change: u64,
    saved: Option<bool>,
}

/// A state that is on the disk now.
pub(crate) struct Saved {
    pub at: i64,
    pub change: u64,
    pub todos: Arc<TodoTree>,
    pub files: Arc<FileList>,
    pub mails: Arc<MailList>,
    pub tickets: Arc<TicketList>,
    pub leaving: Vec<TodoAssignee>,
}

/// All that the saver writes for one change.
pub(crate) struct Snapshot {
    pub jobs: Option<crate::rack_store::JobsFile>,
    pub at: i64,
    pub change: u64,
    pub floor: FloorFile,
    pub todos: Arc<TodoTree>,
    pub files: Arc<FileList>,
    pub mails: Arc<MailList>,
    pub tickets: Arc<TicketList>,
    /// Their to-dos lose the assignment.
    pub leaving: Vec<TodoAssignee>,
    pub transcripts: Vec<(AgentId, UnsavedRecords)>,
    /// The small files by name. An empty text removes the file.
    pub texts: BTreeMap<String, String>,
    pub old_files: Vec<String>,
    pub old_transcripts: Vec<AgentId>,
}

impl Snapshot {
    /// The part that the state needs after the save.
    pub fn saved(&self) -> Saved {
        Saved {
            at: self.at,
            change: self.change,
            todos: Arc::clone(&self.todos),
            files: Arc::clone(&self.files),
            mails: Arc::clone(&self.mails),
            tickets: Arc::clone(&self.tickets),
            leaving: self.leaving.clone(),
        }
    }

    /// The to-dos as they go to the disk.
    pub fn saved_todos(&self) -> TodoFile {
        if self.leaving.is_empty() {
            return self.todos.save();
        }
        let mut todos = TodoTree::clone(&self.todos);
        self.leaving
            .iter()
            .for_each(|agent| todos.unassign(agent, self.at));
        todos.save()
    }
}

fn todo_changes(
    old: Option<&TodoRecord>,
    new: &TodoRecord,
    assignee: impl Fn(AgentId) -> TodoAssignee,
) -> Vec<TodoEventKind> {
    let mut events = Vec::new();
    if let Some(old) = old {
        if old.status != new.status {
            events.push(TodoEventKind::StatusChanged {
                from: old.status,
                to: new.status,
            });
        }
        if old.priority != new.priority {
            events.push(TodoEventKind::PriorityChanged {
                from: old.priority,
                to: new.priority,
            });
        }
    } else {
        events.push(TodoEventKind::Created);
    }
    let from = old.and_then(|old| old.assigned_to);
    if from != new.assigned_to {
        events.push(TodoEventKind::AssignmentChanged {
            from: from.map(&assignee),
            to: new.assigned_to.map(assignee),
        });
    }
    let before = old.map_or(&[][..], |old| old.files.as_slice());
    for attachment in before.iter().filter(|file| !new.files.contains(file)) {
        events.push(TodoEventKind::FileDetached {
            attachment: attachment.clone(),
        });
    }
    for attachment in new.files.iter().filter(|file| !before.contains(file)) {
        events.push(TodoEventKind::FileAttached {
            attachment: attachment.clone(),
        });
    }
    events
}

pub(crate) struct State {
    pub rack: crate::rack_store::Rack,
    pub id: FloorId,
    path: PathBuf,
    /// In the order of the IDs. Agents that leave are also here until the save.
    agents: Vec<Agent>,
    pub selected: Option<AgentId>,
    pub last_agent: Option<AgentId>,
    pub last_message: Option<MessageId>,
    pub last_question: Option<QuestionId>,
    pub todos: Arc<TodoTree>,
    /// The to-dos on the disk.
    saved_todos: Arc<TodoTree>,
    pub tickets: Arc<TicketList>,
    /// The tickets on the disk.
    saved_tickets: Arc<TicketList>,
    tickets_view: Option<CachedTickets>,
    pub mails: Arc<MailList>,
    /// The mails on the disk.
    saved_mails: Arc<MailList>,
    mails_view: Option<CachedMails>,
    /// The state that gave the open reports.
    pub reports_key: Option<ReportsKey>,

    /// The files in the printer.
    pub files: Arc<FileList>,
    /// The files in the index on the disk.
    saved_files: Arc<FileList>,
    files_view: Option<CachedFiles>,
    /// The folder of the copies.
    files_folder: PathBuf,
    /// The ID of the last file that was on its way to the printer.
    last_file: Option<FileId>,
    /// The numbers of new tickets whose files are on their way.
    pub reserved_tickets: BTreeSet<TicketId>,
    presets: Vec<Prompt>,
    pub events: EventQueue,
    hooks: VecDeque<Hook>,
    notices: Vec<String>,
    pub effects: Vec<Effect>,
    pub probes: Vec<ProbeKey>,
    /// Files without an owner.
    pub old_files: Vec<String>,
    old_transcripts: Vec<AgentId>,

    /// It grows with each change that the view or the disk can show.
    change: u64,
    saved_change: u64,
    save_error: Option<String>,
    /// A tool or the user waits for the save.
    pub urgent: bool,
    marks: BTreeMap<u64, SaveMark>,
    last_mark: u64,

    view: Arc<FloorView>,
    view_change: u64,
    /// The version of the tools of the external machines.
    pub tools_version: u64,
    pub dismissed_tools: u64,
    pub idle_sleep: Duration,
    /// The floor closes. No process starts now.
    pub closing: bool,
    pub next_second: Instant,
}

/// The files for the user interface and the tools, and all that they depend on.
struct CachedFiles {
    todos: Arc<TodoTree>,
    files: Arc<FileList>,
    tickets: Arc<TicketList>,
    mails: Arc<MailList>,
    view: Arc<PrinterView>,
}

/// The mails for the user interface, and all that they depend on.
struct CachedMails {
    mails: Arc<MailList>,
    files: Arc<PrinterView>,
    view: Arc<MailsView>,
}

/// The tickets for the user interface, and all that they depend on. `files` changes with each mail.
struct CachedTickets {
    tickets: Arc<TicketList>,

    files: Arc<PrinterView>,
    todos: Arc<TodoTree>,
    handler: Option<AgentId>,
    team_lead: Option<AgentId>,
    view: Arc<TicketsView>,
}

/// The state that comes from the disk.
pub(crate) struct Loaded {
    pub rack: crate::rack_store::Rack,
    pub file: FloorFile,
    pub todos: TodoTree,
    pub mails: MailList,
    pub tickets: TicketList,
    pub files: Arc<FileList>,
    pub files_folder: PathBuf,
    pub agents: Vec<Agent>,
}

impl State {
    pub fn new(id: FloorId, path: PathBuf, loaded: Loaded, idle_sleep: Duration) -> Self {
        let Loaded {
            rack,
            file,
            todos,
            mails,
            tickets,
            files,
            files_folder,
            mut agents,
        } = loaded;
        agents.sort_by_key(|agent| agent.id);
        let todos = Arc::new(todos);
        let tickets = Arc::new(tickets);
        let mails = Arc::new(mails);

        let questions = agents.iter().filter_map(|agent| agent.question.as_ref());
        let last_question = questions.map(|question| question.id).max();
        let mut state = Self {
            rack,
            id,
            path: path.clone(),
            agents,
            selected: file.selected,
            last_agent: file.last_agent,
            last_message: file.last_message,
            last_question,
            todos: Arc::clone(&todos),
            saved_todos: Arc::clone(&todos),
            saved_tickets: Arc::clone(&tickets),
            tickets,
            tickets_view: None,
            saved_mails: Arc::clone(&mails),
            mails,
            mails_view: None,
            reports_key: None,
            saved_files: Arc::clone(&files),
            files,
            files_view: None,
            files_folder,
            last_file: None,
            reserved_tickets: BTreeSet::new(),
            presets: file.prompt_presets,
            events: EventQueue::default(),
            hooks: VecDeque::new(),
            notices: Vec::new(),
            effects: Vec::new(),
            probes: Vec::new(),
            old_files: Vec::new(),
            old_transcripts: Vec::new(),
            change: 1,
            saved_change: 0,
            save_error: None,
            urgent: false,
            marks: BTreeMap::new(),
            last_mark: 0,
            view: Arc::new(FloorView {
                floor: id,
                path,
                revision: 0,
                selected: None,
                agents: Vec::new(),
                todos,
                tickets: Arc::default(),
                mails: Arc::default(),
                printer: Arc::default(),
                presets: Vec::new(),
                browser_issue: None,
                availability_checks: false,
                machines: Arc::new(MachinesView::default()),
                restart_offer: Vec::new(),
            }),
            view_change: 0,
            tools_version: 0,
            dismissed_tools: 0,
            idle_sleep,
            closing: false,
            next_second: Instant::now(),
        };
        state.update_reporting();
        state
    }

    pub fn agents(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().filter(|agent| !agent.leaving)
    }

    pub fn ids(&self) -> Vec<AgentId> {
        self.agents().map(|agent| agent.id).collect()
    }

    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents().find(|agent| agent.id == id)
    }

    /// Also true for an agent that leaves.
    pub fn has_agent(&self, id: AgentId) -> bool {
        self.agents.iter().any(|agent| agent.id == id)
    }

    /// An agent for a change that the view or the disk can show.
    pub fn agent_mut(&mut self, id: AgentId) -> Option<&mut Agent> {
        self.touch();
        self.quiet_mut(id).filter(|agent| !agent.leaving)
    }

    /// An agent for a change of internal values only. It also finds an agent that leaves.
    pub fn quiet_mut(&mut self, id: AgentId) -> Option<&mut Agent> {
        self.agents.iter_mut().find(|agent| agent.id == id)
    }

    pub fn touch(&mut self) {
        self.change += 1;
    }

    /// A text for the user that does not belong to an agent.
    pub fn notice(&mut self, text: String) {
        if !self.notices.contains(&text) {
            if self.notices.len() == NOTICE_LIMIT {
                self.notices.remove(0);
            }
            self.notices.push(text);
        }
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn emit(&mut self, agent: AgentId, activity: Activity) {
        self.events.push(agent, activity);
    }

    pub fn name_of(&self, id: AgentId) -> Option<String> {
        self.agent(id).map(|agent| agent.name.clone())
    }

    pub fn author(&self, id: AgentId) -> Result<MailAuthor, String> {
        let name = self.name_of(id).ok_or(text::UNKNOWN_AGENT)?;
        Ok(MailAuthor::Agent { id, name })
    }

    pub fn record_todo_event(
        &mut self,
        todo: TodoId,
        at: i64,
        author: MailAuthor,
        kind: TodoEventKind,
    ) {
        Arc::make_mut(&mut self.todos).record_events(todo, [TodoEvent { at, author, kind }]);
    }

    pub fn set_peer_state(&mut self, agent: AgentId, record: Option<RecordId>, new: ToolState) {
        if let (Some(agent), Some(record)) = (self.agent_mut(agent), record) {
            agent.transcript.update(record, |body| {
                if let RecordBody::PeerOut(peer) | RecordBody::PeerIn(peer) = body {
                    peer.state = new;
                }
            });
        }
    }

    pub fn named_todo_files(
        &self,
        ids: &[FileId],
        present: &[Attachment],
    ) -> Result<Vec<Attachment>, TodoError> {
        if ids.len() > office_core::todo::ATTACHMENT_LIMIT {
            return Err(TodoError::FileLimit);
        }
        let mut files: Vec<Attachment> = Vec::new();
        for &id in ids {
            if files.iter().any(|file| file.file == id) {
                return Err(TodoError::DuplicateFile);
            }
            let file = self.files.get(id).ok_or(TodoError::FileNotFound)?;
            let name = match present.iter().find(|attachment| attachment.file == id) {
                Some(attachment) => attachment.name.clone(),
                None => attachment_name(&file.name, |name| {
                    files.iter().all(|file| file.name != name)
                        && present
                            .iter()
                            .all(|file| file.name != name || !ids.contains(&file.file))
                }),
            };
            files.push(Attachment { name, file: id });
        }
        Ok(files)
    }

    pub fn todo_attachments(
        &self,
        target: TodoTarget,
        replace: bool,
    ) -> Result<&[Attachment], TodoError> {
        match target {
            TodoTarget::New { .. } => Ok(&[]),
            TodoTarget::Todo(id) => {
                let todo = self.todos.get(id).ok_or(TodoError::NotFound)?;
                Ok(if replace { &[] } else { &todo.record.files })
            }
        }
    }

    pub fn attach_to_todo(
        &mut self,
        target: TodoTarget,
        form: TodoForm,
        copies: &[Copied],
        owner: &FileOwner,
    ) -> Result<Option<TodoId>, TodoError> {
        // Tool calls supply a complete replacement; the user form supplies additions and removals.
        let present = self
            .todo_attachments(target, *owner != FileOwner::User)?
            .to_vec();
        let origin = owner.id();
        let agent = match owner {
            FileOwner::Agent { id, .. } => Some(*id),
            _ => None,
        };
        form.check(&present)?;
        let hook_count = self.hooks.len();
        let ids = self.attached(&form.attach, copies, origin);
        let change = form.change(target, &present, ids, agent);
        let author = match owner {
            FileOwner::User => MailAuthor::User,
            FileOwner::Agent { id, name } => MailAuthor::Agent {
                id: *id,
                name: name.clone(),
            },
            FileOwner::Source(name) => MailAuthor::External(name.clone()),
        };
        let result = self.change_todos(change, author);
        if result.is_err() {
            self.hooks.truncate(hook_count);
        }
        result
    }

    pub fn change_todos(
        &mut self,
        change: TodoChange,
        author: MailAuthor,
    ) -> Result<Option<TodoId>, TodoError> {
        let origin = author.id();
        let created = matches!(change, TodoChange::Create { .. });
        let mut removed_items = Vec::new();
        let mut files_changed = false;
        let mut changed = None;
        match &change {
            TodoChange::Delete { id, .. } => {
                for todo in self.todos.subtree(*id) {
                    files_changed |= !todo.record.files.is_empty();
                    removed_items.push(self.todos.json(todo, true));
                }
            }
            TodoChange::Update { id, .. } | TodoChange::Claim { id, .. } => {
                if let Some(todo) = self.todos.get(*id) {
                    changed = Some((*id, todo.record.clone()));
                }
            }
            _ => {}
        }
        if let TodoChange::Create { fields, .. } | TodoChange::Update { fields, .. } = &change
            && let Some(files) = &fields.files
        {
            if files.iter().any(|file| self.files.get(file.file).is_none()) {
                return Err(TodoError::FileNotFound);
            }
            files_changed = true;
        }
        let assignee = match &change {
            TodoChange::Create { fields, .. } | TodoChange::Update { fields, .. } => {
                fields.assigned_to.flatten()
            }
            TodoChange::Claim { agent, .. } => Some(*agent),
            _ => None,
        };
        if assignee.is_some_and(|agent| self.agent(agent).is_none()) {
            return Err(TodoError::AssigneeNotFound);
        }
        let removed = match &change {
            TodoChange::Delete { id, .. } => self.removed_works(*id)?,
            _ => Vec::new(),
        };
        let result = Arc::make_mut(&mut self.todos).apply(change)?;
        let old = changed.as_ref().map(|(_, record)| record);
        if (created || old.is_some())
            && let Some(todo) = result.and_then(|id| self.todos.get(id))
        {
            let at = time::now();
            let events = todo_changes(old, &todo.record, |id| {
                let name = self
                    .agents
                    .iter()
                    .find(|agent| agent.id == id)
                    .map_or_else(|| format!("Agent #{id}"), |agent| agent.name.clone());
                TodoAssignee { id, name }
            })
            .into_iter()
            .map(|kind| TodoEvent {
                at,
                author: author.clone(),
                kind,
            });
            let id = todo.id();
            Arc::make_mut(&mut self.todos).record_events(id, events);
        }
        self.touch();
        self.log_tickets(origin);
        if files_changed {
            self.settle_files();
        }
        for item in removed_items {
            self.hook(HookEvent::TodoDeleted, origin, item);
        }
        let event_id = changed.as_ref().map(|(id, _)| *id).or(result);
        if let Some(todo) = event_id.and_then(|id| self.todos.get(id)) {
            if let Some((id, old)) = changed {
                if todo.id() == id && todo.record != old {
                    let event = if todo.record.status == TodoStatus::Completed
                        && old.status != TodoStatus::Completed
                    {
                        HookEvent::TodoCompleted
                    } else {
                        HookEvent::TodoUpdated
                    };
                    self.hook(event, origin, self.todos.json(todo, true));
                }
            } else if created {
                self.hook(HookEvent::TodoCreated, origin, self.todos.json(todo, true));
            }
        }
        self.drop_works(removed);
        Ok(result)
    }

    pub fn hook(&mut self, event: HookEvent, origin: &'static str, item: Value) {
        if self.hooks.len() == hooks::QUEUE {
            return;
        }
        self.hooks.push_back(Hook {
            change: self.change,
            event,
            origin,
            at: time::now(),
            item,
        });
    }

    pub fn take_hooks(&mut self) -> Vec<Hook> {
        let saved = self
            .hooks
            .iter()
            .take_while(|hook| hook.change <= self.saved_change)
            .count();
        self.hooks.drain(..saved).collect()
    }

    /// The to-dos on the disk.
    pub fn saved_todos(&self) -> &TodoTree {
        &self.saved_todos
    }

    /// The mark tells if the changes until now are on the disk.
    pub fn new_mark(&mut self) -> u64 {
        self.last_mark += 1;
        self.marks.insert(
            self.last_mark,
            SaveMark {
                change: self.change,
                saved: (self.change <= self.saved_change).then_some(true),
            },
        );
        self.urgent = true;
        self.last_mark
    }

    /// `None`: the save did not run yet. After a result the mark is gone.
    pub fn take_mark(&mut self, mark: u64) -> Option<bool> {
        let saved = self
            .marks
            .get(&mark)
            .map_or(Some(false), |mark| mark.saved)?;
        self.marks.remove(&mark);
        Some(saved)
    }

    /// The last save had an error, so the state can go back to the one on the disk.
    pub fn save_fails(&self) -> bool {
        self.save_error.is_some()
    }

    pub fn needs_save(&self) -> bool {
        self.change != self.saved_change
    }

    pub fn snapshot(&mut self) -> Snapshot {
        self.urgent = false;
        let mut transcripts = Vec::new();
        let mut texts = BTreeMap::new();
        let closing = self.closing;
        for agent in &mut self.agents {
            if agent.leaving {
                continue;
            }
            texts.insert(draft_file(agent.id), agent.draft.clone());
            texts.insert(unsent_file(agent.id), agent.unsent());
            let waits = agent.turn.is_busy()
                && !closing
                && agent.transcript_saved.elapsed() < TRANSCRIPT_INTERVAL;
            if agent.transcript.has_unsaved() && !waits {
                agent.transcript_saved = Instant::now();
                transcripts.push((agent.id, agent.transcript.take_unsaved()));
            }
        }
        let leaving = self
            .agents
            .iter()
            .filter(|agent| agent.leaving)
            .map(|agent| TodoAssignee {
                id: agent.id,
                name: agent.name.clone(),
            })
            .collect();
        let agents: Vec<AgentRecord> = self.agents().map(Agent::save).collect();
        Snapshot {
            at: time::now(),
            jobs: self.rack.snapshot(self.agents()),
            change: self.change,
            floor: FloorFile {
                version: VERSION,
                selected: self.selected,
                last_agent: self.last_agent,
                last_message: self.last_message,
                agents,
                prompt_presets: self.presets.clone(),
            },
            todos: Arc::clone(&self.todos),
            files: Arc::clone(&self.files),
            mails: Arc::clone(&self.mails),
            tickets: Arc::clone(&self.tickets),
            leaving,
            transcripts,
            texts,
            old_files: std::mem::take(&mut self.old_files),
            old_transcripts: std::mem::take(&mut self.old_transcripts),
        }
    }

    /// A transcript that was not saved because its turn ran.
    pub fn flush_transcripts(&mut self) {
        let due = |agent: &Agent| {
            let old = agent.transcript_saved.elapsed() >= TRANSCRIPT_INTERVAL;
            agent.transcript.has_unsaved() && (old || !agent.turn.is_busy())
        };
        if !self.needs_save() && self.agents.iter().any(due) {
            self.touch();
        }
    }

    pub fn saved(&mut self, saved: Saved) {
        let Saved {
            at,
            change,
            todos,
            files,
            mails,
            tickets,
            leaving,
        } = saved;
        self.saved_change = change;
        self.save_error = None;
        self.saved_todos = todos;
        self.saved_files = files;
        self.saved_mails = mails;
        self.saved_tickets = tickets;
        for mark in self.marks.values_mut() {
            if mark.change <= change {
                mark.saved.get_or_insert(true);
            }
        }
        for agent in leaving {
            Arc::make_mut(&mut self.saved_todos).unassign(&agent, at);
            self.remove_agent(agent, at);
        }
    }

    /// The disk has the old state, so the to-dos, the tickets, the mails and the files go back to it.
    pub fn not_saved(&mut self, error: &str) {
        self.hooks.clear();
        for mark in self.marks.values_mut() {
            mark.saved.get_or_insert(false);
        }
        if self.save_error.as_deref() != Some(error) {
            // The saver tries again each second. One notice is enough.
            self.save_error = Some(error.to_owned());
            self.notice(format!("Could not save the floor: {error}"));
        }
        if self.todos != self.saved_todos {
            self.todos = Arc::clone(&self.saved_todos);
            self.notice(text::NOT_SAVED.to_owned());
        }
        if self.tickets != self.saved_tickets {
            self.tickets = Arc::clone(&self.saved_tickets);
            self.notice(text::TICKETS_NOT_SAVED.to_owned());
        }
        if self.mails != self.saved_mails {
            self.mails = Arc::clone(&self.saved_mails);
            self.notice(text::MAILS_NOT_SAVED.to_owned());
        }
        if self.files != self.saved_files {
            self.files = Arc::clone(&self.saved_files);
            self.notice(text::FILES_NOT_SAVED.to_owned());
        }
        let mut stays = false;
        for agent in &mut self.agents {
            stays |= std::mem::take(&mut agent.leaving);
        }
        if stays {
            self.notice(text::DELETE_NOT_SAVED.to_owned());
        }
        self.touch();
    }

    pub fn add_agent(&mut self, agent: Agent) {
        self.touch();
        self.agents.push(agent);
        self.agents.sort_by_key(|agent| agent.id);
    }

    /// The disk does not have the agent any more.
    fn remove_agent(&mut self, assignee: TodoAssignee, at: i64) {
        let id = assignee.id;
        let Some(index) = self.agents.iter().position(|agent| agent.id == id) else {
            return;
        };
        self.abandon_jobs(id);
        let agent = self.agents.remove(index);
        Arc::make_mut(&mut self.todos).unassign(&assignee, at);
        self.old_files
            .extend(agent.jobs.iter().map(|job| job_log_file(id, job.id)));
        self.old_files.extend([draft_file(id), unsent_file(id)]);
        self.old_transcripts.push(id);
        self.touch();
    }

    pub fn free_desk(&self) -> Option<Desk> {
        // An agent that leaves has its desk until the save.
        Desk::all().find(|desk| self.agents.iter().all(|agent| agent.desk != *desk))
    }

    pub fn desk_is_free(&self, desk: Desk) -> bool {
        self.agents.iter().all(|agent| agent.desk != desk)
    }

    pub fn is_in_tree(&self, agent: AgentId, root: AgentId) -> bool {
        let mut next = Some(agent);
        for _ in 0..=self.agents.len() {
            match next {
                Some(id) if id == root => return true,
                Some(id) => next = self.agent(id).and_then(|agent| agent.parent),
                None => return false,
            }
        }
        false
    }

    /// Stop all work. The queues, the questions and the running jobs stay in the saved state.
    pub fn close(&mut self) -> Vec<JoinHandle<()>> {
        self.closing = true;
        for job in &mut self.rack.user_jobs {
            job.interrupt();
        }
        for id in self.ids() {
            self.release_claim(id);
            self.release_ticket(id);
            self.abandon_jobs(id);
            let away = self.agent(id).is_some_and(|agent| agent.away.is_some());
            let process = if away {
                ProcessState::Failed
            } else {
                ProcessState::Sleeping
            };
            self.stop(id, process, None);
            if let Some(agent) = self.agent_mut(id) {
                for side in std::mem::take(&mut agent.side_questions) {
                    agent.transcript.end(side.record);
                }
            }
        }
        self.take_endings()
    }

    /// The processes that still end.
    pub fn take_endings(&mut self) -> Vec<JoinHandle<()>> {
        let endings = self.agents.iter_mut().map(|agent| agent.ending.take());
        endings.flatten().collect()
    }

    /// Give the new tools to the agents. An agent with work restarts after it.
    pub fn restart_agents(&mut self) {
        for id in self.restart_offer() {
            if let Some(agent) = self.agent_mut(id) {
                agent.restart = true;
            }
        }
    }

    pub fn work(&self) -> FloorWork {
        let count = |test: fn(&Agent) -> bool| self.agents().filter(|agent| test(agent)).count();
        let jobs: usize = self
            .agents()
            .map(|agent| {
                agent
                    .jobs
                    .iter()
                    .filter(|job| job.state.is_active())
                    .count()
            })
            .sum();
        FloorWork {
            working_agents: count(|agent| agent.is_working()) as u32, // At most one for each desk.
            background_jobs: (jobs + self.rack.active().count()) as u32,
            questions: count(|agent| agent.question.is_some()) as u32,
        }
    }

    /// No process and no work: the floor can go without a loss.
    pub fn is_asleep(&self) -> bool {
        self.effects.is_empty()
            && self.rack.active().next().is_none()
            && self.agents.iter().all(|agent| {
                !agent.leaving
                    && agent.session_live.is_none()
                    && !agent.is_working()
                    && agent.check.is_none()
                    && !agent.has_active_jobs()
                    && agent.side_questions.is_empty()
            })
    }

    /// Agents that do not know the newest tools.
    pub fn restart_offer(&self) -> Vec<AgentId> {
        self.agents()
            .filter(|agent| {
                agent
                    .listed_tools
                    .is_some_and(|version| version < self.tools_version)
                    && self.tools_version > self.dismissed_tools
                    && !agent.restart
            })
            .map(|agent| agent.id)
            .collect()
    }

    pub fn view(
        &mut self,
        machines: &Arc<MachinesView>,
        browser_issue: Option<&str>,
    ) -> Arc<FloorView> {
        let same = self.view_change == self.change
            && Arc::ptr_eq(&self.view.machines, machines)
            && self.view.browser_issue.as_deref() == browser_issue;
        if same {
            return Arc::clone(&self.view);
        }
        self.view_change = self.change;
        let printer = self.view_printer();
        let tickets = self.view_tickets(&printer);
        let mails = self.view_mails(&printer);

        let agents: Vec<AgentView> = self.agents().map(Agent::view).collect();
        let mut view = FloorView {
            floor: self.id,
            path: self.path.clone(),
            revision: self.view.revision,
            selected: self.selected,
            availability_checks: agents.iter().any(|agent| agent.summary.checking),
            agents,
            todos: Arc::clone(&self.todos),
            tickets,
            mails,
            printer,
            presets: self.presets.clone(),
            browser_issue: browser_issue.map(str::to_owned),
            machines: Arc::clone(machines),
            restart_offer: self.restart_offer(),
        };
        if view != *self.view || view.revision == 0 {
            view.revision += 1;
        }
        self.view = Arc::new(view);
        Arc::clone(&self.view)
    }

    /// The files with their uses. The result is new only after a change.
    pub fn view_printer(&mut self) -> Arc<PrinterView> {
        if let Some(cached) = &self.files_view
            && Arc::ptr_eq(&cached.files, &self.files)
            && Arc::ptr_eq(&cached.todos, &self.todos)
            && Arc::ptr_eq(&cached.tickets, &self.tickets)
            && Arc::ptr_eq(&cached.mails, &self.mails)
        {
            return Arc::clone(&cached.view);
        }
        let view = PrinterView::with_todos(
            &self.files,
            &self.tickets,
            &self.mails,
            &self.todos,
            &self.files_folder,
        );
        let view = Arc::new(view);
        self.files_view = Some(CachedFiles {
            todos: Arc::clone(&self.todos),
            files: Arc::clone(&self.files),
            tickets: Arc::clone(&self.tickets),
            mails: Arc::clone(&self.mails),
            view: Arc::clone(&view),
        });
        view
    }

    /// The mails with their files. The result is new only after a change.
    fn view_mails(&mut self, printer: &Arc<PrinterView>) -> Arc<MailsView> {
        if let Some(cached) = &self.mails_view
            && Arc::ptr_eq(&cached.mails, &self.mails)
            && Arc::ptr_eq(&cached.files, printer)
        {
            return Arc::clone(&cached.view);
        }
        let view = Arc::new(MailsView::new(&self.mails, printer));
        self.mails_view = Some(CachedMails {
            mails: Arc::clone(&self.mails),
            files: Arc::clone(printer),
            view: Arc::clone(&view),
        });
        view
    }

    /// All messages of this mail are on the disk.
    pub fn is_saved(&self, mail: &Mail) -> bool {
        self.saved_mails
            .get(mail.id)
            .is_some_and(|saved| saved.messages.len() == mail.messages.len())
    }

    /// The ID for a file that is on its way to the printer.
    pub fn reserve_file(&mut self) -> Result<FileId, FileError> {
        let id = self.files.next_id(self.last_file)?;
        self.last_file = Some(id);
        Ok(id)
    }

    /// Index the copied files and return a Printer ID for each attachment.
    pub fn attached(
        &mut self,
        new: &[NewAttachment],
        copies: &[Copied],
        origin: &'static str,
    ) -> Vec<FileId> {
        let mut added = if copies.is_empty() {
            Vec::new()
        } else {
            self.add_files(copies, false, origin)
        }
        .into_iter();
        new.iter()
            .filter_map(|file| match file.data {
                AttachmentData::Printer(id) => Some(id),
                AttachmentData::New(_) => added.next(),
            })
            .collect()
    }

    /// Put copies into the index. The result has their IDs in the same order. The entry of a repeated file stays,
    /// so its new copy has no entry then.
    pub fn add_files(&mut self, new: &[Copied], keep: bool, origin: &'static str) -> Vec<FileId> {
        let files = Arc::make_mut(&mut self.files);
        let mut added = Vec::new();
        let ids = new.iter().map(|Copied { file, lost }| {
            let twin = files.twin(file).map(|twin| twin.id);
            if let Some(twin) = twin.filter(|twin| Some(*twin) != *lost)
                && files.renew(twin, file.at).is_ok()
            {
                if keep {
                    let _ = files.keep(twin, true, file.at);
                }
                return twin;
            }
            let mut file = file.clone();
            file.kept |= keep;
            let id = file.id;
            added.push(id);
            files.add(file);
            id
        });
        let ids = ids.collect();
        self.touch();
        if !added.is_empty() {
            let printer = self.view_printer();
            for id in added {
                if let Some(file) = printer.get(id) {
                    self.hook(HookEvent::FileAdded, origin, file.detail_json());
                }
            }
        }
        ids
    }

    pub fn change_files(&mut self, change: FileChange) -> Result<(), FileError> {
        match change {
            FileChange::Delete { file } => {
                let in_tickets = self.tickets.uses(file) || self.saved_tickets.uses(file);
                let in_todos = self
                    .todos
                    .files()
                    .chain(self.saved_todos.files())
                    .any(|id| id == file);
                if in_tickets || in_todos || self.mails.uses(file) || self.saved_mails.uses(file) {
                    return Err(FileError::InUse);
                }
                Arc::make_mut(&mut self.files).delete(file)?;
            }
            FileChange::Keep { file, kept } => {
                Arc::make_mut(&mut self.files).keep(file, kept, time::now())?;
            }
        }
        self.touch();
        Ok(())
    }

    /// Find the files that lost their last use.
    pub fn settle_files(&mut self) {
        if self
            .files
            .settle(&self.tickets, &self.mails, &self.todos, time::now())
        {
            self.touch();
        }
    }

    /// Files without a use go away when their time is over.
    pub fn expire_files(&mut self) {
        // The list goes back to the one on the disk with each try.
        if self.save_fails() {
            return;
        }
        self.settle_files();
        for file in self.files.expired(time::now()) {
            // A ticket or a mail on the disk can still use it. The next second tries again.
            let _ = self.change_files(FileChange::Delete { file });
        }
    }

    /// The tickets with their status. The result is new only after a change.
    fn view_tickets(&mut self, printer: &Arc<PrinterView>) -> Arc<TicketsView> {
        let handler = self.ticket_handler();
        let team_lead = self.team_lead().map(|agent| agent.id);
        if let Some(cached) = &self.tickets_view
            && Arc::ptr_eq(&cached.tickets, &self.tickets)
            && Arc::ptr_eq(&cached.todos, &self.todos)
            && Arc::ptr_eq(&cached.files, printer)
            && cached.handler == handler
            && cached.team_lead == team_lead
        {
            return Arc::clone(&cached.view);
        }
        let view = Arc::new(TicketsView::new(
            &self.tickets,
            &self.todos,
            &self.mails,
            printer,
            handler,
            team_lead,
        ));
        self.tickets_view = Some(CachedTickets {
            tickets: Arc::clone(&self.tickets),
            files: Arc::clone(printer),
            todos: Arc::clone(&self.todos),
            handler,
            team_lead,
            view: Arc::clone(&view),
        });
        view
    }
}
