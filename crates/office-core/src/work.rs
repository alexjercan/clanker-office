//! The work of a to-do in its own copy of the project: the saved part, and the changes that the user sees.
//! The engine makes the copies with Git.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::ids::{CommentId, TodoId};
use crate::mail::MailAuthor;
use crate::text::{has_control_characters, has_line_control_characters};

/// The branch of each copy starts with it.
pub const BRANCH_PREFIX: &str = "todo";
/// The longest part of a title in the name of a branch.
const SLUG_MAX: usize = 40;
/// The lengths of a commit ID with SHA-1 and with SHA-256.
const COMMIT_LENGTHS: [usize; 2] = [40, 64];

/// The keys of the work JSON that the agents see.
pub mod key {
    pub const WORK: &str = "work";
    pub const TODO: &str = "todo_id";
    pub const COMMENT: &str = "comment_id";
    pub const STATE: &str = "state";
    pub const PATH: &str = "path";
    pub const BRANCH: &str = "branch";
    pub const TARGET: &str = "target_branch";
    pub const BASE: &str = "base_commit";
    pub const HEAD: &str = "commit";
    pub const SUMMARY: &str = "summary";
    pub const FILES: &str = "files";
    pub const NOT_COMMITTED: &str = "not_committed";
    pub const CONFLICTS: &str = "conflicts";
    pub const OLD_PATH: &str = "old_path";
    pub const CHANGE: &str = "change";
    pub const ADDED: &str = "added_lines";
    pub const REMOVED: &str = "removed_lines";
    pub const COMMENTS: &str = "comments";
    pub const REPLIES: &str = "replies";
    pub const ID: &str = "id";
    pub const FROM: &str = "from";
    pub const AGENT: &str = "agent_id";
    pub const AGENT_NAME: &str = "agent_name";
    pub const FILE: &str = "file";
    pub const SIDE: &str = "side";
    pub const LINE: &str = "line";
    pub const LINE_TEXT: &str = "line_text";
    pub const TEXT: &str = "text";
    pub const AUTHORITY: &str = "authority";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkState {
    InProgress,
    ReadyForReview,
    Approved,
}

impl WorkState {
    pub const fn id(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::ReadyForReview => "ready_for_review",
            Self::Approved => "approved",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::InProgress => "In progress",
            Self::ReadyForReview => "Ready for review",
            Self::Approved => "Approved",
        }
    }
}

/// The side of a change that has a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineSide {
    Old,
    New,
}

impl LineSide {
    pub const ALL: [Self; 2] = [Self::Old, Self::New];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum WorkError {
    #[error("The text is empty.")]
    TextEmpty,
    #[error(
        "Invalid text: the only control characters allowed are newline, carriage return, and tab."
    )]
    TextControl,
    #[error("To-do #{0} has no work.")]
    None(TodoId),
    #[error("The comment does not exist.")]
    CommentNotFound,
    #[error("The comment was sent already.")]
    CommentSent,
    #[error("All comment numbers of this work are used.")]
    CommentLimit,
}

/// Check a text of a comment, a reply or a review.
pub fn check_text(text: &str) -> Result<(), WorkError> {
    if text.trim().is_empty() {
        Err(WorkError::TextEmpty)
    } else if has_control_characters(text) {
        Err(WorkError::TextControl)
    } else {
        Ok(())
    }
}

/// One line of a file, so that a comment finds its place again after a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinePlace {
    /// From the top folder of the repository, with slashes.
    pub file: String,
    pub side: LineSide,
    /// The first line is 1.
    pub line: u32,
    pub line_text: String,
    /// The part of the work with this line. `None`: changes that are not committed, or all changes together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkReply {
    pub author: MailAuthor,
    /// Unix time in seconds.
    pub at: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkComment {
    pub id: CommentId,
    pub author: MailAuthor,
    /// Unix time in seconds.
    pub at: i64,
    pub place: LinePlace,
    pub text: String,
    /// The agent of the work has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<WorkReply>,
}

impl WorkComment {
    /// Only the user can see it.
    pub fn is_draft(&self) -> bool {
        !self.sent && self.author == MailAuthor::User
    }

    fn json(&self) -> Value {
        let place = &self.place;
        let mut value = json!({
            key::ID: self.id,
            key::FILE: place.file,
            key::SIDE: place.side,
            key::LINE: place.line,
            key::LINE_TEXT: place.line_text,
            key::TEXT: self.text,
        });
        author_json(&mut value, &self.author);
        if let Some(commit) = &place.commit {
            value[key::HEAD] = json!(commit);
        }
        if !self.replies.is_empty() {
            let replies = self.replies.iter().map(|reply| {
                let mut value = json!({key::TEXT: reply.text});
                author_json(&mut value, &reply.author);
                value
            });
            value[key::REPLIES] = replies.collect();
        }
        value
    }
}

fn author_json(value: &mut Value, author: &MailAuthor) {
    value[key::FROM] = json!(author.id());
    if let MailAuthor::Agent { id, name } = author {
        value[key::AGENT] = json!(id);
        value[key::AGENT_NAME] = json!(name);
    }
}

/// A message about the work that an agent must get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkNotice {
    /// For the team lead: the work is ready for review.
    Review,
    /// For the agent of the to-do: the review asks for changes.
    Returned {
        by: MailAuthor,
        text: String,
        comments: Vec<CommentId>,
    },
    /// For the agent of the to-do: the project has other changes in the same lines.
    Conflict { files: Vec<String> },
    /// For the team lead: the user approved the work, and the project has it.
    Approved,
}

/// Who approved the work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub by: MailAuthor,
    /// Unix time in seconds.
    pub at: i64,
    /// The words of the user that allow an approval by an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
}

/// An approval that changes the project folder now. It is on the disk before the change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Landing {
    /// The last commit of the target branch before the change.
    pub from: String,
    /// The new last commit of the target branch.
    pub to: String,
    pub approval: Approval,
}

/// The saved work of a to-do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkRecord {
    pub state: WorkState,
    /// It is also the name of the folder with the copy.
    pub branch: String,
    /// The branch of the project that gets the work.
    pub target: String,
    /// The newest commit of the target branch that the work has.
    pub base: String,
    /// The commit that the agent handed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default)]
    pub summary: String,
    /// Sorted by ID.
    #[serde(default)]
    pub comments: Vec<WorkComment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<WorkNotice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing: Option<Landing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

fn is_commit(id: &str) -> bool {
    COMMIT_LENGTHS.contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Only names that `branch_name` can make. Office deletes branches and folders with these names.
pub fn is_branch(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    name.starts_with(BRANCH_PREFIX) && name.bytes().all(allowed)
}

/// The name for a branch, for example `todo-4-draw-the-clock`. `copy` is 1 for the first name.
pub fn branch_name(todo: TodoId, title: &str, copy: u32) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    // A long title ends at a complete word, if there is one.
    if slug.len() > SLUG_MAX {
        let end = slug[..=SLUG_MAX].rfind('-').unwrap_or(SLUG_MAX);
        slug.truncate(end);
    }
    let mut name = format!("{BRANCH_PREFIX}-{todo}");
    let slug = slug.trim_end_matches('-');
    if !slug.is_empty() {
        name.push('-');
        name.push_str(slug);
    }
    if copy > 1 {
        name.push_str(&format!("-{copy}"));
    }
    name
}

impl WorkRecord {
    pub fn new(branch: String, target: String, base: String) -> Self {
        Self {
            state: WorkState::InProgress,
            branch,
            target,
            base,
            head: None,
            summary: String::new(),
            comments: Vec::new(),
            notice: None,
            landing: None,
            approval: None,
        }
    }

    pub fn is_approved(&self) -> bool {
        self.state == WorkState::Approved
    }

    /// The problem starts with the name of the field.
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        let mut commits = [Some(&self.base), self.head.as_ref()]
            .into_iter()
            .chain(
                self.landing
                    .iter()
                    .flat_map(|it| [Some(&it.from), Some(&it.to)]),
            )
            .chain(self.comments.iter().map(|it| it.place.commit.as_ref()))
            .flatten();
        let external = |author: &MailAuthor| matches!(author, MailAuthor::External(_));
        let external_author = self
            .comments
            .iter()
            .any(|comment| external(&comment.author))
            || self
                .approval
                .as_ref()
                .is_some_and(|approval| external(&approval.by))
            || self
                .landing
                .as_ref()
                .is_some_and(|landing| external(&landing.approval.by))
            || matches!(&self.notice, Some(WorkNotice::Returned { by, .. }) if external(by));
        if external_author {
            return Err("work requires a user or agent author");
        }
        let target = &self.target;
        if !is_branch(&self.branch) {
            Err("work.branch is not a name that Office gives")
        } else if target.is_empty()
            || target.starts_with('-')
            || has_line_control_characters(target)
        {
            Err("work.target is not the name of a branch")
        } else if !commits.all(|id| is_commit(id)) {
            Err("work has an invalid commit")
        } else if self.state != WorkState::InProgress && self.head.is_none() {
            Err("work.head is missing")
        } else if self.is_approved() != self.approval.is_some() {
            Err("work.approval does not agree with the state")
        } else if self.landing.is_some() && self.state != WorkState::ReadyForReview {
            Err("work.landing does not agree with the state")
        } else if self.notice == Some(WorkNotice::Approved) && !self.is_approved() {
            Err("work.notice does not agree with the state")
        } else if !self.comments.is_sorted_by(|a, b| a.id < b.id) {
            Err("work.comments are not in increasing order")
        } else {
            Ok(())
        }
    }

    pub fn comment(&self, id: CommentId) -> Option<&WorkComment> {
        self.comments.iter().find(|comment| comment.id == id)
    }

    fn comment_mut(&mut self, id: CommentId) -> Result<&mut WorkComment, WorkError> {
        let found = self.comments.iter_mut().find(|comment| comment.id == id);
        found.ok_or(WorkError::CommentNotFound)
    }

    pub fn add_comment(
        &mut self,
        author: MailAuthor,
        at: i64,
        place: LinePlace,
        text: String,
    ) -> Result<CommentId, WorkError> {
        check_text(&text)?;
        let last = self.comments.last().map(|comment| comment.id);
        let id = CommentId::after(last).ok_or(WorkError::CommentLimit)?;
        self.comments.push(WorkComment {
            id,
            author,
            at,
            place,
            text,
            sent: false,
            replies: Vec::new(),
        });
        Ok(id)
    }

    /// The user changes an own comment. `None` deletes it.
    pub fn change_comment(&mut self, id: CommentId, text: Option<String>) -> Result<(), WorkError> {
        text.as_deref().map_or(Ok(()), check_text)?;
        let comment = self.comment_mut(id)?;
        if comment.author != MailAuthor::User {
            return Err(WorkError::CommentNotFound);
        }
        if comment.sent {
            return Err(WorkError::CommentSent);
        }
        match text {
            Some(text) => comment.text = text,
            None => self.comments.retain(|comment| comment.id != id),
        }
        Ok(())
    }

    pub fn reply(&mut self, id: CommentId, reply: WorkReply) -> Result<(), WorkError> {
        check_text(&reply.text)?;
        let comment = self.comment_mut(id)?;
        if comment.is_draft() {
            // The agent cannot know it.
            return Err(WorkError::CommentNotFound);
        }
        comment.replies.push(reply);
        Ok(())
    }

    /// Comments that a review by the user or by an agent sends. An agent does not send the drafts of the user.
    pub fn unsent(&self, by_user: bool) -> impl Iterator<Item = &WorkComment> {
        let comments = self.comments.iter();
        comments.filter(move |comment| !comment.sent && (by_user || !comment.is_draft()))
    }

    /// The work goes back to its agent, with all comments that it does not have.
    pub fn send_back(&mut self, by: MailAuthor, text: String) -> Result<(), WorkError> {
        let by_user = by == MailAuthor::User;
        let comments: Vec<CommentId> = self.unsent(by_user).map(|comment| comment.id).collect();
        if comments.is_empty() || !text.trim().is_empty() {
            check_text(&text)?;
        }
        for comment in &mut self.comments {
            comment.sent |= comments.contains(&comment.id);
        }
        self.state = WorkState::InProgress;
        self.notice = Some(WorkNotice::Returned { by, text, comments });
        Ok(())
    }

    /// Without the drafts of the user.
    pub fn json(&self, todo: TodoId) -> Value {
        let mut value = json!({
            key::TODO: todo,
            key::STATE: self.state,
            key::BRANCH: self.branch,
            key::TARGET: self.target,
        });
        if !self.summary.is_empty() {
            value[key::SUMMARY] = json!(self.summary);
        }
        let comments = self.comments.iter().filter(|comment| !comment.is_draft());
        value[key::COMMENTS] = comments.map(WorkComment::json).collect();
        value
    }
}

/// Whose changes the user or an agent wants to see.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkSource {
    Todo(TodoId),
    /// The open changes of the project folder.
    Project,
}

/// A part of the changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChangePart {
    /// Not committed.
    Open,
    Commit(String),
}

impl ChangePart {
    pub fn commit(&self) -> Option<&str> {
        match self {
            Self::Open => None,
            Self::Commit(id) => Some(id),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl ChangeKind {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }

    pub const fn letter(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
        }
    }
}

/// The number of changed lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCount {
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// From the top folder of the repository.
    pub path: PathBuf,
    /// The name before a rename.
    pub old_path: Option<PathBuf>,
    pub kind: ChangeKind,
    /// `None` for a binary file.
    pub lines: Option<LineCount>,
}

/// A path as a text. Git always uses slashes.
pub fn path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

impl FileChange {
    pub fn is_named(&self, file: &str) -> bool {
        let same = |path: &PathBuf| path.to_string_lossy() == file;
        same(&self.path) || self.old_path.as_ref().is_some_and(same)
    }

    pub fn json(&self) -> Value {
        let mut value = json!({
            key::PATH: path_text(&self.path),
            key::CHANGE: self.kind.id(),
        });
        if let Some(old) = &self.old_path {
            value[key::OLD_PATH] = json!(path_text(old));
        }
        if let Some(lines) = self.lines {
            value[key::ADDED] = json!(lines.added);
            value[key::REMOVED] = json!(lines.removed);
        }
        value
    }
}

/// The files of one commit, or the files that are not committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeEntry {
    pub part: ChangePart,
    /// The title of the commit.
    pub title: String,
    /// Unix time in seconds: of the commit, or of the newest file.
    pub at: i64,
    pub files: Vec<FileChange>,
}

/// All changes of a source. Open changes come first, then the newest commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub entries: Vec<ChangeEntry>,
}

impl Changes {
    pub fn lines(&self) -> LineCount {
        let files = self.entries.iter().flat_map(|entry| &entry.files);
        let mut sum = LineCount::default();
        for lines in files.filter_map(|file| file.lines) {
            sum.added += lines.added;
            sum.removed += lines.removed;
        }
        sum
    }

    /// The entry and the file that show a comment. A comment without its file goes to the first file.
    pub fn place(&self, place: &LinePlace) -> Option<(usize, usize)> {
        let file_in = |entry: &ChangeEntry| {
            let mut files = entry.files.iter();
            files.position(|file| file.is_named(&place.file))
        };
        let entries = || self.entries.iter().enumerate();
        let own = entries().find_map(|(index, entry)| {
            let same = entry.part.commit() == place.commit.as_deref();
            Some((index, file_in(entry).filter(|_| same)?))
        });
        own.or_else(|| entries().find_map(|(index, entry)| Some((index, file_in(entry)?))))
            .or_else(|| {
                let first = self
                    .entries
                    .iter()
                    .position(|entry| !entry.files.is_empty());
                first.map(|entry| (entry, 0))
            })
    }
}

/// How the user wants to see a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FileMode {
    #[default]
    Changes,
    /// The complete file. It cannot be changed here.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// The start of a changed part, or a text of Git.
    Note,
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

impl Line {
    /// The place for a comment on this line.
    pub fn place(&self) -> Option<(LineSide, u32)> {
        match self.kind {
            LineKind::Note => None,
            LineKind::Removed => self.old.map(|line| (LineSide::Old, line)),
            LineKind::Same | LineKind::Added => self.new.map(|line| (LineSide::New, line)),
        }
    }

    fn number(&self, side: LineSide) -> Option<u32> {
        match side {
            LineSide::Old => self.old,
            LineSide::New => self.new,
        }
    }
}

/// The text of a file or of its changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileLines {
    Binary,
    Lines(Vec<Line>),
}

const HUNK: &str = "@@ ";
const BINARY: &str = "Binary files ";
const MODES: [&str; 2] = ["old mode ", "new mode "];
/// Git looks at so many bytes to find a binary file.
const BINARY_CHECK: usize = 8000;

/// The first lines in `@@ -1,2 +3,4 @@`.
fn hunk_start(line: &str) -> Option<(u32, u32)> {
    let mut parts = line.strip_prefix(HUNK)?.split(' ');
    let mut number = |sign: char| {
        let range = parts.next()?.strip_prefix(sign)?;
        range.split(',').next()?.parse().ok()
    };
    Some((number('-')?, number('+')?))
}

/// The lines without the ends. A final newline makes no more line.
fn split_lines(data: &[u8]) -> impl Iterator<Item = String> {
    let data = data.strip_suffix(b"\n").unwrap_or(data);
    let lines = data.split(|byte| *byte == b'\n');
    lines.map(|line| String::from_utf8_lossy(line).into_owned())
}

impl FileLines {
    /// Read the output of `git diff` for one file.
    pub fn from_diff(data: &[u8]) -> Self {
        let mut lines = Vec::new();
        let (mut old, mut new) = (0, 0);
        let mut in_hunk = false;
        let next = |number: &mut u32| {
            let line = *number;
            *number += 1;
            Some(line)
        };
        if data.is_empty() {
            return Self::Lines(lines);
        }
        for text in split_lines(data) {
            if let Some(start) = hunk_start(&text) {
                (old, new) = start;
                in_hunk = true;
                lines.push(Line::note(text));
                continue;
            }
            if !in_hunk {
                if text.starts_with(BINARY) {
                    return Self::Binary;
                }
                if MODES.iter().any(|mode| text.starts_with(mode)) {
                    lines.push(Line::note(text));
                }
                continue;
            }
            let mut rest = text.chars();
            let line = match rest.next() {
                Some('+') => Line {
                    kind: LineKind::Added,
                    old: None,
                    new: next(&mut new),
                    text: rest.as_str().to_owned(),
                },
                Some('-') => Line {
                    kind: LineKind::Removed,
                    old: next(&mut old),
                    new: None,
                    text: rest.as_str().to_owned(),
                },
                // Git can leave out the space of an empty line.
                Some(' ') | None => Line {
                    kind: LineKind::Same,
                    old: next(&mut old),
                    new: next(&mut new),
                    text: rest.as_str().to_owned(),
                },
                Some('\\') => Line::note(rest.as_str().trim_start().to_owned()),
                // A rename of a file with a new type has two parts.
                Some(_) => {
                    in_hunk = false;
                    continue;
                }
            };
            lines.push(line);
        }
        Self::Lines(lines)
    }

    /// A complete file.
    pub fn from_file(data: &[u8]) -> Self {
        if data.iter().take(BINARY_CHECK).any(|byte| *byte == 0) {
            return Self::Binary;
        }
        if data.is_empty() {
            return Self::Lines(Vec::new());
        }
        let line = |(number, text)| Line {
            kind: LineKind::Same,
            old: None,
            new: Some(number),
            text,
        };
        Self::Lines((1..).zip(split_lines(data)).map(line).collect())
    }

    pub fn lines(&self) -> &[Line] {
        match self {
            Self::Binary => &[],
            Self::Lines(lines) => lines,
        }
    }

    /// The line of a comment: at its number if the text is the same there, else the nearest line with the text.
    pub fn find(&self, place: &LinePlace) -> Option<usize> {
        let lines = self.lines().iter().enumerate();
        let same = lines.filter_map(|(index, line)| {
            let number = line
                .number(place.side)
                .filter(|_| line.text == place.line_text)?;
            Some((number.abs_diff(place.line), index))
        });
        same.min().map(|(_, index)| index)
    }
}

impl Line {
    fn note(text: String) -> Self {
        Self {
            kind: LineKind::Note,
            old: None,
            new: None,
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::AgentId;

    const COMMIT: &str = "0123456789012345678901234567890123456789";

    fn todo(id: u32) -> TodoId {
        TodoId::new(id).unwrap()
    }

    fn place(line: u32, text: &str) -> LinePlace {
        LinePlace {
            file: "src/app.rs".into(),
            side: LineSide::New,
            line,
            line_text: text.into(),
            commit: None,
        }
    }

    fn ada() -> MailAuthor {
        MailAuthor::Agent {
            id: AgentId::FIRST,
            name: "Ada".into(),
        }
    }

    fn record() -> WorkRecord {
        WorkRecord::new("todo-4-a".into(), "main".into(), COMMIT.into())
    }

    #[test]
    fn a_branch_has_the_number_and_the_title() {
        let name = |title: &str, copy| branch_name(todo(4), title, copy);
        assert_eq!(name("Draw the clock", 1), "todo-4-draw-the-clock");
        assert_eq!(name("Draw the clock", 3), "todo-4-draw-the-clock-3");
        assert_eq!(name("  ../Fix: (a) \\ b!  ", 1), "todo-4-fix-a-b");
        assert_eq!(name("\u{4f60}\u{597d}", 1), "todo-4");
        assert_eq!(name("\u{4f60}\u{597d}", 2), "todo-4-2");
        let long = name(&"word ".repeat(30), 1);
        assert_eq!(long, "todo-4-word-word-word-word-word-word-word-word");
        assert_eq!(name(&"a".repeat(200), 1).len(), "todo-4-".len() + SLUG_MAX);
        for title in ["Draw", "\u{4f60}", "A/B..C"] {
            assert!(is_branch(&name(title, 2)));
        }
        for bad in ["main", "todo/../x", "todo-4 x", "", "-todo"] {
            assert!(!is_branch(bad), "{bad}");
        }
    }

    #[test]
    fn a_saved_work_must_agree_with_its_state() {
        let check = |change: fn(&mut WorkRecord)| {
            let mut work = record();
            change(&mut work);
            work.check()
        };
        assert_eq!(check(|_| ()), Ok(()));
        let bad: [fn(&mut WorkRecord); 6] = [
            |work| work.branch = "../x".into(),
            |work| work.target = "--force".into(),
            |work| work.base = "HEAD".into(),
            |work| work.state = WorkState::ReadyForReview,
            |work| {
                work.state = WorkState::Approved;
                work.head = Some(COMMIT.into());
            },
            |work| {
                work.landing = Some(Landing {
                    from: COMMIT.into(),
                    to: COMMIT.into(),
                    approval: Approval {
                        by: MailAuthor::User,
                        at: 1,
                        authority: None,
                    },
                });
            },
        ];
        for change in bad {
            assert!(check(change).unwrap_err().starts_with("work"));
        }
    }

    #[test]
    fn a_review_sends_the_comments_one_time() {
        let mut work = record();
        let user = work.add_comment(MailAuthor::User, 1, place(1, "a"), "Why?".into());
        let user = user.unwrap();
        let lead = work.add_comment(ada(), 2, place(2, "b"), "No".into());
        let lead = lead.unwrap();
        let empty = work.add_comment(ada(), 2, place(2, "b"), " \n".into());
        assert_eq!(empty, Err(WorkError::TextEmpty));

        // The agents do not see a draft of the user.
        assert_eq!(
            work.json(todo(4))[key::COMMENTS].as_array().unwrap().len(),
            1
        );
        let reply = || WorkReply {
            author: ada(),
            at: 3,
            text: "Done".into(),
        };
        assert_eq!(work.reply(user, reply()), Err(WorkError::CommentNotFound));
        assert_eq!(work.reply(lead, reply()), Ok(()));
        assert_eq!(
            work.change_comment(lead, None),
            Err(WorkError::CommentNotFound)
        );

        let mut by_lead = work.clone();
        by_lead.send_back(ada(), String::new()).unwrap();
        assert!(!by_lead.comment(user).unwrap().sent);
        assert!(by_lead.comment(lead).unwrap().sent);

        work.change_comment(user, Some("What?".into())).unwrap();
        work.send_back(MailAuthor::User, String::new()).unwrap();
        let Some(WorkNotice::Returned { comments, .. }) = &work.notice else {
            panic!("{:?}", work.notice);
        };
        assert_eq!(comments, &[user, lead]);
        assert_eq!(work.reply(user, reply()), Ok(()));
        assert_eq!(work.change_comment(user, None), Err(WorkError::CommentSent));
        // Now there is nothing to say.
        let error = work.send_back(MailAuthor::User, "\n".into());
        assert_eq!(error, Err(WorkError::TextEmpty));
    }

    #[test]
    fn a_diff_has_the_numbers_of_both_sides() {
        let diff = "diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n@@ -3,4 +3,4 @@ fn main() {\n same\n--- old\n+++ new\r\n\n end\n\\ No newline at end of file\n";
        let FileLines::Lines(lines) = FileLines::from_diff(diff.as_bytes()) else {
            panic!("binary");
        };
        let short: Vec<_> = lines
            .iter()
            .map(|line| (line.kind, line.old, line.new, line.text.as_str()))
            .collect();
        assert_eq!(
            short,
            [
                (LineKind::Note, None, None, "@@ -3,4 +3,4 @@ fn main() {"),
                (LineKind::Same, Some(3), Some(3), "same"),
                (LineKind::Removed, Some(4), None, "-- old"),
                (LineKind::Added, None, Some(4), "++ new\r"),
                (LineKind::Same, Some(5), Some(5), ""),
                (LineKind::Same, Some(6), Some(6), "end"),
                (LineKind::Note, None, None, "No newline at end of file"),
            ]
        );
        let binary = "diff --git a/b b/b\nBinary files a/b and b/b differ\n";
        assert_eq!(FileLines::from_diff(binary.as_bytes()), FileLines::Binary);
        let mode = "diff --git a/b b/b\nold mode 100644\nnew mode 100755\n";
        assert_eq!(FileLines::from_diff(mode.as_bytes()).lines().len(), 2);
        assert_eq!(FileLines::from_diff(b"").lines(), []);
    }

    #[test]
    fn a_file_has_its_lines() {
        let texts = |data: &[u8]| {
            let file = FileLines::from_file(data);
            let lines = file.lines().iter();
            lines.map(|line| line.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(texts(b""), [""; 0]);
        assert_eq!(texts(b"\n"), [""]);
        assert_eq!(texts(b"a\nb"), ["a", "b"]);
        assert_eq!(texts(b"a\n\n"), ["a", ""]);
        assert_eq!(FileLines::from_file(b"a\0"), FileLines::Binary);
    }

    #[test]
    fn a_comment_finds_its_line_again() {
        let file = FileLines::from_file(b"x\n}\ny\n}\nz\n");
        assert_eq!(file.find(&place(2, "}")), Some(1));
        assert_eq!(file.find(&place(5, "}")), Some(3));
        assert_eq!(file.find(&place(1, "gone")), None);
    }

    #[test]
    fn a_comment_goes_to_its_part_or_to_the_newest_one() {
        let entry = |part, files: &[&str]| ChangeEntry {
            part,
            title: String::new(),
            at: 0,
            files: files
                .iter()
                .map(|path| FileChange {
                    path: path.into(),
                    old_path: None,
                    kind: ChangeKind::Modified,
                    lines: None,
                })
                .collect(),
        };
        let commit = |id: &str| ChangePart::Commit(id.into());
        let changes = Changes {
            entries: vec![
                entry(ChangePart::Open, &["other"]),
                entry(commit("b"), &["x", "src/app.rs"]),
                entry(commit("a"), &["src/app.rs"]),
            ],
        };
        let at = |commit: Option<&str>, file: &str| {
            changes.place(&LinePlace {
                file: file.into(),
                commit: commit.map(str::to_owned),
                ..place(1, "")
            })
        };
        assert_eq!(at(Some("a"), "src/app.rs"), Some((2, 0)));
        assert_eq!(at(Some("gone"), "src/app.rs"), Some((1, 1)));
        assert_eq!(at(None, "src/app.rs"), Some((1, 1)));
        assert_eq!(at(None, "gone"), Some((0, 0)));
        assert_eq!(Changes::default().place(&place(1, "")), None);
    }
}
