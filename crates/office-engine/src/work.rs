//! One step of the floor: deliver the waiting work, wake agents for it, and let idle agents sleep.

use std::time::{Duration, Instant};

use office_core::agent::{ProcessState, TurnState};
use office_core::floor::PresentedFile;
use office_core::ids::{AgentId, TodoId};
use office_core::time;
use office_core::todo::{TodoChange, TodoStatus};
use office_core::transcript::{RecordBody, ToolCall, ToolState, preview};
use office_harnesses::session::Session;
use office_machines::builtin;
use office_mcp::browser::bridge::Delivery;

use crate::agent::{Agent, Origin, ReviewState, SteerOrigin};
use crate::state::State;
use crate::text;
use crate::turn::Peer;

const SECOND: Duration = Duration::from_secs(1);

/// Can the agent get a prompt that is not the answer to its question?
fn takes_work(agent: &Agent) -> bool {
    agent.unavailable().is_none()
        && agent.question.is_none()
        && !agent.current.answers
        && agent.waiting.is_empty()
}

impl State {
    /// The order of the parts is important. Prompts of the user come first.
    pub fn step(&mut self) {
        if self.closing {
            return;
        }
        let now = Instant::now();
        let ids = self.ids();
        for id in &ids {
            self.poll(*id, now);
        }
        for id in &ids {
            self.settle_away(*id);
        }
        self.update_reporting();
        for id in &ids {
            self.send_next(*id);
            self.send_claim(*id);
            self.compact_due(*id);
            self.deliver_message(*id);
            self.deliver_notices(*id);
            self.deliver_job_notice(*id);
            self.dispatch_todo(*id);
            self.wake(*id);
            self.sleep(*id, now);
        }
        if now >= self.next_second {
            self.next_second = now + SECOND;
            self.return_due();
            for id in &ids {
                self.prune_jobs(*id);
            }
            self.flush_transcripts();
        }
        self.announce();
    }

    fn compact_due(&mut self, id: AgentId) {
        let Some(agent) = self.agent(id) else { return };
        if !agent.is_ready() || !takes_work(agent) {
            return;
        }
        let request = agent.compact_request.clone();
        let can_compact = agent
            .session_live
            .as_ref()
            .is_some_and(Session::can_compact);
        let auto = !agent.auto_compact_attempted && agent.is_over_threshold() && can_compact;
        if request.is_none() && !auto {
            return;
        }
        if let Some(agent) = self.agent_mut(id) {
            agent.compact_request = None;
            agent.compact_wake = false;
            // Do not loop if the compaction fails or the context stays above the threshold.
            agent.auto_compact_attempted |= auto;
        }
        if let Err(error) = self.compact(id, request.flatten()) {
            self.set_status(id, error);
        }
    }

    fn set_status(&mut self, id: AgentId, status: String) {
        if let Some(agent) = self.agent_mut(id) {
            agent.set_status(status);
        }
    }

    fn deliver_message(&mut self, id: AgentId) {
        let Some(agent) = self.agent(id).filter(|agent| takes_work(agent)) else {
            return;
        };
        let steer = agent.turn == TurnState::Active
            && !agent.current.peer_steered
            && agent.session_live.as_ref().is_some_and(Session::can_steer);
        if !steer && !agent.is_ready() {
            return;
        }
        let Some(message) = agent.messages.front().cloned() else {
            return;
        };
        let prompt = text::peer_prompt(&message);
        let result = if steer {
            if let Some(agent) = self.agent_mut(id) {
                agent.current.peer_steered = true;
            }
            self.steer(id, &prompt, SteerOrigin::Peer(message.id))
        } else {
            let peer = Peer {
                message: message.id,
                sender_name: message.sender_name.clone(),
                text: message.text.clone(),
            };
            self.submit(id, &prompt, Origin::Event, Some(peer))
        };
        match result {
            // The harness confirms the text later.
            Ok(()) if steer => {}
            Ok(()) => self.end_message(id, message.id, ToolState::Done),
            Err(error) => {
                // The harness can have the message, so never send it again.
                self.end_message(id, message.id, ToolState::Failed);
                self.set_status(id, error);
            }
        }
    }

    fn deliver_notices(&mut self, id: AgentId) {
        let due = self.agent(id).is_some_and(|agent| {
            agent.is_ready() && takes_work(agent) && !agent.notices.is_empty()
        });
        if !due {
            return;
        }
        let notices = self
            .agent_mut(id)
            .map(|agent| std::mem::take(&mut agent.notices));
        if let Some(notices) = notices
            && let Err(error) = self.submit(id, &notices, Origin::Notice, None)
        {
            self.set_status(id, error);
        }
    }

    /// An away agent gets only the record.
    fn deliver_job_notice(&mut self, id: AgentId) {
        let Some(agent) = self.agent(id).filter(|agent| agent.has_job_notice()) else {
            return;
        };
        let away = agent.away.is_some();
        if !away && !(agent.is_ready() && takes_work(agent)) {
            return;
        }
        let Some(notice) = self.take_job_notice(id) else {
            return;
        };
        if let Some(agent) = self.agent_mut(id) {
            agent.transcript.push(Some(time::now()), notice.record);
        }
        if !away && let Err(error) = self.submit(id, &notice.prompt, Origin::Notice, None) {
            self.set_status(id, error);
        }
    }

    fn todo_candidate(&self, agent: &Agent) -> Option<TodoId> {
        let blocked = agent.todo_failed
            || agent.claim.is_some()
            || !agent.messages.is_empty()
            || agent.has_active_jobs()
            || !takes_work(agent);
        if blocked {
            return None;
        }
        self.todos.claim_candidate(agent.id, agent.auto_claim_todos)
    }

    /// Claim the next to-do. The prompt goes after the claim is on the disk.
    fn dispatch_todo(&mut self, id: AgentId) {
        let todo = self
            .agent(id)
            .filter(|agent| agent.is_ready())
            .and_then(|agent| self.todo_candidate(agent));
        let Some(todo) = todo else { return };
        match self.change_todos(TodoChange::Claim {
            id: todo,
            agent: id,
        }) {
            Ok(_) => {
                let ticket = self.new_ticket();
                if let Some(agent) = self.agent_mut(id) {
                    agent.claim = Some((todo, ticket));
                }
            }
            Err(error) => self.todo_failed(id, todo, &error.to_string()),
        }
    }

    fn todo_failed(&mut self, id: AgentId, todo: TodoId, error: &str) {
        if let Some(agent) = self.agent_mut(id) {
            agent.todo_failed = true;
            agent.set_status(text::todo_not_started(todo, error));
        }
    }

    fn send_claim(&mut self, id: AgentId) {
        let claim = self
            .agent(id)
            .filter(|agent| agent.is_ready() && takes_work(agent))
            .and_then(|agent| agent.claim);
        let Some((todo, ticket)) = claim else { return };
        let Some(saved) = self.take_ticket(ticket) else {
            return;
        };
        if let Some(agent) = self.agent_mut(id) {
            agent.claim = None;
        }
        if !saved {
            self.todo_failed(id, todo, text::NOT_SAVED);
            return;
        }
        // The user or another agent can have changed it since then.
        let Some(task) = self.todos.get(todo).filter(|task| {
            task.record.assigned_to == Some(id) && task.record.status == TodoStatus::InProgress
        }) else {
            return;
        };
        let mut call = ToolCall::new(builtin::TODO_CLAIM, ToolState::Done);
        call.preview = preview(&format!("#{todo}: {}", task.record.title));
        let result = self.submit(id, &text::todo_prompt(todo), Origin::Event, None);
        match result {
            Ok(()) => {
                if let Some(agent) = self.agent_mut(id) {
                    agent
                        .transcript
                        .push(Some(time::now()), RecordBody::Tool(call));
                }
            }
            Err(error) => self.todo_failed(id, todo, &error),
        }
    }

    /// A free to-do needs only one agent.
    fn has_free_worker(&self) -> bool {
        self.agents().any(|agent| {
            agent.auto_claim_todos
                && !agent.todo_failed
                && agent.unavailable().is_none()
                && agent.question.is_none()
                && !agent.has_active_jobs()
                && (agent.process == ProcessState::Starting
                    || agent.process == ProcessState::Running && agent.turn == TurnState::Idle)
        })
    }

    /// Start a sleeping agent if it has work. A failed agent waits for the user or for a new message.
    fn wake(&mut self, id: AgentId) {
        let Some(agent) = self
            .agent(id)
            .filter(|agent| agent.process == ProcessState::Sleeping)
        else {
            return;
        };
        if agent.unavailable().is_some() {
            return;
        }
        let answers = agent
            .waiting
            .front()
            .is_some_and(|waiting| waiting.origin == Origin::Answer);
        if agent.question.is_some() && !answers {
            return;
        }
        let finished_job = agent.jobs.iter().any(|job| job.needs_notice() && !job.lost);
        let compaction = agent.compact_request.is_some()
            || agent.compact_wake && agent.can_resume() && agent.is_over_threshold();
        let todo = || {
            self.todo_candidate(agent).is_some_and(|todo| {
                let task = self.todos.get(todo);
                let own = task.is_some_and(|task| task.record.assigned_to == Some(id));
                own || !self.has_free_worker()
            })
        };
        let work = !agent.waiting.is_empty()
            || !agent.messages.is_empty()
            || finished_job
            || compaction
            || agent.claim.is_some()
            || todo();
        if work {
            self.start(id);
        }
    }

    /// Stop the process of an agent that had nothing to do for some time.
    fn sleep(&mut self, id: AgentId, now: Instant) {
        let idle = self.idle_sleep;
        let Some(agent) = self.agent(id).filter(|agent| agent.session_live.is_some()) else {
            return;
        };
        let has_work = !agent.is_quiet() || self.todo_candidate(agent).is_some();
        let restart = agent.restart && !has_work;
        let due = now.saturating_duration_since(agent.last_active) >= idle;
        if has_work {
            if let Some(agent) = self.quiet_mut(id) {
                agent.last_active = now;
            }
        } else if restart || due {
            self.stop(id, ProcessState::Sleeping, None);
            if restart {
                self.start(id);
            }
        }
    }

    // Comments of the browser.

    /// Move one comment on. A comment starts only when the agent can take it at once.
    pub fn deliver_review(&mut self, id: AgentId, prompt: &str, started: bool) -> Delivery {
        let Some(agent) = self.agent(id) else {
            return Delivery::Failed;
        };
        if started {
            let result = match agent.review {
                Some(ReviewState::Sending) => return Delivery::Sending,
                Some(ReviewState::Sent) => Delivery::Sent,
                Some(ReviewState::Failed) | None => Delivery::Failed,
            };
            if let Some(agent) = self.agent_mut(id) {
                agent.review = None;
            }
            return result;
        }
        if agent.unavailable().is_some() || agent.process == ProcessState::Failed {
            return Delivery::Failed;
        }
        if agent.question.is_some() || agent.current.answers {
            return Delivery::Question;
        }
        let steer = agent.turn == TurnState::Active
            && !agent.current.peer_steered
            && agent.session_live.as_ref().is_some_and(Session::can_steer);
        let free = agent.process == ProcessState::Sleeping || agent.is_ready();
        if agent.review.is_some() || !agent.waiting.is_empty() || !(free || steer) {
            return Delivery::Waiting;
        }
        if steer {
            if let Some(agent) = self.agent_mut(id) {
                agent.current.peer_steered = true;
            }
            if let Err(error) = self.steer(id, prompt, SteerOrigin::Review) {
                self.set_status(id, error);
                return Delivery::Failed;
            }
        }
        if let Some(agent) = self.agent_mut(id) {
            agent.review = Some(ReviewState::Sending);
        }
        if !steer {
            self.enqueue(id, prompt.to_owned(), Origin::Review);
            self.start(id);
            self.send_next(id);
        }
        Delivery::Sending
    }

    // Files.

    /// Files that the agents presented, for a check of their age without the lock.
    pub fn presented_files(&self) -> Vec<(AgentId, PresentedFile)> {
        self.agents()
            .flat_map(|agent| agent.files.iter().map(|file| (agent.id, file.clone())))
            .collect()
    }

    pub fn update_files(&mut self, changes: Vec<(AgentId, PresentedFile, Option<i64>)>) {
        for (id, file, at) in changes {
            let Some(agent) = self.agent_mut(id) else {
                continue;
            };
            let Some(index) = agent.files.iter().position(|old| *old == file) else {
                continue;
            };
            match at {
                Some(at) => agent.files[index].at = at,
                None => {
                    agent.files.remove(index);
                }
            }
        }
    }
}
