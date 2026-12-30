//! What the user interface needs from the engine. A fixture can implement these traits for screenshots.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use crate::account::AccountView;
use crate::agent::{AgentSummary, Avatar, Desk};
use crate::content::{Prompt, Skill, SkillId};
use crate::event::EventBatch;

use crate::harness::{AgentConfig, Harness};
use crate::ids::{
    AgentId, CommentId, FileId, FloorId, JobId, MachineId, MailId, QuestionId, TicketId, TodoId,
};
use crate::job::{JobOutput, JobView};
use crate::machine::{MachinesView, SecretValue};
use crate::mail::{MailForm, MailsView};
use crate::models::{Model, ModelCatalog};
use crate::printer::{NewFile, PrinterView};
use crate::question::{Answer, Question};
use crate::repository::{GitHub, History, PushPlan, RemoteBranch};
use crate::settings::{LookSettings, VoiceSettings};
use crate::ticket::{TicketForm, TicketHandler, TicketsView};
use crate::todo::{TodoChange, TodoForm, TodoTarget, TodoTree};
use crate::transcript::TranscriptView;
use crate::utilization::UtilizationView;
use crate::work::{
    ChangePart, Changes, FileChange as ChangedFile, FileLines, FileMode, LinePlace, WorkSource,
};

/// One agent with all that its windows show, without the transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentView {
    pub summary: AgentSummary,
    pub question: Option<Question>,
    pub initial_prompt: String,
    pub skills: Vec<SkillId>,
    pub jobs: Vec<JobView>,

    /// A prompt of the user waits for the start of the harness.
    pub opening_queued: bool,
    /// The engine holds text that no harness received. Take it with `Command::TakeUnsent`.
    pub has_unsent: bool,
}

/// All agents, to-dos, tickets, mails and files of a floor at one time.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorView {
    pub floor: FloorId,
    pub path: PathBuf,
    /// It changes with each change of the view.
    pub revision: u64,
    pub selected: Option<AgentId>,
    /// In the order of the IDs.
    pub agents: Vec<AgentView>,
    pub todos: Arc<TodoTree>,
    pub tickets: Arc<TicketsView>,
    pub mails: Arc<MailsView>,
    pub printer: Arc<PrinterView>,
    pub presets: Vec<Prompt>,
    /// Why this app has no browser review.
    pub browser_issue: Option<String>,
    /// An account check runs after a failure of an agent.
    pub availability_checks: bool,
    pub machines: Arc<MachinesView>,
    /// These agents still have an old list of tools. If there are some, offer `Command::RestartAgents`.
    pub restart_offer: Vec<AgentId>,
}

impl FloorView {
    pub fn agent(&self, id: AgentId) -> Option<&AgentView> {
        self.agents.iter().find(|agent| agent.summary.id == id)
    }
}

/// The hire form and the edit form.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentForm {
    pub name: String,
    pub config: AgentConfig,
    pub avatar: Avatar,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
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
    Ticket(TicketChange),
    Mail(MailChange),

    StopJob {
        agent: AgentId,
        job: JobId,
    },
    RemoveJob {
        agent: AgentId,
        job: JobId,
    },
    File(FileChange),
    Machine {
        machine: MachineId,
        change: MachineChange,
    },
    /// Restart the agents of `FloorView::restart_offer` that do not work, so that they see the new tools.
    /// The working agents restart after their turn.
    RestartAgents,
    /// Hide the offer until the tools change again.
    DismissRestart,
}

/// What the user does with the tickets. `FloorApi::save_ticket` makes and edits them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TicketChange {
    /// The to-dos of the ticket stay. Its files stay for some time in the printer.
    Delete {
        ticket: TicketId,
    },
    /// Make a ticket that is `Declined` or `NeedsYou` new again.
    Retry {
        ticket: TicketId,
    },
    SetHandler(TicketHandler),
}

/// What the user does with a mail. `FloorApi::reply_mail` writes to an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailChange {
    /// The user sees it now.
    Read { mail: MailId },
    /// A new message brings an archived mail back.
    Archive { mail: MailId, archived: bool },
    /// The mail goes with all its messages. Its files stay in the printer for some time.
    Delete { mail: MailId },
}

/// What the user does with the files of the printer. `FloorApi::add_files` makes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// Only a file without a use can go. The original stays.
    Delete { file: FileId },
    /// Without `kept`, a file that nothing uses goes away after some time.
    Keep { file: FileId, kept: bool },
}

/// What the user does with the work of a to-do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkChange {
    Comment {
        place: LinePlace,
        text: String,
    },
    /// Change an own comment that is not sent. `None` deletes it.
    EditComment {
        comment: CommentId,
        text: Option<String>,
    },
    /// The agent gets the text and all comments that are not sent.
    SendBack {
        text: String,
    },
    /// The project gets the work, and the to-do is completed.
    Approve,
}

/// What the user does with an external machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineChange {
    /// The hash is the one of the shown approval.
    Approve {
        hash: String,
    },
    Refuse,
    /// Forget the approval and stop the program. The next start asks again.
    Revoke,
    /// Start it again and read its tools again.
    Refresh,
    /// The arguments are JSON text.
    Test {
        tool: String,
        arguments: String,
    },
    /// `None` removes the variable.
    SetSecret {
        name: String,
        value: Option<SecretValue>,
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

    /// Make a ticket, or change a new one. The engine copies the files and saves the ticket on another thread.
    /// The result comes when the ticket is on the disk. After an error nothing changed, and the text is for the user.
    fn save_ticket(
        &self,
        ticket: Option<TicketId>,
        form: TicketForm,
    ) -> Receiver<Result<TicketId, String>>;

    /// Save the fields and attachments of a to-do together on another thread.
    fn save_todo(&self, target: TodoTarget, form: TodoForm) -> Receiver<Result<TodoId, String>>;

    /// Start mail to an agent. The result comes after the engine copies the files and saves the mail.
    fn send_user_mail(
        &self,
        to: AgentId,
        subject: String,
        form: MailForm,
    ) -> Receiver<Result<MailId, String>>;

    /// Write to the agent of a mail. The engine copies the files and saves the message on another thread.
    /// The result comes when the message is on the disk. After an error nothing changed, and the text is for the user.
    fn reply_mail(&self, mail: MailId, form: MailForm) -> Receiver<Result<(), String>>;

    /// Copy files of the user to the printer on another thread. The result has their IDs in the same order.
    /// It comes when the files are on the disk. After an error nothing changed, and the text is for the user.
    fn add_files(&self, files: Vec<NewFile>) -> Receiver<Result<Vec<FileId>, String>>;

    /// The changes of a work or of the project folder. Git runs on another thread, and the error is for the user.
    fn work_changes(&self, source: WorkSource) -> Receiver<Result<Changes, String>>;

    /// The lines of one file of these changes.
    fn work_file(
        &self,
        source: WorkSource,
        part: ChangePart,
        file: ChangedFile,
        mode: FileMode,
    ) -> Receiver<Result<FileLines, String>>;

    /// Change the work of a to-do. The result comes when the change is on the disk. After an error the project
    /// folder is as before, and the text is for the user.
    fn change_work(&self, todo: TodoId, change: WorkChange) -> Receiver<Result<(), String>>;

    /// The events since the last call.
    fn drain_events(&self) -> EventBatch;

    /// Errors and warnings for the user since the last call.
    fn drain_notices(&self) -> Vec<String>;

    fn draft(&self, agent: AgentId) -> String;
    fn save_draft(&self, agent: AgentId, text: &str);

    /// `None` if there is no such job, or if its output did not change since the known revision.
    fn job_output(&self, agent: AgentId, job: JobId, known: Option<u64>) -> Option<JobOutput>;

    fn rack_commands(&self) -> Result<Vec<crate::rack::CommandRow>, String>;
    fn rack_jobs(&self) -> Vec<crate::rack::RackJob>;
    fn save_command(
        &self,
        id: Option<crate::ids::CommandId>,
        form: crate::rack::CommandForm,
    ) -> Receiver<Result<crate::ids::CommandId, String>>;
    fn delete_command(&self, id: crate::ids::CommandId) -> Receiver<Result<(), String>>;
    fn start_command(&self, id: crate::ids::CommandId) -> Receiver<Result<JobId, String>>;
    fn rack_stop(&self, key: crate::rack::JobKey) -> Result<JobView, String>;
    fn rack_delete(&self, key: crate::rack::JobKey) -> Result<(), String>;
    fn rack_output(&self, key: crate::rack::JobKey, known: Option<u64>) -> Option<JobOutput>;

    /// The file with the complete output of a job. Read it on another thread, because it can be large.
    fn job_log(&self, agent: AgentId, job: JobId) -> Option<PathBuf>;

    /// The newest numbers. The engine measures only while somebody calls this at least each five seconds.
    fn utilization(&self) -> Arc<UtilizationView>;
    /// Measure the disk again. It does nothing during a scan.
    fn scan_disk(&self);

    // Git and GitHub, only for the user. `FloorHost` must not have these functions.
    /// The newest commits. `None`: the project is not a Git repository. For older commits, ask with a larger limit.
    fn history(&self, limit: usize) -> Receiver<Result<Option<History>, String>>;
    /// The changed files of a commit, compared with its first parent.
    fn commit_files(&self, hash: String) -> Receiver<Result<Vec<ChangedFile>, String>>;
    /// Get the new commits of the upstream branch that the user saw. It never makes a commit.
    fn sync(&self, branch: String, from: RemoteBranch) -> Receiver<Result<(), String>>;
    /// Read what a push would do now. It does not use the network.
    fn push_plan(&self) -> Receiver<Result<PushPlan, String>>;
    /// Do exactly this push. If something changed since the plan, it is an error.
    fn push(&self, plan: PushPlan) -> Receiver<Result<(), String>>;
    /// Ask GitHub again.
    fn github(&self) -> Receiver<Result<GitHub, String>>;
}

/// A project that the app opens. The user interface keeps it and asks for the state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpenId(pub u64);

/// How the opening of a project goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenState {
    Opening,
    Ready(FloorId),
    /// The saved state is not usable. `Repair` keeps a copy of the damaged files first.
    Damaged {
        /// It names the file and the field.
        error: String,
        /// What the repair changes or removes.
        repair: Vec<String>,
    },
    /// All floors have work, so none can go away by itself. Close a floor, then answer with `Retry`.
    TooManyFloors,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAnswer {
    Repair,
    Retry,
}

/// The work that a live floor has now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FloorWork {
    pub working_agents: u32,
    pub background_jobs: u32,
    pub questions: u32,
}

impl FloorWork {
    /// Closing the floor interrupts something.
    pub const fn is_working(&self) -> bool {
        self.working_agents > 0 || self.background_jobs > 0
    }
}

/// What the folder browser shows of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderContents {
    /// There is no such folder.
    Missing,
    /// The names of the visible subfolders, in order.
    Folders(Vec<OsString>),
    Failed(String),
}

/// A known project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorEntry {
    pub floor: FloorId,
    pub path: PathBuf,
    /// `None` if the floor is not live.
    pub live: Option<FloorWork>,
}

/// The result of a request to close a floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseResult {
    /// The floor saves its state and ends in the background.
    Closing,
    /// Ask the user, then close with `force`.
    Working(FloorWork),
    NotOpen,
}

/// All floors of the app. No function waits for a disk or a process.
pub trait OfficeApi: Send + Sync {
    /// The projects of the elevator, newest first.
    fn floors(&self) -> Vec<FloorEntry>;
    fn floor(&self, floor: FloorId) -> Option<Arc<dyn FloorApi>>;

    fn open(&self, project: &Path) -> OpenId;
    fn opening(&self, id: OpenId) -> OpenState;
    /// An answer that does not fit the state does nothing.
    fn answer(&self, id: OpenId, answer: OpenAnswer);
    fn close(&self, floor: FloorId, force: bool) -> CloseResult;
    /// Remove a project from the list. Its saved state stays. A live floor also stays.
    fn forget(&self, floor: FloorId);

    /// Read a folder without a wait. The answer arrives later.
    fn list_folder(&self, folder: &Path) -> Receiver<FolderContents>;

    /// Errors and warnings that are not of one floor.
    fn drain_notices(&self) -> Vec<String>;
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

/// Settings of all floors: the look, accounts, models, voice, and the content for the hire form.
pub trait SettingsApi: Send + Sync {
    /// The theme and the sounds of all floors and of the start screen, and the floor for bug reports.
    fn look(&self) -> LookSettings;
    fn save_theme(&self, theme: &str);
    fn save_sounds(&self, on: bool);
    fn save_report_floor(&self, project: &Path);
    /// Why one of these saved settings was not usable, or why the last change is not on the disk.
    fn look_problem(&self) -> Option<String>;

    fn accounts(&self) -> Vec<AccountView>;
    /// Start the account probes again.
    fn refresh_accounts(&self);

    /// Why this harness cannot start, such as a missing CLI.
    fn harness_problem(&self, harness: Harness) -> Option<String>;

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
    /// Read the files of skills and prompts again, and look for the CLIs of the harnesses.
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
