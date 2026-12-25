//! The saved state of one floor, `floor.json`. Transcripts have their own files.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::agent::{Avatar, Away, AwayReason, Desk, TURN_FAILURE_LIMIT};
use crate::content::{Prompt, SkillId, check_skills};
use crate::harness::{AUTO_COMPACT_MAX, AgentConfig, ContextUsage};
use crate::ids::{AgentId, JobId, MessageId};
use crate::job::JobState;
use crate::json;
use crate::question::Question;
use crate::session::SessionId;
use crate::text::{clean_name, has_control_characters};
use crate::todo::{TodoFile, TodoTree};
use crate::transcript::RecordId;

pub const FLOOR_FILE: &str = "floor.json";
pub const FLOOR_LOCK: &str = "floor.lock";
pub const TRANSCRIPT_FOLDER: &str = "transcripts";
pub const VERSION: u32 = 1;
pub const PRESET_LIMIT: usize = 16;
/// The printer list forgets a file after this time.
pub const FILE_RETENTION_SECONDS: i64 = 24 * 60 * 60;

pub fn transcript_file(agent: AgentId) -> String {
    format!("agent-{agent}.jsonl")
}

/// The text in the message box.
pub fn draft_file(agent: AgentId) -> String {
    format!("agent-{agent}.draft")
}

/// Text of the user that no tool received.
pub fn unsent_file(agent: AgentId) -> String {
    format!("agent-{agent}.unsent")
}

/// The complete output of a background job.
pub fn job_log_file(agent: AgentId, job: JobId) -> String {
    format!("job-{agent}-{job}.log")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialPrompt {
    pub text: String,
    /// It starts at 1 and grows with each change of the text.
    pub revision: u64,
    /// The last revision that the agent received, or zero.
    pub applied: u64,
}

impl InitialPrompt {
    pub fn new(text: String) -> Self {
        Self {
            text,
            revision: 1,
            applied: 0,
        }
    }

    pub fn is_applied(&self) -> bool {
        self.revision == self.applied
    }

    /// Add the instructions to the next prompt of the user.
    pub fn wrap(&self, prompt: &str) -> String {
        format!(
            "Initial instructions for this agent:\n{}\n\nRequest:\n{prompt}",
            self.text
        )
    }
}

/// A conversation of a harness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSession {
    pub id: SessionId,
    /// The harness has saved a turn. Before that, it cannot resume the session.
    pub used: bool,
}

/// A file in the printer list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentedFile {
    pub path: PathBuf,
    /// Unix time in seconds.
    pub at: i64,
}

/// A message that waits for its recipient.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedMessage {
    pub id: MessageId,
    pub sender: AgentId,
    /// The sender can leave before the delivery.
    pub sender_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<MessageId>,
    pub text: String,
    /// The record of the message in the transcript of the sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<RecordId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedJob {
    pub id: JobId,
    pub state: JobState,
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// The agent knows that the job ended.
    pub notified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRecord {
    pub id: AgentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<AgentId>,
    pub desk: Desk,
    pub avatar: Avatar,
    pub name: String,
    pub config: AgentConfig,
    pub collapsed: bool,
    /// Zero turns automatic compaction off.
    pub compact_threshold: u32,
    pub auto_claim_todos: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<Away>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub turn_failures: u8,
    /// The next turn is the first one after a return.
    #[serde(default, skip_serializing_if = "is_default")]
    pub return_retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_prompt: Option<InitialPrompt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<SkillId>,
    /// Oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presented_files: Vec<PresentedFile>,
    /// `None` starts a new conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SavedSession>,
    /// The last known usage, so that the meter works while the agent sleeps.
    #[serde(default, skip_serializing_if = "is_default")]
    pub context: ContextUsage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<QueuedMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_job: Option<JobId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<SavedJob>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloorFile {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<MessageId>,
    pub agents: Vec<AgentRecord>,
    pub todos: TodoFile,
    /// Templates that the user saved on this floor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_presets: Vec<Prompt>,
}

impl Default for FloorFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            selected: None,
            last_agent: None,
            last_message: None,
            agents: Vec::new(),
            todos: TodoFile::default(),
            prompt_presets: Vec::new(),
        }
    }
}

/// True if a chain of parents ends. `parent` gives the parent of an agent.
pub fn is_tree(
    agents: impl Iterator<Item = AgentId>,
    parent: impl Fn(AgentId) -> Option<AgentId>,
) -> bool {
    let agents: Vec<_> = agents.collect();
    agents.iter().all(|agent| {
        let mut next = parent(*agent);
        for _ in 0..agents.len() {
            match next {
                Some(id) => next = parent(id),
                None => return true,
            }
        }
        next.is_none()
    })
}

impl FloorFile {
    /// Read and check a file. An error names the record and the field.
    pub fn parse(data: &[u8]) -> Result<(Self, TodoTree), String> {
        let file: Self = json::parse(data)?;
        let todos = file.check()?;
        Ok((file, todos))
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("the state has only string keys")
    }

    /// Check the relations between the records. The result is the to-do tree of the file.
    pub fn check(&self) -> Result<TodoTree, String> {
        if self.version != VERSION {
            return Err(format!(
                "version: {} is not supported. Use {VERSION}.",
                self.version
            ));
        }
        let find = |id: AgentId| self.agents.iter().find(|agent| agent.id == id);
        let (mut ids, mut desks) = (HashSet::new(), HashSet::new());
        for (index, agent) in self.agents.iter().enumerate() {
            let error = |field: &str, problem: &str| {
                format!(
                    "agents[{index}].{field} (agent #{} {}): {problem}",
                    agent.id, agent.name
                )
            };
            if !ids.insert(agent.id) {
                return Err(error("id", "another agent has this ID"));
            }
            if Some(agent.id) > self.last_agent {
                return Err(error("id", "the ID is greater than last_agent"));
            }
            if !desks.insert(agent.desk) {
                return Err(error("desk", "another agent has this desk"));
            }
            agent
                .check()
                .map_err(|(field, problem)| error(field, problem))?;
            if agent.parent.is_some_and(|parent| find(parent).is_none()) {
                return Err(error("parent", "there is no agent with this ID"));
            }
            for message in &agent.messages {
                if Some(message.id) > self.last_message {
                    return Err(error(
                        "messages",
                        "the ID of a message is greater than last_message",
                    ));
                }
            }
        }
        if !is_tree(self.agents.iter().map(|agent| agent.id), |id| {
            find(id).and_then(|agent| agent.parent)
        }) {
            return Err("agents: the parents make a circle".into());
        }
        if self.selected.is_some_and(|id| find(id).is_none()) {
            return Err("selected: there is no agent with this ID".into());
        }
        if self.prompt_presets.len() > PRESET_LIMIT {
            return Err(format!(
                "prompt_presets has more than {PRESET_LIMIT} templates"
            ));
        }
        for (index, preset) in self.prompt_presets.iter().enumerate() {
            let known = self.prompt_presets[..index]
                .iter()
                .any(|other| other.name == preset.name);
            if clean_name(&preset.name) != Some(&preset.name) || known {
                return Err(format!(
                    "prompt_presets[{index}].name is not valid or not unique"
                ));
            }
            if preset.text.is_empty() || has_control_characters(&preset.text) {
                return Err(format!(
                    "prompt_presets[{index}].text is empty or has control characters"
                ));
            }
        }
        let todos = TodoTree::load(self.todos.clone())?;
        for (index, task) in self.todos.tasks.iter().enumerate() {
            if task.assigned_to.is_some_and(|agent| find(agent).is_none()) {
                return Err(format!(
                    "todos.tasks[{index}] (to-do #{}): assigned_to is not an agent",
                    task.id
                ));
            }
        }
        Ok(todos)
    }
}

impl AgentRecord {
    fn check(&self) -> Result<(), (&'static str, &'static str)> {
        if clean_name(&self.name) != Some(&self.name) {
            return Err((
                "name",
                "use a non-blank name on one line without spaces at the ends",
            ));
        }
        if self.compact_threshold > AUTO_COMPACT_MAX {
            return Err(("compact_threshold", "the number is too large"));
        }
        if !check_skills(&self.skills) {
            return Err((
                "skills",
                "there are too many skills or a skill is there two times",
            ));
        }
        if self.turn_failures > TURN_FAILURE_LIMIT {
            return Err(("turn_failures", "the number is too large"));
        }
        if let Some(away) = &self.away
            && away.until.is_some()
            && away.reason != AwayReason::UsageLimit
        {
            return Err(("away.until", "only a usage limit has a return time"));
        }
        if let Some(prompt) = &self.initial_prompt {
            if prompt.text.is_empty() || has_control_characters(&prompt.text) {
                return Err((
                    "initial_prompt.text",
                    "the text is empty or has control characters",
                ));
            }
            if prompt.revision == 0 || prompt.applied > prompt.revision {
                return Err(("initial_prompt.revision", "the revision is not valid"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::{Harness, Thinking};
    use crate::todo::{TodoRecord, TodoStatus};
    use serde_json::{Value, json};

    pub fn agent(id: u32) -> AgentRecord {
        AgentRecord {
            id: AgentId::new(id).unwrap(),
            parent: None,
            desk: Desk::new(id as u8).unwrap(),
            avatar: Avatar::FIRST,
            name: format!("Agent {id}"),
            config: AgentConfig::new(Harness::Claude, "opus", Thinking::High).unwrap(),
            collapsed: false,
            compact_threshold: 0,
            auto_claim_todos: false,
            away: None,
            turn_failures: 0,
            return_retry: false,
            initial_prompt: None,
            skills: vec![],
            presented_files: vec![],
            session: None,
            context: ContextUsage::default(),
            question: None,
            messages: vec![],
            last_job: None,
            jobs: vec![],
        }
    }

    fn file() -> FloorFile {
        let mut second = agent(2);
        second.parent = AgentId::new(1);
        second.session = Some(SavedSession {
            id: SessionId::from_saved("x"),
            used: true,
        });
        second.messages.push(QueuedMessage {
            id: MessageId::FIRST,
            sender: AgentId::FIRST,
            sender_name: "Ada".into(),
            reply_to: None,
            text: "Hi".into(),
            record: None,
        });
        FloorFile {
            selected: AgentId::new(2),
            last_agent: AgentId::new(2),
            last_message: Some(MessageId::FIRST),
            agents: vec![agent(1), second],
            ..FloorFile::default()
        }
    }

    #[test]
    fn a_floor_round_trips() {
        let file = file();
        assert_eq!(FloorFile::parse(&file.to_json()).unwrap().0, file);
        let empty = FloorFile::default();
        assert_eq!(FloorFile::parse(&empty.to_json()).unwrap().0, empty);
    }

    #[test]
    fn errors_name_the_record_and_the_field() {
        let cases: [(&str, Value, &str); 12] = [
            ("/version", json!(2), "version: 2 is not supported"),
            (
                "/agents/1/desk",
                json!(9),
                "agents[1].desk: 9 is not from 1 to 8",
            ),
            (
                "/agents/1/desk",
                json!(1),
                "agents[1].desk (agent #2 Agent 2): another agent has this desk",
            ),
            ("/agents/1/id", json!(1), "agents[1].id"),
            (
                "/agents/1/name",
                json!(" x"),
                "agents[1].name (agent #2  x): use a non-blank name",
            ),
            ("/agents/1/config/model", json!(""), "agents[1].config"),
            (
                "/agents/1/parent",
                json!(7),
                "agents[1].parent (agent #2 Agent 2): there is no agent",
            ),
            (
                "/agents/0/parent",
                json!(2),
                "agents: the parents make a circle",
            ),
            ("/selected", json!(5), "selected: there is no agent"),
            (
                "/last_agent",
                json!(1),
                "agents[1].id (agent #2 Agent 2): the ID is greater than last_agent",
            ),
            ("/last_message", json!(null), "agents[1].messages"),
            ("/todos/collapsed", json!("x"), "todos.collapsed: "),
        ];
        for (path, value, expected) in cases {
            let mut state: Value = serde_json::from_slice(&file().to_json()).unwrap();
            state["agents"][0]["parent"] = json!(null);
            *state.pointer_mut(path).unwrap() = value;
            let error = FloorFile::parse(state.to_string().as_bytes()).unwrap_err();
            assert!(error.starts_with(expected), "{path}: {error}");
        }
    }

    #[test]
    fn todos_need_a_known_agent() {
        let mut file = file();
        file.todos.last_id = crate::ids::TodoId::new(1);
        file.todos.tasks.push(TodoRecord {
            id: crate::ids::TodoId::FIRST,
            title: "x".into(),
            status: TodoStatus::Pending,
            parent_id: None,
            assigned_to: AgentId::new(3),
            description: String::new(),
            created_by: AgentId::new(3),
            collapsed: false,
        });
        assert_eq!(
            file.check().unwrap_err(),
            "todos.tasks[0] (to-do #1): assigned_to is not an agent"
        );
    }

    #[test]
    fn instructions_wrap_the_first_prompt() {
        let prompt = InitialPrompt::new("Be brief.".into());
        assert!(!prompt.is_applied());
        assert_eq!(
            prompt.wrap("Go"),
            "Initial instructions for this agent:\nBe brief.\n\nRequest:\nGo"
        );
    }
}
