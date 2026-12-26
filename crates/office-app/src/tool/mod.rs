//! The words and the text that the computer shows for the tool calls of an agent.

mod body;
mod diff;
mod display;

use office_core::ids::JobId;
use office_core::mail::key as mail;
use office_core::transcript::{INITIAL_PROMPT_APPLIED, ToolCall, ToolReport, ToolState};
use office_core::work::key as work;
use office_engine::tool_names;
use office_harnesses::protocol::MCP_NAME;
use office_machines::builtin;
use office_mcp::tools;
use serde_json::Value;

pub use body::{Body, Item, Mark, Pill, body, file_item, status_mark};
pub use diff::{Line, line_kind};
pub use display::{Display, timing};

use display::{field, text_field};

const MCP_PREFIX: &str = "mcp__";
const MCP_SEPARATOR: &str = "__";
/// The names that start with these are from an MCP server.
const MCP_STARTS: [&str; 2] = ["mcp_", "MCP "];
const JOB_PREFIX: &str = "background_";
const TICKET_PREFIX: &str = "ticket_";
const MAIL_PREFIX: &str = "mail_";
const WORK_PREFIX: &str = "work_";
/// The name of the record of a finished job.
pub const FINISHED_JOB: &str = "Background job";

mod key {
    pub const COMMAND: &str = "command";
    pub const AGY_COMMAND: &str = "CommandLine";
    pub const ACTIONS: &str = "commandActions";
    pub const ARGV: &str = "argv";
    pub const PATHS: &str = "paths";
    pub const PATH: &str = "path";
    pub const JOB: &str = "job_id";
    pub const ID: &str = "id";
    pub const AGENTS: &str = "agents";
    pub const NAME: &str = "name";
}

/// The keys that the harnesses use for the file of a call.
const FILE_KEYS: [&str; 4] = ["file_path", "filePath", key::PATH, "Path"];

/// The frames of `tool_icons.png`, in the order of `gen_assets.py`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Icon {
    Read,
    Write,
    Terminal,
    Search,
    Whiteboard,
    ServerRack,
    Printer,
    Network,
    #[default]
    Gear,
    Memo,
    Aside,
    Directory,
}

/// How to read the record of a call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reader {
    #[default]
    Generic,
    Read,
    Edit,
    Shell,
    Search,
    Write,
    Mcp,
    Todo,
}

impl Reader {
    /// The first word of the name tells the kind of work.
    fn of(name: &str) -> Self {
        const WORDS: [(&str, Reader); 20] = [
            ("read", Reader::Read),
            ("view", Reader::Read),
            ("viewing", Reader::Read),
            ("open", Reader::Read),
            ("edit", Reader::Edit),
            ("apply", Reader::Edit),
            ("patch", Reader::Edit),
            ("multiedit", Reader::Edit),
            ("replace", Reader::Edit),
            ("bash", Reader::Shell),
            ("shell", Reader::Shell),
            ("terminal", Reader::Shell),
            ("execute", Reader::Shell),
            ("run", Reader::Shell),
            ("search", Reader::Search),
            ("grep", Reader::Search),
            ("glob", Reader::Search),
            ("find", Reader::Search),
            ("write", Reader::Write),
            ("create", Reader::Write),
        ];
        if tool_names::is_todo(name) {
            return Self::Todo;
        }
        if tool_names::is_clanker(name) || MCP_STARTS.iter().any(|start| name.starts_with(start)) {
            return Self::Mcp;
        }
        let last = name.rsplit('.').next().unwrap_or(name);
        let word = last.split([' ', '_', '-', ':']).next().unwrap_or(last);
        let known = WORDS
            .iter()
            .find(|(known, _)| word.eq_ignore_ascii_case(known));
        known.map_or(Self::Generic, |(_, reader)| *reader)
    }

    const fn icon(self) -> Icon {
        match self {
            Self::Generic => Icon::Gear,
            Self::Read => Icon::Read,
            Self::Edit | Self::Write => Icon::Write,
            Self::Shell => Icon::Terminal,
            Self::Search => Icon::Search,
            Self::Mcp => Icon::Network,
            Self::Todo => Icon::Whiteboard,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Generic => "TOOL",
            Self::Read => "READ",
            Self::Edit => "EDIT",
            Self::Shell => "EXEC",
            Self::Search => "SEARCH",
            Self::Write => "WRITE",
            Self::Mcp => "MCP",
            Self::Todo => "WHITEBOARD",
        }
    }
}

/// The row of a call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    pub icon: Icon,
    pub reader: Reader,
    /// The kind of work, such as "READ".
    pub label: &'static str,
    /// Without the prefix of the harness.
    pub name: String,
    /// The file, the command, or the tool.
    pub target: String,
    /// More about the target.
    pub note: String,
}

fn first_line(text: &str) -> &str {
    text.split(['\n', '\r']).next().unwrap_or_default()
}

pub fn base_name(path: &str) -> &str {
    let name = path.rsplit(std::path::is_separator).next();
    name.filter(|name| !name.is_empty()).unwrap_or(path)
}

/// The names of files in one line. The call and the record of the same files get the same text.
pub fn file_names<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<&str> = paths.into_iter().map(base_name).collect();
    first_line(&names.join(", ")).to_owned()
}

fn strings<'a>(value: Option<&'a Value>, key: &str) -> impl Iterator<Item = &'a str> {
    let values = field(value, key).and_then(Value::as_array);
    values.into_iter().flatten().filter_map(Value::as_str)
}

/// Each harness adds its own prefix to an MCP tool. Another server stays visible as "server/tool".
fn short_name(name: &str) -> String {
    let name = first_line(name);
    let name = name.strip_prefix(MCP_PREFIX).unwrap_or(name);
    if tool_names::is_clanker(name) {
        let rest = name.split_once(MCP_NAME).map_or(name, |(_, rest)| rest);
        return rest
            .trim_start_matches(['_', '-', '.', '/', ':', ' '])
            .to_owned();
    }
    name.replacen(MCP_SEPARATOR, "/", 1)
}

/// The file of a call, and the number of files. A patch can change more files.
fn file(report: &ToolReport) -> Option<(&str, usize)> {
    let parts = [&report.input, &report.output, &report.extra];
    parts.into_iter().flatten().find_map(|part| {
        let (first, count) = match part.as_array() {
            Some(parts) => (parts.first()?, parts.len()),
            None => (part, 1),
        };
        let path = |key: &&str| text_field(Some(first), key).filter(|path| !path.is_empty());
        Some((FILE_KEYS.iter().find_map(path)?, count))
    })
}

fn input_command(report: &ToolReport) -> Option<&str> {
    [key::COMMAND, key::AGY_COMMAND]
        .into_iter()
        .find_map(|key| text_field(report.input.as_ref(), key).filter(|text| !text.is_empty()))
}

fn shell_command(report: &ToolReport) -> Option<&str> {
    let extra = report.extra.as_ref();
    let action = || match field(extra, key::ACTIONS)?.as_array()?.as_slice() {
        [action] => text_field(Some(action), key::COMMAND),
        _ => None,
    };
    input_command(report)
        .or_else(action)
        .or_else(|| text_field(extra, key::COMMAND))
}

impl Tool {
    fn new(reader: Reader, name: &str) -> Self {
        Self {
            icon: reader.icon(),
            reader,
            label: reader.label(),
            name: name.to_owned(),
            target: String::new(),
            note: String::new(),
        }
    }

    pub fn of_call(call: &ToolCall) -> Self {
        let mut reader = Reader::of(&call.name);
        let report = call.report.as_deref();
        let command = report.and_then(shell_command);
        // Copilot uses a description of the command as the name.
        if reader == Reader::Generic && command.is_some() {
            reader = Reader::Shell;
        }
        let mut tool = Self::new(reader, &short_name(&call.name));
        tool.target = first_line(&call.preview).to_owned();
        match reader {
            Reader::Read | Reader::Edit | Reader::Write => {
                if let Some((path, count)) = report.and_then(file) {
                    let path = first_line(path);
                    let name = base_name(path);
                    tool.note = if count > 1 {
                        format!("and {} more", count - 1)
                    } else {
                        path[..path.len() - name.len()].to_owned()
                    };
                    tool.target = name.to_owned();
                }
            }
            Reader::Shell => {
                // The preview has no path of a shell before the command, but it can be shorter.
                let known = report.and_then(input_command).is_some();
                if let Some(command) = command.filter(|_| known || tool.target.is_empty()) {
                    tool.target = first_line(command.trim_start()).to_owned();
                }
            }
            Reader::Mcp => tool.describe_mcp(&call.name, report),
            Reader::Generic => {
                tool.note = std::mem::replace(&mut tool.target, tool.name.clone());
            }
            Reader::Search | Reader::Todo => {}
        }
        if tool.target.is_empty() {
            tool.target.clone_from(&tool.name);
        }
        tool
    }

    /// The report of a finished job.
    pub fn of_job(job: Option<JobId>, title: &str) -> Self {
        let mut tool = Self::new(Reader::Mcp, FINISHED_JOB).with(Icon::ServerRack, "SERVER RACK");
        let name = job_name(title);
        tool.target = match job {
            Some(job) => format!("Job #{job}: {name}"),
            None => format!("Job {name}"),
        };
        tool
    }

    /// The files that an agent printed.
    pub fn of_files(paths: &[String]) -> Self {
        let mut tool = Self::new(Reader::Mcp, "").with(Icon::Printer, "PRINTER");
        let end = if paths.len() == 1 { "" } else { "s" };
        tool.name = format!("{} file{end}", paths.len());
        tool.target = file_names(paths.iter().map(String::as_str));
        tool
    }

    pub fn of_side_question(command: &str, question: &str) -> Self {
        let mut tool = Self::new(Reader::Generic, command).with(Icon::Aside, "ASIDE");
        tool.target = question.replace(['\n', '\r'], " ");
        tool
    }

    fn with(mut self, icon: Icon, label: &'static str) -> Self {
        self.icon = icon;
        self.label = label;
        self
    }

    /// The call in one line of words, without a report.
    pub fn sentence(&self) -> String {
        let (target, note) = (self.target.as_str(), self.note.as_str());
        let words = match self.reader {
            Reader::Read => ["Read", target, ""],
            Reader::Edit => ["Change", target, ""],
            Reader::Write => ["Write", target, ""],
            Reader::Search => ["Search for", target, ""],
            Reader::Shell => ["Run", target, ""],
            // The engine made a title from the arguments.
            Reader::Todo => [target, "", ""],
            Reader::Mcp | Reader::Generic => [target, note, ""],
        };
        let words = words.into_iter().filter(|word| !word.is_empty());
        words.collect::<Vec<_>>().join(" ")
    }

    fn describe_mcp(&mut self, full_name: &str, report: Option<&ToolReport>) {
        let input = report.and_then(|report| report.input.as_ref());
        let is_ours = tool_names::is_clanker(full_name);
        let place = |tool: &mut Self, icon, label| (tool.icon, tool.label) = (icon, label);
        match self.name.as_str() {
            name if is_ours && name.starts_with(JOB_PREFIX) => {
                place(self, Icon::ServerRack, "SERVER RACK");
                self.describe_job(input);
            }
            builtin::ATTACH_FILES | builtin::PREVIEW_FILE => {
                place(self, Icon::Printer, "PRINTER");
                self.target = match text_field(input, key::PATH) {
                    Some(path) => base_name(first_line(path)).to_owned(),
                    None => file_names(strings(input, key::PATHS)),
                };
            }
            builtin::PRINTER_LIST => {
                place(self, Icon::Printer, "PRINTER");
                self.target = "List the files".into();
            }
            builtin::PRINTER_GET => {
                place(self, Icon::Printer, "PRINTER");
                let id = field(input, key::ID).map_or(0, body::integer);
                self.target = format!("Read file #{id}");
            }
            tools::LIST_AGENTS => {
                place(self, Icon::Directory, "DIRECTORY");
                self.target = "Look up the employees".into();
                let result = report.and_then(body::result);
                let agents = field(result.as_ref(), key::AGENTS).and_then(Value::as_array);
                if let Some(agents) = agents {
                    let end = if agents.len() == 1 { "" } else { "s" };
                    self.target = format!("{} employee{end}", agents.len());
                    let name = |agent| text_field(Some(agent), key::NAME).unwrap_or_default();
                    let names: Vec<&str> = agents.iter().map(name).collect();
                    self.note = first_line(&names.join(", ")).to_owned();
                }
            }
            name if is_ours && name.starts_with(TICKET_PREFIX) => {
                let id = field(input, key::ID).map_or(0, body::integer);
                self.target = match name {
                    builtin::TICKET_GET => format!("Read ticket #{id}"),
                    builtin::TICKET_PLAN => format!("Plan ticket #{id}"),
                    builtin::TICKET_DECLINE => format!("Decline ticket #{id}"),
                    _ => "List the tickets".into(),
                };
                place(self, Icon::Memo, "TICKETS");
            }
            name if is_ours && name.starts_with(WORK_PREFIX) => {
                let id = field(input, work::TODO).map_or(0, body::integer);
                self.target = match name {
                    builtin::WORK_START => format!("Start the work on #{id}"),
                    builtin::WORK_UPDATE => format!("Update the work on #{id}"),
                    builtin::WORK_SUBMIT => format!("Hand in the work on #{id}"),
                    builtin::WORK_REPLY => format!("Answer a comment on #{id}"),
                    builtin::WORK_COMMENT => format!("Comment on the work on #{id}"),
                    builtin::WORK_SEND_BACK => format!("Send back the work on #{id}"),
                    builtin::WORK_APPROVE => format!("Approve the work on #{id}"),
                    _ => format!("Read the work on #{id}"),
                };
                let text = [work::FILE, work::SUMMARY, work::TEXT]
                    .iter()
                    .find_map(|key| text_field(input, key));
                self.note = first_line(text.unwrap_or_default()).to_owned();
                place(self, Icon::Whiteboard, "WHITEBOARD");
            }
            name if is_ours && name.starts_with(MAIL_PREFIX) => {
                let id = field(input, mail::ID).map_or(0, body::integer);
                self.target = match name {
                    builtin::MAIL_SEND => {
                        let subject = text_field(input, mail::SUBJECT).unwrap_or_default();
                        self.note = first_line(subject).to_owned();
                        "Write a mail".into()
                    }
                    builtin::MAIL_REPLY => format!("Write in mail #{id}"),
                    builtin::MAIL_GET => format!("Read mail #{id}"),
                    _ => "List the mails".into(),
                };
                place(self, Icon::Memo, "MAIL");
            }
            _ => {
                self.target.clone_from(&self.name);
                self.note = argument(input).unwrap_or_default();
            }
        }
    }

    fn describe_job(&mut self, input: Option<&Value>) {
        let id = field(input, key::JOB).map_or(0, body::integer);
        self.target = match self.name.as_str() {
            builtin::BACKGROUND_START => {
                let words: Vec<&str> = strings(input, key::ARGV).collect();
                self.note = first_line(&words.join(" ")).to_owned();
                "Start a job".into()
            }
            builtin::BACKGROUND_OUTPUT => format!("Read job #{id}"),
            builtin::BACKGROUND_STOP => format!("Stop job #{id}"),
            builtin::BACKGROUND_DELETE => format!("Delete job #{id}"),
            _ => "List the jobs".into(),
        };
    }
}

/// The title of a finished job is "Background job #1: name".
fn job_name(title: &str) -> &str {
    let title = first_line(title);
    title.split_once(": ").map_or(title, |(_, name)| name)
}

/// The first simple argument of a call tells most about it.
fn argument(input: Option<&Value>) -> Option<String> {
    let is_simple = |value: &Value| !value.is_object() && !value.is_array() && !value.is_null();
    let (key, value) = input?
        .as_object()?
        .iter()
        .find(|(_, value)| is_simple(value))?;
    Some(format!("{key}: {}", first_line(&body::plain(value))))
}

/// A call that tells the user nothing, such as the read of the skills. A failed call is never noise.
pub fn is_noise(tool: &Tool, state: ToolState) -> bool {
    let is_skills = tool.reader == Reader::Mcp && tool.name == tools::LIST_SKILLS;
    state != ToolState::Failed && (is_skills || tool.name == INITIAL_PROMPT_APPLIED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::harness::Harness;
    use serde_json::json;

    fn call(name: &str, preview: &str, input: Value) -> ToolCall {
        let mut report = ToolReport::new(Harness::Claude);
        report.input = (!input.is_null()).then_some(input);
        ToolCall {
            preview: preview.into(),
            report: Some(Box::new(report)),
            ..ToolCall::new(name, ToolState::Done)
        }
    }

    fn row(call: &ToolCall) -> (&'static str, String, String) {
        let tool = Tool::of_call(call);
        (tool.label, tool.target, tool.note)
    }

    #[test]
    fn the_first_word_tells_the_kind() {
        for (name, reader) in [
            ("Read", Reader::Read),
            ("functions.exec_command", Reader::Generic),
            ("functions.shell_command", Reader::Shell),
            ("run_command", Reader::Shell),
            ("MultiEdit", Reader::Edit),
            ("Viewing a file", Reader::Read),
            ("mcp__clanker__todo_get", Reader::Todo),
            ("mcp__other__todo_get", Reader::Mcp),
            ("clanker-radar_scan", Reader::Mcp),
            ("list_agents", Reader::Mcp),
            ("readme", Reader::Generic),
        ] {
            assert_eq!(Reader::of(name), reader, "{name}");
        }
    }

    #[test]
    fn names_have_no_prefix_of_the_harness() {
        for (name, short) in [
            ("mcp__clanker__list_agents", "list_agents"),
            ("clanker-send_message", "send_message"),
            ("MCP clanker: list_agents", "list_agents"),
            ("mcp__radar__scan__now", "radar/scan__now"),
            ("Bash", "Bash"),
        ] {
            assert_eq!(short_name(name), short);
        }
    }

    #[test]
    fn a_row_has_the_target_and_a_note() {
        let read = call("Read", "", json!({"file_path": "/work/src/main.rs"}));
        assert_eq!(row(&read), ("READ", "main.rs".into(), "/work/src/".into()));
        let mut patch = call("apply_patch", "", Value::Null);
        patch.report.as_mut().unwrap().extra = Some(json!([{"path": "a/b.c"}, {"path": "d"}]));
        assert_eq!(row(&patch), ("EDIT", "b.c".into(), "and 1 more".into()));
        let shell = call("Bash", "make", json!({"command": "  make all\nmake test"}));
        assert_eq!(row(&shell), ("EXEC", "make all".into(), "".into()));
        let copilot = call("Build the project", "", json!({"command": "make"}));
        assert_eq!(row(&copilot).0, "EXEC");
        let other = call("Think", "deeply", Value::Null);
        assert_eq!(row(&other), ("TOOL", "Think".into(), "deeply".into()));
        let mcp = call("mcp__radar__scan", "", json!({"list": [1], "range": 5}));
        assert_eq!(row(&mcp), ("MCP", "radar/scan".into(), "range: 5".into()));
    }

    #[test]
    fn office_tools_have_their_place() {
        let start = call(
            "mcp__clanker__background_start",
            "",
            json!({"argv": ["sh", "-c", "exit 3"]}),
        );
        let expected = ("SERVER RACK", "Start a job".into(), "sh -c exit 3".into());
        assert_eq!(row(&start), expected);
        let plan = call(
            "mcp__clanker__ticket_plan",
            "",
            json!({"id": 4, "todos": [7]}),
        );
        assert_eq!(row(&plan), ("TICKETS", "Plan ticket #4".into(), "".into()));
        let input = json!({"subject": "Which format?", "body": "CSV?"});
        let send = call("mcp__clanker__mail_send", "", input);
        let expected = ("MAIL", "Write a mail".into(), "Which format?".into());
        assert_eq!(row(&send), expected);
        let read = call("clanker_mail_get", "", json!({"id": 3}));
        assert_eq!(row(&read), ("MAIL", "Read mail #3".into(), "".into()));
        let submit = call(
            "mcp__clanker__work_submit",
            "",
            json!({"todo_id": 4, "summary": "All done.\nCheck it."}),
        );
        let expected = (
            "WHITEBOARD",
            "Hand in the work on #4".into(),
            "All done.".into(),
        );
        assert_eq!(row(&submit), expected);
        for (call, words) in [
            (&start, "Start a job sh -c exit 3"),
            (&plan, "Plan ticket #4"),
            (&call("Grep", "fn main", Value::Null), "Search for fn main"),
            (
                &call(
                    "mcp__clanker__todo_create",
                    "Create to-do: Fix",
                    Value::Null,
                ),
                "Create to-do: Fix",
            ),
        ] {
            assert_eq!(Tool::of_call(call).sentence(), words);
        }
        let stop = call("clanker_background_stop", "", json!({"job_id": 4}));
        assert_eq!(row(&stop).1, "Stop job #4");
        let print = call("attach_files", "", json!({"paths": ["/a/b.png", "c.txt"]}));
        assert_eq!(row(&print), ("PRINTER", "b.png, c.txt".into(), "".into()));
        let get = call("clanker_printer_get", "", json!({"id": 3}));
        assert_eq!(row(&get), ("PRINTER", "Read file #3".into(), "".into()));
        let files = ["/a/b.png".to_owned(), "c.txt".to_owned()];
        assert_eq!(Tool::of_files(&files).target, row(&print).1);
        let mut list = call("list_agents", "", Value::Null);
        assert_eq!(row(&list).1, "Look up the employees");
        let text = json!({"agents": [{"name": "Ada"}, {"name": "Bob"}]}).to_string();
        list.report.as_mut().unwrap().output = Some(json!([{"type": "text", "text": text}]));
        let expected = ("DIRECTORY", "2 employees".into(), "Ada, Bob".into());
        assert_eq!(row(&list), expected);
        let job = Tool::of_job(JobId::new(2), "Background job #2: make");
        assert_eq!(job.target, "Job #2: make");
    }

    #[test]
    fn a_failed_call_is_never_noise() {
        let skills = Tool::of_call(&call("mcp__clanker__list_skills", "", Value::Null));
        assert!(is_noise(&skills, ToolState::Done) && !is_noise(&skills, ToolState::Failed));
        let applied = Tool::of_call(&call(INITIAL_PROMPT_APPLIED, "", Value::Null));
        assert!(is_noise(&applied, ToolState::Done));
        let read = Tool::of_call(&call("Read", "", Value::Null));
        assert!(!is_noise(&read, ToolState::Done));
    }
}
