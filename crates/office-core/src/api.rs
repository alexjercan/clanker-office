//! What the user interface needs from the engine. A fixture can implement these traits for screenshots.

use std::path::PathBuf;
use std::sync::Arc;

use crate::account::AccountView;
use crate::agent::{AgentSummary, Avatar, Desk};
use crate::content::{Prompt, Skill, SkillId};
use crate::event::EventBatch;
use crate::floor::PresentedFile;
use crate::harness::{AgentConfig, Harness};
use crate::ids::{AgentId, FloorId, JobId, QuestionId, TodoId};
use crate::job::{JobOutput, JobView};
use crate::models::{Model, ModelCatalog};
use crate::question::{Answer, Question};
use crate::settings::{FloorSettings, VoiceSettings};
use crate::todo::{TodoChange, TodoTree};
use crate::transcript::TranscriptView;

/// One agent with all that its windows show, without the transcript.
#[derive(Clone, Debug)]
pub struct AgentView {
    pub summary: AgentSummary,
    pub question: Option<Question>,
    pub initial_prompt: String,
    pub skills: Vec<SkillId>,
    pub jobs: Vec<JobView>,
    /// The printer list, oldest first.
    pub files: Vec<PresentedFile>,
    /// A prompt of the user waits for the start of the harness.
    pub opening_queued: bool,
    /// The engine holds text that no harness received. Take it with `Command::TakeUnsent`.
    pub has_unsent: bool,
}

/// All agents and to-dos of a floor at one time.
#[derive(Clone, Debug)]
pub struct FloorView {
    pub floor: FloorId,
    pub path: PathBuf,
    /// It changes with each change of the view.
    pub revision: u64,
    pub selected: Option<AgentId>,
    /// In the order of the IDs.
    pub agents: Vec<AgentView>,
    pub todos: Arc<TodoTree>,
    pub presets: Vec<Prompt>,
    /// Why this app has no browser review.
    pub browser_issue: Option<String>,
}

impl FloorView {
    pub fn agent(&self, id: AgentId) -> Option<&AgentView> {
        self.agents.iter().find(|agent| agent.summary.id == id)
    }
}

/// The hire form and the edit form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentForm {
    pub name: String,
    pub config: AgentConfig,
    pub avatar: Avatar,
    pub parent: Option<AgentId>,
    /// Zero turns automatic compaction off.
    pub compact_threshold: u32,
    pub auto_claim_todos: bool,
    /// Empty text removes the instructions.
    pub initial_prompt: String,
    pub skills: Vec<SkillId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `None` takes the first free desk.
    Hire {
        desk: Option<Desk>,
        form: AgentForm,
    },
    Edit {
        agent: AgentId,
        form: AgentForm,
    },
    /// Remove an agent and all agents below it.
    Fire {
        agent: AgentId,
    },
    Select {
        agent: AgentId,
    },
    Prompt {
        agent: AgentId,
        text: String,
    },
    Cancel {
        agent: AgentId,
    },
    Answer {
        agent: AgentId,
        question: QuestionId,
        answers: Vec<Answer>,
    },
    DismissQuestion {
        agent: AgentId,
        question: QuestionId,
    },
    Compact {
        agent: AgentId,
        instructions: Option<String>,
    },
    /// Clear the conversation and start a new session.
    Reset {
        agent: AgentId,
    },
    /// Ask a temporary copy of the session.
    SideQuestion {
        agent: AgentId,
        text: String,
    },
    /// Make an away agent available again.
    Return {
        agent: AgentId,
    },
    /// Take the text that no harness received. The message box shows it again.
    TakeUnsent {
        agent: AgentId,
    },
    Todo(TodoChange),
    StopJob {
        agent: AgentId,
        job: JobId,
    },
    RemoveJob {
        agent: AgentId,
        job: JobId,
    },
    /// Remove a file from the printer list. The file on the disk stays.
    DetachFile {
        agent: AgentId,
        path: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Hired(AgentId),
    Todo(Option<TodoId>),
    Unsent(Option<String>),
}

/// One live floor. No function waits for a disk, a process or the network.
pub trait FloorApi: Send + Sync {
    fn id(&self) -> FloorId;

    /// It is cheap: a view that did not change is the same `Arc`.
    fn view(&self) -> Arc<FloorView>;

    /// `None` if the transcript did not change since the known revision.
    fn transcript(&self, agent: AgentId, known: Option<u64>) -> Option<TranscriptView>;

    /// The error is a text for the user.
    fn execute(&self, command: Command) -> Result<Outcome, String>;

    /// The events since the last call.
    fn drain_events(&self) -> EventBatch;

    /// Errors and warnings for the user since the last call.
    fn drain_notices(&self) -> Vec<String>;

    fn draft(&self, agent: AgentId) -> String;
    fn save_draft(&self, agent: AgentId, text: &str);

    fn settings(&self) -> FloorSettings;
    fn save_settings(&self, settings: FloorSettings);

    /// `None` if there is no such job, or if its output did not change since the known revision.
    fn job_output(&self, agent: AgentId, job: JobId, known: Option<u64>) -> Option<JobOutput>;
}

/// The result of a check of the speech-to-text service or of the microphone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VoiceCheck {
    #[default]
    NotChecked,
    Checking,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceView {
    pub settings: VoiceSettings,
    /// Why the settings are not usable.
    pub warning: Option<String>,
    pub check: VoiceCheck,
    pub recorder: &'static str,
    /// Why the microphone cannot start.
    pub recorder_unavailable: Option<String>,
    pub microphone: VoiceCheck,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DictationState {
    pub recording: bool,
    /// The recording ended, but some text can still arrive.
    pub transcribing: bool,
    /// This recording gave some text.
    pub heard: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictationEvent {
    Text(String),
    /// The recording ended because of this error.
    Error(String),
}

/// Settings of all floors: accounts, models, voice, and the content for the hire form.
pub trait SettingsApi: Send + Sync {
    fn accounts(&self) -> Vec<AccountView>;
    /// Start the account probes again.
    fn refresh_accounts(&self);

    fn models(&self) -> Arc<ModelCatalog>;
    /// Why the model catalog is not usable.
    fn models_warning(&self) -> Option<String>;
    fn add_model(&self, harness: Harness, model: Model) -> Result<(), String>;
    fn remove_model(&self, harness: Harness, id: &str) -> Result<(), String>;

    fn skills(&self) -> Arc<Vec<Skill>>;
    /// Packaged templates first, then the custom prompts of the user.
    fn prompts(&self) -> Arc<Vec<Prompt>>;
    /// The first problem with the files of skills and prompts.
    fn content_problem(&self) -> Option<String>;
    /// Read the files of skills and prompts again.
    fn refresh_content(&self);

    fn voice(&self) -> VoiceView;
    fn save_voice(&self, settings: VoiceSettings) -> Result<(), String>;
    /// Send one second of silence to the service with these settings.
    fn check_voice(&self, settings: VoiceSettings);
    /// Check that the default input gives audio.
    fn check_microphone(&self);

    fn start_dictation(&self) -> Result<(), String>;
    /// Send the rest of the recording.
    fn stop_dictation(&self);
    /// Drop the rest of the recording.
    fn cancel_dictation(&self);
    fn dictation(&self) -> DictationState;
    fn drain_dictation(&self) -> Vec<DictationEvent>;
}
