//! The open to-do of the whiteboard: its text and its files, and the form that changes them.

use std::path::Path;
use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::refs::REFERENCE;
use office_core::api::FloorApi;
use office_core::ids::{FileId, MailId, TicketId, TodoId};
use office_core::mail::MailAuthor;
use office_core::ticket::{Attachment, NewAttachment};
use office_core::todo::{
    TodoAssignee, TodoChange, TodoEvent, TodoEventKind, TodoFields, TodoForm, TodoPriority,
    TodoRecord, TodoStatus, TodoTarget,
};
use office_sim::map::PropKind;

use crate::back::{backs, page};
use crate::common::{FakeFloor, agent_id, todos};
use crate::desktop::Desktop;
use crate::mails::text;
use crate::tickets::{add, drop_files, files, office};

const CHIP: &str = "Attachment";
const TODO: &str = "To-do";
const TEXT: &str = "Read the plan in ticket #1. **Now**\n\n- [x] first\n- second\n\n![shot.png](attachment:shot.png)";

fn id(number: u32) -> TodoId {
    TodoId::new(number).unwrap()
}

/// To-do #1 of Bob without a text, and to-do #2.
fn plan() -> Arc<FakeFloor> {
    let floor = office();
    let work = (1, "Paint the wall", TodoStatus::InProgress, None, Some(2));
    let other = (2, "Buy paint", TodoStatus::Pending, None, None);
    floor.change(|view| view.todos = todos(&[work, other]).into());
    floor
}

fn record(floor: &FakeFloor, number: u32) -> TodoRecord {
    floor.view().todos.get(id(number)).unwrap().record.clone()
}

fn names(todo: &TodoRecord) -> Vec<&str> {
    todo.files.iter().map(|file| file.name.as_str()).collect()
}

fn update(floor: &FakeFloor, number: u32, fields: TodoFields) {
    let id = id(number);
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
}

/// To-do #1 has a text and these files.
fn describe(floor: &FakeFloor, paths: &[&Path]) {
    let form = TodoForm {
        fields: TodoFields {
            description: Some(TEXT.into()),
            priority: Some(TodoPriority::High),
            tags: Some(vec!["sprint-1".into(), "ui".into()]),
            ..TodoFields::default()
        },
        attach: paths
            .iter()
            .map(|path| NewAttachment::from_file(path.to_path_buf(), &[]))
            .collect(),
        ..TodoForm::default()
    };
    let saved = floor.save_todo(TodoTarget::Todo(id(1)), form);
    saved.recv().unwrap().unwrap();
    floor.take_todo_forms();
}

fn open(floor: &Arc<FakeFloor>, title: &str) -> Desktop {
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, title);
    desktop
}

#[test]
fn a_todo_shows_its_text_and_its_files() {
    let (_folder, [shot, notes, _]) = files();
    let floor = plan();
    add(&floor, "Colors");
    describe(&floor, &[&shot, &notes]);
    let mut desktop = open(&floor, "Paint the wall");
    desktop.until("the image", |desktop| !desktop.pixels().is_empty());
    desktop.sees(&[
        "To-do #1",
        "Paint the wall",
        "Status      [~] In progress",
        "Priority     high",
        "Assigned to Bob",
        "sprint-1",
        "Read the plan in",
    ]);
    assert!(!desktop.shows("**") && !desktop.offers("Title") && !desktop.offers("Save"));
    assert_eq!(desktop.items(CHIP), ["shot.png", "notes.md"]);
    assert!(!desktop.offers("Attach...") && !desktop.offers("Remove"));

    // The text is not a field, but the user can copy it.
    desktop.mark("Read", "plan");
    assert_eq!(desktop.copy().unwrap(), "Read the plan");

    // A reference and a file open their windows, and the way back shows the same to-do.
    desktop.press(REFERENCE, "Ticket #1");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("tickets", vec!["< Whiteboard"])
    );
    desktop.key(Key::KEY_ESCAPE);
    for (control, name) in [("Image", "shot.png"), (CHIP, "notes.md")] {
        desktop.until("the image", |desktop| !desktop.pixels().is_empty());
        desktop.press(control, name);
        assert_eq!(page(&desktop), "printer");
        desktop.sees(&[name, "Used in Todo #1 Paint the wall"]);
        desktop.press("Used in", "Todo #1");
        assert_eq!((page(&desktop), backs(&desktop)), ("whiteboard", vec![]));
        desktop.sees(&["To-do #1", "Read the plan"]);
    }
}

#[test]
fn the_printer_goes_to_the_todo_of_a_file() {
    let (_folder, [_, notes, _]) = files();
    let floor = plan();
    describe(&floor, &[&notes]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Printer);
    // A used file has no end and the user cannot delete it.
    assert!(!desktop.offers("Delete...") && !desktop.shows("Until"));
    desktop.press("Used in", "Todo #1");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("whiteboard", vec!["< Printer"])
    );
    desktop.sees(&["To-do #1"]);
}

#[test]
fn the_form_adds_and_removes_files() {
    let (_folder, [shot, notes, trace]) = files();
    let floor = plan();
    describe(&floor, &[&shot, &notes]);
    let mut desktop = open(&floor, "Paint the wall");
    desktop.press("Edit", "");
    assert!(!desktop.offers("Save"));
    desktop.settle();
    desktop.press("Remove", "notes.md");
    drop_files(&mut desktop, &[&trace]);
    assert_eq!(desktop.items(CHIP), ["shot.png", "trace.txt"]);
    desktop.press("Preview", "");
    desktop.sees(&["Read the plan", "trace.txt"]);
    desktop.press("Save", "");
    // The form has only the changes.
    let forms = floor.take_todo_forms();
    let [(TodoTarget::Todo(todo), form)] = forms.as_slice() else {
        panic!("{forms:?}");
    };
    assert_eq!(
        (*todo, form.detach.as_slice()),
        (id(1), &["notes.md".to_owned()][..])
    );
    assert_eq!(form.attach.len(), 1);
    assert_eq!((&form.fields.title, &form.fields.tags), (&None, &None));
    let todo = record(&floor, 1);
    assert_eq!(names(&todo), ["shot.png", "trace.txt"]);
    assert!(
        todo.description
            .ends_with("[trace.txt](attachment:trace.txt)")
    );
    desktop.sees(&["Assigned to Bob"]);
    assert_eq!(desktop.items(CHIP), ["shot.png", "trace.txt"]);
}

#[test]
fn the_form_has_one_row_of_buttons() {
    let (_folder, [shot, notes, trace]) = files();
    let floor = plan();
    for paths in [&[][..], &[&*shot], &[&*shot, &*notes, &*trace]] {
        describe(&floor, paths);
        for size in [(960, 512), (640, 360)] {
            let mut desktop = Desktop::new(std::slice::from_ref(&floor));
            desktop.open(&PropKind::Whiteboard);
            desktop.size = size;
            desktop.frame();
            desktop.press(TODO, "Paint the wall");
            desktop.press("Edit", "");
            desktop.press("Title", "");
            desktop.write("Now ");
            // In a small window, the end of the form has the text.
            let title = desktop.control("Title", "").unwrap();
            desktop.wheel(title.center(), -99.0);
            let [attach, cancel, save] =
                ["Attach...", "Cancel", "Save"].map(|name| desktop.control(name, "").unwrap());
            assert_eq!((attach.y, cancel.y), (save.y, save.y));
            assert!(attach.right() < cancel.x && cancel.right() < save.x);
            let text = desktop.control("Description", "").unwrap();
            assert!(text.height >= 60.0 && text.bottom() < save.y, "{text:?}");
            let mut controls = desktop.app.ui.controls.iter();
            assert!(controls.all(|control| control.name != CHIP || control.area.bottom() < text.y));
            assert_eq!(desktop.offers(CHIP), !paths.is_empty());
        }
        let todo = record(&floor, 1);
        let detach = names(&todo).into_iter().map(str::to_owned);
        let form = TodoForm {
            detach: detach.collect(),
            ..TodoForm::default()
        };
        let saved = floor.save_todo(TodoTarget::Todo(id(1)), form);
        saved.recv().unwrap().unwrap();
    }

    let mut desktop = open(&floor, "Paint the wall");
    desktop.press("Edit", "");
    desktop.press("Attach...", "");
    assert!(!desktop.offers("Attach...") && !desktop.offers("Description"));
    desktop.press("Cancel", "");
    assert!(desktop.offers("Attach...") && desktop.offers("Description"));
}

#[test]
fn a_drop_opens_the_form() {
    let (_folder, [_, notes, _]) = files();
    let floor = plan();
    let mut desktop = open(&floor, "Buy paint");
    drop_files(&mut desktop, &[&notes]);
    desktop.sees(&["To-do #2"]);
    desktop.press("Save", "");
    assert_eq!(names(&record(&floor, 2)), ["notes.md"]);

    // Without an open to-do, it is a new one.
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    drop_files(&mut desktop, &[&notes]);
    desktop.sees(&["New to-do"]);
    assert!(!desktop.offers("Add"), "it has no title");
    desktop.press("Title", "");
    desktop.send("Read the notes");
    assert_eq!(names(&record(&floor, 3)), ["notes.md"]);
}

#[test]
fn a_change_of_the_files_shows_in_the_open_form() {
    let (_folder, [shot, notes, trace]) = files();
    let floor = plan();
    describe(&floor, &[&shot, &notes]);
    let mut desktop = open(&floor, "Paint the wall");
    desktop.press("Edit", "");
    desktop.settle();
    desktop.press("Remove", "shot.png");
    // An agent removes one file and adds another one.
    let form = TodoForm {
        attach: vec![NewAttachment::from_file(trace, &[])],
        detach: vec!["notes.md".into()],
        ..TodoForm::default()
    };
    let saved = floor.save_todo(TodoTarget::Todo(id(1)), form);
    saved.recv().unwrap().unwrap();
    desktop.frame();
    assert_eq!(desktop.items(CHIP), ["trace.txt"]);
    desktop.press("Save", "");
    assert_eq!(names(&record(&floor, 1)), ["trace.txt"]);
}

#[test]
fn the_form_waits_for_the_save() {
    let floor = plan();
    let mut desktop = open(&floor, "Buy paint");
    desktop.press("Edit", "");
    desktop.fill("Title", "Buy blue paint");
    floor.hold_saves();
    desktop.press("Save", "");
    for control in ["Save", "Cancel", "Title", "Status", "Tags"] {
        assert!(!desktop.offers(control), "{control}");
    }
    floor.finish_todo(Some("The disk is full."));
    desktop.frame();
    assert_eq!(desktop.message(), "The disk is full.");
    desktop.sees(&["Buy blue paint"]);
    floor.hold_saves();
    desktop.press("Save", "");
    assert_eq!(desktop.message(), "");
    floor.finish_todo(None);
    desktop.frame();
    assert!(desktop.offers("Edit"));
    assert_eq!(record(&floor, 2).title, "Buy blue paint");
}

#[test]
fn cancel_shows_the_todo_again() {
    let floor = plan();
    let mut desktop = open(&floor, "Paint the wall");
    desktop.press("Add subtask", "");
    desktop.write("Sand it");
    desktop.press("Cancel", "");
    desktop.sees(&["To-do #1", "Assigned to Bob"]);
    // A form without changes does not keep the user.
    desktop.press("Edit", "");
    desktop.press(TODO, "Buy paint");
    desktop.sees(&["To-do #2", "Assigned to Nobody"]);
    assert!(desktop.offers("Edit") && floor.take_todo_forms().is_empty());

    desktop.press("Edit", "");
    let recursive = true;
    floor
        .change_todos(TodoChange::Delete {
            id: id(2),
            recursive,
        })
        .unwrap();
    desktop.frame();
    assert_eq!(desktop.message(), "Someone deleted this to-do.");
    desktop.sees(&["Select a to-do, or add a new one."]);
}

#[test]
fn a_long_title_and_many_tags_scroll_with_the_text() {
    let floor = plan();
    let title = "A long title with many words ".repeat(8);
    let tags = (0..12)
        .map(|i| format!("long-name-of-tag-{i:02}"))
        .collect();
    let text: String = (0..40).map(|i| format!("Line {i}\n\n")).collect();
    let fields = TodoFields {
        title: Some(title.trim().to_owned()),
        tags: Some(tags),
        description: Some(text),
        ..TodoFields::default()
    };
    update(&floor, 1, fields);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.size = (640, 360);
    desktop.frame();
    let title = title.trim().to_owned();
    desktop.press(TODO, &title);
    desktop.sees(&["To-do #1", "A long title"]);
    let place = desktop.control("To-do text", "").unwrap().center();
    desktop.wheel(place, -5.0);
    desktop.sees(&["long-name-of-tag-11"]);
    desktop.wheel(place, -99.0);
    desktop.sees(&["Line 39"]);
    let edit = desktop.control("Edit", "").unwrap();
    assert!(desktop.control("Delete...", "").unwrap().right() < edit.x);
}

const HISTORY: &str = "To-do history";

fn agent(number: u32, name: &str) -> MailAuthor {
    MailAuthor::Agent {
        id: agent_id(number),
        name: name.into(),
    }
}

/// Add events to to-do #1, one minute apart from noon on.
fn happen(floor: &FakeFloor, events: Vec<(MailAuthor, TodoEventKind)>) {
    floor.change(|view| {
        let events = events.into_iter().zip(0..);
        let events = events.map(|((author, kind), minute)| TodoEvent {
            at: 43_200 + 60 * minute,
            author,
            kind,
        });
        Arc::make_mut(&mut view.todos).record_events(id(1), events);
    });
}

#[test]
fn a_todo_without_a_history_says_so() {
    let floor = plan();
    let mut desktop = open(&floor, "Paint the wall");
    assert!(!desktop.shows("No history yet."));
    desktop.press("History", "");
    desktop.sees(&["To-do #1", "Paint the wall", "No history yet."]);
    assert!(!desktop.shows("Assigned to") && !desktop.offers("To-do text"));
    // The page stays for the next to-do of the list.
    desktop.press(TODO, "Buy paint");
    desktop.sees(&["To-do #2", "No history yet."]);
    desktop.press("Details", "");
    desktop.sees(&["Assigned to Nobody"]);
    assert!(!desktop.shows("No history yet."));
}

#[test]
fn the_history_tells_what_happened_with_chips_that_open() {
    let (_folder, [_, notes, _]) = files();
    let floor = plan();
    add(&floor, "Colors");
    describe(&floor, &[&notes]);
    let mail = floor.mail(1, None, "Which blue?", text("Light or dark?"), 43_200);
    let attachment = record(&floor, 1).files[0].clone();
    let gone = Attachment {
        name: "old.png".into(),
        file: FileId::new(99).unwrap(),
    };
    let bob = TodoAssignee {
        id: agent_id(2),
        name: "Bob".into(),
    };
    let (ada, by_bob) = (agent(1, "Ada"), agent(2, "Bob"));
    let ticket = TicketId::new(1).unwrap();
    use TodoEventKind::*;
    happen(
        &floor,
        vec![
            (ada.clone(), Created),
            (ada.clone(), TicketLinked { ticket }),
            (
                ada.clone(),
                AssignmentChanged {
                    from: None,
                    to: Some(bob.clone()),
                },
            ),
            (
                by_bob.clone(),
                AssignmentChanged {
                    from: None,
                    to: Some(bob.clone()),
                },
            ),
            (
                MailAuthor::User,
                AssignmentChanged {
                    from: Some(bob),
                    to: None,
                },
            ),
            (
                by_bob.clone(),
                StatusChanged {
                    from: TodoStatus::Pending,
                    to: TodoStatus::InProgress,
                },
            ),
            (
                MailAuthor::User,
                PriorityChanged {
                    from: TodoPriority::Normal,
                    to: TodoPriority::High,
                },
            ),
            (by_bob.clone(), FileAttached { attachment }),
            (by_bob.clone(), FileDetached { attachment: gone }),
            (
                ada.clone(),
                MailSent {
                    mail,
                    subject: "Which blue?".into(),
                },
            ),
            (by_bob.clone(), WorkStarted),
            (by_bob, WorkSubmitted),
            (ada, WorkSentBack),
            (MailAuthor::User, WorkApproved),
        ],
    );
    let mut desktop = open(&floor, "Paint the wall");
    desktop.size = (960, 680);
    desktop.frame();
    desktop.press("History", "");
    // The end is visible first.
    desktop.sees(&["12:13", "You approved the work"]);
    assert!(!desktop.shows("Ada created it"));
    let area = desktop.control(HISTORY, "").unwrap();
    desktop.wheel(area.center(), 99.0);
    desktop.sees(&[
        "12:00",
        "Ada created it",
        "Ada linked it to",
        "Ada gave it to Bob",
        "Bob took it",
        "You took it from Bob",
        "Bob set it to In progress",
        "You set the priority to High",
        "Bob added",
        // The file is gone from the Printer, so its name is there and no chip.
        "Bob removed File #99 old.png",
        "Ada sent",
    ]);
    let chips = [
        ("Ticket #1", "tickets"),
        ("File #1", "printer"),
        ("Mail #1", "mail"),
    ];
    assert_eq!(desktop.items(REFERENCE), chips.map(|(label, _)| label));
    for (label, window) in chips {
        desktop.press(REFERENCE, label);
        assert_eq!(
            (page(&desktop), backs(&desktop)),
            (window, vec!["< Whiteboard"])
        );
        desktop.press("< Whiteboard", "");
        // The same place of the page is open again.
        desktop.sees(&["To-do #1", "Ada created it"]);
    }
    desktop.wheel(area.center(), -99.0);
    desktop.sees(&[
        "Bob started the work",
        "Bob handed in the work",
        "Ada sent back the work",
        "You approved the work",
    ]);
    // On the next day, the entries have the date.
    desktop.now += 24 * 60 * 60;
    desktop.frame();
    desktop.sees(&["Jan 01"]);
    assert!(!desktop.shows("12:13"));
}

#[test]
fn a_long_history_fits_in_a_small_window_and_begins_at_its_end() {
    let floor = plan();
    let title = "A long title with many words ".repeat(8);
    let fields = TodoFields {
        title: Some(title.trim().to_owned()),
        ..TodoFields::default()
    };
    update(&floor, 1, fields);
    let subject = "A long subject that needs more than one row of the history";
    let mail = MailId::new(77).unwrap();
    let mut events = vec![(agent(1, "Ada"), TodoEventKind::Created)];
    events.extend((0..30).map(|_| {
        let subject = subject.to_owned();
        (agent(1, "Ada"), TodoEventKind::MailSent { mail, subject })
    }));
    events.push((MailAuthor::User, TodoEventKind::WorkApproved));
    happen(&floor, events);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.size = (640, 360);
    desktop.frame();
    desktop.press(TODO, title.trim());
    desktop.press("History", "");
    desktop.sees(&["You approved the work", "of the history"]);
    assert!(!desktop.shows("Ada created it"));
    let area = desktop.control(HISTORY, "").unwrap();
    let edit = desktop.control("Edit", "").unwrap();
    assert!(area.height >= 60.0 && area.bottom() < edit.y, "{area:?}");
    desktop.wheel(area.center(), 99.0);
    desktop.sees(&["12:00", "Ada created it"]);
    assert!(!desktop.shows("You approved the work"));
}
