//! The to-do tree of one floor.

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use crate::json;
use crate::mail::MailAuthor;
use crate::printer::PrinterView;
use crate::text::{has_control_characters, has_line_control_characters};
use crate::ticket::{
    Attachment, AttachmentView, NameError, NewAttachment, attachments, check_names,
};
use crate::work::{self, WorkRecord};

/// The only length limit of user text. It is a rule of the user interface.
pub const TITLE_MAX: usize = 256;
pub const TODOS_FILE: &str = "todos.json";
pub const VERSION: u32 = 1;
pub const ATTACHMENT_LIMIT: usize = 8;
pub const TODO_LIMIT: usize = 512;
pub const TAG_PATTERN: &str = "^[a-z0-9_-]+$";
const BACKLOG: &str = "backlog";

/// The keys of the to-do JSON that the agents see.
pub mod key {
    pub const ID: &str = "id";
    pub const TITLE: &str = "title";
    pub const DESCRIPTION: &str = "description";
    pub const PARENT: &str = "parent_id";
    pub const ASSIGNED: &str = "assigned_to";
    pub const STATUS: &str = "status";
    pub const PRIORITY: &str = "priority";
    pub const TAG: &str = "tag";
    pub const TAGS: &str = "tags";
    pub const ROOT: &str = "root_id";
    pub const RECURSIVE: &str = "recursive";
    pub const FILES: &str = "files";
    pub const FILE_IDS: &str = "file_ids";
    pub const PATHS: &str = "paths";
    pub const TASKS: &str = "tasks";
    pub const PROGRESS: &str = "progress";
    pub const COMPLETED: &str = "completed";
    pub const TOTAL: &str = "total";
    pub const ANCESTORS: &str = "ancestors";
    pub const SUBTASKS: &str = "subtasks";
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
    Blocked,
    Cancelled,
}

impl TodoStatus {
    pub const ALL: [Self; 5] = [
        Self::Pending,
        Self::InProgress,
        Self::Completed,
        Self::Blocked,
        Self::Cancelled,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::InProgress => "In progress",
            Self::Completed => "Completed",
            Self::Blocked => "Blocked",
            Self::Cancelled => "Cancelled",
        }
    }
}

impl fmt::Display for TodoStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for TodoStatus {
    type Err = TodoError;

    fn from_str(text: &str) -> Result<Self, TodoError> {
        Self::ALL
            .into_iter()
            .find(|status| status.id() == text)
            .ok_or(TodoError::Status)
    }
}

/// Sort in declaration order to show the highest priority first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPriority {
    Urgent,
    High,
    #[default]
    Normal,
    Low,
}

impl TodoPriority {
    pub const ALL: [Self; 4] = [Self::Urgent, Self::High, Self::Normal, Self::Low];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::High => "high",
            Self::Normal => "normal",
            Self::Low => "low",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Urgent => "Urgent",
            Self::High => "High",
            Self::Normal => "Normal",
            Self::Low => "Low",
        }
    }
}

impl FromStr for TodoPriority {
    type Err = TodoError;

    fn from_str(text: &str) -> Result<Self, TodoError> {
        Self::ALL
            .into_iter()
            .find(|priority| priority.id() == text)
            .ok_or(TodoError::Priority)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TodoError {
    #[error("A to-do can have at most {ATTACHMENT_LIMIT} attachments.")]
    FileLimit,
    #[error("A printer file can appear only once in a to-do.")]
    DuplicateFile,
    #[error("An attachment is missing from the printer.")]
    FileNotFound,
    #[error("Attachments require a to-do creation or update.")]
    AttachmentChange,
    #[error("Attachment not found: {0}.")]
    AttachmentNotFound(String),
    #[error(transparent)]
    Name(#[from] NameError),

    #[error("Missing title.")]
    TitleMissing,
    #[error("Invalid title: use at most {TITLE_MAX} UTF-8 bytes.")]
    TitleLength,
    #[error("Invalid title: the text is empty.")]
    TitleEmpty,
    #[error("Invalid title: use one line without control characters.")]
    TitleControl,
    #[error(
        "Invalid description: the only control characters allowed are newline, carriage return, and tab."
    )]
    DescriptionControl,
    #[error("Invalid status: use pending, in_progress, completed, blocked, or cancelled.")]
    Status,
    #[error("Invalid priority: use urgent, high, normal, or low.")]
    Priority,
    #[error("Invalid tag: use lowercase ASCII letters, digits, hyphens, or underscores.")]
    Tag,
    #[error("To-do not found in this project.")]
    NotFound,
    #[error(
        "To-do cannot be claimed. It must be pending, unassigned or assigned to you, and ready to start."
    )]
    NotClaimable,
    #[error("This to-do has subtasks. Confirm recursive deletion.")]
    HasSubtasks,
    #[error("Parent to-do not found in this project.")]
    ParentNotFound,
    #[error("Cannot add a subtask below a completed or cancelled to-do.")]
    ParentFinished,
    #[error("Project to-do limit reached.")]
    Limit,
    #[error("Assigned agent not found in this project.")]
    AssigneeNotFound,
    #[error("Could not save project to-dos.")]
    NotSaved,
    #[error("The work of to-do #{0} is not approved.")]
    WorkOpen(TodoId),
    #[error("The work of to-do #{0} goes into the project now.")]
    WorkLanding(TodoId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub completed: u32,
    pub total: u32,
}

impl Progress {
    fn add(&mut self, other: Self) {
        self.completed += other.completed;
        self.total += other.total;
    }

    fn json(self) -> Value {
        json!({key::COMPLETED: self.completed, key::TOTAL: self.total})
    }
}

/// A change recorded when it happens. Names and references survive removal of their targets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoEvent {
    pub at: i64,
    pub author: MailAuthor,
    pub kind: TodoEventKind,
}

/// The name and ID of an assignee when the assignment changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoAssignee {
    pub id: AgentId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TodoEventKind {
    Created,
    TicketLinked {
        ticket: TicketId,
    },
    StatusChanged {
        from: TodoStatus,
        to: TodoStatus,
    },
    PriorityChanged {
        from: TodoPriority,
        to: TodoPriority,
    },
    AssignmentChanged {
        from: Option<TodoAssignee>,
        to: Option<TodoAssignee>,
    },
    FileAttached {
        attachment: Attachment,
    },
    FileDetached {
        attachment: Attachment,
    },
    MailSent {
        mail: MailId,
        subject: String,
    },
    WorkStarted,
    WorkSubmitted,
    WorkSentBack,
    WorkApproved,
}

/// The saved fields of one to-do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoRecord {
    pub id: TodoId,
    pub title: String,
    pub status: TodoStatus,
    pub priority: TodoPriority,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<TodoId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<AgentId>,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<AgentId>,
    #[serde(default)]
    pub collapsed: bool,
    /// The work in its own copy of the project. `None`: it has no copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<TodoEvent>,
}

impl TodoRecord {
    /// Clear a departing agent's assignment, including in the saver before it removes the agent.
    pub fn unassign_departing(&mut self, agent: &TodoAssignee, at: i64) {
        if self.assigned_to == Some(agent.id) {
            self.assigned_to = None;
            self.history.push(TodoEvent {
                at,
                author: MailAuthor::User,
                kind: TodoEventKind::AssignmentChanged {
                    from: Some(agent.clone()),
                    to: None,
                },
            });
        }
    }
}

/// The saved form of a tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoFile {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_id: Option<TodoId>,
    pub collapsed: bool,
    pub tasks: Vec<TodoRecord>,
}

impl Default for TodoFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            last_id: None,
            collapsed: false,
            tasks: Vec::new(),
        }
    }
}

impl TodoFile {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("the to-do state has only string keys")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub record: TodoRecord,
    pub depth: u32,
    pub root: TodoId,
    /// Over the leaves of this subtree. A leaf counts itself.
    pub progress: Progress,
    child: Option<usize>,
    sibling: Option<usize>,
}

impl Todo {
    pub fn id(&self) -> TodoId {
        self.record.id
    }

    pub fn has_children(&self) -> bool {
        self.child.is_some()
    }

    /// The work that nobody approved.
    pub fn open_work(&self) -> Option<&WorkRecord> {
        self.record.work.as_ref().filter(|work| !work.is_approved())
    }
}

/// Sorted by ID. A parent always comes before its children.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoTree {
    tasks: Vec<Todo>,
    last_id: Option<TodoId>,
    first: Option<usize>,
    progress: Progress,
    pub collapsed: bool,
}

/// `None` keeps a field on update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoFields {
    pub files: Option<Vec<Attachment>>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<TodoStatus>,
    pub priority: Option<TodoPriority>,
    pub tags: Option<Vec<String>>,
    /// `Some(None)` removes the assignment.
    pub assigned_to: Option<Option<AgentId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TodoChange {
    Create {
        fields: TodoFields,
        parent: Option<TodoId>,
        created_by: Option<AgentId>,
    },
    Claim {
        id: TodoId,
        agent: AgentId,
    },
    Update {
        id: TodoId,
        fields: TodoFields,
    },
    Delete {
        id: TodoId,
        recursive: bool,
    },
    /// Open or close the subtasks on the screen.
    ToggleTask(TodoId),
    /// Open or close the whole list on the screen.
    ToggleSection,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoFilter {
    pub assigned_to: Option<Option<AgentId>>,
    pub parent_id: Option<Option<TodoId>>,
    pub root_id: Option<TodoId>,
    pub status: Option<TodoStatus>,
    pub priority: Option<TodoPriority>,
    pub tag: Option<String>,
}

pub fn check_tag(tag: &str) -> Result<(), TodoError> {
    if !tag.is_empty()
        && tag.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        Ok(())
    } else {
        Err(TodoError::Tag)
    }
}

/// Check a title. The user interface can call this before it sends a change.
pub fn check_title(title: &str) -> Result<(), TodoError> {
    if title.len() > TITLE_MAX {
        Err(TodoError::TitleLength)
    } else if title.trim_matches([' ', '\t']).is_empty() {
        Err(TodoError::TitleEmpty)
    } else if has_line_control_characters(title) {
        Err(TodoError::TitleControl)
    } else {
        Ok(())
    }
}

pub fn check_description(description: &str) -> Result<(), TodoError> {
    if has_control_characters(description) {
        Err(TodoError::DescriptionControl)
    } else {
        Ok(())
    }
}

impl TodoTree {
    pub fn parse(
        data: &[u8],
        has_agent: impl Fn(AgentId) -> bool,
        has_file: impl Fn(FileId) -> bool,
    ) -> Result<Self, String> {
        json::check_version(data, VERSION)?;
        let file: TodoFile = json::parse(data)?;
        for (index, task) in file.tasks.iter().enumerate() {
            if task.assigned_to.is_some_and(|agent| !has_agent(agent)) {
                return Err(format!(
                    "tasks[{index}] (to-do #{}): assigned_to is not an agent",
                    task.id
                ));
            }
            if let Some(file) = task
                .files
                .iter()
                .position(|attachment| !has_file(attachment.file))
            {
                return Err(format!(
                    "tasks[{index}].files[{file}] (to-do #{}): unknown printer file",
                    task.id
                ));
            }
        }
        Self::load(file)
    }

    pub fn files(&self) -> impl Iterator<Item = FileId> + '_ {
        self.tasks
            .iter()
            .flat_map(|task| task.record.files.iter().map(|attachment| attachment.file))
    }

    /// Read a saved tree. The error names the to-do and the problem.
    pub fn load(file: TodoFile) -> Result<Self, String> {
        if file.version != VERSION {
            return Err(format!(
                "version: {} is not supported. Use {VERSION}.",
                file.version
            ));
        }
        if file.tasks.len() > TODO_LIMIT {
            return Err(format!("tasks has more than {TODO_LIMIT} to-dos"));
        }
        let mut tree = Self {
            last_id: file.last_id,
            collapsed: file.collapsed,
            ..Self::default()
        };
        for (index, record) in file.tasks.into_iter().enumerate() {
            let error = |problem: &str| format!("tasks[{index}] (to-do #{}): {problem}", record.id);
            if tree
                .tasks
                .last()
                .is_some_and(|previous| previous.id() >= record.id)
            {
                return Err(error("id is not in increasing order"));
            }
            if Some(record.id) > tree.last_id {
                return Err(error("id is greater than last_id"));
            }
            if record
                .parent_id
                .is_some_and(|parent| tree.index(parent).is_none())
            {
                return Err(error("parent_id does not name an earlier to-do"));
            }
            check_title(&record.title)
                .and_then(|()| check_description(&record.description))
                .map_err(|problem| error(&problem.to_string()))?;
            let mut tags = HashSet::new();
            for tag in &record.tags {
                check_tag(tag).map_err(|problem| error(&format!("tags: {problem}")))?;
                if !tags.insert(tag) {
                    return Err(error("tags: duplicate tag"));
                }
            }
            check_files(&record.files).map_err(|problem| error(&format!("files: {problem}")))?;
            let work = record.work.as_ref().map_or(Ok(()), WorkRecord::check);
            work.map_err(error)?;
            tree.tasks.push(Todo::new(record));
        }
        tree.rebuild();
        Ok(tree)
    }

    pub fn save(&self) -> TodoFile {
        TodoFile {
            version: VERSION,
            last_id: self.last_id,
            collapsed: self.collapsed,
            tasks: self.tasks.iter().map(|task| task.record.clone()).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    pub fn progress(&self) -> Progress {
        self.progress
    }

    fn index(&self, id: TodoId) -> Option<usize> {
        self.tasks.binary_search_by_key(&id, Todo::id).ok()
    }

    pub fn get(&self, id: TodoId) -> Option<&Todo> {
        self.index(id).map(|index| &self.tasks[index])
    }

    fn parent(&self, task: &Todo) -> Option<&Todo> {
        task.record.parent_id.and_then(|id| self.get(id))
    }

    /// From the direct parent to the root.
    pub fn ancestors<'a>(&'a self, task: &'a Todo) -> impl Iterator<Item = &'a Todo> {
        std::iter::successors(self.parent(task), |task| self.parent(task))
    }

    pub fn children(&self, task: &Todo) -> impl Iterator<Item = &Todo> {
        self.siblings(task.child)
    }

    pub fn roots(&self) -> impl Iterator<Item = &Todo> {
        self.siblings(self.first)
    }

    fn siblings(&self, first: Option<usize>) -> impl Iterator<Item = &Todo> {
        std::iter::successors(first.map(|i| &self.tasks[i]), |task| {
            task.sibling.map(|i| &self.tasks[i])
        })
    }

    /// The next task in tree order. `None` starts at the first task.
    fn next(&self, task: Option<&Todo>) -> Option<&Todo> {
        let Some(mut task) = task else {
            return self.first.map(|index| &self.tasks[index]);
        };
        if let Some(child) = task.child {
            return Some(&self.tasks[child]);
        }
        loop {
            if let Some(sibling) = task.sibling {
                return Some(&self.tasks[sibling]);
            }
            task = self.get(task.record.parent_id?)?;
        }
    }

    /// All tasks in tree order.
    pub fn walk(&self) -> impl Iterator<Item = &Todo> {
        std::iter::successors(self.next(None), |task| self.next(Some(task)))
    }

    /// An agent can claim unassigned work, and work that is already assigned to it.
    fn claimable(&self, task: &Todo, agent: AgentId) -> bool {
        let open = |status| matches!(status, TodoStatus::Pending | TodoStatus::InProgress);
        task.record.assigned_to.is_none_or(|owner| owner == agent)
            && task.record.status == TodoStatus::Pending
            && !task.has_children()
            && self
                .ancestors(task)
                .all(|parent| open(parent.record.status))
    }

    /// The next task for an idle agent: its own work first, then unassigned work if that is allowed.
    pub fn claim_candidate(&self, agent: AgentId, unassigned: bool) -> Option<TodoId> {
        let own = |task: &&Todo| task.record.assigned_to == Some(agent);
        if self
            .tasks
            .iter()
            .filter(own)
            .any(|task| task.record.status == TodoStatus::InProgress)
        {
            return None;
        }
        let backlog = |task: &Todo| task.record.tags.iter().any(|tag| tag == BACKLOG);
        self.tasks
            .iter()
            .filter(|task| unassigned || own(task))
            .filter(|task| self.claimable(task, agent))
            .filter(|task| !backlog(task) && !self.ancestors(task).any(backlog))
            .min_by_key(|task| (!own(task), task.record.priority, task.id()))
            .map(Todo::id)
    }

    fn rebuild(&mut self) {
        self.first = None;
        self.progress = Progress::default();
        for index in 0..self.tasks.len() {
            let parent = self
                .parent(&self.tasks[index])
                .map(|parent| (parent.depth + 1, parent.root));
            let task = &mut self.tasks[index];
            (task.depth, task.root) = parent.unwrap_or((0, task.record.id));
            (task.child, task.sibling, task.progress) = (None, None, Progress::default());
        }
        for index in (0..self.tasks.len()).rev() {
            let parent = self.tasks[index]
                .record
                .parent_id
                .and_then(|id| self.index(id));
            let task = &mut self.tasks[index];
            if task.child.is_none() {
                let completed = u32::from(task.record.status == TodoStatus::Completed);
                task.progress = Progress {
                    completed,
                    total: 1,
                };
            }
            let progress = task.progress;
            let (first, sum) = match parent {
                Some(parent) => {
                    let parent = &mut self.tasks[parent];
                    (&mut parent.child, &mut parent.progress)
                }
                None => (&mut self.first, &mut self.progress),
            };
            sum.add(progress);
            let sibling = first.replace(index);
            self.tasks[index].sibling = sibling;
        }
    }

    /// Apply one change. The tree does not change on an error.
    /// The result is the changed to-do, or `None` for the whole section.
    pub fn apply(&mut self, change: TodoChange) -> Result<Option<TodoId>, TodoError> {
        let find = |tree: &Self, id| tree.index(id).ok_or(TodoError::NotFound);
        match change {
            TodoChange::ToggleSection => {
                self.collapsed = !self.collapsed;
                Ok(None)
            }
            TodoChange::ToggleTask(id) => {
                let index = find(self, id)?;
                let record = &mut self.tasks[index].record;
                record.collapsed = !record.collapsed;
                Ok(Some(id))
            }
            TodoChange::Claim { id, agent } => {
                let index = find(self, id)?;
                if !self.claimable(&self.tasks[index], agent) {
                    return Err(TodoError::NotClaimable);
                }
                let record = &mut self.tasks[index].record;
                record.assigned_to = Some(agent);
                record.status = TodoStatus::InProgress;
                Ok(Some(id))
            }
            TodoChange::Delete { id, recursive } => {
                let index = find(self, id)?;
                if self.tasks[index].has_children() && !recursive {
                    return Err(TodoError::HasSubtasks);
                }
                let mut deleted = vec![id];
                // Parents come before their children, so one pass finds the whole subtree.
                self.tasks.retain(|task| {
                    let below = task
                        .record
                        .parent_id
                        .is_some_and(|parent| deleted.contains(&parent));
                    if below {
                        deleted.push(task.id());
                    }
                    !below && task.id() != id
                });
                self.rebuild();
                Ok(Some(id))
            }
            TodoChange::Update { id, fields } => {
                let index = find(self, id)?;
                fields.check()?;
                let completes = fields.status == Some(TodoStatus::Completed);
                if completes && self.tasks[index].open_work().is_some() {
                    return Err(TodoError::WorkOpen(id));
                }
                fields.write(&mut self.tasks[index].record);
                self.rebuild();
                Ok(Some(id))
            }
            TodoChange::Create {
                fields,
                parent,
                created_by,
            } => {
                if fields.title.is_none() {
                    return Err(TodoError::TitleMissing);
                }
                fields.check()?;
                let above = parent
                    .map(|id| self.index(id).ok_or(TodoError::ParentNotFound))
                    .transpose()?;
                if let Some(above) = above {
                    let above = &self.tasks[above];
                    let finished = |task: &Todo| {
                        matches!(
                            task.record.status,
                            TodoStatus::Completed | TodoStatus::Cancelled
                        )
                    };
                    // Nobody would start new work below finished work.
                    if finished(above) || self.ancestors(above).any(finished) {
                        return Err(TodoError::ParentFinished);
                    }
                }
                let id = TodoId::after(self.last_id)
                    .filter(|_| self.tasks.len() < TODO_LIMIT)
                    .ok_or(TodoError::Limit)?;
                let mut record = TodoRecord {
                    id,
                    title: String::new(),
                    status: TodoStatus::Pending,
                    priority: TodoPriority::default(),
                    tags: Vec::new(),
                    parent_id: parent,
                    assigned_to: None,
                    description: String::new(),
                    created_by,
                    collapsed: false,
                    work: None,
                    files: Vec::new(),
                    history: Vec::new(),
                };
                fields.write(&mut record);
                self.last_id = Some(id);
                self.collapsed = false;
                if let Some(above) = above {
                    self.tasks[above].record.collapsed = false;
                }
                self.tasks.push(Todo::new(record));
                self.rebuild();
                Ok(Some(id))
            }
        }
    }

    /// Change the work of a to-do, and what depends on it.
    pub fn edit(
        &mut self,
        id: TodoId,
        change: impl FnOnce(&mut TodoRecord),
    ) -> Result<(), TodoError> {
        let index = self.index(id).ok_or(TodoError::NotFound)?;
        change(&mut self.tasks[index].record);
        self.rebuild();
        Ok(())
    }

    /// All to-dos in the order of their IDs.
    pub fn iter(&self) -> impl Iterator<Item = &Todo> {
        self.tasks.iter()
    }

    /// The to-do and all to-dos below it.
    pub fn subtree(&self, id: TodoId) -> impl Iterator<Item = &Todo> {
        let is_below =
            move |task: &Todo| task.id() == id || self.ancestors(task).any(|task| task.id() == id);
        self.tasks.iter().filter(move |task| is_below(task))
    }

    /// Record a change without rebuilding the tree.
    pub fn record_events(&mut self, id: TodoId, events: impl IntoIterator<Item = TodoEvent>) {
        if let Some(index) = self.index(id) {
            self.tasks[index].record.history.extend(events);
        }
    }

    /// Remove an agent from all its to-dos.
    pub fn unassign(&mut self, agent: &TodoAssignee, at: i64) {
        for task in &mut self.tasks {
            task.record.unassign_departing(agent, at);
        }
    }

    /// The form of one to-do in tool results. `detail` adds the description and the related to-dos.
    pub fn json(&self, task: &Todo, detail: bool) -> Value {
        self.entry_json(task, detail, None)
    }

    pub fn entry_json(&self, task: &Todo, detail: bool, printer: Option<&PrinterView>) -> Value {
        let mut value = task.entry(printer);
        value[key::PROGRESS] = task.progress.json();
        if detail {
            value[key::DESCRIPTION] = json!(task.record.description);
            value[key::ANCESTORS] = self
                .ancestors(task)
                .map(|task| task.entry(printer))
                .collect();
            value[key::SUBTASKS] = self
                .children(task)
                .map(|child| self.entry_json(child, false, printer))
                .collect();
        }
        value
    }

    pub fn list_json(&self, filter: TodoFilter, printer: &PrinterView) -> Value {
        let matches = |task: &&Todo| {
            filter
                .assigned_to
                .is_none_or(|agent| task.record.assigned_to == agent)
                && filter
                    .parent_id
                    .is_none_or(|parent| task.record.parent_id == parent)
                && filter.root_id.is_none_or(|root| task.root == root)
                && filter
                    .status
                    .is_none_or(|status| task.record.status == status)
                && filter
                    .priority
                    .is_none_or(|priority| task.record.priority == priority)
                && filter
                    .tag
                    .as_ref()
                    .is_none_or(|tag| task.record.tags.contains(tag))
        };
        let tasks: Value = self
            .walk()
            .filter(matches)
            .map(|task| task.entry(Some(printer)))
            .collect();
        json!({key::TASKS: tasks, key::PROGRESS: self.progress.json()})
    }
}

fn check_files(files: &[Attachment]) -> Result<(), TodoError> {
    if files.len() > ATTACHMENT_LIMIT {
        return Err(TodoError::FileLimit);
    }
    check_names(files.iter().map(|file| file.name.as_str()))?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoTarget {
    New { parent: Option<TodoId> },
    Todo(TodoId),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoForm {
    pub fields: TodoFields,
    pub attach: Vec<NewAttachment>,
    pub detach: Vec<String>,
}

impl TodoForm {
    pub fn check(&self, present: &[Attachment]) -> Result<(), TodoError> {
        if let Some(name) = self
            .detach
            .iter()
            .find(|name| !present.iter().any(|file| file.name == **name))
        {
            return Err(TodoError::AttachmentNotFound(name.clone()));
        }
        let stays = present
            .iter()
            .filter(|file| !self.detach.contains(&file.name));
        if stays.clone().count() + self.attach.len() > ATTACHMENT_LIMIT {
            return Err(TodoError::FileLimit);
        }
        let new = self.attach.iter().map(|file| file.name.as_str());
        check_names(stays.map(|file| file.name.as_str()).chain(new))?;
        self.fields.check()
    }

    /// Build a change after the Printer supplies the IDs of the new attachments.
    pub fn change(
        mut self,
        target: TodoTarget,
        present: &[Attachment],
        ids: Vec<FileId>,
        created_by: Option<AgentId>,
    ) -> TodoChange {
        let stays = present
            .iter()
            .filter(|file| !self.detach.contains(&file.name))
            .cloned();
        self.fields.files = Some(stays.chain(attachments(self.attach, ids)).collect());
        match target {
            TodoTarget::New { parent } => TodoChange::Create {
                fields: self.fields,
                parent,
                created_by,
            },
            TodoTarget::Todo(id) => TodoChange::Update {
                id,
                fields: self.fields,
            },
        }
    }
}

impl TodoFields {
    fn check(&self) -> Result<(), TodoError> {
        self.title.as_deref().map_or(Ok(()), check_title)?;
        self.description
            .as_deref()
            .map_or(Ok(()), check_description)?;
        if let Some(files) = &self.files {
            check_files(files)?;
        }
        for tag in self.tags.iter().flatten() {
            check_tag(tag)?;
        }
        Ok(())
    }

    fn write(self, record: &mut TodoRecord) {
        if let Some(files) = self.files {
            record.files = files;
        }
        if let Some(title) = self.title {
            record.title = title;
        }
        if let Some(description) = self.description {
            record.description = description;
        }
        if let Some(status) = self.status {
            record.status = status;
        }
        if let Some(priority) = self.priority {
            record.priority = priority;
        }
        if let Some(mut tags) = self.tags {
            let mut seen = HashSet::new();
            tags.retain(|tag| seen.insert(tag.clone()));
            record.tags = tags;
        }
        if let Some(agent) = self.assigned_to {
            record.assigned_to = agent;
        }
    }
}

impl Todo {
    fn new(record: TodoRecord) -> Self {
        let root = record.id;
        Self {
            record,
            depth: 0,
            root,
            progress: Progress::default(),
            child: None,
            sibling: None,
        }
    }

    fn entry(&self, printer: Option<&PrinterView>) -> Value {
        let record = &self.record;
        let mut value = json!({
            key::ID: record.id,
            key::TITLE: record.title,
            key::STATUS: record.status,
            key::PRIORITY: record.priority,
            key::TAGS: record.tags,
            key::FILES: record.files.iter().map(|file| file.file).collect::<Vec<_>>(),
        });
        if let Some(printer) = printer {
            value[key::FILES] = record
                .files
                .iter()
                .filter_map(|file| file.view(printer))
                .map(|file| AttachmentView::json(&file))
                .collect();
        }
        if let Some(parent) = record.parent_id {
            value[key::PARENT] = json!(parent);
        }
        if let Some(agent) = record.assigned_to {
            value[key::ASSIGNED] = json!(agent);
        }
        if let Some(work) = &record.work {
            value[work::key::WORK] = json!(work.state);
        }
        value
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_todo_records_load_with_empty_history() {
        let json =
            r#"{"id":1,"title":"Existing","status":"pending","priority":"normal","tags":[]}"#;
        let mut record: TodoRecord = serde_json::from_str(json).unwrap();
        assert!(record.history.is_empty());
        record.history.push(TodoEvent {
            at: 123,
            author: MailAuthor::User,
            kind: TodoEventKind::Created,
        });
        let saved = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<TodoRecord>(&saved).unwrap(), record);
    }

    use super::*;

    fn id(value: u32) -> TodoId {
        TodoId::new(value).unwrap()
    }

    fn agent(value: u32) -> AgentId {
        AgentId::new(value).unwrap()
    }

    fn create(tree: &mut TodoTree, title: &str, parent: Option<u32>) -> TodoId {
        let fields = TodoFields {
            title: Some(title.into()),
            ..TodoFields::default()
        };
        let change = TodoChange::Create {
            fields,
            parent: parent.map(id),
            created_by: None,
        };
        tree.apply(change).unwrap().unwrap()
    }

    fn set(tree: &mut TodoTree, todo: TodoId, status: TodoStatus) {
        let fields = TodoFields {
            status: Some(status),
            ..TodoFields::default()
        };
        tree.apply(TodoChange::Update { id: todo, fields }).unwrap();
    }

    fn assign(tree: &mut TodoTree, todo: TodoId, owner: u32) {
        let fields = TodoFields {
            assigned_to: Some(Some(agent(owner))),
            ..TodoFields::default()
        };
        tree.apply(TodoChange::Update { id: todo, fields }).unwrap();
    }

    /// 1 (2 (4), 3), 5
    fn sample() -> TodoTree {
        let mut tree = TodoTree::default();
        create(&mut tree, "Release", None);
        create(&mut tree, "Tests", Some(1));
        create(&mut tree, "Notes", Some(1));
        create(&mut tree, "Unit tests", Some(2));
        create(&mut tree, "Other", None);
        tree
    }

    fn ids<'a>(tasks: impl Iterator<Item = &'a Todo>) -> Vec<u32> {
        tasks.map(|task| task.id().get()).collect()
    }

    #[test]
    fn the_walk_follows_the_tree() {
        let tree = sample();
        assert_eq!(ids(tree.walk()), [1, 2, 4, 3, 5]);
        assert_eq!(ids(tree.roots()), [1, 5]);
        assert_eq!(tree.get(id(4)).unwrap().depth, 2);
        assert_eq!(tree.get(id(4)).unwrap().root, id(1));
    }

    #[test]
    fn progress_counts_leaves() {
        let mut tree = sample();
        set(&mut tree, id(4), TodoStatus::Completed);
        assert_eq!(
            tree.progress(),
            Progress {
                completed: 1,
                total: 3
            }
        );
        assert_eq!(
            tree.get(id(2)).unwrap().progress,
            Progress {
                completed: 1,
                total: 1
            }
        );
        assert_eq!(
            tree.get(id(1)).unwrap().progress,
            Progress {
                completed: 1,
                total: 2
            }
        );
    }

    #[test]
    fn claims_need_an_open_leaf() {
        let mut tree = sample();
        let claim = |tree: &mut TodoTree, todo, owner| {
            tree.apply(TodoChange::Claim {
                id: id(todo),
                agent: agent(owner),
            })
        };
        assert_eq!(claim(&mut tree, 2, 1), Err(TodoError::NotClaimable));
        assert_eq!(claim(&mut tree, 9, 1), Err(TodoError::NotFound));
        set(&mut tree, id(1), TodoStatus::Blocked);
        assert_eq!(claim(&mut tree, 4, 1), Err(TodoError::NotClaimable));
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(5)));
        set(&mut tree, id(1), TodoStatus::InProgress);
        assert_eq!(claim(&mut tree, 4, 1), Ok(Some(id(4))));
        assert_eq!(
            tree.claim_candidate(agent(1), true),
            None,
            "one to-do at a time"
        );
        assert_eq!(claim(&mut tree, 4, 2), Err(TodoError::NotClaimable));
    }

    #[test]
    fn own_work_comes_first() {
        let mut tree = sample();
        assign(&mut tree, id(5), 2);
        assert_eq!(tree.claim_candidate(agent(2), true), Some(id(5)));
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(3)));
        assert_eq!(tree.claim_candidate(agent(1), false), None);
        tree.unassign(
            &TodoAssignee {
                id: agent(2),
                name: "Ada".into(),
            },
            123,
        );
        assert_eq!(tree.claim_candidate(agent(2), false), None);
    }

    #[test]
    fn deletion_needs_a_confirmation_for_subtasks() {
        let mut tree = sample();
        let delete = |recursive| TodoChange::Delete {
            id: id(1),
            recursive,
        };
        assert_eq!(tree.apply(delete(false)), Err(TodoError::HasSubtasks));
        tree.apply(delete(true)).unwrap();
        assert_eq!(ids(tree.walk()), [5]);
        assert_eq!(
            create(&mut tree, "New", None),
            id(6),
            "an ID is never used again"
        );
    }

    #[test]
    fn creation_is_checked_and_opens_the_parent() {
        let mut tree = sample();
        tree.apply(TodoChange::ToggleTask(id(1))).unwrap();
        tree.apply(TodoChange::ToggleSection).unwrap();
        create(&mut tree, "More", Some(1));
        assert!(!tree.collapsed && !tree.get(id(1)).unwrap().record.collapsed);
        set(&mut tree, id(1), TodoStatus::Cancelled);
        let with = |title: &str, parent| TodoChange::Create {
            fields: TodoFields {
                title: Some(title.into()),
                ..TodoFields::default()
            },
            parent,
            created_by: None,
        };
        for (title, parent, error) in [
            ("x", Some(id(4)), TodoError::ParentFinished),
            ("x", Some(id(99)), TodoError::ParentNotFound),
            (" \t", None, TodoError::TitleEmpty),
            ("a\nb", None, TodoError::TitleControl),
            (&"\u{e9}".repeat(129), None, TodoError::TitleLength),
        ] {
            assert_eq!(tree.apply(with(title, parent)), Err(error));
        }
        while tree.len() < TODO_LIMIT {
            create(&mut tree, "Fill", None);
        }
        assert_eq!(tree.apply(with("x", None)), Err(TodoError::Limit));
    }

    #[test]
    fn a_saved_tree_loads_and_errors_name_the_record() {
        let mut tree = sample();
        assign(&mut tree, id(3), 2);
        let text = serde_json::to_string(&tree.save()).unwrap();
        assert_eq!(
            TodoTree::load(serde_json::from_str(&text).unwrap()),
            Ok(tree.clone())
        );
        let mut file = tree.save();
        file.tasks[3].parent_id = Some(id(5));
        let error = TodoTree::load(file).unwrap_err();
        assert_eq!(
            error,
            "tasks[3] (to-do #4): parent_id does not name an earlier to-do"
        );
        let mut file = tree.save();
        file.last_id = Some(id(4));
        assert!(TodoTree::load(file).unwrap_err().contains("to-do #5"));
    }

    #[test]
    fn automatic_pickup_respects_backlog_assignment_priority_and_id() {
        let mut tree = sample();
        let update = |tree: &mut TodoTree, number, priority, tags| {
            tree.apply(TodoChange::Update {
                id: id(number),
                fields: TodoFields {
                    priority: Some(priority),
                    tags,
                    ..TodoFields::default()
                },
            })
            .unwrap();
        };
        update(&mut tree, 4, TodoPriority::Urgent, None);
        update(&mut tree, 5, TodoPriority::Urgent, None);
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(4)));
        assign(&mut tree, id(3), 1);
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(3)));
        update(
            &mut tree,
            3,
            TodoPriority::Normal,
            Some(vec![BACKLOG.into()]),
        );
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(4)));
        update(
            &mut tree,
            1,
            TodoPriority::Normal,
            Some(vec![BACKLOG.into()]),
        );
        assert_eq!(tree.claim_candidate(agent(1), false), None);
        assert_eq!(tree.claim_candidate(agent(1), true), Some(id(5)));
        assert_eq!(
            tree.apply(TodoChange::Claim {
                id: id(4),
                agent: agent(1),
            }),
            Ok(Some(id(4)))
        );
    }

    #[test]
    fn agents_see_entries_with_relations() {
        let mut tree = sample();
        assign(&mut tree, id(4), 2);
        assert_eq!(
            tree.json(tree.get(id(2)).unwrap(), true),
            json!({
                "id": 2, "title": "Tests", "status": "pending", "parent_id": 1,
                "priority": "normal", "tags": [], "files": [],
                "progress": {"completed": 0, "total": 1}, "description": "",
                "ancestors": [{"id": 1, "title": "Release", "status": "pending",
                               "priority": "normal", "tags": [], "files": []}],
                "subtasks": [{"id": 4, "title": "Unit tests", "status": "pending", "parent_id": 2,
                              "priority": "normal", "tags": [], "files": [],
                              "assigned_to": 2, "progress": {"completed": 0, "total": 1}}],
            })
        );
        let list = |filter| {
            tree.list_json(filter, &PrinterView::default())["tasks"]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(list(TodoFilter::default()), 5);
        assert_eq!(
            list(TodoFilter {
                root_id: Some(id(1)),
                ..TodoFilter::default()
            }),
            4
        );
        assert_eq!(
            list(TodoFilter {
                parent_id: Some(None),
                ..TodoFilter::default()
            }),
            2
        );
        assert_eq!(
            list(TodoFilter {
                assigned_to: Some(Some(agent(2))),
                ..TodoFilter::default()
            }),
            1
        );
        assert_eq!(
            list(TodoFilter {
                assigned_to: Some(None),
                ..TodoFilter::default()
            }),
            4
        );
    }

    #[test]
    fn a_todo_with_open_work_cannot_be_completed() {
        let mut tree = TodoTree::default();
        for parent in [None, Some(id(1)), None] {
            let fields = TodoFields {
                title: Some("Draw".into()),
                ..TodoFields::default()
            };
            let change = TodoChange::Create {
                fields,
                parent,
                created_by: None,
            };
            tree.apply(change).unwrap();
        }
        let commit = "a".repeat(40);
        let work = WorkRecord::new("todo-2-draw".into(), "main".into(), commit.clone());
        let set = |work: WorkRecord| |record: &mut TodoRecord| record.work = Some(work);
        tree.edit(id(2), set(work.clone())).unwrap();
        assert_eq!(tree.edit(id(9), |_| ()), Err(TodoError::NotFound));

        let complete = |tree: &mut TodoTree| {
            let fields = TodoFields {
                status: Some(TodoStatus::Completed),
                ..TodoFields::default()
            };
            tree.apply(TodoChange::Update { id: id(2), fields })
        };
        assert_eq!(complete(&mut tree), Err(TodoError::WorkOpen(id(2))));
        let below: Vec<_> = tree.subtree(id(1)).map(Todo::id).collect();
        assert_eq!(below, [id(1), id(2)]);
        let detail = tree.json(tree.get(id(2)).unwrap(), false);
        assert_eq!(detail["work"], "in_progress");

        // The saved form gives the same tree again, and a wrong work is an error.
        assert_eq!(TodoTree::load(tree.save()).unwrap(), tree);
        let wrong = WorkRecord::new("main".into(), "main".into(), commit.clone());
        let mut file = tree.save();
        file.tasks[1].work = Some(wrong);
        let error = TodoTree::load(file).unwrap_err();
        assert!(
            error.starts_with("tasks[1] (to-do #2): work.branch"),
            "{error}"
        );

        let approved = WorkRecord {
            state: work::WorkState::Approved,
            head: Some(commit),
            approval: Some(work::Approval {
                by: crate::mail::MailAuthor::User,
                at: 1,
                authority: None,
            }),
            ..work
        };
        tree.edit(id(2), set(approved)).unwrap();
        assert_eq!(complete(&mut tree), Ok(Some(id(2))));
    }
}
