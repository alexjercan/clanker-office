//! What the MCP tools need from a floor. The engine implements it. The MCP server checks the arguments.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use crate::agent::{AgentState, AgentSummary};
use crate::content::Skill;
use crate::event::Activity;
use crate::harness::{Harness, Thinking};
use crate::ids::{
    AgentId, CommentId, FileId, FloorId, JobId, MailId, MessageId, QuestionId, TicketId, TodoId,
};
use crate::job::{JobOutput, JobView};
use crate::mail::{MailList, Topic};
use crate::printer::{FileView, PrinterView};
use crate::question::QuestionItem;
use crate::ticket::TicketList;
use crate::todo::{TodoChange, TodoTree};
use crate::work::{FileChange, LineSide, WorkRecord, key};

/// An entry of `list_agents`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentEntry {
    pub agent_id: AgentId,
    /// The lead now, also while the normal lead is away.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<AgentId>,
    pub name: String,
    pub harness: Harness,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub model_id: String,
    pub thinking: Thinking,
    pub state: AgentState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub away_reason: Option<String>,
    /// Unix time in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub away_until: Option<i64>,
}

impl From<&AgentSummary> for AgentEntry {
    fn from(agent: &AgentSummary) -> Self {
        let away = agent.away.as_ref();
        Self {
            agent_id: agent.id,
            parent_id: agent.reporting_to,
            name: agent.name.clone(),
            harness: agent.config.harness(),
            provider: Some(agent.config.model_provider().to_owned())
                .filter(|name| !name.is_empty()),
            model_id: agent.config.model().to_owned(),
            thinking: agent.config.thinking(),
            state: agent.state(),
            away_reason: away.map(|away| away.reason_text().to_owned()),
            away_until: away.and_then(|away| away.until),
        }
    }
}

/// The fields of `edit_agent`. `None` keeps a field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentEdit {
    pub name: Option<String>,
    pub harness: Option<Harness>,
    /// The provider of a Pi model.
    pub provider: Option<String>,
    pub model_id: Option<String>,
    pub thinking: Option<String>,
    /// Empty text removes the instructions.
    pub initial_prompt: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentKind {
    Attach,
    Preview,
}

/// What an agent did with its ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TicketResult {
    /// The to-dos that do the work.
    Plan(Vec<TodoId>),
    /// The reason for the user.
    Decline(String),
}

/// Where a message to the user goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailTarget {
    New {
        subject: String,
        topic: Option<Topic>,
    },
    Reply(MailId),
}

/// A message of an agent to the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailDraft {
    /// Markdown.
    pub body: String,
    /// Files that go to the printer. Relative paths start at the project folder.
    pub paths: Vec<PathBuf>,
    /// Files that are in the printer already.
    pub files: Vec<FileId>,
    pub needs_answer: bool,
}

/// What an agent does with the work of a to-do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkAction {
    /// Make a copy of the project for it.
    Start,
    Get,
    /// Bring the target branch into the copy.
    Update,
    Submit {
        summary: String,
    },
    Reply {
        comment: CommentId,
        text: String,
    },
    /// The line number is the one of the complete change.
    Comment {
        file: String,
        side: LineSide,
        line: u32,
        text: String,
    },
    SendBack {
        text: String,
    },
    Approve {
        /// The words of the user that allow it.
        authority: String,
    },
}

/// The work of a to-do for an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkStatus {
    pub work: WorkRecord,
    /// The folder of the project in the copy. `None`: there is no copy any more.
    pub path: Option<PathBuf>,
    /// The complete change. Only `WorkAction::Get` gives it.
    pub files: Option<Vec<FileChange>>,
    /// Files that the agent did not commit yet.
    pub not_committed: Vec<String>,
    /// Files with a conflict after an update.
    pub conflicts: Vec<String>,
}

impl WorkStatus {
    pub fn new(work: WorkRecord, path: Option<PathBuf>) -> Self {
        Self {
            work,
            path,
            files: None,
            not_committed: Vec::new(),
            conflicts: Vec::new(),
        }
    }

    pub fn json(&self, todo: TodoId) -> Value {
        let mut value = self.work.json(todo);
        if let Some(path) = &self.path {
            value[key::PATH] = json!(path.display().to_string());
        }
        if let Some(files) = &self.files {
            value[key::FILES] = files.iter().map(FileChange::json).collect();
        }
        if !self.not_committed.is_empty() {
            value[key::NOT_COMMITTED] = json!(self.not_committed);
        }
        if !self.conflicts.is_empty() {
            value[key::CONFLICTS] = json!(self.conflicts);
        }
        value
    }
}

/// The project of one floor, as the tools of its agents see it.
///
/// All calls come from threads of the async runtime. An implementation must not hold a lock during I/O.
/// Each error is a text for the model.
pub trait FloorHost: Send + Sync {
    fn floor(&self) -> FloorId;

    /// The agent with this `Authorization` header.
    fn authenticate(&self, authorization: &str) -> Option<AgentId>;
    /// The agent read the list of tools. The version is the one of the machines at that time.
    fn tools_listed(&self, agent: AgentId, version: u64);

    fn agents(&self) -> Vec<AgentEntry>;
    /// True while the agent waits for an answer of the user. Then only tools without a change work.
    fn is_waiting(&self, agent: AgentId) -> bool;
    /// The skills of the agent. A skill without a readable file is an error.
    fn skills(&self, agent: AgentId) -> Result<Vec<Skill>, String>;
    fn send_message(
        &self,
        sender: AgentId,
        recipient: AgentId,
        text: String,
        reply_to: Option<MessageId>,
    ) -> Result<MessageId, String>;
    fn edit_agent(&self, caller: AgentId, target: AgentId, edit: AgentEdit) -> Result<(), String>;

    /// Copy files to the printer, and wait until its index is on the disk. Relative paths start at the project
    /// folder. The result has an entry for each path.
    fn present_files(
        &self,
        agent: AgentId,
        kind: PresentKind,
        paths: Vec<PathBuf>,
    ) -> Result<Vec<FileView>, String>;
    /// The files in the printer at this time.
    fn printer(&self) -> Arc<PrinterView>;
    fn ask_user(&self, agent: AgentId, items: Vec<QuestionItem>) -> Result<QuestionId, String>;

    /// A copy of the to-dos at this time.
    fn todos(&self) -> Arc<TodoTree>;
    /// Change the to-dos, and wait until the change is on the disk. The result has the to-dos after the change.
    fn change_todos(
        &self,
        agent: AgentId,
        change: TodoChange,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String>;

    /// Change a to-do and copy project-relative paths into the printer in the same operation.
    fn attach_to_todo(
        &self,
        agent: AgentId,
        change: TodoChange,
        file_ids: Vec<FileId>,
        paths: Vec<PathBuf>,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String>;

    /// Change or read the work of a to-do, and wait until the change is on the disk.
    fn work(&self, agent: AgentId, todo: TodoId, action: WorkAction) -> Result<WorkStatus, String>;

    /// A copy of the tickets at this time.
    fn tickets(&self) -> Arc<TicketList>;

    /// Give the result for a ticket of this agent, and wait until it is on the disk.
    /// The result has the tickets after the change.
    fn finish_ticket(
        &self,
        agent: AgentId,
        ticket: TicketId,
        result: TicketResult,
    ) -> Result<Arc<TicketList>, String>;

    /// A copy of the mails at this time.
    fn mails(&self) -> Arc<MailList>;
    /// Write to the user, and wait until the message is on the disk. It does not wait for an answer.
    /// The result has the mails after the change.
    fn send_mail(
        &self,
        agent: AgentId,
        target: MailTarget,
        draft: MailDraft,
    ) -> Result<(Arc<MailList>, MailId), String>;

    /// The job starts in the project folder, or in the copy of the project for a to-do.
    fn start_job(
        &self,
        agent: AgentId,
        argv: Vec<String>,
        timeout_seconds: u32,
        todo: Option<TodoId>,
    ) -> Result<JobView, String>;
    fn jobs(&self, agent: AgentId) -> Vec<JobView>;
    fn job_output(&self, agent: AgentId, job: JobId) -> Result<(JobView, JobOutput), String>;
    fn stop_job(&self, agent: AgentId, job: JobId) -> Result<JobView, String>;
    fn remove_job(&self, agent: AgentId, job: JobId) -> Result<(), String>;

    /// Tell the room what the agent does. The server calls it for each accepted tool call.
    fn activity(&self, agent: AgentId, activity: Activity);
}
