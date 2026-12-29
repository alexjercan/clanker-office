//! The state on the disk: repair, restarts, and the kill of the app during writes.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use common::{World, environment, form, resources, until};
use office_core::agent::{AgentState, ProcessState};
use office_core::api::{Command, OfficeApi, OpenAnswer, OpenState, Outcome};
use office_core::floor::FloorFile;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::mail::MAIL_FILE;
use office_core::models::ModelCatalog;
use office_core::printer::PRINTER_FILE;
use office_core::recent::RecentFile;
use office_core::settings::VoiceSettings;
use office_core::state::{Folders, StateFolder, project_key};
use office_core::ticket::{TICKETS_FILE, TicketList};
use office_core::todo::{TodoChange, TodoFields};
use office_core::transcript::{PeerMessage, RecordBody, Transcript};
use office_engine::{Office, OfficeOptions};
use serde_json::{Value, json};

const FLOOR: &str = "floor.json";
const TRANSCRIPT: &str = "transcripts/agent-1.jsonl";

/// The copies of a file from before the repair.
fn copies(file: &Path) -> Vec<Vec<u8>> {
    let name = file.file_name().unwrap().to_str().unwrap().to_owned();
    fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let found = path.file_name().unwrap().to_str().unwrap();
            found.starts_with(&format!("{name}.damaged-"))
        })
        .map(|path| fs::read(path).unwrap())
        .collect()
}

/// A closed project with one agent that had a turn.
fn closed_project(world: &mut World) -> (AgentId, PathBuf) {
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.turn(ada, "first");
    floor.todo(TodoFields::default());
    let folder = floor.state_folder();
    drop(floor);
    world.restart();
    (ada, folder)
}

fn damaged(state: OpenState) -> (String, Vec<String>) {
    match state {
        OpenState::Damaged { error, repair } => (error, repair),
        state => panic!("{state:?}"),
    }
}

#[test]
fn a_damaged_floor_file_names_the_field_and_the_repair_keeps_a_copy() {
    let mut world = World::new();
    let (ada, folder) = closed_project(&mut world);
    let file = folder.join(FLOOR);
    let mut state: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["agents"][0]["desk"] = json!(99);
    let bad = state.to_string().into_bytes();
    fs::write(&file, &bad).unwrap();

    let opening = world.office().open(&world.project());
    let (error, repair) = damaged(world.opened(opening));
    assert!(
        error.contains("floor.json") && error.contains("agents[0].desk"),
        "{error}"
    );
    assert_eq!(repair.len(), 1, "{repair:?}");
    assert_eq!(
        fs::read(&file).unwrap(),
        bad,
        "nothing changes without the user"
    );
    assert!(copies(&file).is_empty());

    let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
        panic!("the repair failed");
    };
    assert_eq!(copies(&file), [bad]);
    let floor = world.floor(id);
    assert_eq!(floor.agent(ada).summary.name, "Ada");
    assert_eq!(floor.view().todos.save().tasks.len(), 1);
    assert_eq!(floor.turn(ada, "recall"), "First: first");
}

#[test]
fn a_floor_file_that_is_not_json_is_kept_too() {
    let mut world = World::new();
    let (ada, folder) = closed_project(&mut world);
    let file = folder.join(FLOOR);
    let good = fs::read(&file).unwrap();
    let cut = good[..good.len() / 2].to_vec();
    fs::write(&file, &cut).unwrap();
    let transcript = fs::read(folder.join(TRANSCRIPT)).unwrap();
    let opening = world.office().open(&world.project());
    damaged(world.opened(opening));
    let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
        panic!("the repair failed");
    };
    assert_eq!(copies(&file), [cut]);
    // The old conversation stays, and a new agent does not get its ID.
    let floor = world.floor(id);
    let bob = floor.hire("Bob", Harness::Claude, None);
    assert_ne!(ada, bob);
    assert_eq!(fs::read(folder.join(TRANSCRIPT)).unwrap(), transcript);
}

#[test]
fn a_damaged_transcript_keeps_its_good_records_and_a_copy() {
    let mut world = World::new();
    let (ada, folder) = closed_project(&mut world);
    let file = folder.join(TRANSCRIPT);
    let good = fs::read_to_string(&file).unwrap();
    let bad = format!("this is not a record\n{good}");
    fs::write(&file, &bad).unwrap();
    let opening = world.office().open(&world.project());
    let (error, repair) = damaged(world.opened(opening));
    assert!(error.contains("agent-1.jsonl"), "{error}");
    assert!(!repair.is_empty());
    assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
        panic!("the repair failed");
    };
    assert_eq!(copies(&file), [bad.into_bytes()]);
    assert_eq!(world.floor(id).prompts(ada), ["first"]);

    // A last line that is not complete is only a warning: the app ended during a write.
    world.restart();
    let mut open = fs::OpenOptions::new().append(true).open(&file).unwrap();
    open.write_all(b"{\"id\":99,\"us").unwrap();
    drop(open);
    let floor = world.open();
    assert_eq!(floor.prompts(ada), ["first"]);
    let notices = floor.api.drain_notices();
    assert!(
        notices.iter().any(|text| text.starts_with("Ada: ")),
        "{notices:?}"
    );
}

/// All files below a folder with their content.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    found
}

#[test]
fn the_state_of_the_c_version_is_never_read() {
    let mut world = World::new();
    let project = world.project().canonicalize().unwrap();
    let app = StateFolder::create(world.path("state/clanker-office")).unwrap();
    let floor = StateFolder::create(app.path().join(project_key(&project))).unwrap();
    let clanker = StateFolder::create(world.path("state/clanker")).unwrap();
    let agents = json!({
        "agents": [{
            "id": 1, "parentId": 0, "desk": 1, "avatar": 2, "collapsed": false, "name": "Old Ada",
            "provider": "claude", "model": "opus", "thinking": "high", "compactThreshold": 0,
            "autoClaimTodos": false, "toolSerial": 0, "transcript": "\u{1e}You: Hello", "session": false,
        }],
        "version": 1, "selected": 1, "lastId": 1, "lastMessage": 0,
    });
    let write = |folder: &StateFolder, name: &str, data: &Value| {
        folder.replace(name, data.to_string().as_bytes()).unwrap();
    };
    write(&floor, "agents.json", &agents);
    write(&app, "recent.json", &json!({"folders": ["/old"]}));
    for folder in [&app, &clanker] {
        write(folder, "models.json", &json!({"claude": [{"id": "old"}]}));
        let voice = json!({"url": "http://old", "model": "", "keyEnv": ""});
        write(folder, "voice.json", &voice);
    }
    let old = || [&app, &clanker].map(|folder| files(folder.path()));
    let before = old();

    for _ in 0..2 {
        assert!(world.open().view().agents.is_empty());
        let recent = RecentFile::new(world.folders()).load().unwrap();
        assert_eq!(recent.floors().len(), 1);
        assert_eq!(recent.floors()[0].path, project);
        let models = ModelCatalog::load(&world.folders()).unwrap().value;
        assert_eq!(models, ModelCatalog::defaults());
        let voice = VoiceSettings::load(&world.folders()).unwrap().value;
        assert_eq!(voice, VoiceSettings::default());
        world.restart();
    }
    assert_eq!(old(), before);
}

#[test]
fn another_version_is_an_error_without_a_repair() {
    let mut world = World::new();
    let (_, folder) = closed_project(&mut world);
    let state = StateFolder::open(&folder).unwrap().unwrap();
    let tickets = TicketList::default().to_json();
    state.replace(TICKETS_FILE, &tickets).unwrap();
    for name in [
        FLOOR,
        PRINTER_FILE,
        MAIL_FILE,
        TICKETS_FILE,
        office_core::todo::TODOS_FILE,
    ] {
        let file = folder.join(name);
        let good = fs::read(&file).unwrap();
        let mut state: Value = serde_json::from_slice(&good).unwrap();
        let known = state["version"].take();
        let previous_floor = (name == FLOOR).then_some(2);
        for other in [0, 9].into_iter().chain(previous_floor) {
            state["version"] = json!(other);
            let text = state.to_string();
            fs::write(&file, &text).unwrap();
            let opening = world.office().open(&world.project());
            let expected = format!(
                "{}: version: {other} is not supported. Use {known}.",
                file.display()
            );
            assert_eq!(world.opened(opening), OpenState::Failed(expected));
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
        assert!(copies(&file).is_empty());
        fs::write(&file, good).unwrap();
    }
    assert_eq!(world.open().view().agents.len(), 1);
}

#[test]
fn queued_messages_survive_a_restart_and_lost_jobs_are_reported() {
    let mut world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let bob = floor.hire("Bob", Harness::Copilot, Some(lead));
    floor.turn(bob, "first");
    world.mcp(Harness::Copilot).ok(
        "background_start",
        json!({"description": "Keep a job open during shutdown", "argv": ["sleep", "100"]}),
    );
    floor.hold(ada);
    let mcp = world.mcp(Harness::Claude);
    mcp.ok(
        "send_message",
        json!({"agent_id": ada, "message": "after the restart"}),
    );
    floor.api.save_draft(lead, "my draft");
    let file = floor.state_folder().join(FLOOR);
    until("the state has the message", || {
        // The first save can come later.
        let text = fs::read_to_string(&file).ok()?;
        (text.contains("after the restart") && text.contains("sleep")).then_some(())
    });
    drop(floor);
    world.restart();
    let floor = world.open();
    assert_eq!(floor.api.draft(lead), "my draft");
    floor.wait_reply(ada, "after the restart");
    let sent = || {
        floor.texts(lead, |body| match body {
            RecordBody::PeerOut(PeerMessage { state, .. }) => Some(format!("{state:?}")),
            _ => None,
        })
    };
    until("the sender knows", || (sent() == ["Done"]).then_some(()));
    // An agent without work did not start.
    assert_eq!(floor.agent(lead).summary.process, ProcessState::Sleeping);
    assert_eq!(world.starts(Harness::Claude), 1);

    let job = floor.agent(bob).jobs[0].clone();
    assert!(!job.state.is_active(), "{job:?}");
    floor.prompt(bob, "hello");
    floor.wait_reply(bob, "Clanker background job #1 failed");
}

#[test]
fn a_large_transcript_does_not_slow_the_user_interface() {
    const RECORDS: u32 = 5000;
    let mut world = World::new();
    let (ada, folder) = closed_project(&mut world);
    let mut large = Transcript::default();
    let text = "word ".repeat(2000);
    for number in 0..RECORDS {
        let text = format!("{number} {text}");
        large.push(Some(1), RecordBody::Assistant { text });
    }
    let data = large.to_jsonl();
    assert!(data.len() > 50_000_000);
    let file = folder.join(TRANSCRIPT);
    fs::write(&file, &data).unwrap();

    let start = Instant::now();
    let opening = world.office().open(&world.project());
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "open must not wait"
    );
    let OpenState::Ready(id) = world.opened(opening) else {
        panic!("the project did not open");
    };
    let floor = world.floor(id);
    let before = fs::metadata(&file).unwrap();
    let mut times = Vec::new();
    let mut timed = |name: &'static str, call: &mut dyn FnMut()| {
        let start = Instant::now();
        call();
        times.push((start.elapsed(), name));
    };
    timed("prompt", &mut || floor.prompt(ada, "tools"));
    for _ in 0..200 {
        timed("view", &mut || drop(floor.view()));
        timed("transcript", &mut || drop(floor.api.transcript(ada, None)));
        timed("draft", &mut || floor.api.save_draft(ada, "draft"));
        timed("events", &mut || drop(floor.api.drain_events()));
        std::thread::sleep(Duration::from_millis(1));
    }
    floor.wait_state(ada, AgentState::Idle);
    times.sort_unstable();
    // Other tests use the processor too, so the few slowest calls do not count.
    let slow = times[times.len() * 98 / 100];
    assert!(slow.0 < Duration::from_millis(8), "{slow:?}");
    drop(floor);
    world.shutdown();
    let after = fs::metadata(&file).unwrap();
    assert_eq!(
        before.ino(),
        after.ino(),
        "the file grows, and nothing writes it again"
    );
    let added = after.len() - before.len();
    assert!(added > 0 && added < 20_000, "{added}");
}

#[test]
fn an_error_of_the_disk_is_shown_and_the_change_comes_later() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.turn(ada, "first");
    let folder = floor.state_folder();
    let file = folder.join(FLOOR);
    let kept = folder.join("kept");
    until("the state is saved", || {
        let saved = fs::read_to_string(&file).ok()?;
        (saved.contains("Ada") && folder.join(TRANSCRIPT).is_file()).then_some(())
    });
    // A folder with the name of the file makes each write fail.
    let todos = folder.join(office_core::todo::TODOS_FILE);
    let kept_todos = folder.join("kept-todos");
    fs::rename(&todos, &kept_todos).unwrap();
    fs::create_dir(&todos).unwrap();
    let error = world
        .mcp(Harness::Claude)
        .error("todo_create", json!({"title": "x"}));
    assert_eq!(error, "Could not save project to-dos.");
    let notices = floor.api.drain_notices();
    assert!(
        notices.iter().any(|text| text.contains("todos.json")),
        "{notices:?}"
    );
    assert_eq!(floor.view().todos.save().tasks.len(), 0);
    fs::remove_dir(&todos).unwrap();
    fs::rename(&kept_todos, &todos).unwrap();
    fs::rename(&file, &kept).unwrap();
    fs::create_dir(&file).unwrap();
    floor.run(Command::Fire { agent: ada });
    until("the user sees the error", || {
        let notices = floor.api.drain_notices();
        notices
            .iter()
            .any(|text| text.contains("Could not save agent deletion and to-do unassignment."))
            .then_some(())
    });
    assert_eq!(floor.view().agents.len(), 1, "save first, then remove");
    assert!(folder.join(TRANSCRIPT).exists());
    // The user can try it again.
    fs::remove_dir(&file).unwrap();
    until("the agent can go", || {
        floor.api.execute(Command::Fire { agent: ada }).ok()
    });
    until("the agent is gone", || {
        floor.view().agents.is_empty().then_some(())
    });
    until("the file is without the agent", || {
        let saved = FloorFile::parse(&fs::read(&file).ok()?).ok()?;
        saved.agents.is_empty().then_some(())
    });
    until("the conversation is gone", || {
        (!folder.join(TRANSCRIPT).exists()).then_some(())
    });
}

const CRASH_FOLDER: &str = "OFFICE_TEST_CRASH_FOLDER";
const ROUNDS: usize = 6;

/// The app of `a_kill_during_writes_leaves_complete_files`. It writes until the kill.
#[test]
#[ignore = "another test starts it as its own process"]
fn crash_writer() {
    let folder = PathBuf::from(std::env::var_os(CRASH_FOLDER).expect("only for the kill test"));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let office = Office::start(OfficeOptions {
        folders: Folders::new(folder.join("state"), folder.join("config")),
        resources: resources(),
        environment: environment(&folder),
        runtime: runtime.handle().clone(),
        idle_sleep: common::NO_SLEEP,
        browsers: None,
        settings: None,
    });
    let opening = office.open(&folder.join("project"));
    let state = until("the project opens", || {
        Some(office.opening(opening)).filter(|state| *state != OpenState::Opening)
    });
    let OpenState::Ready(id) = state else {
        panic!("{state:?}");
    };
    let floor = office.floor(id).unwrap();
    let ada = match floor.view().agents.first() {
        Some(agent) => agent.summary.id,
        None => match floor.execute(Command::Hire {
            desk: None,
            form: form("Ada", Harness::Codex, None),
        }) {
            Ok(Outcome::Hired(id)) => id,
            result => panic!("{result:?}"),
        },
    };
    for number in 0..=u32::MAX {
        let fields = TodoFields {
            title: Some(format!("Task {number}")),
            description: Some("text ".repeat(200)),
            ..TodoFields::default()
        };
        // The number of to-dos has a limit, so later rounds change the last one.
        let last = floor.view().todos.save().last_id;
        let change = match last.filter(|id| id.get() > 100) {
            Some(id) => TodoChange::Update { id, fields },
            None => TodoChange::Create {
                parent: None,
                created_by: None,
                fields,
            },
        };
        floor.execute(Command::Todo(change)).unwrap();
        floor.save_draft(ada, &format!("draft {number}"));
        // A busy agent refuses some prompts.
        let _ = floor.execute(Command::Prompt {
            agent: ada,
            text: format!("prompt {number}"),
        });
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A process that does not live longer than its test.
struct Writer(Child);

impl Drop for Writer {
    fn drop(&mut self) {
        // It can be at its end already.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_kill_during_writes_leaves_complete_files() {
    let world = World::new();
    let state = world.state(&world.project());
    let transcript = state.join(TRANSCRIPT);
    let records = || {
        let data = fs::read(&transcript).unwrap_or_default();
        // The last line can be cut. All other lines must be good.
        let loaded = Transcript::load(&data).expect("all complete lines are good");
        loaded.transcript.records().len()
    };
    let mut before = 0;
    for round in 0..ROUNDS {
        let writer = Process::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_writer", "--ignored", "--nocapture"])
            .env(CRASH_FOLDER, world.folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let writer = Writer(writer);
        let written = until("the app writes records", || {
            Some(records()).filter(|count| *count > before)
        });
        // The app writes four times in a second. Each round ends at another moment.
        std::thread::sleep(Duration::from_millis(200 + 47 * round as u64));
        drop(writer);

        let data = fs::read(state.join(FLOOR)).unwrap();
        let file = FloorFile::parse(&data).expect("the file is complete");
        assert_eq!(file.agents.len(), 1, "round {round}");
        before = records();
        assert!(before >= written, "round {round}: {before} of {written}");
    }
    // The app opens this state without a repair.
    let floor = world.open();
    let ada = floor.view().agents[0].summary.id;
    assert!(floor.api.draft(ada).starts_with("draft "));
    assert!(!floor.view().todos.save().tasks.is_empty());
    until("Ada works again", || {
        let done = floor.agent(ada).summary.state();
        matches!(done, AgentState::Idle | AgentState::Sleeping).then_some(())
    });
    floor.prompt(ada, "after the kill");
    floor.wait_reply(ada, "after the kill");
}

#[test]
fn an_accepted_to_do_of_an_agent_survives_a_kill() {
    let world = World::new();
    let floor = world.open();
    floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    let file = floor.state_folder().join(office_core::todo::TODOS_FILE);
    for number in 1..=20 {
        mcp.ok("todo_create", json!({"title": format!("Task {number}")}));
        // A kill at this moment leaves exactly this file.
        let saved =
            office_core::todo::TodoTree::parse(&fs::read(&file).unwrap(), |_| true, |_| false)
                .unwrap();
        assert_eq!(saved.len(), number);
    }
}
