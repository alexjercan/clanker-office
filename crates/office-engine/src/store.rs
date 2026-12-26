//! Open the saved state of a project: read it, repair it, or import it from the C version.

use std::collections::BTreeMap;
use std::path::Path;

use office_core::api::OpenAnswer;
use office_core::floor::{
    AgentRecord, FLOOR_FILE, FLOOR_LOCK, FloorFile, TRANSCRIPT_FOLDER, draft_file, job_log_file,
    transcript_file, unsent_file,
};
use office_core::ids::AgentId;
use office_core::import;
use office_core::repair::{repair, repair_tickets};
use office_core::settings::{FloorSettings, SOUNDS_FILE, THEME_FILE};
use office_core::state::{Folders, StateFolder, StateLock};
use office_core::ticket::{TICKETS_FILE, TICKETS_FOLDER, TicketList};
use office_core::time;
use office_core::todo::TodoTree;
use office_core::transcript::{LoadedTranscript, RecordBody, ToolState, Transcript};

use crate::agent::{Agent, AgentTexts};
use crate::jobs::Tail;
use crate::saver::Saver;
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

fn keep_copy(folder: &StateFolder, name: &str, data: &[u8]) -> Result<(), String> {
    folder
        .replace(&format!("{name}.damaged-{}", time::now()), data)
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
    let (file, todos) = match &data {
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

    let tickets_data = folder.read(TICKETS_FILE).map_err(text)?;
    let mut tickets_damaged = false;
    let mut tickets = match tickets_data.as_deref().map(TicketList::parse) {
        None => TicketList::default(),
        Some(Ok(tickets)) => tickets,
        Some(Err(error)) => {
            tickets_damaged = true;
            errors.push(format!("{}: {error}", folder.file(TICKETS_FILE).display()));
            let (repaired, problems) = repair_tickets(tickets_data.as_deref().unwrap_or_default());
            changes.extend(problems);
            repaired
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
        let mut repaired = file.clone();
        repaired.todos = todos.save();
        saved = repaired.to_json();
        folder.replace(FLOOR_FILE, &saved).map_err(text)?;
    }
    if tickets_damaged {
        keep_copy(
            &folder,
            TICKETS_FILE,
            tickets_data.as_deref().unwrap_or_default(),
        )?;
        folder
            .replace(TICKETS_FILE, &tickets.to_json())
            .map_err(text)?;
    }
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
            tickets,
            ticket_folder: folder.path().join(TICKETS_FOLDER),
            agents: live,
            settings: settings.value,
            settings_problem: settings.warning,
        },
        saver: Saver::new(folder, transcripts, saved, saved_tickets, texts),
        lock,
        notices,
    })))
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
