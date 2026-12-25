//! Fixture data in place of the engine. The tests and the capture tool use it.

#![allow(dead_code, reason = "each user needs a part of this module")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};

use office_core::account::AccountView;
use office_core::agent::{AgentSummary, Avatar, Desk, ProcessState, TurnState};
use office_core::api::{
    AgentView, CloseResult, Command, DictationEvent, DictationState, FloorApi, FloorEntry,
    FloorView, FloorWork, FolderContents, OfficeApi, OpenAnswer, OpenId, OpenState, Outcome,
    SettingsApi, VoiceCheck, VoiceView,
};
use office_core::content::{Prompt, Skill};
use office_core::event::{Activity, AgentEvent, EventBatch};
use office_core::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use office_core::ids::{AgentId, FloorId, JobId, TodoId};
use office_core::job::JobOutput;
use office_core::machine::{Bay, Inspector, MachineStatus, MachineView, MachinesView, Sprite};
use office_core::models::{Model, ModelCatalog};
use office_core::settings::{FloorSettings, VoiceSettings};
use office_core::todo::{TodoFile, TodoRecord, TodoStatus, TodoTree};
use office_core::transcript::{Record, TranscriptView};
use serde_json::{Value, json};

pub const TEST_MODEL: &str = "test/gpt";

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
        files: Vec::new(),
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
        footprint: bay.footprint(),
        spots: bay.spots().to_vec(),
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
            parent_id: parent.map(id),
            assigned_to: agent.map(agent_id),
            description: String::new(),
            created_by: None,
            collapsed: false,
        });
    TodoTree::load(TodoFile {
        last_id: list.iter().map(|task| id(task.0)).max(),
        collapsed: false,
        tasks: tasks.collect(),
    })
    .unwrap()
}

#[derive(Default)]
struct FloorState {
    transcripts: BTreeMap<AgentId, TranscriptView>,
    drafts: BTreeMap<AgentId, String>,
    events: Vec<AgentEvent>,
    notices: Vec<String>,
    settings: FloorSettings,
    commands: Vec<Command>,
    /// The next command fails with this error.
    error: Option<String>,
    unsent: Option<String>,
}

pub struct FakeFloor {
    view: Mutex<Arc<FloorView>>,
    state: Mutex<FloorState>,
}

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

    pub fn set_theme(&self, theme: &str) {
        lock(&self.state).settings.theme = Some(theme.into());
    }

    pub fn set_sounds(&self, sounds: bool) {
        lock(&self.state).settings.sounds = sounds;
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

    pub fn return_text(&self, agent: u32, text: &str) {
        lock(&self.state).unsent = Some(text.into());
        self.change_agent(agent, |agent| agent.has_unsent = true);
    }

    pub fn take_commands(&self) -> Vec<Command> {
        std::mem::take(&mut lock(&self.state).commands)
    }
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
        state.commands.push(command);
        state.error.take().map_or(Ok(Outcome::Done), Err)
    }

    fn drain_events(&self) -> EventBatch {
        EventBatch {
            events: std::mem::take(&mut lock(&self.state).events),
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

    fn settings(&self) -> FloorSettings {
        lock(&self.state).settings.clone()
    }

    fn save_settings(&self, settings: FloorSettings) {
        lock(&self.state).settings = settings;
    }

    fn job_output(&self, _: AgentId, _: JobId, _: Option<u64>) -> Option<JobOutput> {
        None
    }

    fn job_log(&self, _: AgentId, _: JobId) -> Option<PathBuf> {
        None
    }
}

#[derive(Default)]
struct OfficeState {
    floors: Vec<Arc<FakeFloor>>,
    /// Known projects that are not open.
    closed: Vec<(FloorId, PathBuf)>,
    /// What `opening` tells for a folder without a floor.
    opening: Option<OpenState>,
    opened: Vec<PathBuf>,
    answers: Vec<OpenAnswer>,
    notices: Vec<String>,
    /// The subfolders of a folder. A folder that is not here does not exist.
    folders: BTreeMap<PathBuf, Vec<String>>,
    start_settings: FloorSettings,
}

/// `open` finds the floors of the list at once.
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

    pub fn set_start_theme(&self, theme: &str) {
        lock(&self.0).start_settings.theme = Some(theme.into());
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
    fn start_settings(&self) -> FloorSettings {
        lock(&self.0).start_settings.clone()
    }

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
            Some(floor) => OpenState::Ready(floor.id()),
            None => state.opening.clone().unwrap_or(OpenState::Opening),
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

#[derive(Default)]
struct SettingsState {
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

    /// The service sends text.
    pub fn say(&self, text: &str) {
        let mut state = lock(&self.0);
        state.dictation.heard = true;
        state.events.push(DictationEvent::Text(text.into()));
    }

    pub fn fail_next(&self, error: &str) {
        lock(&self.0).error = Some(error.into());
    }

    /// The last text arrived.
    pub fn finish(&self) {
        let mut state = lock(&self.0);
        state.dictation.recording = false;
        state.dictation.transcribing = false;
    }
}

impl SettingsApi for FakeSettings {
    fn accounts(&self) -> Vec<AccountView> {
        Vec::new()
    }

    fn refresh_accounts(&self) {}

    fn harness_problem(&self, harness: Harness) -> Option<String> {
        lock(&self.0).problems.get(&harness).cloned()
    }

    fn models(&self) -> Arc<ModelCatalog> {
        lock(&self.0).models.clone()
    }

    fn models_warning(&self) -> Option<String> {
        lock(&self.0).models_warning.clone()
    }

    fn add_model(&self, _: Harness, _: Model) -> Result<(), String> {
        Ok(())
    }

    fn remove_model(&self, _: Harness, _: &str) -> Result<(), String> {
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

    fn refresh_content(&self) {}

    fn voice(&self) -> VoiceView {
        VoiceView {
            settings: VoiceSettings::default(),
            warning: None,
            check: VoiceCheck::Ready,
            recorder: "test",
            recorder_unavailable: None,
            microphone: VoiceCheck::Ready,
        }
    }

    fn save_voice(&self, _: VoiceSettings) -> Result<(), String> {
        Ok(())
    }

    fn check_voice(&self, _: VoiceSettings) {}

    fn check_microphone(&self) {}

    fn start_dictation(&self) -> Result<(), String> {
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
        let mut state = lock(&self.0);
        state.dictation.recording = false;
        state.dictation.transcribing = true;
    }

    fn cancel_dictation(&self) {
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
