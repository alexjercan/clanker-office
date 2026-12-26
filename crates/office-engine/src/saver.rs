//! It writes the snapshots of one floor to the disk. Only one thread uses it at a time.

use std::collections::BTreeMap;
use std::sync::Arc;

use office_core::floor::{FLOOR_FILE, transcript_file};
use office_core::ids::{AgentId, TicketId};
use office_core::state::StateFolder;
use office_core::ticket::{TICKETS_FILE, TicketList};

use crate::state::Snapshot;
use crate::ticket_files;

pub(crate) struct Saver {
    pub folder: StateFolder,
    pub transcripts: StateFolder,
    /// The data of `floor.json` on the disk.
    floor: Vec<u8>,
    /// The tickets in `tickets.json` on the disk.
    tickets: Arc<TicketList>,
    /// The small files on the disk.
    texts: BTreeMap<String, String>,
    /// Records that are not on the disk because of an error.
    unwritten: BTreeMap<AgentId, Vec<u8>>,
    old_files: Vec<String>,
    old_transcripts: Vec<AgentId>,
    /// Deleted tickets that can have files.
    old_tickets: Vec<TicketId>,
    /// Removed attachments of tickets that stay.
    old_attachments: Vec<(TicketId, Vec<String>)>,
}

/// The errors of one save. They are for the user.
#[derive(Debug, Default)]
pub(crate) struct SaveResult {
    /// `floor.json` or `tickets.json` still has the old state.
    pub floor: Option<String>,
    pub others: Vec<String>,
}

impl Saver {
    pub fn new(
        folder: StateFolder,
        transcripts: StateFolder,
        floor: Vec<u8>,
        tickets: TicketList,
        texts: BTreeMap<String, String>,
    ) -> Self {
        Self {
            folder,
            transcripts,
            floor,
            tickets: Arc::new(tickets),
            texts,
            unwritten: BTreeMap::new(),
            old_files: Vec::new(),
            old_transcripts: Vec::new(),
            old_tickets: Vec::new(),
            old_attachments: Vec::new(),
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
        if floor != self.floor {
            if let Err(error) = self.folder.replace(FLOOR_FILE, &floor) {
                result.floor = Some(error.to_string());
                // The other files belong to the new state.
                return result;
            }
            self.floor = floor;
        }
        if snapshot.tickets != self.tickets {
            let data = snapshot.tickets.to_json();
            if let Err(error) = self.folder.replace(TICKETS_FILE, &data) {
                result.floor = Some(error.to_string());
                return result;
            }
            let old = std::mem::replace(&mut self.tickets, Arc::clone(&snapshot.tickets));
            self.find_old_attachments(&old);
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
            if self.texts.get(&name).map_or("", String::as_str) == text {
                continue;
            }
            let written = if text.is_empty() {
                self.folder.remove(&name)
            } else {
                self.folder.replace(&name, text.as_bytes())
            };
            match written {
                Ok(()) => {
                    self.texts.insert(name, text);
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        for name in std::mem::take(&mut self.old_files) {
            self.texts.remove(&name);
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
        let folder = self.folder.path();
        self.old_tickets.retain(|ticket| {
            ticket_files::remove_all(folder, *ticket)
                .map_err(|error| errors.push(error.to_string()))
                .is_err()
        });
        self.old_attachments.retain(|(ticket, files)| {
            ticket_files::remove(folder, *ticket, files)
                .map_err(|error| errors.push(error.to_string()))
                .is_err()
        });
        result.others = errors;
        result
    }

    /// The files of a ticket go away after the ticket does not have them on the disk.
    fn find_old_attachments(&mut self, old: &TicketList) {
        for ticket in old.iter() {
            let Some(new) = self.tickets.get(ticket.id) else {
                self.old_tickets.push(ticket.id);
                continue;
            };
            let gone = ticket
                .attachments
                .iter()
                .map(|attachment| &attachment.file)
                .filter(|file| !new.attachments.iter().any(|kept| kept.file == **file));
            let gone: Vec<String> = gone.cloned().collect();
            if !gone.is_empty() {
                self.old_attachments.push((ticket.id, gone));
            }
        }
    }
}
