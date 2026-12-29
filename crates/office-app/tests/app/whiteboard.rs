//! The open to-do of the whiteboard: its text and its files, and the form that changes them.

use std::path::Path;
use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::refs::REFERENCE;
use office_core::api::FloorApi;
use office_core::ids::TodoId;
use office_core::ticket::NewAttachment;
use office_core::todo::{
    TodoChange, TodoFields, TodoForm, TodoPriority, TodoRecord, TodoStatus, TodoTarget,
};
use office_sim::map::PropKind;

use crate::back::{backs, page};
use crate::common::{FakeFloor, todos};
use crate::desktop::Desktop;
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
