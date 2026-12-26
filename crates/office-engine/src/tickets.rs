//! The way of a ticket: the user makes it, one agent reads it, and the agent links to-dos or refuses it.

use std::sync::Arc;

use office_core::api::TicketChange;
use office_core::event::Activity;
use office_core::host::TicketResult;
use office_core::ids::{AgentId, FileId, TicketId};
use office_core::text::first_line;
use office_core::ticket::{
    Ticket, TicketError, TicketForm, TicketHandler, TicketSource, TicketState,
};
use office_core::time;
use office_core::transcript::{RecordBody, TICKET_RECEIVED, ToolCall, ToolState, preview};

use crate::agent::{Agent, Claim, Origin, Reading, Work};
use crate::state::State;
use crate::text;
use crate::work::takes_work;

impl State {
    /// The agent that gets the next ticket. `None`: the tickets wait.
    pub fn ticket_handler(&self) -> Option<AgentId> {
        let chosen = match self.tickets.handler {
            TicketHandler::Nobody => return None,
            TicketHandler::Agent(id) => self.agent(id),
            TicketHandler::TeamLead => None,
        };
        let agent = chosen.or_else(|| self.team_lead())?;
        match &agent.away {
            None => Some(agent.id),
            Some(away) => away.substitute,
        }
    }

    /// The agent at the lowest desk that reports to the user. An agent with employees comes first.
    pub fn team_lead(&self) -> Option<&Agent> {
        let leads = |id: AgentId| self.agents().any(|agent| agent.parent == Some(id));
        self.agents()
            .filter(|agent| agent.parent.is_none())
            .min_by_key(|agent| (!leads(agent.id), agent.desk))
    }

    pub fn change_tickets(&mut self, change: TicketChange) -> Result<(), TicketError> {
        match change {
            TicketChange::Delete { ticket } => {
                Arc::make_mut(&mut self.tickets).delete(ticket)?;
                self.settle_files();
            }
            TicketChange::Retry { ticket } => {
                Arc::make_mut(&mut self.tickets).retry(ticket, &self.todos, time::now())?;
            }
            TicketChange::SetHandler(handler) => {
                if let TicketHandler::Agent(id) = handler
                    && self.agent(id).is_none()
                {
                    return Err(TicketError::HandlerNotFound);
                }
                Arc::make_mut(&mut self.tickets).handler = handler;
            }
        }
        self.touch();
        Ok(())
    }

    /// Check a new ticket and keep a number for it. Remove the number from `reserved_tickets` at the end.
    pub fn reserve_ticket(&mut self, form: &TicketForm) -> Result<TicketId, TicketError> {
        self.tickets.check(None, form)?;
        let id = self
            .tickets
            .next_id(self.reserved_tickets.last().copied())?;
        self.reserved_tickets.insert(id);
        Ok(id)
    }

    /// A file of the printer can go away while the user writes the ticket.
    fn check_files(&self, form: &TicketForm, files: &[FileId]) -> Result<(), TicketError> {
        let gone = |(_, id): &(_, &FileId)| self.files.get(**id).is_none();
        let gone = form.attach.iter().zip(files).find(gone);
        gone.map_or(Ok(()), |(file, _)| {
            Err(TicketError::FileGone(file.name.clone()))
        })
    }

    pub fn create_ticket(
        &mut self,
        id: TicketId,
        form: TicketForm,
        files: Vec<FileId>,
        source: TicketSource,
    ) -> Result<(), TicketError> {
        self.check_files(&form, &files)?;
        let origin = source.origin();
        Arc::make_mut(&mut self.tickets).create(id, form, files, source, time::now())?;
        self.events.push_ticket(id, origin);
        self.settle_files();
        self.touch();
        Ok(())
    }

    pub fn edit_ticket(
        &mut self,
        id: TicketId,
        form: TicketForm,
        files: Vec<FileId>,
    ) -> Result<(), TicketError> {
        self.check_files(&form, &files)?;
        Arc::make_mut(&mut self.tickets).edit(id, form, files)?;
        self.settle_files();
        self.touch();
        Ok(())
    }

    /// The result of the agent that has the ticket.
    pub fn finish_ticket(
        &mut self,
        id: AgentId,
        ticket: TicketId,
        result: TicketResult,
    ) -> Result<(), String> {
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        let hidden = |reason: &str| agent.hide(reason);
        let result = match result {
            TicketResult::Plan(todos) => TicketResult::Plan(todos),
            TicketResult::Decline(reason) => TicketResult::Decline(hidden(&reason)),
        };
        let now = time::now();
        let tickets = Arc::make_mut(&mut self.tickets);
        match result {
            TicketResult::Plan(todos) => tickets.plan(ticket, id, todos, &self.todos, now),
            TicketResult::Decline(reason) => tickets.decline(ticket, id, reason, now),
        }
        .map_err(|error| error.to_string())?;
        self.touch();
        Ok(())
    }

    /// Bring the tickets and the agents to the same state, for example after a failed save.
    pub fn settle_tickets(&mut self) {
        if self.save_fails() {
            // The list goes back to the one on the disk with each try.
            return;
        }
        if let TicketHandler::Agent(id) = self.tickets.handler
            && !self.has_agent(id)
        {
            Arc::make_mut(&mut self.tickets).handler = TicketHandler::TeamLead;
            self.touch();
            self.notice(text::TICKET_HANDLER_GONE.to_owned());
        }
        for id in self.ids() {
            let reading = self.agent(id).and_then(|agent| agent.ticket);
            if reading.is_some_and(|reading| !self.holds(id, reading.id))
                && let Some(agent) = self.agent_mut(id)
            {
                agent.ticket = None;
            }
        }
        let lost: Vec<(TicketId, AgentId)> = self
            .tickets
            .iter()
            .filter_map(|ticket| match ticket.state {
                TicketState::Planning { handler } => Some((ticket.id, handler)),
                _ => None,
            })
            .filter(|(ticket, handler)| {
                !self.agent(*handler).is_some_and(|agent| {
                    agent.ticket.is_some_and(|reading| reading.id == *ticket)
                        || agent
                            .claim
                            .is_some_and(|claim| claim.work == Work::Ticket(*ticket))
                })
            })
            .collect();
        for (ticket, handler) in lost {
            self.end_planning(ticket, handler, None);
        }
        self.log_tickets();
    }

    /// The to-dos can change the status of a ticket. The history keeps it.
    pub fn log_tickets(&mut self) {
        if self.tickets.needs_log(&self.todos) {
            Arc::make_mut(&mut self.tickets).log(&self.todos, time::now());
            self.touch();
        }
    }

    fn holds(&self, id: AgentId, ticket: TicketId) -> bool {
        self.tickets
            .get(ticket)
            .is_some_and(|ticket| ticket.state == TicketState::Planning { handler: id })
    }

    /// Without a reason another agent can have the ticket.
    fn end_planning(&mut self, ticket: TicketId, id: AgentId, reason: Option<String>) {
        if self.holds(id, ticket) {
            let ended =
                Arc::make_mut(&mut self.tickets).end_planning(ticket, id, reason, time::now());
            if let Err(error) = ended {
                self.notice(format!("Could not change ticket #{ticket}: {error}"));
            }
            self.touch();
        }
    }

    /// The agent got the ticket, but it gives no result. The user decides.
    /// This is the only place where an agent gives a ticket back to the user with a reason.
    pub fn fail_ticket(&mut self, id: AgentId, reason: &str) {
        let Some(agent) = self.agent(id) else { return };
        let reason = agent.hide(reason);
        if let Some(reading) = agent.ticket {
            self.end_planning(reading.id, id, Some(reason));
        }
    }

    /// The agent goes, or its conversation. The ticket is new again.
    pub fn release_ticket(&mut self, id: AgentId) {
        let reading = self.agent_mut(id).and_then(|agent| agent.ticket.take());
        if let Some(reading) = reading {
            self.end_planning(reading.id, id, None);
        }
    }

    /// The prompt did not go out, so the next agent can have the ticket.
    pub fn return_ticket(&mut self, id: AgentId, ticket: TicketId) {
        self.end_planning(ticket, id, None);
    }

    pub fn ticket_candidate(&self, agent: &Agent) -> Option<TicketId> {
        let next = self.tickets.next_new()?;
        let blocked = self.save_fails()
            || agent.claim.is_some()
            || agent.ticket.is_some()
            || !agent.messages.is_empty()
            || !takes_work(agent)
            || self.ticket_handler() != Some(agent.id);
        (!blocked).then_some(next.id)
    }

    /// Give the oldest new ticket to its agent. The prompt goes after the change is on the disk.
    pub fn dispatch_ticket(&mut self, id: AgentId) {
        let ticket = self
            .agent(id)
            .filter(|agent| agent.is_ready())
            .and_then(|agent| self.ticket_candidate(agent));
        let Some(ticket) = ticket else { return };
        if let Err(error) = Arc::make_mut(&mut self.tickets).give(ticket, id, time::now()) {
            self.notice(format!("Could not change ticket #{ticket}: {error}"));
            return;
        }
        self.touch();
        let mark = self.new_mark();
        if let Some(agent) = self.agent_mut(id) {
            agent.claim = Some(Claim {
                work: Work::Ticket(ticket),
                mark,
            });
        }
    }

    /// Planning is on the disk, so the prompt can go.
    pub fn send_ticket(&mut self, id: AgentId, ticket: TicketId) {
        // The user can have deleted it since then.
        if !self.holds(id, ticket) {
            return;
        }
        let Some(ticket) = self.tickets.get(ticket).map(Arc::clone) else {
            return;
        };
        let reading = Reading {
            id: ticket.id,
            reminded: false,
        };
        let printer = self.view_printer();
        let prompt = text::ticket_prompt(ticket.id, &ticket.text(&printer));
        self.submit_ticket(id, reading, &prompt, &ticket);
    }

    /// The agent ended its turn, but the ticket has no result. Remind it one time, then ask the user.
    pub fn remind_ticket(&mut self, id: AgentId) {
        if self.save_fails() {
            return;
        }
        let reading = self
            .agent(id)
            .filter(|agent| agent.is_ready() && takes_work(agent))
            .and_then(|agent| agent.ticket);
        let Some(reading) = reading.filter(|reading| self.holds(id, reading.id)) else {
            return;
        };
        let Some(ticket) = self.tickets.get(reading.id).map(Arc::clone) else {
            return;
        };
        if reading.reminded {
            self.fail_ticket(id, text::TICKET_NO_RESULT);
            return;
        }
        let reading = Reading {
            reminded: true,
            ..reading
        };
        self.submit_ticket(id, reading, &text::ticket_reminder(ticket.id), &ticket);
    }

    fn submit_ticket(&mut self, id: AgentId, reading: Reading, prompt: &str, ticket: &Ticket) {
        if let Some(agent) = self.agent_mut(id) {
            agent.ticket = Some(reading);
        }
        if let Err(error) = self.submit(id, prompt, Origin::Event, None) {
            self.fail_ticket(id, &text::ticket_not_sent(first_line(&error)));
            return;
        }
        if !reading.reminded {
            self.emit(id, Activity::ReadTicket { ticket: ticket.id });
        }
        let title = format!("#{}: {}", ticket.id, ticket.title);
        let mut call = ToolCall::new(TICKET_RECEIVED, ToolState::Done);
        call.preview = if reading.reminded {
            preview(&format!("Reminder for {title}"))
        } else {
            preview(&title)
        };
        if let Some(agent) = self.agent_mut(id) {
            agent
                .transcript
                .push(Some(time::now()), RecordBody::Tool(call));
        }
    }
}
