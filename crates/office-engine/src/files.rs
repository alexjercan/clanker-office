//! The copies of the printer: `files/<ID>-<name>` in the state folder of the floor.
//! These functions wait for the disk, so no caller holds the lock of the floor.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use office_core::floor::AgentRecord;
use office_core::ids::FileId;
use office_core::printer::{
    FileData, FileList, FileOwner, NewFile, RETENTION_SECONDS, StoredFile, parse_copy_name,
    part_name,
};
use office_core::state::{Hasher, StateError, StateFolder};
use office_core::ticket::TicketList;
use office_core::time;
use office_core::upgrade::{OLD_TICKETS_FOLDER, OldAttachment};
use thiserror::Error;

const COPY_SIZE: usize = 1 << 20;
const NO_FILE: &str = "It is not a file";

#[derive(Debug, Error)]
pub(crate) enum CopyError {
    /// The original is not readable.
    #[error("{0}")]
    Original(String),
    /// Office could not write the copy.
    #[error("{0}")]
    Copy(String),
    #[error("The office closes.")]
    Closing,
}

impl From<StateError> for CopyError {
    fn from(error: StateError) -> Self {
        Self::Copy(error.to_string())
    }
}

/// The facts of a new entry that do not come from its content.
pub(crate) struct Origin<'a> {
    pub id: FileId,
    pub owner: &'a FileOwner,
    /// Unix time in seconds.
    pub at: i64,
}

/// A new copy.
pub(crate) struct Copied {
    pub file: StoredFile,
    /// The entry with the same content, if its copy is gone from the disk.
    pub lost: Option<FileId>,
}

/// Copy a file to the printer. The entry is for the index. After an error there is no copy.
/// `stops` tells if the floor closes.
pub(crate) fn copy(
    folder: &StateFolder,
    name: &str,
    data: &FileData,
    origin: Origin,
    stops: impl Fn() -> bool,
) -> Result<StoredFile, CopyError> {
    let (mut input, path): (Box<dyn Read>, _) = match data {
        FileData::Bytes(data) => (Box::new(data.as_slice()), None),
        FileData::Path(path) => (Box::new(open(path)?), Some(path.clone())),
    };
    let part = part_name(origin.id);
    let mut output = folder.create_file(&part)?;
    let copied = write(input.as_mut(), &mut output, stops).and_then(|(size, hash)| {
        let stored = StoredFile {
            id: origin.id,
            name: name.to_owned(),
            size,
            hash,
            owner: origin.owner.clone(),
            at: origin.at,
            path,
            kept: false,
            dangling_since: Some(origin.at),
        };
        folder.seal(&output, &part, &stored.copy_name())?;
        Ok(stored)
    });
    drop(output);
    if copied.is_err() {
        // The first error is more important. The next start of the floor removes the part.
        let _ = folder.remove(&part);
    }
    copied
}

fn open(path: &Path) -> Result<File, CopyError> {
    let text = |problem: &dyn std::fmt::Display| {
        CopyError::Original(format!("{problem} ({})", path.display()))
    };
    // An open of a pipe can wait forever.
    if !path.metadata().map_err(|error| text(&error))?.is_file() {
        return Err(text(&NO_FILE));
    }
    File::open(path).map_err(|error| text(&error))
}

/// Returns the size and the hash.
fn write(
    input: &mut dyn Read,
    output: &mut File,
    stops: impl Fn() -> bool,
) -> Result<(u64, String), CopyError> {
    let mut buffer = vec![0; COPY_SIZE];
    let (mut size, mut hasher) = (0, Hasher::default());
    loop {
        if stops() {
            return Err(CopyError::Closing);
        }
        let count = match input.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            count => count.map_err(|error| CopyError::Original(error.to_string()))?,
        };
        if count == 0 {
            return Ok((size, hasher.finish()));
        }
        let data = &buffer[..count];
        hasher.update(data);
        size += count as u64;
        let written = output.write_all(data);
        written.map_err(|error| CopyError::Copy(error.to_string()))?;
    }
}

/// What the folder has and the index does not have.
#[derive(Debug, Default)]
pub(crate) struct Strays {
    /// Complete copies without an entry.
    pub copies: BTreeMap<FileId, String>,
    /// Parts of copies, and files that Office did not write.
    others: Vec<String>,
}

impl Strays {
    pub fn find(folder: &StateFolder, list: &FileList) -> Result<Self, StateError> {
        let known: HashSet<String> = list.iter().map(|file| file.copy_name()).collect();
        let mut strays = Self::default();
        for name in folder.names()? {
            if known.contains(&name) {
                continue;
            }
            match parse_copy_name(&name) {
                Some((id, _)) if list.get(id).is_none() && !strays.copies.contains_key(&id) => {
                    strays.copies.insert(id, name);
                }
                _ => strays.others.push(name),
            }
        }
        Ok(strays)
    }

    /// Without an entry, nothing can use these files.
    pub fn remove(&self, folder: &StateFolder) -> Result<(), StateError> {
        let mut names = self.copies.values().chain(&self.others);
        names.try_for_each(|name| folder.remove(name))
    }

    /// The index was damaged, so make new entries for the complete copies.
    pub fn adopt(&self, folder: &StateFolder, list: &mut FileList) -> Result<(), String> {
        for (id, copy) in &self.copies {
            let path = folder.file(copy);
            let error = |error: CopyError| error.to_string();
            let name = parse_copy_name(copy).map_or(copy.as_str(), |(_, name)| name);
            let mut input = open(&path).map_err(error)?;
            let (size, hash) = read(&mut input).map_err(error)?;
            list.add(StoredFile {
                id: *id,
                name: name.to_owned(),
                size,
                hash,
                owner: FileOwner::User,
                at: time::now(),
                path: None,
                kept: false,
                dangling_since: Some(time::now()),
            });
        }
        Ok(())
    }
}

fn read(input: &mut File) -> Result<(u64, String), CopyError> {
    let mut hasher = Hasher::default();
    let mut buffer = vec![0; COPY_SIZE];
    let mut size = 0;
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return Ok((size, hasher.finish())),
            Ok(count) => {
                hasher.update(&buffer[..count]);
                size += count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(CopyError::Original(error.to_string())),
        }
    }
}

/// It moves the files of an older version to the printer. In that version each ticket had its own files, and the
/// printer had only paths. The old files stay, so a stop at any time loses nothing.
pub(crate) struct Import<'a> {
    copies: &'a StateFolder,
    list: &'a mut FileList,
    /// Files that are not readable.
    pub problems: Vec<String>,
}

impl<'a> Import<'a> {
    pub fn new(copies: &'a StateFolder, list: &'a mut FileList) -> Self {
        Self {
            copies,
            list,
            problems: Vec::new(),
        }
    }

    /// `floor` is the state folder of the floor. Without a readable file, the attachment goes away.
    pub fn attachments(
        &mut self,
        floor: &StateFolder,
        old: &[OldAttachment],
        tickets: &mut TicketList,
    ) -> Result<(), String> {
        let mut ids = BTreeMap::new();
        for old in old {
            let folder = floor.path().join(OLD_TICKETS_FOLDER);
            let path = folder.join(old.ticket.to_string()).join(&old.file);
            let file = NewFile {
                name: old.name.clone(),
                data: FileData::Path(path),
            };
            let origin = Origin {
                id: old.id,
                owner: &old.owner,
                at: old.at,
            };
            ids.insert(old.id, self.take(&file, origin, None)?);
        }
        tickets.replace_files(|file| ids.get(&file).copied().unwrap_or(Some(file)));
        Ok(())
    }

    pub fn presented(&mut self, agents: &mut [AgentRecord]) -> Result<(), String> {
        let end = time::now() - RETENTION_SECONDS;
        for agent in agents {
            let owner = FileOwner::Agent {
                id: agent.id,
                name: agent.name.clone(),
            };
            for old in std::mem::take(&mut agent.presented_files) {
                // The older version forgot such a file too.
                if old.at <= end {
                    continue;
                }
                let id = self.list.next_id(None).map_err(|error| error.to_string())?;
                let origin = Origin {
                    id,
                    owner: &owner,
                    at: old.at,
                };
                let path = old.path.clone();
                self.take(&NewFile::from_path(old.path), origin, Some(path))?;
            }
        }
        Ok(())
    }

    fn take(
        &mut self,
        file: &NewFile,
        origin: Origin,
        path: Option<PathBuf>,
    ) -> Result<Option<FileId>, String> {
        let text = |error: &dyn std::fmt::Display| {
            format!("The printer could not take {}: {error}", file.name)
        };
        let mut new = match copy(self.copies, &file.name, &file.data, origin, || false) {
            Ok(new) => new,
            Err(CopyError::Original(error)) => {
                self.problems.push(text(&error));
                return Ok(None);
            }
            Err(error) => return Err(text(&error)),
        };
        new.path = path;
        // An earlier start can have stopped after it saved the index.
        let known = self.list.iter().find(|known| {
            let same = |file: &StoredFile| {
                let StoredFile {
                    name, hash, owner, ..
                } = file.clone();
                (name, hash, owner, file.path.clone(), file.at)
            };
            same(known) == same(&new)
        });
        let Some(known) = known.map(|known| known.id) else {
            let id = new.id;
            self.list.add(new);
            return Ok(Some(id));
        };
        let removed = self.copies.remove(&new.copy_name());
        removed.map_err(|error| text(&error))?;
        Ok(Some(known))
    }
}
