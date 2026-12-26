//! A read-only import of the state of the C version, `agents.json` version 1.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::agent::{Avatar, Away, AwayReason, Desk, TURN_FAILURE_LIMIT};
use crate::content::{Prompt, SkillId};
use crate::floor::{
    self, AgentRecord, FLOOR_FILE, FloorFile, InitialPrompt, PresentedFile, SavedSession,
    TRANSCRIPT_FOLDER,
};
use crate::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use crate::ids::{AgentId, JobId, MessageId, TodoId};
use crate::json;
use crate::session::SessionId;
use crate::settings::{SOUNDS_FILE, THEME_FILE};
use crate::state::{Folders, StateFolder, StateLock};
use crate::todo::{TodoFile, TodoRecord, TodoStatus};
use crate::transcript::{PeerMessage, RecordBody, ToolCall, ToolReport, ToolState, Transcript};

const OLD_FILE: &str = "agents.json";
const OLD_LOCK: &str = "agents.lock";
const OLD_VERSION: u32 = 1;
const BACKGROUND_TOOL: &str = "Background job";
const RECORD_START: char = '\u{1e}';
const RECORD_TIME: char = '\u{1f}';
const TOOL_REPORT_START: &str = "@tool\n";
/// Zero means "none" in the old file.
const NO_SESSION: bool = false;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OldFloor {
    version: u32,
    selected: u32,
    last_id: u32,
    last_message: u32,
    agents: Vec<OldAgent>,
    todos: OldTodos,
    #[serde(default)]
    prompt_presets: Vec<Prompt>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OldAgent {
    id: AgentId,
    parent_id: u32,
    desk: Desk,
    avatar: Avatar,
    #[serde(default)]
    away: usize,
    #[serde(default)]
    substitute: u32,
    #[serde(default)]
    away_until: i64,
    #[serde(default)]
    away_detail: Option<String>,
    #[serde(default)]
    turn_failures: u8,
    #[serde(default)]
    return_retry: bool,
    collapsed: bool,
    name: String,
    provider: Harness,
    model: String,
    thinking: Thinking,
    compact_threshold: u32,
    auto_claim_todos: bool,
    #[serde(rename = "toolSerial")]
    _tool_serial: u64,
    transcript: String,
    #[serde(default)]
    initial_prompt: Option<OldPrompt>,
    #[serde(default)]
    skills: Vec<SkillId>,
    #[serde(default)]
    detached_files: BTreeMap<String, usize>,
    #[serde(default)]
    presented_files: BTreeMap<String, i64>,
    #[serde(default)]
    session: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OldPrompt {
    text: String,
    revision: u64,
    applied_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldTodos {
    last_id: u32,
    collapsed: bool,
    tasks: Vec<OldTodo>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldTodo {
    id: TodoId,
    title: String,
    status: TodoStatus,
    parent_id: u32,
    assigned_to: u32,
    description: String,
    created_by: u32,
    collapsed: bool,
}

/// This file exists while an import writes its files.
pub const IMPORT_MARK: &str = "import-unfinished";

/// The converted state of one project.
#[derive(Debug)]
pub struct Imported {
    pub floor: FloorFile,
    pub transcripts: Vec<(AgentId, Transcript)>,
    /// Drafts, unsent texts and settings. They have the same names and the same form.
    files: Vec<(String, Vec<u8>)>,
    /// The C version cannot open the project during the import.
    _lock: Option<StateLock>,
}

/// Is there state of the C version for this project?
pub fn is_available(folders: &Folders, project: &Path) -> Result<bool, String> {
    let folder =
        StateFolder::open(folders.old_floor(project)).map_err(|error| error.to_string())?;
    Ok(folder.is_some_and(|folder| folder.file(OLD_FILE).is_file()))
}

/// Read the state of the C version. Nothing changes on the disk. `now` is the Unix time.
pub fn read(folders: &Folders, project: &Path, now: i64) -> Result<Option<Imported>, String> {
    let folder =
        StateFolder::open(folders.old_floor(project)).map_err(|error| error.to_string())?;
    let Some(folder) = folder else {
        return Ok(None);
    };
    let lock = folder
        .try_lock_existing(OLD_LOCK)
        .map_err(|error| error.to_string())?
        .ok_or("Another Clanker Office has this project open. Close it before the import.")?;
    let Some(data) = folder.read(OLD_FILE).map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let (floor, transcripts) = convert(&data, now)
        .map_err(|error| format!("{}: {error}", folder.file(OLD_FILE).display()))?;
    let names = floor
        .agents
        .iter()
        .flat_map(|agent| [floor::draft_file(agent.id), floor::unsent_file(agent.id)])
        .chain([THEME_FILE.to_owned(), SOUNDS_FILE.to_owned()]);
    let mut files = Vec::new();
    for name in names {
        if let Some(data) = folder.read(&name).map_err(|error| error.to_string())? {
            files.push((name, data));
        }
    }
    Ok(Some(Imported {
        floor,
        transcripts,
        files,
        _lock: lock,
    }))
}

impl Imported {
    /// Write the new state. `floor.json` comes last: without it, the import did not happen.
    /// The mark tells the next open that the other files are of an import that did not end.
    pub fn write(&self, folder: &StateFolder) -> Result<(), String> {
        folder
            .replace(IMPORT_MARK, b"")
            .map_err(|error| error.to_string())?;
        let transcripts = StateFolder::create(folder.path().join(TRANSCRIPT_FOLDER))
            .map_err(|error| error.to_string())?;
        for (agent, transcript) in &self.transcripts {
            transcripts
                .replace(&floor::transcript_file(*agent), &transcript.to_jsonl())
                .map_err(|error| error.to_string())?;
        }
        for (name, data) in &self.files {
            folder
                .replace(name, data)
                .map_err(|error| error.to_string())?;
        }
        folder
            .replace(FLOOR_FILE, &self.floor.to_json())
            .and_then(|()| folder.remove(IMPORT_MARK))
            .map_err(|error| error.to_string())
    }
}

fn convert(data: &[u8], now: i64) -> Result<(FloorFile, Vec<(AgentId, Transcript)>), String> {
    let old: OldFloor = json::parse(data)?;
    if old.version != OLD_VERSION {
        return Err(format!(
            "version: {} is not supported. Use {OLD_VERSION}.",
            old.version
        ));
    }
    let mut agents = Vec::new();
    let mut transcripts = Vec::new();
    for (index, agent) in old.agents.into_iter().enumerate() {
        let id = agent.id;
        let (record, transcript) = agent
            .convert(now)
            .map_err(|error| format!("agents[{index}].{error}"))?;
        agents.push(record);
        transcripts.push((id, transcript));
    }
    let tasks = old.todos.tasks.into_iter().map(|task| TodoRecord {
        id: task.id,
        title: task.title,
        status: task.status,
        parent_id: TodoId::new(task.parent_id),
        assigned_to: AgentId::new(task.assigned_to),
        description: task.description,
        created_by: AgentId::new(task.created_by),
        collapsed: task.collapsed,
    });
    let floor = FloorFile {
        version: floor::VERSION,
        selected: AgentId::new(old.selected),
        last_agent: AgentId::new(old.last_id),
        last_message: MessageId::new(old.last_message),
        agents,
        todos: TodoFile {
            last_id: TodoId::new(old.todos.last_id),
            collapsed: old.todos.collapsed,
            tasks: tasks.collect(),
        },
        prompt_presets: old.prompt_presets,
    };
    floor.check()?;
    Ok((floor, transcripts))
}

impl OldAgent {
    fn convert(self, now: i64) -> Result<(AgentRecord, Transcript), String> {
        let transcript = convert_transcript(&self.transcript, self.provider)
            .map_err(|error| format!("transcript: {error}"))?;
        let config = AgentConfig::new(self.provider, self.model, self.thinking)
            .map_err(|error| format!("model or thinking: {error}"))?;
        let mut reason = match self.away {
            0 => None,
            value => Some(
                *AwayReason::ALL
                    .get(value - 1)
                    .ok_or_else(|| format!("away: {value} is not from 0 to 7"))?,
            ),
        };
        if self.turn_failures >= TURN_FAILURE_LIMIT {
            reason = reason.or(Some(AwayReason::FailedTurns));
        } else if self.return_retry && self.turn_failures > 0 {
            reason = reason.or(Some(AwayReason::FailedAfterReturn));
        }
        let away = reason.map(|reason| Away {
            reason,
            detail: self.away_detail,
            until: Some(self.away_until).filter(|until| *until != 0),
            substitute: AgentId::new(self.substitute),
        });
        let session = match self.session {
            Value::Bool(NO_SESSION) => None,
            // A missing or wrong ID gives an error at the start, and never a new conversation.
            value => Some(SavedSession {
                id: SessionId::from_saved(value.as_str().unwrap_or_default()),
                used: true,
            }),
        };
        let presented_files = presented_files(
            &transcript,
            &self.detached_files,
            &self.presented_files,
            now,
        );
        let record = AgentRecord {
            id: self.id,
            parent: AgentId::new(self.parent_id),
            desk: self.desk,
            avatar: self.avatar,
            name: self.name,
            config,
            collapsed: self.collapsed,
            compact_threshold: self.compact_threshold,
            auto_claim_todos: self.auto_claim_todos,
            away,
            turn_failures: self.turn_failures,
            return_retry: self.return_retry,
            initial_prompt: self.initial_prompt.map(|prompt| InitialPrompt {
                text: prompt.text,
                revision: prompt.revision,
                applied: prompt.applied_revision,
            }),
            skills: self.skills,
            presented_files,
            session,
            context: ContextUsage::default(),
            question: None,
            messages: Vec::new(),
            last_job: None,
            jobs: Vec::new(),
        };
        Ok((record, transcript))
    }
}

/// The old file saves how many files were in the conversation when the user removed a path.
fn presented_files(
    transcript: &Transcript,
    detached: &BTreeMap<String, usize>,
    times: &BTreeMap<String, i64>,
    now: i64,
) -> Vec<PresentedFile> {
    let paths: Vec<&String> = transcript
        .records()
        .iter()
        .flat_map(|record| match &record.body {
            RecordBody::Attach { paths, .. } | RecordBody::Preview { paths, .. } => {
                paths.as_slice()
            }
            _ => &[],
        })
        .collect();
    let mut files: Vec<PresentedFile> = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        // After a crash the conversation can be shorter than the number.
        if detached
            .get(*path)
            .is_some_and(|count| index < (*count).min(paths.len()))
        {
            continue;
        }
        files.retain(|file| file.path != Path::new(path.as_str()));
        let at = times.get(*path).copied().unwrap_or(now);
        files.push(PresentedFile {
            path: path.into(),
            at,
        });
    }
    files
}

#[derive(Clone, Copy)]
enum OldLabel {
    User,
    Assistant,
    PeerOut,
    PeerIn,
    Peer,
    Btw,
    Tool,
    Background,
    Attach,
    Preview,
}

/// In the order of the check: "Peer out" and "Peer in" are before "Peer".
const LABELS: &[(OldLabel, &str)] = &[
    (OldLabel::User, "You: "),
    (OldLabel::Assistant, "Agent: "),
    (OldLabel::PeerOut, "Peer out: "),
    (OldLabel::PeerIn, "Peer in: "),
    (OldLabel::Peer, "Peer: "),
    (OldLabel::Btw, "Btw: "),
    (OldLabel::Tool, "Tool: "),
    (OldLabel::Background, "Background: "),
    (OldLabel::Attach, "Attach: "),
    (OldLabel::Preview, "Preview: "),
];

const STATES: [ToolState; 4] = [
    ToolState::Running,
    ToolState::Done,
    ToolState::Failed,
    ToolState::Unfinished,
];

#[derive(Deserialize)]
struct OldPeer {
    sender: String,
    recipient: String,
    text: String,
}

#[derive(Deserialize)]
struct OldBtw {
    question: String,
    #[serde(default)]
    answer: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldReport {
    provider: Harness,
    input: Option<Value>,
    output: Option<Value>,
    extra: Option<Value>,
    duration_ms: Option<u64>,
    elapsed_ms: Option<u64>,
}

fn convert_transcript(text: &str, harness: Harness) -> Result<Transcript, String> {
    let mut transcript = Transcript::default();
    let mut records = text.split(RECORD_START);
    if records.next().is_some_and(|before| !before.is_empty()) {
        return Err("the text does not start with a record".into());
    }
    for (index, record) in records.enumerate() {
        let (at, body) = convert_record(record, harness)
            .map_err(|error| format!("record {}: {error}", index + 1))?;
        transcript.push(at, body);
    }
    Ok(transcript)
}

fn cut_time(text: &str) -> (&str, Option<i64>) {
    match text.rsplit_once(RECORD_TIME) {
        Some((before, digits))
            if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) =>
        {
            (before, digits.parse().ok())
        }
        _ => (text, None),
    }
}

/// Cut `<serial> <state digit>\n` off.
fn cut_state(text: &str) -> Option<(ToolState, &str)> {
    let (heading, body) = text.split_once('\n')?;
    let (serial, state) = heading.split_once(' ')?;
    serial.parse::<u64>().ok()?;
    Some((*STATES.get(state.parse::<usize>().ok()?)?, body))
}

fn convert_record(record: &str, harness: Harness) -> Result<(Option<i64>, RecordBody), String> {
    let (label, text) = LABELS
        .iter()
        .find_map(|(label, prefix)| Some((*label, record.strip_prefix(prefix)?)))
        .ok_or("the label is not known")?;
    if matches!(label, OldLabel::Tool) {
        return Ok((None, convert_tool(text, harness)?));
    }
    let (text, at) = cut_time(text);
    let owned = || text.to_owned();
    let state = || cut_state(text).ok_or_else(|| "the heading is not valid".to_owned());
    let peer = || -> Result<PeerMessage, String> {
        let (state, body) = state()?;
        let OldPeer {
            sender,
            recipient,
            text,
        } = json::parse(body.as_bytes())?;
        Ok(PeerMessage {
            message: None,
            sender,
            recipient,
            text,
            state,
        })
    };
    let body = match label {
        OldLabel::User => RecordBody::User { text: owned() },
        OldLabel::Assistant => RecordBody::Assistant { text: owned() },
        OldLabel::PeerOut => RecordBody::PeerOut(peer()?),
        OldLabel::PeerIn => RecordBody::PeerIn(peer()?),
        // The oldest form has no names.
        OldLabel::Peer => RecordBody::PeerIn(PeerMessage {
            message: None,
            sender: String::new(),
            recipient: String::new(),
            text: owned(),
            state: ToolState::Done,
        }),
        OldLabel::Btw => {
            let (state, body) = state()?;
            let OldBtw { question, answer } = json::parse(body.as_bytes())?;
            RecordBody::Btw {
                question,
                answer,
                state,
            }
        }
        OldLabel::Background => RecordBody::Background {
            job: None,
            title: BACKGROUND_TOOL.into(),
            detail: owned(),
            state: ToolState::Done,
        },
        OldLabel::Attach => RecordBody::Attach {
            paths: json::parse(text.as_bytes())?,
            files: Vec::new(),
        },
        OldLabel::Preview => RecordBody::Preview {
            paths: json::parse(text.as_bytes())?,
            files: Vec::new(),
        },
        OldLabel::Tool => unreachable!("tool records return above"),
    };
    Ok((at, end_state(body)))
}

/// The process of the C version is gone, so nothing runs now.
fn end_state(mut body: RecordBody) -> RecordBody {
    if let RecordBody::PeerIn(PeerMessage { state, .. })
    | RecordBody::PeerOut(PeerMessage { state, .. })
    | RecordBody::Btw { state, .. }
    | RecordBody::Tool(ToolCall { state, .. })
    | RecordBody::Background { state, .. } = &mut body
        && *state == ToolState::Running
    {
        *state = ToolState::Unfinished;
    }
    body
}

fn convert_tool(text: &str, harness: Harness) -> Result<RecordBody, String> {
    let mut parts = text.splitn(3, '\n');
    let (heading, preview, rest) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let (_, heading) = heading
        .split_once(' ')
        .filter(|(serial, _)| serial.parse::<u64>().is_ok())
        .ok_or("the heading of a tool is not valid")?;
    let (name, state) = STATES
        .into_iter()
        .find_map(|state| {
            Some((
                heading.strip_suffix(&format!(" [{}]", state.label()))?,
                state,
            ))
        })
        .unwrap_or((heading, ToolState::Unfinished));
    let report = match rest.strip_prefix(TOOL_REPORT_START) {
        Some(report) => {
            let old: OldReport = json::parse(report.as_bytes())?;
            Some(ToolReport {
                harness: old.provider,
                input: old.input,
                output: old.output,
                extra: old.extra,
                duration_ms: old.duration_ms,
                elapsed_ms: old.elapsed_ms,
            })
        }
        None if rest.trim().is_empty() => None,
        // An old plain text report.
        None => Some(ToolReport {
            output: Some(Value::from(rest)),
            ..ToolReport::new(harness)
        }),
    };
    if name == BACKGROUND_TOOL {
        return Ok(end_state(background(preview, report, state)));
    }
    Ok(end_state(RecordBody::Tool(ToolCall {
        name: name.to_owned(),
        state,
        preview: preview.to_owned(),
        report: report.map(Box::new),
    })))
}

/// The preview has the form "Background job #3: make".
fn background(title: &str, report: Option<ToolReport>, state: ToolState) -> RecordBody {
    let job = title
        .strip_prefix(BACKGROUND_TOOL)
        .and_then(|rest| rest.strip_prefix(" #"))
        .and_then(|rest| rest.split(':').next())
        .and_then(|number| number.parse().ok())
        .and_then(JobId::new);
    let detail = match report.and_then(|report| report.output) {
        Some(Value::String(text)) => text,
        Some(value) => value.to_string(),
        None => String::new(),
    };
    RecordBody::Background {
        job,
        title: title.to_owned(),
        detail,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::project_key;
    use serde_json::json;

    const TRANSCRIPT: &str = concat!(
        "\u{1e}You: Hello\nthere\u{1f}1700000000",
        "\u{1e}Tool: 1 bash [Done]\nls -l\n@tool\n{\"provider\":\"claude\",\"input\":{\"command\":\"ls -l\"},",
        "\"output\":\"x\",\"elapsedMs\":12}",
        "\u{1e}Tool: 2 Read [Running]\na.c\n",
        "\u{1e}Tool: 3 Background job [Failed]\nBackground job #4: make\n@tool\n",
        "{\"provider\":\"claude\",\"output\":\"Exit code 2\"}",
        "\u{1e}Peer out: 4 1\n{\"sender\":\"Ada\",\"recipient\":\"Bob\",\"text\":\"Hi\"}\u{1f}1700000001",
        "\u{1e}Btw: 5 0\n{\"question\":\"Why?\"}",
        "\u{1e}Attach: [\"/tmp/a\",\"/tmp/b\"]",
        "\u{1e}Preview: [\"/tmp/a\"]",
        "\u{1e}Agent: Done",
    );

    fn old() -> Value {
        json!({
            "agents": [
                {"id": 1, "parentId": 0, "desk": 1, "avatar": 2, "collapsed": false, "name": "Ada",
                 "provider": "claude", "model": "opus", "thinking": "high", "compactThreshold": 250000,
                 "autoClaimTodos": true, "toolSerial": 5, "transcript": TRANSCRIPT,
                 "initialPrompt": {"text": "Lead.", "revision": 2, "appliedRevision": 1},
                 "skills": ["todos"], "detachedFiles": {"/tmp/a": 2, "/tmp/b": 9},
                 "presentedFiles": {"/tmp/a": 1700000005},
                 "session": "01234567-89ab-4def-8123-456789abcdef"},
                {"id": 3, "parentId": 1, "desk": 2, "avatar": 1, "collapsed": true, "name": "Bob",
                 "provider": "pi", "model": "a/b", "thinking": "off", "compactThreshold": 0,
                 "autoClaimTodos": false, "toolSerial": 0, "transcript": "", "away": 5,
                 "awayUntil": 1800000000, "substitute": 1, "session": false},
            ],
            "version": 1, "selected": 3, "lastId": 4, "lastMessage": 7,
            "todos": {"last_id": 2, "collapsed": false, "tasks": [
                {"id": 1, "title": "T", "status": "in_progress", "parent_id": 0, "assigned_to": 3,
                 "description": "", "created_by": 0, "collapsed": false}]},
            "promptPresets": [{"name": "Reviewer", "text": "Review."}],
        })
    }

    #[test]
    fn the_old_state_is_converted() {
        let (floor, transcripts) = convert(old().to_string().as_bytes(), 99).unwrap();
        let ada = &floor.agents[0];
        assert_eq!(
            (ada.parent, floor.agents[1].parent),
            (None, AgentId::new(1))
        );
        assert!(
            ada.session
                .as_ref()
                .unwrap()
                .id
                .is_valid_for(Harness::Claude)
        );
        assert_eq!(ada.initial_prompt.as_ref().unwrap().applied, 1);
        // The user removed "/tmp/a" from the first two files. Then the agent presented it again.
        let files = [PresentedFile {
            path: "/tmp/a".into(),
            at: 1_700_000_005,
        }];
        assert_eq!(ada.presented_files, files);
        let bob = &floor.agents[1];
        assert_eq!(bob.session, None);
        let away = bob.away.as_ref().unwrap();
        assert_eq!(
            (away.reason, away.until, away.substitute),
            (AwayReason::UsageLimit, Some(1_800_000_000), AgentId::new(1))
        );
        assert_eq!(floor.todos.tasks[0].parent_id, None);
        assert_eq!(floor.todos.tasks[0].assigned_to, AgentId::new(3));

        let records = transcripts[0].1.records();
        assert_eq!(records.len(), 9);
        assert_eq!(records[0].at, Some(1_700_000_000));
        assert_eq!(
            records[0].body,
            RecordBody::User {
                text: "Hello\nthere".into()
            }
        );
        let RecordBody::Tool(call) = &records[1].body else {
            panic!()
        };
        assert_eq!(
            (call.name.as_str(), call.state, call.preview.as_str()),
            ("bash", ToolState::Done, "ls -l")
        );
        assert_eq!(call.report.as_ref().unwrap().elapsed_ms, Some(12));
        assert!(
            matches!(&records[2].body, RecordBody::Tool(call) if call.state == ToolState::Unfinished)
        );
        let RecordBody::Background {
            job,
            title,
            detail,
            state,
        } = &records[3].body
        else {
            panic!()
        };
        assert_eq!(
            (*job, title.as_str()),
            (JobId::new(4), "Background job #4: make")
        );
        assert_eq!(
            (detail.as_str(), *state),
            ("Exit code 2", ToolState::Failed)
        );
        assert!(matches!(&records[4].body, RecordBody::PeerOut(peer) if peer.recipient == "Bob"));
        assert!(matches!(
            &records[5].body,
            RecordBody::Btw {
                answer: None,
                state: ToolState::Unfinished,
                ..
            }
        ));
        assert_eq!(
            records[8].body,
            RecordBody::Assistant {
                text: "Done".into()
            }
        );
    }

    #[test]
    fn a_wrong_session_is_not_a_new_conversation() {
        for session in [json!(null), json!(5), json!("x"), json!(true)] {
            let mut state = old();
            state["agents"][0]["session"] = session;
            let (floor, _) = convert(state.to_string().as_bytes(), 0).unwrap();
            assert!(
                !floor.agents[0]
                    .session
                    .as_ref()
                    .unwrap()
                    .id
                    .is_valid_for(Harness::Claude)
            );
        }
    }

    #[test]
    fn errors_name_the_field() {
        for (path, value, expected) in [
            ("/agents/1/desk", json!(0), "agents[1].desk"),
            (
                "/agents/0/away",
                json!(8),
                "agents[0].away: 8 is not from 0 to 7",
            ),
            ("/agents/0/model", json!(""), "agents[0].model or thinking"),
            (
                "/agents/0/transcript",
                json!("\u{1e}Peer in: x"),
                "agents[0].transcript: record 1",
            ),
            ("/agents/1/parentId", json!(9), "agents[1].parent"),
        ] {
            let mut state = old();
            if path.ends_with("away") {
                state["agents"][0]["away"] = json!(0);
            }
            *state.pointer_mut(path).unwrap() = value;
            let error = convert(state.to_string().as_bytes(), 0).unwrap_err();
            assert!(error.starts_with(expected), "{error}");
        }
    }

    #[test]
    fn the_import_reads_only() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let project = Path::new("/project");
        assert!(!is_available(&folders, project).unwrap());
        assert!(read(&folders, project, 0).unwrap().is_none());
        let old_folder = StateFolder::create(folders.old_floor(project)).unwrap();
        assert!(old_folder.path().ends_with(project_key(project)));
        old_folder
            .replace(OLD_FILE, old().to_string().as_bytes())
            .unwrap();
        old_folder.replace("agent-1.draft", b"draft").unwrap();
        old_folder.replace(SOUNDS_FILE, b"off").unwrap();
        assert!(is_available(&folders, project).unwrap());

        let lock = old_folder.try_lock(OLD_LOCK).unwrap().unwrap();
        assert!(
            read(&folders, project, 0)
                .unwrap_err()
                .contains("Close it before the import.")
        );
        drop(lock);
        let imported = read(&folders, project, 0).unwrap().unwrap();
        let folder = StateFolder::create(folders.floor(project)).unwrap();
        imported.write(&folder).unwrap();
        let (floor, _) = FloorFile::parse(&folder.read(FLOOR_FILE).unwrap().unwrap()).unwrap();
        assert_eq!(floor, imported.floor);
        assert_eq!(folder.read("agent-1.draft").unwrap().unwrap(), b"draft");
        assert_eq!(folder.read(SOUNDS_FILE).unwrap().unwrap(), b"off");
        let transcripts = StateFolder::create(folder.path().join(TRANSCRIPT_FOLDER)).unwrap();
        let loaded =
            Transcript::load(&transcripts.read("agent-1.jsonl").unwrap().unwrap()).unwrap();
        assert_eq!(loaded.transcript.records().len(), 9);
    }
}
