//! One live floor: the state behind a mutex, its tasks, and the interfaces for the user and the tools.
//! No function does I/O or waits while it holds the lock.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use office_core::agent::AgentError;
use office_core::api::{
    AgentForm, Command, FloorApi, FloorView, FloorWork, MachineChange, Outcome,
};
use office_core::content::{Content, Skill, SkillId};
use office_core::event::{Activity, EventBatch};
use office_core::floor::{FILE_RETENTION_SECONDS, PresentedFile, job_log_file};
use office_core::harness::Harness;
use office_core::host::{AgentEdit, AgentEntry, FloorHost, PresentKind, TicketResult};
use office_core::ids::{AgentId, FloorId, JobId, MessageId, QuestionId, TicketId, TodoId};
use office_core::job::{JobOutput, JobView};
use office_core::machine::MachinesView;
use office_core::question::QuestionItem;
use office_core::resources::Resources;
use office_core::settings::FloorSettings;
use office_core::state::{Folders, StateFolder, StateLock, resolve};
use office_core::ticket::{TicketError, TicketForm, TicketList, TicketSource};
use office_core::time;
use office_core::todo::{TodoChange, TodoTree};
use office_core::transcript::TranscriptView;
use office_harnesses::environment::Environment;
use office_harnesses::fork;
use office_harnesses::launch;
use office_harnesses::probe::Probe;
use office_harnesses::protocol::McpAccess;
use office_harnesses::session::{Session, SessionOptions, StartError};
use office_machines::{MachineOptions, Machines, TrustStore};
use office_mcp::Server;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::jobs;
use crate::saver::Saver;
use crate::state::{Effect, ProbeKey, SideRequest, StartRequest, State};
use crate::store::Opened;
use crate::text;
use crate::ticket_files;

const TICK: Duration = Duration::from_millis(250);
/// Many events of a fast harness make one step.
const TICK_PAUSE: Duration = Duration::from_millis(5);
const SAVE_PAUSE: Duration = Duration::from_millis(250);
const SAVE_RETRY: Duration = Duration::from_secs(1);
const SAVE_WAIT: Duration = Duration::from_secs(30);
/// The last save tries again some times before the floor gives up.
const LAST_SAVES: usize = 3;
const FILE_CHECK: Duration = Duration::from_secs(1);
/// The end of all processes and tasks at the close.
const CLOSE_TIME: Duration = Duration::from_secs(10);
const PATH_LIMIT: usize = 16;
const TEMPORARY_FOLDER: &str = "/tmp";
const TEMPORARY_VARIABLE: &str = "TMPDIR";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Open,
    /// No new work.
    Closing,
    /// Only the last save is left.
    Saving,
}

/// What is the same for all floors.
#[derive(Clone)]
pub(crate) struct Common {
    pub folders: Folders,
    pub trust: TrustStore,
    pub resources: Resources,
    pub environment: Environment,
    pub runtime: Handle,
    pub idle_sleep: Duration,
    /// Why this app has no browser review.
    pub browser_issue: Arc<dyn Fn() -> Option<&'static str> + Send + Sync>,
}

pub(crate) struct Shared {
    me: Weak<Shared>,
    pub id: FloorId,
    pub project: PathBuf,
    pub folder: StateFolder,
    pub environment: Environment,
    common: Common,
    content: Content,
    machines: Arc<Machines>,
    machines_view: Mutex<(Option<u64>, Arc<MachinesView>)>,
    /// The address of the MCP server.
    url: String,

    state: Mutex<State>,
    /// A save ended.
    saved: Condvar,
    tick: Notify,
    save: Notify,
    /// Somebody waits for the save.
    urgent: Notify,
    stage: watch::Sender<Stage>,
    /// One process of an agent at a time.
    starts: Mutex<BTreeMap<AgentId, Arc<tokio::sync::Mutex<()>>>>,
    tasks: Mutex<JoinSet<()>>,
    saver: Mutex<Option<JoinHandle<Result<(), String>>>>,
}

/// A panic in another thread must not stop the floor.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Start the server and the tasks of a floor. It starts no harness without work.
    pub async fn open(
        id: FloorId,
        project: PathBuf,
        opened: Opened,
        common: Common,
    ) -> Result<Arc<Self>, String> {
        let server = Server::bind()
            .await
            .map_err(|error| format!("Could not start the MCP server: {error}"))?;
        let Opened {
            loaded,
            saver,
            lock: state_lock,
            notices,
        } = opened;
        let mut state = State::new(id, project.clone(), loaded, common.idle_sleep);
        notices.into_iter().for_each(|text| state.notice(text));
        let shared = Arc::new_cyclic(|me: &Weak<Self>| {
            let notify = me.clone();
            let machines = Machines::new(MachineOptions {
                project: project.clone(),
                trust: common.trust.clone(),
                environment: common.environment.clone(),
                runtime: common.runtime.clone(),
                notify: Arc::new(move |text| {
                    if let Some(shared) = notify.upgrade() {
                        shared.lock().notice(text);
                    }
                }),
            });
            Self {
                me: me.clone(),
                id,
                folder: saver.folder.clone(),
                environment: common.environment.clone(),
                content: Content::new(&common.folders, &common.resources),
                machines: Arc::new(machines),
                machines_view: Mutex::default(),
                url: server.url(),
                state: Mutex::new(state),
                saved: Condvar::new(),
                tick: Notify::new(),
                save: Notify::new(),
                urgent: Notify::new(),
                stage: watch::Sender::new(Stage::Open),
                starts: Mutex::default(),
                tasks: Mutex::default(),
                saver: Mutex::default(),
                project,
                common,
            }
        });
        shared.machines.open();
        let host: Arc<dyn FloorHost> = shared.clone();
        let serve = server.serve(host, Arc::clone(&shared.machines));
        let closed = shared.closed();
        shared.spawn(async move {
            tokio::select! {
                () = serve => {}
                () = closed => {}
            }
        });
        shared.spawn(Arc::clone(&shared).tick());
        shared.spawn(Arc::clone(&shared).watch_tools());
        let saving = Arc::clone(&shared).save(saver, state_lock);
        *lock(&shared.saver) = Some(shared.common.runtime.spawn(saving));
        shared.save.notify_one();
        Ok(shared)
    }

    /// Only for a read or for a change that needs no task.
    pub fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Change the state, then run what the change needs.
    pub fn with<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let result = self.change(change);
        self.tick.notify_one();
        result
    }

    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        // The end of a process needs the runtime, also in the thread of the user interface.
        let _runtime = self.common.runtime.enter();
        let (result, effects, save, urgent) = {
            let mut state = self.lock();
            let result = change(&mut state);
            let effects = std::mem::take(&mut state.effects);
            (result, effects, state.needs_save(), state.urgent)
        };
        for effect in effects {
            self.run(effect);
        }
        if save {
            self.save.notify_one();
        }
        if urgent {
            self.urgent.notify_one();
        }
        result
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = lock(&self.tasks);
        // Release the memory of tasks that ended.
        while tasks.try_join_next().is_some() {}
        tasks.spawn_on(task, &self.common.runtime);
    }

    /// It ends when the floor closes.
    fn closed(&self) -> impl Future<Output = ()> + Send + use<> {
        let mut stage = self.stage.subscribe();
        async move {
            // An error means that the floor is gone.
            let _ = stage.wait_for(|stage| *stage != Stage::Open).await;
        }
    }

    fn run(&self, effect: Effect) {
        let Some(me) = self.me.upgrade() else { return };
        match effect {
            Effect::Start(request) => self.spawn(me.start(request)),
            Effect::Probe(key) => self.spawn(me.probe(key)),
            Effect::Side(request) => self.spawn(me.side(request)),
        }
    }

    async fn start(self: Arc<Self>, request: StartRequest) {
        let StartRequest {
            agent,
            run,
            config,
            open,
            credential,
            after,
        } = request;
        let turn = Arc::clone(lock(&self.starts).entry(agent).or_default());
        let turn = turn.lock_owned().await;
        if let Some(after) = after {
            // An error means that the task of the old process is gone too.
            let _ = after.await;
        }
        // A start that nobody wanted any more can have left a process.
        let (current, late) = {
            let mut state = self.lock();
            let agent = state.quiet_mut(agent);
            agent.map_or((false, None), |agent| {
                (agent.run == run, agent.ending.take())
            })
        };
        if let Some(late) = late {
            let _ = late.await;
        }
        if !current {
            return;
        }
        let harness = config.harness();
        let options = SessionOptions {
            config,
            cwd: self.project.clone(),
            open,
            mcp: Some(McpAccess {
                url: self.url.clone(),
                credential,
            }),
            resources: self.common.resources.clone(),
            environment: self.environment.clone(),
        };
        let started = tokio::task::spawn_blocking(move || Session::start(options)).await;
        let started = started.unwrap_or_else(|error| {
            Err(StartError::Process {
                harness: harness.label(),
                reason: error.to_string(),
            })
        });
        let events = self.with(|state| state.started(agent, run, started));
        drop(turn);
        let Some(mut events) = events else { return };
        while let Some(event) = events.recv().await {
            if !self.with(|state| state.received(agent, run, event)) {
                return;
            }
        }
    }

    async fn probe(self: Arc<Self>, key: ProbeKey) {
        let models = key.model.iter().cloned().collect();
        let mut probe = Probe::new(key.harness, models, self.project.clone());
        probe.environment = self.environment.clone();
        let closed = self.closed();
        tokio::select! {
            account = probe.run(|| ()) => {
                self.with(|state| state.account_checked(&key, &account));
            }
            () = closed => {}
        }
    }

    async fn side(self: Arc<Self>, request: SideRequest) {
        let question = fork::Question {
            session: SessionOptions {
                config: request.config,
                cwd: self.project.clone(),
                open: request.open,
                mcp: None,
                resources: self.common.resources.clone(),
                environment: self.environment.clone(),
            },
            text: request.text,
            time: fork::ANSWER_TIME,
        };
        let cancelled = async {
            // The other end goes away with the conversation.
            let _ = request.cancelled.await;
        };
        let answer = fork::ask(question, cancelled).await;
        let result = answer.result.map_err(|error| error.to_string());
        self.with(|state| {
            state.side_answered(request.agent, request.record, result);
            if let Some(warning) = answer.warning {
                state.notice(warning);
            }
        });
    }

    async fn tick(self: Arc<Self>) {
        let closed = self.closed();
        tokio::pin!(closed);
        let mut next_files = Instant::now();
        loop {
            self.change(State::step);
            if Instant::now() >= next_files {
                next_files = Instant::now() + FILE_CHECK;
                self.expire_files().await;
            }
            tokio::time::sleep(TICK_PAUSE).await;
            tokio::select! {
                () = self.tick.notified() => {}
                () = tokio::time::sleep(TICK) => {}
                () = &mut closed => return,
            }
        }
    }

    async fn watch_tools(self: Arc<Self>) {
        let mut tools = self.machines.tools_changed();
        let closed = self.closed();
        tokio::pin!(closed);
        loop {
            let version = *tools.borrow_and_update();
            self.with(|state| {
                state.tools_version = version;
                state.touch();
            });
            tokio::select! {
                changed = tools.changed() => if changed.is_err() { return },
                () = &mut closed => return,
            }
        }
    }

    /// Old files and lost temporary files leave the printer list.
    async fn expire_files(&self) {
        let files = self.lock().presented_files();
        if files.is_empty() {
            return;
        }
        let project = self.project.clone();
        let mut temporary = vec![PathBuf::from(TEMPORARY_FOLDER)];
        temporary.extend(self.environment.get(TEMPORARY_VARIABLE).map(PathBuf::from));
        let changes = tokio::task::spawn_blocking(move || {
            let now = time::now();
            files
                .into_iter()
                .filter_map(|(agent, file)| {
                    let at = file_time(&file, now, &project, &temporary);
                    (at != Some(file.at)).then_some((agent, file, at))
                })
                .collect::<Vec<_>>()
        })
        .await;
        if let Ok(changes) = changes
            && !changes.is_empty()
        {
            self.with(|state| state.update_files(changes));
        }
    }

    /// Write the state until the floor closes. The lock of the state folder ends with it.
    async fn save(self: Arc<Self>, mut saver: Saver, state_lock: StateLock) -> Result<(), String> {
        let mut stage = self.stage.subscribe();
        let mut last_tries = 0;
        loop {
            let last = *stage.borrow_and_update() == Stage::Saving;
            if !last {
                tokio::select! {
                    () = self.save.notified() => {}
                    _ = stage.changed() => continue,
                }
            }
            let snapshot = self.lock().snapshot();
            let saved = snapshot.saved();
            let written = tokio::task::spawn_blocking(move || {
                let result = saver.save(snapshot);
                (saver, result)
            })
            .await;
            let result = match written {
                Ok((back, result)) => {
                    saver = back;
                    result
                }
                Err(error) => return Err(format!("Could not save the floor: {error}")),
            };
            let failed = result.floor.is_some() || !result.others.is_empty();
            self.change(|state| {
                match &result.floor {
                    Some(error) => state.not_saved(error),
                    None => state.saved(saved),
                }
                result
                    .others
                    .iter()
                    .for_each(|error| state.notice(error.clone()));
            });
            self.saved.notify_all();
            self.tick.notify_one();
            if last {
                // Agents that left with this save still have files.
                let done = !failed && !self.lock().needs_save();
                last_tries += 1;
                if done || last_tries >= LAST_SAVES {
                    drop(state_lock);
                    let errors = result.floor.into_iter().chain(result.others);
                    let errors: Vec<String> = errors.collect();
                    return if errors.is_empty() {
                        Ok(())
                    } else {
                        Err(errors.join("\n"))
                    };
                }
                continue;
            }
            if failed {
                self.save.notify_one();
            }
            let pause = if failed { SAVE_RETRY } else { SAVE_PAUSE };
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = self.urgent.notified(), if !failed => {}
                _ = stage.changed() => {}
            }
        }
    }

    /// Stop all work, save, and release the folder and the port.
    pub async fn close(&self) -> Result<(), String> {
        let endings = self.change(State::close);
        // A second close waits for the same tasks.
        self.stage.send_if_modified(|stage| {
            let open = *stage == Stage::Open;
            if open {
                *stage = Stage::Closing;
            }
            open
        });
        let mut tasks = std::mem::take(&mut *lock(&self.tasks));
        let end = async {
            for ending in endings {
                let _ = ending.await;
            }
            self.machines.close().await;
            while tasks.join_next().await.is_some() {}
            // A start that was on its way can have left a process.
            let late = self.lock().take_endings();
            for ending in late {
                let _ = ending.await;
            }
        };
        let in_time = tokio::time::timeout(CLOSE_TIME, end).await.is_ok();
        self.stage.send_replace(Stage::Saving);
        let saver = lock(&self.saver).take();
        if let Some(saver) = saver {
            saver.await.map_err(|error| error.to_string())??;
        }
        if in_time {
            Ok(())
        } else {
            Err("Some processes of the floor did not end in time.".to_owned())
        }
    }

    pub fn work(&self) -> FloorWork {
        self.lock().work()
    }

    pub fn is_asleep(&self) -> bool {
        self.lock().is_asleep()
    }

    fn view(&self) -> Arc<FloorView> {
        let revision = self.machines.revision();
        let machines = {
            let mut cached = lock(&self.machines_view);
            if cached.0 != Some(revision) {
                *cached = (Some(revision), Arc::new(self.machines.view()));
            }
            Arc::clone(&cached.1)
        };
        let issue = (self.common.browser_issue)();
        self.lock().view(&machines, issue)
    }

    // Commands with a check of files. The check runs without the lock.

    fn check_harness(&self, harness: Harness) -> Result<(), String> {
        launch::check(harness, &self.common.resources, &self.environment)
            .map_err(|error| error.to_string())
    }

    fn check_new_skills(&self, skills: &[SkillId], known: &[SkillId]) -> Result<(), String> {
        let new = skills.iter().filter(|skill| !known.contains(skill));
        for skill in new {
            self.content
                .skill(skill)
                .ok_or_else(|| AgentError::Skills.to_string())?;
        }
        Ok(())
    }

    fn edit(&self, agent: AgentId, form: AgentForm) -> Result<Outcome, String> {
        let (config, known) = {
            let state = self.lock();
            let config = state.check_edit(agent, &form)?;
            let known = state
                .agent(agent)
                .map_or_else(Vec::new, |agent| agent.skills.clone());
            (config, known)
        };
        self.check_new_skills(&form.skills, &known)?;
        if let Some(config) = config {
            self.check_harness(config.harness())?;
        }
        self.with(|state| state.edit(agent, form))
    }

    fn change_machine(
        &self,
        id: &office_core::ids::MachineId,
        change: MachineChange,
    ) -> Result<(), String> {
        match change {
            MachineChange::Approve { hash } => self.machines.approve(id, &hash),
            MachineChange::Refuse => self.machines.refuse(id),
            MachineChange::Revoke => self.machines.revoke(id),
            MachineChange::Refresh => self.machines.refresh(id),
            MachineChange::Test { tool, arguments } => self.machines.test(id, &tool, &arguments),
            MachineChange::SetSecret { name, value } => {
                self.machines
                    .set_secret(id, &name, value.map(|value| value.0))
            }
        }
    }

    /// Wait for the disk. It must not run in the thread of the user interface.
    fn wait_saved(&self, mark: u64, error: &str) -> Result<(), String> {
        let end = Instant::now() + SAVE_WAIT;
        let mut state = self.lock();
        loop {
            match state.take_mark(mark) {
                Some(true) => return Ok(()),
                Some(false) => return Err(error.to_owned()),
                None => {}
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(error.to_owned());
            }
            state = self
                .saved
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

// The functions for tickets wait for the disk. They must not run in the thread of the user interface.
impl Shared {
    /// Make a ticket, and wait until it is on the disk.
    /// The same comment of the browser gives the same ticket again.
    pub fn create_ticket(
        &self,
        form: TicketForm,
        source: TicketSource,
    ) -> Result<TicketId, String> {
        let known = |state: &State| {
            let nonce = &source.page()?.nonce;
            state.tickets.of_comment(nonce).map(|ticket| ticket.id)
        };
        let reserved = self.change_ticket(|state| match known(state) {
            Some(known) => Ok(Err((known, state.new_mark()))),
            None => state.reserve_ticket(&form).map(Ok),
        })?;
        let id = match reserved {
            Ok(id) => id,
            Err((known, mark)) => {
                self.wait_saved(mark, text::TICKETS_NOT_SAVED)?;
                return Ok(known);
            }
        };
        let floor = self.folder.path();
        let mut copies = Vec::new();
        // An app that crashed can have left files there.
        let result = ticket_files::remove_all(floor, id)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                ticket_files::copy(floor, id, &form.attach, &mut copies, || self.is_closing())
            })
            .and_then(|()| {
                self.change_ticket(|state| {
                    // The same comment can arrive two times at the same moment.
                    let ticket = known(state).unwrap_or(id);
                    if ticket == id {
                        state.create_ticket(id, form, copies.clone(), source.clone())?;
                    }
                    Ok((ticket, state.new_mark()))
                })
            })
            .and_then(|(ticket, mark)| {
                self.wait_saved(mark, text::TICKETS_NOT_SAVED)?;
                Ok(ticket)
            });
        self.drop_unused(id, &copies);
        // Now another ticket can have the number, if this one does not exist.
        self.lock().reserved_tickets.remove(&id);
        result
    }

    /// Change a new ticket, and wait until the change is on the disk.
    fn edit_ticket(&self, id: TicketId, form: TicketForm) -> Result<TicketId, String> {
        self.change_ticket(|state| state.tickets.check(Some(id), &form))?;
        let mut copies = Vec::new();
        let floor = self.folder.path();
        let result = ticket_files::copy(floor, id, &form.attach, &mut copies, || self.is_closing())
            .and_then(|()| {
                self.change_ticket(|state| {
                    state.edit_ticket(id, form, copies.clone())?;
                    Ok(state.new_mark())
                })
            })
            .and_then(|mark| self.wait_saved(mark, text::TICKETS_NOT_SAVED));
        self.drop_unused(id, &copies);
        result.map(|()| id)
    }

    fn is_closing(&self) -> bool {
        self.lock().closing
    }

    fn change_ticket<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, TicketError>,
    ) -> Result<T, String> {
        self.with(|state| {
            // The last save is over or runs now, so nobody would wait for this change.
            if state.closing {
                return Err(text::NOT_OPEN.to_owned());
            }
            change(state).map_err(|error| error.to_string())
        })
    }

    /// Remove the copies that no ticket has.
    fn drop_unused(&self, id: TicketId, copies: &[String]) {
        let ticket = self.lock().tickets.get(id).map(Arc::clone);
        let floor = self.folder.path();
        let removed = match ticket {
            None => ticket_files::remove_all(floor, id),
            Some(ticket) => {
                let used = |file: &&String| ticket.attachments.iter().any(|a| a.file == **file);
                let unused: Vec<String> = copies.iter().filter(|f| !used(f)).cloned().collect();
                ticket_files::remove(floor, id, &unused)
            }
        };
        if let Err(error) = removed {
            self.lock().notice(error.to_string());
        }
    }
}

/// The time for the list. `None`: the file leaves the list.
fn file_time(file: &PresentedFile, now: i64, project: &Path, temporary: &[PathBuf]) -> Option<i64> {
    // The clock moved back.
    let at = file.at.min(now);
    let lost = !file.path.starts_with(project)
        && temporary.iter().any(|folder| file.path.starts_with(folder))
        && file
            .path
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    (now - at < FILE_RETENTION_SECONDS && !lost).then_some(at)
}

impl FloorApi for Shared {
    fn id(&self) -> FloorId {
        self.id
    }

    fn view(&self) -> Arc<FloorView> {
        self.view()
    }

    fn transcript(&self, agent: AgentId, known: Option<u64>) -> Option<TranscriptView> {
        self.lock().quiet_mut(agent)?.transcript.view(known)
    }

    fn execute(&self, command: Command) -> Result<Outcome, String> {
        match command {
            Command::Hire { desk, form } => {
                self.lock().check_hire(desk, &form)?;
                self.check_new_skills(&form.skills, &[])?;
                self.check_harness(form.config.harness())?;
                self.with(|state| state.hire(desk, form))
            }
            Command::Edit { agent, form } => self.edit(agent, form),
            Command::Fire { agent } => self.with(|state| state.fire(agent)),
            Command::Select { agent } => self.with(|state| state.select(agent)),
            Command::Prompt { agent, text } => self.with(|state| state.prompt(agent, text)),
            Command::Cancel { agent } => self.with(|state| state.cancel(agent)),
            Command::Answer {
                agent,
                question,
                answers,
            } => self.with(|state| state.answer(agent, question, Some(&answers))),
            Command::DismissQuestion { agent, question } => {
                self.with(|state| state.answer(agent, question, None))
            }
            Command::Compact {
                agent,
                instructions,
            } => self.with(|state| state.compact_command(agent, instructions)),
            Command::Reset { agent } => self.with(|state| state.reset(agent)),
            Command::SideQuestion { agent, text } => {
                let harness = self.lock().check_side(agent, &text)?;
                self.check_harness(harness)?;
                self.with(|state| state.ask_side(agent, &text))
            }
            Command::Return { agent } => self
                .with(|state| state.return_agent(agent))
                .map(|()| Outcome::Done),
            Command::TakeUnsent { agent } => self.with(|state| state.take_unsent(agent)),
            Command::Todo(change) => self
                .with(|state| state.change_todos(change))
                .map(Outcome::Todo)
                .map_err(|error| error.to_string()),
            Command::Ticket(change) => self
                .with(|state| state.change_tickets(change))
                .map(|()| Outcome::Done)
                .map_err(|error| error.to_string()),
            Command::StopJob { agent, job } => self
                .with(|state| state.stop_job(agent, job))
                .map(|_| Outcome::Done),
            Command::RemoveJob { agent, job } => self
                .with(|state| state.remove_job(agent, job))
                .map(|()| Outcome::Done),
            Command::DetachFile { agent, path } => {
                self.with(|state| state.detach_file(agent, &path))
            }
            Command::Machine { machine, change } => self
                .change_machine(&machine, change)
                .map(|()| Outcome::Done),
            Command::RestartAgents => {
                self.with(State::restart_agents);
                Ok(Outcome::Done)
            }
            Command::DismissRestart => {
                self.with(|state| {
                    state.dismissed_tools = state.tools_version;
                    state.touch();
                });
                Ok(Outcome::Done)
            }
        }
    }

    fn save_ticket(
        &self,
        ticket: Option<TicketId>,
        form: TicketForm,
    ) -> Receiver<Result<TicketId, String>> {
        let (sender, receiver) = mpsc::channel();
        let Some(me) = self.me.upgrade() else {
            return receiver;
        };
        self.spawn(async move {
            let floor = Arc::clone(&me);
            let work = move || match ticket {
                None => floor.create_ticket(form, TicketSource::User),
                Some(ticket) => floor.edit_ticket(ticket, form),
            };
            let result = tokio::task::spawn_blocking(work).await;
            let result = result.unwrap_or_else(|error| Err(error.to_string()));
            // The window can be closed already. Then the error is a notice.
            if let Err(mpsc::SendError(Err(error))) = sender.send(result) {
                me.lock().notice(error);
            }
        });
        receiver
    }

    fn drain_events(&self) -> EventBatch {
        self.lock().events.drain()
    }

    fn drain_notices(&self) -> Vec<String> {
        self.lock().take_notices()
    }

    fn draft(&self, agent: AgentId) -> String {
        self.lock()
            .agent(agent)
            .map_or_else(String::new, |agent| agent.draft.clone())
    }

    fn save_draft(&self, agent: AgentId, text: &str) {
        self.change(|state| {
            let same = state.agent(agent).is_none_or(|agent| agent.draft == text);
            if !same && let Some(agent) = state.agent_mut(agent) {
                agent.draft = text.to_owned();
            }
        });
    }

    fn settings(&self) -> FloorSettings {
        self.lock().settings.clone()
    }

    fn settings_problem(&self) -> Option<String> {
        self.lock().settings_problem.clone()
    }

    fn save_settings(&self, settings: FloorSettings) {
        self.change(|state| {
            state.settings = settings;
            state.touch();
        });
    }

    fn job_output(&self, agent: AgentId, job: JobId, known: Option<u64>) -> Option<JobOutput> {
        self.lock().job_output_since(agent, job, known)
    }

    fn job_log(&self, agent: AgentId, job: JobId) -> Option<PathBuf> {
        self.lock().job_output(agent, job).ok()?;
        Some(self.folder.file(&job_log_file(agent, job)))
    }
}

impl FloorHost for Shared {
    fn floor(&self) -> FloorId {
        self.id
    }

    fn authenticate(&self, authorization: &str) -> Option<AgentId> {
        self.lock()
            .agents()
            .find(|agent| {
                agent
                    .credential
                    .as_ref()
                    .is_some_and(|credential| credential.accepts(authorization))
            })
            .map(|agent| agent.id)
    }

    fn tools_listed(&self, agent: AgentId, version: u64) {
        self.with(|state| {
            if let Some(agent) = state.agent_mut(agent) {
                agent.listed_tools = Some(version);
            }
        });
    }

    fn agents(&self) -> Vec<AgentEntry> {
        let state = self.lock();
        state
            .agents()
            .map(|agent| AgentEntry::from(&agent.summary()))
            .collect()
    }

    fn is_waiting(&self, agent: AgentId) -> bool {
        self.lock()
            .agent(agent)
            .is_some_and(|agent| agent.question.is_some())
    }

    fn skills(&self, agent: AgentId) -> Result<Vec<Skill>, String> {
        let ids = {
            let state = self.lock();
            let agent = state.agent(agent).ok_or(text::UNKNOWN_AGENT)?;
            agent.skills.clone()
        };
        ids.iter()
            .map(|id| {
                self.content
                    .skill(id)
                    .ok_or_else(|| text::skill_missing(id.as_str()))
            })
            .collect()
    }

    fn send_message(
        &self,
        sender: AgentId,
        recipient: AgentId,
        text: String,
        reply_to: Option<MessageId>,
    ) -> Result<MessageId, String> {
        self.with(|state| state.send_message(sender, recipient, &text, reply_to))
    }

    fn edit_agent(&self, _caller: AgentId, target: AgentId, edit: AgentEdit) -> Result<(), String> {
        let form = self.lock().merge_edit(target, edit)?;
        self.edit(target, form).map(|_| ())
    }

    fn present_files(
        &self,
        agent: AgentId,
        kind: PresentKind,
        paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        self.lock().agent(agent).ok_or(text::UNKNOWN_AGENT)?;
        let one = kind == PresentKind::Preview && paths.len() != 1;
        if paths.is_empty() || paths.len() > PATH_LIMIT || one {
            return Err(text::FILE_COUNT.to_owned());
        }
        let mut files = Vec::new();
        for path in paths {
            let path = resolve(&self.project.join(path)).map_err(|_| text::FILE_PATH)?;
            // The kind comes first, because the open of a pipe can wait for ever.
            let readable = path.metadata().is_ok_and(|data| data.is_file())
                && std::fs::File::open(&path).is_ok();
            if !readable {
                return Err(text::FILE_KIND.to_owned());
            }
            files.push(path);
        }
        self.with(|state| state.present_files(agent, kind, files))
    }

    fn ask_user(&self, agent: AgentId, items: Vec<QuestionItem>) -> Result<QuestionId, String> {
        self.with(|state| state.ask(agent, items))
    }

    fn todos(&self) -> Arc<TodoTree> {
        Arc::clone(&self.lock().todos)
    }

    fn change_todos(
        &self,
        agent: AgentId,
        change: TodoChange,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        let (todos, id, mark) = self.with(|state| {
            state.agent(agent).ok_or(text::UNKNOWN_AGENT)?;
            let id = state
                .change_todos(change)
                .map_err(|error| error.to_string())?;
            Ok::<_, String>((Arc::clone(&state.todos), id, state.new_mark()))
        })?;
        self.wait_saved(mark, text::NOT_SAVED)?;
        Ok((todos, id))
    }

    fn tickets(&self) -> Arc<TicketList> {
        Arc::clone(&self.lock().tickets)
    }

    fn ticket_folder(&self) -> PathBuf {
        self.lock().ticket_folder.clone()
    }

    fn finish_ticket(
        &self,
        agent: AgentId,
        ticket: TicketId,
        result: TicketResult,
    ) -> Result<Arc<TicketList>, String> {
        let (tickets, mark) = self.with(|state| {
            state.finish_ticket(agent, ticket, result)?;
            Ok::<_, String>((Arc::clone(&state.tickets), state.new_mark()))
        })?;
        self.wait_saved(mark, text::TICKETS_NOT_SAVED)?;
        Ok(tickets)
    }

    fn start_job(
        &self,
        agent: AgentId,
        argv: Vec<String>,
        timeout_seconds: u32,
    ) -> Result<JobView, String> {
        let timeout = Duration::from_secs(timeout_seconds.into());
        let _runtime = self.common.runtime.enter();
        match jobs::start(self, agent, &argv, timeout) {
            Ok((run, view)) => {
                if let Some(me) = self.me.upgrade() {
                    self.spawn(jobs::run(me, run));
                }
                Ok(view)
            }
            Err(result) => result,
        }
    }

    fn jobs(&self, agent: AgentId) -> Vec<JobView> {
        self.lock().jobs(agent)
    }

    fn job_output(&self, agent: AgentId, job: JobId) -> Result<(JobView, JobOutput), String> {
        self.lock().job_output(agent, job)
    }

    fn stop_job(&self, agent: AgentId, job: JobId) -> Result<JobView, String> {
        self.with(|state| state.stop_job(agent, job))
    }

    fn remove_job(&self, agent: AgentId, job: JobId) -> Result<(), String> {
        self.with(|state| state.remove_job(agent, job))
    }

    fn activity(&self, agent: AgentId, activity: Activity) {
        self.lock().emit(agent, activity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_presented_file_leaves_after_a_day_or_when_a_temporary_file_is_gone() {
        let project = Path::new("/project");
        let temporary = [PathBuf::from("/tmp")];
        let time = |path: &str, at, now| {
            let file = PresentedFile {
                path: path.into(),
                at,
            };
            file_time(&file, now, project, &temporary)
        };
        assert_eq!(time("/project/gone", 10, 20), Some(10));
        assert_eq!(time("/tmp/office-no-such-file", 10, 20), None);
        assert_eq!(time("/project/gone", 0, FILE_RETENTION_SECONDS), None);
        assert_eq!(time("/project/gone", 50, 20), Some(20));
    }
}
