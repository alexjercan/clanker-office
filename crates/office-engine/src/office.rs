//! All floors of the app: open, close, and the limit of live floors.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use office_core::api::{
    CloseResult, FloorApi, FloorEntry, FolderContents, OfficeApi, OpenAnswer, OpenId, OpenState,
    SettingsApi,
};
use office_core::ids::{FileId, FloorId, TicketId, TodoId};
use office_core::printer::NewFile;
use office_core::recent::{RecentFile, RecentFloors};
use office_core::resources::Resources;
use office_core::resume::ResumeFile;
use office_core::settings::VoiceSettings;
use office_core::state::{Folders, resolve};
use office_core::theme::Themes;
use office_core::ticket::{TicketForm, TicketOrigin, TicketSource};
use office_core::todo::TodoFields;
use office_harnesses::environment::Environment;
use office_harnesses::voice::Dictation;
use office_machines::TrustStore;
use office_mcp::browser::bridge::{
    Bridge, BridgeOptions, Recording, ReviewFloor, ReviewHost, Speech,
};
use office_mcp::browser::install::BrowserFolders;
use office_mcp::browser::push::{Action, Control, Recipient, TodoFiles};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::floor::{Common, Shared, lock};
use crate::store::{self, Found};
use crate::text;

/// Another floor opens only if one of these can go.
pub const FLOOR_LIMIT: usize = 8;
/// An idle agent sleeps after this time.
pub const IDLE_SLEEP: Duration = Duration::from_secs(10 * 60);
pub const IDLE_SLEEP_VARIABLE: &str = "OFFICE_IDLE_SLEEP_SECS";
const READ_FAILED: &str = "Could not read the recent offices.";
const SAVE_FAILED: &str = "Could not save the recent offices.";
const RESUME_FAILED: &str = "Could not read the interrupted turns.";

pub struct OfficeOptions {
    pub folders: Folders,
    pub resources: Resources,
    /// The harnesses and the jobs get these variables.
    pub environment: Environment,
    /// It must have several threads.
    pub runtime: Handle,
    /// See `idle_sleep`.
    pub idle_sleep: Duration,
    /// `None` turns browser review off.
    pub browsers: Option<BrowserFolders>,
    pub settings: Option<Arc<dyn SettingsApi>>,
}

/// The time from `OFFICE_IDLE_SLEEP_SECS`, or the default time.
pub fn idle_sleep(environment: &Environment) -> Result<Duration, String> {
    let Some(value) = environment.get(IDLE_SLEEP_VARIABLE) else {
        return Ok(IDLE_SLEEP);
    };
    value
        .to_str()
        .and_then(|value| value.parse().ok())
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
        .ok_or_else(|| format!("{IDLE_SLEEP_VARIABLE} must be a number of seconds above 0."))
}

struct Opening {
    project: PathBuf,
    state: OpenState,
}

#[derive(Default)]
struct Registry {
    recent: RecentFloors,
    /// The newest visit first.
    live: Vec<Arc<Shared>>,
    /// These floors still save their state.
    closing: Vec<PathBuf>,
    openings: BTreeMap<OpenId, Opening>,
    last_open: u64,
    notices: Vec<String>,
    /// The app ends.
    ended: bool,
}

struct Inner {
    me: Weak<Inner>,
    common: Common,
    recent: RecentFile,
    registry: Mutex<Registry>,
    /// Only one project opens at a time, so that the limit is exact.
    gate: tokio::sync::Mutex<()>,
    /// It changes when a floor closed.
    closed: watch::Sender<()>,
    tasks: Mutex<JoinSet<()>>,
    bridge: Mutex<Option<Bridge>>,
    settings: Option<Arc<dyn SettingsApi>>,
}

/// The floors of this app. Call `shutdown` before the end of the app.
pub struct Office {
    inner: Arc<Inner>,
}

impl Office {
    /// Read the startup state and reopen interrupted projects in the background.
    pub fn start(options: OfficeOptions) -> Self {
        let OfficeOptions {
            folders,
            resources,
            environment,
            runtime,
            idle_sleep,
            browsers,
            settings,
        } = options;
        let recent = RecentFile::new(folders.clone());
        let mut registry = Registry::default();
        match recent.load() {
            Ok(list) => registry.recent = list,
            Err(error) => registry.notices.push(format!("{READ_FAILED}\n{error}")),
        }
        let scheduler = Arc::new(crate::rack_queue::Scheduler::new(1, None));
        let detection = Arc::clone(&scheduler);
        runtime.spawn_blocking(move || detection.detect());
        let inner = Arc::new_cyclic(|me: &Weak<Inner>| {
            let office = me.clone();
            Inner {
                me: me.clone(),
                common: Common {
                    scheduler,
                    folders: folders.clone(),
                    resume: ResumeFile::new(folders.clone()),
                    resume_error: Arc::default(),
                    sampler: Arc::default(),
                    trust: TrustStore::new(folders.clone()),
                    resources,
                    environment,
                    runtime: runtime.clone(),
                    idle_sleep,
                    browser_issue: Arc::new(move || {
                        let office = office.upgrade()?;
                        let bridge = lock(&office.bridge);
                        bridge.as_ref().and_then(Bridge::issue)
                    }),
                },
                recent,
                registry: Mutex::new(registry),
                gate: tokio::sync::Mutex::default(),
                closed: watch::Sender::new(()),
                tasks: Mutex::default(),
                bridge: Mutex::default(),
                settings,
            }
        });
        let notify = Arc::downgrade(&inner);
        let _runtime = runtime.enter();
        let bridge = Bridge::start(BridgeOptions {
            folders,
            browsers,
            host: Arc::new(Reviews(Arc::downgrade(&inner))),
            notify: Arc::new(move |text| {
                if let Some(inner) = notify.upgrade() {
                    inner.notice(text);
                }
            }),
        });
        *lock(&inner.bridge) = Some(bridge);
        inner.spawn(Arc::clone(&inner).reopen());
        Self { inner }
    }

    /// Close all floors and wait for their state. It must not run in a task of the runtime.
    pub fn shutdown(&self) {
        let inner = Arc::clone(&self.inner);
        self.inner.common.runtime.block_on(inner.end());
    }
}

impl Inner {
    fn notice(&self, text: String) {
        let mut registry = lock(&self.registry);
        if !registry.notices.contains(&text) {
            registry.notices.push(text);
        }
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}
        tasks.spawn_on(task, &self.common.runtime);
    }

    fn live(&self, floor: FloorId) -> Option<Arc<Shared>> {
        let registry = lock(&self.registry);
        let found = registry.live.iter().find(|live| live.id == floor);
        found.cloned()
    }

    fn set_opening(&self, id: OpenId, state: OpenState) {
        if let Some(opening) = lock(&self.registry).openings.get_mut(&id) {
            opening.state = state;
        }
    }

    async fn open(self: Arc<Self>, id: OpenId, project: PathBuf, answer: Option<OpenAnswer>) {
        let _turn = self.gate.lock().await;
        let state = self
            .open_project(project, answer, false)
            .await
            .map(|state| state.unwrap_or_else(|| OpenState::Failed(store::IN_USE.to_owned())))
            .unwrap_or_else(OpenState::Failed);
        self.set_opening(id, state);
    }

    async fn open_project(
        &self,
        project: PathBuf,
        answer: Option<OpenAnswer>,
        recovering: bool,
    ) -> Result<Option<OpenState>, String> {
        if lock(&self.registry).ended {
            return Err(text::NOT_OPEN.to_owned());
        }
        let project = blocking(move || {
            let path =
                resolve(&project).map_err(|error| format!("{}: {error}", project.display()))?;
            if path.is_dir() {
                Ok(path)
            } else {
                Err(format!("{}: this is not a folder.", path.display()))
            }
        })
        .await?;
        self.wait_closed(&project).await;
        if self.is_live(&project) {
            self.record_floor(&project, false).await?;
            if let Some(floor) = self.bring_front(&project) {
                return Ok(Some(OpenState::Ready(floor)));
            }
            // The user closed it at this moment.
            self.wait_closed(&project).await;
        }
        if !self.has_room() {
            return Ok(Some(OpenState::TooManyFloors));
        }
        let folders = self.common.folders.clone();
        let path = project.clone();
        let opened = match blocking(move || store::open(&folders, &path, answer)).await? {
            Found::Ready(opened) => *opened,
            Found::InUse => return Ok(None),
            Found::Damaged { error, repair } => {
                return Ok(Some(OpenState::Damaged { error, repair }));
            }
        };
        // Recheck the marker with the floor lock held. The other Office may
        // have completed the turn and closed this floor since startup.
        let resume = self.common.resume.clone();
        let path = project.clone();
        let interrupted = match blocking(move || resume.agents(&path)).await {
            Ok(agents) => agents,
            Err(error) => {
                self.resume_notice(error);
                Default::default()
            }
        };
        if recovering && interrupted.is_empty() {
            return Ok(None);
        }
        if !self.make_room().await {
            return Ok(Some(OpenState::TooManyFloors));
        }
        let floor = self.record_floor(&project, recovering).await?;
        let shared = Shared::open(floor, project, opened, self.common.clone(), interrupted).await?;
        let mut registry = lock(&self.registry);
        if recovering {
            registry.live.push(shared);
        } else {
            registry.live.insert(0, shared);
        }
        Ok(Some(OpenState::Ready(floor)))
    }

    async fn reopen(self: Arc<Self>) {
        let resume = self.common.resume.clone();
        let mut interrupted = match blocking(move || resume.load()).await {
            Ok(floors) => floors,
            Err(error) => {
                self.resume_notice(error);
                return;
            }
        };
        if interrupted.is_empty() {
            return;
        }
        let recent: Vec<_> = lock(&self.registry)
            .recent
            .floors()
            .iter()
            .filter(|floor| interrupted.remove(&floor.path).is_some())
            .map(|floor| floor.path.clone())
            .collect();
        for project in recent.into_iter().chain(interrupted.into_keys()) {
            let _turn = self.gate.lock().await;
            {
                let registry = lock(&self.registry);
                if registry.ended || registry.live.len() >= FLOOR_LIMIT {
                    return;
                }
            }
            if self.is_live(&project) {
                continue;
            }
            let path = project.clone();
            let exists = blocking(move || match std::fs::metadata(path) {
                Ok(info) => Ok(info.is_dir()),
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                {
                    Ok(false)
                }
                Err(error) => Err(error.to_string()),
            })
            .await;
            let error = match exists {
                Ok(false) => {
                    self.clear_resume(project.clone()).await;
                    None
                }
                Ok(true) => match self.open_project(project.clone(), None, true).await {
                    Ok(None | Some(OpenState::Ready(_))) => None,
                    Ok(Some(OpenState::Damaged { error, .. })) | Err(error) => Some(error),
                    Ok(Some(_)) => return,
                },
                Err(error) => Some(error),
            };
            if let Some(error) = error {
                self.notice(format!("Could not reopen {}.\n{error}", project.display()));
            }
        }
    }

    fn resume_notice(&self, error: String) {
        if self.common.new_resume_error(&error) {
            self.notice(format!("{RESUME_FAILED}\n{error}"));
        }
    }

    async fn clear_resume(&self, project: PathBuf) {
        let resume = self.common.resume.clone();
        match blocking(move || resume.remove(&project)).await {
            Ok(()) => self.common.resume_saved(),
            Err(error) => self.resume_notice(error),
        }
    }

    fn is_live(&self, project: &Path) -> bool {
        let registry = lock(&self.registry);
        registry.live.iter().any(|live| live.project == project)
    }

    fn bring_front(&self, project: &Path) -> Option<FloorId> {
        let mut registry = lock(&self.registry);
        let index = registry
            .live
            .iter()
            .position(|live| live.project == project)?;
        let live = registry.live.remove(index);
        let floor = live.id;
        registry.live.insert(0, live);
        Some(floor)
    }

    /// Wait for the last save of the same project.
    async fn wait_closed(&self, project: &Path) {
        let mut closed = self.closed.subscribe();
        while lock(&self.registry)
            .closing
            .iter()
            .any(|closing| closing == project)
        {
            // The sender lives as long as this value.
            let _ = closed.changed().await;
        }
    }

    async fn record_floor(&self, project: &Path, recovering: bool) -> Result<FloorId, String> {
        let live: Vec<FloorId> = lock(&self.registry)
            .live
            .iter()
            .map(|live| live.id)
            .collect();
        let recent = self.recent.clone();
        let project = project.to_owned();
        let (list, floor) = blocking(move || {
            let is_live = |floor| live.contains(&floor);
            if recovering {
                recent.remember(&project, is_live)
            } else {
                recent.visit(&project, is_live)
            }
        })
        .await?;
        lock(&self.registry).recent = list;
        Ok(floor)
    }

    fn has_room(&self) -> bool {
        let live = lock(&self.registry).live.clone();
        live.len() < FLOOR_LIMIT || live.iter().any(|floor| floor.is_asleep())
    }

    /// Unload the oldest floor that sleeps, if there are too many.
    async fn make_room(&self) -> bool {
        let live = lock(&self.registry).live.clone();
        if live.len() < FLOOR_LIMIT {
            return true;
        }
        let Some(oldest) = live.iter().rev().find(|floor| floor.is_asleep()) else {
            return false;
        };
        if self.take(oldest.id).is_some() {
            self.end_floor(Arc::clone(oldest), false).await;
        }
        true
    }

    /// The floor is not live any more. `end_floor` must follow.
    fn take(&self, floor: FloorId) -> Option<Arc<Shared>> {
        let mut registry = lock(&self.registry);
        let index = registry.live.iter().position(|live| live.id == floor)?;
        let floor = registry.live.remove(index);
        registry.closing.push(floor.project.clone());
        Some(floor)
    }

    async fn end_floor(&self, floor: Arc<Shared>, preserve_turns: bool) {
        let result = floor.close(preserve_turns).await;
        if let Err(error) = result {
            self.notice(format!("{}: {error}", floor.project.display()));
        }
        // Problems that the user did not see yet.
        for text in FloorApi::drain_notices(&*floor) {
            self.notice(format!("{}: {text}", floor.project.display()));
        }
        lock(&self.registry)
            .closing
            .retain(|project| *project != floor.project);
        self.closed.send_replace(());
    }

    async fn end(self: Arc<Self>) {
        drop(lock(&self.bridge).take());
        let live = {
            let _turn = self.gate.lock().await;
            let mut registry = lock(&self.registry);
            registry.ended = true;
            registry.live.clone()
        };
        let mut endings = JoinSet::new();
        for floor in live {
            if self.take(floor.id).is_some() {
                let office = Arc::clone(&self);
                endings.spawn(async move { office.end_floor(floor, true).await });
            }
        }
        while endings.join_next().await.is_some() {}
        let mut tasks = std::mem::take(&mut *lock(&self.tasks));
        while tasks.join_next().await.is_some() {}
    }
}

/// Run work with files on a thread that can wait.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
}

/// The subfolders that are not hidden.
fn read_folder(folder: &Path) -> std::io::Result<FolderContents> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        // A link to a folder is a folder too.
        if !name.as_encoded_bytes().starts_with(b".") && entry.path().is_dir() {
            names.push(name);
        }
    }
    names.sort();
    Ok(FolderContents::Folders(names))
}

impl OfficeApi for Office {
    fn floors(&self) -> Vec<FloorEntry> {
        let registry = lock(&self.inner.registry);
        let entry = |known: &office_core::recent::RecentFloor| FloorEntry {
            floor: known.floor,
            path: known.path.clone(),
            live: registry
                .live
                .iter()
                .find(|live| live.id == known.floor)
                .map(|live| live.work()),
        };
        registry.recent.floors().iter().map(entry).collect()
    }

    fn floor(&self, floor: FloorId) -> Option<Arc<dyn FloorApi>> {
        self.inner
            .live(floor)
            .map(|floor| floor as Arc<dyn FloorApi>)
    }

    fn open(&self, project: &Path) -> OpenId {
        let id = {
            let mut registry = lock(&self.inner.registry);
            registry.last_open += 1;
            let id = OpenId(registry.last_open);
            let opening = Opening {
                project: project.to_owned(),
                state: OpenState::Opening,
            };
            registry.openings.insert(id, opening);
            id
        };
        let open = Arc::clone(&self.inner).open(id, project.to_owned(), None);
        self.inner.spawn(open);
        id
    }

    fn opening(&self, id: OpenId) -> OpenState {
        lock(&self.inner.registry).openings.get(&id).map_or_else(
            || OpenState::Failed("Unknown project request.".to_owned()),
            |opening| opening.state.clone(),
        )
    }

    fn answer(&self, id: OpenId, answer: OpenAnswer) {
        let project = {
            let mut registry = lock(&self.inner.registry);
            let Some(opening) = registry.openings.get_mut(&id) else {
                return;
            };
            let fits = matches!(
                (&opening.state, answer),
                (OpenState::Damaged { .. }, OpenAnswer::Repair)
                    | (
                        OpenState::TooManyFloors | OpenState::Failed(_) | OpenState::Damaged { .. },
                        OpenAnswer::Retry
                    )
            );
            if !fits {
                return;
            }
            opening.state = OpenState::Opening;
            opening.project.clone()
        };
        let open = Arc::clone(&self.inner).open(id, project, Some(answer));
        self.inner.spawn(open);
    }

    fn close(&self, floor: FloorId, force: bool) -> CloseResult {
        let Some(live) = self.inner.live(floor) else {
            return CloseResult::NotOpen;
        };
        let work = live.work();
        if work.is_working() && !force {
            return CloseResult::Working(work);
        }
        if let (Some(live), Some(office)) = (self.inner.take(floor), self.inner.me.upgrade()) {
            self.inner
                .spawn(async move { office.end_floor(live, false).await });
        }
        CloseResult::Closing
    }

    fn forget(&self, floor: FloorId) {
        if self.inner.live(floor).is_some() {
            return;
        }
        let Some(office) = self.inner.me.upgrade() else {
            return;
        };
        self.inner.spawn(async move {
            let _turn = office.gate.lock().await;
            if office.live(floor).is_some() {
                return;
            }
            let project = lock(&office.registry)
                .recent
                .floors()
                .iter()
                .find(|entry| entry.floor == floor)
                .map(|entry| entry.path.clone());
            let Some(project) = project else { return };
            office.wait_closed(&project).await;
            office.clear_resume(project).await;
            let recent = office.recent.clone();
            match blocking(move || recent.remove(floor)).await {
                Ok(list) => lock(&office.registry).recent = list,
                Err(error) => office.notice(format!("{SAVE_FAILED}\n{error}")),
            }
        });
    }

    fn list_folder(&self, folder: &Path) -> Receiver<FolderContents> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let folder = folder.to_owned();
        self.inner.common.runtime.spawn_blocking(move || {
            let contents = read_folder(&folder).unwrap_or_else(|error| match error.kind() {
                ErrorKind::NotFound | ErrorKind::NotADirectory => FolderContents::Missing,
                _ => FolderContents::Failed(format!("{}: {error}", folder.display())),
            });
            // The user can be in another folder already.
            let _ = sender.send(contents);
        });
        receiver
    }

    fn drain_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.inner.registry).notices)
    }
}

/// The browser review of the app. The bridge must not keep the office alive.
struct Reviews(Weak<Inner>);

impl Reviews {
    fn floor(&self, floor: FloorId) -> Result<Arc<Shared>, String> {
        let floor = self.0.upgrade().and_then(|office| office.live(floor));
        floor.ok_or_else(|| text::NOT_OPEN.to_owned())
    }
}

impl ReviewHost for Reviews {
    fn floors(&self) -> Vec<ReviewFloor> {
        let Some(office) = self.0.upgrade() else {
            return Vec::new();
        };
        let live = lock(&office.registry).live.clone();
        live.iter()
            .map(|floor| ReviewFloor {
                id: floor.id,
                path: floor.project.clone(),
            })
            .collect()
    }

    fn create_ticket(
        &self,
        floor: FloorId,
        form: TicketForm,
        source: TicketSource,
        origin: TicketOrigin,
    ) -> Result<TicketId, String> {
        self.floor(floor)?.create_ticket(form, source, origin)
    }

    fn push_todo(
        &self,
        floor: FloorId,
        nonce: String,
        fields: TodoFields,
        parent: Option<TodoId>,
        files: TodoFiles,
    ) -> Result<TodoId, String> {
        self.floor(floor)?.push_todo(nonce, fields, parent, files)
    }

    fn push_file(
        &self,
        floor: FloorId,
        nonce: String,
        file: NewFile,
        source: String,
        keep: bool,
    ) -> Result<FileId, String> {
        self.floor(floor)?.push_file(nonce, file, source, keep)
    }

    fn action(&self, floor: FloorId, action: Action) -> Result<Value, String> {
        let floor = self.floor(floor)?;
        match action {
            Action::Control(control) => floor.bridge_control(control),
            Action::TodoList(filter) => {
                let mut state = floor.lock();
                let printer = state.view_printer();
                Ok(state.todos.list_json(filter, &printer))
            }
            Action::TodoChange(change, files) => {
                let id = floor.external_todo(change, files)?;
                Ok(json!({"todo": id}))
            }
            Action::MailList => {
                let state = floor.lock();
                let mails: Vec<_> = state
                    .mails
                    .newest()
                    .into_iter()
                    .map(|mail| {
                        let mut entry = mail.entry();
                        entry["archived"] = json!(mail.archived);
                        entry["unread"] = json!(mail.unread);
                        entry
                    })
                    .collect();
                Ok(json!({"mails": mails}))
            }
            Action::MailSend {
                to,
                subject,
                form,
                author,
            } => {
                let id = match to {
                    Recipient::Id(id) => id,
                    Recipient::Name(name) => {
                        let state = floor.lock();
                        let mut agents = state.agents().filter(|agent| agent.name == name);
                        let to = agents.next().ok_or(text::UNKNOWN_AGENT)?.id;
                        if agents.next().is_some() {
                            return Err(
                                "More than one agent has that name. Use an agent ID.".into()
                            );
                        }
                        to
                    }
                };
                let mail = floor.send_addressed_mail(id, subject, form, author, "external")?;
                Ok(json!({"mail": mail}))
            }
            Action::MailReply { id, form, author } => {
                floor.answer_mail(id, form, author, "external")?;
                Ok(json!({"mail": id}))
            }
        }
    }

    fn settings(&self, action: Control) -> Result<Value, String> {
        let office = self.0.upgrade().ok_or(text::NOT_OPEN)?;
        let settings = office
            .settings
            .as_ref()
            .ok_or("Settings are unavailable.")?;
        match action {
            Control::SettingsGet => {}
            Control::SettingsSet { theme, sounds } => {
                if theme.is_none() && sounds.is_none() {
                    return Err("Supply a theme or sounds setting.".into());
                }
                if let Some(theme) = theme {
                    let themes = Themes::load(&office.common.resources)?;
                    if themes.find(&theme).is_none() {
                        return Err("Unknown theme.".into());
                    }
                    settings.save_theme(&theme);
                }
                if let Some(sounds) = sounds {
                    settings.save_sounds(sounds);
                }
            }
            _ => return Err(office_mcp::browser::bridge::ERROR_INVALID.into()),
        }
        let look = settings.look();
        Ok(json!({"theme": look.theme, "sounds": look.sounds, "problem": settings.look_problem()}))
    }

    fn start_speech(&self) -> Result<Speech, String> {
        let office = self.0.upgrade().ok_or(text::NOT_OPEN)?;
        let folders = &office.common.folders;
        // The settings window can have changed them since the last recording.
        let settings = VoiceSettings::load(folders).map_err(|error| error.to_string())?;
        let started = Dictation::start(settings.value, &folders.app(), &office.common.environment);
        let (dictation, events) = started.map_err(|error| error.to_string())?;
        Ok(Speech {
            recording: Box::new(GameSpeech(dictation)),
            events,
        })
    }
}

struct GameSpeech(Dictation);

impl Recording for GameSpeech {
    fn stop(&self) {
        self.0.stop();
    }
}
