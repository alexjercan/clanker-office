//! Open the saved state of a project: read it, repair it, or import it from the C version.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use office_core::api::OpenAnswer;
use office_core::floor::{
    AgentRecord, FLOOR_FILE, FLOOR_LOCK, FloorFile, TRANSCRIPT_FOLDER, draft_file, job_log_file,
    transcript_file, unsent_file,
};
use office_core::ids::{AgentId, FileId};
use office_core::import;
use office_core::mail::{MAIL_FILE, MailList};

use office_core::printer::{FILES_FOLDER, FileList, PRINTER_FILE};
use office_core::repair::{repair, repair_mail, repair_printer, repair_tickets};
use office_core::settings::{FloorSettings, SOUNDS_FILE, THEME_FILE};
use office_core::state::{Folders, StateFolder, StateLock};
use office_core::ticket::{TICKETS_FILE, TicketList};
use office_core::time;
use office_core::todo::TodoTree;
use office_core::transcript::{LoadedTranscript, RecordBody, ToolState, Transcript};
use office_core::upgrade::{self, OLD_TICKETS_FOLDER, OldAttachment};

use crate::agent::{Agent, AgentTexts};
use crate::files::{Import, Strays};
use crate::jobs::Tail;
use crate::saver::{OnDisk, Saver};
use crate::state::Loaded;

const IN_USE: &str = "Another Clanker Office has this project open.";

pub(crate) struct Opened {
    pub loaded: Loaded,
    pub saver: Saver,
    pub lock: StateLock,
    /// Problems that did not stop the open.
    pub notices: Vec<String>,
}

/// The settings as small files.
pub(crate) fn settings_texts(settings: &FloorSettings) -> [(String, String); 2] {
    let theme = settings.theme.clone().unwrap_or_default();
    let sounds = FloorSettings::sounds_text(settings.sounds).to_owned();
    [
        (THEME_FILE.to_owned(), theme),
        (SOUNDS_FILE.to_owned(), sounds),
    ]
}

pub(crate) enum Found {
    Ready(Box<Opened>),
    OffersImport,
    /// The repair makes these changes.
    Damaged {
        error: String,
        repair: Vec<String>,
    },
}

/// The greatest agent ID with a transcript.
fn last_agent(folder: &StateFolder) -> Result<Option<AgentId>, String> {
    let entries = std::fs::read_dir(folder.path())
        .map_err(|error| format!("{}: {error}", folder.path().display()))?;
    let mut last = None;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", folder.path().display()))?;
        let name = entry.file_name();
        let digits: String = name
            .to_string_lossy()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let id = digits.parse().ok().and_then(AgentId::new);
        if let Some(id) = id
            && name.to_str() == Some(&transcript_file(id))
        {
            last = last.max(Some(id));
        }
    }
    Ok(last)
}

fn damaged_name(name: &str) -> String {
    format!("{name}.damaged-{}", time::now())
}

fn keep_copy(folder: &StateFolder, name: &str, data: &[u8]) -> Result<(), String> {
    folder
        .replace(&damaged_name(name), data)
        .map_err(|error| error.to_string())
}

/// The transcript of one agent, or its problems.
struct TranscriptFile {
    data: Vec<u8>,
    loaded: Result<LoadedTranscript, DamagedTranscript>,
}

/// A transcript that is not usable, and what a repair keeps of it.
struct DamagedTranscript {
    error: String,
    repaired: Transcript,
    problems: Vec<String>,
}

fn read_transcript(folder: &StateFolder, agent: AgentId) -> Result<TranscriptFile, String> {
    let name = transcript_file(agent);
    let data = folder
        .read(&name)
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let loaded = Transcript::load(&data).map_err(|error| {
        let (repaired, problems) = Transcript::repair(&data);
        DamagedTranscript {
            error,
            repaired,
            problems,
        }
    });
    Ok(TranscriptFile { data, loaded })
}

/// Transcripts can be large, so each agent has its own thread.
fn read_transcripts(
    folder: &StateFolder,
    agents: &[AgentRecord],
) -> Result<Vec<TranscriptFile>, String> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = agents
            .iter()
            .map(|agent| {
                let id = agent.id;
                scope.spawn(move || read_transcript(folder, id))
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|_| Err("Could not read a transcript.".to_owned()))
            })
            .collect()
    })
}

/// It can take some time, so it must not run in the thread of the user interface.
pub(crate) fn open(
    folders: &Folders,
    project: &Path,
    answer: Option<OpenAnswer>,
) -> Result<Found, String> {
    let text = |error: office_core::state::StateError| error.to_string();
    let folder = StateFolder::create(folders.floor(project)).map_err(text)?;
    let lock = folder.try_lock(FLOOR_LOCK).map_err(text)?.ok_or(IN_USE)?;
    let transcripts = StateFolder::create(folder.path().join(TRANSCRIPT_FOLDER)).map_err(text)?;
    let mut data = folder.read(FLOOR_FILE).map_err(text)?;
    let last = last_agent(&transcripts)?;
    let repairs = answer == Some(OpenAnswer::Repair);

    // An import that did not end left only files that a new import writes again.
    let unfinished = folder.file(import::IMPORT_MARK).is_file();
    let is_new = data.is_none() && (last.is_none() || unfinished);
    if is_new && import::is_available(folders, project)? {
        match answer {
            Some(OpenAnswer::Import) => {
                import::read(folders, project, time::now())?
                    .ok_or("There is no state of the earlier version any more.")?
                    .write(&folder)?;
                data = folder.read(FLOOR_FILE).map_err(text)?;
            }
            // The empty file keeps the answer of the user.
            Some(OpenAnswer::StartEmpty) => {
                let empty = FloorFile {
                    last_agent: last,
                    ..FloorFile::default()
                };
                let empty = empty.to_json();
                folder
                    .replace(FLOOR_FILE, &empty)
                    .and_then(|()| folder.remove(import::IMPORT_MARK))
                    .map_err(text)?;
                data = Some(empty);
            }
            _ => return Ok(Found::OffersImport),
        }
    }

    let mut changes = Vec::new();
    let mut errors = Vec::new();
    let path = folder.file(FLOOR_FILE);
    let (mut file, todos) = match &data {
        None if last.is_none() => (FloorFile::default(), TodoTree::default()),
        None => {
            errors.push(format!(
                "{}: the file is missing, but there are conversations",
                path.display()
            ));
            changes.push(
                "The new floor is empty. The files of the old conversations stay in the folder."
                    .to_owned(),
            );
            let file = FloorFile {
                last_agent: last,
                ..FloorFile::default()
            };
            (file, TodoTree::default())
        }
        Some(data) => match FloorFile::parse(data) {
            Ok(parsed) => parsed,
            Err(error) => {
                errors.push(format!("{}: {error}", path.display()));
                let repaired = repair(data, last);
                changes.extend(repaired.changes);
                (repaired.file, repaired.todos)
            }
        },
    };
    let floor_damaged = !errors.is_empty();

    let mut printer = Printer::read(&folder)?;
    errors.extend(printer.error.clone());
    changes.extend(std::mem::take(&mut printer.changes));
    let mut mails = Mails::read(&folder, &printer)?;
    errors.extend(mails.error.clone());
    changes.extend(std::mem::take(&mut mails.changes));
    let mut store = Tickets::read(&folder, &printer, &mails.list)?;
    errors.extend(store.error.clone());
    changes.extend(std::mem::take(&mut store.changes));

    let mut notices = Vec::new();
    let mut agents = Vec::new();
    let files = read_transcripts(&transcripts, &file.agents)?;
    for (record, found) in file.agents.iter().zip(files) {
        let name = transcript_file(record.id);
        let (transcript, rewrite) = match found.loaded {
            Ok(loaded) => {
                let warning = loaded.warning;
                notices.extend(warning.map(|warning| format!("{}: {warning}", record.name)));
                (loaded.transcript, loaded.rewrite)
            }
            Err(damaged) => {
                let file = transcripts.file(&name);
                errors.push(format!("{}: {}", file.display(), damaged.error));
                changes.extend(
                    damaged
                        .problems
                        .iter()
                        .map(|problem| format!("{}: {problem}", record.name)),
                );
                if repairs {
                    keep_copy(&transcripts, &name, &found.data)?;
                }
                (damaged.repaired, repairs)
            }
        };
        let can_write = errors.is_empty() || repairs;
        if rewrite && can_write {
            transcripts
                .replace(&name, &transcript.to_jsonl())
                .map_err(text)?;
        }
        agents.push((record.clone(), transcript));
    }
    if !errors.is_empty() && !repairs {
        return Ok(Found::Damaged {
            error: errors.join("\n"),
            repair: changes,
        });
    }
    let mut saved = data.unwrap_or_default();
    if floor_damaged {
        if !saved.is_empty() {
            keep_copy(&folder, FLOOR_FILE, &saved)?;
        }
        let mut repaired = file.clone();
        repaired.todos = todos.save();
        saved = repaired.to_json();
        folder.replace(FLOOR_FILE, &saved).map_err(text)?;
    }
    notices.extend(printer.mend(&folder)?);
    let had_files = file
        .agents
        .iter()
        .any(|agent| !agent.presented_files.is_empty());
    let mut import = Import::new(&printer.copies, &mut printer.list);
    import.attachments(&folder, &store.old, &mut store.list)?;
    let lost_attachment = !import.problems.is_empty();
    import.presented(&mut file.agents)?;
    notices.append(&mut import.problems);
    let mut files = Arc::new(printer.list);
    if mails.data.is_none() {
        mails.list = MailList::start(&store.list, &todos);
    }
    files.settle(&store.list, &mails.list, time::now());
    // The index comes first, because the mails and the tickets use its IDs. The old data goes at the end.
    if printer.data != files.to_json() {
        folder
            .replace(PRINTER_FILE, &files.to_json())
            .map_err(text)?;
    }
    mails.save(&folder)?;
    store.save(&folder, lost_attachment)?;
    if had_files {
        let mut new = file.clone();
        new.todos = todos.save();
        saved = new.to_json();
        folder.replace(FLOOR_FILE, &saved).map_err(text)?;
    }
    let mut tickets = store.list;
    let saved_tickets = tickets.clone();
    // The app ended while an agent had a ticket.
    tickets.reset_planning(time::now());

    let mut texts = BTreeMap::new();
    let mut read_text = |name: String| -> Result<String, String> {
        let data = folder.read(&name).map_err(text)?.unwrap_or_default();
        let value = String::from_utf8(data).unwrap_or_else(|error| {
            notices.push(format!("{name}: a part of the text is not valid UTF-8."));
            String::from_utf8_lossy(error.as_bytes()).into_owned()
        });
        texts.insert(name, value.clone());
        Ok(value)
    };
    let mut live = Vec::new();
    for (record, transcript) in agents {
        let texts = AgentTexts {
            draft: read_text(draft_file(record.id))?,
            returned: read_text(unsent_file(record.id))?,
        };
        live.push(Agent::load(record, transcript, texts));
    }
    prepare(&folder, &mut live, &mut notices);
    let settings = FloorSettings::load(&folder);
    // A damaged file stays until the user changes the setting.
    texts.extend(settings_texts(&settings.value));
    Ok(Found::Ready(Box::new(Opened {
        loaded: Loaded {
            file,
            todos,
            mails: mails.list.clone(),
            tickets,
            files: Arc::clone(&files),
            files_folder: printer.copies.path().to_owned(),
            agents: live,
            settings: settings.value,
            settings_problem: settings.warning,
        },
        saver: Saver::new(
            folder,
            transcripts,
            printer.copies,
            OnDisk {
                floor: saved,
                files,
                mails: Arc::new(mails.list),
                tickets: Arc::new(saved_tickets),
                texts,
            },
        ),
        lock,
        notices,
    })))
}

/// The files of the printer as they are on the disk.
struct Printer {
    copies: StateFolder,
    /// The content of the index. A new floor has none.
    data: Vec<u8>,
    list: FileList,
    strays: Strays,
    error: Option<String>,
    changes: Vec<String>,
}

impl Printer {
    fn read(folder: &StateFolder) -> Result<Self, String> {
        let text = |error: office_core::state::StateError| error.to_string();
        let copies = StateFolder::create(folder.path().join(FILES_FOLDER)).map_err(text)?;
        let data = folder.read(PRINTER_FILE).map_err(text)?;
        let (list, problem, mut changes) = match data.as_deref().map(FileList::parse) {
            None => (FileList::default(), None, Vec::new()),
            Some(Ok(list)) => (list, None, Vec::new()),
            Some(Err(error)) => {
                let (list, changes) = repair_printer(data.as_deref().unwrap_or_default());
                (list, Some(error), changes)
            }
        };
        let strays = Strays::find(&copies, &list).map_err(text)?;
        // The index of a new floor comes before its first copy.
        let missing = "the file is missing, but there are copies in the printer".to_owned();
        let problem = problem.or((data.is_none() && !strays.copies.is_empty()).then_some(missing));
        if problem.is_some() {
            let kept =
                |copy: &String| format!("{copy:?} stays in the printer, without its details.");
            changes.extend(strays.copies.values().map(kept));
        }
        let path = folder.file(PRINTER_FILE);
        Ok(Self {
            copies,
            data: data.unwrap_or_default(),
            list,
            strays,
            error: problem.map(|problem| format!("{}: {problem}", path.display())),
            changes,
        })
    }

    /// Also a copy without an entry counts, if the repair makes one for it.
    fn has(&self, file: FileId) -> bool {
        self.list.get(file).is_some()
            || self.error.is_some() && self.strays.copies.contains_key(&file)
    }

    /// The greatest used ID.
    fn last_id(&self) -> Option<FileId> {
        let last = self.strays.copies.last_key_value().map(|(id, _)| *id);
        last.max(self.list.last_id())
    }

    /// Bring the index and the folder to the same state. Returns a problem that does not stop the open.
    fn mend(&mut self, folder: &StateFolder) -> Result<Option<String>, String> {
        if self.error.is_some() {
            if !self.data.is_empty() {
                keep_copy(folder, PRINTER_FILE, &self.data)?;
            }
            self.strays.adopt(&self.copies, &mut self.list)?;
            return Ok(None);
        }
        if self.data.is_empty() {
            self.data = self.list.to_json();
            folder
                .replace(PRINTER_FILE, &self.data)
                .map_err(|error| error.to_string())?;
        }
        let removed = self.strays.remove(&self.copies);
        Ok(removed.err().map(|error| error.to_string()))
    }
}

/// The mails as they are on the disk.
struct Mails {
    /// The content of the file. A new floor has none, and one from before the mail machine.
    data: Option<Vec<u8>>,
    list: MailList,
    error: Option<String>,
    changes: Vec<String>,
}

impl Mails {
    fn read(folder: &StateFolder, printer: &Printer) -> Result<Self, String> {
        let data = folder.read(MAIL_FILE).map_err(|error| error.to_string())?;
        let is_stored = |file| printer.has(file);
        let (mut error, mut changes) = (None, Vec::new());
        let list = data.as_deref().map_or_else(MailList::default, |data| {
            MailList::parse(data, is_stored).unwrap_or_else(|problem| {
                let path = folder.file(MAIL_FILE);
                error = Some(format!("{}: {problem}", path.display()));
                let (repaired, problems) = repair_mail(data, is_stored);
                changes = problems;
                repaired
            })
        });
        Ok(Self {
            data,
            list,
            error,
            changes,
        })
    }

    /// Write the first file of a floor, or a repaired one.
    fn save(&self, folder: &StateFolder) -> Result<(), String> {
        if self.error.is_some() {
            keep_copy(folder, MAIL_FILE, self.data.as_deref().unwrap_or_default())?;
        }
        if self.error.is_some() || self.data.is_none() {
            folder
                .replace(MAIL_FILE, &self.list.to_json())
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// The tickets as they are on the disk.
struct Tickets {
    /// The content of the file. A new floor has none.
    data: Vec<u8>,
    list: TicketList,
    /// The files that are not in the printer yet.
    old: Vec<OldAttachment>,
    is_old: bool,
    error: Option<String>,
    changes: Vec<String>,
}

impl Tickets {
    fn read(folder: &StateFolder, printer: &Printer, mails: &MailList) -> Result<Self, String> {
        let data = folder
            .read(TICKETS_FILE)
            .map_err(|error| error.to_string())?;
        let new = data
            .as_deref()
            .and_then(|data| upgrade::tickets(data, printer.last_id()));
        let is_old = new.is_some();
        let (new, old) = new.unzip();
        let old = old.unwrap_or_default();
        let is_mail = |mail| mails.get(mail).is_some();
        let is_stored = |file| printer.has(file) || old.iter().any(|old| old.id == file);
        let (mut error, mut changes) = (None, Vec::new());
        let list = match new.as_ref().or(data.as_ref()) {
            None => TicketList::default(),
            Some(data) => TicketList::parse(data, is_stored, is_mail).unwrap_or_else(|problem| {
                let path = folder.file(TICKETS_FILE);
                error = Some(format!("{}: {problem}", path.display()));
                let (repaired, problems) = repair_tickets(data, is_stored, is_mail);
                changes = problems;
                repaired
            }),
        };
        Ok(Self {
            data: data.unwrap_or_default(),
            list,
            old,
            is_old,
            error,
            changes,
        })
    }

    /// Write the new form. After that, nothing needs the old folder. It stays under another name if a file in it
    /// is not in the printer.
    fn save(&self, folder: &StateFolder, lost_file: bool) -> Result<(), String> {
        let text = |error: office_core::state::StateError| error.to_string();
        if self.error.is_some() {
            keep_copy(folder, TICKETS_FILE, &self.data)?;
        }
        if self.error.is_some() || self.is_old {
            let data = self.list.to_json();
            folder.replace(TICKETS_FILE, &data).map_err(text)?;
        }
        let old = folder.file(OLD_TICKETS_FOLDER);
        if lost_file && old.is_dir() {
            let kept = damaged_name(OLD_TICKETS_FOLDER);
            return std::fs::rename(&old, folder.file(&kept))
                .map_err(|error| format!("{}: {error}", old.display()));
        }
        folder.remove_folder(OLD_TICKETS_FOLDER).map_err(text)
    }
}

/// Add what is not in the files in the same form.
fn prepare(folder: &StateFolder, agents: &mut [Agent], notices: &mut Vec<String>) {
    // A message in a queue still waits for its delivery.
    let queued: Vec<_> = agents
        .iter()
        .flat_map(|agent| agent.messages.iter())
        .filter_map(|message| Some((message.sender, message.record?)))
        .collect();
    for agent in agents {
        for (_, record) in queued.iter().filter(|(sender, _)| *sender == agent.id) {
            agent.transcript.update(*record, |body| {
                if let RecordBody::PeerOut(peer) = body {
                    peer.state = ToolState::Running;
                }
            });
        }
        let id = agent.id;
        for job in &mut agent.jobs {
            let path = folder.file(&job_log_file(id, job.id));
            match Tail::read(&path) {
                Ok(tail) => job.tail = tail,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => notices.push(format!("{}: {error}", path.display())),
            }
        }
    }
}
