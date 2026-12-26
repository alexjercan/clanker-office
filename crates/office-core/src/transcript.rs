//! The conversation of one agent: typed records, and their append-only JSONL file.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::harness::Harness;
use crate::ids::{FileId, JobId, MessageId};

/// The name of the tool record for the first use of the initial instructions.
pub const INITIAL_PROMPT_APPLIED: &str = "Initial instructions applied";
/// The name of the tool record for a compaction.
pub const COMPACT_CONTEXT: &str = "Compact context";
/// The name of the tool record for a message that an away agent did not get.
pub const MESSAGE_DELIVERY: &str = "Message delivery";
/// The name of the tool record for a ticket that an agent got.
pub const TICKET_RECEIVED: &str = "Ticket";
/// The name of the row of a mail that an agent got, or of a report that it must write.
pub const MAIL_RECEIVED: &str = "Mail";
/// The name of the row of a message about the work of a to-do.
pub const WORK_RECEIVED: &str = "Work";
pub const NO_TEXT: &str = "[No text]";
pub const TURN_INTERRUPTED: &str = "\n[Turn interrupted]";
pub const TURN_CANCELLED: &str = "[Turn cancelled]";
/// The longest tool preview, in UTF-8 bytes.
pub const PREVIEW_MAX: usize = 80;
const ELLIPSIS: &str = "...";
/// Rewrite the file at load if it has this many times more lines than records.
const COMPACT_FACTOR: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecordId(u64);

impl RecordId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Running,
    Done,
    Failed,
    /// The turn or the app ended before the result.
    Unfinished,
}

impl ToolState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Unfinished => "Unfinished",
        }
    }

    fn end(&mut self) -> bool {
        let running = *self == Self::Running;
        if running {
            *self = Self::Unfinished;
        }
        running
    }
}

/// The details of a tool call, as the harness reports them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolReport {
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
    /// The time that the harness reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// The time that Clanker measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
}

impl ToolReport {
    pub fn new(harness: Harness) -> Self {
        Self {
            harness,
            input: None,
            output: None,
            extra: None,
            duration_ms: None,
            elapsed_ms: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub name: String,
    pub state: ToolState,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Box<ToolReport>>,
}

impl ToolCall {
    pub fn new(name: impl Into<String>, state: ToolState) -> Self {
        Self {
            name: name.into(),
            state,
            preview: String::new(),
            report: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<MessageId>,
    pub sender: String,
    pub recipient: String,
    pub text: String,
    /// Running until the recipient completes its turn.
    pub state: ToolState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RecordBody {
    User {
        text: String,
    },
    /// A prompt that the harness does not have yet. It is never saved.
    Queued {
        text: String,
    },
    Assistant {
        text: String,
    },
    PeerIn(PeerMessage),
    PeerOut(PeerMessage),
    /// A side question. No answer means that it did not finish.
    Btw {
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer: Option<String>,
        state: ToolState,
    },
    Tool(ToolCall),
    /// A background job ended.
    Background {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<JobId>,
        title: String,
        detail: String,
        state: ToolState,
    },
    Attach {
        /// The originals.
        paths: Vec<String>,
        /// The files in the printer, in the same order. Empty if the printer does not have them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<FileId>,
    },
    Preview {
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<FileId>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: RecordId,
    /// Unix time in seconds. `None` if it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    #[serde(flatten)]
    pub body: RecordBody,
}

/// One line of the file.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Line<R> {
    Clear(ClearLine),
    Record(R),
}

/// All records before this line are removed.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearLine {
    clear: bool,
}

/// All records at one time. A record that did not change is the same `Arc` as before.
#[derive(Clone, Debug, Default)]
pub struct TranscriptView {
    pub revision: u64,
    pub records: Vec<Arc<Record>>,
}

/// The result of `Transcript::load`.
#[derive(Debug)]
pub struct LoadedTranscript {
    pub transcript: Transcript,
    /// Text for the user if data is missing.
    pub warning: Option<String>,
    /// Replace the file with `to_jsonl`.
    pub rewrite: bool,
}

/// Changes that are not in the file yet.
#[derive(Clone, Debug, Default)]
pub struct UnsavedRecords {
    clear: bool,
    records: Vec<Arc<Record>>,
}

impl UnsavedRecords {
    /// Append these lines to the file.
    pub fn to_jsonl(&self) -> Vec<u8> {
        let mut data = Vec::new();
        if self.clear {
            write_line(&mut data, &Line::<Record>::Clear(ClearLine { clear: true }));
        }
        for record in &self.records {
            write_record(&mut data, record);
        }
        data
    }
}

#[derive(Clone, Debug, Default)]
pub struct Transcript {
    records: Vec<Arc<Record>>,
    last_id: u64,
    revision: u64,
    unsaved: BTreeSet<RecordId>,
    unsaved_clear: bool,
}

impl Transcript {
    /// Read a file. A broken last line can come from a crash: it gives a warning.
    /// Each other broken line is an error with its line number.
    pub fn load(data: &[u8]) -> Result<LoadedTranscript, String> {
        let mut transcript = Self::default();
        let mut warning = None;
        let mut lines = 0;
        let mut rewrite = false;
        let mut rest = data;
        while !rest.is_empty() {
            lines += 1;
            let end = rest.iter().position(|byte| *byte == b'\n');
            let (line, after) = end.map_or((rest, &[][..]), |end| (&rest[..end], &rest[end + 1..]));
            rest = after;
            match serde_json::from_slice::<Line<Record>>(line) {
                Ok(Line::Clear(_)) => {
                    transcript.records.clear();
                }
                Ok(Line::Record(record)) => transcript.load_record(record),
                Err(_) if end.is_none() => {
                    warning = Some(format!(
                        "The last line ({lines}) of the transcript was not complete. Clanker removed it."
                    ));
                }
                Err(error) => return Err(format!("Transcript line {lines} is not valid: {error}")),
            }
            // The next line must not continue an open line.
            rewrite |= end.is_none();
        }
        for record in &mut transcript.records {
            rewrite |= end_record(Arc::make_mut(record));
        }
        rewrite |= lines > COMPACT_FACTOR * transcript.records.len() + 1;
        Ok(LoadedTranscript {
            transcript,
            warning,
            rewrite,
        })
    }

    /// Read all valid lines of a damaged file. The second value has one line for each problem.
    pub fn repair(data: &[u8]) -> (Self, Vec<String>) {
        let mut valid = Vec::with_capacity(data.len());
        let mut problems = Vec::new();
        for (index, line) in data.split(|byte| *byte == b'\n').enumerate() {
            match serde_json::from_slice::<Line<Record>>(line) {
                Ok(_) => {
                    valid.extend_from_slice(line);
                    valid.push(b'\n');
                }
                Err(_) if line.is_empty() => {}
                Err(error) => {
                    problems.push(format!(
                        "Line {} is not valid: {error}. Removed.",
                        index + 1
                    ));
                }
            }
        }
        let loaded = Self::load(&valid).expect("each line is valid");
        (loaded.transcript, problems)
    }

    fn load_record(&mut self, record: Record) {
        self.last_id = self.last_id.max(record.id.0);
        match self.records.binary_search_by_key(&record.id, |old| old.id) {
            Ok(index) => self.records[index] = Arc::new(record),
            Err(index) => self.records.insert(index, Arc::new(record)),
        }
    }

    /// The complete file.
    pub fn to_jsonl(&self) -> Vec<u8> {
        let mut data = Vec::new();
        self.records
            .iter()
            .for_each(|record| write_record(&mut data, record));
        data
    }

    /// The changes since the last call. It is cheap: the records are not copied.
    pub fn take_unsaved(&mut self) -> UnsavedRecords {
        let ids = std::mem::take(&mut self.unsaved);
        UnsavedRecords {
            clear: std::mem::take(&mut self.unsaved_clear),
            records: ids
                .into_iter()
                .filter_map(|id| Some(self.records[self.index(id)?].clone()))
                .collect(),
        }
    }

    pub fn has_unsaved(&self) -> bool {
        self.unsaved_clear || !self.unsaved.is_empty()
    }

    /// It changes with each change of the records.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `None` if nothing changed since the given revision.
    pub fn view(&self, known: Option<u64>) -> Option<TranscriptView> {
        (known != Some(self.revision)).then(|| TranscriptView {
            revision: self.revision,
            records: self.records.clone(),
        })
    }

    pub fn records(&self) -> &[Arc<Record>] {
        &self.records
    }

    fn index(&self, id: RecordId) -> Option<usize> {
        self.records
            .binary_search_by_key(&id, |record| record.id)
            .ok()
    }

    pub fn get(&self, id: RecordId) -> Option<&Record> {
        self.index(id).map(|index| &*self.records[index])
    }

    pub fn push(&mut self, at: Option<i64>, body: RecordBody) -> RecordId {
        self.last_id += 1;
        let id = RecordId(self.last_id);
        self.records.push(Arc::new(Record { id, at, body }));
        self.changed(id);
        id
    }

    /// Change a record. It returns false if the record is gone.
    pub fn update(&mut self, id: RecordId, change: impl FnOnce(&mut RecordBody)) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        change(&mut Arc::make_mut(&mut self.records[index]).body);
        self.changed(id);
        true
    }

    /// Add text to the last reply. Side questions do not split a reply.
    /// If the last record is not a reply, start a new one.
    pub fn append_reply(&mut self, at: Option<i64>, text: &str) -> RecordId {
        let last = self
            .records
            .iter()
            .rposition(|record| !matches!(record.body, RecordBody::Btw { .. }));
        if let Some(index) = last
            && let RecordBody::Assistant { text: reply } =
                &mut Arc::make_mut(&mut self.records[index]).body
        {
            reply.push_str(text);
            let id = self.records[index].id;
            self.changed(id);
            return id;
        }
        self.push(
            at,
            RecordBody::Assistant {
                text: text.to_owned(),
            },
        )
    }

    pub fn remove(&mut self, id: RecordId) -> Option<Record> {
        let index = self.index(id)?;
        let record = Arc::unwrap_or_clone(self.records.remove(index));
        // Only queued prompts are removed one by one, and the file never has them.
        self.unsaved.remove(&id);
        self.revision += 1;
        Some(record)
    }

    /// Remove all records. The IDs continue.
    pub fn clear(&mut self) {
        self.records.clear();
        self.unsaved.clear();
        self.unsaved_clear = true;
        self.revision += 1;
    }

    /// The turn or the process ended: this call cannot complete now. A call with a result does not change.
    pub fn end(&mut self, id: RecordId) {
        let Some(index) = self.index(id) else {
            return;
        };
        if end_record(Arc::make_mut(&mut self.records[index])) {
            self.changed(id);
        }
    }

    fn changed(&mut self, id: RecordId) {
        self.revision += 1;
        self.unsaved.insert(id);
    }
}

fn write_line<T: Serialize>(data: &mut Vec<u8>, line: &T) {
    serde_json::to_writer(&mut *data, line).expect("records have only string keys");
    data.push(b'\n');
}

fn write_record(data: &mut Vec<u8>, record: &Record) {
    if !matches!(record.body, RecordBody::Queued { .. }) {
        write_line(data, record);
    }
}

/// A record of a process that is gone cannot continue.
fn end_record(record: &mut Record) -> bool {
    match &mut record.body {
        RecordBody::PeerIn(peer) | RecordBody::PeerOut(peer) => peer.state.end(),
        RecordBody::Tool(ToolCall { state, .. })
        | RecordBody::Btw { state, .. }
        | RecordBody::Background { state, .. } => state.end(),
        RecordBody::User { .. }
        | RecordBody::Queued { .. }
        | RecordBody::Assistant { .. }
        | RecordBody::Attach { .. }
        | RecordBody::Preview { .. } => false,
    }
}

/// The first line of a tool input, for the title of a tool record.
pub fn preview(text: &str) -> String {
    let line: String = crate::text::first_line(text)
        .trim_end_matches([' ', '\t'])
        .chars()
        .map(|c| if c < ' ' { ' ' } else { c })
        .collect();
    if line.len() <= PREVIEW_MAX {
        return line;
    }
    format!(
        "{}{ELLIPSIS}",
        crate::text::prefix(&line, PREVIEW_MAX - ELLIPSIS.len())
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> RecordBody {
        RecordBody::User { text: text.into() }
    }

    fn load(data: &[u8]) -> LoadedTranscript {
        Transcript::load(data).unwrap()
    }

    #[test]
    fn a_repair_keeps_the_valid_lines() {
        let mut transcript = Transcript::default();
        for text in ["one", "two"] {
            transcript.push(None, RecordBody::User { text: text.into() });
        }
        let data = transcript.to_jsonl();
        let text = String::from_utf8(data)
            .unwrap()
            .replacen('\n', "\n{bad\n", 1);
        assert!(Transcript::load(text.as_bytes()).is_err());
        let (repaired, problems) = Transcript::repair(text.as_bytes());
        assert_eq!(repaired.records(), transcript.records());
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("Line 2 is not valid: "));
    }

    #[test]
    fn a_later_line_replaces_the_record() {
        let mut transcript = Transcript::default();
        transcript.push(Some(5), user("Hello"));
        let tool = transcript.push(
            None,
            RecordBody::Tool(ToolCall::new("bash", ToolState::Running)),
        );
        let mut file = transcript.take_unsaved().to_jsonl();
        assert!(!transcript.has_unsaved());
        transcript.append_reply(None, "a");
        transcript.append_reply(None, "b");
        transcript.update(tool, |body| {
            if let RecordBody::Tool(call) = body {
                call.state = ToolState::Done;
                call.report = Some(Box::new(ToolReport {
                    input: Some(json!({"command": "ls"})),
                    ..ToolReport::new(Harness::Pi)
                }));
            }
        });
        file.extend(transcript.take_unsaved().to_jsonl());
        assert_eq!(file.iter().filter(|byte| **byte == b'\n').count(), 4);
        let loaded = load(&file);
        assert_eq!(loaded.transcript.records(), transcript.records());
        assert!(loaded.warning.is_none() && !loaded.rewrite);
        let first =
            serde_json::from_slice::<Value>(file.split(|b| *b == b'\n').next().unwrap()).unwrap();
        assert_eq!(
            first,
            json!({"id": 1, "at": 5, "type": "user", "text": "Hello"})
        );
    }

    #[test]
    fn a_clear_line_removes_the_records_before_it() {
        let mut transcript = Transcript::default();
        transcript.push(None, user("old"));
        let mut file = transcript.take_unsaved().to_jsonl();
        transcript.clear();
        let id = transcript.push(None, user("new"));
        file.extend(transcript.take_unsaved().to_jsonl());
        let mut loaded = load(&file).transcript;
        assert_eq!(loaded.records().len(), 1);
        assert_eq!(loaded.get(id).unwrap().body, user("new"));
        assert!(loaded.push(None, user("next")) > id);
    }

    #[test]
    fn a_cut_last_line_gives_a_warning() {
        let mut transcript = Transcript::default();
        transcript.push(None, user("one"));
        let mut file = transcript.take_unsaved().to_jsonl();
        let whole = file.clone();
        file.extend_from_slice(b"{\"id\":2,\"type\":\"us");
        let loaded = load(&file);
        assert!(loaded.warning.unwrap().contains("(2)") && loaded.rewrite);
        assert_eq!(loaded.transcript.to_jsonl(), whole);
        file.extend_from_slice(b"\n{}\n");
        assert!(
            Transcript::load(&file)
                .unwrap_err()
                .starts_with("Transcript line 2 is not valid")
        );
    }

    #[test]
    fn running_records_are_unfinished_after_a_restart() {
        let mut transcript = Transcript::default();
        transcript.push(
            None,
            RecordBody::Tool(ToolCall::new("bash", ToolState::Running)),
        );
        transcript.push(
            None,
            RecordBody::Btw {
                question: "?".into(),
                answer: None,
                state: ToolState::Running,
            },
        );
        let loaded = load(&transcript.to_jsonl());
        assert!(loaded.rewrite);
        for record in loaded.transcript.records() {
            assert!(matches!(
                &record.body,
                RecordBody::Tool(ToolCall {
                    state: ToolState::Unfinished,
                    ..
                }) | RecordBody::Btw {
                    state: ToolState::Unfinished,
                    ..
                }
            ));
        }
        transcript.end(transcript.records()[0].id);
        assert!(
            matches!(&transcript.records()[0].body, RecordBody::Tool(call) if call.state == ToolState::Unfinished)
        );
    }

    #[test]
    fn queued_prompts_are_not_saved() {
        let mut transcript = Transcript::default();
        let id = transcript.push(
            None,
            RecordBody::Queued {
                text: "later".into(),
            },
        );
        assert!(transcript.take_unsaved().to_jsonl().is_empty());
        assert!(transcript.to_jsonl().is_empty());
        assert!(transcript.remove(id).is_some());
        assert!(transcript.records().is_empty());
    }

    #[test]
    fn a_view_shares_the_records_that_did_not_change() {
        let mut transcript = Transcript::default();
        transcript.push(None, user("one"));
        transcript.append_reply(None, "a");
        let before = transcript.view(None).unwrap();
        assert!(transcript.view(Some(before.revision)).is_none());
        transcript.append_reply(None, "b");
        let after = transcript.view(Some(before.revision)).unwrap();
        assert!(Arc::ptr_eq(&before.records[0], &after.records[0]));
        assert_eq!(
            before.records[1].body,
            RecordBody::Assistant { text: "a".into() }
        );
        assert_eq!(
            after.records[1].body,
            RecordBody::Assistant { text: "ab".into() }
        );
    }

    #[test]
    fn a_file_with_many_old_lines_is_rewritten() {
        let mut transcript = Transcript::default();
        let mut file = Vec::new();
        for _ in 0..5 {
            transcript.append_reply(None, "x");
            file.extend(transcript.take_unsaved().to_jsonl());
        }
        assert!(load(&file).rewrite);
        assert!(!load(&transcript.to_jsonl()).rewrite);
    }

    #[test]
    fn previews_are_one_short_line() {
        assert_eq!(preview("ls -l  \nnext"), "ls -l");
        assert_eq!(preview("a\tb"), "a b");
        let long = preview(&"\u{e9}".repeat(60));
        assert!(long.ends_with("...") && long.len() <= PREVIEW_MAX);
    }
}
