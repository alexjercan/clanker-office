//! Repair of damaged floor, Whiteboard, mail, ticket, and printer files.
//! It keeps all that is valid and reports each change.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::agent::Desk;
use crate::floor::{FloorFile, VERSION};
use crate::ids::{AgentId, FileId, MailId};
use crate::json;
use crate::mail::{self, MailList};

use crate::printer::{self, FileList};
use crate::ticket::{self, TicketList};
use crate::todo::{self, TodoPriority, TodoTree, check_tag};

const AGENTS: &str = "agents";
const TASKS: &str = todo::key::TASKS;
const TICKETS: &str = "tickets";
const MAILS: &str = "mails";
const FILES: &str = "files";
const VERSION_FIELD: &str = "version";
const ID: &str = "id";
const PARENT: &str = "parent";
const LAST_AGENT: &str = "last_agent";
const LAST_MESSAGE: &str = "last_message";
const LAST_ID: &str = "last_id";
/// The fields of a to-do that can go away without the to-do.
const TODO_LINKS: [&str; 4] = ["parent_id", "assigned_to", "work", "files"];

#[derive(Debug)]
pub struct Repaired {
    pub file: FloorFile,
    /// One line for each change, for the user.
    pub changes: Vec<String>,
}

/// One part of a path such as `agents[2].desk`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Field(String),
    Index(usize),
}

/// Split an error into the steps of its path and its problem.
fn split(error: &str) -> (Vec<Step>, &str) {
    let part_of_path = |c: char| c.is_ascii_alphanumeric() || "_.[]".contains(c);
    let end = error.find(|c| !part_of_path(c)).unwrap_or(error.len());
    let mut steps = Vec::new();
    for part in error[..end].split('.') {
        let mut names = part.split('[');
        if let Some(name) = names.next().filter(|name| !name.is_empty()) {
            steps.push(Step::Field(name.to_owned()));
        }
        let numbers = names.filter_map(|number| number.trim_end_matches(']').parse().ok());
        steps.extend(numbers.map(Step::Index));
    }
    let problem = error.split_once(": ").map_or(error, |(_, problem)| problem);
    (steps, problem)
}

fn find<'a>(value: &'a mut Value, steps: &[Step]) -> Option<&'a mut Value> {
    steps.iter().try_fold(value, |value, step| match step {
        Step::Field(name) => value.get_mut(name),
        Step::Index(index) => value.get_mut(index),
    })
}

/// A value that is always valid for this field of an agent.
fn default_field(state: &Value, agent: usize, field: &str) -> Option<Value> {
    let agents = state.get(AGENTS)?.as_array()?;
    match field {
        "name" => {
            let id = agents.get(agent)?.get(ID)?.as_u64()?;
            Some(json!(format!("Agent {id}")))
        }
        "desk" => {
            let taken: Vec<_> = agents
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != agent)
                .filter_map(|(_, agent)| agent.get("desk")?.as_u64())
                .collect();
            Desk::all()
                .map(|desk| u64::from(desk.get()))
                .find(|desk| !taken.contains(desk))
                .map(Value::from)
        }
        "avatar" => Some(json!(1)),
        "compact_threshold" => Some(json!(0)),
        "collapsed" | "auto_claim_todos" => Some(json!(false)),
        _ => None,
    }
}

/// A value that is always valid for this field of a ticket.
fn default_ticket_field(state: &Value, ticket: usize, field: &str) -> Option<Value> {
    match field {
        "title" => {
            let id = state.get(TICKETS)?.get(ticket)?.get(ID)?.as_u64()?;
            Some(json!(format!("Ticket {id}")))
        }
        "body" => Some(json!("")),
        "source" => Some(json!(ticket::TicketSource::user())),
        "state" => Some(json!({"status": "new"})),
        _ => None,
    }
}

/// A value that is always valid for this field of a mail.
fn default_mail_field(state: &Value, mail: usize, field: &str) -> Option<Value> {
    match field {
        "subject" => {
            let id = state.get(MAILS)?.get(mail)?.get(ID)?.as_u64()?;
            Some(json!(format!("Mail {id}")))
        }
        _ => None,
    }
}

/// Raise a counter of IDs to the greatest ID that is in use.
fn raise(object: &mut Map<String, Value>, field: &str, ids: impl Iterator<Item = u64>) {
    let greatest = ids.filter(|id| *id <= u32::MAX.into()).max();
    let known = object.get(field).and_then(Value::as_u64);
    if greatest > known {
        object.insert(field.to_owned(), json!(greatest));
    }
}

fn ids(list: Option<&Value>) -> Vec<u64> {
    let items = list.and_then(Value::as_array).into_iter().flatten();
    items.filter_map(|item| item.get(ID)?.as_u64()).collect()
}

fn raise_counters(state: &mut Map<String, Value>) {
    let agents = ids(state.get(AGENTS));
    raise(state, LAST_AGENT, agents.into_iter());
    let all = state.get(AGENTS).and_then(Value::as_array);
    let messages: Vec<u64> = all
        .into_iter()
        .flatten()
        .flat_map(|agent| ids(agent.get("messages")))
        .collect();
    raise(state, LAST_MESSAGE, messages.into_iter());
}

/// Change the value at the path so that the error goes away. The result tells what happened.
fn mend(state: &mut Value, error: &str) -> String {
    let (mut steps, problem) = split(error);
    if let [Step::Field(tasks), Step::Index(index), ..] = steps.as_slice()
        && tasks == TASKS
        && let Some(task) = state
            .get_mut(TASKS)
            .and_then(|tasks| tasks.get_mut(*index))
            .and_then(Value::as_object_mut)
    {
        let priority = task.get(todo::key::PRIORITY).and_then(Value::as_str);
        if priority.is_none_or(|value| value.parse::<TodoPriority>().is_err()) {
            task.insert(todo::key::PRIORITY.into(), json!(TodoPriority::default()));
            return format!("Restored priority for tasks[{index}].");
        }
        if let Some(tags) = task.get_mut(todo::key::TAGS).and_then(Value::as_array_mut) {
            let mut seen = HashSet::new();
            let before = tags.len();
            tags.retain(|value| {
                value
                    .as_str()
                    .is_some_and(|tag| check_tag(tag).is_ok() && seen.insert(tag.to_owned()))
            });
            if tags.len() != before {
                return format!("Removed invalid or repeated tags from tasks[{index}].");
            }
        } else {
            task.insert(todo::key::TAGS.into(), json!([]));
            return format!("Restored tags for tasks[{index}].");
        }
    }
    if steps == [Step::Field(AGENTS.to_owned())]
        && let Some(agents) = state.get_mut(AGENTS).and_then(Value::as_array_mut)
    {
        // The only problem of the complete list is a circle.
        for agent in agents.iter_mut().filter_map(Value::as_object_mut) {
            agent.remove(PARENT);
        }
        return "Nobody has a lead now.".to_owned();
    }
    if let [Step::Field(list), .., Step::Index(_)] = steps.as_slice()
        && list == TASKS
        && let Some(link) = TODO_LINKS.iter().find(|link| problem.starts_with(**link))
    {
        steps.push(Step::Field((*link).to_owned()));
    }
    if let [Step::Field(list), Step::Index(index), Step::Field(field)] = steps.as_slice()
        && let Some(value) = match list.as_str() {
            AGENTS => default_field(state, *index, field),
            TICKETS => default_ticket_field(state, *index, field),
            MAILS => default_mail_field(state, *index, field),
            _ => None,
        }
        && let Some(old) = find(state, &steps)
        && *old != value
    {
        *old = value.clone();
        return format!("The new value is {value}.");
    }
    while let Some(last) = steps.pop() {
        match (find(state, &steps), last) {
            (Some(Value::Object(fields)), Step::Field(name)) => {
                if fields.remove(&name).is_some() {
                    return format!("Removed \"{name}\".");
                }
            }
            (Some(Value::Array(items)), Step::Index(index)) if index < items.len() => {
                let item = items.remove(index);
                return match item
                    .get("name")
                    .or(item.get("title"))
                    .or(item.get("subject"))
                {
                    Some(Value::String(name)) => format!("Removed \"{name}\"."),
                    _ => "Removed this entry.".to_owned(),
                };
            }
            _ => {}
        }
    }
    *state = json!({});
    "Nothing in the file is usable.".to_owned()
}

/// Change the file until `parse` takes it. `complete` adds what is always necessary.
fn mend_all<T>(
    data: &[u8],
    changes: &mut Vec<String>,
    empty: &str,
    complete: impl Fn(&mut Map<String, Value>),
    parse: impl Fn(&[u8]) -> Result<T, String>,
) -> T {
    let mut state = json::parse::<Value>(data).unwrap_or_else(|error| {
        changes.push(format!("The file is not valid JSON, {empty}: {error}"));
        json!({})
    });
    if !state.is_object() {
        changes.push(format!("The file has no JSON object, {empty}."));
        state = json!({});
    }
    loop {
        if let Some(fields) = state.as_object_mut() {
            complete(fields);
        }
        match parse(state.to_string().as_bytes()) {
            Ok(value) => return value,
            // Each step removes or replaces something, so this loop ends.
            Err(error) => {
                let change = mend(&mut state, &error);
                // The position is not one of the original file.
                let error = error.split(" at line ").next().unwrap_or_default();
                changes.push(format!("{error}. {change}"));
            }
        }
    }
}

/// Repair the file in memory. `last_agent` is the greatest agent ID with a transcript on the disk:
/// a new agent must not get such an ID.
pub fn repair(data: &[u8], last_agent: Option<AgentId>) -> Repaired {
    let mut changes = Vec::new();
    let complete = |fields: &mut Map<String, Value>| {
        let mut default = |name: &str, value| {
            fields.entry(name).or_insert(value);
        };
        default(VERSION_FIELD, json!(VERSION));
        default(AGENTS, json!([]));
        raise(
            fields,
            LAST_AGENT,
            last_agent.map(|id| id.get().into()).into_iter(),
        );
        raise_counters(fields);
    };
    let empty = "so the floor is empty";
    let file = mend_all(data, &mut changes, empty, complete, FloorFile::parse);
    Repaired { file, changes }
}

/// Repair `todos.json` in memory.
pub fn repair_todos(
    data: &[u8],
    has_agent: impl Fn(AgentId) -> bool,
    has_file: impl Fn(FileId) -> bool,
) -> (TodoTree, Vec<String>) {
    let mut changes = Vec::new();
    let complete = |fields: &mut Map<String, Value>| {
        fields.entry(VERSION_FIELD).or_insert(json!(todo::VERSION));
        fields.entry("collapsed").or_insert(json!(false));
        fields.entry(TASKS).or_insert(json!([]));
        let tasks = ids(fields.get(TASKS));
        raise(fields, LAST_ID, tasks.into_iter());
    };
    let tree = mend_all(
        data,
        &mut changes,
        "so the Whiteboard is empty",
        complete,
        |data| TodoTree::parse(data, &has_agent, &has_file),
    );
    (tree, changes)
}

/// Repair `printer.json` in memory. The second value has one line for each change.
pub fn repair_printer(data: &[u8]) -> (FileList, Vec<String>) {
    let mut changes = Vec::new();
    let complete = |fields: &mut Map<String, Value>| {
        fields
            .entry(VERSION_FIELD)
            .or_insert(json!(printer::VERSION));
        fields.entry(FILES).or_insert(json!([]));
        let used = ids(fields.get(FILES));
        raise(fields, LAST_ID, used.into_iter());
    };
    let empty = "so the printer has no entries";
    let list = mend_all(data, &mut changes, empty, complete, FileList::parse);
    (list, changes)
}

/// Repair `mail.json` in memory. The second value has one line for each change.
/// `is_stored` tells if the printer has a file.
pub fn repair_mail(data: &[u8], is_stored: impl Fn(FileId) -> bool) -> (MailList, Vec<String>) {
    let mut changes = Vec::new();
    let complete = |fields: &mut Map<String, Value>| {
        fields.entry(VERSION_FIELD).or_insert(json!(mail::VERSION));
        fields.entry(MAILS).or_insert(json!([]));
        let used = ids(fields.get(MAILS));
        raise(fields, LAST_ID, used.into_iter());
    };
    let empty = "so there are no mails";
    let parse = |data: &[u8]| MailList::parse(data, &is_stored);
    let list = mend_all(data, &mut changes, empty, complete, parse);
    (list, changes)
}

/// Repair `tickets.json` in memory. The second value has one line for each change.
/// `is_stored` tells if the printer has a file, and `is_mail` if there is a mail.
pub fn repair_tickets(
    data: &[u8],
    is_stored: impl Fn(FileId) -> bool,
    is_mail: impl Fn(MailId) -> bool,
) -> (TicketList, Vec<String>) {
    let mut changes = Vec::new();
    let complete = |fields: &mut Map<String, Value>| {
        fields
            .entry(VERSION_FIELD)
            .or_insert(json!(ticket::VERSION));
        fields.entry(TICKETS).or_insert(json!([]));
        let used = ids(fields.get(TICKETS));
        raise(fields, LAST_ID, used.into_iter());
    };
    let empty = "so there are no tickets";
    let parse = |data: &[u8]| TicketList::parse(data, &is_stored, &is_mail);
    let list = mend_all(data, &mut changes, empty, complete, parse);
    (list, changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::floor::tests::agent;
    use crate::ids::TodoId;
    use crate::todo::{TodoRecord, TodoStatus};

    fn file() -> FloorFile {
        let mut second = agent(2);
        second.parent = AgentId::new(1);
        FloorFile {
            selected: AgentId::new(2),
            last_agent: AgentId::new(2),
            agents: vec![agent(1), second],
            ..FloorFile::default()
        }
    }

    fn tasks() -> crate::todo::TodoFile {
        let task = |id| TodoRecord {
            id: TodoId::new(id).unwrap(),
            title: format!("Task {id}"),
            status: TodoStatus::Pending,
            priority: TodoPriority::default(),
            tags: Vec::new(),
            parent_id: (id > 1).then_some(TodoId::FIRST),
            assigned_to: AgentId::new(id),
            description: String::new(),
            created_by: None,
            collapsed: false,
            work: None,
            files: Vec::new(),
            history: Vec::new(),
        };
        crate::todo::TodoFile {
            last_id: TodoId::new(2),
            tasks: vec![task(1), task(2)],
            ..Default::default()
        }
    }

    fn repaired_tasks(change: impl FnOnce(&mut Value)) -> (TodoTree, Vec<String>) {
        let mut state = serde_json::to_value(tasks()).unwrap();
        change(&mut state);
        repair_todos(state.to_string().as_bytes(), |id| id.get() <= 2, |_| false)
    }

    fn repaired(change: impl FnOnce(&mut Value)) -> Repaired {
        let mut state = serde_json::to_value(file()).unwrap();
        change(&mut state);
        repair(state.to_string().as_bytes(), None)
    }

    #[test]
    fn a_valid_file_stays_the_same() {
        let same = repaired(|_| {});
        assert_eq!((same.file, same.changes), (file(), vec![]));
    }

    #[test]
    fn damaged_todo_metadata_keeps_the_tasks() {
        let (tree, changes) = repaired_tasks(|state| {
            let tasks = state["tasks"].as_array_mut().unwrap();
            let first = tasks[0].as_object_mut().unwrap();
            first.remove("priority");
            first.insert("tags".into(), json!(["backlog", "Bad", "backlog", 2]));
            tasks[1]["priority"] = json!("invalid");
            tasks[1]["tags"] = Value::Null;
        });
        assert_eq!(tree.save().tasks.len(), 2);
        assert_eq!(tree.save().tasks[0].priority, TodoPriority::Normal);
        assert_eq!(tree.save().tasks[0].tags, ["backlog"]);
        assert_eq!(tree.save().tasks[1], tasks().tasks[1]);
        assert_eq!(changes.len(), 4);
    }

    #[test]
    fn small_damage_keeps_the_agents() {
        let cases: [(&str, Value, &str); 6] = [
            (
                "/agents/1/desk",
                json!(9),
                "agents[1].desk: 9 is not from 1 to 8. The new value is 2.",
            ),
            ("/agents/1/desk", json!(1), "The new value is 2."),
            ("/agents/1/name", json!(""), "The new value is \"Agent 2\"."),
            ("/agents/1/parent", json!(7), "Removed \"parent\"."),
            ("/agents/0/parent", json!(2), "Nobody has a lead now."),
            ("/selected", json!(5), "Removed \"selected\"."),
        ];
        for (path, value, change) in cases {
            let result = repaired(|state| {
                state["agents"][0]["parent"] = json!(null);
                *state.pointer_mut(path).unwrap() = value;
            });
            assert_eq!(result.file.agents.len(), 2, "{path}");
            assert_eq!(result.changes.len(), 1, "{path}: {:?}", result.changes);
            assert!(result.changes[0].ends_with(change), "{:?}", result.changes);
        }
    }

    #[test]
    fn repaired_todos_keep_known_attachments_and_clear_an_unknown_assignee() {
        let mut data = serde_json::to_value(tasks()).unwrap();
        data["tasks"][1]["files"] =
            json!([{"name": "one.txt", "file": 1}, {"name": "two.txt", "file": 2}]);
        data["tasks"][1]["assigned_to"] = json!(7);
        let (tree, changes) = repair_todos(
            data.to_string().as_bytes(),
            |id| id.get() <= 2,
            |id| id == FileId::FIRST,
        );
        let record = &tree.get(TodoId::new(2).unwrap()).unwrap().record;
        assert_eq!(record.assigned_to, None);
        assert_eq!(record.files.len(), 1);
        assert_eq!(record.files[0].file, FileId::FIRST);
        assert_eq!(record.files[0].name, "one.txt");
        assert_eq!(changes.len(), 2);
    }

    #[test]
    fn damaged_work_does_not_remove_its_todo() {
        let commit = "a".repeat(40);
        let work = |branch: &str, state: &str| json!({"state": state, "branch": branch, "target": "main", "base": commit});
        let cases = [
            work("main", "in_progress"),
            work("todo-1", "lost"),
            work("todo-1", "approved"),
            json!(4),
        ];
        for case in cases {
            let (tree, changes) = repaired_tasks(|state| state["tasks"][0]["work"] = case.clone());
            assert_eq!(tree.len(), 2, "{case}");
            assert!(tree.save().tasks[0].work.is_none(), "{case}");
            let last = changes.last().unwrap();
            assert!(last.ends_with("Removed \"work\"."), "{case}: {last}");
        }
    }

    #[test]
    fn each_lost_part_is_reported() {
        let result = repaired(|state| state["agents"][0]["config"] = json!("x"));
        assert_eq!(result.file.agents.len(), 1);
        assert_eq!(result.file.agents[0].parent, None);
        assert_eq!(result.file.last_agent, AgentId::new(2));
        assert_eq!(result.changes.len(), 3, "{:?}", result.changes);
        assert!(result.changes[1].ends_with("Removed \"Agent 1\"."));
        let (tree, changes) = repaired_tasks(|state| state["tasks"][0]["title"] = json!(""));
        assert_eq!(tree.len(), 1);
        assert_eq!(changes.len(), 2, "{changes:?}");
    }

    #[test]
    fn a_file_without_json_gives_an_empty_floor() {
        for data in ["", "{\"version\":1,", "[]", "{}"] {
            let result = repair(data.as_bytes(), AgentId::new(3));
            assert!(result.file.agents.is_empty());
            assert_eq!(result.file.last_agent, AgentId::new(3));
            assert_eq!(result.changes.is_empty(), data == "{}", "{data}");
        }
    }

    #[test]
    fn damaged_tickets_keep_their_text() {
        let list = crate::ticket::tests::list();
        let is_stored = |file| file == FileId::FIRST;
        let cases: [(&str, Value, usize, &str); 10] = [
            (
                "/tickets/1/attachments/0/file",
                json!(7),
                2,
                "Removed \"shot.png\".",
            ),
            (
                "/tickets/1/attachments/0/file",
                json!("a"),
                2,
                "Removed \"shot.png\".",
            ),
            (
                "/tickets/1/history/0/status",
                json!("lost"),
                2,
                "Removed this entry.",
            ),
            (
                "/tickets/0/title",
                json!(""),
                2,
                "The new value is \"Ticket 1\".",
            ),
            (
                "/tickets/0/state",
                json!({"status": "x"}),
                2,
                "The new value is {\"status\":\"new\"}.",
            ),
            ("/tickets/1/source/url", json!(4), 2, "Removed \"url\"."),
            ("/tickets/1/created_at", json!("x"), 1, "Removed \"Two\"."),
            ("/tickets/1/id", json!(1), 1, "Removed \"Two\"."),
            ("/handler", json!("boss"), 2, "Removed \"handler\"."),
            ("/tickets", json!(4), 0, "Removed \"tickets\"."),
        ];
        for (path, value, left, change) in cases {
            let mut file: Value = serde_json::from_slice(&list.to_json()).unwrap();
            *file.pointer_mut(path).unwrap() = value;
            let (repaired, changes) =
                repair_tickets(file.to_string().as_bytes(), is_stored, |_| true);
            assert_eq!(repaired.len(), left, "{path}: {changes:?}");
            assert!(changes.last().unwrap().ends_with(change), "{changes:?}");
        }
        let (same, changes) = repair_tickets(&list.to_json(), is_stored, |_| true);
        assert_eq!((same, changes), (list, vec![]));
        let (empty, changes) = repair_tickets(b"[", is_stored, |_| true);
        assert!(empty.is_empty() && changes[0].contains("so there are no tickets"));
    }
    #[test]
    fn damaged_mails_keep_the_other_ones() {
        let list = crate::mail::tests::list();
        let good: Value = serde_json::from_slice(&list.to_json()).unwrap();
        for (path, value, left, change) in [
            ("/mails/0/subject", json!(4), 2, "The new value is"),
            (
                "/mails/0/messages/0/attachments/0/file",
                json!(9),
                2,
                "Removed \"shot.png\".",
            ),
            ("/mails/0/messages", json!([]), 1, "Removed \"Which?\"."),
            ("/mails/1/id", json!(1), 1, "Removed \"News\"."),
            ("/mails", json!(4), 0, "Removed \"mails\"."),
            ("/reported", json!("x"), 2, "Removed \"reported\"."),
        ] {
            let mut file = good.clone();
            *file.pointer_mut(path).unwrap() = value;
            let stored = |file| file == FileId::FIRST;
            let (repaired, changes) = repair_mail(file.to_string().as_bytes(), stored);
            assert_eq!(repaired.len(), left, "{path}: {changes:?}");
            let has = |line: &String| line.contains(change);
            assert!(changes.iter().any(has), "{path}: {changes:?}");
        }
        let (same, changes) = repair_mail(&list.to_json(), |_| true);
        assert_eq!((same, changes.len()), (list, 0));
    }

    #[test]
    fn a_damaged_printer_keeps_the_other_entries() {
        let list = crate::printer::tests::list();
        let mut file: Value = serde_json::from_slice(&list.to_json()).unwrap();
        file["files"][0]["hash"] = json!("x");
        file["last_id"] = json!(1);
        let (repaired, changes) = repair_printer(file.to_string().as_bytes());
        assert_eq!(repaired.len(), 1);
        assert!(
            changes[0].ends_with("Removed \"hash\".")
                && changes[1].ends_with("Removed \"shot.png\"."),
            "{changes:?}"
        );
        assert_eq!(repaired.next_id(None).unwrap().get(), 3);
        assert_eq!(repair_printer(&list.to_json()), (list, vec![]));
    }
}
