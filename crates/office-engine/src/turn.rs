//! One turn of an agent: prompts, the actions of the harness, tool rows, and the end of the turn.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use office_core::agent::{AwayReason, ProcessState, TurnState};
use office_core::event::{Activity, speech};
use office_core::floor::SavedSession;
use office_core::harness::Harness;
use office_core::ids::{AgentId, MessageId};
use office_core::text::first_line;
use office_core::time;
use office_core::transcript::{
    COMPACT_CONTEXT, INITIAL_PROMPT_APPLIED, NO_TEXT, PeerMessage, RecordBody, RecordId,
    TURN_CANCELLED, TURN_INTERRUPTED, ToolCall, ToolReport, ToolState, preview,
};
use office_harnesses::launch::LaunchError;
use office_harnesses::protocol::{
    Action, Failure, FailureKind, OpenSession, SteerId, ToolUpdate, TurnEnd, TurnNote,
};
use office_harnesses::session::{ProcessEvent, StartError, Started, StreamEnd};
use office_mcp::tools;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::agent::{
    Agent, CheckKind, Origin, Outgoing, SteerOrigin, Steering, ToolRow, Turn, Waiting, Work,
};
use crate::state::{Effect, StartRequest, State};
use crate::text::{self, status};
use crate::tool_names;

/// The harness must end its turn after a question of its agent.
const QUESTION_TIME: Duration = Duration::from_secs(5);
const UNKNOWN_PEER: &str = "Unknown agent";

/// A message of another agent.
pub(crate) struct Peer {
    pub message: MessageId,
    pub sender_name: String,
    /// Without the header for the model.
    pub text: String,
}

impl State {
    // The process.

    pub fn recoverable_turns(&self) -> BTreeSet<AgentId> {
        self.agents()
            .filter(|agent| {
                agent.turn == TurnState::Active
                    || agent
                        .waiting
                        .iter()
                        .any(|prompt| prompt.origin == Origin::Recovery)
            })
            .map(|agent| agent.id)
            .collect()
    }

    pub fn resume_turns(&mut self, agents: BTreeSet<AgentId>) {
        for id in agents {
            if self.agent(id).is_some_and(|agent| {
                agent.away.is_none() && agent.question.is_none() && agent.turn_failures == 0
            }) {
                self.enqueue(
                    id,
                    "Office restarted while you were in the middle of a turn. Check your current state (git status, open to-dos, messages) and continue where you left off.".to_owned(),
                    Origin::Recovery,
                );
            }
        }
    }

    /// Start the harness, if it does not run and the agent is available.
    pub fn start(&mut self, id: AgentId) {
        if self.closing {
            return;
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let runs = matches!(
            agent.process,
            ProcessState::Starting | ProcessState::Running
        );
        if runs || agent.unavailable().is_some() {
            return;
        }
        let harness = agent.config.harness();
        let open = match &agent.session {
            Some(session) if session.used => session
                .id
                .is_valid_for(harness)
                .then(|| OpenSession::Resume {
                    id: session.id.clone(),
                })
                .ok_or(text::SAVED_SESSION),
            _ => OpenSession::new(harness).map_err(|_| text::NO_SESSION_ID),
        };
        let credential =
            office_core::credential::Credential::issue().map_err(|_| text::NO_CREDENTIAL);
        let (open, credential) = match (open, credential) {
            (Ok(open), Ok(credential)) => (open, credential),
            (Err(error), _) | (_, Err(error)) => {
                self.start_failed(id, AwayReason::StartFailed, error);
                return;
            }
        };
        agent.resuming = matches!(open, OpenSession::Resume { .. });
        if let OpenSession::New { id } = &open {
            agent.session = id.clone().map(|id| SavedSession { id, used: false });
            agent.context = Default::default();
        }
        agent.run += 1;
        agent.process = ProcessState::Starting;
        agent.credential = Some(credential.clone());
        agent.listed_tools = None;
        agent.restart = false;
        agent.last_active = Instant::now();
        agent.set_status(status::STARTING);
        let request = StartRequest {
            agent: id,
            run: agent.run,
            config: agent.config.clone(),
            open,
            credential,
            after: agent.ending.take(),
        };
        self.effects.push(Effect::Start(request));
    }

    fn start_failed(&mut self, id: AgentId, reason: AwayReason, error: &str) {
        if let Some(agent) = self.agent_mut(id) {
            agent.failure_detail = first_line(error).to_owned();
        }
        self.set_away(id, reason, None);
        self.stop(id, ProcessState::Failed, Some(error));
    }

    /// The process started, or not. The result has the news of the process.
    pub fn started(
        &mut self,
        id: AgentId,
        run: u64,
        result: Result<Started, StartError>,
    ) -> Option<mpsc::Receiver<ProcessEvent>> {
        let current = self.agent(id).is_some_and(|agent| agent.run == run);
        match (current, result) {
            (true, Ok(started)) => {
                let agent = self.agent_mut(id)?;
                agent.session_live = Some(started.session);
                self.act_all(id, started.actions);
                Some(started.events)
            }
            (true, Err(error)) => {
                let reason = match &error {
                    StartError::Launch(LaunchError::Unavailable(_)) => {
                        AwayReason::HarnessUnavailable
                    }
                    _ => AwayReason::StartFailed,
                };
                self.start_failed(id, reason, &error.to_string());
                None
            }
            (false, Ok(started)) => {
                // Somebody stopped the agent during the start. The next process must wait for this one.
                let ending = started.session.stop();
                if let Some(agent) = self.quiet_mut(id)
                    && agent.session_live.is_none()
                {
                    agent.ending = Some(ending);
                }
                None
            }
            (false, Err(_)) => None,
        }
    }

    /// News of a process. False: nobody needs more news of it.
    pub fn received(&mut self, id: AgentId, run: u64, event: ProcessEvent) -> bool {
        let Some(agent) = self.agent_mut(id).filter(|agent| agent.run == run) else {
            return false;
        };
        let Some(session) = &mut agent.session_live else {
            return false;
        };
        let exited = matches!(
            event,
            ProcessEvent::End(StreamEnd::Exited | StreamEnd::InputClosed)
        );
        let actions = session.receive(event);
        let redirected = matches!(agent.turn, TurnState::Cancelling | TurnState::Redirecting);
        if exited && !redirected {
            self.set_away(id, AwayReason::Exited, None);
        }
        self.act_all(id, actions);
        self.agent(id)
            .is_some_and(|agent| agent.run == run && agent.session_live.is_some())
    }

    /// Checks that depend on the time.
    pub fn poll(&mut self, id: AgentId, now: Instant) {
        let Some(agent) = self.quiet_mut(id) else {
            return;
        };
        if agent
            .current
            .question_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            // The question stays, and the answer starts the agent again.
            self.stop(id, ProcessState::Sleeping, None);
            return;
        }
        if agent.is_working()
            && let Some(session) = &mut agent.session_live
            && let Some(action) = session.check_silence(now)
        {
            self.act(id, action);
        }
    }

    /// End the process. `error`: it failed.
    pub fn stop(&mut self, id: AgentId, process: ProcessState, error: Option<&str>) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let detail = error.map(|error| agent.hide(error));
        if let Some(record) = agent.current.compaction {
            let state = if error.is_some() {
                ToolState::Failed
            } else {
                ToolState::Unfinished
            };
            self.end_compaction(id, record, state, detail.clone());
        } else if agent.turn.is_busy() {
            agent.append(TURN_INTERRUPTED);
            self.finish_turn(id);
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        if let Some(session) = agent.session_live.take() {
            agent.ending = Some(session.stop());
        }
        if let Some(detail) = &detail {
            let claim = agent.claim.map(|claim| claim.work);
            let asks = agent.question.is_some();
            if matches!(claim, Some(Work::Ticket(_))) {
                self.release_claim(id);
            }
            if !asks {
                self.fail_ticket(id, detail);
            }
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        agent.run += 1;
        agent.process = process;
        agent.credential = None;
        agent.resuming = false;
        agent.compact_request = None;
        agent.current = Turn::default();
        match detail {
            Some(detail) => agent.set_status(detail),
            None => agent.set_status(status::SLEEPING),
        }
        self.return_waiting(id);
        let keeps_queue = self
            .agent(id)
            .is_none_or(|agent| agent.question.is_some() || agent.check.is_some());
        if error.is_some() && !keeps_queue {
            self.drop_messages(id);
        }
    }

    /// Give all prompts that no harness has back to the user.
    pub fn return_waiting(&mut self, id: AgentId) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        for steering in std::mem::take(&mut agent.steering) {
            agent.drop_steering(steering, true);
        }
        for waiting in std::mem::take(&mut agent.waiting) {
            if let Some(record) = waiting.record {
                agent.transcript.remove(record);
            }
            match waiting.origin {
                Origin::User => agent.return_text(&waiting.text),
                // The question is still open, and the others are not texts of the user.
                Origin::Answer | Origin::Event | Origin::Notice | Origin::Recovery => {}
            }
        }
    }

    fn failed(&mut self, id: AgentId, failure: &Failure) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let message = agent.hide(&failure.message);
        let starting = agent.process == ProcessState::Starting;
        if starting || agent.turn == TurnState::Active {
            agent.failure_detail = first_line(&message).to_owned();
            if failure.kind == FailureKind::SignedOut {
                self.set_away(id, AwayReason::SignedOut, None);
            } else {
                let kind = if starting {
                    CheckKind::Startup
                } else {
                    CheckKind::Turn
                };
                self.check_account(id, kind);
            }
        }
        let Some(agent) = self.agent(id) else { return };
        let error = if agent.resuming {
            format!(
                "Could not resume {} session: {message}",
                agent.config.harness().id()
            )
        } else {
            message
        };
        self.stop(id, ProcessState::Failed, Some(&error));
    }

    // Prompts.

    /// Start a turn. Only the caller changes the queues.
    pub fn submit(
        &mut self,
        id: AgentId,
        prompt: &str,
        origin: Origin,
        peer: Option<Peer>,
    ) -> Result<(), String> {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        if let Some(reason) = agent.unavailable() {
            return Err(reason);
        }
        if !agent.is_ready() {
            return Err(text::NOT_READY.to_owned());
        }
        let instructions = agent
            .instructions
            .as_ref()
            .filter(|instructions| origin != Origin::Notice && !instructions.is_applied());
        let revision = instructions.map(|instructions| instructions.revision);
        let sent = instructions.map_or_else(
            || prompt.to_owned(),
            |instructions| instructions.wrap(prompt),
        );
        let session = agent.session_live.as_mut().ok_or(text::NOT_READY)?;
        let actions = session.prompt(&sent).map_err(|error| error.to_string())?;
        let harness = agent.config.harness();
        let session_used = if !harness.needs_client_session()
            && let Some(session) = agent.session.as_mut().filter(|session| !session.used)
        {
            // The harness has the conversation from the first prompt.
            session.used = true;
            true
        } else {
            false
        };
        agent.turn = TurnState::Active;
        agent.current = Turn {
            direct: matches!(origin, Origin::User | Origin::Answer),
            answers: origin == Origin::Answer,
            revision,
            ..Turn::default()
        };
        if origin == Origin::Answer {
            agent.question = None;
        }
        agent.set_status(status::WORKING);
        let shown = agent.hide(prompt);
        let row = match (peer, origin) {
            (Some(peer), _) => Some(agent.peer_row(peer)),
            (None, Origin::User | Origin::Answer) => Some(RecordBody::User { text: shown }),
            (None, Origin::Event | Origin::Notice | Origin::Recovery) => None,
        };
        if let Some(row) = row {
            agent.transcript.push(Some(time::now()), row);
        }
        self.act_all(id, actions);
        self.urgent |= session_used;
        Ok(())
    }

    /// Add text to the running turn. Only Pi can do it.
    pub fn steer(&mut self, id: AgentId, prompt: &str, origin: SteerOrigin) -> Result<(), String> {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        let known = |revision: u64| {
            agent.current.revision == Some(revision)
                || agent
                    .steering
                    .iter()
                    .any(|steering| steering.revision == Some(revision))
        };
        let instructions = agent
            .instructions
            .as_ref()
            .filter(|instructions| !instructions.is_applied() && !known(instructions.revision));
        let revision = instructions.map(|instructions| instructions.revision);
        let sent = instructions.map_or_else(
            || prompt.to_owned(),
            |instructions| instructions.wrap(prompt),
        );
        let session = agent.session_live.as_mut().ok_or(text::NOT_READY)?;
        let steer = session.steer(&sent).map_err(|error| error.to_string())?;
        let shown = agent.hide(prompt);
        let record = (!matches!(origin, SteerOrigin::Peer(_))).then(|| {
            agent
                .transcript
                .push(None, RecordBody::Queued { text: shown })
        });
        agent.current.direct |= origin == SteerOrigin::User;
        agent.steering.push(Steering {
            id: steer,
            text: prompt.to_owned(),
            origin,
            record,
            revision,
        });
        Ok(())
    }

    /// Keep a prompt for the next turn.
    pub fn enqueue(&mut self, id: AgentId, prompt: String, origin: Origin) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let record = (origin == Origin::User).then(|| {
            let text = agent.hide(&prompt);
            agent.transcript.push(None, RecordBody::Queued { text })
        });
        let waiting = Waiting {
            text: prompt,
            origin,
            record,
        };
        if origin == Origin::Answer {
            // The harness must get the answer first.
            agent.waiting.push_front(waiting);
        } else {
            agent.waiting.push_back(waiting);
        }
    }

    /// Send the next waiting prompt, if the harness can take it.
    pub fn send_next(&mut self, id: AgentId) {
        let ready = self.agent(id).is_some_and(|agent| {
            let answer_first = agent
                .waiting
                .front()
                .is_some_and(|waiting| waiting.origin == Origin::Answer);
            agent.is_ready()
                && agent.unavailable().is_none()
                && !agent.waiting.is_empty()
                && (agent.question.is_none() || answer_first)
        });
        if !ready {
            return;
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let Some(waiting) = agent.waiting.pop_front() else {
            return;
        };
        if let Some(record) = waiting.record {
            agent.transcript.remove(record);
        }
        let result = self.submit(id, &waiting.text, waiting.origin, None);
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        match result {
            Ok(()) => {}
            Err(error) => {
                agent.set_status(error);
                agent.waiting.push_front(Waiting {
                    record: None,
                    ..waiting
                });
                self.return_waiting(id);
            }
        }
    }

    // The actions of the harness.

    fn act_all(&mut self, id: AgentId, actions: Vec<Action>) {
        for action in actions {
            self.act(id, action);
        }
    }

    fn act(&mut self, id: AgentId, action: Action) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        // A first turn can be interrupted before its final result. Once the
        // harness produces turn output, save its conversation ID promptly.
        let session_used = if matches!(action, Action::Text { .. } | Action::Tool(_))
            && agent.turn == TurnState::Active
            && let Some(session) = agent.session.as_mut().filter(|session| !session.used)
        {
            session.used = true;
            true
        } else {
            false
        };
        match action {
            // The session wrote it already.
            Action::Send(_) => {}
            Action::Session(session) => {
                let used = agent.resuming;
                agent.session = Some(SavedSession { id: session, used });
            }
            Action::Ready => {
                agent.process = ProcessState::Running;
                agent.set_status(status::READY);
                self.send_next(id);
            }
            Action::Text { text, append } => {
                if !append {
                    agent.current.reply = None;
                }
                agent.append(&text);
            }
            Action::Tool(update) => self.tool(id, *update),
            Action::Usage(usage) => {
                if usage.capacity == 0 && agent.process == ProcessState::Starting {
                    // The meter keeps the value from before the sleep.
                    return;
                }
                agent.context = usage;
                if !agent.is_over_threshold() {
                    agent.auto_compact_attempted = false;
                }
            }
            Action::SteerDelivered(steer) => self.steer_delivered(id, steer),
            Action::SteerHandled(steer) => {
                if let Some(steering) = agent.take_steering(steer) {
                    let peer = steering.origin;
                    agent.drop_steering(steering, false);
                    if let SteerOrigin::Peer(message) = peer {
                        self.end_message(id, message, ToolState::Failed);
                    }
                }
            }
            Action::SteerReturned(steers) => self.steer_returned(id, &steers),
            Action::TurnEnded(end) => self.turn_ended(id, end),
            Action::Compacted { confirmed, detail } => self.compacted(id, confirmed, detail),
            Action::CancelRejected(message) => {
                let message = agent.hide(&message);
                let redirecting = agent.turn == TurnState::Redirecting;
                if agent.turn.is_busy() {
                    agent.turn = TurnState::Active;
                }
                if redirecting {
                    agent.set_status(format!("Steering not sent: {message}"));
                    self.return_waiting(id);
                } else {
                    agent.set_status(message);
                }
            }
            Action::Warning(message) => {
                let message = agent.hide(&message);
                agent.set_status(message);
            }
            Action::Failed(failure) => self.failed(id, &failure),
        }
        self.urgent |= session_used;
    }

    fn instructions_applied(&mut self, id: AgentId, revision: Option<u64>) {
        let (Some(agent), Some(revision)) = (self.agent_mut(id), revision) else {
            return;
        };
        if let Some(instructions) = &mut agent.instructions
            && instructions.revision == revision
        {
            instructions.applied = revision;
        }
        let call = ToolCall::new(INITIAL_PROMPT_APPLIED, ToolState::Done);
        agent
            .transcript
            .push(Some(time::now()), RecordBody::Tool(call));
    }

    fn steer_delivered(&mut self, id: AgentId, steer: SteerId) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let Some(steering) = agent.take_steering(steer) else {
            return;
        };
        if let Some(record) = steering.record {
            agent.transcript.remove(record);
        }
        match steering.origin {
            SteerOrigin::User => {
                let text = agent.hide(&steering.text);
                agent
                    .transcript
                    .push(Some(time::now()), RecordBody::User { text });
            }
            SteerOrigin::Peer(message) => {
                if let Some(queued) = agent.messages.iter().find(|queued| queued.id == message) {
                    let row = agent.peer_row(Peer {
                        message,
                        sender_name: queued.sender_name.clone(),
                        text: queued.text.clone(),
                    });
                    agent.transcript.push(Some(time::now()), row);
                }
                self.end_message(id, message, ToolState::Done);
            }
        }
        self.instructions_applied(id, steering.revision);
    }

    /// The harness does not have the texts any more.
    fn steer_returned(&mut self, id: AgentId, steers: &[SteerId]) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let stopped = agent.turn == TurnState::Cancelling && agent.question.is_none();
        for steer in steers {
            let Some(steering) = agent.take_steering(*steer) else {
                continue;
            };
            match steering.origin {
                _ if stopped => agent.drop_steering(steering, true),
                // The message is still in its queue.
                SteerOrigin::Peer(_) => {}
                SteerOrigin::User => agent.waiting.push_back(Waiting {
                    text: steering.text,
                    origin: Origin::User,
                    record: steering.record,
                }),
            }
        }
    }

    fn turn_ended(&mut self, id: AgentId, end: TurnEnd) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let agy = agent.config.harness() == Harness::Agy;
        let cancelled = end == TurnEnd::Cancelled;
        let completed = match end {
            TurnEnd::Completed(note) => !(agy && note == TurnNote::UnusualStop),
            _ => false,
        };
        let empty = agy
            && completed
            && end == TurnEnd::Completed(TurnNote::Empty)
            && agent.current.tools.is_empty();
        if let Some(session) = &mut agent.session {
            session.used = true;
        }
        agent.resuming = false;
        let error = match end {
            TurnEnd::Failed(message) => {
                let message = agent.hide(&message);
                agent.failure_detail = first_line(&message).to_owned();
                Some(message)
            }
            _ => None,
        };
        let stopped = agent.question.is_none()
            && (agent.turn == TurnState::Cancelling
                || cancelled && agent.turn == TurnState::Active);
        let failed = !completed && !cancelled && agent.turn == TurnState::Active;
        if stopped {
            self.fail_ticket(id, text::TICKET_STOPPED);
            self.stop_report(id);
        } else if failed {
            let reason = error.as_deref().unwrap_or(text::TICKET_UNUSUAL);
            self.fail_ticket(id, reason);
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        if completed {
            agent.turn_failures = 0;
            agent.return_retry = false;
            let revision = agent.current.revision;
            if empty {
                self.check_account(id, CheckKind::EmptyTurn);
            }
            self.instructions_applied(id, revision);
        } else if !cancelled && agent.turn == TurnState::Active {
            self.check_account(id, CheckKind::Turn);
        }
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        if cancelled && agent.question.is_none() {
            let last = agent.transcript.records().last();
            let after_reply = last.is_some_and(|last| Some(last.id) == agent.current.reply);
            let line = if after_reply { "\n" } else { "" };
            agent.append(&format!("{line}{TURN_CANCELLED}"));
        }
        if completed {
            let reply = agent.last_reply();
            let direct = agent.current.direct;
            if let Some(text) = reply {
                self.emit(id, Activity::Reply { text, direct });
            }
        }
        self.finish_turn(id);
        if let Some(agent) = self.agent_mut(id)
            && agent.away.is_none()
        {
            agent.set_status(error.unwrap_or_else(|| status::READY.to_owned()));
        }
        self.send_next(id);
    }

    /// Close all that belongs to the turn.
    fn finish_turn(&mut self, id: AgentId) {
        let Some(agent) = self.agent_mut(id).filter(|agent| agent.turn.is_busy()) else {
            return;
        };
        if agent.turn != TurnState::Compacting && !agent.current.has_reply {
            agent.append(NO_TEXT);
        }
        let steers: Vec<SteerId> = agent.steering.iter().map(|steering| steering.id).collect();
        self.steer_returned(id, &steers);
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let turn = std::mem::take(&mut agent.current);
        agent.turn = TurnState::Idle;
        for row in turn.tools.into_values() {
            if let ToolRow::Tool { record, .. } = row {
                agent.transcript.end(record);
            }
        }
        for sent in turn.outgoing.iter().filter(|sent| !sent.dispatched) {
            agent.transcript.end(sent.record);
        }
    }

    // Tools.

    fn tool(&mut self, id: AgentId, update: ToolUpdate) {
        let Some(agent) = self.agent(id).filter(|agent| agent.turn.is_busy()) else {
            return;
        };
        let known = agent.current.tools.get(&update.id);
        let name = match (known, &update.name) {
            (Some(ToolRow::Peer(_)), _) => return self.peer_tool(id, &update),
            (Some(ToolRow::Tool { name, .. }), None) => name.clone(),
            (_, Some(name)) => name.replace(char::is_control, " "),
            (None, None) => return,
        };
        let is_new = known.is_none();
        if is_new && tool_names::is_send_message(&name) {
            return self.peer_tool(id, &update);
        }
        let title = update
            .input
            .as_ref()
            .and_then(|input| tool_names::todo_title(&name, input, |agent| self.name_of(agent)));
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let harness = agent.config.harness();
        if is_new {
            let call = ToolCall::new(name.clone(), ToolState::Running);
            let record = agent
                .transcript
                .push(Some(time::now()), RecordBody::Tool(call));
            let row = ToolRow::Tool {
                record,
                started: Some(Instant::now()),
                name: name.clone(),
            };
            agent.current.tools.insert(update.id.clone(), row);
        }
        let Some(ToolRow::Tool {
            record, started, ..
        }) = agent.current.tools.get(&update.id)
        else {
            return;
        };
        let (record, started) = (*record, *started);
        agent.transcript.update(record, |body| {
            let RecordBody::Tool(call) = body else { return };
            let ended = call.state == ToolState::Running && update.state != ToolState::Running;
            call.name.clone_from(&name);
            call.state = update.state;
            if let Some(title) = title {
                call.preview = preview(&title);
            } else if let Some(text) = &update.preview {
                call.preview = preview(text);
            }
            let report = call
                .report
                .get_or_insert_with(|| Box::new(ToolReport::new(harness)));
            let replace = |old: &mut Option<Value>, new: Option<Value>| {
                if new.is_some() {
                    *old = new;
                }
            };
            replace(&mut report.input, update.input);
            replace(&mut report.output, update.output);
            replace(&mut report.extra, update.extra);
            report.duration_ms = update.duration_ms.or(report.duration_ms);
            if ended {
                report.elapsed_ms =
                    started.and_then(|started| started.elapsed().as_millis().try_into().ok());
            }
        });
        if is_new && !tool_names::is_clanker(&name) {
            self.emit(id, Activity::WorkTool { name });
        }
    }

    /// A `send_message` call has a row of its own. The MCP server and the harness both report the call.
    fn peer_tool(&mut self, id: AgentId, update: &ToolUpdate) {
        let sent = update.input.as_ref().and_then(sent_message);
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let known = match agent.current.tools.get(&update.id) {
            Some(ToolRow::Peer(record)) => *record,
            _ => None,
        };
        let record = match (known, sent) {
            (Some(record), _) => Some(record),
            (None, None) => None,
            (None, Some((recipient, text, reply_to))) => {
                let text = agent.hide(&text);
                let same = |sent: &&mut Outgoing| {
                    !sent.invoked
                        && sent.recipient == recipient
                        && sent.text == text
                        && sent.reply_to == reply_to
                };
                if let Some(sent) = agent.current.outgoing.iter_mut().find(same) {
                    sent.invoked = true;
                    Some(sent.record)
                } else {
                    let record = self.push_outgoing(id, recipient, &text, ToolState::Running);
                    if let (Some(record), Some(agent)) = (record, self.agent_mut(id)) {
                        agent.current.outgoing.push(Outgoing {
                            record,
                            recipient,
                            text,
                            reply_to,
                            invoked: true,
                            dispatched: false,
                        });
                    }
                    record
                }
            }
        };
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        agent
            .current
            .tools
            .insert(update.id.clone(), ToolRow::Peer(record));
        let refused = agent
            .current
            .outgoing
            .iter()
            .any(|sent| Some(sent.record) == record && !sent.dispatched);
        if refused && update.state == ToolState::Failed {
            self.set_peer_state(id, record, ToolState::Failed);
        }
    }

    pub fn push_outgoing(
        &mut self,
        id: AgentId,
        recipient: AgentId,
        text: &str,
        state: ToolState,
    ) -> Option<RecordId> {
        let recipient = self
            .name_of(recipient)
            .unwrap_or_else(|| UNKNOWN_PEER.to_owned());
        let agent = self.agent_mut(id)?;
        let row = PeerMessage {
            message: None,
            sender: agent.name.clone(),
            recipient,
            text: text.to_owned(),
            state,
        };
        Some(
            agent
                .transcript
                .push(Some(time::now()), RecordBody::PeerOut(row)),
        )
    }

    /// The MCP server got a message. Find the row of the harness, or make a new row.
    pub fn dispatched_row(
        &mut self,
        id: AgentId,
        recipient: AgentId,
        text: &str,
        reply_to: Option<MessageId>,
        message: Option<MessageId>,
    ) -> Option<RecordId> {
        let state = if message.is_some() {
            ToolState::Running
        } else {
            ToolState::Failed
        };
        let agent = self.agent_mut(id)?;
        let same = |sent: &&mut Outgoing| {
            !sent.dispatched
                && sent.recipient == recipient
                && sent.text == text
                && sent.reply_to == reply_to
        };
        let record = if let Some(sent) = agent.current.outgoing.iter_mut().find(same) {
            sent.dispatched = true;
            sent.record
        } else {
            let record = self.push_outgoing(id, recipient, text, state)?;
            let agent = self.agent_mut(id)?;
            if agent.turn.is_busy() {
                agent.current.outgoing.push(Outgoing {
                    record,
                    recipient,
                    text: text.to_owned(),
                    reply_to,
                    invoked: false,
                    dispatched: true,
                });
            }
            record
        };
        self.agent_mut(id)?.transcript.update(record, |body| {
            if let RecordBody::PeerOut(peer) = body {
                peer.message = message;
                peer.state = state;
            }
        });
        Some(record)
    }

    // Compaction.

    pub fn compact(&mut self, id: AgentId, instructions: Option<String>) -> Result<(), String> {
        let instructions = instructions.filter(|text| !text.is_empty());
        if instructions
            .as_ref()
            .is_some_and(|text| text.contains(['\r', '\n']))
        {
            return Err(text::COMPACT_LINES.to_owned());
        }
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        match agent.process {
            ProcessState::Running => {}
            ProcessState::Sleeping | ProcessState::Failed if !agent.can_resume() => {
                return Err(text::NO_CONVERSATION.to_owned());
            }
            ProcessState::Sleeping | ProcessState::Failed => {
                self.start(id);
                if let Some(agent) = self.agent_mut(id)
                    && agent.process == ProcessState::Starting
                {
                    agent.compact_request = Some(instructions);
                }
                return Ok(());
            }
            ProcessState::Starting => return Err(text::COMPACT_STARTING.to_owned()),
        }
        if agent.turn.is_busy() || !agent.waiting.is_empty() {
            return Err(text::COMPACT_BUSY.to_owned());
        }
        let context = agent.context;
        let session = agent.session_live.as_mut().ok_or(text::COMPACT_STARTING)?;
        let actions = session
            .compact(instructions.as_deref(), context)
            .map_err(|error| error.to_string())?;
        if agent.is_over_threshold() {
            agent.auto_compact_attempted = true;
        }
        let mut call = ToolCall::new(COMPACT_CONTEXT, ToolState::Running);
        if let Some(instructions) = instructions {
            let mut report = ToolReport::new(agent.config.harness());
            report.input = Some(Value::String(instructions));
            call.report = Some(Box::new(report));
        }
        let record = agent
            .transcript
            .push(Some(time::now()), RecordBody::Tool(call));
        agent.turn = TurnState::Compacting;
        agent.current = Turn {
            compaction: Some(record),
            ..Turn::default()
        };
        agent.set_status(status::COMPACTING);
        self.act_all(id, actions);
        Ok(())
    }

    fn compacted(&mut self, id: AgentId, confirmed: bool, detail: Option<String>) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let Some(record) = agent.current.compaction else {
            return;
        };
        if confirmed && let Some(instructions) = &mut agent.instructions {
            // The compaction can remove them from the context.
            instructions.revision += 1;
        }
        let state = if confirmed {
            ToolState::Done
        } else {
            ToolState::Failed
        };
        self.end_compaction(id, record, state, detail);
        if let Some(agent) = self.agent_mut(id) {
            agent.set_status(status::READY);
        }
        self.send_next(id);
    }

    fn end_compaction(
        &mut self,
        id: AgentId,
        record: RecordId,
        state: ToolState,
        detail: Option<String>,
    ) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let harness = agent.config.harness();
        let detail = detail.map(|detail| agent.hide(&detail));
        agent.transcript.update(record, |body| {
            let RecordBody::Tool(call) = body else { return };
            call.state = state;
            if let Some(detail) = detail {
                call.preview = preview(&detail);
                call.report
                    .get_or_insert_with(|| Box::new(ToolReport::new(harness)))
                    .output = Some(Value::String(detail));
            }
        });
        self.finish_turn(id);
    }

    /// Stop the turn for a question.
    pub fn stop_for_question(&mut self, id: AgentId) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let Some(session) = &mut agent.session_live else {
            return;
        };
        let (actions, time) = match session.cancel() {
            Ok(actions) => {
                agent.turn = TurnState::Cancelling;
                (actions, QUESTION_TIME)
            }
            Err(_) => (Vec::new(), Duration::ZERO),
        };
        agent.current.question_deadline = Some(Instant::now() + time);
        self.act_all(id, actions);
    }
}

/// The recipient, the text and `reply_to` of a `send_message` call.
fn sent_message(input: &Value) -> Option<(AgentId, String, Option<MessageId>)> {
    let number = |name: &str| input.get(name)?.as_u64()?.try_into().ok();
    let text = input.get(tools::key::MESSAGE)?.as_str()?;
    Some((
        AgentId::new(number(tools::key::AGENT)?)?,
        text.to_owned(),
        number(tools::key::REPLY_TO).and_then(MessageId::new),
    ))
}

impl Agent {
    /// Add text to the last reply, or start a new one.
    fn append(&mut self, text: &str) {
        let now = Some(time::now());
        let record = if self.current.reply.is_some() {
            self.transcript.append_reply(now, text)
        } else {
            // The last record can be the reply of an earlier turn.
            let text = text.to_owned();
            self.transcript.push(now, RecordBody::Assistant { text })
        };
        self.current.has_reply = true;
        self.current.reply = Some(record);
    }

    fn peer_row(&self, peer: Peer) -> RecordBody {
        RecordBody::PeerIn(PeerMessage {
            message: Some(peer.message),
            sender: peer.sender_name,
            recipient: self.name.clone(),
            text: peer.text,
            state: ToolState::Done,
        })
    }

    fn take_steering(&mut self, id: SteerId) -> Option<Steering> {
        let index = self
            .steering
            .iter()
            .position(|steering| steering.id == id)?;
        Some(self.steering.remove(index))
    }

    /// The text goes to no turn. The message of another agent stays in its queue.
    fn drop_steering(&mut self, steering: Steering, to_user: bool) {
        if let Some(record) = steering.record {
            self.transcript.remove(record);
        }
        match steering.origin {
            SteerOrigin::User if to_user => self.return_text(&steering.text),
            SteerOrigin::User | SteerOrigin::Peer(_) => {}
        }
    }

    /// The last reply of this turn, as a speech bubble.
    fn last_reply(&self) -> Option<String> {
        match &self.transcript.get(self.current.reply?)?.body {
            RecordBody::Assistant { text } => Some(speech(text)),
            _ => None,
        }
    }
}
