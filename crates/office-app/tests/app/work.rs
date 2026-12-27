//! The work of an agent: its page of the computer, and the ways to it.
use std::sync::Arc;

use office_app::assets::Sheet;
use office_app::input::Key;
use office_app::ui::canvas::{Draw, Picture, Point, Rect};
use office_app::ui::prop::Page;
use office_core::api::FloorApi;
use office_core::event::Activity;
use office_core::ids::TodoId;
use office_core::mail::{MailAuthor, MailForm, Topic};
use office_core::todo::TodoStatus::{Completed, InProgress, Pending};
use office_core::todo::{TodoChange, TodoFields};
use office_core::work::{
    ChangeEntry, ChangeKind, ChangePart, Changes, FileChange, FileLines, FileMode, LineCount,
    LinePlace, LineSide, WorkNotice, WorkRecord, WorkSource, WorkState,
};
use office_sim::map::PropKind;

use crate::common::{COMMIT, FakeFloor, agent_id, todos};
use crate::desktop::{Desktop, PROJECT, floor};
use crate::props::OUTSIDE;

const NOON: i64 = 43_200;
const WORK: &str = "Work";
const SHOW: &str = "Show work";
const LINE: &str = "Line";
const FILE: &str = "Changed file";
const LIST: &str = "To-dos";
const COMMENT: &str = "Comment";
const ADD: &str = "Add comment";
const ASK_BACK: &str = "Send back...";
const SEND_BACK: &str = "Send back";
const APPROVE: &str = "Approve";
const QUESTION: &str = "Approve without the new comments?";
const TITLE: &str = "#4 Draw the clock";
const APP: &str = "src/app.rs";
const CLOCK: &str = "src/ui/clock.rs";
const TODO: &str = "To-do";
const DIFF: &str = "@@ -1,3 +1,4 @@ impl App
 fn draw() {
-    old();
+    new();
+    more();
 }
";

fn todo(id: u32) -> TodoId {
    TodoId::new(id).unwrap()
}

fn source() -> WorkSource {
    WorkSource::Todo(todo(4))
}

fn file(kind: ChangeKind, path: &str, added: u32, removed: u32) -> FileChange {
    FileChange {
        path: path.into(),
        old_path: None,
        kind,
        lines: Some(LineCount { added, removed }),
    }
}

fn entry(part: ChangePart, title: &str, files: Vec<FileChange>) -> ChangeEntry {
    ChangeEntry {
        part,
        title: title.into(),
        at: NOON - 600,
        files,
    }
}

fn commit() -> ChangePart {
    ChangePart::Commit(COMMIT.into())
}

fn set_diff(floor: &FakeFloor, source: WorkSource, file: &str, diff: &str) {
    let lines = FileLines::from_diff(diff.as_bytes());
    floor.set_lines(source, file, FileMode::Changes, lines);
}

fn set_files(floor: &FakeFloor) {
    let files = vec![
        file(ChangeKind::Modified, APP, 2, 1),
        file(ChangeKind::Added, CLOCK, 1, 0),
    ];
    let entries = vec![entry(commit(), "Draw the hands", files)];
    floor.set_changes(source(), Ok(Changes { entries }));
    set_diff(floor, source(), APP, DIFF);
    set_diff(floor, source(), CLOCK, "@@ -0,0 +1 @@\n+hands();\n");
}

/// Ada works on #4 in a separate copy, and on nothing else yet.
fn office() -> Arc<FakeFloor> {
    let floor = floor(1, PROJECT, &["Ada", "Bob"]);
    let list = todos(&[
        (1, "Buy a clock", Completed, None, Some(1)),
        (2, "Show the date", Pending, None, Some(1)),
        (4, "Draw the clock", InProgress, None, Some(1)),
        (5, "Pick the color", Pending, Some(4), None),
        (6, "Paint the wall", Pending, None, Some(2)),
    ]);
    floor.change(|view| view.todos = list.into());
    floor.edit_work(4, |_| {});
    set_files(&floor);
    floor
}

pub fn ready() -> Arc<FakeFloor> {
    let floor = office();
    floor.submit(4);
    floor
}

pub fn work(floor: &FakeFloor, id: u32) -> WorkRecord {
    let view = floor.view();
    let todo = view.todos.get(todo(id)).unwrap();
    todo.record.work.clone().expect("the to-do has work")
}

fn desktop(floor: &Arc<FakeFloor>) -> Desktop {
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open_work();
    desktop
}

fn comment(floor: &FakeFloor, side: LineSide, line: u32, line_text: &str, text: &str) {
    let place = LinePlace {
        file: APP.into(),
        side,
        line,
        line_text: line_text.into(),
        commit: Some(COMMIT.into()),
    };
    floor.edit_work(4, |work| {
        work.add_comment(MailAuthor::User, NOON, place, text.into())
            .unwrap();
    });
}

impl Desktop {
    pub fn open_work(&mut self) {
        self.key(Key::KEY_ONE);
        self.press(WORK, "");
        self.point(OUTSIDE);
    }

    fn y(&self, text: &str) -> f32 {
        let place = self.find(text);
        place
            .unwrap_or_else(|| panic!("no {text}:\n{}", self.text()))
            .y
    }

    fn stamps(&self) -> usize {
        let commands = self.app.ui.canvas.commands.iter();
        commands.filter(|it| matches!(it, Draw::Stamp(_))).count()
    }

    fn shows_folder(&self) -> bool {
        let mut commands = self.app.ui.canvas.commands.iter();
        commands.any(|command| {
            matches!(command, Draw::Image { picture: Picture::Sheet(it), .. }
                if *it == Sheet::SmallFolder)
        })
    }

    fn stamp_scale(&self) -> f32 {
        let mut commands = self.app.ui.canvas.commands.iter();
        let scale = commands.find_map(|it| match it {
            Draw::Stamp(stamp) => Some(stamp.scale),
            _ => None,
        });
        scale.expect("the work has a stamp")
    }

    fn in_front(&self, prop: &PropKind) -> bool {
        self.app.computer().is_none()
            && self.app.prop().is_some_and(|open| match open.page() {
                Page::Whiteboard => *prop == PropKind::Whiteboard,
                Page::CoffeeTable => *prop == PropKind::CoffeeTable,
                _ => false,
            })
    }

    /// Open another window. It takes no input in its first frame.
    pub fn go(&mut self, name: &str, item: &str) {
        self.press(name, item);
        self.frame();
    }

    fn write_comment(&mut self, line: &str, text: &str) {
        self.press(LINE, line);
        self.write(text);
    }
}

#[test]
fn the_page_shows_the_todos_the_files_and_the_lines() {
    let floor = office();
    let mut desktop = desktop(&floor);
    desktop.sees(&[
        TITLE,
        "todo-4-draw-the-clock",
        "+3",
        "-1",
        "In progress",
        "#2 Show the date",
        "Pending",
        "Draw the hands",
        "app.rs  src/",
        "+2",
        "clock.rs  src/ui/",
        "@@ -1,3 +1,4 @@ impl App",
        "new();",
    ]);
    for hidden in ["Buy a clock", "Paint the wall"] {
        assert!(!desktop.shows(hidden), "{hidden}");
    }
    // The buttons are only for work that is ready.
    assert!(!desktop.offers(APPROVE) && !desktop.offers(ASK_BACK) && !desktop.offers(LINE));

    // The files with the mouse and with the keys.
    desktop.press(FILE, CLOCK);
    desktop.sees(&["hands();"]);
    desktop.key(Key::KEY_UP);
    desktop.sees(&["more();"]);
    desktop.key(Key::KEY_UP);
    desktop.sees(&["more();"]);
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["hands();"]);

    let text = FileLines::from_file(b"one\r\n\ttwo\n");
    floor.set_lines(source(), CLOCK, FileMode::File, text);
    desktop.press("File", "");
    desktop.sees(&["one", "2      two"]);
    assert!(!desktop.shows("hands();"));
    desktop.press("Changes", "");
    floor.set_lines(source(), APP, FileMode::Changes, FileLines::Binary);
    desktop.press(FILE, APP);
    desktop.sees(&["Binary file"]);
}

#[test]
fn a_todo_without_a_copy_shows_the_changes_of_the_project() {
    let floor = office();
    let entries = vec![entry(
        ChangePart::Open,
        "",
        vec![file(ChangeKind::Modified, "notes.md", 1, 0)],
    )];
    floor.set_changes(WorkSource::Project, Ok(Changes { entries }));
    set_diff(
        &floor,
        WorkSource::Project,
        "notes.md",
        "@@ -0,0 +1 @@\n+A note\n",
    );
    let mut desktop = desktop(&floor);
    desktop.press(LIST, "Show the date");
    desktop.sees(&["Today, 11:50", "notes.md", "A note", "+1"]);
    assert!(!desktop.shows("todo-4") && !desktop.offers(APPROVE) && !desktop.offers(LINE));

    // Bob has only a to-do that nobody started, and then none.
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_TWO);
    desktop.press(WORK, "");
    desktop.sees(&["#6 Paint the wall", "A note"]);
    let error = "The project folder is not in a Git repository.";
    floor.set_changes(WorkSource::Project, Err(error.into()));
    desktop.wait(2.1);
    desktop.sees(&[error]);
    floor.set_changes(WorkSource::Project, Ok(Changes::default()));
    desktop.wait(2.1);
    desktop.sees(&["No changes."]);
}

#[test]
fn a_click_on_a_line_adds_a_comment() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.press(LINE, "new 2");
    assert!(desktop.offers(COMMENT));
    // An empty box moves with a click, and Escape closes it.
    desktop.press(LINE, "old 2");
    assert_eq!(desktop.items(COMMENT).len(), 1);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.offers(COMMENT) && desktop.app.computer().is_some());

    desktop.write_comment("new 2", "Name it");
    desktop.press(LINE, "old 2");
    desktop.sees(&["Name it"]);
    // The text stays when the window closes.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_none());
    desktop.open_work();
    desktop.sees(&["Name it"]);
    assert!(desktop.y("new();") < desktop.y("Name it"));
    assert!(desktop.y("Name it") < desktop.y("more();"));
    assert!(work(&floor, 4).comments.is_empty());

    // An error keeps the text too.
    floor.fail_next("The disk is full.");
    desktop.press(ADD, "");
    desktop.sees(&["The disk is full.", "Name it"]);
    desktop.press(ADD, "");
    assert!(!desktop.offers(COMMENT) && !desktop.shows("The disk is full."));
    desktop.sees(&["You  12:00", "Name it"]);
    let saved = work(&floor, 4);
    let place = &saved.comments[0].place;
    assert_eq!((place.side, place.line), (LineSide::New, 2));
    assert_eq!(place.line_text, "    new();");
    assert_eq!(
        (place.file.as_str(), place.commit.as_deref()),
        (APP, Some(COMMIT))
    );

    desktop.press("Edit", "");
    desktop.write(" well");
    desktop.press("Save", "");
    assert_eq!(work(&floor, 4).comments[0].text, "Name it well");
    desktop.press("Edit", "");
    desktop.write("!");
    desktop.press("Cancel", "");
    desktop.sees(&["Name it well"]);
    desktop.press("Delete", "");
    assert!(work(&floor, 4).comments.is_empty());
    assert!(!desktop.shows("Name it well"));
}

#[test]
fn the_buttons_wait_for_the_answer() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.write_comment("new 2", "Name it");
    floor.hold_works();
    desktop.press(ADD, "");
    desktop.write("x");
    assert!(desktop.shows("Name it") && !desktop.shows("Name itx"));
    for name in [COMMENT, ADD, "Cancel", APPROVE, ASK_BACK, LINE] {
        assert!(!desktop.offers(name), "{name}");
    }
    floor.finish_work(None);
    desktop.frame();
    assert!(!desktop.offers(COMMENT));
    assert_eq!(work(&floor, 4).comments[0].text, "Name it");
}

#[test]
fn the_user_sends_the_work_back() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.press(ASK_BACK, "");
    // There is nothing to send.
    desktop.press(SEND_BACK, "");
    assert_eq!(work(&floor, 4).state, WorkState::ReadyForReview);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.offers(SEND_BACK));

    desktop.press(ASK_BACK, "");
    desktop.write("Too small.");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_none());
    desktop.open_work();
    desktop.sees(&["Too small."]);
    floor.fail_next("No.");
    desktop.press(SEND_BACK, "");
    desktop.sees(&["No.", "Too small."]);
    desktop.press(SEND_BACK, "");
    let sent = work(&floor, 4);
    assert_eq!(sent.state, WorkState::InProgress);
    let text = match sent.notice {
        Some(WorkNotice::Returned { text, .. }) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(text, "Too small.");
    assert!(!desktop.offers(APPROVE) && !desktop.offers(ASK_BACK));
    desktop.sees(&["In progress", "more();"]);

    // Comments need no more text.
    floor.submit(4);
    comment(&floor, LineSide::New, 2, "    new();", "Name it");
    desktop.frame();
    desktop.press(ASK_BACK, "");
    desktop.press(SEND_BACK, "");
    let sent = work(&floor, 4);
    assert!(sent.comments[0].sent);
    // A sent comment cannot change.
    desktop.sees(&["Name it"]);
    assert!(!desktop.offers("Edit") && !desktop.offers("Delete"));
    floor.reply_comment(1, 4, 1, "Done.", NOON + 60);
    desktop.frame();
    desktop.sees(&["Ada  12:01", "Done."]);
    assert!(desktop.y("Name it") < desktop.y("Done."));
}

#[test]
fn an_approval_asks_if_there_are_new_comments() {
    let floor = ready();
    comment(&floor, LineSide::Old, 2, "    old();", "Why?");
    let mut desktop = desktop(&floor);
    desktop.press(APPROVE, "");
    desktop.sees(&[QUESTION]);
    desktop.press("Cancel", "");
    assert!(!desktop.shows(QUESTION));
    desktop.press(APPROVE, "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.shows(QUESTION) && desktop.app.computer().is_some());
    assert_eq!(work(&floor, 4).state, WorkState::ReadyForReview);

    desktop.press(APPROVE, "");
    floor.fail_next("The project has other changes in src/app.rs.");
    desktop.press(APPROVE, "");
    desktop.sees(&["The project has other changes in src/app.rs."]);
    assert_eq!(desktop.stamps(), 0);
    desktop.press(APPROVE, "");
    desktop.press(APPROVE, "");
    assert_eq!(work(&floor, 4).state, WorkState::Approved);
    assert_eq!(desktop.stamps(), 1);
    assert!(!desktop.offers(APPROVE) && !desktop.offers(ASK_BACK) && !desktop.offers(LINE));
    // It is not in the list, but its changes stay.
    desktop.sees(&[TITLE, "#2 Show the date", "more();"]);
    assert_eq!(desktop.items(LIST), ["Show the date"]);

    desktop.press(LIST, "Show the date");
    assert_eq!(desktop.stamps(), 0);
    assert!(!desktop.shows(TITLE));
}

#[test]
fn an_approval_without_comments_does_not_ask() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.press(APPROVE, "");
    assert_eq!(work(&floor, 4).state, WorkState::Approved);
}

#[test]
fn an_employee_brings_its_work_to_the_lead() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    assert!(!desktop.shows_folder());
    let activity = Activity::SubmitWork {
        todo: todo(4),
        recipient: Some(agent_id(2)),
    };
    floor.event(1, activity);
    desktop.frame();
    assert!(desktop.worker(1, 1).carries_folder());
    assert!(desktop.shows_folder());
    for _ in 0..200 {
        if !desktop.worker(1, 1).carries_folder() {
            break;
        }
        desktop.wait(0.1);
    }
    assert!(!desktop.worker(1, 1).carries_folder());
    assert!(!desktop.shows_folder());
}

#[test]
fn the_stamp_falls_one_time() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.press(APPROVE, "");
    let start = desktop.stamp_scale();
    assert!(start > 1.0);
    desktop.wait(0.1);
    let later = desktop.stamp_scale();
    assert!(1.0 < later && later < start);
    desktop.wait(1.0);
    assert_eq!(desktop.stamp_scale(), 1.0);

    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_none());
    desktop.open_work();
    desktop.sees(&[TITLE]);
    assert_eq!(desktop.stamp_scale(), 1.0);
}

#[test]
fn the_stamp_falls_only_if_the_user_looks_at_the_work() {
    let approve = |floor: &FakeFloor| {
        floor.edit_work(4, |work| work.state = WorkState::Approved);
    };
    let floor = ready();
    let mut desktop = desktop(&floor);
    // The team lead approves.
    approve(&floor);
    desktop.frame();
    assert!(desktop.stamp_scale() > 1.0);

    let floor = ready();
    let mut desktop = self::desktop(&floor);
    desktop.press("Activity", "");
    approve(&floor);
    desktop.frame();
    desktop.press(WORK, "");
    assert_eq!(desktop.stamp_scale(), 1.0);
}

#[test]
fn a_text_in_an_open_box_is_a_new_comment() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    desktop.write_comment("new 2", "Wait");
    desktop.press(APPROVE, "");
    desktop.sees(&[QUESTION]);
}

#[test]
fn a_comment_without_its_line_is_at_the_top() {
    let floor = ready();
    comment(&floor, LineSide::New, 9, "    gone();", "Remove this.");
    comment(&floor, LineSide::New, 9, "    new();", "Moved.");
    let desktop = desktop(&floor);
    desktop.sees(&["9: gone();"]);
    assert!(desktop.y("Remove this.") < desktop.y("@@ -1,3"));
    assert!(desktop.y("new();") < desktop.y("Moved."));
    assert!(desktop.y("Moved.") < desktop.y("more();"));
}

#[test]
fn the_page_reads_the_changes_again() {
    let floor = office();
    let mut desktop = desktop(&floor);
    let first = floor.change_requests();
    desktop.wait(1.5);
    assert_eq!(floor.change_requests(), first);
    let files = vec![file(ChangeKind::Added, "new.rs", 1, 0)];
    let entries = vec![entry(ChangePart::Open, "", files)];
    floor.set_changes(source(), Ok(Changes { entries }));
    set_diff(&floor, source(), "new.rs", "@@ -0,0 +1 @@\n+first\n");
    desktop.wait(1.0);
    assert_eq!(floor.change_requests(), first + 1);
    desktop.sees(&["new.rs", "first"]);
    // The same file has another text.
    set_diff(&floor, source(), "new.rs", "@@ -0,0 +1 @@\n+second\n");
    desktop.wait(2.1);
    desktop.sees(&["second"]);
    // A new state needs no wait.
    set_files(&floor);
    floor.submit(4);
    desktop.frame();
    desktop.sees(&["Ready for review", "more();"]);
    // Nothing runs while another page is open.
    desktop.press("Activity", "");
    let last = floor.change_requests();
    desktop.wait(5.0);
    assert_eq!(floor.change_requests(), last);
}

#[test]
fn the_work_moves_with_its_todo() {
    let floor = ready();
    let mut desktop = desktop(&floor);
    let fields = TodoFields {
        assigned_to: Some(Some(agent_id(2))),
        ..TodoFields::default()
    };
    let change = TodoChange::Update {
        id: todo(4),
        fields,
    };
    floor.change_todos(change).unwrap();
    desktop.frame();
    assert!(!desktop.shows(TITLE) && !desktop.offers(APPROVE));
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_TWO);
    desktop.press(WORK, "");
    desktop.sees(&[TITLE, "#6 Paint the wall"]);
    assert!(desktop.offers(APPROVE));
}

#[test]
fn a_long_file_draws_only_its_visible_lines() {
    let floor = office();
    let lines: String = (1..=100_000).map(|i| format!("+line {i}\n")).collect();
    let diff = format!("@@ -0,0 +1,100000 @@\n{lines}");
    set_diff(&floor, source(), APP, &diff);
    let mut desktop = desktop(&floor);
    desktop.sees(&["line 1"]);
    assert!(desktop.app.ui.canvas.commands.len() < 10_000);
    let start = std::time::Instant::now();
    let pane = desktop.find("line 9").unwrap().center();
    desktop.wheel(pane, -100_000.0);
    desktop.sees(&["line 100000"]);
    desktop.key(Key::KEY_PAGE_UP);
    assert!(!desktop.shows("line 100000"));
    desktop.wait(1.0);
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn the_whiteboard_shows_the_work() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    // This one has no work.
    desktop.press(TODO, "Paint the wall");
    assert!(desktop.shows(SHOW) && !desktop.offers(SHOW));
    desktop.press(TODO, "Draw the clock");
    desktop.go(SHOW, "");
    desktop.sees(&[TITLE, "more();", "< Whiteboard"]);
    desktop.go("< Whiteboard", "");
    assert!(desktop.in_front(&PropKind::Whiteboard));
    desktop.sees(&["To-do #4"]);

    // The link in the work goes back to the same place.
    desktop.go(SHOW, "");
    desktop.go(TITLE, "");
    assert!(desktop.in_front(&PropKind::Whiteboard) && !desktop.offers("< Work"));
    desktop.go(SHOW, "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.in_front(&PropKind::Whiteboard));
    // Approved work is not in the list, but this button shows it.
    floor.submit(4);
    desktop.go(SHOW, "");
    desktop.press(APPROVE, "");
    desktop.go("< Whiteboard", "");
    desktop.go(SHOW, "");
    assert_eq!(desktop.stamps(), 1);

    // Nobody has it.
    let fields = TodoFields {
        assigned_to: Some(None),
        ..TodoFields::default()
    };
    let change = TodoChange::Update {
        id: todo(4),
        fields,
    };
    floor.change_todos(change).unwrap();
    desktop.key(Key::KEY_ESCAPE);
    desktop.frame();
    assert!(desktop.in_front(&PropKind::Whiteboard) && !desktop.offers(SHOW));
}

#[test]
fn the_link_goes_to_the_whiteboard_and_back() {
    let floor = office();
    let mut desktop = desktop(&floor);
    desktop.go(TITLE, "");
    assert!(desktop.in_front(&PropKind::Whiteboard));
    desktop.sees(&["To-do #4"]);
    desktop.go("< Work", "");
    assert!(desktop.app.computer().is_some() && desktop.app.prop().is_none());
    desktop.sees(&["more();"]);
    desktop.go(TITLE, "");
    // Show work is the same place as the one before.
    desktop.go(SHOW, "");
    assert!(desktop.app.computer().is_some() && desktop.app.prop().is_none());
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_none() && desktop.app.prop().is_none());
}

#[test]
fn the_coffee_table_shows_the_work_of_the_team() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::CoffeeTable);
    desktop.sees(&[TITLE, "In progress"]);
    assert!(!desktop.shows("Paint the wall"));
    assert_eq!(desktop.items(SHOW), ["Ada"]);
    desktop.go(SHOW, "Ada");
    desktop.sees(&["more();", "< Coffee Table"]);
    // From here over the whiteboard and back to the table.
    desktop.go(TITLE, "");
    desktop.go("< Work", "");
    desktop.sees(&["more();", "< Coffee Table"]);
    desktop.go("< Coffee Table", "");
    assert!(desktop.in_front(&PropKind::CoffeeTable));

    floor.submit(4);
    desktop.frame();
    desktop.sees(&["Ready for review"]);
    desktop.go(SHOW, "Ada");
    desktop.press(APPROVE, "");
    desktop.key(Key::KEY_ESCAPE);
    desktop.sees(&[TITLE, "Approved"]);
}

#[test]
fn a_mail_about_the_work_has_a_button() {
    let floor = ready();
    crate::tickets::install_bays(&floor);
    let author = || MailAuthor::Agent {
        id: agent_id(1),
        name: "Ada".into(),
    };
    let form = MailForm {
        body: "The clock is ready.".into(),
        ..MailForm::default()
    };
    floor.change_office(|_, mails| {
        let topic = Some(Topic::Todo(todo(2)));
        let other = mails.send(
            "Date".into(),
            topic,
            form.clone(),
            Vec::new(),
            author(),
            NOON,
        );
        other.unwrap();
        let topic = Some(Topic::Todo(todo(4)));
        let new = mails.send("Clock".into(), topic, form, Vec::new(), author(), NOON + 1);
        new.unwrap();
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.go(SHOW, "");
    desktop.sees(&[TITLE, "< Mail"]);
    desktop.go("< Mail", "");
    assert!(desktop.is_mail());
    desktop.press("Mail", "Date");
    assert!(!desktop.offers(SHOW));
}

#[test]
fn the_question_before_a_deletion_names_the_work() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, "Draw the clock");
    desktop.press("Delete...", "");
    desktop.sees(&["Delete #4 and 1 subtask?", "The work of #4 is"]);
    desktop.press("Keep", "");
    desktop.press(TODO, "Paint the wall");
    desktop.press("Delete...", "");
    desktop.sees(&["Delete #6?"]);
    assert!(!desktop.shows("The work of"));
}

#[test]
fn the_page_fits_in_all_windows() {
    let floor = ready();
    comment(&floor, LineSide::New, 2, "    new();", "Name it");
    let mut desktop = desktop(&floor);
    for size in [(640, 360), (960, 512), (1920, 1080)] {
        desktop.size = size;
        desktop.point(Point::new(1.0, 1.0));
        let window = Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
        for name in [APPROVE, ASK_BACK, "Changes", "File", "Edit", TITLE] {
            let area = desktop
                .control(name, "")
                .unwrap_or_else(|| panic!("{name} {size:?}"));
            assert!(window.common(&area) == area, "{name} {size:?}");
        }
        desktop.press(APPROVE, "");
        desktop.sees(&[QUESTION]);
        desktop.key(Key::KEY_ESCAPE);
    }
}
