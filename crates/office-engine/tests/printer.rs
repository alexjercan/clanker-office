//! The printer: it keeps a copy of all files of a project, and a file without a use goes away after a day.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{Floor, World, until};
use office_core::api::{Command, FileChange, OfficeApi, OpenAnswer, OpenState, TicketChange};
use office_core::event::Activity;
use office_core::floor::{FLOOR_FILE, FloorFile, PresentedFile};
use office_core::harness::Harness;
use office_core::ids::{FileId, TicketId};
use office_core::printer::{
    FILES_FOLDER, FileData, FileList, FileOwner, FileView, NewFile, PRINTER_FILE, RETENTION_SECONDS,
};
use office_core::state::StateFolder;
use office_core::ticket::{AttachmentData, NewAttachment, TICKETS_FILE, TicketForm, TicketHandler};
use office_core::time;
use office_core::transcript::RecordBody;
use office_core::upgrade::OLD_TICKETS_FOLDER;
use serde_json::{Value, json};

fn file_id(id: u32) -> FileId {
    FileId::new(id).unwrap()
}

/// The files, the newest first.
fn files(floor: &Floor<'_>) -> Vec<FileView> {
    let printer = floor.view().printer.clone();
    printer.newest().into_iter().cloned().collect()
}

fn file(floor: &Floor<'_>, id: FileId) -> FileView {
    let printer = floor.view().printer.clone();
    printer.get(id).expect("the file is there").clone()
}

fn add(floor: &Floor<'_>, files: Vec<NewFile>) -> Result<Vec<FileId>, String> {
    let result = floor.api.add_files(files);
    result.recv_timeout(common::LIMIT).unwrap()
}

fn save(floor: &Floor<'_>, ticket: Option<TicketId>, form: TicketForm) -> Result<TicketId, String> {
    let result = floor.api.save_ticket(ticket, form);
    result.recv_timeout(common::LIMIT).unwrap()
}

fn attach(title: &str, attach: Vec<NewAttachment>) -> TicketForm {
    TicketForm {
        title: title.into(),
        attach,
        ..TicketForm::default()
    }
}

fn no_handler(floor: &Floor<'_>) {
    let change = TicketChange::SetHandler(TicketHandler::Nobody);
    floor.run(Command::Ticket(change));
}

fn image(name: &str, data: &[u8]) -> NewFile {
    NewFile {
        name: name.into(),
        data: FileData::Bytes(data.into()),
    }
}

/// Change the index while the office is closed.
fn change_index(folder: &Path, change: impl FnOnce(&mut Value)) {
    let folder = StateFolder::open(folder).unwrap().unwrap();
    let data = folder.read(PRINTER_FILE).unwrap().unwrap();
    let mut index: Value = serde_json::from_slice(&data).unwrap();
    change(&mut index);
    let data = index.to_string();
    folder.replace(PRINTER_FILE, data.as_bytes()).unwrap();
}

fn saved_index(folder: &Path) -> FileList {
    FileList::parse(&fs::read(folder.join(PRINTER_FILE)).unwrap()).unwrap()
}

#[test]
fn an_agent_presents_a_file_and_the_original_can_go() {
    let mut world = World::new();
    let project = world.project().canonicalize().unwrap();
    let path = |name: &str| project.join(name);
    fs::write(path("a.txt"), "one").unwrap();
    fs::write(path("b.png"), "image").unwrap();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    let result = mcp.ok("attach_files", json!({"paths": ["a.txt", path("b.png")]}));
    assert_eq!(result["state"], "presented");
    let copy = |index: usize| PathBuf::from(result["files"][index]["path"].as_str().unwrap());
    assert_eq!(result["files"][0]["id"], 1);
    assert_eq!(result["files"][1]["name"], "b.png");
    let saved = saved_index(&floor.state_folder());
    assert_eq!(saved.len(), 2, "the index is on the disk before the answer");

    fs::write(path("a.txt"), "two").unwrap();
    fs::remove_file(path("b.png")).unwrap();
    assert_eq!(fs::read(copy(0)).unwrap(), b"one");
    assert_eq!(fs::read(copy(1)).unwrap(), b"image");
    let mode = fs::metadata(copy(0)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o400);

    // The new content is a new file. The same content is the same file.
    let second = mcp.ok("preview_file", json!({"path": "a.txt"}));
    assert_eq!(second["files"][0]["id"], 3);
    let again = mcp.ok("preview_file", json!({"path": "a.txt"}));
    assert_eq!(again["files"][0], second["files"][0]);
    assert_eq!(floor.copies().len(), 3);
    let first = file(&floor, file_id(1)).file;
    let owner = FileOwner::Agent {
        id: ada,
        name: "Ada".into(),
    };
    assert_eq!((&first.owner, &first.path), (&owner, &Some(path("a.txt"))));
    assert_eq!(first.expires_at(), Some(first.at + RETENTION_SECONDS));

    let shown = floor.texts(ada, |body| match body {
        RecordBody::Attach { paths, files } => Some(format!("attach {} {files:?}", paths.len())),
        RecordBody::Preview { paths, files } => Some(format!("preview {} {files:?}", paths.len())),
        _ => None,
    });
    let expected = [
        "attach 2 [FileId(1), FileId(2)]",
        "preview 1 [FileId(3)]",
        "preview 1 [FileId(3)]",
    ];
    assert_eq!(shown, expected);

    // The tools find the files.
    let list = mcp.ok("printer_list", json!({}));
    assert_eq!(list["files"].as_array().unwrap().len(), 3);
    let found = mcp.ok("printer_get", json!({"id": 2}));
    assert_eq!(found["path"], result["files"][1]["path"]);
    assert_eq!(found["original_path"], path("b.png").to_str().unwrap());
    assert_eq!(found["agent_name"], "Ada");
    assert_eq!(
        mcp.error("printer_get", json!({"id": 9})),
        "File not found in the printer of this project."
    );
    let events = floor.api.drain_events().events;
    let prints = |activity: &Activity| matches!(activity, Activity::PresentFiles { .. });
    let printed = events.iter().filter(|event| prints(&event.activity));
    assert_eq!(printed.count(), 3, "a look at the list prints nothing");

    // One bad path: nothing changes.
    assert_eq!(
        mcp.error("attach_files", json!({"paths": ["a.txt", "none.txt"]})),
        "A file path could not be resolved."
    );
    fs::write(path("c.txt"), "c").unwrap();
    let error = mcp.error("attach_files", json!({"paths": ["c.txt", "."]}));
    assert!(error.contains(": It is not a file ("), "{error}");
    assert_eq!((files(&floor).len(), floor.copies().len()), (3, 3));

    // The files stay after a new conversation, and after the agent left.
    floor.run(Command::Reset { agent: ada });
    floor.run(Command::Fire { agent: ada });
    until("the agent is gone", || {
        floor.view().agents.is_empty().then_some(())
    });
    drop(floor);
    world.restart();
    let floor = world.open();
    assert_eq!(files(&floor).len(), 3);
    assert_eq!(file(&floor, file_id(1)).file, first);
    assert_eq!(fs::read(copy(1)).unwrap(), b"image");
}

#[test]
fn a_file_of_a_ticket_stays_as_long_as_the_ticket() {
    let mut world = World::new();
    let floor = world.open();
    floor.hire("Ada", Harness::Claude, None);
    no_handler(&floor);
    let path = world.path("note.txt");
    fs::write(&path, "note").unwrap();
    let new = vec![NewAttachment::from_file(path.clone(), &[])];
    let ticket = save(&floor, None, attach("One", new)).unwrap();
    let id = file_id(1);
    let view = file(&floor, id);
    assert_eq!(
        (view.tickets.as_slice(), view.file.expires_at()),
        (&[ticket][..], None)
    );
    assert_eq!(view.file.owner, FileOwner::User);
    let delete = Command::File(FileChange::Delete { file: id });
    assert_eq!(
        floor.error(delete.clone()),
        "A ticket or a mail uses this file, so it stays."
    );

    // A second ticket uses the same file and makes no second copy.
    let reference = NewAttachment {
        name: "again.txt".into(),
        data: AttachmentData::Printer(id),
    };
    let second = save(&floor, None, attach("Two", vec![reference.clone()])).unwrap();
    assert_eq!(file(&floor, id).tickets, [ticket, second]);
    assert_eq!(floor.copies().len(), 1);
    let mcp = world.mcp(Harness::Claude);
    let read = mcp.ok("ticket_get", json!({"id": second}));
    assert_eq!(read["attachments"][0]["file_id"], 1);
    assert_eq!(read["attachments"][0]["path"], view.path.to_str().unwrap());
    assert_eq!(
        mcp.ok("printer_get", json!({"id": 1}))["ticket_ids"],
        json!([1, 2])
    );

    let remove = |ticket| floor.run(Command::Ticket(TicketChange::Delete { ticket }));
    remove(ticket);
    assert_eq!(file(&floor, id).file.dangling_since, None);
    let before = time::now();
    remove(second);
    let left = file(&floor, id).file;
    assert!(left.dangling_since.unwrap() >= before, "24 hours start now");

    // `Keep` stops the time. Without it, the time starts again.
    let keep = |kept| Command::File(FileChange::Keep { file: id, kept });
    floor.run(keep(true));
    assert_eq!(file(&floor, id).file.expires_at(), None);
    let other = add(&floor, vec![image("shot.png", b"png")]).unwrap()[0];
    assert_eq!(files(&floor)[0].file.id, other, "the newest file is first");
    let folder = floor.state_folder();
    drop(floor);
    world.shutdown();
    let old = time::now() - RETENTION_SECONDS;
    change_index(&folder, |index| {
        for file in index["files"].as_array_mut().unwrap() {
            file["dangling_since"] = json!(old);
        }
    });

    // The time also runs while the office is closed.
    world.start();
    let floor = world.open();
    until("the old file is gone", || {
        (files(&floor).len() == 1).then_some(())
    });
    until("its copy is gone", || {
        (floor.copies().len() == 1).then_some(())
    });
    assert!(file(&floor, id).file.kept);
    let error = save(
        &floor,
        None,
        attach(
            "Late",
            vec![NewAttachment {
                name: "shot.png".into(),
                data: AttachmentData::Printer(other),
            }],
        ),
    );
    let gone = "The file of shot.png is not in the printer any more.";
    assert_eq!(error.unwrap_err(), gone);
    assert!(floor.view().tickets.tickets.is_empty());

    floor.run(Command::File(FileChange::Keep {
        file: id,
        kept: false,
    }));
    let end = file(&floor, id).file.expires_at().unwrap();
    assert!(end >= before + RETENTION_SECONDS, "a new day starts");
    floor.run(delete);
    until("the copy is gone", || {
        floor.copies().is_empty().then_some(())
    });
    assert!(path.exists(), "the original stays");
}

#[test]
fn errors_of_the_disk_reach_the_user() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    no_handler(&floor);
    fs::write(world.project().join("a.txt"), "a").unwrap();
    let first = add(&floor, vec![image("old.png", b"old")]).unwrap()[0];
    let folder = floor.state_folder().join(FILES_FOLDER);

    // No place for a new copy.
    let access = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    access(0o500);
    let error = add(&floor, vec![image("new.png", b"new")]).unwrap_err();
    assert!(
        error.starts_with("The printer could not take new.png: "),
        "{error}"
    );
    let mcp = world.mcp(Harness::Claude);
    let error = mcp.error("attach_files", json!({"paths": ["a.txt"]}));
    assert!(
        error.starts_with("The printer could not take a.txt: "),
        "{error}"
    );
    let new = NewAttachment::from_file(world.project().join("a.txt"), &[]);
    let error = save(&floor, None, attach("Lost", vec![new])).unwrap_err();
    assert!(error.starts_with("Could not attach a.txt: "), "{error}");
    access(0o700);
    assert_eq!(files(&floor).len(), 1);
    let shown = floor.texts(ada, |body| {
        matches!(body, RecordBody::Attach { .. }).then(String::new)
    });
    assert!(shown.is_empty());

    // The index is not writable, so the file is not in the printer.
    let index = floor.state_folder().join(PRINTER_FILE);
    let kept = floor.state_folder().join("kept.json");
    fs::rename(&index, &kept).unwrap();
    fs::create_dir(&index).unwrap();
    let error = mcp.error("attach_files", json!({"paths": ["a.txt"]}));
    assert_eq!(error, "Could not save the files of the printer.");
    assert_eq!((files(&floor).len(), floor.copies().len()), (1, 1));
    fs::remove_dir(&index).unwrap();
    until("the disk works again", || {
        add(&floor, vec![image("good.png", b"good")]).ok()
    });
    assert_eq!(files(&floor).len(), 2);

    // The entry of a lost copy stays, and the same file gets a new copy.
    mcp.ok("attach_files", json!({"paths": ["a.txt"]}));
    let lost = files(&floor)[0].clone();
    fs::remove_file(&lost.path).unwrap();
    mcp.ok("attach_files", json!({"paths": ["a.txt"]}));
    let new = files(&floor)[0].clone();
    assert_ne!(new.file.id, lost.file.id);
    assert_eq!(fs::read(new.path).unwrap(), b"a");
    file(&floor, first);
}

/// The state of a project before the printer had its own files. Returns the folder.
fn old_state(world: &mut World) -> PathBuf {
    let original = world.project().canonicalize().unwrap().join("report.md");
    fs::write(&original, "report").unwrap();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    no_handler(&floor);
    save(&floor, None, attach("One", vec![])).unwrap();
    save(&floor, None, attach("Two", vec![])).unwrap();
    let folder = floor.state_folder();
    drop(floor);
    world.shutdown();
    let state = StateFolder::open(&folder).unwrap().unwrap();
    let data = state.read(TICKETS_FILE).unwrap().unwrap();
    let mut tickets: Value = serde_json::from_slice(&data).unwrap();
    tickets["version"] = json!(1);
    tickets["tickets"][1]["attachments"] = json!([
        {"name": "shot.png", "file": "shot-2.png"},
        {"name": "notes.txt", "file": "notes.txt"},
    ]);
    state
        .replace(TICKETS_FILE, tickets.to_string().as_bytes())
        .unwrap();
    let old = StateFolder::create(folder.join(OLD_TICKETS_FOLDER).join("2")).unwrap();
    old.replace("shot-2.png", b"shot").unwrap();
    old.replace("notes.txt", b"notes").unwrap();

    let (mut floor, todos) = FloorFile::parse(&state.read(FLOOR_FILE).unwrap().unwrap()).unwrap();
    floor.todos = todos.save();
    let record = floor
        .agents
        .iter_mut()
        .find(|agent| agent.id == ada)
        .unwrap();
    let presented = |path: PathBuf, at| PresentedFile { path, at };
    record.presented_files = vec![
        presented(original.clone(), time::now() - 100),
        presented(original.with_file_name("gone.md"), time::now() - 50),
        presented(original.clone(), time::now() - RETENTION_SECONDS - 1),
    ];
    state.replace(FLOOR_FILE, &floor.to_json()).unwrap();
    state.remove(PRINTER_FILE).unwrap();
    folder
}

fn check_import(floor: &Floor<'_>) {
    let view = floor.view();
    let ticket = view.tickets.tickets[1].clone();
    let contents: Vec<_> = ticket
        .attachments
        .iter()
        .map(|file| (file.name.as_str(), fs::read_to_string(&file.path).unwrap()))
        .collect();
    let expected = [
        ("shot.png", "shot".to_owned()),
        ("notes.txt", "notes".to_owned()),
    ];
    assert_eq!(contents, expected);
    let all = files(floor);
    assert_eq!((all.len(), floor.copies().len()), (3, 3), "{all:#?}");
    let report = all
        .iter()
        .find(|file| file.file.name == "report.md")
        .unwrap();
    assert_eq!(fs::read(&report.path).unwrap(), b"report");
    assert_eq!(report.file.owner.label(), "Ada");
    assert_eq!(report.file.dangling_since, Some(report.file.at));
    assert!(!floor.state_folder().join(OLD_TICKETS_FOLDER).exists());
}

#[test]
fn the_files_of_an_older_state_go_to_the_printer() {
    let mut world = World::new();
    let folder = old_state(&mut world);
    world.start();
    let floor = world.open();
    check_import(&floor);
    let notices = floor.api.drain_notices();
    assert!(
        notices.iter().any(|text| text.contains("gone.md")),
        "{notices:?}"
    );
    drop(floor);
    let (saved, _) = FloorFile::parse(&fs::read(folder.join(FLOOR_FILE)).unwrap()).unwrap();
    assert!(saved.agents[0].presented_files.is_empty());
    world.restart();
    check_import(&world.open());
}

#[test]
fn a_stop_in_the_middle_of_the_import_loses_nothing() {
    let mut world = World::new();
    let folder = old_state(&mut world);
    let old = [FLOOR_FILE, TICKETS_FILE].map(|name| (name, fs::read(folder.join(name)).unwrap()));
    // The copies are there, but the index is not.
    let copies = StateFolder::create(folder.join(FILES_FOLDER)).unwrap();
    copies.replace("1.part", b"sh").unwrap();
    let empty = FileList::default().to_json();
    let state = StateFolder::open(&folder).unwrap().unwrap();
    state.replace(PRINTER_FILE, &empty).unwrap();
    copies.replace("1-shot.png", b"shot").unwrap();
    world.start();
    check_import(&world.open());

    // The index is there, but the tickets and the agents still have the old files.
    world.shutdown();
    for (name, data) in old {
        state.replace(name, &data).unwrap();
    }
    let tickets = StateFolder::create(folder.join(OLD_TICKETS_FOLDER).join("2")).unwrap();
    tickets.replace("shot-2.png", b"shot").unwrap();
    tickets.replace("notes.txt", b"notes").unwrap();
    world.start();
    check_import(&world.open());

    // Only the old folder is left.
    world.shutdown();
    let tickets = StateFolder::create(folder.join(OLD_TICKETS_FOLDER).join("2")).unwrap();
    tickets.replace("notes.txt", b"notes").unwrap();
    world.start();
    check_import(&world.open());
}

#[test]
fn a_damaged_index_keeps_all_copies() {
    let mut world = World::new();
    let floor = world.open();
    no_handler(&floor);
    let one = NewAttachment {
        name: "one.png".into(),
        data: AttachmentData::New(FileData::Bytes(b"one".into())),
    };
    let ticket = save(&floor, None, attach("One", vec![one])).unwrap();
    add(&floor, vec![image("two.png", b"two")]).unwrap();
    let folder = floor.state_folder();
    drop(floor);
    for damage in ["entry", "missing"] {
        world.shutdown();
        if damage == "entry" {
            change_index(&folder, |index| index["files"][0]["size"] = json!("big"));
        } else {
            fs::remove_file(folder.join(PRINTER_FILE)).unwrap();
        }
        world.start();
        let opening = world.office().open(&world.project());
        let OpenState::Damaged { error, repair } = world.opened(opening) else {
            panic!("the damage was not found");
        };
        assert!(error.contains(PRINTER_FILE), "{error}");
        assert!(
            repair.iter().any(|line| line.contains("1-one.png")),
            "{repair:?}"
        );
        let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
            panic!("the repair failed");
        };
        let floor = world.floor(id);
        let view = file(&floor, file_id(1));
        assert_eq!((view.file.size, &view.tickets), (3, &vec![ticket]));
        assert_eq!(fs::read(view.path).unwrap(), b"one");
        assert_eq!(files(&floor).len(), 2);
    }
}
