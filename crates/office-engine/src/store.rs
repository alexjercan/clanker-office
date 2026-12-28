//! Open the saved state of a project: read it, or repair it.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use office_core::api::OpenAnswer;
use office_core::floor::{
    self, AgentRecord, FLOOR_FILE, FLOOR_LOCK, FloorFile, TRANSCRIPT_FOLDER, draft_file,
    job_log_file, transcript_file, unsent_file,
};
use office_core::ids::{AgentId, FileId};
use office_core::json;
use office_core::mail::{self, MAIL_FILE, MailList};
use office_core::printer::{self, FILES_FOLDER, FileList, PRINTER_FILE};
use office_core::repair::{repair, repair_mail, repair_printer, repair_tickets, repair_todos};
use office_core::settings::{FloorSettings, SOUNDS_FILE, THEME_FILE};
use office_core::state::{Folders, StateFolder, StateLock};
use office_core::ticket::{self, TICKETS_FILE, TicketList};
use office_core::time;
use office_core::todo::{self, TODOS_FILE, TodoTree};
use office_core::transcript::{LoadedTranscript, RecordBody, ToolState, Transcript};

use crate::agent::{Agent, AgentTexts};
use crate::files::Strays;
use crate::jobs::Tail;
use crate::saver::{OnDisk, Saver};
use crate::state::Loaded;

pub(crate) const IN_USE: &str = "Another Clanker Office has this project open.";
const MISSING: &str = "the file is missing, but this office is not new";
const MISSING_INDEX: &str = "the file is missing, but there are copies in the printer";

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
    InUse,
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

fn keep_copy(folder: &StateFolder, name: &str, data: &[u8]) -> Result<(), String> {
    folder
        .replace(&format!("{name}.damaged-{}", time::now()), data)
        .map_err(|error| error.to_string())
}

/// Read a file of the floor. Another version is an error, and not damage that a repair can change.
fn read_file(folder: &StateFolder, name: &str, version: u32) -> Result<Option<Vec<u8>>, String> {
    let data = folder.read(name).map_err(|error| error.to_string())?;
    if let Some(data) = &data {
        json::check_version(data, version)
            .map_err(|error| format!("{}: {error}", folder.file(name).display()))?;
    }
    Ok(data)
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
    let Some(lock) = folder.try_lock(FLOOR_LOCK).map_err(text)? else {
        return Ok(Found::InUse);
    };
    let transcripts = StateFolder::create(folder.path().join(TRANSCRIPT_FOLDER)).map_err(text)?;
    let data = read_file(&folder, FLOOR_FILE, floor::VERSION)?;
    let last = last_agent(&transcripts)?;
    // The first open writes the files of the printer and the mails before all others.
    let is_new = data.is_none() && last.is_none() && !folder.file(TICKETS_FILE).exists();
    let repairs = answer == Some(OpenAnswer::Repair);

    let mut changes = Vec::new();
    let mut errors = Vec::new();
    let path = folder.file(FLOOR_FILE);
    let file = match &data {
        None if last.is_none() => FloorFile::default(),
        None => {
            errors.push(format!(
                "{}: the file is missing, but there are conversations",
                path.display()
            ));
            changes.push(
                "The new floor is empty. The files of the old conversations stay in the folder."
                    .to_owned(),
            );
            FloorFile {
                last_agent: last,
                ..FloorFile::default()
            }
        }
        Some(data) => match FloorFile::parse(data) {
            Ok(parsed) => parsed,
            Err(error) => {
                errors.push(format!("{}: {error}", path.display()));
                let repaired = repair(data, last);
                changes.extend(repaired.changes);
                repaired.file
            }
        },
    };
    let floor_damaged = !errors.is_empty();

    let mut printer = Printer::read(&folder, is_new)?;
    errors.extend(printer.error.clone());
    changes.extend(std::mem::take(&mut printer.changes));
    let mut mails = Mails::read(&folder, &printer, is_new)?;
    errors.extend(mails.error.clone());
    changes.extend(std::mem::take(&mut mails.changes));
    let mut store = Tickets::read(&folder, &printer, &mails.list)?;
    errors.extend(store.error.clone());
    changes.extend(std::mem::take(&mut store.changes));

    let todo_data = read_file(&folder, TODOS_FILE, todo::VERSION)?;
    let todo_path = folder.file(TODOS_FILE);
    let mut todos_damaged = false;
    let has_agent = |id| file.agents.iter().any(|agent| agent.id == id);
    let has_file = |id| printer.has(id);
    let todos = match &todo_data {
        Some(data) => TodoTree::parse(data, has_agent, has_file).unwrap_or_else(|error| {
            errors.push(format!("{}: {error}", todo_path.display()));
            let (repaired, problems) = repair_todos(data, has_agent, has_file);
            changes.extend(problems);
            todos_damaged = true;
            repaired
        }),
        None => {
            if !is_new {
                errors.push(format!("{}: the file is missing", todo_path.display()));
                changes.push("The new Whiteboard is empty.".into());
            }
            TodoTree::default()
        }
    };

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
        saved = file.to_json();
        folder.replace(FLOOR_FILE, &saved).map_err(text)?;
    }
    notices.extend(printer.mend(&folder)?);
    let mut files = Arc::new(printer.list);
    if mails.error.is_some() {
        mails.list.skip_reports(&store.list, &todos);
    }
    files.settle(&store.list, &mails.list, &todos, time::now());
    // The index comes first, because the mails and the tickets use its IDs.
    if printer.data != files.to_json() {
        folder
            .replace(PRINTER_FILE, &files.to_json())
            .map_err(text)?;
    }
    mails.save(&folder)?;
    store.save(&folder)?;
    let todo_data_missing_or_damaged = todo_data.is_none() || todos_damaged;
    if todos_damaged {
        keep_copy(&folder, TODOS_FILE, &todo_data.unwrap_or_default())?;
    }
    if todo_data_missing_or_damaged {
        folder
            .replace(TODOS_FILE, &todos.save().to_json())
            .map_err(text)?;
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
    let (rack, jobs) = crate::rack_store::Rack::open(&folder, &mut live);
    notices.extend(rack.commands_error.iter().cloned());
    notices.extend(rack.jobs_error.iter().cloned());
    let settings = FloorSettings::load(&folder);
    // A damaged file stays until the user changes the setting.
    texts.extend(settings_texts(&settings.value));
    let saved_todos = todos.save();
    Ok(Found::Ready(Box::new(Opened {
        loaded: Loaded {
            rack,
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
                jobs,
                floor: saved,
                todos: saved_todos,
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
    fn read(folder: &StateFolder, is_new: bool) -> Result<Self, String> {
        let text = |error: office_core::state::StateError| error.to_string();
        let copies = StateFolder::create(folder.path().join(FILES_FOLDER)).map_err(text)?;
        let data = read_file(folder, PRINTER_FILE, printer::VERSION)?;
        let (list, mut problem, mut changes) = match data.as_deref().map(FileList::parse) {
            None => (FileList::default(), None, Vec::new()),
            Some(Ok(list)) => (list, None, Vec::new()),
            Some(Err(error)) => {
                let (list, changes) = repair_printer(data.as_deref().unwrap_or_default());
                (list, Some(error), changes)
            }
        };
        let strays = Strays::find(&copies, &list).map_err(text)?;
        // The index of a new floor comes before its first copy.
        if data.is_none() && !strays.copies.is_empty() {
            problem = Some(MISSING_INDEX.to_owned());
        } else if data.is_none() && !is_new {
            problem = Some(MISSING.to_owned());
            changes.push("The new printer is empty.".to_owned());
        }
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
    /// The content of the file. A new floor has none.
    data: Option<Vec<u8>>,
    list: MailList,
    error: Option<String>,
    changes: Vec<String>,
}

impl Mails {
    fn read(folder: &StateFolder, printer: &Printer, is_new: bool) -> Result<Self, String> {
        let data = read_file(folder, MAIL_FILE, mail::VERSION)?;
        let is_stored = |file| printer.has(file);
        let (list, problem, changes) = match &data {
            None if is_new => (MailList::default(), None, Vec::new()),
            None => {
                let change = "The new file has no mails.".to_owned();
                (MailList::default(), Some(MISSING.to_owned()), vec![change])
            }
            Some(data) => match MailList::parse(data, is_stored) {
                Ok(list) => (list, None, Vec::new()),
                Err(problem) => {
                    let (list, changes) = repair_mail(data, is_stored);
                    (list, Some(problem), changes)
                }
            },
        };
        let path = folder.file(MAIL_FILE);
        let error = problem.map(|problem| format!("{}: {problem}", path.display()));
        Ok(Self {
            data,
            list,
            error,
            changes,
        })
    }

    /// Write the first file of a floor, or a repaired one.
    fn save(&self, folder: &StateFolder) -> Result<(), String> {
        if self.error.is_some()
            && let Some(data) = &self.data
        {
            keep_copy(folder, MAIL_FILE, data)?;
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
    error: Option<String>,
    changes: Vec<String>,
}

impl Tickets {
    fn read(folder: &StateFolder, printer: &Printer, mails: &MailList) -> Result<Self, String> {
        let data = read_file(folder, TICKETS_FILE, ticket::VERSION)?;
        let is_mail = |mail| mails.get(mail).is_some();
        let is_stored = |file| printer.has(file);
        let (mut error, mut changes) = (None, Vec::new());
        let list = match &data {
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
            error,
            changes,
        })
    }

    /// Write a repaired file.
    fn save(&self, folder: &StateFolder) -> Result<(), String> {
        if self.error.is_none() {
            return Ok(());
        }
        keep_copy(folder, TICKETS_FILE, &self.data)?;
        folder
            .replace(TICKETS_FILE, &self.list.to_json())
            .map_err(|error| error.to_string())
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
