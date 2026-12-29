//! The references in the texts, with their cards and the way back. They are new in version 2.

use office_core::ids::TodoId;
use office_core::job::JobState;
use office_core::todo::{TodoChange, TodoFields, TodoPriority, TodoStatus};
use serde_json::json;

use crate::common::{assistant, user};
use crate::computer::themes;
use crate::mails::{mails, minute, with};
use crate::rack::Job;
use crate::scenes::{MEMO, Scene, Stage, Step, scene};
use crate::tickets::{ADA, TEAM, bytes};

const REFERENCE: &str = "Reference";
/// The to-do "Use them on the page".
const PAGE: &str = "Todo #23";
const TESTS: &str = "Job #2";
const REPORT: &str = "The colors of ticket #10 are nearly done. To-do #22 is ready, and #23 is in progress. \
                      I cannot start #24 yet, because the page still changes.\n\n\
                      - The tests run in job #2, and job #1 failed\n\
                      - The pictures are in the files #6-#7\n\
                      - The question about the format is in mail #5\n\n\
                      The accent color is `#23`, and to-do #99 does not exist.";

/// Ada has two jobs, and to-do #24 is blocked.
fn entries(stage: &mut Stage) {
    mails(stage);
    let change = |id: u32, status, tags: &[&str]| {
        let fields = TodoFields {
            status: Some(status),
            priority: Some(TodoPriority::High),
            tags: Some(tags.iter().map(|&tag| tag.into()).collect()),
            ..TodoFields::default()
        };
        let id = TodoId::new(id).unwrap();
        stage
            .floor
            .change_todos(TodoChange::Update { id, fields })
            .unwrap();
    };
    change(23, TodoStatus::InProgress, &["colors", "ui", "sprint001"]);
    change(24, TodoStatus::Blocked, &["colors"]);
    let jobs = [
        (1, JobState::Exited, 74_000, Some(101), "--lib"),
        (2, JobState::Running, 38_000, None, "--workspace"),
    ];
    for (id, state, ms, exit_code, part) in jobs {
        let job = Job {
            id,
            state,
            at: 0,
            ms,
            exit_code,
            argv: &["cargo", "test", part],
        };
        stage.work(ADA, &job);
    }
    stage.floor.set_output(ADA, 2, "running 167 tests\n", false);
}

fn mail(stage: &mut Stage) {
    entries(stage);
    let files = vec![
        bytes("dark.md", vec![b'.'; 2400]),
        bytes("light.md", vec![b'.'; 2100]),
    ];
    let body = with(REPORT, files);
    stage
        .floor
        .mail(ADA, None, "Report: The dark colors", body, minute(-1));
    stage.open_mail();
}

fn mail_todo(stage: &mut Stage) {
    mail(stage);
    stage.hover(REFERENCE, PAGE);
}

fn mail_file(stage: &mut Stage) {
    mail(stage);
    stage.scroll("Messages", REFERENCE, "File #6");
    stage.hover(REFERENCE, "File #6");
}

fn mail_job(stage: &mut Stage) {
    mail(stage);
    stage.scroll("Messages", REFERENCE, TESTS);
    stage.hover(REFERENCE, TESTS);
}

fn mail_small(stage: &mut Stage) {
    mail(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn mail_board(stage: &mut Stage) {
    mail(stage);
    stage.choose(REFERENCE, PAGE);
}

fn talk(stage: &mut Stage) {
    entries(stage);
    let memo = json!({
        "type": "peer_in", "message": 1, "sender": "Bob", "recipient": "Ada", "state": "done",
        "text": MEMO.replace("#1", "#22"),
    });
    let records = vec![
        user("How far is ticket #10? Did job #1 pass?"),
        memo,
        assistant(
            "To-do #22 is ready, and Cleo works on #23. Job #1 failed, so I started job #2 again.\n\n\
             I wrote more about it in mail #5.",
        ),
    ];
    stage.talk(ADA, records);
}

fn bubble(stage: &mut Stage) {
    talk(stage);
    stage.open(80.0, 185.0);
    stage.hover(REFERENCE, PAGE);
}

fn chat(stage: &mut Stage) {
    talk(stage);
    stage.open_desk(1);
}

fn chat_job(stage: &mut Stage) {
    chat(stage);
    stage.hover(REFERENCE, TESTS);
}

fn chat_rack(stage: &mut Stage) {
    chat(stage);
    stage.choose(REFERENCE, TESTS);
}

fn chat_rack_small(stage: &mut Stage) {
    chat_rack(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn chat_selected(stage: &mut Stage) {
    chat(stage);
    stage.mark((100.0, 360.0), (230.0, 381.0));
}

fn bubble_selected(stage: &mut Stage) {
    talk(stage);
    stage.open(80.0, 185.0);
    stage.mark((110.0, 362.0), (285.0, 383.0));
}

fn mail_selected(stage: &mut Stage) {
    mail(stage);
    stage.mark((700.0, 324.0), (840.0, 366.0));
}

pub const REFERENCE_SCENES: &[Scene] = themes! {
    "v2-refs-mail", mail, TEAM;
    "v2-refs-mail-todo", mail_todo, TEAM;
    "v2-refs-mail-file", mail_file, TEAM;
    "v2-refs-mail-job", mail_job, TEAM;
    "v2-refs-mail-small", mail_small, TEAM;
    "v2-refs-mail-board", mail_board, TEAM;
    "v2-refs-bubble", bubble, TEAM;
    "v2-refs-chat", chat, TEAM;
    "v2-select-chat", chat_selected, TEAM;
    "v2-select-bubble", bubble_selected, TEAM;
    "v2-select-mail", mail_selected, TEAM;
    "v2-refs-chat-job", chat_job, TEAM;
    "v2-refs-chat-rack", chat_rack, TEAM;
    "v2-refs-chat-rack-small", chat_rack_small, TEAM;
};
