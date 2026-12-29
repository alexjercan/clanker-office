//! The scenes of the work of an agent: its computer, the whiteboard and the coffee table. They are new in version 2.
use std::path::PathBuf;

use office_app::input::Key;
use office_core::agent::TurnState;
use office_core::ids::{CommentId, TodoId};
use office_core::machine::Facing;

use office_core::mail::{MailAuthor, MailForm, Topic};
use office_core::todo::TodoStatus::{Completed, InProgress, Pending};
use office_core::work::{
    Approval, ChangeEntry, ChangeKind, ChangePart, Changes, FileChange, FileLines, FileMode,
    LineCount, LinePlace, LineSide, WorkSource, WorkState,
};

use crate::common::{COMMIT, agent_id, todos};
use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, Step, lounge, scene, seat};

const WORK: &str = "Work";
const LINE: &str = "Line";
const SHOW_WORK: &str = "Show work";
const ADA: u32 = 1;
const BOB: u32 = 2;
const CLEO: u32 = 3;
const DAN: u32 = 4;
const CLOCK: u32 = 4;
const SECOND: &str = "1123456789012345678901234567890123456789";
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
/// After these seconds, the room has the same picture again.
const ALL_REPEAT: f64 = 16.0;
const APP: &str = "src/app.rs";
const LOGO: &str = "assets/logo.png";
const LONG: &str = "docs/notes.md";
const DIFF: &str = "@@ -41,7 +41,11 @@ impl App
     fn draw(&mut self, frame: &mut Frame) {
         self.room.draw(frame);
-        let now = time::now();
-        self.clock.draw(frame, now);
+        let now = self.time.local();
+        let hands = Hands::at(now);
+        self.clock.draw(frame, hands);
+        if self.clock.is_hovered() {
+            self.tooltip.show(now);
+        }
         self.windows.draw(frame);
     }
 }
";
const NOTES: &str = "@@ -1,3 +1,4 @@
 # The clock
-The clock is in the room.
+The clock is on the wall of the room between the window and the whiteboard, and it shows the local time with two hands and a small dot in the middle.
+
+\t- A tab at the start
\\ No newline at end of file
";

fn file(kind: ChangeKind, path: &str, added: u32, removed: u32) -> FileChange {
    FileChange {
        path: path.into(),
        old_path: None,
        kind,
        lines: Some(LineCount { added, removed }),
    }
}

fn commit(id: &str, title: &str, at: i64, files: Vec<FileChange>) -> ChangeEntry {
    ChangeEntry {
        part: ChangePart::Commit(id.into()),
        title: title.into(),
        at,
        files,
    }
}

fn first_files() -> Vec<FileChange> {
    use ChangeKind::{Added, Modified};
    vec![
        file(Modified, APP, 6, 2),
        file(Added, "src/ui/clock.rs", 61, 0),
    ]
}

fn hands() -> ChangeEntry {
    use ChangeKind::{Added, Modified};
    let files = vec![
        file(Modified, "src/room.rs", 9, 7),
        file(Added, "tests/clock.rs", 34, 0),
    ];
    commit(COMMIT, "Draw the hands of the clock", 14 * HOUR, files)
}

fn place(side: LineSide, line: u32, text: &str) -> LinePlace {
    LinePlace {
        file: APP.into(),
        side,
        line,
        line_text: text.into(),
        commit: Some(SECOND.into()),
    }
}

const fn source() -> WorkSource {
    WorkSource::Todo(match TodoId::new(CLOCK) {
        Some(todo) => todo,
        None => unreachable!(),
    })
}

impl Stage {
    fn lines(&self, source: WorkSource, file: &str, diff: &str) {
        let lines = FileLines::from_diff(diff.as_bytes());
        self.floor.set_lines(source, file, FileMode::Changes, lines);
    }

    fn open_work(&mut self) {
        self.is_window = true;
        self.steps.push(Step::Key(Key::KEY_ONE));
        self.press(WORK);
        self.move_to(5.0, 5.0);
    }

    fn comment(&self, place: LinePlace, minutes: i64, text: &str) -> CommentId {
        let mut id = None;
        self.floor.edit_work(CLOCK, |work| {
            let at = 14 * HOUR + minutes * MINUTE;
            let new = work.add_comment(MailAuthor::User, at, place, text.into());
            id = Some(new.unwrap());
        });
        id.unwrap()
    }
}

/// The to-dos of Ada, and the work on the clock with changes that are not committed.
fn clock(stage: &mut Stage) {
    (stage.hour, stage.minute) = (14, 50);
    for (id, name) in [(ADA, "Ada"), (BOB, "Bob"), (CLEO, "Cleo"), (DAN, "Dan")] {
        stage.hire(id, name, id as u8);
        if id != ADA {
            stage.report(id, ADA);
        }
    }
    let list = todos(&[
        (1, "Release version 2", Pending, None, None),
        (CLOCK, "Draw the clock", InProgress, Some(1), Some(ADA)),
        (5, "Write the documents", InProgress, Some(1), Some(CLEO)),
        (7, "Export as CSV", InProgress, None, Some(BOB)),
        (8, "Show the date", Pending, Some(1), Some(ADA)),
        (9, "Correct a typo", Completed, None, Some(DAN)),
    ]);
    stage.floor.change(|view| view.todos = list.into());
    let open = ChangeEntry {
        part: ChangePart::Open,
        title: String::new(),
        at: 14 * HOUR + 20 * MINUTE,
        files: first_files(),
    };
    let entries = vec![open, hands()];
    stage.floor.set_changes(source(), Ok(Changes { entries }));
    stage.floor.edit_work(CLOCK, |_| {});
    stage.lines(source(), APP, DIFF);
}

fn in_progress(stage: &mut Stage) {
    clock(stage);
    stage
        .floor
        .change_agent(ADA, |agent| agent.summary.turn = TurnState::Active);
    stage.open_work();
}

/// Everything is committed, so there are only parts with a title.
fn submitted(stage: &mut Stage) {
    clock(stage);
    let last = commit(
        SECOND,
        "Show the local time",
        14 * HOUR + 20 * MINUTE,
        first_files(),
    );
    let entries = vec![last, hands()];
    stage.floor.set_changes(source(), Ok(Changes { entries }));
    stage.floor.submit(CLOCK);
}

fn ready(stage: &mut Stage) {
    submitted(stage);
    stage.open_work();
}

fn question(stage: &Stage) -> CommentId {
    let line = place(LineSide::Old, 43, "        let now = time::now();");
    stage.comment(line, 29, "Is this used in other files too?")
}

fn write_comment(stage: &mut Stage) {
    submitted(stage);
    question(stage);
    stage.open_work();
    stage.scroll(LINE, LINE, "new 44");
    stage.choose(LINE, "new 44");
    stage
        .steps
        .push(Step::Text("Name this clock_hands, like in the settings."));
    stage.move_to(5.0, 5.0);
}

fn comment_recording(stage: &mut Stage) {
    write_comment(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("And add a test"));
}

fn answer(stage: &mut Stage) {
    submitted(stage);
    let line = place(LineSide::New, 43, "        let now = self.time.local();");
    let text = "Use the time zone of the settings, not the one of the system.";
    let comment = stage.comment(line, 31, text);
    stage.floor.edit_work(CLOCK, |work| {
        work.send_back(MailAuthor::User, String::new()).unwrap();
        work.state = WorkState::ReadyForReview;
        work.notice = None;
    });
    let text = "Done. The clock now reads the zone of the settings.";
    let at = 14 * HOUR + 46 * MINUTE;
    stage
        .floor
        .reply_comment(ADA, CLOCK, comment.get(), text, at);
}

fn answered(stage: &mut Stage) {
    answer(stage);
    stage.open_work();
}

/// The line of the first comment is gone.
fn lost_line(stage: &mut Stage) {
    answer(stage);
    let line = place(LineSide::New, 90, "        self.old_clock.draw(frame);");
    stage.comment(line, 47, "Remove this too.");
    stage.open_work();
}

fn send_back(stage: &mut Stage) {
    submitted(stage);
    question(stage);
    stage.open_work();
    stage.press("Send back...");
    for text in ["The clock is too small on a large screen.", "", "Please "] {
        stage.steps.push(Step::Text(text));
        stage.steps.push(Step::NewLine);
    }
}

fn back_recording(stage: &mut Stage) {
    send_back(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("check it with a large window"));
}

fn confirm(stage: &mut Stage) {
    submitted(stage);
    question(stage);
    stage.open_work();
    stage.press("Approve");
    stage.move_to(5.0, 5.0);
}

fn failed(stage: &mut Stage) {
    ready(stage);
    stage.steps.push(Step::Change(|stage| {
        stage.floor.fail_next(
            "The project folder is on the branch other. The work belongs to master. Change to master first.",
        );
    }));
    stage.press("Approve");
    stage.move_to(5.0, 5.0);
}

fn approve(stage: &Stage, todo: u32) {
    stage.floor.submit(todo);
    stage.floor.edit_work(todo, |work| {
        work.state = WorkState::Approved;
        work.approval = Some(Approval {
            by: MailAuthor::User,
            at: 14 * HOUR,
            authority: None,
        });
    });
}

/// The stamp starts to fall.
fn approval(stage: &mut Stage) {
    ready(stage);
    stage.press("Approve");
    stage.move_to(5.0, 5.0);
}

fn stamp_falls(stage: &mut Stage) {
    approval(stage);
    stage.steps.push(Step::Wait(0.12));
}

/// The moment after the hit.
fn stamp_hits(stage: &mut Stage) {
    approval(stage);
    stage.steps.push(Step::Wait(0.26));
}

fn approved(stage: &mut Stage) {
    approval(stage);
    stage.steps.push(Step::Wait(ALL_REPEAT));
}

fn whole_file(stage: &mut Stage) {
    in_progress(stage);
    let text = "use crate::clock::Clock;\n\nfn main() {\n    App::new().run();\n}\n".repeat(80);
    let lines = FileLines::from_file(text.as_bytes());
    stage.floor.set_lines(source(), APP, FileMode::File, lines);
    stage.press("File");
    stage.move_to(320.0, 400.0);
    stage.steps.push(Step::Wheel(-10.0));
}

/// A long line, a tab, a picture, a rename and many files.
fn many(stage: &mut Stage) {
    clock(stage);
    let mut files = vec![file(ChangeKind::Modified, LONG, 3, 1)];
    files.push(FileChange {
        lines: None,
        ..file(ChangeKind::Added, LOGO, 0, 0)
    });
    files.push(FileChange {
        old_path: Some(PathBuf::from("src/old_name.rs")),
        ..file(
            ChangeKind::Renamed,
            "src/a_very_long_new_name_of_a_file.rs",
            0,
            0,
        )
    });
    files.push(file(ChangeKind::Deleted, "src/unused.rs", 0, 240));
    for index in 0..30 {
        let path = format!("tests/pictures/case_{index}.rs");
        files.push(file(ChangeKind::Added, &path, 10 + index, 0));
    }
    let title = "Collect all the cases of the clock in one place";
    let entries = vec![commit(SECOND, title, 14 * HOUR, files)];
    stage.floor.set_changes(source(), Ok(Changes { entries }));
    stage.lines(source(), LONG, NOTES);
    stage
        .floor
        .set_lines(source(), LOGO, FileMode::Changes, FileLines::Binary);
    stage.open_work();
}

fn binary(stage: &mut Stage) {
    many(stage);
    stage.choose("Changed file", LOGO);
}

/// The open changes of the project, without a separate copy.
fn project(stage: &mut Stage) {
    clock(stage);
    let entries = vec![ChangeEntry {
        part: ChangePart::Open,
        title: String::new(),
        at: 14 * HOUR + 20 * MINUTE,
        files: first_files(),
    }];
    let project = WorkSource::Project;
    stage.floor.set_changes(project, Ok(Changes { entries }));
    stage.lines(project, APP, DIFF);
    stage.open_work();
    stage.choose("To-dos", "Show the date");
}

fn empty(stage: &mut Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.open_work();
}

fn no_git(stage: &mut Stage) {
    stage.hire(ADA, "Ada", 1);
    let error = "The project folder is not in a Git repository.";
    stage
        .floor
        .set_changes(WorkSource::Project, Err(error.into()));
    stage.open_work();
}

fn small(stage: &mut Stage) {
    write_comment(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_ready(stage: &mut Stage) {
    confirm(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn large(stage: &mut Stage) {
    write_comment(stage);
    stage.steps.push(Step::Resize(1920, 1080));
}

fn board(stage: &mut Stage) {
    clock(stage);
    stage.open_board();
    stage.choose("To-do", "Draw the clock");
}

fn small_board(stage: &mut Stage) {
    board(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_board_end(stage: &mut Stage) {
    small_board(stage);
    stage
        .steps
        .extend([Step::Hover("To-do text", ""), Step::Wheel(-20.0)]);
}

fn delete(stage: &mut Stage) {
    board(stage);
    stage.press("Delete...");
}

fn from_board(stage: &mut Stage) {
    board(stage);
    stage.press(SHOW_WORK);
}

/// The link goes to the whiteboard, and its button back to the work.
fn board_from_work(stage: &mut Stage) {
    in_progress(stage);
    stage.press("#4 Draw the clock");
}

fn team(stage: &mut Stage) {
    submitted(stage);
    stage.floor.edit_work(5, |_| {});
    stage.floor.submit(7);
    approve(stage, 9);
    stage.open_prop((832.0, 336.0));
}

fn small_team(stage: &mut Stage) {
    team(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn from_team(stage: &mut Stage) {
    team(stage);
    stage.choose(SHOW_WORK, "Ada");
}

fn mail(stage: &mut Stage) {
    submitted(stage);
    stage.install_tickets();
    let author = MailAuthor::Agent {
        id: agent_id(ADA),
        name: "Ada".into(),
    };
    let form = MailForm {
        body: "The clock has two hands now, and it shows the local time.".into(),
        ..MailForm::default()
    };
    let topic = Some(Topic::Todo(TodoId::new(CLOCK).unwrap()));
    stage.floor.change_office(|_, mails| {
        mails
            .send(
                "Draw the clock".into(),
                topic,
                form,
                Vec::new(),
                author,
                14 * HOUR,
            )
            .unwrap();
    });
    stage.open_mail();
}

const ROOM: &[Stand] = &[seat(ADA), lounge(BOB), lounge(CLEO), lounge(DAN)];
/// Bob brings his work to the desk of Ada.
const FOLDER: &[Stand] = &[
    seat(ADA),
    Stand(BOB, Pose::HandsIn(ADA), 176, 224, Facing::Left),
    lounge(CLEO),
    lounge(DAN),
];
/// The other directions.
const FOLDERS: &[Stand] = &[
    seat(ADA),
    Stand(BOB, Pose::HandsIn(ADA), 240, 400, Facing::Up),
    Stand(CLEO, Pose::HandsIn(ADA), 336, 384, Facing::Right),
    Stand(DAN, Pose::HandsIn(ADA), 432, 400, Facing::Down),
];
const ALONE: &[Stand] = &[lounge(ADA)];

pub const WORK_SCENES: &[Scene] = themes! {
    "v2-work-in-progress", in_progress, ROOM;
    "v2-work-ready", ready, ROOM;
    "v2-work-comment", write_comment, ROOM;
    "v2-work-comment-recording", comment_recording, ROOM;
    "v2-work-answered", answered, ROOM;
    "v2-work-lost-line", lost_line, ROOM;
    "v2-work-send-back", send_back, ROOM;
    "v2-work-send-back-recording", back_recording, ROOM;
    "v2-work-confirm", confirm, ROOM;
    "v2-work-failed", failed, ROOM;
    "v2-work-stamp-falls", stamp_falls, ROOM;
    "v2-work-stamp-hits", stamp_hits, ROOM;
    "v2-work-approved", approved, ROOM;
    "v2-work-file", whole_file, ROOM;
    "v2-work-many", many, ROOM;
    "v2-work-binary", binary, ROOM;
    "v2-work-project", project, ROOM;
    "v2-work-empty", empty, ALONE;
    "v2-work-no-git", no_git, ALONE;
    "v2-work-small", small, ROOM;
    "v2-work-small-confirm", small_ready, ROOM;
    "v2-work-large", large, ROOM;
    "v2-work-board", board, ROOM;
    "v2-work-board-small", small_board, ROOM;
    "v2-work-board-small-end", small_board_end, ROOM;
    "v2-work-board-delete", delete, ROOM;
    "v2-work-from-board", from_board, ROOM;
    "v2-work-to-board", board_from_work, ROOM;
    "v2-work-team", team, ROOM;
    "v2-work-team-small", small_team, ROOM;
    "v2-work-from-team", from_team, ROOM;
    "v2-work-mail", mail, ROOM;
    "v2-work-room-folder", submitted, FOLDER;
    "v2-work-room-folders", submitted, FOLDERS;
};
