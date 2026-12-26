//! It writes the snapshots of one floor to the disk. Only one thread uses it at a time.

use std::collections::BTreeMap;
use std::sync::Arc;

use office_core::floor::{FLOOR_FILE, transcript_file};
use office_core::ids::{AgentId, FileId};
use office_core::mail::{MAIL_FILE, MailList};
use office_core::printer::{FileList, PRINTER_FILE};
use office_core::state::StateFolder;
use office_core::ticket::{TICKETS_FILE, TicketList};

use crate::state::Snapshot;

pub(crate) struct Saver {
    pub folder: StateFolder,
    pub transcripts: StateFolder,
    /// The copies of the printer.
    pub copies: StateFolder,
    disk: OnDisk,
    /// Records that are not on the disk because of an error.
    unwritten: BTreeMap<AgentId, Vec<u8>>,
    old_files: Vec<String>,
    old_transcripts: Vec<AgentId>,
    /// Copies whose entry is gone.
    old_copies: Vec<(FileId, String)>,
}

/// The content of the files on the disk.
pub(crate) struct OnDisk {
    pub floor: Vec<u8>,
    pub files: Arc<FileList>,
    pub mails: Arc<MailList>,
    pub tickets: Arc<TicketList>,
    /// The small files by name.
    pub texts: BTreeMap<String, String>,
}

/// The errors of one save. They are for the user.
#[derive(Debug, Default)]
pub(crate) struct SaveResult {
    /// One of the main files still has the old state.
    pub floor: Option<String>,
    pub others: Vec<String>,
}

impl Saver {
    pub fn new(
        folder: StateFolder,
        transcripts: StateFolder,
        copies: StateFolder,
        disk: OnDisk,
    ) -> Self {
        Self {
            folder,
            transcripts,
            copies,
            disk,
            unwritten: BTreeMap::new(),
            old_files: Vec::new(),
            old_transcripts: Vec::new(),
            old_copies: Vec::new(),
        }
    }

    pub fn save(&mut self, snapshot: Snapshot) -> SaveResult {
        let mut result = SaveResult::default();
        for (agent, records) in &snapshot.transcripts {
            self.unwritten
                .entry(*agent)
                .or_default()
                .extend(records.to_jsonl());
        }
        self.old_files.extend(snapshot.old_files.iter().cloned());
        self.old_transcripts
            .extend(snapshot.old_transcripts.iter().copied());

        let mut floor = snapshot.floor.clone();
        floor.todos = snapshot.saved_todos();
        let floor = floor.to_json();
        if floor != self.disk.floor {
            if let Err(error) = self.folder.replace(FLOOR_FILE, &floor) {
                result.floor = Some(error.to_string());
                // The other files belong to the new state.
                return result;
            }
            self.disk.floor = floor;
        }
        // The printer comes first, because the mails and the tickets use its IDs. The tickets also use the mails.
        if snapshot.files != self.disk.files {
            let data = snapshot.files.to_json();
            if let Err(error) = self.folder.replace(PRINTER_FILE, &data) {
                result.floor = Some(error.to_string());
                return result;
            }
            let old = std::mem::replace(&mut self.disk.files, Arc::clone(&snapshot.files));
            let gone = old
                .iter()
                .filter(|file| snapshot.files.get(file.id).is_none());
            self.old_copies
                .extend(gone.map(|file| (file.id, file.copy_name())));
        }
        if snapshot.mails != self.disk.mails {
            let data = snapshot.mails.to_json();
            if let Err(error) = self.folder.replace(MAIL_FILE, &data) {
                result.floor = Some(error.to_string());
                return result;
            }
            self.disk.mails = Arc::clone(&snapshot.mails);
        }
        if snapshot.tickets != self.disk.tickets {
            let data = snapshot.tickets.to_json();
            if let Err(error) = self.folder.replace(TICKETS_FILE, &data) {
                result.floor = Some(error.to_string());
                return result;
            }
            self.disk.tickets = Arc::clone(&snapshot.tickets);
        }

        let mut errors = Vec::new();
        let old_transcripts = std::mem::take(&mut self.old_transcripts);
        self.unwritten
            .retain(|agent, _| !old_transcripts.contains(agent));
        self.unwritten.retain(|agent, data| {
            !data.is_empty()
                && self
                    .transcripts
                    .append(&transcript_file(*agent), data)
                    .map_err(|error| errors.push(error.to_string()))
                    .is_err()
        });
        for (name, text) in snapshot.texts {
            if self.disk.texts.get(&name).map_or("", String::as_str) == text {
                continue;
            }
            let written = if text.is_empty() {
                self.folder.remove(&name)
            } else {
                self.folder.replace(&name, text.as_bytes())
            };
            match written {
                Ok(()) => {
                    self.disk.texts.insert(name, text);
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        for name in std::mem::take(&mut self.old_files) {
            self.disk.texts.remove(&name);
            if let Err(error) = self.folder.remove(&name) {
                errors.push(error.to_string());
                self.old_files.push(name);
            }
        }
        for agent in old_transcripts {
            if let Err(error) = self.transcripts.remove(&transcript_file(agent)) {
                errors.push(error.to_string());
                self.old_transcripts.push(agent);
            }
        }
        // An error leaves the entry for the next save.
        self.old_copies.retain(|(id, name)| {
            // The entry is back after a failed save.
            self.disk.files.get(*id).is_none()
                && self
                    .copies
                    .remove(name)
                    .map_err(|error| errors.push(error.to_string()))
                    .is_err()
        });
        result.others = errors;
        result
    }
}
