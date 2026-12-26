//! The text and the cards of an open tool call.

use office_core::agent::DESK_COUNT;
use office_core::ids::{AgentId, FileId, JobId};
use office_core::todo::{TodoStatus, key as todo};
use office_core::transcript::{ToolCall, ToolReport, ToolState};
use office_machines::builtin;
use office_mcp::tools;

use serde_json::Value;

use super::display::{self, Display, EXIT_PREFIX, field, text_field};
use super::{Icon, Reader, Tool, base_name, first_line, job_name, key as call_key, shell_command};

mod key {
    pub const CONTENT: &str = "content";
    pub const TEXT: &str = "text";
    pub const STRUCTURED: &str = "structuredContent";
    pub const STATE: &str = "state";
    pub const EXIT_CODE: &str = "exit_code";
    pub const ERROR: &str = "error";
    pub const OUTPUT: &str = "output";
    pub const JOBS: &str = "jobs";
    pub const AGENT_ID: &str = "agent_id";
    pub const SELF: &str = "self_id";
    pub const HARNESS: &str = "harness";
    pub const MODEL: &str = "model_id";
}

/// The to-dos of one list.
const LIST_LIMIT: usize = 40;
/// The levels of a value.
const DEPTH_LIMIT: usize = 8;
const PROMPT: &str = "$ ";
const EXIT_DETAIL: &str = "Exit code ";
const ACTIVE: &str = "active";

/// A state in a small box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pill {
    pub text: String,
    /// It gives the color.
    pub state: ToolState,
}

/// One line of a structured result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Agent {
        id: Option<AgentId>,
        parent: Option<AgentId>,
        /// The agent that made the call.
        is_self: bool,
        name: String,
        /// The harness and the model.
        detail: String,
        pill: Pill,
    },
    Job {
        id: i64,
        command: String,
        pill: Pill,
    },
    File {
        name: String,
        path: String,
        /// The copy in the printer. An old record has none.
        stored: Option<FileId>,
    },
}

/// What an open card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    pub display: Display,
    /// The text is Markdown. If not, it is literal.
    pub markdown: bool,
    /// The bytes of the command at the start of the text.
    pub command: usize,
    /// The bar above the text.
    pub title: String,
    pub fact: String,
    pub items: Vec<Item>,
    pub text: String,
}

pub fn integer(value: &Value) -> i64 {
    let text = || value.as_str()?.parse().ok();
    value.as_i64().or_else(text).unwrap_or_default()
}

fn number(value: Option<&Value>, key: &str) -> i64 {
    field(value, key).map_or(0, integer)
}

fn agent_id(value: Option<&Value>, key: &str) -> Option<AgentId> {
    AgentId::new(number(value, key).try_into().ok()?)
}

/// A simple value without the quotes of JSON.
pub fn plain(value: &Value) -> String {
    match value {
        Value::Null => "none".into(),
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

/// The result of an MCP tool. The harnesses wrap the same object in different ways.
fn unwrap(value: &Value, depth: usize) -> Option<Value> {
    if depth > DEPTH_LIMIT {
        return None;
    }
    match value {
        Value::String(text) => serde_json::from_str(text).ok().filter(Value::is_object),
        Value::Array(values) => unwrap(values.first()?, depth + 1),
        value => {
            let structured = field(Some(value), key::STRUCTURED).filter(|value| value.is_object());
            if structured.is_some() {
                return structured.cloned();
            }
            let inner = value.get(key::CONTENT).or_else(|| value.get(key::TEXT))?;
            unwrap(inner, depth + 1)
        }
    }
}

pub fn result(report: &ToolReport) -> Option<Value> {
    let find = |part: &Option<Value>| unwrap(part.as_ref()?, 0);
    find(&report.output).or_else(|| find(&report.extra))
}

/// Write a value as lines of "name: value", not as JSON.
fn add_value(out: &mut String, name: Option<&str>, value: &Value, depth: usize) {
    const ITEM: &str = "-";
    let indent = "  ".repeat(depth);
    if depth > DEPTH_LIMIT {
        out.push_str("...\n");
        return;
    }
    match value {
        Value::Object(fields) => {
            if let Some(name) = name {
                out.push_str(&format!("{indent}{name}:\n"));
            }
            for (field, value) in fields {
                add_value(out, Some(field), value, depth + usize::from(name.is_some()));
            }
        }
        Value::Array(values) => {
            if let Some(name) = name {
                let empty = if values.is_empty() { " none" } else { "" };
                out.push_str(&format!("{indent}{name}:{empty}\n"));
            }
            for (i, value) in values.iter().enumerate() {
                if value.is_object() || value.is_array() {
                    if i > 0 {
                        out.push('\n');
                    }
                    add_value(out, None, value, depth + 1);
                } else {
                    add_value(out, Some(ITEM), value, depth + 1);
                }
            }
        }
        value => {
            let text = plain(value);
            let line = match name {
                None => text,
                Some(ITEM) => format!("{ITEM} {text}"),
                Some(name) if text.contains('\n') => format!("{name}:\n{text}"),
                Some(name) => format!("{name}: {text}"),
            };
            out.push_str(&format!("{indent}{line}\n"));
        }
    }
}

/// The color of the status of a to-do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Run,
    Error,
    Plain,
}

/// The color of a status in the text of a body. There it is a run of code. `None` for other code.
pub fn status_mark(code: &str) -> Option<Mark> {
    let mut all = TodoStatus::ALL.into_iter();
    let status = all.find(|status| status.label().to_uppercase() == code)?;
    Some(match status {
        TodoStatus::Completed => Mark::Ok,
        TodoStatus::InProgress => Mark::Run,
        TodoStatus::Blocked => Mark::Error,
        TodoStatus::Pending | TodoStatus::Cancelled => Mark::Plain,
    })
}

fn status_text(task: Option<&Value>) -> String {
    let status = text_field(task, todo::STATUS).and_then(|status| status.parse().ok());
    status.map_or_else(String::new, |status: TodoStatus| {
        format!("`{}` ", status.label().to_uppercase())
    })
}

/// The names of the agents that are still here.
pub type Names<'a> = &'a dyn Fn(AgentId) -> Option<String>;

fn assignee(task: Option<&Value>, names: Names) -> String {
    match agent_id(task, todo::ASSIGNED) {
        Some(agent) => names(agent).unwrap_or_else(|| format!("Agent #{agent}")),
        None => "Unassigned".into(),
    }
}

/// The status, the number and the title, the assignee, the action, and the description.
fn add_ticket(out: &mut String, call: &ToolCall, task: Option<&Value>, names: Names) {
    out.push_str(&status_text(task));
    let id = number(task, todo::ID);
    if id != 0 {
        out.push_str(&format!("**#{id}** "));
    }
    let title = text_field(task, todo::TITLE);
    if let Some(title) = title {
        out.push_str(&format!("**{title}**"));
    }
    out.push_str("\n\n");
    // A deleted to-do has only a number.
    if title.is_some() {
        out.push_str(&format!("- Assignee: {}\n", assignee(task, names)));
    }
    let parent = number(task, todo::PARENT);
    if parent != 0 {
        out.push_str(&format!("- Subtask of: #{parent}\n"));
    }
    if !call.preview.is_empty() {
        out.push_str(&format!("- Action: {}\n", call.preview));
    }
    if let Some(text) = text_field(task, todo::DESCRIPTION).filter(|text| !text.is_empty()) {
        out.push_str(&format!("\n{text}\n"));
    }
}

fn add_tickets(out: &mut String, tasks: &[Value], names: Names) {
    if tasks.is_empty() {
        out.push_str("The whiteboard has no to-dos here.\n");
    }
    for task in tasks.iter().take(LIST_LIMIT).map(Some) {
        let (id, title) = (number(task, todo::ID), text_field(task, todo::TITLE));
        out.push_str(&format!(
            "- {}**#{id}** {} ({})\n",
            status_text(task),
            title.unwrap_or_default(),
            assignee(task, names)
        ));
    }
    if tasks.len() > LIST_LIMIT {
        out.push_str(&format!("\nand {} more\n", tasks.len() - LIST_LIMIT));
    }
}

impl Body {
    fn todo(&mut self, call: &ToolCall, tool: &Tool, result: Option<&Value>, names: Names) {
        let title = match tool.name.as_str() {
            builtin::TODO_CREATE => "NEW TO-DO",
            builtin::TODO_LIST => "TO-DOS",
            builtin::TODO_CLAIM => "CLAIMED TO-DO",
            builtin::TODO_UPDATE => "UPDATED TO-DO",
            builtin::TODO_DELETE => "DELETED TO-DO",
            _ => "TO-DO",
        };
        self.title = format!("WHITEBOARD \u{b7} {title}");
        self.markdown = true;
        if let Some(tasks) = field(result, todo::TASKS).and_then(Value::as_array) {
            let progress = field(result, todo::PROGRESS);
            let count = |key| number(progress, key);
            self.fact = format!("{}/{} done", count(todo::COMPLETED), count(todo::TOTAL));
            add_tickets(&mut self.text, tasks, names);
            return;
        }
        // Without a result, the call is active or it failed. Then the input has the facts.
        let input = call
            .report
            .as_deref()
            .and_then(|report| report.input.as_ref());
        let task = result.or(input);
        let id = number(task, todo::ID);
        if id != 0 {
            self.fact = format!("#{id}");
        }
        add_ticket(&mut self.text, call, task, names);
    }

    fn command(&mut self, command: &str) {
        self.command = PROMPT.len() + command.len();
        self.text.push_str(&format!("{PROMPT}{command}\n"));
    }

    fn agents(&mut self, result: Option<&Value>, agents: &[Value]) {
        let own = agent_id(result, key::SELF);
        self.title = format!("OFFICE DIRECTORY \u{b7} {}", tools::LIST_AGENTS);
        self.fact = format!("{} / {DESK_COUNT} DESKS", agents.len());
        for agent in agents.iter().map(Some) {
            let text = |key| text_field(agent, key).unwrap_or_default();
            let id = agent_id(agent, key::AGENT_ID);
            let state = text(key::STATE);
            // "waiting_for_user" is too long for a pill.
            let word = state.split('_').next().unwrap_or(state);
            self.items.push(Item::Agent {
                id,
                parent: agent_id(agent, todo::PARENT),
                is_self: id.is_some() && id == own,
                name: text(call_key::NAME).to_owned(),
                detail: format!("{} / {}", text(key::HARNESS), text(key::MODEL)),
                pill: Pill {
                    text: word.to_uppercase(),
                    state: if state == ACTIVE {
                        ToolState::Running
                    } else {
                        ToolState::Unfinished
                    },
                },
            });
        }
    }

    /// `command` is the full command. Some results have only the name of the program.
    fn job(&mut self, job: Option<&Value>, command: Option<&str>) {
        let command = command.or_else(|| text_field(job, call_key::COMMAND));
        let pill = match field(job, key::EXIT_CODE) {
            Some(code) => exit_pill(integer(code)),
            None => state_pill(text_field(job, key::STATE).unwrap_or_default()),
        };
        self.items.push(Item::Job {
            id: number(job, call_key::JOB),
            command: first_line(command.unwrap_or_default()).to_owned(),
            pill,
        });
    }

    /// Returns false if there is no result with jobs.
    fn rack(&mut self, tool: &Tool, result: Option<&Value>) -> bool {
        if let Some(jobs) = field(result, key::JOBS).and_then(Value::as_array) {
            let end = if jobs.len() == 1 { "" } else { "s" };
            self.title = "BACKGROUND JOBS".into();
            self.fact = format!("{} job{end}", jobs.len());
            if jobs.is_empty() {
                self.text
                    .push_str("The server rack has no jobs of this agent.\n");
            }
            for job in jobs {
                self.job(Some(job), None);
            }
            return true;
        }
        let id = number(result, call_key::JOB);
        if id == 0 || field(result, key::STATE).is_none() {
            return false;
        }
        self.title = format!("SERVER RACK \u{b7} JOB #{id}");
        let is_start = tool.name == builtin::BACKGROUND_START;
        self.job(result, is_start.then_some(tool.note.as_str()));
        if let Some(error) = text_field(result, key::ERROR) {
            self.text.push_str(&format!("{error}\n"));
        }
        if tool.name == builtin::BACKGROUND_OUTPUT {
            let output = text_field(result, key::OUTPUT).filter(|text| !text.is_empty());
            self.text.push_str(output.unwrap_or("No output.\n"));
        }
        true
    }

    fn mcp(&mut self, tool: &Tool, input: Option<&Value>, result: Option<&Value>) {
        let agents = field(result, call_key::AGENTS).and_then(Value::as_array);
        if let Some(agents) = agents.filter(|_| tool.icon == Icon::Directory) {
            self.agents(result, agents);
            return;
        }
        if tool.icon == Icon::ServerRack && self.rack(tool, result) {
            return;
        }
        self.title = format!("{} \u{b7} {}", tool.label, tool.name);
        if let Some(state) = text_field(result, key::STATE) {
            self.fact = first_line(state).to_owned();
        }
        if tool.name == builtin::BACKGROUND_START {
            self.command(&tool.note);
        } else if let Some(input) =
            input.filter(|input| input.as_object().is_some_and(|fields| !fields.is_empty()))
        {
            add_value(&mut self.text, None, input, 0);
            self.text.push('\n');
        }
        if let Some(result) = result {
            add_value(&mut self.text, None, result, 0);
        }
    }

    /// The bar for a call that is not a tool of the office.
    fn name(&mut self, tool: &Tool, state: ToolState) {
        let meta = &self.display.meta;
        match tool.reader {
            Reader::Shell => {
                self.title = "SHELL OUTPUT".into();
                if state == ToolState::Done {
                    self.fact = format!("{EXIT_PREFIX}0");
                } else if let Some(rest) = meta.strip_prefix(EXIT_PREFIX) {
                    let code = rest.split(' ').next().unwrap_or(rest);
                    self.fact = format!("{EXIT_PREFIX}{code}");
                }
            }
            Reader::Read => {
                self.title = "FILE INSPECTOR".into();
                self.fact.clone_from(meta);
            }
            Reader::Edit | Reader::Write => {
                let kind = if self.display.diff.is_patch {
                    "DIFF"
                } else {
                    "FILE"
                };
                self.title = format!("{kind} \u{b7} {}", tool.target);
            }
            Reader::Search => {
                self.title = "SEARCH RESULTS".into();
                self.fact.clone_from(meta);
            }
            Reader::Generic => self.title.clone_from(&tool.name),
            Reader::Mcp | Reader::Todo => {}
        }
        if let Some(counts) = self.display.diff.counts() {
            self.fact = counts;
        }
    }
}

fn exit_pill(code: i64) -> Pill {
    Pill {
        text: format!("EXIT {code}"),
        state: if code == 0 {
            ToolState::Done
        } else {
            ToolState::Failed
        },
    }
}

fn state_pill(state: &str) -> Pill {
    let (text, state) = match state {
        "running" => ("RUN".into(), ToolState::Running),
        "cancelled" => ("CANCELLED".into(), ToolState::Unfinished),
        "timed_out" | "terminated" | "failed" => {
            (state.replace('_', " ").to_uppercase(), ToolState::Failed)
        }
        state => (state.replace('_', " ").to_uppercase(), ToolState::Running),
    };
    Pill { text, state }
}

/// What an open call shows.
pub fn body(call: &ToolCall, tool: &Tool, names: Names) -> Body {
    let mut body = Body::default();
    let report = call.report.as_deref();
    let failed = call.state == ToolState::Failed;
    let mut answer = None;
    match tool.reader {
        Reader::Todo => {
            answer = report.and_then(result);
            body.todo(call, tool, answer.as_ref(), names);
        }
        Reader::Mcp => {
            answer = report.and_then(result);
            let input = report.and_then(|report| report.input.as_ref());
            body.mcp(tool, input, answer.as_ref());
        }
        Reader::Shell => {
            let command = report.and_then(shell_command).unwrap_or(&tool.target);
            body.command(command);
        }
        _ => {}
    }
    // The text of a result that is not an object is an error or plain output.
    let has_text = report.is_some_and(|report| report.output.is_some() || report.extra.is_some());
    body.display = if answer.is_none() && has_text {
        if body.markdown {
            body.text.push_str("\n---\n\n");
        }
        display::read(report, tool.reader, failed, &mut body.text)
    } else {
        display::timing(report)
    };
    body.name(tool, call.state);
    body
}

impl Body {
    /// A finished job.
    pub fn of_job(job: Option<JobId>, title: &str, detail: &str, state: ToolState) -> Self {
        let mut body = Self {
            title: "SERVER RACK \u{b7} FINISHED JOB".into(),
            ..Self::default()
        };
        let Some(job) = job else {
            body.text = detail.to_owned();
            return body;
        };
        let code = detail
            .strip_prefix(EXIT_DETAIL)
            .and_then(|code| code.parse().ok());
        let pill = code.map_or_else(
            || {
                let text = match state {
                    ToolState::Unfinished => "CANCELLED",
                    ToolState::Failed => "FAILED",
                    ToolState::Done | ToolState::Running => "DONE",
                };
                let text = text.into();
                Pill { text, state }
            },
            exit_pill,
        );
        body.items.push(Item::Job {
            id: job.get().into(),
            command: job_name(title).to_owned(),
            pill,
        });
        body
    }
}

pub fn file_item(path: &str, stored: Option<FileId>) -> Item {
    Item::File {
        name: base_name(path).to_owned(),
        path: path.to_owned(),
        stored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::harness::Harness;
    use serde_json::json;

    fn call(name: &str, input: Value, output: Value) -> ToolCall {
        let mut report = ToolReport::new(Harness::Claude);
        report.input = (!input.is_null()).then_some(input);
        report.output = (!output.is_null()).then_some(output);
        ToolCall {
            report: Some(Box::new(report)),
            ..ToolCall::new(name, ToolState::Done)
        }
    }

    fn open(call: &ToolCall) -> Body {
        let names = |id: AgentId| (id.get() == 2).then(|| "Ada".to_owned());
        body(call, &Tool::of_call(call), &names)
    }

    fn blocks(value: Value) -> Value {
        json!([{"type": "text", "text": value.to_string()}])
    }

    #[test]
    fn a_shell_starts_with_its_command() {
        let shell = open(&call("Bash", json!({"command": "make"}), json!("done")));
        assert_eq!((shell.text.as_str(), shell.command), ("$ make\ndone", 6));
        assert_eq!(
            (shell.title.as_str(), shell.fact.as_str()),
            ("SHELL OUTPUT", "exit 0")
        );
        let mut failed = call("Bash", json!({"command": "make"}), json!("no"));
        failed.state = ToolState::Failed;
        failed.report.as_mut().unwrap().extra = Some(json!({"exitCode": 2, "stdout": ""}));
        failed.report.as_mut().unwrap().elapsed_ms = Some(10);
        assert_eq!(open(&failed).fact, "exit 2");
    }

    #[test]
    fn a_ticket_is_markdown() {
        let task = json!({"id": 3, "title": "Fix", "status": "in_progress", "assigned_to": 2,
            "description": "All of it"});
        let mut create = call(
            "mcp__clanker__todo_create",
            json!({"title": "Fix"}),
            blocks(task),
        );
        create.preview = "Create to-do: Fix".into();
        let ticket = open(&create);
        assert!(ticket.markdown);
        assert_eq!(
            (ticket.title.as_str(), ticket.fact.as_str()),
            ("WHITEBOARD \u{b7} NEW TO-DO", "#3")
        );
        assert_eq!(
            ticket.text,
            "`IN PROGRESS` **#3** **Fix**\n\n- Assignee: Ada\n- Action: Create to-do: Fix\n\nAll of it\n"
        );
        assert_eq!(status_mark("IN PROGRESS"), Some(Mark::Run));
        assert_eq!(status_mark("CODE"), None);
        // A failed call has only its input and an error.
        create.report.as_mut().unwrap().output = Some(json!("Unknown to-do"));
        assert!(open(&create).text.ends_with("\n---\n\nUnknown to-do"));
    }

    #[test]
    fn a_list_of_todos_has_its_progress() {
        let list = json!({"tasks": [{"id": 1, "title": "A", "status": "pending", "assigned_to": 9}],
            "progress": {"completed": 0, "total": 1}});
        let body = open(&call("todo_list", json!({}), blocks(list)));
        assert_eq!(body.fact, "0/1 done");
        assert_eq!(body.text, "- `PENDING` **#1** A (Agent #9)\n");
        let many = vec![json!({"id": 1, "title": "A"}); 42];
        let body = open(&call(
            "todo_list",
            json!({}),
            blocks(json!({"tasks": many})),
        ));
        assert!(body.text.ends_with("\nand 2 more\n"));
    }

    #[test]
    fn the_directory_has_one_card_for_each_agent() {
        let result = json!({"self_id": 1, "agents": [
            {"agent_id": 1, "name": "Mark", "state": "active", "harness": "Pi", "model_id": "m"},
            {"agent_id": 2, "name": "Ada", "state": "waiting_for_user", "parent_id": 1},
        ]});
        let body = open(&call(
            "list_agents",
            json!({}),
            json!({"structuredContent": result}),
        ));
        assert_eq!(body.title, "OFFICE DIRECTORY \u{b7} list_agents");
        assert_eq!(body.fact, "2 / 8 DESKS");
        let Item::Agent {
            is_self,
            detail,
            pill,
            ..
        } = &body.items[0]
        else {
            panic!("{body:?}");
        };
        assert!(*is_self);
        assert_eq!((detail.as_str(), pill.text.as_str()), ("Pi / m", "ACTIVE"));
        let Item::Agent { parent, pill, .. } = &body.items[1] else {
            panic!("{body:?}");
        };
        assert_eq!((*parent, pill.text.as_str()), (AgentId::new(1), "WAITING"));
    }

    #[test]
    fn jobs_have_their_exit_code() {
        let result = blocks(json!({"job_id": 1, "state": "running", "command": "sh"}));
        let input = json!({"argv": ["sh", "-c", "exit 3"]});
        let start = open(&call("clanker_background_start", input, result));
        let job = |command: &str, text: &str, state| Item::Job {
            id: 1,
            command: command.into(),
            pill: Pill {
                text: text.into(),
                state,
            },
        };
        assert_eq!(
            start.items,
            [job("sh -c exit 3", "RUN", ToolState::Running)]
        );
        assert_eq!(start.title, "SERVER RACK \u{b7} JOB #1");
        let result =
            blocks(json!({"job_id": 1, "state": "exited", "command": "sh", "exit_code": 3}));
        let output = open(&call(
            "clanker_background_output",
            json!({"job_id": 1}),
            result,
        ));
        assert_eq!(output.items, [job("sh", "EXIT 3", ToolState::Failed)]);
        assert_eq!(output.text, "No output.\n");
        let title = "Background job #1: sh";
        let end = Body::of_job(JobId::new(1), title, "Exit code 3", ToolState::Failed);
        assert_eq!(end.items, [job("sh", "EXIT 3", ToolState::Failed)]);
        let end = Body::of_job(JobId::new(1), title, "Cancelled", ToolState::Unfinished);
        assert_eq!(end.items, [job("sh", "CANCELLED", ToolState::Unfinished)]);
        let list = open(&call(
            "background_list",
            json!({}),
            blocks(json!({"jobs": []})),
        ));
        assert_eq!(list.fact, "0 jobs");
    }

    #[test]
    fn other_tools_show_names_and_values() {
        let result = blocks(json!({"state": "queued", "list": [1, {"a": null}], "none": []}));
        let input = json!({"agent_id": 2, "message": "a\nb"});
        let body = open(&call("mcp__clanker__send_message", input, result));
        assert_eq!(
            (body.title.as_str(), body.fact.as_str()),
            ("MCP \u{b7} send_message", "queued")
        );
        let expected =
            "agent_id: 2\nmessage:\na\nb\n\nstate: queued\nlist:\n  - 1\n\n  a: none\nnone: none\n";
        assert_eq!(body.text, expected);
    }
}
