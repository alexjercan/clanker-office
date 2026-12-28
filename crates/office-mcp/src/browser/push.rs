//! Authenticated submissions from external tools.

use std::path::{Path, PathBuf};

use office_core::ids::{AgentId, FileId, MailId, TodoId};
use office_core::mail::{MailAuthor, MailForm};
use office_core::printer::{FileData, NewFile, is_safe_name};
use office_core::text::is_source_label;
use office_core::ticket::{GAME_SOURCE, TicketForm, TicketOrigin, TicketSource};
use office_core::todo::{TodoChange, TodoFields, TodoFilter, TodoPriority, TodoStatus};
use serde::Deserialize;
use serde_json::{Value, json};

use super::bridge::{ERROR_INVALID, ReviewHost, office_name};
use super::comment::{decode_file, line};
use super::files::Files;

pub(super) const TICKET: &str = "ticket.create";
pub(super) const TODO: &str = "todo.create";
pub(super) const FILE: &str = "printer.add";
const TODO_LIST: &str = "todo.list";
const TODO_UPDATE: &str = "todo.update";
const TODO_DELETE: &str = "todo.delete";
const MAIL_LIST: &str = "mail.list";
const MAIL_SEND: &str = "mail.send";
const MAIL_REPLY: &str = "mail.reply";

pub(super) fn is_action(kind: &str) -> bool {
    matches!(
        kind,
        TODO_LIST | TODO_UPDATE | TODO_DELETE | MAIL_LIST | MAIL_SEND | MAIL_REPLY
    )
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Recipient {
    Id(AgentId),
    Name(String),
}

pub enum Action {
    TodoList(TodoFilter),
    TodoChange(TodoChange, TodoFiles),
    MailList,
    MailSend {
        to: Recipient,
        subject: String,
        form: MailForm,
        author: MailAuthor,
    },
    MailReply {
        id: MailId,
        form: MailForm,
        author: MailAuthor,
    },
}

#[derive(Default, Deserialize)]
pub struct TodoFiles {
    pub file_ids: Option<Vec<FileId>>,
    pub paths: Option<Vec<PathBuf>>,
}

impl TodoFiles {
    pub fn supplied(&self) -> bool {
        self.file_ids.is_some() || self.paths.is_some()
    }
}

#[derive(Deserialize)]
struct ChangeFields {
    title: Option<String>,
    description: Option<String>,
    priority: Option<TodoPriority>,
    tags: Option<Vec<String>>,
    #[serde(flatten)]
    files: TodoFiles,
    status: Option<TodoStatus>,
}

fn read_action(kind: &str, message: &Value) -> Option<Action> {
    let parse_id = || TodoId::deserialize(&message["id"]).ok();
    Some(match kind {
        TODO_LIST => Action::TodoList(TodoFilter {
            status: Option::<TodoStatus>::deserialize(&message["status"]).ok()?,
            priority: Option::<TodoPriority>::deserialize(&message["priority"]).ok()?,
            tag: Option::<String>::deserialize(&message["tag"]).ok()?,
            ..TodoFilter::default()
        }),
        TODO_UPDATE => {
            let change = ChangeFields::deserialize(message).ok()?;
            let assigned_to = message
                .get("assigned_to")
                .map(Option::<AgentId>::deserialize)
                .transpose()
                .ok()?;
            let fields = TodoFields {
                title: change.title,
                description: change.description,
                priority: change.priority,
                status: change.status,
                tags: change.tags,
                assigned_to,
                ..TodoFields::default()
            };
            Action::TodoChange(
                TodoChange::Update {
                    id: parse_id()?,
                    fields,
                },
                change.files,
            )
        }
        TODO_DELETE => {
            let recursive = match message.get("recursive") {
                Some(value) => value.as_bool()?,
                None => false,
            };
            Action::TodoChange(
                TodoChange::Delete {
                    id: parse_id()?,
                    recursive,
                },
                TodoFiles::default(),
            )
        }
        MAIL_LIST => Action::MailList,
        MAIL_SEND | MAIL_REPLY => {
            let author = match message.get("from") {
                None => MailAuthor::User,
                Some(value) => MailAuthor::External(
                    value
                        .as_str()
                        .filter(|label| is_source_label(label))?
                        .to_owned(),
                ),
            };
            let form = MailForm {
                body: message["body"].as_str()?.to_owned(),
                ..MailForm::default()
            };
            if kind == MAIL_SEND {
                Action::MailSend {
                    to: Recipient::deserialize(&message["to"]).ok()?,
                    subject: message["subject"].as_str()?.to_owned(),
                    form,
                    author,
                }
            } else {
                Action::MailReply {
                    id: MailId::deserialize(&message["id"]).ok()?,
                    form,
                    author,
                }
            }
        }
        _ => return None,
    })
}

pub(super) fn accept_action(
    host: &dyn ReviewHost,
    kind: &str,
    nonce: Option<&str>,
    message: &Value,
) -> Value {
    let mut response = json!({"type": "status"});
    if let Some(nonce) = nonce {
        response["nonce"] = json!(nonce);
    }
    let parsed = line(message, "path", 4096).zip(read_action(kind, message));
    let Some((path, action)) = parsed else {
        response["status"] = json!("failed");
        response["error"] = json!(ERROR_INVALID);
        return response;
    };
    let path = Path::new(path);
    let Some(floor) = host.floors().into_iter().find(|floor| floor.path == path) else {
        response["status"] = json!("closed");
        return response;
    };
    let created = matches!(action, Action::MailSend { .. });
    match host.action(floor.id, action) {
        Ok(fields) => {
            if let Some(result) = fields.as_object() {
                for (name, value) in result {
                    response[name] = value.clone();
                }
            }
            response["status"] = json!(if created { "created" } else { "ok" });
            response["office"] = json!(office_name(&floor.path));
        }
        Err(error) => {
            response["status"] = json!("failed");
            response["error"] = json!(error);
        }
    }
    response
}

pub(super) struct Push {
    pub nonce: String,
    path: String,
    item: Item,
}

enum Item {
    Ticket(TicketForm, TicketSource, Files),
    Todo(TodoFields, Option<TodoId>, TodoFiles),
    File(NewFile, String, bool),
}

#[derive(Deserialize)]
struct Task {
    title: String,
    description: Option<String>,
    priority: Option<TodoPriority>,
    tags: Option<Vec<String>>,
    #[serde(flatten)]
    files: TodoFiles,
    parent_id: Option<TodoId>,
}

impl Push {
    pub fn read(kind: &str, nonce: &str, message: &Value) -> Result<Self, String> {
        Self::fields(kind, nonce, message).ok_or_else(|| ERROR_INVALID.to_owned())
    }

    fn fields(kind: &str, nonce: &str, message: &Value) -> Option<Self> {
        let path = line(message, "path", 4096)?.to_owned();
        let label = || {
            message["source"]
                .as_str()
                .filter(|label| is_source_label(label))
        };
        let item = match kind {
            TICKET => {
                let read_line = |key| match message.get(key) {
                    None => Some(None),
                    Some(_) => Some(Some(line(message, key, 4096)?.to_owned())),
                };
                let fields: Vec<(String, String)> = match message.get("fields") {
                    None => Vec::new(),
                    Some(values) => Deserialize::deserialize(values).ok()?,
                };
                let source = TicketSource {
                    nonce: Some(nonce.to_owned()),
                    source: label()?.to_owned(),
                    url: read_line("url")?,
                    fields,
                };
                source.check().ok()?;
                let form = TicketForm {
                    title: message["title"].as_str()?.to_owned(),
                    body: message["body"].as_str()?.to_owned(),
                    ..TicketForm::default()
                };
                let files = match message.get("files") {
                    Some(value) => Files::read(value)?,
                    None => Files::default(),
                };
                Item::Ticket(form, source, files)
            }
            TODO => {
                let task = Task::deserialize(message).ok()?;
                let fields = TodoFields {
                    title: Some(task.title),
                    description: task.description,
                    priority: task.priority,
                    tags: task.tags,
                    ..TodoFields::default()
                };
                Item::Todo(fields, task.parent_id, task.files)
            }
            FILE => {
                let name = message["name"].as_str().filter(|name| is_safe_name(name))?;
                let data = decode_file(message["data"].as_str()?)?;
                let label = label()?;
                let keep = match message.get("keep") {
                    Some(value) => value.as_bool()?,
                    None => false,
                };
                Item::File(
                    NewFile {
                        name: name.to_owned(),
                        data: FileData::Bytes(data),
                    },
                    label.to_owned(),
                    keep,
                )
            }
            _ => return None,
        };
        Some(Self {
            nonce: nonce.to_owned(),
            path,
            item,
        })
    }

    pub fn add(&mut self, message: &Value) -> Result<(), String> {
        let Item::Ticket(form, _, files) = &mut self.item else {
            return Err(ERROR_INVALID.to_owned());
        };
        form.attach.push(files.add_external(message)?);
        Ok(())
    }

    pub fn is_complete(&self) -> bool {
        match &self.item {
            Item::Ticket(_, _, files) => files.is_complete(),
            _ => true,
        }
    }

    pub fn accept(self, host: &dyn ReviewHost) -> Value {
        let mut response = json!({"type": "status", "nonce": self.nonce});
        let path = Path::new(&self.path);
        let Some(floor) = host.floors().into_iter().find(|floor| floor.path == path) else {
            response["status"] = json!("closed");
            return response;
        };
        let (key, result) = match self.item {
            Item::Ticket(form, source, _) => {
                let origin = if source.source == GAME_SOURCE {
                    TicketOrigin::Game
                } else {
                    TicketOrigin::External
                };
                (
                    "ticket",
                    host.create_ticket(floor.id, form, source, origin)
                        .map(|id| id.get()),
                )
            }
            Item::Todo(fields, parent, files) => (
                "todo",
                host.push_todo(floor.id, self.nonce, fields, parent, files)
                    .map(|id| id.get()),
            ),
            Item::File(file, source, keep) => (
                "file",
                host.push_file(floor.id, self.nonce, file, source, keep)
                    .map(|id| id.get()),
            ),
        };
        match result {
            Ok(id) => {
                response["status"] = json!("created");
                response[key] = json!(id);
                response["office"] = json!(office_name(&floor.path));
            }
            Err(error) => {
                response["status"] = json!("failed");
                response["error"] = json!(error);
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_headers_and_ordered_attachments_are_validated() {
        let header = json!({
            "path": "/work/project", "source": "Example", "title": "Ticket", "body": "Body",
            "files": ["log.txt", "payload.png"],
        });
        let mut push = Push::read(TICKET, "nonce", &header).unwrap();
        assert!(!push.is_complete());
        push.add(&json!({"name": "log.txt", "data": "YQ=="}))
            .unwrap();
        // Generic push accepts opaque file bytes, including names with .png.
        push.add(&json!({"name": "payload.png", "data": "Yg=="}))
            .unwrap();
        assert!(push.is_complete());
        let mut push = Push::read(TICKET, "nonce", &header).unwrap();
        assert!(
            push.add(&json!({"name": "payload.png", "data": "Yg=="}))
                .is_err()
        );

        for (key, value) in [
            ("source", json!("x".repeat(65))),
            ("url", json!(5)),
            ("files", json!(["../log.txt"])),
            ("files", json!(["log.txt", "log.txt"])),
            (
                "files",
                json!((0..9).map(|id| format!("{id}.txt")).collect::<Vec<_>>()),
            ),
        ] {
            let mut invalid = header.clone();
            invalid[key] = value;
            assert!(Push::read(TICKET, "nonce", &invalid).is_err(), "{key}");
        }
        let invalid = json!({"path": "/work/project", "title": "Task", "priority": "top"});
        assert!(Push::read(TODO, "nonce", &invalid).is_err());
        let invalid = json!({"path": "/work/project", "name": "../x", "data": "YQ=="});
        assert!(Push::read(FILE, "nonce", &invalid).is_err());
    }
}
