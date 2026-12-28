//! The way back between the windows.

use std::sync::Arc;

use office_app::input::{Event, Key};
use office_app::ui::canvas::Draw;
use office_app::ui::prop::Page;
use office_core::agent::Desk;
use office_core::api::{Command, FileChange, FloorApi, MailChange, TicketChange};
use office_core::ids::{MailId, TicketId, TodoId};
use office_core::printer::FileData;
use office_core::ticket::{AttachmentData, NewAttachment, TicketSource};
use office_core::todo::{TodoChange, TodoFields, TodoStatus};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, agent_id, floor_id, todos};
use crate::desktop::{Desktop, FLOOR, floor};
use crate::mails::{lines, text, with_file};
use crate::props::OUTSIDE;
use crate::tickets::{add, drop_files, files, form, give, office, plan};

const NOON: i64 = 43_200;
const TICKET: &str = "Ticket";
const MAIL: &str = "Mail";
const FILE: &str = "File";
const CHIP: &str = "Attachment";
const USED_IN: &str = "Used in";
const TODO: &str = "To-do";
const CHAIN: &str = "Messages";
const TO_TICKET: &str = "< Ticket #1";
const TO_MAIL: &str = "< Mail";
const TO_PRINTER: &str = "< Printer";
const TO_WHITEBOARD: &str = "< Whiteboard";

/// Ticket #1 is planned with to-do #5, and it has a question with a file.
fn linked() -> Arc<FakeFloor> {
    linked_with("Which ones?")
}

fn linked_with(question: &str) -> Arc<FakeFloor> {
    let floor = office();
    let work = (5, "Write the export", TodoStatus::Pending, None, None);
    let other = (6, "Paint the wall", TodoStatus::Pending, None, None);
    floor.change(|view| view.todos = todos(&[work, other]).into());
    add(&floor, "Export");
    give(&floor, 1);
    plan(&floor, 1, &[5]);
    let mut question = with_file(question, "names.csv");
    question.needs_answer = true;
    floor.mail(1, Some(1), "Which names?", question, NOON);
    floor
}

pub fn page(desktop: &Desktop) -> &'static str {
    match desktop.app.prop().map(|prop| prop.page()) {
        Some(Page::Tickets) => "tickets",
        Some(Page::Mail) => "mail",
        Some(Page::Printer) => "printer",
        Some(Page::Whiteboard) => "whiteboard",
        Some(Page::ServerRack(_)) => "rack",
        Some(_) => "other",
        None if desktop.app.computer().is_some() => "chat",
        None => "room",
    }
}

/// The names of all buttons that go back.
pub fn backs(desktop: &Desktop) -> Vec<&str> {
    let names = desktop.controls().into_iter().map(|(name, _)| name);
    names.filter(|name| name.starts_with("< ")).collect()
}

/// All texts with their places, and all controls.
fn picture(desktop: &mut Desktop) -> Vec<String> {
    desktop.point(OUTSIDE);
    desktop.settle();
    let commands = desktop.app.ui.canvas.commands.iter();
    let texts = commands.filter(|command| matches!(command, Draw::Glyph { .. }));
    let texts = texts.map(|text| format!("{text:?}"));
    let controls = desktop.app.ui.controls.iter();
    let controls = controls.map(|it| format!("{} {} {:?}", it.name, it.item, it.area));
    texts.chain(controls).collect()
}

impl Desktop {
    fn mouse_back(&mut self) {
        self.app.ui.input.push(Event::Back);
        self.frame();
    }

    fn delete_mail(&mut self, floor: &FakeFloor, mail: u32) {
        let mail = MailId::new(mail).unwrap();
        let change = Command::Mail(MailChange::Delete { mail });
        floor.execute(change).unwrap();
        self.frame();
    }
}

#[test]
fn the_button_has_the_name_of_the_place_before() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    for kind in [
        PropKind::Whiteboard,
        PropKind::Printer,
        PropKind::ServerRack,
    ] {
        desktop.open(&kind);
        assert!(backs(&desktop).is_empty(), "{kind:?}");
        desktop.close();
    }
    desktop.open_printer();
    let list = desktop.control(FILE, "names.csv").unwrap();
    desktop.close();
    desktop.open_mail();
    assert!(backs(&desktop).is_empty());
    let first = desktop.control("New mail", "").unwrap();

    desktop.press(TICKET, "#1");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("tickets", vec![TO_MAIL])
    );
    // It is the first button of the row, and the others are beside it.
    let back = desktop.control(TO_MAIL, "").unwrap();
    assert_eq!((back.x, back.y), (first.x, first.y));
    assert!(back.right() < desktop.control("New ticket", "").unwrap().x);

    desktop.press("x Planned", "");
    desktop.press("Show on whiteboard", "");
    let place = (page(&desktop), backs(&desktop));
    assert_eq!(place, ("whiteboard", vec![TO_TICKET]));
    desktop.press("Show ticket", "");
    desktop.press("Needs you", "");
    desktop.press(CHIP, "names.csv");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("printer", vec![TO_TICKET])
    );
    // Only then the printer has a row for the button.
    let lower = desktop.control(FILE, "names.csv").unwrap();
    assert!(lower.y > list.y + back.height);
    desktop.press(USED_IN, "Mail from Ada");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("mail", vec![TO_PRINTER])
    );
    desktop.press(TO_PRINTER, "");
    desktop.press(TO_TICKET, "");
    desktop.press(TO_MAIL, "");
    assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));

    desktop.key(Key::KEY_ESCAPE);
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, "Write the export");
    desktop.press("Show ticket", "");
    let place = (page(&desktop), backs(&desktop));
    assert_eq!(place, ("tickets", vec![TO_WHITEBOARD]));
}

#[test]
fn back_shows_the_same_picture() {
    let floor = linked_with(&lines(30));
    for i in 0..20 {
        let subject = format!("Mail {i}");
        floor.mail(2, None, &subject, text("Text"), NOON - 60 - i);
    }
    let old = floor.mail(2, None, "Old mail", text("Text"), NOON - 90);
    let archived = true;
    let change = MailChange::Archive {
        mail: old,
        archived,
    };
    floor.execute(Command::Mail(change)).unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));

    // The filter, the list and the messages of the mail.
    desktop.open_mail();
    desktop.press("Show archived", "");
    let chain = desktop.control(CHAIN, "").unwrap();
    for _ in 0..60 {
        desktop.wheel(chain.center(), -3.0);
    }
    let row = desktop.control(MAIL, "Mail 0").unwrap();
    desktop.wheel(row.center(), -2.0);
    let mail = picture(&mut desktop);
    desktop.press(CHIP, "names.csv");
    desktop.press(TO_MAIL, "");
    assert!(picture(&mut desktop) == mail);
    desktop.sees(&["Hide archived"]);
    desktop.press("Hide archived", "");
    desktop.close();

    // The tab and the filter of the tickets.
    add(&floor, "Second");
    desktop.open_ticket("Export");
    desktop.press("Hide done", "");
    desktop.press("x Planned", "");
    let ticket = picture(&mut desktop);
    desktop.press("Show on whiteboard", "");
    desktop.press(TO_TICKET, "");
    assert!(picture(&mut desktop) == ticket);
    desktop.key(Key::KEY_ESCAPE);

    // The to-do and the filter of the whiteboard.
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, "Write the export");
    desktop.press("Hide completed", "");
    desktop.press("Edit", "");
    desktop.fill("Title", "Write the first export");
    desktop.point(OUTSIDE);
    desktop.press("Show ticket", "");
    desktop.press(TO_WHITEBOARD, "");
    desktop.sees(&["Write the first export", "Show completed"]);
    assert!(desktop.control("Save", "").is_some());
}

#[test]
fn the_printer_keeps_the_place_in_a_file() {
    let floor = office();
    let long: String = (0..200).map(|i| format!("Row {i}\n")).collect();
    for name in ["first.txt", "second.txt"] {
        let file = NewAttachment {
            name: name.into(),
            data: AttachmentData::New(FileData::Bytes(long.clone().into_bytes())),
        };
        let mut form = form(name, "Text");
        form.attach.push(file);
        floor.save(None, form, TicketSource::user()).unwrap();
    }
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_printer();
    desktop.press(FILE, "first.txt");
    desktop.settle();
    let preview = desktop.control("Preview", "").unwrap();
    for _ in 0..10 {
        desktop.wheel(preview.center(), -3.0);
    }
    let before = picture(&mut desktop);
    assert!(!desktop.shows("Row 0") && desktop.shows("Row 40"));
    desktop.press(USED_IN, "#1");
    desktop.key(Key::KEY_ESCAPE);
    assert!(picture(&mut desktop) == before);
}

#[test]
fn the_same_place_again_is_the_way_back() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(MAIL, "Which names?");
    for _ in 0..5 {
        desktop.press(TICKET, "#1");
        desktop.press("x Planned", "");
        desktop.press("Show on whiteboard", "");
        desktop.press("Show ticket", "");
        assert_eq!(backs(&desktop), [TO_MAIL]);
        desktop.press("Needs you", "");
        desktop.key(Key::KEY_ESCAPE);
        assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));
        desktop.press(CHIP, "names.csv");
        desktop.press(USED_IN, "Mail from Ada");
        assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));
    }
    // Another ticket is another place.
    add(&floor, "Second");
    desktop.press(TICKET, "#1");
    desktop.press(TICKET, "Second");
    desktop.press(TO_MAIL, "");
    assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));
}

#[test]
fn escape_answers_first_and_then_goes_back() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(TICKET, "#1");
    desktop.press("Goes to", "");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "tickets");
    desktop.press("Delete...", "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(page(&desktop) == "tickets" && !desktop.shows("Delete #1?"));
    // The question does not wait in the other window.
    desktop.press("Delete...", "");
    desktop.press(TO_MAIL, "");
    desktop.press(TICKET, "#1");
    assert!(!desktop.shows("Delete #1?"));
    desktop.press("Reply", "");
    desktop.press("Attach...", "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(page(&desktop) == "mail" && desktop.shows("Reply to Ada"));
    let expected = ["tickets", "mail", "room"];
    for next in expected {
        desktop.key(Key::KEY_ESCAPE);
        assert_eq!(page(&desktop), next);
    }
}

#[test]
fn the_back_button_of_the_mouse_goes_only_back() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.mouse_back();
    assert_eq!(page(&desktop), "room");
    desktop.open_mail();
    desktop.mouse_back();
    assert_eq!(page(&desktop), "mail", "there is no place before");
    desktop.press(TICKET, "#1");
    desktop.press(CHIP, "names.csv");
    desktop.point(FLOOR);
    desktop.mouse_back();
    assert_eq!(page(&desktop), "tickets");
    desktop.mouse_back();
    assert_eq!(page(&desktop), "mail");
}

#[test]
fn close_goes_to_the_room_from_each_depth() {
    let floor = linked();
    let mut desktop = Desktop::new(&[floor.clone(), self::floor(2, "/projects/beta", &["Mira"])]);
    for depth in 1..4 {
        for by_button in [true, false] {
            desktop.open_mail();
            let steps = [
                (TICKET, "#1"),
                (CHIP, "names.csv"),
                (USED_IN, "Mail from Ada"),
            ];
            for (control, item) in steps.into_iter().take(depth) {
                desktop.press(control, item);
            }
            if by_button {
                desktop.press("X", "");
            } else {
                desktop.click_at(OUTSIDE);
            }
            assert_eq!(page(&desktop), "room", "{depth}");
            // The next window has no way back.
            desktop.open_ticket("Export");
            assert!(backs(&desktop).is_empty());
            desktop.close();
        }
    }
    // Another floor closes all windows too.
    desktop.open_mail();
    desktop.press(TICKET, "#1");
    desktop.app.visit(floor_id(2));
    desktop.frame();
    assert_eq!(page(&desktop), "room");
    desktop.app.visit(floor_id(1));
    desktop.frame();
    desktop.open_mail();
    assert!(backs(&desktop).is_empty());
}

#[test]
fn a_reply_from_a_ticket_goes_back_to_it() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_ticket("Export");
    desktop.press("Reply", "");
    assert_eq!(backs(&desktop), [TO_TICKET]);
    desktop.write("My words");
    desktop.press("Cancel", "");
    assert_eq!((page(&desktop), backs(&desktop)), ("tickets", vec![]));
    desktop.press("Reply", "");
    assert!(!desktop.shows("My words"));

    desktop.write("The screen names");
    floor.hold_saves();
    desktop.press("Send", "");
    assert_eq!(page(&desktop), "mail", "the engine does not have it yet");
    floor.finish_reply(Some("The disk is full."));
    desktop.frame();
    assert_eq!(
        (page(&desktop), desktop.message()),
        ("mail", "The disk is full.")
    );
    desktop.sees(&["The screen names", "Reply to Ada"]);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!((page(&desktop), desktop.message()), ("tickets", ""));
    let view = floor.view();
    let mail = view.mails.get(MailId::new(1).unwrap()).unwrap();
    assert_eq!(mail.mail.last().body, "The screen names");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "room");

    // A reply that began in the mail window stays there.
    desktop.open_mail();
    desktop.press("Reply", "");
    desktop.write("More");
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!(page(&desktop), "mail");
    desktop.press("Reply", "");
    desktop.press("Cancel", "");
    assert_eq!(page(&desktop), "mail");
}

#[test]
fn a_closed_reply_forgets_its_ticket() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_ticket("Export");
    desktop.press("Reply", "");
    desktop.write("Later");
    desktop.press("X", "");
    desktop.open_mail();
    desktop.sees(&["Later"]);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!((page(&desktop), backs(&desktop)), ("mail", vec![]));
}

#[test]
fn an_open_reply_comes_back_with_its_caret_and_its_files() {
    let floor = linked();
    let (_folder, [_, notes, _]) = files();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_ticket("Export");
    desktop.press("Reply", "");
    desktop.write("The names");
    drop_files(&mut desktop, &[&notes]);
    desktop.key(Key::KEY_HOME);
    desktop.press(TICKET, "#1");
    assert_eq!((page(&desktop), backs(&desktop)), ("tickets", vec![]));
    desktop.press("Reply", "");
    desktop.write("See ");
    desktop.sees(&["See The names", "notes.md"]);
    let chain = desktop.control(CHAIN, "").unwrap();
    for _ in 0..20 {
        desktop.wheel(chain.center(), -3.0);
    }

    // The way to a file and back keeps the return to the ticket.
    desktop.press(CHIP, "names.csv");
    assert_eq!(
        (page(&desktop), backs(&desktop)),
        ("printer", vec![TO_MAIL])
    );
    desktop.press(TO_MAIL, "");
    assert_eq!(backs(&desktop), [TO_TICKET]);
    desktop.write("again: ");
    desktop.sees(&["See again: The names"]);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!((page(&desktop), backs(&desktop)), ("tickets", vec![]));
    let view = floor.view();
    let mail = &view.mails.get(MailId::new(1).unwrap()).unwrap().mail;
    assert!(mail.last().body.starts_with("See again: The names"));
    assert_eq!(mail.last().attachments.len(), 1);
}

#[test]
fn a_place_that_is_gone_is_no_error() {
    let floor = linked();
    floor.mail(2, None, "Other", text("Second text"), NOON - 60);
    add(&floor, "Second");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));

    // The mail.
    desktop.open_mail();
    desktop.press(MAIL, "Which names?");
    desktop.press(TICKET, "#1");
    desktop.delete_mail(&floor, 1);
    desktop.press(TO_MAIL, "");
    assert_eq!((page(&desktop), desktop.message()), ("mail", ""));
    assert_eq!(desktop.items(MAIL), ["Other"]);
    desktop.close();

    // The ticket, and its name.
    desktop.open_ticket("Export");
    desktop.press("x Planned", "");
    desktop.press("Show on whiteboard", "");
    let ticket = TicketId::new(1).unwrap();
    let delete = Command::Ticket(TicketChange::Delete { ticket });
    floor.execute(delete).unwrap();
    desktop.frame();
    assert_eq!(backs(&desktop), ["< Tickets"]);
    desktop.press("< Tickets", "");
    assert_eq!((page(&desktop), desktop.message()), ("tickets", ""));
    desktop.sees(&["#2 Second"]);
    desktop.close();

    // The file.
    let one = with_file("Text", "one.txt");
    let mail = floor.mail(1, None, "File", one, NOON);
    let file = floor.view().mails.get(mail).unwrap().files[0][0].file;
    desktop.open_printer();
    desktop.press(FILE, "one.txt");
    desktop.press(USED_IN, "Mail from Ada");
    desktop.delete_mail(&floor, mail.get());
    floor
        .execute(Command::File(FileChange::Delete { file }))
        .unwrap();
    desktop.press(TO_PRINTER, "");
    assert_eq!((page(&desktop), desktop.message()), ("printer", ""));
    assert!(!desktop.items(FILE).contains(&"one.txt"));
    desktop.close();

    // The to-do.
    plan_second(&floor);
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, "Paint the wall");
    desktop.press("Show ticket", "");
    let id = TodoId::new(6).unwrap();
    let recursive = true;
    let delete = TodoChange::Delete { id, recursive };
    floor.change_todos(delete).unwrap();
    desktop.press(TO_WHITEBOARD, "");
    assert_eq!((page(&desktop), desktop.message()), ("whiteboard", ""));
    desktop.sees(&["Select a to-do, or add a new one."]);
}

fn plan_second(floor: &FakeFloor) {
    let tree = floor.view().todos.clone();
    let second = TicketId::new(2).unwrap();
    let agent = agent_id(2);
    floor.change_tickets(|list| {
        list.give(second, agent, NOON).unwrap();
        let linked = vec![TodoId::new(6).unwrap()];
        list.plan(second, agent, linked, &tree, NOON).unwrap();
    });
}

#[test]
fn unsaved_changes_of_a_todo_do_not_get_lost() {
    let floor = linked();
    add(&floor, "Second");
    plan_second(&floor);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press(TODO, "Write the export");
    desktop.press("Edit", "");
    desktop.fill("Title", "Changed");
    desktop.press("Show ticket", "");
    desktop.press(TICKET, "Second");
    // The form is free only for its own to-do. This is the window before.
    desktop.press("Show on whiteboard", "");
    assert_eq!((page(&desktop), backs(&desktop)), ("whiteboard", vec![]));
    assert_eq!(desktop.message(), "Save or cancel your changes first.");
    desktop.sees(&["Changed", "To-do #5"]);

    // Newer changes of another to-do.
    desktop.press("Cancel", "");
    desktop.press("Show ticket", "");
    desktop.press(TICKET, "Second");
    desktop.press("Show on whiteboard", "");
    assert_eq!(backs(&desktop), ["< Ticket #2"]);
    desktop.press("Edit", "");
    desktop.fill("Title", "Newer");
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!((page(&desktop), backs(&desktop)), ("whiteboard", vec![]));
    assert_eq!(desktop.message(), "Save or cancel your changes first.");
    desktop.sees(&["Newer", "To-do #6"]);

    // Text that the user saved does not come back as a change.
    desktop.press("Show ticket", "");
    let id = TodoId::new(6).unwrap();
    let fields = TodoFields {
        title: Some("From an agent".into()),
        ..TodoFields::default()
    };
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
    desktop.press("Show on whiteboard", "");
    desktop.press("Cancel", "");
    desktop.press("Show ticket", "");
    desktop.press(TO_WHITEBOARD, "");
    desktop.sees(&["From an agent"]);
    assert!(!desktop.shows("Newer"));
}

#[test]
fn the_chat_goes_back_to_its_ticket() {
    let floor = office();
    add(&floor, "Export");
    give(&floor, 1);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let open = |desktop: &mut Desktop| {
        desktop.press("Open chat with Ada", "");
        desktop.frame();
        assert_eq!((page(desktop), backs(desktop)), ("chat", vec![TO_TICKET]));
    };
    desktop.open_mail();
    desktop.key(Key::KEY_ESCAPE);
    desktop.open_ticket("Export");
    let ticket = picture(&mut desktop);
    open(&mut desktop);
    let back = desktop.control(TO_TICKET, "").unwrap();
    assert!(back.right() < desktop.control("Activity", "").unwrap().x);
    desktop.press(TO_TICKET, "");
    assert!(picture(&mut desktop) == ticket);
    open(&mut desktop);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!((page(&desktop), backs(&desktop)), ("tickets", vec![]));
    open(&mut desktop);
    desktop.write("A draft");
    desktop.mouse_back();
    assert_eq!(page(&desktop), "tickets");
    open(&mut desktop);
    desktop.sees(&["A draft"]);
    // An open list of the settings gets Escape first.
    desktop.press("Settings", "");
    desktop.press("Reports to", "");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "chat");
    for by_button in [true, false] {
        if by_button {
            desktop.press("X", "");
        } else {
            desktop.click_at(OUTSIDE);
        }
        assert_eq!(page(&desktop), "room");
        desktop.open_ticket("Export");
        open(&mut desktop);
    }
    // The agent left.
    floor.change(|view| drop(view.agents.remove(0)));
    desktop.frame();
    assert_eq!(page(&desktop), "tickets");
    desktop.close();

    // A computer of the room has no way back.
    desktop.click_at(desktop.prop(&PropKind::Desk(Desk::new(2).unwrap())));
    assert_eq!((page(&desktop), backs(&desktop)), ("chat", vec![]));
    desktop.mouse_back();
    assert_eq!(page(&desktop), "chat");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "room");
}

#[test]
fn the_buttons_fit_in_a_small_window() {
    let floor = linked();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.size = (640, 360);
    desktop.frame();
    desktop.press(TODO, "Write the export");
    desktop.press("Show ticket", "");
    let row = [TO_WHITEBOARD, "New ticket", "Hide done", "Goes to", "X"];
    let row = row.map(|name| desktop.control(name, "").unwrap());
    for pair in row.windows(2) {
        assert!(pair[0].right() <= pair[1].x, "{pair:?}");
    }
}
