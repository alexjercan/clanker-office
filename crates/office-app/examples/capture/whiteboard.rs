//! The scenes of the whiteboard.

use std::sync::Arc;

use office_app::input::Key;
use office_core::api::FloorApi;
use office_core::ids::{FileId, TicketId, TodoId};
use office_core::mail::{MailAuthor, MailForm};
use office_core::ticket::{Attachment, TicketSource};
use office_core::todo::{
    TodoAssignee, TodoChange, TodoEvent, TodoEventKind, TodoFields, TodoForm, TodoPriority,
    TodoStatus, TodoTarget,
};

use crate::common::{Task, agent_id, todos};
use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, lounge, rest, scene};
use crate::tickets::{MINUTE, NOON, app_window, bytes};

const BOARD: (f32, f32) = (320.0, 32.0);
const ROW: &str = "To-do";
const TITLE: &str = "Title";
const EDIT: &str = "Edit";
const TEXT: &str = "To-do text";
const DELETE: &str = "Delete...";
const CONFIRM: &str = "Yes, delete";
const ADD_SUBTASK: &str = "Add subtask";

impl Stage {
    fn tasks(&self, list: &[Task]) {
        self.floor.change(|view| view.todos = todos(list).into());
    }

    fn describe(&self, id: u32, text: &str) {
        let fields = TodoFields {
            description: Some(text.into()),
            ..TodoFields::default()
        };
        self.update(id, fields);
    }

    fn update(&self, id: u32, fields: TodoFields) {
        let id = TodoId::new(id).unwrap();
        self.floor
            .change_todos(TodoChange::Update { id, fields })
            .unwrap();
    }

    fn sort(&self, id: u32, priority: TodoPriority, tags: &[&str]) {
        let fields = TodoFields {
            priority: Some(priority),
            tags: Some(tags.iter().map(|tag| (*tag).to_owned()).collect()),
            ..TodoFields::default()
        };
        self.update(id, fields);
    }

    pub fn open_board(&mut self) {
        self.open_prop(BOARD);
    }

    pub fn press(&mut self, name: &'static str) {
        self.steps.push(Step::Press(name));
    }

    pub fn choose(&mut self, name: &'static str, item: &'static str) {
        self.steps.push(Step::Choose(name, item));
    }

    pub fn hover(&mut self, name: &'static str, item: &'static str) {
        self.steps.push(Step::Hover(name, item));
    }
}

fn plan(stage: &mut Stage) {
    use TodoStatus::{Blocked, Cancelled, Completed, InProgress};
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
    stage.hire(3, "Cleo", 3);
    stage.tasks(&[
        (1, "Release version 2", InProgress, None, Some(1)),
        (2, "Draw the interface", InProgress, Some(1), Some(2)),
        (3, "Pick the colors", Completed, Some(2), None),
        (4, "Draw the clock", InProgress, Some(2), Some(3)),
        (5, "Write the documents", Blocked, Some(1), None),
        (6, "Old plan", Cancelled, None, None),
    ]);
    stage.describe(1, "Ship the new Office.\n\nCheck both platforms first.");
    stage.open_board();
    stage.choose(ROW, "Release version 2");
}

fn subtask(stage: &mut Stage) {
    plan(stage);
    stage.press(ADD_SUBTASK);
    stage.steps.push(Step::Text("Test on Windows"));
    stage.steps.push(Step::Point(5.0, 5.0));
}

fn recording(stage: &mut Stage) {
    subtask(stage);
    stage.scroll(TITLE, "Mic", "");
    stage.press("Mic");
    stage
        .steps
        .push(Step::Hear("Install the package on a clean computer"));
}

fn small_recording(stage: &mut Stage) {
    recording(stage);
    stage.steps.push(Step::Resize(640, 360));
    stage.hover("Priority", "High");
    stage.steps.push(Step::Wheel(-9.0));
}

fn delete(stage: &mut Stage) {
    plan(stage);
    stage.press(DELETE);
}

fn wall(stage: &mut Stage) {
    use TodoStatus::{InProgress, Pending};
    stage.hire(1, "Ada", 1);
    stage.tasks(&[
        (1, "Paint the wall", InProgress, None, Some(1)),
        (2, "Buy paint", Pending, Some(1), None),
    ]);
    stage.open_board();
    stage.choose(ROW, "Paint the wall");
}

fn delete_hover(stage: &mut Stage) {
    wall(stage);
    stage.hover(DELETE, "");
}

fn delete_confirm_hover(stage: &mut Stage) {
    wall(stage);
    stage.press(DELETE);
    stage.hover(CONFIRM, "");
}

fn empty(stage: &mut Stage) {
    stage.open_board();
}

fn ada_bob(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
}

fn filter(stage: &mut Stage) {
    use TodoStatus::{Blocked, Cancelled, Completed, Pending};
    ada_bob(stage);
    stage.tasks(&[
        (4, "From an agent", Pending, None, None),
        (5, "Shipped", Completed, None, None),
        (6, "Below shipped", Blocked, Some(5), None),
        (7, "Dropped", Cancelled, None, None),
        (8, "Last one", Blocked, None, None),
    ]);
    stage.open_board();
    stage.press("Hide completed");
    stage.choose(ROW, "Last one");
    stage.key(Key::KEY_ESCAPE);
    stage.open_board();
}

fn refused(stage: &mut Stage) {
    use TodoStatus::{Completed, Pending};
    ada_bob(stage);
    stage.tasks(&[
        (1, "Paint the wall", Completed, None, Some(1)),
        (2, "Buy blue paint", Pending, Some(1), None),
    ]);
    stage.open_board();
    stage.choose(ROW, "Paint the wall");
    stage.press(ADD_SUBTASK);
    stage.steps.push(Step::Text("Too late"));
    stage.press("Add");
}

fn unsaved(stage: &mut Stage) {
    use TodoStatus::{Blocked, InProgress};
    ada_bob(stage);
    stage.tasks(&[
        (1, "Paint the wall", Blocked, None, Some(1)),
        (2, "Buy paint", InProgress, Some(1), None),
    ]);
    stage.describe(2, "Two cans");
    stage.open_board();
    stage.choose(ROW, "Buy paint");
    stage.press(EDIT);
    stage.press(TITLE);
    for _ in "paint".chars() {
        stage.key(Key::KEY_BACKSPACE);
    }
    stage.steps.push(Step::Text("blue paint"));
    stage.choose(ROW, "Paint the wall");
}

fn scroll(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    let titles: Vec<String> = (0..30).map(|i| format!("Task {i:02}")).collect();
    let tasks: Vec<Task> = (1..)
        .zip(&titles)
        .map(|(id, title)| (id, title.as_str(), TodoStatus::Pending, None, None))
        .collect();
    stage.tasks(&tasks);
    stage.open_board();
    stage.hover(ROW, "Task 03");
    stage.steps.push(Step::Wheel(-5.0));
}

/// The to-dos of the approved mock.
fn tagged(stage: &mut Stage) {
    use TodoPriority::{High, Low, Normal, Urgent};
    use TodoStatus::{Blocked, Cancelled, Completed, InProgress, Pending};
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
    stage.hire(3, "Cleo", 3);
    let keyboard = "Read the mail with the keyboard only";
    stage.tasks(&[
        (1, "Release version 2", InProgress, None, Some(1)),
        (2, "Draw the interface", InProgress, Some(1), Some(2)),
        (3, "Pick the colors", Completed, Some(2), None),
        (4, "Draw the clock", InProgress, Some(2), Some(3)),
        (5, "Write the documents", Blocked, Some(1), None),
        (6, "Old plan", Cancelled, None, None),
        (7, "Fix the lost click", InProgress, None, Some(2)),
        (8, "Add a night shift", Pending, None, None),
        (9, "Printer keeps old files", Pending, None, Some(3)),
        (10, "Remove files after 24 hours", Pending, Some(9), Some(3)),
        (11, keyboard, Pending, None, Some(1)),
        (12, "Draw the moon", Pending, Some(8), None),
    ]);
    stage.sort(1, High, &["sprint-1"]);
    stage.sort(2, High, &["feature", "sprint-1", "ui"]);
    stage.sort(3, Low, &["ui"]);
    stage.sort(4, Normal, &["feature", "ui"]);
    stage.sort(5, Urgent, &["docs", "sprint-1"]);
    stage.sort(6, Low, &["backlog"]);
    stage.sort(7, Urgent, &["bug", "input", "sprint-1"]);
    stage.sort(8, Normal, &["backlog", "feature"]);
    stage.sort(9, High, &["bug"]);
    stage.sort(10, High, &["bug", "engine", "sprint-1"]);
    stage.sort(11, Normal, &["accessibility", "feature", "sprint-2"]);
    stage.sort(12, Low, &["backlog", "ui"]);
    let text = "A fast click on a button does nothing.\n\nTry it with a slow frame.";
    stage.describe(7, text);
    stage.open_board();
    stage.choose(ROW, "Fix the lost click");
}

fn choose_tags(stage: &mut Stage, tags: [&'static str; 2]) {
    tagged(stage);
    stage.press("Filter");
    for tag in tags {
        stage.scroll("Choice", "Choice", tag);
        stage.choose("Choice", tag);
    }
}

fn filter_open(stage: &mut Stage) {
    choose_tags(stage, ["bug", "sprint-1"]);
    stage.hover("Choice", "feature");
}

fn filter_many(stage: &mut Stage) {
    choose_tags(stage, ["bug", "ui"]);
    stage.key(Key::KEY_ESCAPE);
    stage.steps.push(Step::Point(5.0, 5.0));
}

fn edit(stage: &mut Stage) {
    tagged(stage);
    stage.press(EDIT);
}

fn assignee(stage: &mut Stage) {
    edit(stage);
    stage.press("Assigned to");
    stage.hover("Choice", "Cleo");
}

fn tags_grow(stage: &mut Stage) {
    edit(stage);
    stage.press("Tags");
    stage.steps.push(Step::Text("mouse, windows, slow-frame,"));
}

fn tags_scroll(stage: &mut Stage) {
    tags_grow(stage);
    let more = "accessibility, engine, feature, linux, room, sound, sprint-2, tests, tool";
    stage.steps.push(Step::Text(more));
}

fn tags_list(stage: &mut Stage) {
    edit(stage);
    stage.press("Tags");
    stage.steps.push(Step::Text("s"));
    stage.key(Key::KEY_DOWN);
}

fn tags_list_small(stage: &mut Stage) {
    tagged_small(stage);
    let many = ["ui-chat", "ui-mail", "ui-room", "ui-work"];
    stage.sort(12, TodoPriority::Low, &many);
    stage.press(EDIT);
    stage.press(TITLE);
    stage.key(Key::KEY_TAB);
    stage.steps.push(Step::Text("u"));
}

fn tagged_small(stage: &mut Stage) {
    tagged(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn tags_small(stage: &mut Stage) {
    edit(stage);
    stage.steps.push(Step::Resize(640, 360));
    stage
        .steps
        .extend([Step::Hover(TITLE, ""), Step::Wheel(-2.0)]);
}

fn filter_small(stage: &mut Stage) {
    tagged_small(stage);
    stage.press("Filter");
}

/// A to-do with a Markdown text, references and files.
fn text(stage: &mut Stage) {
    stage.install_tickets();
    tagged(stage);
    let text = "A **fast click** on a button does nothing. It is the same as in to-do #9.\n\n\
                ![before.png](attachment:before.png)\n\n\
                ## Steps\n\n- [x] Use a slow frame\n- [ ] Click `Save` two times\n\n\
                The details are in [notes.md](attachment:notes.md).";
    let form = TodoForm {
        fields: TodoFields {
            description: Some(text.into()),
            ..TodoFields::default()
        },
        attach: vec![
            bytes("before.png", app_window()),
            bytes("notes.md", b"# Notes\n\nThe frame has 200 ms.\n".to_vec()),
        ],
        ..TodoForm::default()
    };
    let target = TodoTarget::Todo(TodoId::new(7).unwrap());
    let saved = stage.floor.save_todo(target, form);
    saved.recv().unwrap().unwrap();
}

fn text_end(stage: &mut Stage) {
    text(stage);
    stage.hover(TEXT, "");
    stage.steps.push(Step::Wheel(-30.0));
}

fn text_small(stage: &mut Stage) {
    text(stage);
    stage.steps.push(Step::Resize(640, 360));
}

/// What happened to a to-do from its ticket to the approval.
fn history(stage: &mut Stage) {
    text(stage);
    let source = TicketSource::user();
    let title = "A click does nothing";
    stage.ticket(-250, title, "", Vec::new(), source);
    let form = MailForm {
        body: "Only on Windows, or on Linux too?".into(),
        ..MailForm::default()
    };
    let subject = "Which systems?";
    let mail = stage.floor.mail(2, None, subject, form, NOON - 40 * MINUTE);
    let agent = |id, name: &str| MailAuthor::Agent {
        id: agent_id(id),
        name: name.into(),
    };
    let (ada, bob) = (agent(1, "Ada"), agent(2, "Bob"));
    let file = |name: &str, id| Attachment {
        name: name.into(),
        file: FileId::new(id).unwrap(),
    };
    let status = |from, to| StatusChanged { from, to };
    use TodoEventKind::*;
    use TodoStatus::{Completed, InProgress, Pending};
    let morning = -4 * 60;
    let events = [
        (morning, &ada, Created),
        (
            morning,
            &ada,
            TicketLinked {
                ticket: TicketId::new(1).unwrap(),
            },
        ),
        (
            morning + 1,
            &MailAuthor::User,
            PriorityChanged {
                from: TodoPriority::Normal,
                to: TodoPriority::Urgent,
            },
        ),
        (
            morning + 5,
            &ada,
            AssignmentChanged {
                from: None,
                to: Some(TodoAssignee {
                    id: agent_id(2),
                    name: "Bob".into(),
                }),
            },
        ),
        (-60, &bob, status(Pending, InProgress)),
        (-60, &bob, WorkStarted),
        (
            -45,
            &bob,
            FileAttached {
                attachment: file("before.png", 1),
            },
        ),
        (
            -44,
            &bob,
            FileDetached {
                attachment: file("screenshot-of-the-old-window.png", 99),
            },
        ),
        (
            -40,
            &bob,
            MailSent {
                mail,
                subject: subject.into(),
            },
        ),
        (-20, &bob, WorkSubmitted),
        (-12, &ada, WorkSentBack),
        (-8, &bob, WorkSubmitted),
        (-2, &MailAuthor::User, status(InProgress, Completed)),
        (-2, &MailAuthor::User, WorkApproved),
    ];
    let events = events.map(|(minutes, author, kind)| TodoEvent {
        at: NOON + minutes * MINUTE,
        author: author.clone(),
        kind,
    });
    stage.floor.change(|view| {
        let todo = TodoId::new(7).unwrap();
        Arc::make_mut(&mut view.todos).record_events(todo, events);
    });
    stage.press("History");
}

fn history_top(stage: &mut Stage) {
    history(stage);
    stage.hover("To-do history", "");
    stage.steps.push(Step::Wheel(30.0));
}

fn history_small(stage: &mut Stage) {
    history(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn history_empty(stage: &mut Stage) {
    tagged(stage);
    stage.press("History");
}

fn edit_text(stage: &mut Stage) {
    text(stage);
    stage.press(EDIT);
    stage.scroll(TITLE, "Description", "");
    stage.press("Description");
}

fn edit_preview(stage: &mut Stage) {
    edit_text(stage);
    stage.press("Preview");
}

fn edit_small(stage: &mut Stage) {
    edit_text(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn edit_small_end(stage: &mut Stage) {
    edit_small(stage);
    stage
        .steps
        .extend([Step::Hover("Priority", "High"), Step::Wheel(-30.0)]);
}

/// The printer with a file of a to-do.
fn used_in(stage: &mut Stage) {
    text(stage);
    stage.choose("Attachment", "notes.md");
}

const ADA: &[Stand] = &[lounge(1)];
const ADA_BOB: &[Stand] = &[lounge(1), lounge(2)];
const TEAM: &[Stand] = &[lounge(1), lounge(2), rest(3)];

pub const WHITEBOARD_SCENES: &[Scene] = themes! {
    "whiteboard", plan, TEAM;
    "whiteboard-delete", delete, TEAM;
    "whiteboard-delete-confirm-hover", delete_confirm_hover, ADA;
    "whiteboard-delete-hover", delete_hover, ADA;
    "whiteboard-empty", empty, &[];
    "whiteboard-filter", filter, ADA_BOB;
    "whiteboard-refused", refused, ADA_BOB;
    "whiteboard-scroll", scroll, ADA;
    "whiteboard-subtask", subtask, TEAM;
    "whiteboard-unsaved", unsaved, ADA_BOB;
};

/// The scenes of the tags, the text and the files. They are new in version 2.
pub const TAG_SCENES: &[Scene] = themes! {
    "v2-whiteboard-recording", recording, TEAM;
    "v2-whiteboard-small-recording", small_recording, TEAM;
    "v2-whiteboard-tags", tagged, TEAM;
    "v2-whiteboard-filter-open", filter_open, TEAM;
    "v2-whiteboard-filter-many", filter_many, TEAM;
    "v2-whiteboard-assignee", assignee, TEAM;
    "v2-whiteboard-text", text, TEAM;
    "v2-whiteboard-text-end", text_end, TEAM;
    "v2-whiteboard-small-text", text_small, TEAM;
    "v2-whiteboard-history", history, TEAM;
    "v2-whiteboard-history-top", history_top, TEAM;
    "v2-whiteboard-history-empty", history_empty, TEAM;
    "v2-whiteboard-small-history", history_small, TEAM;
    "v2-whiteboard-edit", edit_text, TEAM;
    "v2-whiteboard-edit-preview", edit_preview, TEAM;
    "v2-whiteboard-small-edit", edit_small, TEAM;
    "v2-whiteboard-small-edit-end", edit_small_end, TEAM;
    "v2-whiteboard-file", used_in, TEAM;
    "v2-whiteboard-tags-grow", tags_grow, TEAM;
    "v2-whiteboard-tags-list", tags_list, TEAM;
    "v2-whiteboard-small-tags-list", tags_list_small, TEAM;
    "v2-whiteboard-tags-scroll", tags_scroll, TEAM;
    "v2-whiteboard-small", tagged_small, TEAM;
    "v2-whiteboard-small-tags", tags_small, TEAM;
    "v2-whiteboard-small-filter", filter_small, TEAM;
};
