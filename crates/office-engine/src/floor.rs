//! One live floor: the state behind a mutex, its tasks, and the interfaces for the user and the tools.
//! No function does I/O or waits while it holds the lock.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use office_core::agent::AgentError;
use office_core::api::{
    AgentForm, Command, FloorApi, FloorView, FloorWork, MachineChange, Outcome, WorkChange,
};
use office_core::content::{Content, Skill, SkillId};
use office_core::event::{Activity, EventBatch};
use office_core::floor::job_log_file;
use office_core::harness::Harness;
use office_core::host::{
    AgentEdit, AgentEntry, FloorHost, MailDraft, MailTarget, PresentKind, TicketResult, WorkAction,
    WorkStatus,
};
use office_core::ids::{
    AgentId, FileId, FloorId, JobId, MailId, MessageId, QuestionId, TicketId, TodoId,
};
use office_core::job::{JobOutput, JobView};
use office_core::machine::MachinesView;
use office_core::mail::{MailAuthor, MailForm, MailList};
use office_core::printer::{FileData, FileError, FileOwner, FileView, NewFile, PrinterView};
use office_core::question::QuestionItem;
use office_core::repository::{GitHub, GitHubOverview, History, PushPlan, RemoteBranch};
use office_core::resources::Resources;
use office_core::resume::ResumeFile;
use office_core::settings::FloorSettings;
use office_core::state::{Folders, StateFolder, StateLock, resolve};
use office_core::ticket::{
    AttachmentData, NewAttachment, TicketError, TicketForm, TicketList, TicketOrigin, TicketSource,
    attachment_name,
};
use office_core::time;
use office_core::todo::{
    ATTACHMENT_LIMIT, TodoChange, TodoError, TodoFields, TodoForm, TodoTarget, TodoTree,
};
use office_core::transcript::TranscriptView;
use office_core::utilization::{ProcessOwner, UtilizationView};
use office_core::work::{ChangePart, Changes, FileChange, FileLines, FileMode, WorkSource};
use office_harnesses::environment::Environment;
use office_harnesses::fork;
use office_harnesses::launch;
use office_harnesses::probe::Probe;
use office_harnesses::protocol::McpAccess;
use office_harnesses::session::{Session, SessionOptions, StartError};
use office_machines::{MachineOptions, Machines, TrustStore};
use office_mcp::Server;
use office_mcp::browser::push::TodoFiles;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::copies::Copies;
use crate::files::{self, Copied, Origin};
use crate::saver::Saver;
use crate::state::{Effect, ProbeKey, SideRequest, StartRequest, State};
use crate::store::Opened;
use crate::text;
use crate::utilization::{Sampler, Utilization};

const TICK: Duration = Duration::from_millis(250);
/// Many events of a fast harness make one step.
const TICK_PAUSE: Duration = Duration::from_millis(5);
const SAVE_PAUSE: Duration = Duration::from_millis(250);
const SAVE_RETRY: Duration = Duration::from_secs(1);
const SAVE_WAIT: Duration = Duration::from_secs(30);
/// The last save tries again some times before the floor gives up.
const LAST_SAVES: usize = 3;

/// The end of all processes and tasks at the close.
const CLOSE_TIME: Duration = Duration::from_secs(10);
const PATH_LIMIT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Open,
    /// No new work.
    Closing,
    /// Only the last save is left.
    Saving,
}

#[derive(Clone)]
struct ResumeUpdate {
    agents: BTreeSet<AgentId>,
    last: bool,
}

/// What is the same for all floors.
#[derive(Clone)]
pub(crate) struct Common {
    pub scheduler: Arc<crate::rack_queue::Scheduler>,
    pub folders: Folders,
    pub resume: ResumeFile,
    pub resume_error: Arc<Mutex<Option<String>>>,
    pub sampler: Arc<Sampler>,
    pub trust: TrustStore,
    pub resources: Resources,
    pub environment: Environment,
    pub runtime: Handle,
    pub idle_sleep: Duration,
    /// Why this app has no browser review.
    pub browser_issue: Arc<dyn Fn() -> Option<&'static str> + Send + Sync>,
}

impl Common {
    /// Share the last reported recovery error across startup and all floors.
    pub fn new_resume_error(&self, error: &str) -> bool {
        let mut last = lock(&self.resume_error);
        if last.as_deref() == Some(error) {
            return false;
        }
        *last = Some(error.to_owned());
        true
    }

    pub fn resume_saved(&self) {
        *lock(&self.resume_error) = None;
    }
}

pub(crate) struct Shared {
    pub(crate) me: Weak<Shared>,
    pub id: FloorId,
    pub project: PathBuf,
    pub folder: StateFolder,
    /// The copies of the printer.
    copies: StateFolder,
    pub environment: Environment,
    pub common: Common,
    pub content: Content,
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
    /// Git, after its first use.
    pub works: Mutex<Option<Arc<Copies>>>,
    /// One change of a work at a time. Git runs while it is held, so never take it with the lock of the state.
    pub work_turn: Mutex<()>,
    pub push_turn: Mutex<()>,
    /// The last good answer of GitHub and the place that it is about.
    pub github: Mutex<Option<(String, GitHubOverview)>>,
    pub utilization: Utilization,
    pub command_turn: Mutex<()>,
    saver: Mutex<Option<JoinHandle<Result<(), String>>>>,
    resume: watch::Sender<ResumeUpdate>,
    resume_saver: Mutex<Option<JoinHandle<()>>>,
    hook_queue: tokio::sync::mpsc::Sender<crate::hooks::Hook>,
    pushed_todos: Mutex<BTreeMap<String, TodoId>>,
    pushed_files: Mutex<BTreeMap<String, FileId>>,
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
        interrupted: BTreeSet<AgentId>,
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
        state.resume_turns(interrupted.clone());
        let (resume, update_resume) = watch::channel(ResumeUpdate {
            agents: state.recoverable_turns(),
            last: false,
        });
        let (hook_queue, hooks) = tokio::sync::mpsc::channel(crate::hooks::QUEUE);
        common.runtime.spawn(crate::hooks::run(
            hooks,
            saver.folder.clone(),
            project.clone(),
        ));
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
                copies: saver.copies.clone(),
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
                works: Mutex::default(),
                work_turn: Mutex::default(),
                push_turn: Mutex::default(),
                github: Mutex::default(),
                utilization: Utilization::default(),
                command_turn: Mutex::default(),
                hook_queue,
                pushed_todos: Mutex::default(),
                pushed_files: Mutex::default(),
                saver: Mutex::default(),
                resume,
                resume_saver: Mutex::default(),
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
        let saving_resume = Arc::clone(&shared).save_resume(update_resume, interrupted);
        *lock(&shared.resume_saver) = Some(shared.common.runtime.spawn(saving_resume));
        shared.save.notify_one();
        shared.work_later(Self::settle_works);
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
            if !state.closing {
                let agents = state.recoverable_turns();
                self.resume.send_if_modified(|update| {
                    if update.agents == agents {
                        return false;
                    }
                    update.agents = agents;
                    true
                });
            }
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

    pub fn arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = lock(&self.tasks);
        // Release the memory of tasks that ended.
        while tasks.try_join_next().is_some() {}
        tasks.spawn_on(task, &self.common.runtime);
    }

    /// It ends when the floor closes.
    pub(crate) fn closed(&self) -> impl Future<Output = ()> + Send + use<> {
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
            Effect::RemoveWork { works, mark } => {
                self.work_later(move |floor| floor.remove_works(&works, mark));
            }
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
        let family = started
            .as_ref()
            .ok()
            .and_then(|started| started.family.clone());
        let _tracked = self.track(ProcessOwner::Agent(agent), family);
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
        loop {
            self.change(State::step);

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
            let hooks = self.change(|state| {
                match &result.floor {
                    Some(error) => state.not_saved(error),
                    None => state.saved(saved),
                }
                result
                    .others
                    .iter()
                    .for_each(|error| state.notice(error.clone()));
                state.take_hooks()
            });
            for hook in hooks {
                if self.hook_queue.try_send(hook).is_err() {
                    self.change(|state| {
                        state.notice("Hook queue full. Some events were dropped.".into())
                    });
                    break;
                }
            }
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

    /// One writer per floor, so an older value cannot overtake a newer one.
    async fn save_resume(
        self: Arc<Self>,
        mut updates: watch::Receiver<ResumeUpdate>,
        saved: BTreeSet<AgentId>,
    ) {
        let mut saved = Some(saved);
        loop {
            let ResumeUpdate { agents, last } = updates.borrow_and_update().clone();
            if saved.as_ref() != Some(&agents) {
                let resume = self.common.resume.clone();
                let project = self.project.clone();
                let write = agents.clone();
                let result = tokio::task::spawn_blocking(move || resume.set(&project, write))
                    .await
                    .unwrap_or_else(|error| Err(error.to_string()));
                match result {
                    Ok(()) => {
                        saved = Some(agents);
                        self.common.resume_saved();
                    }
                    Err(error) => {
                        saved = None;
                        if self.common.new_resume_error(&error) {
                            self.lock().notice(error);
                        }
                    }
                }
            }
            if last {
                return;
            }
            tokio::select! {
                result = updates.changed() => if result.is_err() { return },
                () = tokio::time::sleep(SAVE_RETRY), if saved.is_none() => {}
            }
        }
    }

    /// Stop all work, save, and release the folder and the port.
    pub async fn close(&self, preserve_turns: bool) -> Result<(), String> {
        let endings = self.change(|state| {
            if !state.closing {
                let agents = if preserve_turns {
                    state.recoverable_turns()
                } else {
                    Default::default()
                };
                self.resume
                    .send_replace(ResumeUpdate { agents, last: true });
            }
            state.close()
        });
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
        let resume_saver = lock(&self.resume_saver).take();
        if let Some(saver) = resume_saver
            && let Err(error) = saver.await
        {
            self.lock().notice(error.to_string());
        }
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

    /// The caller holds work_turn so a new job cannot enter the copy.
    pub fn stop_copy_jobs(&self, path: &std::path::Path) -> Result<(), String> {
        use office_core::rack::JobKey;

        let keys = self.with(|state| {
            let keys: Vec<_> = state
                .agents()
                .flat_map(|agent| {
                    agent.jobs.iter().filter_map(move |job| {
                        (job.state.is_active()
                            && job
                                .folder
                                .as_ref()
                                .is_some_and(|folder| folder.starts_with(path)))
                        .then_some(JobKey {
                            agent: Some(agent.id),
                            id: job.id,
                        })
                    })
                })
                .collect();
            for key in &keys {
                let _ = state.stop_rack_job(*key);
            }
            keys
        });
        let until = Instant::now() + CLOSE_TIME;
        let mut state = self.lock();
        while keys.iter().any(|key| {
            state
                .rack_job(*key)
                .is_some_and(|job| job.state.is_active())
        }) {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("A background job still uses the work copy.".into());
            }
            state = self
                .saved
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        Ok(())
    }

    /// Wait for the disk. It must not run in the thread of the user interface.
    pub fn wait_saved(&self, mark: u64, error: &str) -> Result<(), String> {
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

// The functions for tickets and files wait for the disk. They must not run in the thread of the user interface.
impl Shared {
    /// Make a ticket, and wait until it is on the disk.
    /// The same comment of the browser or report of a game gives the same ticket again.
    pub fn create_ticket(
        &self,
        form: TicketForm,
        source: TicketSource,
        origin: TicketOrigin,
    ) -> Result<TicketId, String> {
        source.check().map_err(|error| error.to_string())?;
        let owner = if origin == TicketOrigin::User {
            FileOwner::User
        } else {
            FileOwner::Source(source.source.clone())
        };
        let known = |state: &State| state.tickets.of_submission(&source).map(|ticket| ticket.id);
        let reserved = self.change_open(|state| match known(state) {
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
        let mut copies = Vec::new();
        let result = self
            .attach(&form.attach, &owner, &mut copies)
            .and_then(|()| {
                self.change_open(|state| {
                    // The same comment can arrive two times at the same moment.
                    let ticket = known(state).unwrap_or(id);
                    if ticket == id {
                        let files = state.attached(&form.attach, &copies, origin.id());
                        state.create_ticket(id, form, files, source.clone(), origin)?;
                    }
                    Ok::<_, TicketError>((ticket, state.new_mark()))
                })
            })
            .and_then(|(ticket, mark)| {
                self.wait_saved(mark, text::TICKETS_NOT_SAVED)?;
                Ok(ticket)
            });
        self.drop_unused(&copies);
        // Now another ticket can have the number, if this one does not exist.
        self.lock().reserved_tickets.remove(&id);
        result
    }

    /// Change a new ticket, and wait until the change is on the disk.
    fn edit_ticket(&self, id: TicketId, form: TicketForm) -> Result<TicketId, String> {
        self.change_open(|state| state.tickets.check(Some(id), &form))?;
        let mut copies = Vec::new();
        let result = self
            .attach(&form.attach, &FileOwner::User, &mut copies)
            .and_then(|()| {
                self.change_open(|state| {
                    let files = state.attached(&form.attach, &copies, "user");
                    state.edit_ticket(id, form, files)?;
                    Ok::<_, TicketError>(state.new_mark())
                })
            })
            .and_then(|mark| self.wait_saved(mark, text::TICKETS_NOT_SAVED));
        self.drop_unused(&copies);
        result.map(|()| id)
    }

    /// The user or an agent writes a message. Wait until it is on the disk.
    /// `check` runs before the files go to the printer, and `write` after that.
    fn write_mail<E: Display, T>(
        &self,
        form: MailForm,
        owner: &FileOwner,
        check: impl FnOnce(&State, &MailForm) -> Result<(), E>,
        write: impl FnOnce(&mut State, MailForm, Vec<FileId>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.change_open(|state| check(state, &form))?;
        let mut copies = Vec::new();
        let result = self
            .attach(&form.attach, owner, &mut copies)
            .and_then(|()| {
                self.change_open(|state| {
                    let files = state.attached(&form.attach, &copies, owner.id());
                    Ok::<_, String>((write(state, form, files)?, state.new_mark()))
                })
            })
            .and_then(|(value, mark)| {
                self.wait_saved(mark, text::MAILS_NOT_SAVED)?;
                Ok(value)
            });
        self.drop_unused(&copies);
        result
    }

    pub fn send_addressed_mail(
        &self,
        to: AgentId,
        subject: String,
        form: MailForm,
        author: MailAuthor,
        origin: &'static str,
    ) -> Result<MailId, String> {
        self.write_mail(
            form,
            &FileOwner::User,
            |state, form| state.check_user_mail(to, &subject, form),
            |state, form, files| {
                state.send_user_mail(to, subject.clone(), form, files, author, origin)
            },
        )
    }

    pub fn answer_mail(
        &self,
        mail: MailId,
        form: MailForm,
        author: MailAuthor,
        origin: &'static str,
    ) -> Result<(), String> {
        self.write_mail(
            form,
            &FileOwner::User,
            |state, form| state.check_mail(&MailTarget::Reply(mail), form),
            |state, form, files| {
                state
                    .reply_mail(mail, form, files, author, origin)
                    .map_err(|error| error.to_string())
            },
        )
    }

    /// The files of a message of an agent, with names that work in a link.
    fn mail_files(&self, draft: &MailDraft) -> Result<Vec<NewAttachment>, String> {
        let mut files: Vec<NewAttachment> = Vec::new();
        for path in &draft.paths {
            let path = resolve(&self.project.join(path));
            let path = path.map_err(|_| text::FILE_PATH)?;
            let taken: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
            let file = NewAttachment::from_file(path, &taken);
            files.push(file);
        }
        let printer = self.lock().view_printer();
        for id in &draft.files {
            let file = printer.get(*id).ok_or(FileError::NotFound);
            let file = file.map_err(|error| error.to_string())?;
            let is_free = |name: &str| files.iter().all(|file| file.name != name);
            files.push(NewAttachment {
                name: attachment_name(&file.file.name, is_free),
                data: AttachmentData::Printer(*id),
            });
        }
        Ok(files)
    }

    /// Copy the new files of a ticket or a mail to the printer.
    fn attach(
        &self,
        new: &[NewAttachment],
        owner: &FileOwner,
        copies: &mut Vec<Copied>,
    ) -> Result<(), String> {
        for file in new {
            if let AttachmentData::New(data) = &file.data {
                let copied = self.copy_file(&file.name, data, owner);
                copies.push(copied.map_err(|error| text::not_attached(&file.name, &error))?);
            }
        }
        Ok(())
    }

    /// Copy one file to the printer. Nobody sees it before `State::add_files`.
    fn copy_file(&self, name: &str, data: &FileData, owner: &FileOwner) -> Result<Copied, String> {
        let id = self.with(State::reserve_file);
        let origin = Origin {
            id: id.map_err(|error| error.to_string())?,
            owner,
            at: time::now(),
        };
        let file = files::copy(&self.copies, name, data, origin, || self.is_closing())
            .map_err(|error| error.to_string())?;
        let twin = self.lock().files.twin(&file).map(Arc::clone);
        let lost = twin.filter(|twin| !self.copies.file(&twin.copy_name()).is_file());
        Ok(Copied {
            file,
            lost: lost.map(|twin| twin.id),
        })
    }

    /// Put files into the printer, and wait until the index is on the disk. After an error nothing changed.
    pub fn push_todo(
        &self,
        nonce: String,
        fields: TodoFields,
        parent: Option<TodoId>,
        files: TodoFiles,
    ) -> Result<TodoId, String> {
        let mut pushed = lock(&self.pushed_todos);
        if let Some(id) = pushed.get(&nonce) {
            return Ok(*id);
        }
        let change = TodoChange::Create {
            fields,
            parent,
            created_by: None,
        };
        let id = self
            .external_todo(change, files)?
            .ok_or("Could not create the to-do.")?;
        pushed.insert(nonce, id);
        Ok(id)
    }

    pub fn external_todo(
        &self,
        change: TodoChange,
        files: TodoFiles,
    ) -> Result<Option<TodoId>, String> {
        if files.supplied() {
            let (_, id) = self.write_todo_files(
                change,
                files.file_ids.unwrap_or_default(),
                files.paths.unwrap_or_default(),
                FileOwner::Source("External".into()),
            )?;
            return Ok(id);
        }
        self.change_saved(|state| {
            if let TodoChange::Delete { id, .. } = change {
                state.check_removal(id)?;
            }
            state
                .change_todos(change, "external")
                .map_err(|error| error.to_string())
        })
    }

    pub fn push_file(
        &self,
        nonce: String,
        file: NewFile,
        source: String,
        keep: bool,
    ) -> Result<FileId, String> {
        let mut pushed = lock(&self.pushed_files);
        if let Some(id) = pushed.get(&nonce) {
            return Ok(*id);
        }
        let ids = self.save_files(vec![file], &FileOwner::Source(source), keep)?;
        let id = ids[0];
        pushed.insert(nonce, id);
        Ok(id)
    }

    fn add_files(&self, new: Vec<NewFile>, owner: &FileOwner) -> Result<Vec<FileId>, String> {
        self.save_files(new, owner, false)
    }

    fn save_files(
        &self,
        new: Vec<NewFile>,
        owner: &FileOwner,
        keep: bool,
    ) -> Result<Vec<FileId>, String> {
        let mut copies = Vec::new();
        let result = new
            .iter()
            .try_for_each(|file| {
                let copied = self.copy_file(&file.name, &file.data, owner);
                copies.push(copied.map_err(|error| text::not_added(&file.name, &error))?);
                Ok(())
            })
            .and_then(|()| {
                self.with(|state| {
                    // The last save is over or runs now, so nobody would wait for this change.
                    if state.closing {
                        return Err(text::NOT_OPEN.to_owned());
                    }
                    let ids = state.add_files(&copies, keep, owner.id());
                    Ok((ids, state.new_mark()))
                })
            })
            .and_then(|(ids, mark)| {
                self.wait_saved(mark, text::FILES_NOT_SAVED)?;
                Ok(ids)
            });
        self.drop_unused(&copies);
        result
    }

    fn write_todo_files(
        &self,
        change: TodoChange,
        file_ids: Vec<FileId>,
        paths: Vec<PathBuf>,
        owner: FileOwner,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        if file_ids.len() + paths.len() > ATTACHMENT_LIMIT {
            return Err(TodoError::FileLimit.to_string());
        }
        let (target, fields) = match change {
            TodoChange::Create { fields, parent, .. } => (TodoTarget::New { parent }, fields),
            TodoChange::Update { id, fields } => (TodoTarget::Todo(id), fields),
            _ => return Err(TodoError::AttachmentChange.to_string()),
        };
        let named = {
            let state = self.lock();
            let present = state
                .todo_attachments(target, false)
                .map_err(|error| error.to_string())?;
            state
                .named_todo_files(&file_ids, present)
                .map_err(|error| error.to_string())?
        };
        let mut attach: Vec<_> = named
            .into_iter()
            .map(|file| NewAttachment {
                name: file.name,
                data: AttachmentData::Printer(file.file),
            })
            .collect();
        for path in paths {
            if path.as_os_str().is_empty() {
                return Err(text::FILE_PATH.into());
            }
            let path = resolve(&self.project.join(path)).map_err(|_| text::FILE_PATH)?;
            let taken: Vec<_> = attach.iter().map(|file| file.name.as_str()).collect();
            attach.push(NewAttachment::from_file(path, &taken));
        }
        self.write_todo(
            target,
            TodoForm {
                fields,
                attach,
                detach: Vec::new(),
            },
            owner,
        )
    }

    fn write_todo(
        &self,
        target: TodoTarget,
        form: TodoForm,
        owner: FileOwner,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        self.change_open(|state| {
            let present = state.todo_attachments(target, owner != FileOwner::User)?;
            form.check(present)
        })?;
        let mut copies = Vec::new();
        let result = (|| {
            self.attach(&form.attach, &owner, &mut copies)?;
            let (todos, id, mark) = self.change_open(|state| {
                if let FileOwner::Agent { id, .. } = owner
                    && state.agent(id).is_none()
                {
                    return Err(text::UNKNOWN_AGENT.to_owned());
                }
                let id = state
                    .attach_to_todo(target, form, &copies, &owner)
                    .map_err(|error| error.to_string())?;
                Ok((Arc::clone(&state.todos), id, state.new_mark()))
            })?;
            self.wait_saved(mark, text::NOT_SAVED)?;
            Ok((todos, id))
        })();
        self.drop_unused(&copies);
        result
    }

    pub fn is_closing(&self) -> bool {
        self.lock().closing
    }

    /// Change something that can be refused. The error is for the user or for the model.
    pub fn change_open<T, E: Display>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, E>,
    ) -> Result<T, String> {
        self.with(|state| {
            // The last save is over or runs now, so nobody would wait for this change.
            if state.closing {
                return Err(text::NOT_OPEN.to_owned());
            }
            let files = Arc::clone(&state.files);
            change(state).map_err(|error| {
                // The files of a refused text do not stay.
                state.files = files;
                error.to_string()
            })
        })
    }

    /// Remove the copies without an entry.
    fn drop_unused(&self, copies: &[Copied]) {
        for Copied { file, .. } in copies {
            let is_used = self.lock().files.get(file.id).is_some();
            if !is_used && let Err(error) = self.copies.remove(&file.copy_name()) {
                self.lock().notice(error.to_string());
            }
        }
    }

    /// Run work without an answer on another thread.
    pub fn work_later(&self, work: impl FnOnce(&Self) + Send + 'static) {
        let Some(me) = self.me.upgrade() else { return };
        self.spawn(async move {
            let floor = Arc::clone(&me);
            if let Err(error) = tokio::task::spawn_blocking(move || work(&floor)).await {
                me.lock().notice(error.to_string());
            }
        });
    }

    /// Run work that waits for the disk on another thread.
    pub(crate) fn answer_later<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, String> + Send + 'static,
    ) -> Receiver<Result<T, String>> {
        let (sender, receiver) = mpsc::channel();
        let Some(me) = self.me.upgrade() else {
            return receiver;
        };
        self.spawn(async move {
            let floor = Arc::clone(&me);
            let result = tokio::task::spawn_blocking(move || work(&floor)).await;
            let result = result.unwrap_or_else(|error| Err(error.to_string()));
            // The window can be closed already. Then the error is a notice.
            if let Err(mpsc::SendError(Err(error))) = sender.send(result) {
                me.lock().notice(error);
            }
        });
        receiver
    }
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
                .with(|state| state.change_todos(change, "user"))
                .map(Outcome::Todo)
                .map_err(|error| error.to_string()),
            Command::Ticket(change) => self
                .with(|state| state.change_tickets(change))
                .map(|()| Outcome::Done)
                .map_err(|error| error.to_string()),
            Command::Mail(change) => self
                .with(|state| state.change_mails(change))
                .map(|()| Outcome::Done)
                .map_err(|error| error.to_string()),
            Command::StopJob { agent, job } => self
                .with(|state| state.stop_job(agent, job))
                .map(|_| Outcome::Done),
            Command::RemoveJob { agent, job } => self
                .with(|state| state.remove_job(agent, job))
                .map(|()| Outcome::Done),
            Command::File(change) => self
                .with(|state| state.change_files(change))
                .map(|()| Outcome::Done)
                .map_err(|error| error.to_string()),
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
        self.answer_later(move |floor| match ticket {
            None => floor.create_ticket(form, TicketSource::user(), TicketOrigin::User),
            Some(ticket) => floor.edit_ticket(ticket, form),
        })
    }

    fn save_todo(&self, target: TodoTarget, form: TodoForm) -> Receiver<Result<TodoId, String>> {
        self.answer_later(move |floor| {
            let (_, id) = floor.write_todo(target, form, FileOwner::User)?;
            id.ok_or_else(|| TodoError::NotFound.to_string())
        })
    }

    fn send_user_mail(
        &self,
        to: AgentId,
        subject: String,
        form: MailForm,
    ) -> Receiver<Result<MailId, String>> {
        self.answer_later(move |floor| {
            floor.send_addressed_mail(to, subject, form, MailAuthor::User, "user")
        })
    }

    fn reply_mail(&self, mail: MailId, form: MailForm) -> Receiver<Result<(), String>> {
        self.answer_later(move |floor| floor.answer_mail(mail, form, MailAuthor::User, "user"))
    }

    fn add_files(&self, files: Vec<NewFile>) -> Receiver<Result<Vec<FileId>, String>> {
        self.answer_later(move |floor| Shared::add_files(floor, files, &FileOwner::User))
    }

    fn work_changes(&self, source: WorkSource) -> Receiver<Result<Changes, String>> {
        self.answer_later(move |floor| floor.changes(source))
    }

    fn work_file(
        &self,
        source: WorkSource,
        part: ChangePart,
        file: FileChange,
        mode: FileMode,
    ) -> Receiver<Result<FileLines, String>> {
        self.answer_later(move |floor| floor.changed_file(source, &part, &file, mode))
    }

    fn change_work(&self, todo: TodoId, change: WorkChange) -> Receiver<Result<(), String>> {
        self.answer_later(move |floor| floor.user_work(todo, change))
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

    fn rack_commands(&self) -> Result<Vec<office_core::rack::CommandRow>, String> {
        self.lock().command_rows()
    }

    fn rack_jobs(&self) -> Vec<office_core::rack::RackJob> {
        self.lock().rack_jobs()
    }

    fn save_command(
        &self,
        id: Option<office_core::ids::CommandId>,
        form: office_core::rack::CommandForm,
    ) -> Receiver<Result<office_core::ids::CommandId, String>> {
        self.answer_later(move |floor| floor.save_rack_command(id, form))
    }

    fn delete_command(&self, id: office_core::ids::CommandId) -> Receiver<Result<(), String>> {
        self.answer_later(move |floor| floor.delete_rack_command(id))
    }

    fn start_command(&self, id: office_core::ids::CommandId) -> Receiver<Result<JobId, String>> {
        self.answer_later(move |floor| floor.start_rack_command(id))
    }

    fn rack_stop(&self, key: office_core::rack::JobKey) -> Result<JobView, String> {
        self.with(|state| state.stop_rack_job(key))
    }

    fn rack_delete(&self, key: office_core::rack::JobKey) -> Result<(), String> {
        self.with(|state| state.remove_rack_job(key))
    }

    fn rack_output(&self, key: office_core::rack::JobKey, known: Option<u64>) -> Option<JobOutput> {
        let state = self.lock();
        let job = state.rack_job(key)?;
        (known != Some(job.view().output_revision)).then(|| job.tail.output())
    }

    fn job_log(&self, agent: AgentId, job: JobId) -> Option<PathBuf> {
        self.lock().job_output(agent, job).ok()?;
        Some(self.folder.file(&job_log_file(agent, job)))
    }

    fn utilization(&self) -> Arc<UtilizationView> {
        self.utilization_view()
    }

    fn scan_disk(&self) {
        self.start_scan();
    }

    fn history(&self, limit: usize) -> Receiver<Result<Option<History>, String>> {
        self.answer_later(move |floor| {
            let history = floor.repository().and_then(|git| git.history(limit));
            history.map_err(|error| error.to_string())
        })
    }

    fn commit_files(&self, hash: String) -> Receiver<Result<Vec<FileChange>, String>> {
        self.answer_later(move |floor| {
            let files = floor.repository().and_then(|git| git.files(&hash));
            files.map_err(|error| error.to_string())
        })
    }

    fn sync(&self, branch: String, from: RemoteBranch) -> Receiver<Result<(), String>> {
        self.answer_later(move |floor| {
            let result = floor.sync_project(&branch, &from);
            result.map_err(|error| error.to_string())
        })
    }

    fn push_plan(&self) -> Receiver<Result<PushPlan, String>> {
        self.answer_later(|floor| {
            let plan = floor.repository().and_then(|git| git.plan_push());
            plan.map_err(|error| error.to_string())
        })
    }

    fn push(&self, plan: PushPlan) -> Receiver<Result<(), String>> {
        self.answer_later(move |floor| {
            let result = floor.push_project(&plan);
            result.map_err(|error| error.to_string())
        })
    }

    fn github(&self) -> Receiver<Result<GitHub, String>> {
        self.answer_later(Self::read_github)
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
    ) -> Result<Vec<FileView>, String> {
        let name = self.lock().name_of(agent).ok_or(text::UNKNOWN_AGENT)?;
        let one = kind == PresentKind::Preview && paths.len() != 1;
        if paths.is_empty() || paths.len() > PATH_LIMIT || one {
            return Err(text::FILE_COUNT.to_owned());
        }
        let resolved = paths.iter().map(|path| resolve(&self.project.join(path)));
        let paths: Vec<PathBuf> = resolved
            .collect::<Result<_, _>>()
            .map_err(|_| text::FILE_PATH)?;
        let files = paths.iter().cloned().map(NewFile::from_path).collect();
        let ids = self.add_files(files, &FileOwner::Agent { id: agent, name })?;
        self.with(|state| {
            state.show_files(agent, kind, &paths, ids.clone())?;
            let printer = state.view_printer();
            let view = |id: &FileId| printer.get(*id).cloned();
            Ok(ids.iter().filter_map(view).collect())
        })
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
            if let TodoChange::Delete { id, .. } = change {
                state.check_removal(id)?;
            }
            let id = state
                .change_todos(change, "agent")
                .map_err(|error| error.to_string())?;
            Ok::<_, String>((Arc::clone(&state.todos), id, state.new_mark()))
        })?;
        self.wait_saved(mark, text::NOT_SAVED)?;
        Ok((todos, id))
    }

    fn attach_to_todo(
        &self,
        agent: AgentId,
        change: TodoChange,
        file_ids: Vec<FileId>,
        paths: Vec<PathBuf>,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        let owner = {
            let state = self.lock();
            let entry = state.agent(agent).ok_or(text::UNKNOWN_AGENT)?;
            FileOwner::Agent {
                id: agent,
                name: entry.name.clone(),
            }
        };
        self.write_todo_files(change, file_ids, paths, owner)
    }

    fn work(&self, agent: AgentId, todo: TodoId, action: WorkAction) -> Result<WorkStatus, String> {
        self.agent_work(agent, todo, action)
    }

    fn tickets(&self) -> Arc<TicketList> {
        Arc::clone(&self.lock().tickets)
    }

    fn printer(&self) -> Arc<PrinterView> {
        self.lock().view_printer()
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

    fn mails(&self) -> Arc<MailList> {
        Arc::clone(&self.lock().mails)
    }

    fn send_mail(
        &self,
        agent: AgentId,
        target: MailTarget,
        draft: MailDraft,
    ) -> Result<(Arc<MailList>, MailId), String> {
        let name = self.lock().name_of(agent).ok_or(text::UNKNOWN_AGENT)?;
        let form = MailForm {
            attach: self.mail_files(&draft)?,
            body: draft.body,
            needs_answer: draft.needs_answer,
        };
        self.write_mail(
            form,
            &FileOwner::Agent { id: agent, name },
            |state, form| state.check_agent_mail(agent, &target, form),
            |state, form, files| {
                let id = state.send_mail(agent, target.clone(), form, files)?;
                Ok((Arc::clone(&state.mails), id))
            },
        )
    }

    fn start_job(
        &self,
        agent: AgentId,
        request: office_core::rack::AgentJobRequest,
        todo: Option<TodoId>,
    ) -> Result<JobView, String> {
        self.start_agent_job(agent, request, todo)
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
