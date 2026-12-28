//! The references in the texts: the chip, its card, and the way to the entry and back.

use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::canvas::{Point, Rect};
use office_app::ui::refs::REFERENCE;
use office_core::api::{Command, FloorApi, MailChange};
use office_core::job::JobState;
use office_core::ticket::TicketSource;
use office_core::todo::{TodoChange, TodoFields, TodoPriority, TodoStatus};

use crate::back::{backs, page};
use crate::common::{FakeFloor, assistant, todos, user};
use crate::desktop::Desktop;
use crate::mails::{lines, text, with_file};
use crate::props::{OUTSIDE, job, start};
use crate::tickets::{form, office};

const NOON: i64 = 43_200;
const TODO: &str = "Todo #5";
const TO_MAIL: &str = "< Mail";
const TO_CHAT: &str = "< Chat";

/// To-do #5 of Bob, and to-do #6.
fn plan() -> Arc<FakeFloor> {
    let floor = office();
    let work = (5, "Write the export", TodoStatus::InProgress, None, Some(2));
    let other = (6, "Paint the wall", TodoStatus::Pending, None, None);
    floor.change(|view| view.todos = todos(&[work, other]).into());
    floor
}

fn chips(desktop: &Desktop) -> Vec<&str> {
    desktop.items(REFERENCE)
}

impl Desktop {
    fn chip(&self, label: &str) -> Rect {
        self.control(REFERENCE, label).expect(label)
    }

    fn has_window_of(&self, name: &str, back: &str) -> bool {
        (page(self), backs(self)) == (name, vec![back])
    }
}

#[test]
fn a_mail_goes_to_each_entry_and_back() {
    let floor = plan();
    floor
        .save(None, form("Export", ""), TicketSource::user())
        .unwrap();
    let first = with_file("The file.", "names.csv");
    let old = floor.mail(2, None, "Names", first, NOON - 60);
    floor
        .execute(Command::Mail(MailChange::Read { mail: old }))
        .unwrap();
    let body = "Done: to-do #5, ticket #1, mail #1, file #1 and job #3. Not #77.";
    floor.mail(1, None, "Links", text(body), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let now = desktop.now;
    start(&floor, now, &job(1, 3, JobState::Exited, 400, "true 3"));
    // The other agent has a job with the same number.
    start(&floor, now, &job(2, 3, JobState::Exited, 300, "true 4"));

    desktop.open_mail();
    let labels = [TODO, "Ticket #1", "Mail #1", "File #1", "Job #3"];
    assert_eq!(chips(&desktop), labels);
    desktop.sees(&["Not #77."]);
    for (label, window) in
        labels
            .into_iter()
            .zip(["whiteboard", "tickets", "mail", "printer", "rack"])
    {
        desktop.press(REFERENCE, label);
        assert!(desktop.has_window_of(window, TO_MAIL), "{label}");
        if window == "rack" {
            desktop.sees(&["true 3"]);
        }
        desktop.press(TO_MAIL, "");
        assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));
        assert_eq!(chips(&desktop), labels);
    }
    desktop.press(REFERENCE, TODO);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "mail");
    desktop.press(REFERENCE, TODO);
    desktop.click_at(OUTSIDE);
    assert_eq!(page(&desktop), "room");
}

#[test]
fn the_card_has_the_facts_of_the_entry() {
    let floor = plan();
    let id = office_core::ids::TodoId::new(5).unwrap();
    let fields = TodoFields {
        priority: Some(TodoPriority::High),
        tags: Some(vec!["export".into(), "sprint001".into()]),
        ..TodoFields::default()
    };
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
    floor.mail(1, None, "Links", text("See #5 and #6."), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.point(OUTSIDE);
    assert!(!desktop.shows("Write the export"));
    let chip = desktop.chip(TODO);
    desktop.point(chip.center());
    desktop.sees(&[
        "Todo #5 Write the export",
        TodoStatus::InProgress.label(),
        TodoPriority::High.label(),
        "Bob",
        "export",
        "sprint001",
    ]);
    // The card is live, and it goes away with the entry.
    let fields = TodoFields {
        status: Some(TodoStatus::Completed),
        ..TodoFields::default()
    };
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
    desktop.frame();
    desktop.sees(&[TodoStatus::Completed.label()]);
    let recursive = false;
    floor
        .change_todos(TodoChange::Delete { id, recursive })
        .unwrap();
    desktop.frame();
    assert_eq!(chips(&desktop), ["Todo #6"]);
    assert!(!desktop.shows("Write the export"));
    desktop.sees(&["See #5 and"]);
}

#[test]
fn a_long_command_leaves_space_for_the_facts() {
    let floor = plan();
    floor.mail(1, None, "Links", text("See job #3."), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let now = desktop.now;
    let command = "\u{e9}cho ".repeat(200);
    let long = job(1, 3, JobState::Exited, 400, command.trim());
    start(&floor, now, &long);
    desktop.open_mail();
    let chip = desktop.chip("Job #3");
    desktop.point(chip.center());
    desktop.sees(&["Job #3 \u{e9}cho", "done 1.5s"]);
}

#[test]
fn the_text_of_the_user_has_no_jobs() {
    let floor = plan();
    let mail = floor.mail(1, None, "Which?", text("The job #3."), NOON);
    floor
        .answer(mail, text("Stop job #3 of to-do #5."), NOON + 1)
        .unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let now = desktop.now;
    start(&floor, now, &job(1, 3, JobState::Running, 400, "sleep 9"));
    desktop.open_mail();
    // The latest message is at the top.
    assert_eq!(chips(&desktop), [TODO, "Job #3"]);
}

#[test]
fn a_ticket_links_its_text() {
    let floor = plan();
    floor
        .save(None, form("Export", "As in #5."), TicketSource::user())
        .unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("Ticket", "Export");
    desktop.press(REFERENCE, TODO);
    assert!(desktop.has_window_of("whiteboard", "< Ticket #1"));
}

#[test]
fn the_chat_goes_to_a_job_and_back_to_the_same_place() {
    let floor = plan();
    let long = lines(80);
    let records = [
        user("Look at job #3"),
        assistant("I started job #3 for to-do #5."),
        assistant(&long),
    ];
    floor.set_transcript(1, &records);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let now = desktop.now;
    start(&floor, now, &job(1, 3, JobState::Running, 400, "sleep 9"));
    start(&floor, now, &job(1, 4, JobState::Running, 300, "sleep 8"));
    desktop.open_desk(1);
    let (width, height) = desktop.size;
    let middle = Point::new(width as f32 / 2.0, height as f32 / 2.0);
    for _ in 0..60 {
        desktop.wheel(middle, 3.0);
    }
    let before = desktop.chip("Job #3");
    desktop.go(REFERENCE, "Job #3");
    assert!(desktop.has_window_of("rack", TO_CHAT));
    desktop.sees(&["sleep 9"]);
    desktop.go(TO_CHAT, "");
    assert_eq!(page(&desktop), "chat");
    assert_eq!(desktop.chip("Job #3"), before);

    desktop.go(REFERENCE, TODO);
    assert!(desktop.has_window_of("whiteboard", TO_CHAT));
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "chat");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "room");
}

#[test]
fn the_bubble_goes_to_the_entry_and_back_to_the_chat() {
    let floor = plan();
    floor.set_transcript(1, &[assistant("To-do #5 is next.")]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.click_worker(1);
    assert!(desktop.app.bubble().is_some());
    desktop.go(REFERENCE, TODO);
    assert!(desktop.app.bubble().is_none());
    assert!(desktop.has_window_of("whiteboard", TO_CHAT));
    desktop.go(TO_CHAT, "");
    assert_eq!(page(&desktop), "chat");
    assert_eq!(chips(&desktop), [TODO]);
}
