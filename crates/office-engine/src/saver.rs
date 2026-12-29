//! It writes the snapshots of one floor to the disk. Only one thread uses it at a time.

use std::collections::BTreeMap;
use std::sync::Arc;

use office_core::floor::{FLOOR_FILE, transcript_file};
use office_core::ids::{AgentId, FileId};
use office_core::mail::{MAIL_FILE, MailList};
use office_core::printer::{FileList, PRINTER_FILE};
use office_core::state::StateFolder;
use office_core::ticket::{TICKETS_FILE, TicketList};

use office_core::todo::{TODOS_FILE, TodoFile};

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
    pub jobs: crate::rack_store::JobsFile,
    pub floor: Vec<u8>,
    pub todos: TodoFile,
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

        // Remove assignments to departing agents before the floor forgets those agents.
        if !snapshot.leaving.is_empty() {
            let mut todos = self.disk.todos.clone();
            for task in &mut todos.tasks {
                if let Some(agent) = snapshot
                    .leaving
                    .iter()
                    .find(|agent| Some(agent.id) == task.assigned_to)
                {
                    task.unassign_departing(agent, snapshot.at);
                }
            }
            if let Err(error) = self.save_todos(todos) {
                result.floor = Some(error);
                return result;
            }
        }
        if let Some(jobs) = &snapshot.jobs
            && jobs != &self.disk.jobs
        {
            let previous =
                office_core::floor::FloorFile::parse(&self.disk.floor).unwrap_or_default();
            if let Err(error) = self.save_jobs(jobs.before_floor(&self.disk.jobs, &previous)) {
                result.floor = Some(error);
                return result;
            }
        }
        let floor = snapshot.floor.to_json();
        if floor != self.disk.floor {
            if let Err(error) = self.folder.replace(FLOOR_FILE, &floor) {
                result.floor = Some(error.to_string());
                // The other files belong to the new state.
                return result;
            }
            self.disk.floor = floor;
        }
        if let Some(jobs) = &snapshot.jobs
            && jobs != &self.disk.jobs
            && let Err(error) = self.save_jobs(jobs.clone())
        {
            result.floor = Some(error);
            return result;
        }
        // The printer comes before the files that use its IDs. The tickets also use the mails.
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
        // A mail that a ticket on the disk still names goes away after the tickets.
        let needed = self.disk.tickets.mails();
        let first = snapshot.mails.with_old(&self.disk.mails, needed);
        let first = first.map_or_else(|| Arc::clone(&snapshot.mails), Arc::new);
        if let Err(error) = self.save_mails(&first) {
            result.floor = Some(error);
            return result;
        }

        if snapshot.tickets != self.disk.tickets {
            let data = snapshot.tickets.to_json();
            if let Err(error) = self.folder.replace(TICKETS_FILE, &data) {
                result.floor = Some(error.to_string());
                return result;
            }
            self.disk.tickets = Arc::clone(&snapshot.tickets);
        }
        if let Err(error) = self.save_mails(&snapshot.mails) {
            result.floor = Some(error);
            return result;
        }

        if let Err(error) = self.save_todos(snapshot.saved_todos()) {
            result.floor = Some(error);
            return result;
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

    fn save_jobs(&mut self, jobs: crate::rack_store::JobsFile) -> Result<(), String> {
        if jobs != self.disk.jobs {
            let data = serde_json::to_vec(&jobs).map_err(|error| error.to_string())?;
            self.folder
                .replace(office_core::rack::JOBS_FILE, &data)
                .map_err(|error| error.to_string())?;
            self.disk.jobs = jobs;
        }
        Ok(())
    }

    fn save_todos(&mut self, todos: TodoFile) -> Result<(), String> {
        if todos != self.disk.todos {
            self.folder
                .replace(TODOS_FILE, &todos.to_json())
                .map_err(|error| error.to_string())?;
            self.disk.todos = todos;
        }
        Ok(())
    }

    fn save_mails(&mut self, mails: &Arc<MailList>) -> Result<(), String> {
        if *mails != self.disk.mails {
            let saved = self.folder.replace(MAIL_FILE, &mails.to_json());
            saved.map_err(|error| error.to_string())?;
            self.disk.mails = Arc::clone(mails);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use office_core::floor::FloorFile;
    use office_core::ids::TicketId;
    use office_core::mail::{MailAuthor, MailForm};
    use office_core::ticket::{TicketForm, TicketSource, TicketState};
    use office_core::todo::TodoTree;

    use super::*;

    /// A stop between two files must not look like damage.
    #[test]
    fn a_ticket_on_the_disk_always_has_its_mail() {
        let ada = AgentId::FIRST;
        let mut mails = MailList::default();
        let author = MailAuthor::Agent {
            id: ada,
            name: "Ada".into(),
        };
        let form = MailForm {
            body: "CSV?".into(),
            needs_answer: true,
            ..MailForm::default()
        };
        let mail = mails
            .send("Which?".into(), None, form, vec![], author, 1)
            .unwrap();
        let ticket = TicketId::FIRST;
        let form = TicketForm {
            title: "Export".into(),
            ..TicketForm::default()
        };
        let mut tickets = TicketList::default();
        tickets
            .create(ticket, form, vec![], TicketSource::user(), 1)
            .unwrap();
        tickets.give(ticket, ada, 1).unwrap();
        tickets.ask(ticket, ada, mail, "Which?", 1).unwrap();

        let root = tempfile::tempdir().unwrap();
        let folder = |name: &str| StateFolder::create(root.path().join(name)).unwrap();
        let disk = OnDisk {
            jobs: Default::default(),
            floor: Vec::new(),
            todos: TodoFile::default(),
            files: Arc::default(),
            mails: Arc::default(),
            tickets: Arc::default(),
            texts: BTreeMap::new(),
        };
        let mut saver = Saver::new(
            folder("floor"),
            folder("transcripts"),
            folder("copies"),
            disk,
        );
        let snapshot = |mails: &MailList, tickets: &TicketList| Snapshot {
            at: 0,
            jobs: None,
            change: 1,
            floor: FloorFile::default(),
            todos: Arc::new(TodoTree::default()),
            files: Arc::default(),
            mails: Arc::new(mails.clone()),
            tickets: Arc::new(tickets.clone()),
            leaving: Vec::new(),
            transcripts: Vec::new(),
            texts: BTreeMap::new(),
            old_files: Vec::new(),
            old_transcripts: Vec::new(),
        };
        assert_eq!(saver.save(snapshot(&mails, &tickets)).floor, None);
        let disk = StateFolder::create(root.path().join("floor")).unwrap();
        let read_mails = || {
            let data = disk.read(MAIL_FILE).unwrap().unwrap();
            MailList::parse(&data, |_| true).unwrap()
        };
        assert_eq!(read_mails(), mails);

        // The user deletes the mail, but the tickets cannot be written.
        let old = mails.clone();
        mails.delete(mail).unwrap();
        tickets.forget_mail(mail, |_| None, 2);
        let file = disk.file(TICKETS_FILE);
        let good = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("block")).unwrap();
        assert!(saver.save(snapshot(&mails, &tickets)).floor.is_some());
        assert_eq!(read_mails(), old, "the old ticket still has its mail");
        std::fs::remove_dir_all(&file).unwrap();
        std::fs::write(&file, good).unwrap();

        assert_eq!(saver.save(snapshot(&mails, &tickets)).floor, None);
        let left = read_mails();
        assert!(left.is_empty());
        let data = disk.read(TICKETS_FILE).unwrap().unwrap();
        let tickets = TicketList::parse(&data, |_| true, |mail| left.get(mail).is_some());
        let state = &tickets.unwrap().get(ticket).unwrap().state.clone();
        assert!(matches!(state, TicketState::NeedsYou { mail: None, .. }));
    }
}
