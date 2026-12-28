//! The mail of one floor, `mail.json`. The user and agents exchange messages.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use crate::json;
use crate::printer::PrinterView;
use crate::text::has_control_characters;
use crate::ticket::{
    Attachment, AttachmentView, NameError, NewAttachment, Ticket, TicketList, TicketState,
    TicketStatus, attachments, check_names, finished,
};
use crate::time;
use crate::todo::{Todo, TodoStatus, TodoTree, check_title};

pub const MAIL_FILE: &str = "mail.json";
pub const VERSION: u32 = 3;

/// The keys of the mail JSON that the agents see.
pub mod key {
    pub const ID: &str = "id";
    pub const SUBJECT: &str = "subject";
    pub const BODY: &str = "body";
    pub const TICKET: &str = "ticket_id";
    pub const TODO: &str = "todo_id";
    pub const PATHS: &str = "paths";
    pub const FILES: &str = "file_ids";
    pub const NEEDS_ANSWER: &str = "needs_answer";
    pub const AGENT: &str = "agent_id";
    pub const AGENT_NAME: &str = "agent_name";
    pub const FROM: &str = "from";
    pub const AT: &str = "at";
    pub const UPDATED: &str = "updated_at";
    pub const MESSAGES: &str = "messages";
    pub const MAILS: &str = "mails";
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum MailError {
    #[error("Mail not found in this project.")]
    NotFound,
    #[error("Invalid subject: use one line of 1 to 256 UTF-8 bytes without control characters.")]
    Subject,
    #[error("Invalid external sender label.")]
    Sender,
    #[error("Only the recipient can reply to this mail.")]
    WrongRecipient,
    #[error("Invalid body: the text is empty.")]
    BodyEmpty,
    #[error(
        "Invalid body: the only control characters allowed are newline, carriage return, and tab."
    )]
    BodyControl,
    #[error(transparent)]
    Name(#[from] NameError),
    #[error("The file of {0} is not in the printer any more.")]
    FileGone(String),
    #[error("Ticket #{0} not found in this project.")]
    TicketNotFound(TicketId),
    #[error("To-do #{0} not found in this project.")]
    TodoNotFound(TodoId),
    #[error("All mail numbers of this project are used.")]
    Limit,
}

/// Who wrote a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailAuthor {
    User,
    /// An external tool wrote to the agent.
    External(String),
    /// The name stays when the agent leaves.
    Agent {
        id: AgentId,
        name: String,
    },
}

impl MailAuthor {
    pub const fn id(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::External(_) => "external",
            Self::Agent { .. } => "agent",
        }
    }

    pub const fn agent(&self) -> Option<AgentId> {
        match self {
            Self::User | Self::External(_) => None,
            Self::Agent { id, .. } => Some(*id),
        }
    }

    pub const fn is_inbound(&self) -> bool {
        matches!(self, Self::User | Self::External(_))
    }

    fn check(&self) -> Result<(), MailError> {
        if let Self::External(label) = self
            && !crate::text::is_source_label(label)
        {
            return Err(MailError::Sender);
        }
        Ok(())
    }

    pub fn label(&self) -> &str {
        match self {
            Self::User => "You",
            Self::External(label) => label,
            Self::Agent { name, .. } => name,
        }
    }
}

/// The work that a mail or a report is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Ticket(TicketId),
    Todo(TodoId),
}

impl fmt::Display for Topic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ticket(id) => write!(f, "ticket #{id}"),
            Self::Todo(id) => write!(f, "to-do #{id}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailMessage {
    pub author: MailAuthor,
    /// Unix time in seconds.
    pub at: i64,
    /// Markdown.
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// The agent needs an answer, but not now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_answer: bool,
    /// The user wrote it, and no agent has it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

impl MailMessage {
    /// The attachments with their files. The printer has all files of the mails.
    pub fn files(&self, printer: &PrinterView) -> Vec<AttachmentView> {
        let files = self.attachments.iter();
        files.filter_map(|file| file.view(printer)).collect()
    }

    fn text(&self, printer: &PrinterView) -> String {
        let author = match &self.author {
            MailAuthor::User => "The user".to_owned(),
            MailAuthor::External(label) => format!("{label} (external)"),
            MailAuthor::Agent { id, name } => format!("{name} (agent #{id})"),
        };
        let mut text = format!("{author}, {}:\n", time::local_text(self.at));
        if !self.body.is_empty() {
            let _ = writeln!(text, "{}", self.body);
        }
        for file in self.files(printer) {
            let _ = writeln!(text, "Attachment {}: {}", file.name, file.path.display());
        }
        text
    }

    fn json(&self, printer: &PrinterView) -> Value {
        let mut value = json!({
            key::FROM: self.author.id(),
            key::AT: self.at,
            key::BODY: self.body,
        });
        if let MailAuthor::Agent { id, name } = &self.author {
            value[key::AGENT] = json!(id);
            value[key::AGENT_NAME] = json!(name);
        } else if let MailAuthor::External(label) = &self.author {
            value["sender"] = json!(label);
        }
        if !self.attachments.is_empty() {
            let files = self.files(printer);
            value[crate::ticket::key::ATTACHMENTS] =
                files.iter().map(AttachmentView::json).collect();
        }
        if self.needs_answer {
            value[key::NEEDS_ANSWER] = json!(true);
        }
        value
    }
}

/// The selected agent of a user-started mail. The name stays when the agent leaves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailRecipient {
    pub id: AgentId,
    pub name: String,
}

/// A chain of messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mail {
    pub id: MailId,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<Topic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<MailRecipient>,
    /// The oldest first.
    pub messages: Vec<MailMessage>,
    /// The user did not see the last message of an agent yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    /// It has the report about its topic.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report: bool,
}

impl Mail {
    /// The agent that gets an answer of the user, with its name.
    pub fn agent(&self) -> Option<(AgentId, &str)> {
        if let Some(recipient) = &self.recipient {
            return Some((recipient.id, &recipient.name));
        }
        let agent = |message: &MailMessage| message.author.agent();
        let last = self.messages.iter().rev().find(|m| agent(m).is_some())?;
        Some((agent(last)?, last.author.label()))
    }

    pub fn check_reply(&self, agent: AgentId) -> Result<(), MailError> {
        match &self.recipient {
            Some(recipient) if recipient.id != agent => Err(MailError::WrongRecipient),
            _ => Ok(()),
        }
    }

    pub fn last(&self) -> &MailMessage {
        self.messages.last().expect("a mail has a message")
    }

    /// The ticket that this mail is about.
    pub fn ticket(&self) -> Option<TicketId> {
        match self.topic {
            Some(Topic::Ticket(id)) => Some(id),
            _ => None,
        }
    }

    /// An agent asked something, and the user did not write since then.
    pub fn needs_answer(&self) -> bool {
        self.messages
            .iter()
            .rev()
            .take_while(|message| !message.author.is_inbound())
            .any(|message| message.needs_answer)
    }

    /// The user wrote a message that no agent has yet.
    pub fn waits(&self) -> bool {
        self.messages.iter().any(|message| message.waits)
    }

    fn header(&self) -> String {
        let topic = self
            .topic
            .map_or_else(String::new, |topic| format!(" (about {topic})"));
        format!("Mail #{}{topic}: {}\n", self.id, self.subject)
    }

    /// The full chain for an agent, the oldest message first.
    pub fn text(&self, printer: &PrinterView) -> String {
        let messages = self.messages.iter().map(|message| message.text(printer));
        std::iter::once(self.header())
            .chain(messages)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Only the messages that no agent has yet.
    pub fn new_text(&self, printer: &PrinterView) -> String {
        let new = self.messages.iter().filter(|message| message.waits);
        let messages = new.map(|message| message.text(printer));
        std::iter::once(self.header())
            .chain(messages)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The form in the result of `mail_list`.
    pub fn entry(&self) -> Value {
        let mut value = json!({
            key::ID: self.id,
            key::SUBJECT: self.subject,
            key::UPDATED: self.last().at,
        });
        match self.topic {
            Some(Topic::Ticket(id)) => value[key::TICKET] = json!(id),
            Some(Topic::Todo(id)) => value[key::TODO] = json!(id),
            None => {}
        }
        if let Some((id, name)) = self.agent() {
            value[key::AGENT] = json!(id);
            value[key::AGENT_NAME] = json!(name);
        }
        value[key::NEEDS_ANSWER] = json!(self.needs_answer());
        value
    }

    /// The complete mail.
    pub fn json(&self, printer: &PrinterView) -> Value {
        let mut value = self.entry();
        let messages = self.messages.iter().map(|message| message.json(printer));
        value[key::MESSAGES] = messages.collect();
        value
    }
}

/// A message before it is in a mail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailForm {
    /// Markdown. It shows a file with `![name](attachment:name)` and links it without the `!`.
    pub body: String,
    pub attach: Vec<NewAttachment>,
    pub needs_answer: bool,
}

impl MailForm {
    pub fn check(&self) -> Result<(), MailError> {
        if self.body.trim().is_empty() && self.attach.is_empty() {
            return Err(MailError::BodyEmpty);
        }
        check_body(&self.body)?;
        check_names(self.attach.iter().map(|file| file.name.as_str()))?;
        Ok(())
    }

    fn message(self, author: MailAuthor, files: Vec<FileId>, now: i64) -> MailMessage {
        let inbound = author.is_inbound();
        MailMessage {
            author,
            at: now,
            body: self.body,
            attachments: attachments(self.attach, files),
            needs_answer: self.needs_answer && !inbound,
            waits: inbound,
        }
    }
}

fn check_body(body: &str) -> Result<(), MailError> {
    if has_control_characters(body) {
        Err(MailError::BodyControl)
    } else {
        Ok(())
    }
}

pub fn check_subject(subject: &str) -> Result<(), MailError> {
    check_title(subject).map_err(|_| MailError::Subject)
}

/// How often the agent was asked for a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStep {
    /// Not yet.
    Open,
    Asked,
    /// Two times. There is no third time.
    Reminded,
}

/// An agent must write the report about ended work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest {
    pub topic: Topic,
    pub agent: AgentId,
    pub step: RequestStep,
}

/// Work that ended, with its completed to-dos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndedWork {
    pub topic: Topic,
    pub completed: Vec<TodoId>,
}

fn completed(todos: &TodoTree, todo: &Todo, found: &mut Vec<TodoId>) {
    if todo.record.status == TodoStatus::Completed {
        found.push(todo.id());
    }
    for child in todos.children(todo) {
        completed(todos, child, found);
    }
}

/// The work that needs a report: the tickets that are done, and the to-dos with subtasks that belong to no ticket.
pub fn ended_work(tickets: &TicketList, todos: &TodoTree) -> Vec<EndedWork> {
    let work = |topic, roots: &mut dyn Iterator<Item = &Todo>| {
        let mut done = Vec::new();
        roots.for_each(|todo| completed(todos, todo, &mut done));
        EndedWork {
            topic,
            completed: done,
        }
    };
    let mut linked = BTreeSet::new();
    let mut all = Vec::new();
    for ticket in tickets.iter() {
        let own = || ticket.todos().iter().filter_map(|id| todos.get(*id));
        linked.extend(own().map(|todo| todo.root));
        if ticket.status(todos).0 == TicketStatus::Done {
            all.push(work(Topic::Ticket(ticket.id), &mut own()));
        }
    }
    let is_ended = |todo: &&Todo| {
        todo.has_children() && !linked.contains(&todo.id()) && finished(todos, todo) == Some(true)
    };
    for todo in todos.roots().filter(is_ended) {
        all.push(work(Topic::Todo(todo.id()), &mut std::iter::once(todo)));
    }
    all
}

/// The saved form of the mails.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MailFile {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_id: Option<MailId>,
    mails: Vec<Mail>,
    #[serde(default)]
    reported: BTreeSet<TodoId>,
    #[serde(default)]
    requests: Vec<ReportRequest>,
}

/// Sorted by ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailList {
    mails: Vec<Arc<Mail>>,
    last_id: Option<MailId>,
    /// The completed to-dos that need no report any more.
    reported: BTreeSet<TodoId>,
    /// The oldest first.
    requests: Vec<ReportRequest>,
    /// The mails with a message for an agent. It comes from `mails`.
    waiting: BTreeSet<MailId>,
}

impl MailList {
    /// Read a file. The error names the mail and the field. `is_stored` tells if the printer has a file.
    pub fn parse(data: &[u8], is_stored: impl Fn(FileId) -> bool) -> Result<Self, String> {
        json::check_version(data, VERSION)?;
        let file: MailFile = json::parse(data)?;
        let mut last = None;
        for (index, mail) in file.mails.iter().enumerate() {
            let error = |field: &str, problem: &str| {
                format!("mails[{index}].{field} (mail #{}): {problem}", mail.id)
            };
            if Some(mail.id) <= last {
                return Err(error("id", "the IDs are not in increasing order"));
            }
            last = Some(mail.id);
            if last > file.last_id {
                return Err(error("id", "the ID is greater than last_id"));
            }
            check_subject(&mail.subject)
                .map_err(|problem| error("subject", &problem.to_string()))?;
            let first = mail
                .messages
                .first()
                .ok_or_else(|| error("messages", "expected a message"))?;
            match (first.author.is_inbound(), &mail.recipient) {
                (true, None) => {
                    return Err(error("recipient", "required for user-started mail"));
                }
                (false, Some(_)) => {
                    return Err(error("recipient", "only user-started mail has a recipient"));
                }
                (true, Some(_)) if mail.topic.is_some() || mail.report => {
                    return Err(error(
                        "topic",
                        "user-started mail cannot have a topic or report",
                    ));
                }
                _ => {}
            }
            for (number, message) in mail.messages.iter().enumerate() {
                let field = format!("messages[{number}]");
                message
                    .author
                    .check()
                    .map_err(|problem| error(&format!("{field}.author"), &problem.to_string()))?;
                if let Some(agent) = message.author.agent() {
                    mail.check_reply(agent).map_err(|problem| {
                        error(&format!("{field}.author"), &problem.to_string())
                    })?;
                }
                check_body(&message.body)
                    .map_err(|problem| error(&format!("{field}.body"), &problem.to_string()))?;
                let files = &message.attachments;
                for place in 0..files.len() {
                    let attachment =
                        |problem: &str| error(&format!("{field}.attachments[{place}]"), problem);
                    check_names(files[..=place].iter().map(|file| file.name.as_str()))
                        .map_err(|problem| attachment(&problem.to_string()))?;
                    let id = files[place].file;
                    if !is_stored(id) {
                        return Err(attachment(&format!("the printer has no file #{id}")));
                    }
                }
            }
        }
        let waiting = file.mails.iter().filter(|mail| mail.waits());
        Ok(Self {
            waiting: waiting.map(|mail| mail.id).collect(),
            mails: file.mails.into_iter().map(Arc::new).collect(),
            last_id: file.last_id,
            reported: file.reported,
            requests: file.requests,
        })
    }

    pub fn to_json(&self) -> Vec<u8> {
        let file = MailFile {
            version: VERSION,
            last_id: self.last_id,
            mails: self.mails.iter().map(|mail| Mail::clone(mail)).collect(),
            reported: self.reported.clone(),
            requests: self.requests.clone(),
        };
        serde_json::to_vec(&file).expect("the state has only string keys")
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Arc<Mail>> {
        self.mails.iter()
    }

    pub fn len(&self) -> usize {
        self.mails.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mails.is_empty()
    }

    fn index(&self, id: MailId) -> Result<usize, MailError> {
        self.mails
            .binary_search_by_key(&id, |mail| mail.id)
            .map_err(|_| MailError::NotFound)
    }

    pub fn get(&self, id: MailId) -> Option<&Arc<Mail>> {
        self.index(id).ok().map(|index| &self.mails[index])
    }

    /// All files that the mails use, with the mail.
    pub fn files(&self) -> impl Iterator<Item = (MailId, FileId)> {
        self.iter().flat_map(|mail| {
            let files = mail
                .messages
                .iter()
                .flat_map(|message| &message.attachments);
            files.map(|attachment| (mail.id, attachment.file))
        })
    }

    pub fn uses(&self, file: FileId) -> bool {
        self.files().any(|(_, used)| used == file)
    }

    /// The mails about a ticket or a to-do, the oldest first.
    pub fn about(&self, topic: Topic) -> impl DoubleEndedIterator<Item = &Arc<Mail>> {
        self.iter().filter(move |mail| mail.topic == Some(topic))
    }

    /// The mail with the report about this work.
    pub fn report(&self, topic: Topic) -> Option<&Arc<Mail>> {
        self.about(topic).rev().find(|mail| mail.report)
    }

    /// The oldest question about a ticket that the user did not answer yet.
    pub fn question(&self, ticket: TicketId) -> Option<&Arc<Mail>> {
        self.about(Topic::Ticket(ticket))
            .find(|mail| mail.needs_answer())
    }

    /// The mails with a message of the user that no agent has yet, the oldest first.
    pub fn waiting(&self) -> impl Iterator<Item = &Arc<Mail>> {
        self.waiting.iter().filter_map(|id| self.get(*id))
    }

    /// The newest message first.
    pub fn newest(&self) -> Vec<&Arc<Mail>> {
        let mut mails: Vec<_> = self.iter().rev().collect();
        // Mails of the same second keep their order.
        mails.sort_by_key(|mail| std::cmp::Reverse(mail.last().at));
        mails
    }

    /// The result of `mail_list`.
    pub fn list_json(&self, topic: Option<Topic>) -> Value {
        let mails = self.newest().into_iter();
        let mails = mails.filter(|mail| topic.is_none() || mail.topic == topic);
        let mails: Value = mails.map(|mail| mail.entry()).collect();
        json!({key::MAILS: mails})
    }

    /// Start a mail of an agent. `files` has the files of `form.attach`.
    pub fn send(
        &mut self,
        subject: String,
        topic: Option<Topic>,
        form: MailForm,
        files: Vec<FileId>,
        author: MailAuthor,
        now: i64,
    ) -> Result<MailId, MailError> {
        debug_assert!(!author.is_inbound(), "an agent starts this mail");
        check_subject(&subject)?;
        form.check()?;
        self.insert(subject, topic, None, form.message(author, files, now))
    }

    pub fn send_inbound(
        &mut self,
        subject: String,
        recipient: MailRecipient,
        form: MailForm,
        files: Vec<FileId>,
        author: MailAuthor,
        now: i64,
    ) -> Result<MailId, MailError> {
        debug_assert!(author.is_inbound(), "an inbound author starts this mail");
        author.check()?;
        check_subject(&subject)?;
        form.check()?;
        self.insert(
            subject,
            None,
            Some(recipient),
            form.message(author, files, now),
        )
    }

    fn insert(
        &mut self,
        subject: String,
        topic: Option<Topic>,
        recipient: Option<MailRecipient>,
        message: MailMessage,
    ) -> Result<MailId, MailError> {
        let id = MailId::after(self.last_id).ok_or(MailError::Limit)?;
        self.last_id = Some(id);
        if message.waits {
            self.waiting.insert(id);
        }
        self.mails.push(Arc::new(Mail {
            id,
            subject,
            topic,
            recipient,
            unread: !message.author.is_inbound(),
            messages: vec![message],
            archived: false,
            report: false,
        }));
        Ok(id)
    }

    /// Add a message to a mail. An archived mail comes back.
    pub fn reply(
        &mut self,
        id: MailId,
        form: MailForm,
        files: Vec<FileId>,
        author: MailAuthor,
        now: i64,
    ) -> Result<(), MailError> {
        form.check()?;
        author.check()?;
        let index = self.index(id)?;
        if let Some(agent) = author.agent() {
            self.mails[index].check_reply(agent)?;
        }
        let mail = Arc::make_mut(&mut self.mails[index]);
        mail.archived = false;
        mail.unread = !author.is_inbound();
        mail.messages.push(form.message(author, files, now));
        if mail.waits() {
            self.waiting.insert(id);
        }
        Ok(())
    }

    /// The user sees the mail.
    pub fn read(&mut self, id: MailId) -> Result<(), MailError> {
        let index = self.index(id)?;
        Arc::make_mut(&mut self.mails[index]).unread = false;
        Ok(())
    }

    pub fn archive(&mut self, id: MailId, archived: bool) -> Result<(), MailError> {
        let index = self.index(id)?;
        let mail = Arc::make_mut(&mut self.mails[index]);
        mail.archived = archived;
        mail.unread &= !archived;
        Ok(())
    }

    /// Remove a mail with all its messages. The work of a report needs no other report.
    pub fn delete(&mut self, id: MailId) -> Result<Arc<Mail>, MailError> {
        let mail = self.mails.remove(self.index(id)?);
        self.waiting.remove(&id);
        Ok(mail)
    }

    /// This list with the mails of an `old` list that something still needs. `None`: they are all here.
    pub fn with_old(&self, old: &Self, needed: impl Iterator<Item = MailId>) -> Option<Self> {
        let gone = needed.filter(|id| self.get(*id).is_none());
        let gone: BTreeSet<MailId> = gone.filter(|id| old.get(*id).is_some()).collect();
        if gone.is_empty() {
            return None;
        }
        let mut list = self.clone();
        list.mails
            .extend(gone.iter().filter_map(|id| old.get(*id)).cloned());
        list.mails.sort_by_key(|mail| mail.id);
        list.waiting.extend(gone.intersection(&old.waiting));
        Some(list)
    }

    /// The user answered the questions of a mail in another way. The user wrote no message.
    pub fn close_questions(&mut self, id: MailId) {
        if let Ok(index) = self.index(id) {
            let mail = Arc::make_mut(&mut self.mails[index]);
            mail.messages
                .iter_mut()
                .for_each(|message| message.needs_answer = false);
        }
    }

    /// An agent has all messages of the user now.
    pub fn delivered(&mut self, id: MailId) {
        self.waiting.remove(&id);
        if let Ok(index) = self.index(id) {
            let mail = Arc::make_mut(&mut self.mails[index]);
            mail.messages
                .iter_mut()
                .for_each(|message| message.waits = false);
        }
    }

    // Reports.

    pub fn requests(&self) -> &[ReportRequest] {
        &self.requests
    }

    /// The oldest report that an agent must write.
    pub fn request_for(&self, agent: AgentId) -> Option<ReportRequest> {
        let mut requests = self.requests.iter();
        requests.find(|request| request.agent == agent).copied()
    }

    pub fn is_reported(&self, work: &EndedWork) -> bool {
        work.completed
            .iter()
            .all(|todo| self.reported.contains(todo))
    }

    pub fn add_request(&mut self, topic: Topic, agent: AgentId) {
        self.requests.push(ReportRequest {
            topic,
            agent,
            step: RequestStep::Open,
        });
    }

    /// Keep only the requests that `keep` returns. It can change them.
    pub fn update_requests(&mut self, keep: impl Fn(ReportRequest) -> Option<ReportRequest>) {
        let new = self.requests.iter().copied().filter_map(keep);
        self.requests = new.collect();
    }

    pub fn set_step(&mut self, topic: Topic, step: RequestStep) {
        for request in &mut self.requests {
            if request.topic == topic {
                request.step = step;
            }
        }
    }

    /// The work needs no report any more. `mail` has it.
    pub fn end_report(&mut self, work: &EndedWork, mail: Option<MailId>) {
        self.requests.retain(|request| request.topic != work.topic);
        self.reported.extend(&work.completed);
        if let Some(index) = mail.and_then(|mail| self.index(mail).ok()) {
            Arc::make_mut(&mut self.mails[index]).report = true;
        }
    }

    /// The list was damaged, so it can miss the reports that it had. Work that ended gets no new one.
    pub fn skip_reports(&mut self, tickets: &TicketList, todos: &TodoTree) {
        let done = ended_work(tickets, todos).into_iter();
        self.reported.extend(done.flat_map(|work| work.completed));
    }

    /// Forget to-dos that do not exist any more.
    pub fn forget_todos(&mut self, todos: &TodoTree) {
        self.reported.retain(|todo| todos.get(*todo).is_some());
    }

    pub fn has_old_todos(&self, todos: &TodoTree) -> bool {
        self.reported.iter().any(|todo| todos.get(*todo).is_none())
    }
}

/// The mail that belongs to the status of a ticket: the question, the reason or the report.
pub fn mail_of_ticket(ticket: &Ticket, status: TicketStatus, mails: &MailList) -> Option<MailId> {
    match (&ticket.state, status) {
        (TicketState::NeedsYou { mail, .. } | TicketState::Declined { mail, .. }, _) => *mail,
        (_, TicketStatus::Done) => mails.report(Topic::Ticket(ticket.id)).map(|mail| mail.id),
        _ => None,
    }
}

/// One mail as the user interface shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailView {
    pub mail: Arc<Mail>,
    /// The files of each message.
    pub files: Vec<Vec<AttachmentView>>,
}

/// All mails of a floor, the newest message first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailsView {
    pub mails: Vec<MailView>,
}

impl MailsView {
    pub fn new(list: &MailList, printer: &PrinterView) -> Self {
        let view = |mail: &Arc<Mail>| MailView {
            mail: Arc::clone(mail),
            files: mail.messages.iter().map(|m| m.files(printer)).collect(),
        };
        Self {
            mails: list.newest().into_iter().map(view).collect(),
        }
    }

    pub fn get(&self, id: MailId) -> Option<&MailView> {
        self.mails.iter().find(|view| view.mail.id == id)
    }

    pub fn newest(&self) -> Option<&MailView> {
        self.mails.first()
    }

    pub fn unread(&self) -> usize {
        self.mails.iter().filter(|view| view.mail.unread).count()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::printer::FileData;
    use crate::printer::tests::list as files;
    use crate::ticket::{AttachmentData, tests::list as tickets};
    use crate::todo::{TodoChange, TodoFields};
    use std::path::Path;

    fn ada() -> MailAuthor {
        MailAuthor::Agent {
            id: AgentId::FIRST,
            name: "Ada".into(),
        }
    }

    fn id(value: u32) -> MailId {
        MailId::new(value).unwrap()
    }

    fn form(body: &str) -> MailForm {
        MailForm {
            body: body.into(),
            ..MailForm::default()
        }
    }

    fn with_file(body: &str) -> (MailForm, Vec<FileId>) {
        let file = NewAttachment {
            name: "shot.png".into(),
            data: AttachmentData::New(FileData::Bytes(Vec::new())),
        };
        let form = MailForm {
            attach: vec![file],
            needs_answer: true,
            ..form(body)
        };
        (form, vec![FileId::FIRST])
    }

    const TICKET: Topic = Topic::Ticket(TicketId::FIRST);

    pub fn list() -> MailList {
        let mut list = MailList::default();
        let (question, files) = with_file("CSV or PDF?");
        list.send("Which?".into(), Some(TICKET), question, files, ada(), 5)
            .unwrap();
        list.send("News".into(), None, form("Hello"), vec![], ada(), 6)
            .unwrap();
        list
    }

    fn parse(data: &[u8]) -> Result<MailList, String> {
        MailList::parse(data, |file| file == FileId::FIRST)
    }

    #[test]
    fn a_chain_goes_to_the_user_and_back() {
        let mut list = list();
        assert!(list.iter().all(|mail| mail.unread));
        assert_eq!(list.question(TicketId::FIRST).unwrap().id, id(1));
        assert_eq!(list.waiting().count(), 0);
        list.archive(id(1), true).unwrap();
        assert!(!list.get(id(1)).unwrap().unread);
        list.reply(id(1), form("PDF"), vec![], MailAuthor::User, 7)
            .unwrap();
        let mail = list.get(id(1)).unwrap();
        assert!(!mail.archived && !mail.unread && mail.waits());
        assert!(!mail.needs_answer() && list.question(TicketId::FIRST).is_none());
        assert_eq!(mail.agent(), Some((AgentId::FIRST, "Ada")));
        assert_eq!(list.newest()[0].id, id(1), "the latest message is first");
        let loaded = parse(&list.to_json()).unwrap();
        assert_eq!(loaded, list);
        assert_eq!(loaded.waiting().next().unwrap().id, id(1));
        list.delivered(id(1));
        assert_eq!(list.waiting().count(), 0);

        list.archive(id(1), true).unwrap();
        list.reply(id(1), form("Good"), vec![], ada(), 8).unwrap();
        let mail = list.get(id(1)).unwrap();
        assert!(
            mail.unread && !mail.archived,
            "a new message brings it back"
        );
        list.read(id(1)).unwrap();
        assert!(!list.get(id(1)).unwrap().unread);
        assert_eq!(list.read(id(9)), Err(MailError::NotFound));
        // A question before the last message is still open.
        let (question, files) = with_file("And now?");
        list.reply(id(1), question, files, ada(), 9).unwrap();
        list.reply(id(1), form("Also this"), vec![], ada(), 9)
            .unwrap();
        assert!(list.get(id(1)).unwrap().needs_answer());
    }

    #[test]
    fn user_mail_preserves_the_recipient_and_waits_for_delivery() {
        let mut list = MailList::default();
        let recipient = MailRecipient {
            id: AgentId::FIRST,
            name: "Ada".into(),
        };
        let (draft, files) = with_file("");
        let id = list
            .send_inbound("New".into(), recipient, draft, files, MailAuthor::User, 7)
            .unwrap();
        let mail = list.waiting().next().unwrap();
        assert_eq!(mail.id, id);
        assert_eq!(mail.agent(), Some((AgentId::FIRST, "Ada")));
        assert_eq!(mail.last().author, MailAuthor::User);
        assert!(!mail.unread && !mail.needs_answer() && !mail.report && mail.topic.is_none());
        let other = MailAuthor::Agent {
            id: AgentId::new(2).unwrap(),
            name: "Bob".into(),
        };
        assert_eq!(
            list.reply(id, form("No"), vec![], other, 8),
            Err(MailError::WrongRecipient)
        );
        assert_eq!(parse(&list.to_json()).unwrap(), list);
        let mut saved: Value = serde_json::from_slice(&list.to_json()).unwrap();
        saved["mails"][0]
            .as_object_mut()
            .unwrap()
            .remove("recipient");
        assert!(
            parse(saved.to_string().as_bytes())
                .unwrap_err()
                .contains("required for user-started mail")
        );
        list.delivered(id);
        list.reply(id, form("Yes"), vec![], ada(), 8).unwrap();
        assert!(list.get(id).unwrap().unread);
        assert_eq!(list.waiting().count(), 0);
    }

    #[test]
    fn external_senders_keep_the_label_and_use_the_recipient_queue() {
        let mut list = MailList::default();
        let label = MailAuthor::External("CI".into());
        let recipient = MailRecipient {
            id: AgentId::FIRST,
            name: "Ada".into(),
        };
        let id = list
            .send_inbound(
                "Build".into(),
                recipient,
                form("Passed"),
                vec![],
                label.clone(),
                7,
            )
            .unwrap();
        let mail = list.waiting().next().unwrap();
        assert_eq!(mail.id, id);
        assert_eq!(mail.last().author, label);
        assert!(mail.waits() && !mail.unread);
        assert_eq!(parse(&list.to_json()).unwrap(), list);
        let mut invalid: Value = serde_json::from_slice(&list.to_json()).unwrap();
        invalid["mails"][0]["messages"][0]["author"] = json!({"external": "x".repeat(65)});
        assert!(
            parse(invalid.to_string().as_bytes())
                .unwrap_err()
                .contains("Invalid external sender")
        );
    }

    #[test]
    fn a_deleted_mail_leaves_nothing() {
        let mut list = list();
        list.reply(id(2), form("Red"), vec![], MailAuthor::User, 7)
            .unwrap();
        let old = list.clone();
        assert_eq!(list.delete(id(2)).unwrap().id, id(2));
        assert_eq!(list.waiting().count(), 0, "the answer goes too");
        assert_eq!(list.delete(id(2)), Err(MailError::NotFound));
        assert!(list.get(id(1)).is_some() && list.uses(FileId::FIRST));
        list.delete(id(1)).unwrap();
        assert!(list.is_empty() && !list.uses(FileId::FIRST));
        let mut loaded = parse(&list.to_json()).unwrap();
        assert_eq!(loaded, list);
        let next = loaded.send("New".into(), None, form("x"), vec![], ada(), 8);
        assert_eq!(next, Ok(id(3)), "a number is never used again");

        // Something still needs an old mail.
        assert_eq!(loaded.with_old(&old, [id(3), id(9)].into_iter()), None);
        let both = loaded.with_old(&old, [id(2)].into_iter()).unwrap();
        let ids: Vec<MailId> = both.iter().map(|mail| mail.id).collect();
        assert_eq!(ids, [id(2), id(3)]);
        assert_eq!(parse(&both.to_json()).unwrap(), both);
    }

    #[test]
    fn wrong_texts_are_refused() {
        let mut list = MailList::default();
        let mut send =
            |subject: &str, form| list.send(subject.into(), None, form, vec![], ada(), 1);
        for subject in ["", " ", "a\nb", &"a".repeat(257)] {
            assert_eq!(send(subject, form("x")), Err(MailError::Subject));
        }
        assert_eq!(send("a", form(" \n")), Err(MailError::BodyEmpty));
        assert_eq!(send("a", form("\u{1}")), Err(MailError::BodyControl));
        let mut twice = with_file("x").0;
        twice.attach.push(twice.attach[0].clone());
        let name = NameError::Twice("shot.png".into());
        assert_eq!(send("a", twice), Err(MailError::Name(name)));
        let (only_a_file, files) = with_file("");
        assert_eq!(
            list.send("a".into(), None, only_a_file, files, ada(), 1),
            Ok(id(1))
        );
    }

    #[test]
    fn agents_see_the_paths_of_the_files() {
        let mut list = list();
        list.reply(id(1), form("PDF"), vec![], MailAuthor::User, 7)
            .unwrap();
        let folder = Path::new("/state/files");
        let path = folder.join("1-shot.png").display().to_string();
        let printer = PrinterView::new(&files(), &tickets(), &list, folder);
        let (asked, answered) = (time::local_text(5), time::local_text(7));
        let mail = list.get(id(1)).unwrap();
        assert_eq!(
            mail.text(&printer),
            format!(
                "Mail #1 (about ticket #1): Which?\n\nAda (agent #1), {asked}:\nCSV or PDF?\n\
                 Attachment shot.png: {path}\n\nThe user, {answered}:\nPDF\n"
            )
        );
        assert_eq!(
            mail.new_text(&printer),
            format!("Mail #1 (about ticket #1): Which?\n\nThe user, {answered}:\nPDF\n")
        );
        let entry = json!({"id": 1, "subject": "Which?", "ticket_id": 1, "agent_id": 1,
            "agent_name": "Ada", "updated_at": 7, "needs_answer": false});
        assert_eq!(
            list.list_json(Some(TICKET)),
            json!({"mails": [entry.clone()]})
        );
        assert_eq!(list.list_json(None)["mails"].as_array().unwrap().len(), 2);
        let mut full = entry;
        full["messages"] = json!([
            {"from": "agent", "agent_id": 1, "agent_name": "Ada", "at": 5, "body": "CSV or PDF?",
                "needs_answer": true,
                "attachments": [{"name": "shot.png", "file_id": 1, "path": path}]},
            {"from": "user", "at": 7, "body": "PDF"},
        ]);
        assert_eq!(mail.json(&printer), full);
        assert_eq!(printer.get(FileId::FIRST).unwrap().mails, [id(1)]);
        assert_eq!(MailsView::new(&list, &printer).unread(), 1);
    }

    fn todo(todos: &mut TodoTree, parent: Option<TodoId>) -> TodoId {
        let fields = TodoFields {
            title: Some("Work".into()),
            ..TodoFields::default()
        };
        let change = TodoChange::Create {
            fields,
            parent,
            created_by: None,
        };
        todos.apply(change).unwrap().unwrap()
    }

    fn end(todos: &mut TodoTree, id: TodoId) {
        let fields = TodoFields {
            status: Some(TodoStatus::Completed),
            ..TodoFields::default()
        };
        todos.apply(TodoChange::Update { id, fields }).unwrap();
    }

    #[test]
    fn tickets_and_bigger_tasks_need_a_report() {
        let mut todos = TodoTree::default();
        let single = todo(&mut todos, None);
        let of_ticket = todo(&mut todos, None);
        let big = todo(&mut todos, None);
        let one = todo(&mut todos, Some(big));
        let two = todo(&mut todos, Some(big));
        let mut tickets = tickets();
        tickets.give(TicketId::FIRST, AgentId::FIRST, 1).unwrap();
        tickets
            .plan(TicketId::FIRST, AgentId::FIRST, vec![of_ticket], &todos, 1)
            .unwrap();
        for id in [single, one] {
            end(&mut todos, id);
        }
        assert_eq!(ended_work(&tickets, &todos), []);
        end(&mut todos, two);
        end(&mut todos, of_ticket);
        let work = |topic, completed| EndedWork { topic, completed };
        let ended = ended_work(&tickets, &todos);
        let expected = [
            work(TICKET, vec![of_ticket]),
            work(Topic::Todo(big), vec![one, two]),
        ];
        assert_eq!(ended, expected);

        let mut repaired = MailList::default();
        repaired.skip_reports(&tickets, &todos);
        assert!(ended.iter().all(|work| repaired.is_reported(work)));
        let mut list = list();
        assert!(!list.is_reported(&ended[0]));
        list.add_request(TICKET, AgentId::FIRST);
        list.set_step(TICKET, RequestStep::Asked);
        let request = list.request_for(AgentId::FIRST).unwrap();
        assert_eq!((request.topic, request.step), (TICKET, RequestStep::Asked));
        assert_eq!(parse(&list.to_json()).unwrap(), list);
        list.end_report(&ended[0], Some(id(1)));
        assert!(list.is_reported(&ended[0]) && list.requests().is_empty());
        assert_eq!(list.report(TICKET).unwrap().id, id(1));
        list.delete(id(1)).unwrap();
        assert!(list.is_reported(&ended[0]) && list.report(TICKET).is_none());

        todos
            .apply(TodoChange::Delete {
                id: of_ticket,
                recursive: true,
            })
            .unwrap();
        assert!(list.has_old_todos(&todos));
        list.forget_todos(&todos);
        assert!(!list.has_old_todos(&todos));
    }

    #[test]
    fn a_damaged_file_names_the_mail() {
        let good: Value = serde_json::from_slice(&list().to_json()).unwrap();
        for (path, value, error) in [
            ("/version", json!(2), "version: 2 is not supported. Use 3."),
            (
                "/mails/1/id",
                json!(1),
                "mails[1].id (mail #1): the IDs are not in increasing order",
            ),
            (
                "/last_id",
                json!(1),
                "mails[1].id (mail #2): the ID is greater than last_id",
            ),
            (
                "/mails/0/subject",
                json!(""),
                "mails[0].subject (mail #1): Invalid subject",
            ),
            (
                "/mails/0/messages",
                json!([]),
                "mails[0].messages (mail #1): expected a message",
            ),
            (
                "/mails/0/messages/0/attachments/0/file",
                json!(7),
                "mails[0].messages[0].attachments[0] (mail #1): the printer has no file #7",
            ),
            (
                "/mails/0/messages/0/body",
                json!("\u{1}"),
                "mails[0].messages[0].body (mail #1): Invalid body",
            ),
        ] {
            let mut file = good.clone();
            *file.pointer_mut(path).unwrap() = value;
            let found = parse(file.to_string().as_bytes()).unwrap_err();
            assert!(found.starts_with(error), "{path}: {found}");
        }
    }
}
