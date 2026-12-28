//! The printer of one floor: the store for all files that get into the office. `printer.json` is its index.
//! Office has its own copy of each file, so a change of the original has no effect.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use crate::json;
use crate::mail::MailList;
use crate::text::prefix;
use crate::ticket::TicketList;

use crate::todo::TodoTree;

pub const PRINTER_FILE: &str = "printer.json";

pub const VERSION: u32 = 2;
/// In the state folder of the floor. It has the copies.
pub const FILES_FOLDER: &str = "files";
/// A file that nothing uses goes away after this time.
pub const RETENTION_SECONDS: i64 = 24 * 60 * 60;
/// The end of the name of a copy that is not complete.
const PART_SUFFIX: &str = ".part";
/// Between the ID and the name of a copy.
const ID_END: char = '-';
/// Shorter than the limit of the file systems, so that an ID or a number still fits.
const NAME_MAX: usize = 200;
/// The name of a file without a usable name.
const NO_NAME: &str = "file";
/// SHA-256 as text.
const HASH_LENGTH: usize = 64;

/// The keys of the file JSON that the agents see.
pub mod key {
    pub const ID: &str = "id";
    pub const NAME: &str = "name";
    pub const PATH: &str = "path";
    pub const ORIGINAL: &str = "original_path";
    pub const SIZE: &str = "size";
    pub const SOURCE: &str = "source";
    pub const AGENT: &str = "agent_id";
    pub const AGENT_NAME: &str = "agent_name";
    pub const ADDED: &str = "added_at";
    pub const KEPT: &str = "kept";
    pub const EXPIRES: &str = "expires_at";
    pub const TICKETS: &str = "ticket_ids";
    pub const MAILS: &str = "mail_ids";
    pub const TODOS: &str = "todo_ids";
    pub const FILES: &str = "files";
}

/// Who added a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOwner {
    User,
    /// The name supplied by the source of a file.
    Source(String),
    /// The name stays when the agent leaves.
    Agent {
        id: AgentId,
        name: String,
    },
}

impl FileOwner {
    pub const fn id(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Source(_) => "external",
            Self::Agent { .. } => "agent",
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::User => "You",
            Self::Source(name) => name,
            Self::Agent { name, .. } => name,
        }
    }
}

/// An entry of the printer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredFile {
    pub id: FileId,
    /// The name of the original.
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// SHA-256 of the content.
    pub hash: String,
    pub owner: FileOwner,
    /// Unix time in seconds. An agent can add the same file again.
    pub at: i64,
    /// The original. An image of the clipboard has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// It stays also without a use.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    /// Since when nothing uses it. `None` while something uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dangling_since: Option<i64>,
}

impl StoredFile {
    /// The name of the copy in the folder. The ID is always different, so two copies never have the same name.
    pub fn copy_name(&self) -> String {
        format!("{}{ID_END}{}", self.id, safe_name(&self.name))
    }

    /// When it goes away. `None`: it stays.
    pub fn expires_at(&self) -> Option<i64> {
        let since = self.dangling_since.filter(|_| !self.kept)?;
        Some(since.saturating_add(RETENTION_SECONDS))
    }

    /// The same file of the same agent, with the same content.
    fn is_twin(&self, other: &Self) -> bool {
        let agent = |file: &Self| match file.owner {
            FileOwner::Agent { id, .. } => Some(id),
            FileOwner::User | FileOwner::Source(_) => None,
        };
        agent(self).is_some()
            && agent(self) == agent(other)
            && self.path.is_some()
            && self.path == other.path
            && self.hash == other.hash
    }
}

/// The temporary name of a copy.
pub fn part_name(id: FileId) -> String {
    format!("{id}{PART_SUFFIX}")
}

/// The ID and the name of a complete copy without an entry.
pub fn parse_copy_name(name: &str) -> Option<(FileId, &str)> {
    let (id, name) = name.split_once(ID_END)?;
    let id = FileId::new(id.parse().ok()?)?;
    (!name.is_empty()).then_some((id, name))
}

/// A file that comes into the printer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewFile {
    pub name: String,
    pub data: FileData,
}

#[derive(Clone, PartialEq, Eq)]
pub enum FileData {
    /// The engine copies this file.
    Path(PathBuf),
    Bytes(Vec<u8>),
}

impl fmt::Debug for FileData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => f.debug_tuple("Path").field(path).finish(),
            Self::Bytes(data) => write!(f, "Bytes({})", data.len()),
        }
    }
}

impl NewFile {
    pub fn from_path(path: PathBuf) -> Self {
        Self {
            name: name_of(&path),
            data: FileData::Path(path),
        }
    }
}

/// The name of a file on one line.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy().replace(char::is_control, " ");
    if name.trim().is_empty() {
        NO_NAME.to_owned()
    } else {
        name
    }
}

/// A name that works in a Markdown link and as a file name on each system.
pub fn safe_name(wanted: &str) -> String {
    let allowed = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    let name = wanted.replace(|c| !allowed(c), "-");
    let name = name.trim_matches('.');
    let (stem, extension) = split_name(name);
    let extension = prefix(extension, NAME_MAX / 2);
    let stem = prefix(stem, NAME_MAX - extension.len());
    let name = format!("{stem}{extension}");
    let name = name.trim_matches('.');
    if name.is_empty() {
        NO_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

/// The extension keeps its point.
pub fn split_name(name: &str) -> (&str, &str) {
    name.rfind('.')
        .map_or((name, ""), |point| name.split_at(point))
}

/// Such a name stays in its folder.
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim_matches('.') == name
        && name.len() < u8::MAX.into()
        && !name.contains(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FileError {
    #[error("File not found in the printer of this project.")]
    NotFound,
    #[error("A ticket, a mail, or a to-do uses this file, so it stays.")]
    InUse,
    #[error("All file numbers of this project are used.")]
    Limit,
}

/// The saved form of the index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PrinterFile {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_id: Option<FileId>,
    files: Vec<StoredFile>,
}

/// The index, sorted by ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileList {
    files: Vec<Arc<StoredFile>>,
    last_id: Option<FileId>,
}

impl FileList {
    /// Read a file. The error names the entry and the field.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        json::check_version(data, VERSION)?;
        let file: PrinterFile = json::parse(data)?;
        let mut last = None;
        for (index, entry) in file.files.iter().enumerate() {
            let error = |field: &str, problem: &str| {
                format!("files[{index}].{field} (file #{}): {problem}", entry.id)
            };
            if Some(entry.id) <= last {
                return Err(error("id", "the IDs are not in increasing order"));
            }
            last = Some(entry.id);
            if last > file.last_id {
                return Err(error("id", "the ID is greater than last_id"));
            }
            if entry.name.is_empty() {
                return Err(error("name", "the text is empty"));
            }
            if let FileOwner::Source(name) = &entry.owner
                && !crate::text::is_source_label(name)
            {
                return Err(error("owner.source", "invalid source label"));
            }
            let is_hash = entry.hash.len() == HASH_LENGTH
                && entry.hash.bytes().all(|byte| byte.is_ascii_hexdigit());
            if !is_hash {
                return Err(error("hash", "the text is not a SHA-256 value"));
            }
        }
        Ok(Self {
            files: file.files.into_iter().map(Arc::new).collect(),
            last_id: file.last_id,
        })
    }

    pub fn to_json(&self) -> Vec<u8> {
        let file = PrinterFile {
            version: VERSION,
            last_id: self.last_id,
            files: self
                .files
                .iter()
                .map(|file| StoredFile::clone(file))
                .collect(),
        };
        serde_json::to_vec(&file).expect("the state has only string keys")
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Arc<StoredFile>> {
        self.files.iter()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn index(&self, id: FileId) -> Result<usize, FileError> {
        self.files
            .binary_search_by_key(&id, |file| file.id)
            .map_err(|_| FileError::NotFound)
    }

    pub fn get(&self, id: FileId) -> Option<&Arc<StoredFile>> {
        self.index(id).ok().map(|index| &self.files[index])
    }

    /// The ID for the next file. `reserved` is the greatest ID of a file that is on its way.
    pub fn next_id(&self, reserved: Option<FileId>) -> Result<FileId, FileError> {
        FileId::after(self.last_id.max(reserved)).ok_or(FileError::Limit)
    }

    /// The entry that `file` would repeat.
    pub fn twin(&self, file: &StoredFile) -> Option<&Arc<StoredFile>> {
        self.iter().rev().find(|known| known.is_twin(file))
    }

    /// Add an entry with an ID of `next_id`. A smaller file can be ready before an older one.
    pub fn add(&mut self, file: StoredFile) {
        let place = self.files.partition_point(|other| other.id < file.id);
        self.last_id = self.last_id.max(Some(file.id));
        self.files.insert(place, Arc::new(file));
    }

    /// The agent added the same file again.
    pub fn renew(&mut self, id: FileId, at: i64) -> Result<(), FileError> {
        let index = self.index(id)?;
        let file = Arc::make_mut(&mut self.files[index]);
        file.at = at;
        file.dangling_since = file.dangling_since.map(|_| at);
        Ok(())
    }

    /// Without `kept`, the time until the end starts now.
    pub fn keep(&mut self, id: FileId, kept: bool, now: i64) -> Result<(), FileError> {
        let index = self.index(id)?;
        let file = Arc::make_mut(&mut self.files[index]);
        if file.kept && !kept {
            file.dangling_since = file.dangling_since.map(|_| now);
        }
        file.kept = kept;
        Ok(())
    }

    pub fn delete(&mut self, id: FileId) -> Result<(), FileError> {
        self.files.remove(self.index(id)?);
        Ok(())
    }

    /// The change for an entry, if its use is different now.
    fn dangling(file: &StoredFile, is_used: bool, now: i64) -> Option<i64> {
        // The clock can move back.
        (!is_used).then(|| file.dangling_since.unwrap_or(now).min(now))
    }

    /// Write which entries nothing uses. False if nothing changed.
    pub fn settle(
        self: &mut Arc<Self>,
        tickets: &TicketList,
        mails: &MailList,
        todos: &TodoTree,
        now: i64,
    ) -> bool {
        let of_tickets = tickets.files().map(|(_, file)| file);
        let of_mails = mails.files().map(|(_, file)| file);
        let used: HashSet<FileId> = of_tickets.chain(of_mails).chain(todos.files()).collect();
        let next = |file: &StoredFile| Self::dangling(file, used.contains(&file.id), now);
        if self.iter().all(|file| next(file) == file.dangling_since) {
            return false;
        }
        for file in &mut Arc::make_mut(self).files {
            let next = next(file);
            if next != file.dangling_since {
                Arc::make_mut(file).dangling_since = next;
            }
        }
        true
    }

    /// The entries whose time is over.
    pub fn expired(&self, now: i64) -> Vec<FileId> {
        let is_over = |file: &&Arc<StoredFile>| file.expires_at().is_some_and(|end| end <= now);
        self.iter().filter(is_over).map(|file| file.id).collect()
    }
}

/// An entry with the path of its copy and its uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileView {
    pub file: Arc<StoredFile>,
    pub path: PathBuf,
    /// The tickets that use it, the oldest first.
    pub tickets: Vec<TicketId>,
    /// The mails that use it, the oldest first.
    pub mails: Vec<MailId>,
    pub todos: Vec<TodoId>,
}

impl FileView {
    /// The form in the results of the tools.
    pub fn json(&self) -> Value {
        let file = &self.file;
        let mut value = json!({
            key::ID: file.id,
            key::NAME: file.name,
            key::PATH: self.path.display().to_string(),
            key::SIZE: file.size,
            key::SOURCE: match &file.owner {
                FileOwner::Source(name) => name,
                owner => owner.id(),
            },
            key::ADDED: file.at,
        });
        if let FileOwner::Agent { id, name } = &file.owner {
            value[key::AGENT] = json!(id);
            value[key::AGENT_NAME] = json!(name);
        }
        if !self.tickets.is_empty() {
            value[key::TICKETS] = json!(self.tickets);
        }
        if !self.mails.is_empty() {
            value[key::MAILS] = json!(self.mails);
        }
        if !self.todos.is_empty() {
            value[key::TODOS] = json!(self.todos);
        }
        value
    }

    /// All that the printer knows of the file.
    pub fn detail_json(&self) -> Value {
        let file = &self.file;
        let mut value = self.json();
        if let Some(path) = &file.path {
            value[key::ORIGINAL] = json!(path.display().to_string());
        }
        value[key::KEPT] = json!(file.kept);
        if let Some(end) = file.expires_at() {
            value[key::EXPIRES] = json!(end);
        }
        value
    }
}

/// The users of each file, without repetitions.
fn uses<T: PartialEq>(all: impl Iterator<Item = (T, FileId)>) -> HashMap<FileId, Vec<T>> {
    let mut found: HashMap<FileId, Vec<T>> = HashMap::new();
    for (user, file) in all {
        let users = found.entry(file).or_default();
        if users.last() != Some(&user) {
            users.push(user);
        }
    }
    found
}

/// All files of a floor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrinterView {
    /// Sorted by ID.
    files: Vec<FileView>,
}

impl FileView {
    /// A ticket, a mail, or a to-do has the file.
    pub fn is_used(&self) -> bool {
        !self.tickets.is_empty() || !self.mails.is_empty() || !self.todos.is_empty()
    }
}

impl PrinterView {
    /// `folder` is the folder of the copies.
    pub fn new(list: &FileList, tickets: &TicketList, mails: &MailList, folder: &Path) -> Self {
        Self::with_todos(list, tickets, mails, &TodoTree::default(), folder)
    }

    pub fn with_todos(
        list: &FileList,
        tickets: &TicketList,
        mails: &MailList,
        todos: &TodoTree,
        folder: &Path,
    ) -> Self {
        let mut of_todos = uses(
            todos
                .iter()
                .flat_map(|todo| todo.record.files.iter().map(|file| (todo.id(), file.file))),
        );
        let mut of_tickets = uses(tickets.files());
        let mut of_mails = uses(mails.files());

        let view = |file: &Arc<StoredFile>| FileView {
            path: folder.join(file.copy_name()),
            tickets: of_tickets.remove(&file.id).unwrap_or_default(),
            mails: of_mails.remove(&file.id).unwrap_or_default(),
            todos: of_todos.remove(&file.id).unwrap_or_default(),
            file: Arc::clone(file),
        };
        Self {
            files: list.iter().map(view).collect(),
        }
    }

    pub fn get(&self, id: FileId) -> Option<&FileView> {
        let index = self.files.binary_search_by_key(&id, |view| view.file.id);
        index.ok().map(|index| &self.files[index])
    }

    /// The newest file first.
    pub fn newest(&self) -> Vec<&FileView> {
        let mut files: Vec<_> = self.files.iter().rev().collect();
        // Files of the same second keep their order.
        files.sort_by_key(|view| std::cmp::Reverse(view.file.at));
        files
    }

    /// The result of `printer_list`.
    pub fn list_json(&self) -> Value {
        let files: Value = self.newest().into_iter().map(FileView::json).collect();
        json!({key::FILES: files})
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::state::sha256_hex;
    use crate::ticket::tests::list as tickets;

    const DAY: i64 = RETENTION_SECONDS;

    pub fn file(id: u32, name: &str) -> StoredFile {
        StoredFile {
            id: FileId::new(id).unwrap(),
            name: name.into(),
            size: 1,
            hash: sha256_hex(name.as_bytes()),
            owner: FileOwner::User,
            at: 5,
            path: None,
            kept: false,
            dangling_since: Some(5),
        }
    }

    fn id(value: u32) -> FileId {
        FileId::new(value).unwrap()
    }

    pub fn list() -> FileList {
        let mut list = FileList::default();
        // The ticket #2 of the test list uses the file #1.
        list.add(file(1, "shot.png"));
        list.add(file(2, "My notes.md"));
        list
    }

    #[test]
    fn an_index_is_the_same_after_a_save() {
        let mut list = list();
        list.delete(id(2)).unwrap();
        list.keep(id(1), true, 6).unwrap();
        let loaded = FileList::parse(&list.to_json()).unwrap();
        assert_eq!(loaded, list);
        assert_eq!(loaded.next_id(None), Ok(id(3)), "no ID comes back");
        assert_eq!(loaded.next_id(Some(id(7))), Ok(id(8)));
        assert_eq!(list.delete(id(2)), Err(FileError::NotFound));
        list.add(file(5, "e"));
        list.add(file(4, "d"));
        let ids: Vec<u32> = list.iter().map(|file| file.id.get()).collect();
        assert_eq!(ids, [1, 4, 5]);
    }

    #[test]
    fn a_damaged_index_names_the_entry() {
        let good: Value = serde_json::from_slice(&list().to_json()).unwrap();
        for (path, value, error) in [
            ("/version", json!(1), "version: 1 is not supported. Use 2."),
            (
                "/last_id",
                json!(1),
                "files[1].id (file #2): the ID is greater than last_id",
            ),
            (
                "/files/1/id",
                json!(1),
                "files[1].id (file #1): the IDs are not in increasing order",
            ),
            (
                "/files/0/name",
                json!(""),
                "files[0].name (file #1): the text is empty",
            ),
            (
                "/files/0/hash",
                json!("x"),
                "files[0].hash (file #1): the text is not a SHA-256 value",
            ),
            (
                "/files/0/owner",
                json!("me"),
                "files[0].owner: unknown variant",
            ),
        ] {
            let mut file = good.clone();
            *file.pointer_mut(path).unwrap() = value;
            let found = FileList::parse(file.to_string().as_bytes()).unwrap_err();
            assert!(found.starts_with(error), "{path}: {found}");
        }
    }

    #[test]
    fn a_file_without_a_use_goes_after_a_day() {
        let mut list = Arc::new(list());
        assert!(list.settle(&tickets(), &MailList::default(), &TodoTree::default(), 100));
        let time = |list: &FileList, value| list.get(id(value)).unwrap().expires_at();
        assert_eq!((time(&list, 1), time(&list, 2)), (None, Some(5 + DAY)));
        assert!(
            !list.settle(&tickets(), &MailList::default(), &TodoTree::default(), 200),
            "nothing changed"
        );
        assert_eq!(list.expired(4 + DAY), []);
        assert_eq!(list.expired(5 + DAY), [id(2)]);

        // The end of the last use starts the day.
        assert!(list.settle(
            &TicketList::default(),
            &MailList::default(),
            &TodoTree::default(),
            300
        ));
        assert_eq!(time(&list, 1), Some(300 + DAY));
        let files = Arc::make_mut(&mut list);
        files.keep(id(1), true, 400).unwrap();
        assert_eq!(time(files, 1), None);
        files.keep(id(1), false, 500).unwrap();
        assert_eq!(time(files, 1), Some(500 + DAY));
        // The clock moved back.
        assert!(list.settle(
            &TicketList::default(),
            &MailList::default(),
            &TodoTree::default(),
            50
        ));
        assert_eq!(time(&list, 1), Some(50 + DAY));
    }

    #[test]
    fn only_an_agent_repeats_a_file() {
        let mut list = FileList::default();
        let ada = FileOwner::Agent {
            id: AgentId::FIRST,
            name: "Ada".into(),
        };
        let mut one = file(1, "a.txt");
        one.path = Some("/a.txt".into());
        one.owner = ada.clone();
        list.add(one.clone());
        let mut again = one.clone();
        again.id = id(2);
        assert_eq!(list.twin(&again).unwrap().id, id(1));
        for change in [
            |file: &mut StoredFile| file.hash = sha256_hex(b"other"),
            |file: &mut StoredFile| file.path = Some("/b.txt".into()),
            |file: &mut StoredFile| file.owner = FileOwner::User,
        ] {
            let mut other = again.clone();
            change(&mut other);
            assert!(list.twin(&other).is_none());
        }
        list.renew(id(1), 9).unwrap();
        assert_eq!(list.get(id(1)).unwrap().expires_at(), Some(9 + DAY));
    }

    #[test]
    fn a_copy_has_a_safe_name() {
        let copy = file(12, "My plan (1)/..PDF").copy_name();
        assert_eq!(copy, "12-My-plan--1--..PDF");
        assert!(is_safe_name(&copy));
        assert_eq!(parse_copy_name("12-a-b.txt"), Some((id(12), "a-b.txt")));
        for name in ["12.part", "x-a", "0-a", "12-", "a"] {
            assert_eq!(parse_copy_name(name), None, "{name}");
        }
        assert_eq!(parse_copy_name(&part_name(id(12))), None);
        let long = file(u32::MAX, &"\u{e9}".repeat(300)).copy_name();
        assert!(is_safe_name(&long));
        assert_eq!(name_of(Path::new("/a/b\nc.txt")), "b c.txt");
        assert_eq!(name_of(Path::new("/")), "/");
    }

    #[test]
    fn agents_see_the_path_and_the_use() {
        let mut list = list();
        list.keep(id(2), true, 6).unwrap();
        let mut list = Arc::new(list);
        list.settle(&tickets(), &MailList::default(), &TodoTree::default(), 6);
        let folder = Path::new("/state/files");
        let view = PrinterView::new(&list, &tickets(), &MailList::default(), folder);
        let path = |name: &str| folder.join(name).display().to_string();
        let shot = json!({"id": 1, "name": "shot.png", "path": path("1-shot.png"), "size": 1,
            "source": "user", "added_at": 5, "ticket_ids": [2]});
        let notes = json!({"id": 2, "name": "My notes.md", "path": path("2-My-notes.md"), "size": 1,
            "source": "user", "added_at": 5});
        assert_eq!(view.list_json(), json!({"files": [notes, shot]}));
        let mut detail = notes.clone();
        detail["kept"] = json!(true);
        assert_eq!(view.get(id(2)).unwrap().detail_json(), detail);
        assert!(view.get(id(3)).is_none());
    }
}
