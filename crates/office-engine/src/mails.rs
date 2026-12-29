//! The way of a mail: an agent writes to the user and goes on, and the answer of the user comes back to the agent.
//! Ended work gets a report as a mail.

use std::sync::Arc;

use office_core::api::MailChange;
use office_core::event::Activity;
use office_core::host::MailTarget;
use office_core::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use office_core::mail::{
    EndedWork, Mail, MailAuthor, MailError, MailForm, MailList, MailRecipient, ReportRequest,
    RequestStep, Topic, ended_work,
};
use office_core::text::first_line;
use office_core::ticket::{NewAttachment, TicketList, TicketState, TicketStatus};
use office_core::time;
use office_core::todo::{Todo, TodoEventKind, TodoTree};
use office_core::transcript::{MAIL_RECEIVED, RecordBody, ToolCall, ToolState, preview};

use crate::agent::{Agent, Origin};
use crate::hooks::Event as HookEvent;
use crate::state::State;
use crate::text;
use crate::work::takes_work;

/// All that the open reports depend on.
#[derive(Clone)]
pub(crate) struct ReportsKey {
    tickets: Arc<TicketList>,
    todos: Arc<TodoTree>,
    mails: Arc<MailList>,
    agents: Vec<AgentId>,
}

impl ReportsKey {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.tickets, &other.tickets)
            && Arc::ptr_eq(&self.todos, &other.todos)
            && Arc::ptr_eq(&self.mails, &other.mails)
            && self.agents == other.agents
    }
}

impl State {
    fn check_attached(&self, new: &[NewAttachment], files: &[FileId]) -> Result<(), MailError> {
        self.missing_file(new, files)
            .map_or(Ok(()), |name| Err(MailError::FileGone(name)))
    }

    /// Check a mail before its files go to the printer.
    pub fn check_mail(&self, target: &MailTarget, form: &MailForm) -> Result<(), MailError> {
        form.check()?;
        match target {
            MailTarget::New { subject, topic } => {
                office_core::mail::check_subject(subject)?;
                match *topic {
                    Some(Topic::Ticket(id)) if self.tickets.get(id).is_none() => {
                        Err(MailError::TicketNotFound(id))
                    }
                    Some(Topic::Todo(id)) if self.todos.get(id).is_none() => {
                        Err(MailError::TodoNotFound(id))
                    }
                    _ => Ok(()),
                }
            }
            MailTarget::Reply(id) => self.mails.get(*id).map(|_| ()).ok_or(MailError::NotFound),
        }
    }

    pub fn check_agent_mail(
        &self,
        agent: AgentId,
        target: &MailTarget,
        form: &MailForm,
    ) -> Result<(), MailError> {
        self.check_mail(target, form)?;
        if let MailTarget::Reply(id) = target {
            self.mails
                .get(*id)
                .ok_or(MailError::NotFound)?
                .check_reply(agent)?;
        }
        Ok(())
    }

    pub fn check_user_mail(
        &self,
        to: AgentId,
        subject: &str,
        form: &MailForm,
    ) -> Result<(), String> {
        self.agent(to).ok_or(text::UNKNOWN_AGENT)?;
        office_core::mail::check_subject(subject).map_err(|error| error.to_string())?;
        form.check().map_err(|error| error.to_string())
    }

    pub fn send_user_mail(
        &mut self,
        to: AgentId,
        subject: String,
        form: MailForm,
        files: Vec<FileId>,
        author: MailAuthor,
        origin: &'static str,
    ) -> Result<MailId, String> {
        let name = self.name_of(to).ok_or(text::UNKNOWN_AGENT)?;
        self.check_attached(&form.attach, &files)
            .map_err(|error| error.to_string())?;
        let recipient = MailRecipient { id: to, name };
        let id = Arc::make_mut(&mut self.mails)
            .send_inbound(subject, recipient, form, files, author, time::now())
            .map_err(|error| error.to_string())?;
        self.settle_files();
        self.touch();
        self.hook_mail(HookEvent::MailSent, id, origin);
        Ok(id)
    }

    /// An agent writes to the user. Then the agent goes on with its work.
    pub fn send_mail(
        &mut self,
        agent: AgentId,
        target: MailTarget,
        form: MailForm,
        files: Vec<FileId>,
    ) -> Result<MailId, String> {
        let name = self.name_of(agent).ok_or(text::UNKNOWN_AGENT)?;
        let author = MailAuthor::Agent { id: agent, name };
        self.write_mail(author, target, form, files, "agent")
            .map_err(|error| error.to_string())
    }

    fn write_mail(
        &mut self,
        author: MailAuthor,
        target: MailTarget,
        mut form: MailForm,
        files: Vec<FileId>,
        origin: &'static str,
    ) -> Result<MailId, MailError> {
        let sender = author.agent();
        let event = match target {
            MailTarget::New { .. } => HookEvent::MailSent,
            MailTarget::Reply(_) => HookEvent::MailReplied,
        };
        let hide = |text: &str| match sender.and_then(|id| self.agent(id)) {
            Some(agent) => agent.hide(text),
            None => text.to_owned(),
        };
        form.body = hide(&form.body);
        let target = match target {
            MailTarget::New { subject, topic } => MailTarget::New {
                subject: hide(&subject),
                topic,
            },
            reply @ MailTarget::Reply(_) => reply,
        };
        self.check_mail(&target, &form)?;
        self.check_attached(&form.attach, &files)?;
        let (now, asks) = (time::now(), form.needs_answer);
        let mails = Arc::make_mut(&mut self.mails);
        let id = match target {
            MailTarget::New { subject, topic } => {
                mails.send(subject, topic, form, files, author, now)?
            }
            MailTarget::Reply(id) => {
                mails.reply(id, form, files, author, now)?;
                id
            }
        };
        let mail = mails.get(id).map(Arc::clone).ok_or(MailError::NotFound)?;
        if matches!(event, HookEvent::MailSent)
            && let Some(Topic::Todo(todo)) = mail.topic
        {
            self.record_todo_event(
                todo,
                now,
                mail.last().author.clone(),
                TodoEventKind::MailSent {
                    mail: id,
                    subject: mail.subject.clone(),
                },
            );
        }
        if let Some(agent) = sender {
            if asks {
                self.ask_about_ticket(agent, &mail);
            } else {
                self.end_report(&mail);
            }
            let subject = mail.subject.clone();
            self.emit(agent, Activity::SendMail { mail: id, subject });
        }
        self.settle_files();
        self.touch();
        self.hook_mail(event, id, origin);
        Ok(id)
    }

    fn hook_mail(&mut self, event: HookEvent, id: MailId, origin: &'static str) {
        let printer = self.view_printer();
        if let Some(mail) = self.mails.get(id) {
            let mut item = mail.json(&printer);
            item["unread"] = serde_json::json!(mail.unread);
            item["archived"] = serde_json::json!(mail.archived);
            item["report"] = serde_json::json!(mail.report);
            self.hook(event, origin, item);
        }
    }

    /// The user must answer before the ticket goes on. The agent is free for the next one.
    fn ask_about_ticket(&mut self, agent: AgentId, mail: &Mail) {
        let Some(ticket) = mail.ticket().filter(|id| self.tickets.get(*id).is_some()) else {
            return;
        };
        let tickets = Arc::make_mut(&mut self.tickets);
        if let Err(error) = tickets.ask(ticket, agent, mail.id, &mail.subject, time::now()) {
            self.notice(text::ticket_not_changed(ticket, &error));
        }
    }

    /// Tell the user why a ticket gets no to-dos. After an answer of the user it goes into the same mail.
    pub fn send_reason(
        &mut self,
        agent: AgentId,
        ticket: TicketId,
        reason: &str,
    ) -> Result<MailId, String> {
        let topic = Topic::Ticket(ticket);
        let old = self.mails.about(topic).next_back();
        let answered = old.filter(|mail| mail.last().author.is_inbound());
        let target = match (answered, self.tickets.get(ticket)) {
            (Some(mail), _) => MailTarget::Reply(mail.id),
            (None, Some(ticket)) => MailTarget::New {
                subject: ticket.title.clone(),
                topic: Some(topic),
            },
            (None, None) => return Err(MailError::TicketNotFound(ticket).to_string()),
        };
        let form = MailForm {
            body: reason.to_owned(),
            ..MailForm::default()
        };
        self.send_mail(agent, target, form, Vec::new())
    }

    /// The user writes to the agent of a mail.
    pub fn reply_mail(
        &mut self,
        id: MailId,
        form: MailForm,
        files: Vec<FileId>,
        author: MailAuthor,
        origin: &'static str,
    ) -> Result<(), MailError> {
        self.write_mail(author, MailTarget::Reply(id), form, files, origin)?;
        let mail = self.mails.get(id).map(Arc::clone);
        let mail = mail.ok_or(MailError::NotFound)?;
        if let Some(ticket) = mail.ticket().filter(|id| self.tickets.get(*id).is_some()) {
            let next = self.mails.question(ticket);
            let next = next.map(|next| (next.id, next.subject.clone()));
            let tickets = Arc::make_mut(&mut self.tickets);
            if let Err(error) = tickets.answer(ticket, id, next, time::now()) {
                self.notice(text::ticket_not_changed(ticket, &error));
            }
        }
        self.log_tickets(origin);
        // It also starts an agent that failed before.
        let target = self
            .mail_target(&mail)
            .and_then(|id| self.agent(id))
            .filter(|agent| agent.unavailable().is_none() && agent.question.is_none())
            .map(|agent| agent.id);
        if let Some(target) = target {
            self.start(target);
        }
        Ok(())
    }

    pub fn change_mails(&mut self, change: MailChange) -> Result<(), MailError> {
        let mails = Arc::make_mut(&mut self.mails);
        match change {
            MailChange::Read { mail } => mails.read(mail)?,
            MailChange::Archive { mail, archived } => mails.archive(mail, archived)?,
            MailChange::Delete { mail } => {
                mails.delete(mail)?;
                let next = |ticket| {
                    let next = mails.question(ticket)?;
                    Some((next.id, next.subject.clone()))
                };
                Arc::make_mut(&mut self.tickets).forget_mail(mail, next, time::now());
                self.settle_files();
            }
        }

        self.touch();
        Ok(())
    }

    /// The user approved the work of a to-do or sent it back. That answers the open questions about the to-do.
    /// A question about its ticket stays while another to-do of the ticket is open, because it can be about that one.
    pub fn answer_with_review(&mut self, todo: TodoId) {
        let tickets = self.tickets.iter();
        let ended = tickets.filter(|ticket| ticket.ends_with(todo, &self.todos));
        let ended: Vec<TicketId> = ended.map(|ticket| ticket.id).collect();
        let topics = ended.iter().map(|id| Topic::Ticket(*id));
        let answered: Vec<MailId> = topics
            .chain([Topic::Todo(todo)])
            .flat_map(|topic| self.mails.about(topic))
            .filter(|mail| mail.needs_answer())
            .map(|mail| mail.id)
            .collect();
        if answered.is_empty() {
            return;
        }
        let mails = Arc::make_mut(&mut self.mails);
        answered
            .iter()
            .for_each(|mail| mails.close_questions(*mail));
        let tickets = Arc::make_mut(&mut self.tickets);
        let mut errors = Vec::new();
        for ticket in ended {
            // Only the mail that the ticket waits for changes it.
            for mail in &answered {
                if let Err(error) = tickets.answer(ticket, *mail, None, time::now()) {
                    errors.push(text::ticket_not_changed(ticket, &error));
                }
            }
        }
        errors.into_iter().for_each(|error| self.notice(error));
        self.log_tickets("user");
        self.touch();
    }

    // The answers of the user.

    /// Only agent-started mail goes to the team lead if its agent left.
    fn mail_target(&self, mail: &Mail) -> Option<AgentId> {
        let (author, _) = mail.agent()?;
        match (self.agent(author), &mail.recipient) {
            (Some(agent), _) => Some(agent.id),
            (None, None) => self.team_lead().map(|lead| lead.id),
            (None, Some(_)) => None,
        }
    }

    /// The prompt of the ticket has its mails, so the answer goes with it.
    fn goes_with_ticket(&self, mail: &Mail) -> bool {
        let ticket = mail.ticket().and_then(|id| self.tickets.get(id));
        ticket.is_some_and(|ticket| match ticket.state {
            TicketState::New => self.ticket_handler().is_some(),
            TicketState::Planning { reply, .. } => reply.is_some(),
            _ => false,
        })
    }

    /// The oldest answer of the user for this agent. It is on the disk already.
    pub fn mail_candidate(&self, agent: &Agent) -> Option<MailId> {
        if self.save_fails() || agent.claim.is_some() || !takes_work(agent) {
            return None;
        }
        let mut waiting = self.mails.waiting();
        let mail = waiting.find(|mail| {
            self.is_saved(mail)
                && self.mail_target(mail) == Some(agent.id)
                && !self.goes_with_ticket(mail)
        });
        mail.map(|mail| mail.id)
    }

    pub fn deliver_mail(&mut self, id: AgentId) {
        let mail = self
            .agent(id)
            .filter(|agent| agent.is_ready())
            .and_then(|agent| self.mail_candidate(agent))
            .and_then(|mail| self.mails.get(mail))
            .map(Arc::clone);
        let Some(mail) = mail else { return };
        let ticket = mail.ticket().and_then(|id| self.tickets.get(id));
        let ticket = ticket.map(Arc::clone);
        let lost_handler = ticket.as_ref().filter(|ticket| {
            ticket
                .handler()
                .is_some_and(|old| self.agent(old).is_none())
        });
        let lost_handler = lost_handler.map(|ticket| ticket.id);
        let printer = self.view_printer();
        let author = mail.agent().filter(|(author, _)| *author != id);
        let chain = match author {
            // This agent does not know the mail.
            Some(_) => mail.text(&printer),
            None => mail.new_text(&printer),
        };
        let status = ticket.map(|ticket| (ticket.id, ticket.status(&self.todos).0));
        let status = status.filter(|(_, status)| can_plan_again(*status));

        let first = mail.recipient.is_some() && mail.messages[0].waits;
        let sender =
            mail.messages
                .iter()
                .find(|message| message.waits)
                .map_or("The user", |message| match &message.author {
                    MailAuthor::External(label) => label.as_str(),
                    _ => "The user",
                });
        let prompt = text::mail_prompt(
            mail.id,
            first,
            sender,
            author.map(|(_, name)| name),
            &chain,
            status,
        );
        if let Err(error) = self.submit(id, &prompt, Origin::Event, None) {
            // The mail still waits.
            self.set_status(id, error);
            return;
        }
        Arc::make_mut(&mut self.mails).delivered(mail.id);
        if let Some(ticket) = lost_handler
            && let Err(error) = Arc::make_mut(&mut self.tickets).hand_over(ticket, id)
        {
            self.notice(text::ticket_not_changed(ticket, &error));
        }
        self.mail_row(id, &format!("#{}: {}", mail.id, mail.subject));
    }

    fn mail_row(&mut self, id: AgentId, text: &str) {
        let mut call = ToolCall::new(MAIL_RECEIVED, ToolState::Done);
        call.preview = preview(text);
        if let Some(agent) = self.agent_mut(id) {
            let body = RecordBody::Tool(call);
            agent.transcript.push(Some(time::now()), body);
        }
    }

    /// The chains about a ticket, for the agent that gets it.
    pub fn ticket_mails(&mut self, ticket: TicketId) -> String {
        let printer = self.view_printer();
        let mails = self.mails.about(Topic::Ticket(ticket));
        let texts: Vec<String> = mails.map(|mail| mail.text(&printer)).collect();
        texts.join("\n")
    }

    /// The agent got the ticket with all its mails.
    pub fn ticket_mails_delivered(&mut self, ticket: TicketId) {
        let mails = self.mails.about(Topic::Ticket(ticket));
        let waiting: Vec<MailId> = mails.filter(|m| m.waits()).map(|m| m.id).collect();
        for mail in waiting {
            Arc::make_mut(&mut self.mails).delivered(mail);
        }
    }

    // Reports.

    /// The agent that writes the report about ended work. `None`: no agent worked on it.
    fn reporter(&self, work: &EndedWork) -> Option<AgentId> {
        let wanted = match work.topic {
            Topic::Ticket(id) => self.tickets.get(id)?.handler(),
            Topic::Todo(id) => {
                let root = self.todos.get(id)?;
                let assignee = |todo: &Todo| todo.record.assigned_to;
                let done = work.completed.iter().filter_map(|id| self.todos.get(*id));
                assignee(root)
                    .or(root.record.created_by)
                    .or_else(|| done.filter_map(assignee).next())
            }
        }?;
        let agent = self.agent(wanted).or_else(|| self.team_lead())?;
        Some(agent.id)
    }

    /// An agent gets or has the order for a report about ended work with this to-do.
    pub fn has_report_request(&self, todo: TodoId) -> bool {
        let ended = ended_work(&self.tickets, &self.todos).into_iter();
        let mut open = ended.filter(|work| !self.mails.is_reported(work));
        open.any(|work| work.completed.contains(&todo) && self.reporter(&work).is_some())
    }

    /// Find the ended work without a report, and forget the requests that nobody needs any more.
    pub fn settle_reports(&mut self) {
        if self.save_fails() {
            return;
        }
        let key = |state: &Self| ReportsKey {
            tickets: Arc::clone(&state.tickets),
            todos: Arc::clone(&state.todos),
            mails: Arc::clone(&state.mails),
            agents: state.ids(),
        };
        let now = key(self);
        if self
            .reports_key
            .as_ref()
            .is_some_and(|old| old.is_same(&now))
        {
            return;
        }
        let ended = ended_work(&self.tickets, &self.todos);
        let mut mails = MailList::clone(&self.mails);
        let team_lead = self.team_lead().map(|agent| agent.id);
        mails.update_requests(|request| {
            ended.iter().find(|work| work.topic == request.topic)?;
            if self.agent(request.agent).is_some() {
                return Some(request);
            }
            Some(ReportRequest {
                agent: team_lead?,
                step: RequestStep::Open,
                ..request
            })
        });
        mails.forget_todos(&self.todos);
        for work in ended {
            let is_open = |request: &ReportRequest| request.topic == work.topic;
            if mails.is_reported(&work) || mails.requests().iter().any(is_open) {
                continue;
            }
            match self.reporter(&work) {
                Some(agent) => mails.add_request(work.topic, agent),
                None => mails.end_report(&work, None),
            }
        }
        if mails != *self.mails {
            self.mails = Arc::new(mails);
            self.touch();
        }
        self.reports_key = Some(key(self));
    }

    /// The first mail about ended work is its report. Another agent can write it too.
    fn end_report(&mut self, mail: &Mail) {
        self.settle_reports();
        let mut requests = self.mails.requests().iter();
        let request = requests.find(|request| Some(request.topic) == mail.topic);

        if let Some(topic) = request.map(|request| request.topic) {
            self.close_request(topic, Some(mail.id));
        }
    }

    fn close_request(&mut self, topic: Topic, mail: Option<MailId>) {
        let ended = ended_work(&self.tickets, &self.todos);
        let work = ended.into_iter().find(|work| work.topic == topic);
        let work = work.unwrap_or(EndedWork {
            topic,
            completed: Vec::new(),
        });
        Arc::make_mut(&mut self.mails).end_report(&work, mail);
        self.touch();
    }

    /// The user stopped the turn that writes the report.
    pub fn stop_report(&mut self, id: AgentId) {
        let request = self.mails.request_for(id);
        if let Some(request) = request.filter(|request| request.step != RequestStep::Open) {
            self.close_request(request.topic, None);
        }
    }

    pub fn report_candidate(&self, agent: &Agent) -> Option<ReportRequest> {
        let blocked = self.save_fails()
            || agent.claim.is_some()
            || agent.ticket.is_some()
            || !agent.messages.is_empty()
            || !takes_work(agent);
        if blocked {
            return None;
        }
        self.mails.request_for(agent.id)
    }

    /// Ask for the next report. Remind the agent one time, then go on without a report.
    pub fn request_report(&mut self, id: AgentId) {
        let request = self
            .agent(id)
            .filter(|agent| agent.is_ready())
            .and_then(|agent| self.report_candidate(agent));
        let Some(request) = request else { return };
        let topic = request.topic;
        let title = match topic {
            Topic::Ticket(id) => self.tickets.get(id).map(|ticket| ticket.title.clone()),
            Topic::Todo(id) => self.todos.get(id).map(|todo| todo.record.title.clone()),
        };
        let title = title.unwrap_or_default();
        let old = self.mails.report(topic).map(|mail| mail.id);
        let (prompt, step, row) = match request.step {
            RequestStep::Open => (
                text::report_prompt(topic, &title, old),
                RequestStep::Asked,
                format!("Report for {topic}: {title}"),
            ),
            RequestStep::Asked => (
                text::report_reminder(topic, old),
                RequestStep::Reminded,
                format!("Reminder for the report for {topic}: {title}"),
            ),
            RequestStep::Reminded => return self.close_request(topic, None),
        };
        if let Err(error) = self.submit(id, &prompt, Origin::Event, None) {
            self.set_status(id, first_line(&error).to_owned());
            return;
        }
        Arc::make_mut(&mut self.mails).set_step(topic, step);
        self.mail_row(id, &row);
    }
}

/// Can the agent take up this ticket again after an answer of the user?
const fn can_plan_again(status: TicketStatus) -> bool {
    matches!(
        status,
        TicketStatus::Declined
            | TicketStatus::NeedsYou
            | TicketStatus::Planned
            | TicketStatus::Done
    )
}
