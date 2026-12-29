//! Agents that cannot work: the account check, the temporary lead, and the return.

use office_core::account::{Account, AccountState, quota_applies};
use office_core::agent::{Away, AwayReason, ProcessState, TURN_FAILURE_LIMIT, TurnState};
use office_core::event::Activity;
use office_core::floor::QueuedMessage;
use office_core::ids::{AgentId, MessageId};
use office_core::time;
use office_core::todo::{TodoChange, TodoFields, TodoStatus};
use office_core::transcript::{MESSAGE_DELIVERY, RecordBody, ToolCall, ToolReport, ToolState};
use serde_json::Value;

use crate::agent::{Agent, CheckKind, Work};
use crate::state::{Effect, ProbeKey, State};
use crate::text::{self, status};

impl State {
    pub fn set_away(&mut self, id: AgentId, reason: AwayReason, until: Option<i64>) {
        let Some(agent) = self.agent_mut(id).filter(|agent| agent.away.is_none()) else {
            return;
        };
        let detail = reason
            .uses_detail(agent.config.harness())
            .then(|| agent.failure_detail.clone())
            .filter(|detail| !detail.is_empty());
        agent.away = Some(Away {
            reason,
            detail,
            until,
            substitute: None,
        });
        agent.check = None;
        let text = agent
            .away
            .as_ref()
            .map(|away| away.text(&agent.name, time::local_text));
        self.release_claim(id);
        self.fail_ticket(id, &text.unwrap_or_default());
    }

    /// The agent claimed work, but it cannot start it.
    pub fn release_claim(&mut self, id: AgentId) {
        let claim = self.agent_mut(id).and_then(|agent| agent.claim.take());
        let todo = match claim.map(|claim| claim.work) {
            Some(Work::Todo(todo)) => todo,
            Some(Work::Ticket(ticket)) => return self.return_ticket(id, ticket),
            None => return,
        };
        let is_open = self.todos.get(todo).is_some_and(|task| {
            task.record.status == TodoStatus::InProgress && task.record.assigned_to == Some(id)
        });
        if is_open && let Ok(author) = self.author(id) {
            let fields = TodoFields {
                status: Some(TodoStatus::Pending),
                ..TodoFields::default()
            };
            if let Err(error) = self.change_todos(TodoChange::Update { id: todo, fields }, author) {
                self.notice(format!("Could not release to-do #{todo}: {error}"));
            }
        }
    }

    /// The harness failed. Its account can tell the reason.
    pub fn check_account(&mut self, id: AgentId, kind: CheckKind) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let stopped = matches!(agent.turn, TurnState::Cancelling | TurnState::Redirecting);
        if stopped || agent.unavailable().is_some() {
            return;
        }
        if kind == CheckKind::Turn {
            agent.turn_failures = (agent.turn_failures + 1).min(TURN_FAILURE_LIMIT);
        }
        agent.check = Some(kind);
        let key = ProbeKey::new(&agent.config);
        if !self.probes.contains(&key) {
            self.probes.push(key.clone());
            self.effects.push(Effect::Probe(key));
        }
    }

    pub fn account_checked(&mut self, key: &ProbeKey, account: &Account) {
        self.probes.retain(|probe| probe != key);
        for id in self.ids() {
            let Some(agent) = self.agent(id) else {
                continue;
            };
            let Some(kind) = agent.check.filter(|_| ProbeKey::new(&agent.config) == *key) else {
                continue;
            };
            let config = agent.config.clone();
            let exhausted = account
                .exhausted(time::now())
                .filter(|_| quota_applies(config.harness(), config.model()));
            let (retry, failures) = (agent.return_retry, agent.turn_failures);
            if let Some(agent) = self.agent_mut(id) {
                agent.check = None;
            }
            let (reason, until) = match (kind, exhausted) {
                (CheckKind::Startup | CheckKind::Turn, _)
                    if account.state == AccountState::SignedOut =>
                {
                    (AwayReason::SignedOut, None)
                }
                (CheckKind::Turn | CheckKind::EmptyTurn, Some(exhausted)) => {
                    (AwayReason::UsageLimit, exhausted.until)
                }
                (CheckKind::Startup, _) => (AwayReason::StartFailed, None),
                (CheckKind::Turn, None) if retry => (AwayReason::FailedAfterReturn, None),
                (CheckKind::Turn, None) if failures >= TURN_FAILURE_LIMIT => {
                    (AwayReason::FailedTurns, None)
                }
                (CheckKind::Turn | CheckKind::EmptyTurn, None) => {
                    let gone = self.agent(id).is_some_and(|agent| {
                        agent.question.is_none() && agent.process != ProcessState::Running
                    });
                    if gone {
                        self.drop_messages(id);
                    }
                    continue;
                }
            };
            self.set_away(id, reason, until);
        }
    }

    /// An away agent has no process, no question and no messages.
    pub fn settle_away(&mut self, id: AgentId) {
        let Some(agent) = self.agent(id).filter(|agent| agent.away.is_some()) else {
            return;
        };
        let (question, runs) = (agent.question.is_some(), agent.session_live.is_some());
        let has_messages = !agent.messages.is_empty();
        let waits = !agent.waiting.is_empty();
        if question && let Some(agent) = self.agent_mut(id) {
            agent.question = None;
            let text = text::QUESTION_CANCELLED.to_owned();
            agent
                .transcript
                .push(Some(time::now()), RecordBody::Assistant { text });
        }
        if runs || agent_starts(self.agent(id)) {
            let old = self
                .agent(id)
                .map_or_else(String::new, |agent| agent.status.clone());
            self.stop(id, ProcessState::Failed, None);
            if let Some(agent) = self.agent_mut(id) {
                // The text of the failure tells more than "Sleeping".
                let shown = if old == status::WORKING || old == status::READY {
                    agent.unavailable().unwrap_or(old)
                } else {
                    old
                };
                agent.set_status(shown);
            }
        }
        if waits {
            self.return_waiting(id);
        }
        if has_messages {
            self.drop_messages(id);
        }
    }

    /// The agent does not take its messages. Tell each sender.
    pub fn drop_messages(&mut self, id: AgentId) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let away = agent
            .away
            .as_ref()
            .map(|away| away.text(&agent.name, time::local_text));
        let messages: Vec<QueuedMessage> = agent.messages.drain(..).collect();
        for message in messages {
            self.set_peer_state(message.sender, message.record, ToolState::Failed);
            let (Some(away), Some(sender)) = (&away, self.agent_mut(message.sender)) else {
                continue;
            };
            let notice = text::not_delivered(message.id, away);
            let mut report = ToolReport::new(sender.config.harness());
            report.output = Some(Value::String(notice.clone()));
            let mut call = ToolCall::new(MESSAGE_DELIVERY, ToolState::Failed);
            call.report = Some(Box::new(report));
            sender
                .transcript
                .push(Some(time::now()), RecordBody::Tool(call));
            if sender.process == ProcessState::Running && sender.away.is_none() {
                sender.notices.push_str(&notice);
                sender.notices.push('\n');
            }
        }
    }

    /// The recipient got the message, or it will never get it.
    pub fn end_message(&mut self, id: AgentId, message: MessageId, state: ToolState) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let Some(index) = agent.messages.iter().position(|old| old.id == message) else {
            return;
        };
        if let Some(message) = agent.messages.remove(index) {
            self.set_peer_state(message.sender, message.record, state);
        }
    }

    /// 1: a report of the lead. 2: a report of a report. `None`: the agent cannot replace the lead.
    fn report_level(&self, lead: AgentId, agent: &Agent) -> Option<u8> {
        let parent = agent.parent.filter(|_| agent.away.is_none())?;
        if parent == lead {
            return Some(1);
        }
        (self.agent(parent)?.parent == Some(lead)).then_some(2)
    }

    /// Choose the temporary leads, and who reports to whom.
    pub fn update_reporting(&mut self) {
        let mut substitutes = Vec::new();
        for lead in self.agents() {
            let Some(away) = &lead.away else { continue };
            let current = away.substitute.filter(|id| {
                self.agent(*id)
                    .is_some_and(|agent| self.report_level(lead.id, agent).is_some())
            });
            let best = || {
                self.agents()
                    .filter_map(|agent| {
                        let level = self.report_level(lead.id, agent)?;
                        Some((level, agent.desk, agent.id))
                    })
                    .min()
                    .map(|(_, _, id)| id)
            };
            substitutes.push((lead.id, current.or_else(best)));
        }
        let substitute = |id: AgentId| {
            substitutes
                .iter()
                .find(|(lead, _)| *lead == id)
                .and_then(|(_, substitute)| *substitute)
        };
        let parent_of = |id: AgentId| self.agent(id).and_then(|agent| agent.parent);
        let mut changes = Vec::new();
        for agent in self.agents() {
            let mut parent = agent.parent;
            // A substitute takes the place of the highest absent lead that it covers.
            let mut above = agent.parent;
            while let Some(lead) = above {
                above = parent_of(lead);
                if substitute(lead) == Some(agent.id) {
                    parent = above;
                }
            }
            let reporting_to = parent.map(|parent| substitute(parent).unwrap_or(parent));
            let acting = substitutes.iter().any(|(_, id)| *id == Some(agent.id));
            let own = substitute(agent.id);
            let same = agent.reporting_to == reporting_to
                && agent.acting_lead == acting
                && agent.away.as_ref().and_then(|away| away.substitute) == own;
            if !same {
                changes.push((agent.id, reporting_to, acting, own));
            }
        }
        for (id, reporting_to, acting, own) in changes {
            if let Some(agent) = self.agent_mut(id) {
                agent.reporting_to = reporting_to;
                agent.acting_lead = acting;
                if let Some(away) = &mut agent.away {
                    away.substitute = own;
                }
            }
        }
    }

    /// Tell the room who is away, who leads, and who is back.
    pub fn announce(&mut self) {
        for id in self.ids() {
            let Some(agent) = self.agent(id) else {
                continue;
            };
            let old = agent.announced;
            let Some(away) = &agent.away else {
                let settled = agent.process != ProcessState::Starting && agent.check.is_none();
                if let Some(substitute) = old.filter(|_| settled) {
                    if let Some(agent) = self.quiet_mut(id) {
                        agent.announced = None;
                    }
                    self.emit(id, Activity::Returned { substitute });
                }
                continue;
            };
            let substitute = away.substitute;
            if old == Some(substitute) {
                continue;
            }
            let leads = self.agents().any(|other| other.parent == Some(id));
            let reason = away.reason_text();
            let text = match substitute.and_then(|id| self.name_of(id)) {
                Some(lead) => format!("Away: {reason}. Temporary lead: {lead}"),
                None if leads => format!("Away: {reason}. No temporary lead."),
                None => away.text(&agent.name, time::local_text),
            };
            let event = if old.is_some() {
                Activity::LeadChanged { text, substitute }
            } else {
                Activity::Away { text, substitute }
            };
            if let Some(agent) = self.quiet_mut(id) {
                agent.announced = Some(substitute);
            }
            self.emit(id, event);
        }
    }

    pub fn return_agent(&mut self, id: AgentId) -> Result<(), String> {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        if agent.away.take().is_none() {
            return Err(text::AGENT_AVAILABLE.to_owned());
        }
        agent.turn_failures = 0;
        agent.return_retry = true;
        agent.process = ProcessState::Sleeping;
        agent.set_status(status::SLEEPING);
        self.urgent = true;
        self.start(id);
        self.update_reporting();
        Ok(())
    }

    /// The usage limit of an agent ended.
    pub fn return_due(&mut self) {
        let now = time::now();
        for id in self.ids() {
            let until = self.agent(id).and_then(|agent| agent.away.as_ref()?.until);
            if until.is_some_and(|until| until <= now)
                && let Err(error) = self.return_agent(id)
            {
                self.notice(error);
            }
        }
    }

    /// The text for a tool of another agent, or for the user.
    pub fn check_available(&self, id: AgentId) -> Result<(), String> {
        self.agent(id)
            .ok_or(text::UNKNOWN_AGENT)?
            .unavailable()
            .map_or(Ok(()), Err)
    }
}

fn agent_starts(agent: Option<&Agent>) -> bool {
    agent.is_some_and(|agent| agent.process == ProcessState::Starting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, time::Duration};

    use office_core::ids::FloorId;
    use office_core::mail::MailAuthor;
    use office_core::todo::TodoEventKind;
    use serde_json::json;

    use crate::agent::Claim;
    use crate::hooks::Event;
    use crate::state::Loaded;

    #[test]
    fn going_away_records_the_agent_that_loses_the_claim() {
        let record = serde_json::from_value(json!({
            "id": 1, "desk": 1, "avatar": 1, "name": "Ada", "collapsed": false,
            "config": {"harness": "claude", "model": "opus", "thinking": "high"},
            "compact_threshold": 0, "auto_claim_todos": true,
        }))
        .unwrap();
        let ada = Agent::load(record, Default::default(), Default::default());
        let id = ada.id;
        let mut state = State::new(
            FloorId::FIRST,
            PathBuf::from("project"),
            Loaded {
                rack: Default::default(),
                file: Default::default(),
                todos: Default::default(),
                mails: Default::default(),
                tickets: Default::default(),
                files: Default::default(),
                files_folder: PathBuf::from("files"),
                agents: vec![ada],
            },
            Duration::from_secs(60),
        );
        let todo = state
            .change_todos(
                TodoChange::Create {
                    fields: TodoFields {
                        title: Some("Review".into()),
                        ..TodoFields::default()
                    },
                    parent: None,
                    created_by: None,
                },
                MailAuthor::User,
            )
            .unwrap()
            .unwrap();
        let author = MailAuthor::Agent {
            id,
            name: "Ada".into(),
        };
        state
            .change_todos(
                TodoChange::Claim {
                    id: todo,
                    agent: id,
                },
                author.clone(),
            )
            .unwrap();
        let mark = state.new_mark();
        state.agent_mut(id).unwrap().claim = Some(Claim {
            work: Work::Todo(todo),
            mark,
        });

        state.set_away(id, AwayReason::SignedOut, None);

        let snapshot = state.snapshot();
        let saved = snapshot.saved_todos();
        let task = saved.tasks.iter().find(|task| task.id == todo).unwrap();
        assert_eq!(task.status, TodoStatus::Pending);
        let release = task.history.last().unwrap();
        assert_eq!(release.author, author);
        assert_eq!(
            release.kind,
            TodoEventKind::StatusChanged {
                from: TodoStatus::InProgress,
                to: TodoStatus::Pending,
            }
        );
        state.saved(snapshot.saved());
        let hooks = state.take_hooks();
        let hook = hooks.last().unwrap();
        assert!(matches!(hook.event, Event::TodoUpdated));
        assert_eq!(hook.origin, "agent");
    }
}
