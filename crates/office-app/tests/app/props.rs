//! The windows of the whiteboard, the server rack and the printer.

use std::fs;
use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::canvas::Point;
use office_core::agent::Desk;
use office_core::api::{Command, FloorApi};

use office_core::ids::{JobId, TodoId};
use office_core::job::{JobState, JobView};
use office_core::todo::{
    TodoChange, TodoFields, TodoForm, TodoPriority, TodoRecord, TodoStatus, TodoTarget,
};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, agent_id, todos};
use crate::desktop::{Desktop, FLOOR, FRAME, HELD, PROJECT, floor};

const UNSAVED: &str = "Save or cancel your changes first.";

const DELETE_JOB: &str = "\u{d7} Delete";
/// Beside each window, but in the room.
pub const OUTSIDE: Point = Point { x: 2.0, y: 2.0 };
const THEMES: [&str; 3] = ["warm-amber", "phosphor-green", "retro-90s"];
/// More rows than a window shows.
const LINES: usize = 200;

fn ada_bob() -> Arc<FakeFloor> {
    floor(1, PROJECT, &["Ada", "Bob"])
}

fn id(number: u32) -> TodoId {
    TodoId::new(number).unwrap()
}

fn task(floor: &FakeFloor, title: &str) -> Option<TodoRecord> {
    let todos = floor.view().todos.clone();
    let task = todos.walk().find(|todo| todo.record.title == title);
    task.map(|todo| todo.record.clone())
}

fn update(floor: &FakeFloor, id: TodoId, fields: TodoFields) {
    let change = TodoChange::Update { id, fields };
    floor.change_todos(change).unwrap();
}

fn status(status: TodoStatus) -> TodoFields {
    TodoFields {
        status: Some(status),
        ..TodoFields::default()
    }
}

/// The form had only these changes.
fn saved(id: TodoId, fields: TodoFields) -> [(TodoTarget, TodoForm); 1] {
    let form = TodoForm {
        fields,
        ..TodoForm::default()
    };
    [(TodoTarget::Todo(id), form)]
}

impl Desktop {
    pub fn close(&mut self) {
        self.key(Key::KEY_ESCAPE);
        assert!(!self.has_window(), "{}", self.text());
    }
}

#[test]
fn a_window_closes_in_three_ways() {
    let mut desktop = Desktop::new(&[ada_bob()]);
    for kind in [
        PropKind::Whiteboard,
        PropKind::ServerRack,
        PropKind::Printer,
        PropKind::CoffeeTable,
    ] {
        desktop.open(&kind);
        desktop.key(Key::KEY_ESCAPE);
        assert!(!desktop.has_window(), "{kind:?}");
        desktop.open(&kind);
        desktop.press("X", "");
        assert!(!desktop.has_window(), "{kind:?}");
        // The room does not get the click outside, so the rack does not open.
        // The whiteboard covers the rack.
        if kind != PropKind::Whiteboard {
            desktop.open(&kind);
            desktop.click_at(desktop.prop(&PropKind::ServerRack));
            assert!(!desktop.has_window(), "{kind:?}");
        }
        desktop.open(&kind);
        desktop.click_at(OUTSIDE);
        assert!(!desktop.has_window(), "{kind:?}");
    }
    // A click that closes a bubble opens nothing.
    desktop.click_worker(1);
    desktop.click_at(desktop.prop(&PropKind::Whiteboard));
    assert!(desktop.app.bubble().is_none() && !desktop.has_window());
}

#[test]
fn the_user_adds_a_todo_and_a_subtask() {
    let floor = ada_bob();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.sees(&["The board is empty.", "Select a to-do, or add a new one."]);
    assert!(desktop.items("To-do").is_empty() && desktop.control("Add", "").is_none());

    desktop.press("New to-do", "");
    desktop.write("Paint the wall");
    desktop.fill("Description", "Use blue");
    desktop.press("Status", "Blocked");
    desktop.press("Assigned to", "");
    desktop.press("Choice", "Ada");
    desktop.press("Add", "");
    let wall = task(&floor, "Paint the wall").unwrap();
    assert_eq!(wall.status, TodoStatus::Blocked);
    assert_eq!(wall.assigned_to, Some(agent_id(1)));
    assert_eq!(wall.description, "Use blue");
    assert_eq!(wall.created_by, None);

    // The title has the focus, and Enter adds the subtask.
    desktop.press("Add subtask", "");
    desktop.sees(&["New subtask of #1"]);
    desktop.send("Buy paint");
    let paint = task(&floor, "Buy paint").unwrap();
    assert_eq!(paint.parent_id, Some(wall.id));
    assert_eq!(
        (paint.status, paint.assigned_to),
        (TodoStatus::Pending, None)
    );
    assert_eq!(desktop.items("To-do"), ["Paint the wall", "Buy paint"]);
    desktop.sees(&["To-do #2"]);
    assert!(!desktop.shows(" done"), "no counts");

    // A title that is too long is an error. The text stays.
    let long = "x".repeat(300);
    desktop.press("Edit", "");
    desktop.fill("Title", &long);
    desktop.press("Save", "");
    assert!(desktop.message().contains("256"), "{}", desktop.message());
    assert!(task(&floor, "Buy paint").is_some());
    desktop.press("Cancel", "");
    assert_eq!(desktop.message(), "");
}

#[test]
fn the_form_keeps_unsaved_text() {
    let floor = ada_bob();
    let list = [
        (1, "Paint the wall", TodoStatus::Pending, None, Some(1)),
        (2, "Buy paint", TodoStatus::Pending, Some(1), None),
    ];
    floor.change(|view| view.todos = Arc::new(todos(&list)));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Buy paint");
    desktop.press("Edit", "");
    desktop.fill("Title", "Buy blue paint");
    // A change of an agent shows, and does not replace the text of the user.
    update(
        &floor,
        id(2),
        TodoFields {
            description: Some("Two cans".into()),
            ..status(TodoStatus::InProgress)
        },
    );
    desktop.frame();
    desktop.sees(&["Buy blue paint", "Two cans"]);
    desktop.press("To-do", "Paint the wall");
    assert_eq!(desktop.message(), UNSAVED);
    desktop.press("New to-do", "");
    assert_eq!(desktop.message(), UNSAVED);
    desktop.sees(&["To-do #2"]);

    desktop.close();
    desktop.point(desktop.prop(&PropKind::Whiteboard));
    desktop.sees(&["Buy paint", "In progress"]);
    desktop.open(&PropKind::Whiteboard);
    desktop.press("Save", "");
    // Only the changed field goes to the engine.
    let fields = TodoFields {
        title: Some("Buy blue paint".into()),
        ..TodoFields::default()
    };
    assert_eq!(floor.take_todo_forms(), saved(id(2), fields));
    let paint = task(&floor, "Buy blue paint").unwrap();
    assert_eq!(paint.status, TodoStatus::InProgress);
    assert_eq!(paint.description, "Two cans");
    desktop.press("Edit", "");

    desktop.fill("Title", "Nothing");
    desktop.press("Cancel", "");
    desktop.press("Delete...", "");
    assert!(task(&floor, "Buy blue paint").is_some());
}

#[test]
fn the_box_finishes_a_todo_and_opens_it_again() {
    let floor = ada_bob();
    let list = [(1, "Paint", TodoStatus::InProgress, None, None)];
    floor.change(|view| view.todos = Arc::new(todos(&list)));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("Mark", "Paint");
    assert_eq!(task(&floor, "Paint").unwrap().status, TodoStatus::Completed);
    desktop.sees(&["[x]"]);
    desktop.press("Mark", "Paint");
    assert_eq!(task(&floor, "Paint").unwrap().status, TodoStatus::Pending);

    // A finished to-do takes no new subtasks. The form keeps the text.
    desktop.press("To-do", "Paint");
    desktop.press("Edit", "");
    desktop.press("Status", "Completed");
    desktop.press("Save", "");
    desktop.press("Add subtask", "");
    desktop.write("Too late");
    desktop.press("Add", "");
    let message = desktop.message();
    assert!(message.contains("completed or cancelled"), "{message}");
    assert!(task(&floor, "Too late").is_none());
    update(&floor, id(1), status(TodoStatus::Blocked));
    desktop.press("Add", "");
    assert_eq!(task(&floor, "Too late").unwrap().parent_id, Some(id(1)));
}

#[test]
fn a_deletion_asks_first() {
    let floor = ada_bob();
    let list = [
        (1, "Paint", TodoStatus::Pending, None, None),
        (2, "Buy paint", TodoStatus::Pending, Some(1), None),
    ];
    floor.change(|view| view.todos = Arc::new(todos(&list)));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Paint");
    desktop.press("Delete...", "");
    desktop.sees(&["Delete #1 and 1 subtask?"]);
    // Escape answers the question with No, and the next one closes the window.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.control("Yes, delete", "").is_none());
    desktop.press("Delete...", "");
    desktop.press("Keep", "");
    assert!(floor.take_commands().is_empty());
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    assert!(floor.view().todos.is_empty());
    desktop.sees(&["The board is empty."]);

    let create = |title: &str| TodoChange::Create {
        fields: TodoFields {
            title: Some(title.into()),
            ..TodoFields::default()
        },
        parent: None,
        created_by: Some(agent_id(1)),
    };
    let made = floor.change_todos(create("From an agent")).unwrap();
    desktop.frame();
    assert_eq!(desktop.items("To-do"), ["From an agent"]);
    // Somebody else deletes the open one.
    desktop.press("To-do", "From an agent");
    let id = made.unwrap();
    let recursive = false;
    floor
        .change_todos(TodoChange::Delete { id, recursive })
        .unwrap();
    desktop.frame();
    assert_eq!(desktop.message(), "Someone deleted this to-do.");
}

#[test]
fn the_filter_changes_only_the_list() {
    let floor = ada_bob();
    let list = [
        (1, "Shipped", TodoStatus::Completed, None, None),
        (2, "Below shipped", TodoStatus::Blocked, Some(1), None),
        (3, "Dropped", TodoStatus::Cancelled, None, None),
        (4, "Last one", TodoStatus::Blocked, None, None),
    ];
    floor.change(|view| view.todos = Arc::new(todos(&list)));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    // The filter does not drop the text of a to-do that it hides.
    desktop.press("To-do", "Shipped");
    desktop.press("Edit", "");
    desktop.fill("Title", "Shipped today");
    desktop.press("Hide completed", "");
    assert_eq!(desktop.message(), UNSAVED);
    assert_eq!(desktop.items("To-do").len(), 4);
    desktop.press("Cancel", "");
    desktop.press("Hide completed", "");
    assert_eq!(desktop.items("To-do"), ["Last one"]);
    assert!(!desktop.offers("Edit"), "no hidden to-do");

    desktop.press("To-do", "Last one");
    desktop.press("Show completed", "");
    desktop.press("Hide completed", "");
    assert!(desktop.offers("Edit"));
    desktop.close();
    desktop.open(&PropKind::Whiteboard);
    assert_eq!(desktop.items("To-do"), ["Last one"]);
    assert!(floor.take_commands().is_empty());
    // The row of a finished to-do goes away, but its text stays.
    desktop.press("Mark", "Last one");
    assert!(desktop.items("To-do").is_empty());
    assert!(desktop.offers("Edit"));
    desktop.sees(&["All to-dos are completed or cancelled."]);
    desktop.press("Show completed", "");
    assert_eq!(desktop.items("To-do").len(), 4);
}

fn sort(priority: TodoPriority, tags: &[&str]) -> TodoFields {
    TodoFields {
        priority: Some(priority),
        tags: Some(tags.iter().map(|tag| (*tag).to_owned()).collect()),
        ..TodoFields::default()
    }
}

/// A release with two subtasks, and a bug.
fn tagged() -> Arc<FakeFloor> {
    let floor = ada_bob();
    let list = [
        (1, "Release", TodoStatus::Pending, None, Some(1)),
        (2, "Draw the clock", TodoStatus::Pending, Some(1), None),
        (3, "Write the manual", TodoStatus::Pending, Some(1), None),
        (4, "Lost click", TodoStatus::Pending, None, Some(2)),
    ];
    floor.change(|view| view.todos = Arc::new(todos(&list)));
    update(&floor, id(2), sort(TodoPriority::Low, &["ui"]));
    update(&floor, id(3), sort(TodoPriority::High, &["docs"]));
    update(&floor, id(4), sort(TodoPriority::Urgent, &["bug", "ui"]));
    floor
}

#[test]
fn the_user_filters_by_several_tags() {
    let floor = tagged();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    let all = [
        "Lost click",
        "Release",
        "Write the manual",
        "Draw the clock",
    ];
    assert_eq!(desktop.items("To-do"), all);
    desktop.press("Filter", "");
    assert_eq!(desktop.items("Choice"), ["All tags", "bug", "docs", "ui"]);
    // The list stays open for more tags. One of them is enough, and a parent stays for its subtask.
    desktop.press("Choice", "bug");
    desktop.press("Choice", "docs");
    desktop.sees(&["[x] bug", "[x] docs", "[ ] ui", "bug, docs"]);
    // Escape closes only the list.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.items("Choice").is_empty());
    let some = ["Lost click", "Release", "Write the manual"];
    assert_eq!(desktop.items("To-do"), some);

    // The filter does not hide a form with changes.
    desktop.press("To-do", "Write the manual");
    desktop.press("Edit", "");
    desktop.fill("Title", "Write the book");
    desktop.press("Filter", "");
    desktop.press("Choice", "docs");
    assert_eq!(desktop.message(), UNSAVED);
    desktop.sees(&["[x] docs"]);
    // The box closes its list.
    let filter = desktop.find("bug, docs").unwrap().center();
    desktop.click_at(filter);
    assert!(desktop.items("Choice").is_empty());
    desktop.press("Cancel", "");
    desktop.press("Filter", "");
    desktop.press("Choice", "docs");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.items("To-do"), ["Lost click"]);
    assert!(!desktop.offers("Edit"), "no hidden to-do");

    // The user can remove a tag from the filter that no to-do has now.
    update(&floor, id(4), sort(TodoPriority::Urgent, &["ui"]));
    desktop.press("Filter", "");
    assert_eq!(desktop.items("Choice"), ["All tags", "bug", "docs", "ui"]);
    desktop.sees(&["No to-do has these tags."]);
    desktop.press("Choice", "All tags");
    desktop.frame();
    assert_eq!(desktop.items("Choice"), ["All tags", "docs", "ui"]);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.items("To-do"), all);
}

#[test]
fn the_form_changes_the_priority_and_the_tags() {
    let floor = tagged();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Lost click");
    desktop.press("Edit", "");
    desktop.press("Priority", "Low");
    desktop.press("Tags", "");
    desktop.write("Input, engine");
    desktop.key(Key::KEY_ENTER);
    assert_eq!(
        desktop.items("Remove tag"),
        ["bug", "engine", "input", "ui"]
    );
    desktop.press("Remove tag", "bug");
    desktop.press("Tags", "");
    // Backspace in the empty field removes the last one.
    desktop.key(Key::KEY_BACKSPACE);
    // Save also takes a tag without its end.
    desktop.write("mouse");
    desktop.press("Save", "");
    let fields = sort(TodoPriority::Low, &["engine", "input", "mouse"]);
    assert_eq!(floor.take_todo_forms(), saved(id(4), fields));

    // A wrong tag stays in the field with the reason.
    desktop.press("Edit", "");
    desktop.press("Tags", "");
    desktop.write("a.b ");
    assert!(desktop.message().starts_with("Invalid tag"));
    desktop.press("Save", "");
    assert!(desktop.message().starts_with("Invalid tag"));
    assert!(floor.take_todo_forms().is_empty());
    // The reason goes away when the text is right again.
    desktop.press("Tags", "");
    desktop.key(Key::KEY_BACKSPACE);
    desktop.key(Key::KEY_BACKSPACE);
    assert!(desktop.message().starts_with("Invalid tag"));
    desktop.key(Key::KEY_BACKSPACE);
    assert_eq!(desktop.message(), "");
    desktop.write(".b");
    desktop.key(Key::KEY_ENTER);
    assert!(desktop.message().starts_with("Invalid tag"));
    desktop.press("Cancel", "");
    assert!(!desktop.shows("a.b"));
}

/// The form of "Release" has no tags. The board has bug, debug, docs, ui and ui-old.
fn typing_a_tag(floor: &Arc<FakeFloor>) -> Desktop {
    update(
        floor,
        id(3),
        sort(TodoPriority::Low, &["debug", "docs", "ui-old"]),
    );
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Release");
    desktop.press("Edit", "");
    desktop.press("Tags", "");
    desktop
}

#[test]
fn the_field_offers_the_known_tags() {
    let floor = tagged();
    let mut desktop = typing_a_tag(&floor);
    assert!(desktop.items("Suggestion").is_empty());
    desktop.write("BU");
    assert_eq!(desktop.items("Suggestion"), ["bug", "debug"]);
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.items("Remove tag"), ["bug"]);
    assert!(desktop.items("Suggestion").is_empty());
    // The to-do has this tag now.
    desktop.write("bu");
    assert_eq!(desktop.items("Suggestion"), ["debug"]);
    desktop.key(Key::KEY_BACKSPACE);
    desktop.key(Key::KEY_BACKSPACE);
    assert!(desktop.items("Suggestion").is_empty());

    // The arrows stop at the ends, and Tab takes the tag and keeps the focus.
    desktop.write("u");
    assert_eq!(desktop.items("Suggestion"), ["ui", "ui-old", "debug"]);
    for _ in 0..5 {
        desktop.key(Key::KEY_DOWN);
    }
    desktop.key(Key::KEY_UP);
    desktop.key(Key::KEY_TAB);
    assert_eq!(desktop.items("Remove tag"), ["bug", "ui-old"]);
    desktop.write("do");
    desktop.press("Suggestion", "docs");
    assert_eq!(desktop.items("Remove tag"), ["bug", "docs", "ui-old"]);
    desktop.press("Save", "");
    let tags = ["bug", "docs", "ui-old"].map(str::to_owned).to_vec();
    let fields = TodoFields {
        tags: Some(tags),
        ..TodoFields::default()
    };
    assert_eq!(floor.take_todo_forms(), saved(id(1), fields));
}

#[test]
fn a_new_tag_does_not_need_the_list() {
    let floor = tagged();
    let mut desktop = typing_a_tag(&floor);
    desktop.write("new");
    assert!(desktop.items("Suggestion").is_empty());
    desktop.key(Key::KEY_ENTER);
    // A comma and a space take the text and not the row.
    desktop.write("b,do ");
    // No tag starts with this text, so Enter takes the text too.
    desktop.write("ebu");
    assert_eq!(desktop.items("Suggestion"), ["debug"]);
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.items("Remove tag"), ["b", "do", "ebu", "new"]);
    desktop.write("ebu");
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_ENTER);
    assert!(desktop.items("Remove tag").contains(&"debug"));
}

#[test]
fn escape_and_a_click_close_the_list_of_tags() {
    let floor = tagged();
    let mut desktop = typing_a_tag(&floor);
    desktop.write("b");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.items("Suggestion").is_empty());
    // The text stays, and the next character opens the list again.
    desktop.write("u");
    assert_eq!(desktop.items("Suggestion"), ["bug", "debug"]);
    desktop.press("Title", "");
    assert!(desktop.items("Suggestion").is_empty());
    desktop.press("Tags", "");
    assert!(desktop.items("Suggestion").is_empty());
    desktop.write("g");
    assert_eq!(desktop.items("Suggestion"), ["bug", "debug"]);
    desktop.press("X", "");
    assert!(!desktop.has_window());
    desktop.open(&PropKind::Whiteboard);
    assert!(desktop.items("Suggestion").is_empty());
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
}

#[test]
fn the_list_of_tags_covers_the_controls_behind_it() {
    let floor = tagged();
    let mut desktop = typing_a_tag(&floor);
    desktop.size = (640, 360);
    desktop.frame();
    // The form scrolls to the field.
    desktop.press("Title", "");
    desktop.key(Key::KEY_TAB);
    desktop.write("u");
    desktop.press("Suggestion", "debug");
    assert_eq!(desktop.items("Remove tag"), ["debug"]);
    desktop.write("ui");
    assert_eq!(desktop.items("Suggestion"), ["ui", "ui-old"]);
}

#[test]
fn the_list_of_tags_never_covers_the_field() {
    let floor = tagged();
    let many = ["u1", "u2", "u3", "u4", "u5", "u6", "u7", "u8"];
    update(&floor, id(3), sort(TodoPriority::Low, &many));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Release");
    desktop.press("Edit", "");
    desktop.size = (640, 360);
    desktop.frame();
    desktop.press("Title", "");
    desktop.key(Key::KEY_TAB);
    desktop.write("u");
    let sees_the_field = |desktop: &Desktop| {
        let field = desktop.control("Tags", "").unwrap();
        let shown = desktop.items("Suggestion");
        assert!(!shown.is_empty());
        for tag in shown {
            let row = desktop.control("Suggestion", tag).unwrap();
            let is_apart = row.bottom() <= field.y || row.y >= field.bottom();
            assert!(is_apart, "{tag} at {row:?} covers {field:?}");
        }
        field
    };
    // The selected row stays in the shorter list.
    for tag in many {
        sees_the_field(&desktop);
        assert!(desktop.items("Suggestion").contains(&tag), "{tag}");
        desktop.key(Key::KEY_DOWN);
    }
    // Tab scrolled the form to its end. The list goes with the field to the top and back.
    for wheel in [1.0, 1.0, -1.0] {
        let field = sees_the_field(&desktop);
        desktop.wheel(field.center(), wheel);
        assert_ne!(sees_the_field(&desktop).y, field.y);
    }
}

#[test]
fn the_tags_grow_to_three_rows_and_scroll() {
    let floor = tagged();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Lost click");
    desktop.press("Edit", "");
    let top = |desktop: &Desktop| desktop.control("Description", "").unwrap().y;
    let one = top(&desktop);
    desktop.press("Tags", "");
    let mut tops = vec![one];
    for index in 0..30 {
        desktop.write(&format!("tag-{index:02} "));
        let new = top(&desktop);
        if new != *tops.last().unwrap() {
            tops.push(new);
        }
        // The field for the next tag stays visible.
        desktop.frame();
        assert!(desktop.control("Tags", "").is_some(), "{index}");
    }
    assert_eq!(tops, [one, one + 21.0, one + 42.0]);
    let shown = desktop.items("Remove tag");
    assert!(
        !shown.contains(&"bug") && shown.contains(&"ui"),
        "{shown:?}"
    );
    let area = desktop.control("Tags", "").unwrap();
    desktop.wheel(area.center(), 30.0);
    assert!(desktop.items("Remove tag").contains(&"bug"));
    assert!(desktop.control("Tags", "").is_none());
    // The next character brings the field back.
    desktop.write("x");
    desktop.frame();
    assert!(desktop.control("Tags", "").is_some());
}

#[test]
fn tab_goes_through_the_fields_of_the_form() {
    let floor = tagged();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("New to-do", "");
    desktop.write("Sweep");
    desktop.key(Key::KEY_TAB);
    desktop.write("room");
    desktop.key(Key::KEY_TAB);
    desktop.write("Twice");
    desktop.key(Key::KEY_TAB);
    desktop.write(" the floor");
    desktop.key(Key::KEY_ENTER);
    let new = task(&floor, "Sweep the floor").unwrap();
    assert_eq!(
        (new.tags, new.description),
        (vec!["room".into()], "Twice".into())
    );
}

#[test]
fn a_small_window_has_rows_without_tags() {
    let floor = tagged();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.sees(&["urgent", "bug", "Bob"]);
    desktop.size = (640, 360);
    desktop.frame();
    desktop.sees(&["#4 Lost click", "urgent", "Bob"]);
    assert!(!desktop.shows("bug"));
}

pub struct Job<'a> {
    agent: u32,
    id: u32,
    state: JobState,
    /// Seconds before now.
    age: i64,
    command: &'a str,
}

pub fn start(floor: &FakeFloor, now: i64, job: &Job) {
    let is_active = job.state.is_active();
    let at = now - job.age;
    floor.change_agent(job.agent, |agent| {
        agent.jobs.push(JobView {
            id: JobId::new(job.id).unwrap(),
            state: job.state,
            argv: job.command.split(' ').map(Into::into).collect(),
            error: None,
            exit_code: (job.state == JobState::Exited).then_some(0),
            started_at: Some(at),
            ended_at: (!is_active).then_some(at + 60),
            duration_ms: Some(1500),
            output_revision: 0,
        });
    });
}

pub fn job(agent: u32, id: u32, state: JobState, age: i64, command: &str) -> Job<'_> {
    Job {
        agent,
        id,
        state,
        age,
        command,
    }
}

#[test]
fn the_rack_has_the_active_jobs_first() {
    let floor = ada_bob();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::ServerRack);
    desktop.sees(&["No agent has a background job."]);
    let now = desktop.now;
    for job in [
        job(1, 1, JobState::Exited, 400, "true 1"),
        job(2, 1, JobState::Running, 300, "sleep 301"),
        job(1, 2, JobState::Running, 200, "sleep 302"),
        job(2, 2, JobState::Exited, 100, "true 2"),
    ] {
        start(&floor, now, &job);
    }
    desktop.frame();
    assert_eq!(
        desktop.items("Job"),
        ["sleep 302", "sleep 301", "true 2", "true 1"]
    );
    desktop.sees(&["Background jobs: 2 active, 2 finished"]);
    for agent in [1, 2] {
        floor.change_agent(agent, |agent| {
            for job in &mut agent.jobs {
                if job.state.is_active() {
                    job.state = JobState::Cancelled;
                }
            }
        });
    }
    desktop.frame();
    assert_eq!(
        desktop.items("Job"),
        ["true 2", "sleep 302", "sleep 301", "true 1"]
    );
}

#[test]
fn the_rack_shows_output_and_stops_jobs() {
    let floor = ada_bob();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let now = desktop.now;
    start(&floor, now, &job(1, 1, JobState::Running, 60, "server"));
    start(&floor, now, &job(2, 1, JobState::Exited, 120, "short"));
    let lines = |count: usize| -> String { (0..count).map(|i| format!("line {i}\n")).collect() };
    floor.set_output(1, 1, &lines(LINES), true);
    floor.set_output(2, 1, "bob was here", false);
    desktop.open(&PropKind::ServerRack);
    // The active job is first and selected. Its output is live, and its end stays visible.
    desktop.sees(&["Ada, job #1", "Started Jan 01, 11:59", "line 199"]);
    assert!(!desktop.shows(", ended"));
    floor.set_output(1, 1, &(lines(LINES) + "late"), true);
    desktop.frame();
    desktop.sees(&["late"]);
    let output = desktop.control("Output", "").unwrap();
    desktop.click_at(Point::new(output.right() - 5.0, output.y + 4.0));
    desktop.sees(&["(The start of the output is not available.)", "line 0"]);
    assert_eq!(desktop.items("Stop"), ["server"]);
    assert_eq!(desktop.items(DELETE_JOB), ["short"]);

    // After a click on the output, the keys move in the output.
    desktop.press("Job", "server");
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["bob was here", "Started Jan 01, 11:58, ended Jan 01, 11:59"]);
    desktop.sees(&["exit code 0"]);
    assert!(!desktop.shows("late"));
    desktop.press(DELETE_JOB, "");
    let gone = Command::RemoveJob {
        agent: agent_id(2),
        job: JobId::new(1).unwrap(),
    };
    assert_eq!(floor.take_commands(), [gone]);
    assert_eq!(desktop.items("Job"), ["server"]);
    desktop.press("Stop", "");
    let stop = Command::StopJob {
        agent: agent_id(1),
        job: JobId::new(1).unwrap(),
    };
    assert_eq!(floor.take_commands(), [stop]);
    // While it stops, there is no button.
    assert!(desktop.control("Stop", "").is_none() && desktop.control(DELETE_JOB, "").is_none());
    floor.change_agent(1, |agent| agent.jobs[0].state = JobState::Cancelled);
    desktop.frame();
    desktop.close();
    desktop.point(desktop.prop(&PropKind::ServerRack));
    desktop.sees(&["Ada, stopped, 1.5s: server"]);
    desktop.open(&PropKind::ServerRack);
    floor.fail_next("The job still runs.");
    desktop.press(DELETE_JOB, "");
    assert_eq!(desktop.message(), "The job still runs.");
    desktop.press(DELETE_JOB, "");
    desktop.sees(&["No agent has a background job."]);
    desktop.close();
    desktop.point(FLOOR);
    desktop.point(desktop.prop(&PropKind::ServerRack));
    desktop.sees(&["No jobs"]);
}

#[test]
fn the_buttons_that_remove_something_are_red() {
    let folder = tempfile::tempdir().unwrap();
    let notes = folder.path().join("notes.txt");
    fs::write(&notes, "Some notes").unwrap();
    let floor = &ada_bob();
    for theme in THEMES {
        for (size, height) in [((960, 512), 512), ((1920, 1052), 1052)] {
            floor.set_theme(theme);
            floor.change(|view| {
                for agent in &mut view.agents {
                    agent.jobs.clear();
                }
            });
            let mut desktop = Desktop::new(std::slice::from_ref(floor));
            let now = desktop.now;
            floor.present(1, &notes, now);
            start(floor, now, &job(1, 1, JobState::Running, 60, "server"));
            start(floor, now, &job(2, 1, JobState::Exited, 120, "short"));
            for (kind, rows, labels) in [
                (PropKind::ServerRack, "Job", vec!["Stop", DELETE_JOB]),
                (PropKind::Printer, "File", vec!["Delete..."]),
            ] {
                desktop.open(&kind);
                desktop.size = size;
                desktop.point(Point::new(5.0, 5.0));
                let count = desktop.items(rows).len();
                for label in labels {
                    let area = desktop.control(label, "").unwrap();
                    let (plain, solid) = (
                        desktop.app.ui.theme.danger,
                        desktop.app.ui.theme.danger_solid,
                    );
                    assert!(desktop.is_filled(area, plain), "{theme} {label} {height}");
                    // A click next to the button does nothing.
                    desktop.click_at(Point::new(area.x - 3.0, area.center().y));
                    assert_eq!(desktop.items(rows).len(), count);
                    assert!(desktop.has_window() && desktop.message().is_empty());
                    desktop.point(area.center());
                    assert!(desktop.is_filled(area, solid), "{theme} {label} {height}");
                }
                desktop.size = (960, 512);
                desktop.close();
            }
            assert!(floor.take_commands().is_empty());
        }
    }
}

#[test]
fn a_running_job_shows_its_lamp_and_an_open_window_stops_the_number_keys() {
    let floor = ada_bob();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.key(Key::KEY_THREE);
    desktop.key_with(Key::KEY_A, HELD);
    assert!(desktop.app.computer().is_none() && desktop.has_window());
    desktop.close();
    desktop.advance(FRAME);
    desktop.key(Key::KEY_THREE);
    let desk = desktop.app.computer().map(|computer| computer.desk());
    assert_eq!(desk, Desk::new(3));
}

#[test]
fn the_form_scrolls_in_a_small_window() {
    let floor = floor(1, PROJECT, &["Ada", "Bob", "Cleo", "Dan"]);
    floor.change(|view| {
        view.todos = todos(&[(1, "Clock", TodoStatus::Pending, None, Some(1))]).into();
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Clock");
    desktop.press("Edit", "");
    let title = desktop.control("Title", "").unwrap();
    desktop.wheel(title.center(), -5.0);
    assert_eq!(desktop.control("Title", ""), Some(title), "it fits");

    desktop.size = (640, 360);
    desktop.frame();
    let title = desktop.control("Title", "").unwrap();
    let save = desktop
        .control("Save", "")
        .or(desktop.control("Cancel", ""))
        .unwrap();
    assert!(desktop.control("Description", "").is_none());
    desktop.wheel(title.center(), -5.0);
    let field = desktop.control("Description", "").unwrap();
    assert!(
        field.height >= 60.0 && field.bottom() <= save.y,
        "{field:?}"
    );
    assert!(desktop.control("Title", "").is_none());
    desktop.press("Description", "");
    desktop.write("It ticks.");

    // Tab shows the field that gets the focus.
    desktop.key(Key::KEY_TAB);
    assert_eq!(desktop.control("Title", ""), Some(title));
    desktop.write("Big ");
    desktop.key(Key::KEY_TAB);
    assert!(desktop.control("Tags", "").is_some());
    desktop.key(Key::KEY_TAB);
    assert_eq!(desktop.control("Description", ""), Some(field));
    desktop.write(" Loud.");
    desktop.press("Save", "");
    let task = floor.view().todos.get(id(1)).unwrap().record.clone();
    assert!(task.title.contains("Big "), "{}", task.title);
    assert_eq!(task.description, "It ticks. Loud.");

    // The bar is at the right end of the form.
    desktop.press("Edit", "");
    let bar = Point::new(title.right() + 4.0, title.y);
    desktop.click_at(bar);
    assert_eq!(desktop.control("Title", ""), Some(title));
}
