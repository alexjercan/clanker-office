//! The state of one agent. Only `State` changes it.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use office_core::agent::{
    AWAY_CHECKING, AgentSummary, Avatar, Away, Desk, ProcessState, TurnState,
};
use office_core::api::{AgentForm, AgentView};
use office_core::content::SkillId;
use office_core::credential::Credential;
use office_core::floor::{AgentRecord, InitialPrompt, PresentedFile, QueuedMessage, SavedSession};
use office_core::harness::{AgentConfig, ContextUsage};
use office_core::ids::{AgentId, JobId, MessageId, TicketId, TodoId};
use office_core::question::Question;
use office_core::time;
use office_core::transcript::{RecordId, Transcript};
use office_harnesses::protocol::SteerId;
use office_harnesses::session::Session;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::jobs::Job;
use crate::text::status;

/// Where a prompt comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    User,
    /// The answer to a question. The question closes when the harness gets it.
    Answer,
    /// A claimed to-do or a ticket. It has no record of the user.
    Event,
    /// A report about a message or a job. It does not carry the initial instructions.
    Notice,
}

/// A prompt for the next turn.
#[derive(Debug)]
pub(crate) struct Waiting {
    pub text: String,
    pub origin: Origin,
    /// The row that shows the text until then.
    pub record: Option<RecordId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SteerOrigin {
    User,
    Peer(MessageId),
}

/// A text for the running turn that the harness did not confirm yet.
#[derive(Debug)]
pub(crate) struct Steering {
    pub id: SteerId,
    pub text: String,
    pub origin: SteerOrigin,
    pub record: Option<RecordId>,
    /// The initial instructions in this text.
    pub revision: Option<u64>,
}

#[derive(Debug)]
pub(crate) enum ToolRow {
    Tool {
        record: RecordId,
        started: Option<Instant>,
        name: String,
    },
    /// A `send_message` call. Its row can exist before the harness reports the call.
    Peer(Option<RecordId>),
}

/// A message of this turn to another agent.
#[derive(Debug)]
pub(crate) struct Outgoing {
    pub record: RecordId,
    pub recipient: AgentId,
    pub text: String,
    pub reply_to: Option<MessageId>,
    /// The harness reported the call.
    pub invoked: bool,
    /// The MCP server accepted or refused the call.
    pub dispatched: bool,
}

/// The parts of the running turn. A new turn starts with an empty value.
#[derive(Debug, Default)]
pub(crate) struct Turn {
    /// The agent sent a text or a file.
    pub has_reply: bool,
    /// The last text of the agent.
    pub reply: Option<RecordId>,
    /// The user started or steered the turn.
    pub direct: bool,
    pub peer_steered: bool,
    /// The turn has the answer to a question.
    pub answers: bool,
    /// The initial instructions in the prompt.
    pub revision: Option<u64>,
    /// By the tool ID of the harness.
    pub tools: HashMap<String, ToolRow>,
    pub outgoing: Vec<Outgoing>,
    pub compaction: Option<RecordId>,
    /// The harness must end the turn before this time, because the agent asked a question.
    pub question_deadline: Option<Instant>,
}

/// Why the account of an agent gets a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckKind {
    Startup,
    Turn,
    /// Antigravity ended a turn without a text. That can be a used quota.
    EmptyTurn,
}

/// Work that Clanker gives to an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Todo(TodoId),
    Ticket(TicketId),
}

/// The prompt for the work goes after the change with this mark is on the disk.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Claim {
    pub work: Work,
    pub mark: u64,
}

/// The ticket that an agent got.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading {
    pub id: TicketId,
    /// The agent ended a turn without a result, and it got a second prompt.
    pub reminded: bool,
}

#[derive(Debug)]
pub(crate) struct SideQuestion {
    pub record: RecordId,
    /// Drop it to cancel the question.
    pub _cancel: oneshot::Sender<()>,
}

pub(crate) struct Agent {
    pub id: AgentId,
    pub name: String,
    pub config: AgentConfig,
    pub desk: Desk,
    pub avatar: Avatar,
    pub parent: Option<AgentId>,
    pub reporting_to: Option<AgentId>,
    pub acting_lead: bool,
    pub collapsed: bool,
    pub compact_threshold: u32,
    pub auto_claim_todos: bool,
    pub instructions: Option<InitialPrompt>,
    pub skills: Vec<SkillId>,
    pub files: Vec<PresentedFile>,
    pub session: Option<SavedSession>,
    pub context: ContextUsage,
    pub question: Option<Question>,
    pub messages: VecDeque<QueuedMessage>,
    pub last_job: Option<JobId>,
    pub jobs: Vec<Job>,
    pub transcript: Transcript,
    pub transcript_saved: Instant,
    /// The text in the message box.
    pub draft: String,
    /// Text of the user that no harness has, and that the message box did not take back yet.
    pub returned: String,

    pub away: Option<Away>,
    pub turn_failures: u8,
    /// The next turn is the first one after a return.
    pub return_retry: bool,
    pub check: Option<CheckKind>,
    pub failure_detail: String,
    /// The substitute in the last away event. `None`: the last event was a return.
    pub announced: Option<Option<AgentId>>,

    pub process: ProcessState,
    /// It changes with each start and each stop, so that late news of an old process has no effect.
    pub run: u64,
    pub session_live: Option<Session>,
    pub resuming: bool,
    pub credential: Option<Credential>,
    /// The old process. The next one must wait for its end.
    pub ending: Option<JoinHandle<()>>,
    pub turn: TurnState,
    pub current: Turn,
    pub status: String,
    pub waiting: VecDeque<Waiting>,
    pub steering: Vec<Steering>,
    /// Reports about messages that did not arrive.
    pub notices: String,
    /// The user asked a sleeping agent to compact.
    pub compact_request: Option<Option<String>>,
    pub auto_compact_attempted: bool,
    /// A new threshold wakes a sleeping agent for a compaction.
    pub compact_wake: bool,
    pub claim: Option<Claim>,
    pub ticket: Option<Reading>,
    pub todo_failed: bool,
    pub side_questions: Vec<SideQuestion>,
    pub last_active: Instant,
    /// The version of the tools that the harness knows.
    pub listed_tools: Option<u64>,
    /// Restart after the turn to give the new tools to the harness.
    pub restart: bool,
    /// The agent is fired, and the state without it is not on the disk yet.
    pub leaving: bool,
}

/// The texts of an agent that are not in `floor.json`.
#[derive(Debug, Default)]
pub(crate) struct AgentTexts {
    pub draft: String,
    pub returned: String,
}

impl Agent {
    pub fn load(record: AgentRecord, transcript: Transcript, texts: AgentTexts) -> Self {
        let now = Instant::now();
        let process = if record.away.is_some() {
            ProcessState::Failed
        } else {
            ProcessState::Sleeping
        };
        Self {
            id: record.id,
            name: record.name,
            config: record.config,
            desk: record.desk,
            avatar: record.avatar,
            parent: record.parent,
            reporting_to: record.parent,
            acting_lead: false,
            collapsed: record.collapsed,
            compact_threshold: record.compact_threshold,
            auto_claim_todos: record.auto_claim_todos,
            instructions: record.initial_prompt,
            skills: record.skills,
            files: record.presented_files,
            session: record.session,
            context: record.context,
            question: record.question,
            messages: record.messages.into(),
            last_job: record.last_job,
            jobs: record.jobs.into_iter().map(Job::load).collect(),
            transcript,
            transcript_saved: now,
            draft: texts.draft,
            returned: texts.returned,
            announced: record.away.as_ref().map(|away| away.substitute),
            away: record.away,
            turn_failures: record.turn_failures,
            return_retry: record.return_retry,
            check: None,
            failure_detail: String::new(),
            process,
            run: 0,
            session_live: None,
            resuming: false,
            credential: None,
            ending: None,
            turn: TurnState::Idle,
            current: Turn::default(),
            status: status::SLEEPING.to_owned(),
            waiting: VecDeque::new(),
            steering: Vec::new(),
            notices: String::new(),
            compact_request: None,
            auto_compact_attempted: false,
            compact_wake: false,
            claim: None,
            ticket: None,
            todo_failed: false,
            side_questions: Vec::new(),
            last_active: now,
            listed_tools: None,
            restart: false,
            leaving: false,
        }
    }

    pub fn hire(id: AgentId, desk: Desk, form: AgentForm) -> Self {
        let record = AgentRecord {
            id,
            parent: form.parent,
            desk,
            avatar: form.avatar,
            name: form.name.trim_matches([' ', '\t']).to_owned(),
            config: form.config,
            collapsed: false,
            compact_threshold: form.compact_threshold,
            auto_claim_todos: form.auto_claim_todos,
            away: None,
            turn_failures: 0,
            return_retry: false,
            initial_prompt: Some(form.initial_prompt)
                .filter(|text| !text.is_empty())
                .map(InitialPrompt::new),
            skills: form.skills,
            presented_files: Vec::new(),
            session: None,
            context: ContextUsage::default(),
            question: None,
            messages: Vec::new(),
            last_job: None,
            jobs: Vec::new(),
        };
        let mut transcript = Transcript::default();
        // An old file with the same name must not come back.
        transcript.clear();
        Self::load(record, transcript, AgentTexts::default())
    }

    pub fn save(&self) -> AgentRecord {
        AgentRecord {
            id: self.id,
            parent: self.parent,
            desk: self.desk,
            avatar: self.avatar,
            name: self.name.clone(),
            config: self.config.clone(),
            collapsed: self.collapsed,
            compact_threshold: self.compact_threshold,
            auto_claim_todos: self.auto_claim_todos,
            away: self.away.clone(),
            turn_failures: self.turn_failures,
            return_retry: self.return_retry,
            initial_prompt: self.instructions.clone(),
            skills: self.skills.clone(),
            presented_files: self.files.clone(),
            session: self.session.clone(),
            context: self.context,
            question: self.question.clone(),
            messages: self.messages.iter().cloned().collect(),
            last_job: self.last_job,
            jobs: self.jobs.iter().map(Job::save).collect(),
        }
    }

    /// The text for the file of unsent text: the returned text, then the prompts that wait.
    pub fn unsent(&self) -> String {
        let waiting = self
            .waiting
            .iter()
            .filter(|waiting| waiting.origin == Origin::User)
            .map(|waiting| waiting.text.as_str());
        let steering = self
            .steering
            .iter()
            .filter(|steering| steering.origin == SteerOrigin::User)
            .map(|steering| steering.text.as_str());
        let texts: Vec<&str> = std::iter::once(self.returned.as_str())
            .chain(steering)
            .chain(waiting)
            .filter(|text| !text.is_empty())
            .collect();
        texts.join("\n\n")
    }

    /// Give text back to the message box.
    pub fn return_text(&mut self, text: &str) {
        if !self.returned.is_empty() {
            self.returned.push_str("\n\n");
        }
        self.returned.push_str(text);
    }

    pub fn view(&self) -> AgentView {
        AgentView {
            summary: self.summary(),
            question: self.question.clone(),
            initial_prompt: self
                .instructions
                .as_ref()
                .map_or_else(String::new, |prompt| prompt.text.clone()),
            skills: self.skills.clone(),
            jobs: self
                .jobs
                .iter()
                .filter(|job| !job.hidden)
                .map(Job::view)
                .collect(),
            files: self.files.clone(),
            opening_queued: self
                .waiting
                .iter()
                .any(|waiting| waiting.origin == Origin::User),
            has_unsent: !self.returned.is_empty(),
        }
    }

    pub fn summary(&self) -> AgentSummary {
        let active = self.jobs.iter().filter(|job| job.state.is_active()).count();
        AgentSummary {
            id: self.id,
            name: self.name.clone(),
            config: self.config.clone(),
            desk: self.desk,
            avatar: self.avatar,
            parent: self.parent,
            reporting_to: self.reporting_to,
            acting_lead: self.acting_lead,
            collapsed: self.collapsed,
            process: self.process,
            turn: self.turn,
            away: self.away.clone(),
            checking: self.check.is_some(),
            waiting: self.question.is_some(),
            side_question: !self.side_questions.is_empty(),
            context: self.context,
            compact_threshold: self.compact_threshold,
            auto_claim_todos: self.auto_claim_todos,
            background_active: active as u32, // At most the running limit.
            queued_messages: self.messages.len() as u32, // At most the queue limit.
            status: if self.question.is_some() {
                status::QUESTION.to_owned()
            } else {
                self.status.clone()
            },
        }
    }

    /// Why the agent cannot take work now.
    pub fn unavailable(&self) -> Option<String> {
        if let Some(away) = &self.away {
            Some(away.text(&self.name, time::local_text))
        } else {
            self.check.map(|_| AWAY_CHECKING.to_owned())
        }
    }

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    /// The harness can take a prompt for a new turn.
    pub fn is_ready(&self) -> bool {
        self.process == ProcessState::Running
            && self.turn == TurnState::Idle
            && self.session_live.as_ref().is_some_and(Session::is_idle)
    }

    pub fn is_working(&self) -> bool {
        self.turn.is_busy() || self.process == ProcessState::Starting || !self.waiting.is_empty()
    }

    pub fn has_active_jobs(&self) -> bool {
        self.jobs.iter().any(|job| job.state.is_active())
    }

    pub fn has_job_notice(&self) -> bool {
        self.jobs.iter().any(Job::needs_notice)
    }

    /// The session of the harness has a conversation that it can open again.
    pub fn can_resume(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.used)
    }

    pub fn is_over_threshold(&self) -> bool {
        self.compact_threshold > 0
            && self.context.capacity > 0
            && self
                .context
                .used
                .is_some_and(|used| used >= self.compact_threshold.into())
    }

    /// Nothing holds the agent awake. See section 2.2 of the architecture.
    pub fn is_quiet(&self) -> bool {
        self.is_ready() && !self.has_open_work()
    }

    /// Work that is not a turn of the harness.
    fn has_open_work(&self) -> bool {
        self.check.is_some()
            || self.has_active_jobs()
            || self.has_job_notice()
            || self.question.is_some()
            || !self.messages.is_empty()
            || !self.waiting.is_empty()
            || !self.steering.is_empty()
            || !self.notices.is_empty()
            || self.compact_request.is_some()
            || self.claim.is_some()
            || self.ticket.is_some()
            || !self.side_questions.is_empty()
    }

    pub fn hide(&self, text: &str) -> String {
        match &self.credential {
            Some(credential) => credential.redact(text).into_owned(),
            None => text.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::job::JobState;
    use office_core::transcript::RecordBody;
    use serde_json::json;

    fn agent() -> Agent {
        let record = json!({
            "id": 1, "desk": 1, "avatar": 1, "name": "Ada", "collapsed": false,
            "config": {"harness": "claude", "model": "opus", "thinking": "high"},
            "compact_threshold": 0, "auto_claim_todos": false,
        });
        let record = serde_json::from_value(record).unwrap();
        Agent::load(record, Transcript::default(), AgentTexts::default())
    }

    fn wait(agent: &mut Agent, origin: Origin) {
        agent.waiting.push_back(Waiting {
            text: "text".into(),
            origin,
            record: None,
        });
    }

    fn job(agent: &mut Agent, state: JobState) {
        let mut job = Job::new(JobId::new(1).unwrap(), vec!["make".into()]);
        job.state = state;
        agent.jobs.push(job);
    }

    /// The conditions of section 2.2 of the architecture. A turn has its own test with a harness.
    #[test]
    fn each_open_work_blocks_the_sleep() {
        type Change = fn(&mut Agent);
        assert!(!agent().has_open_work());
        let changes: [(&str, Change); 13] = [
            ("an account check", |agent| {
                agent.check = Some(CheckKind::Turn);
            }),
            ("a question", |agent| {
                let question = json!({"id": 1, "items": []});
                agent.question = Some(serde_json::from_value(question).unwrap());
            }),
            ("an answer", |agent| wait(agent, Origin::Answer)),
            ("a prompt", |agent| wait(agent, Origin::User)),
            ("a queued message", |agent| {
                let message = json!({"id": 1, "sender": 2, "sender_name": "Bob", "text": "Hi"});
                let message = serde_json::from_value(message).unwrap();
                agent.messages.push_back(message);
            }),
            ("a delivery notice", |agent| agent.notices.push('x')),
            ("a compaction", |agent| agent.compact_request = Some(None)),
            ("a claimed to-do", |agent| {
                let work = Work::Todo(TodoId::new(1).unwrap());
                agent.claim = Some(Claim { work, mark: 1 });
            }),
            ("a ticket", |agent| {
                let id = TicketId::new(1).unwrap();
                agent.ticket = Some(Reading {
                    id,
                    reminded: false,
                });
            }),
            ("a side question", |agent| {
                let record = agent
                    .transcript
                    .push(None, RecordBody::Preview { paths: vec![] });
                let (cancel, _) = oneshot::channel();
                agent.side_questions.push(SideQuestion {
                    record,
                    _cancel: cancel,
                });
            }),
            ("a job", |agent| job(agent, JobState::Running)),
            ("a job that stops", |agent| job(agent, JobState::Cancelling)),
            ("a job without its notice", |agent| {
                job(agent, JobState::Exited);
            }),
        ];
        for (name, change) in changes {
            let mut agent = agent();
            change(&mut agent);
            assert!(agent.has_open_work(), "{name}");
        }
    }
}
