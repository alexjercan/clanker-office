//! The mailbox: the letters in the room, its window with the replies, and the mails in the tabs of the tickets.

use std::sync::Arc;

use office_app::assets::Sheet;
use office_app::input::Key;
use office_app::ui::canvas::{Draw, Picture, Point, Rect};
use office_app::ui::prop::Page;
use office_core::api::{Command, FloorApi, MailChange, TicketChange};
use office_core::event::Activity;
use office_core::ids::{MailId, TicketId, TodoId};
use office_core::machine::Bay;
use office_core::mail::{MailAuthor, MailForm, Topic, ended_work};
use office_core::printer::FileData;
use office_core::ticket::{AttachmentData, NewAttachment, TicketStatus};
use office_core::todo::TodoStatus;
use office_machines::builtin;
use office_sim::cues::Cue;
use office_sim::map::PropKind;
use office_sim::sim::Place;

use crate::common::{FakeFloor, agent_id, floor_id, todos};
use crate::desktop::{Desktop, FLOOR, floor};
use crate::tickets::{add, drop_files, files, give, image, install_bays, office, plan};

const ROW: &str = "Mail";
const NEW: &str = "New mail";
const TICKET: &str = "Ticket";
const CHIP: &str = "Attachment";
const FIELD: &str = "Message";
const CHAIN: &str = "Messages";
const FILTER: &str = "Filter";
const CHOICE: &str = "Choice";
const NOON: i64 = 43_200;
/// The flag of the mailbox is up in the second frame of its sheet.
const FLAG_UP: f32 = 64.0;

pub fn text(body: &str) -> MailForm {
    MailForm {
        body: body.into(),
        ..MailForm::default()
    }
}

pub fn asks(body: &str) -> MailForm {
    MailForm {
        needs_answer: true,
        ..text(body)
    }
}

pub fn with_file(body: &str, name: &str) -> MailForm {
    let data = AttachmentData::New(FileData::Bytes(b"# Report".to_vec()));
    MailForm {
        attach: vec![NewAttachment {
            name: name.into(),
            data,
        }],
        ..text(body)
    }
}

pub fn lines(count: usize) -> String {
    let lines: Vec<String> = (0..count).map(|i| format!("Line {i} of it")).collect();
    lines.join("\n\n")
}

/// The first text of each message of the open mail, from the top.
fn is_above(desktop: &Desktop, first: &str, second: &str) -> bool {
    let y = |text: &str| {
        let place = desktop.find(text);
        place
            .unwrap_or_else(|| panic!("no {text}:\n{}", desktop.text()))
            .y
    };
    y(first) < y(second)
}

impl Desktop {
    pub fn open_mail(&mut self) {
        self.open(&mailbox());
        assert!(self.is_mail());
    }

    pub fn is_mail(&self) -> bool {
        matches!(self.app.prop().unwrap().page(), Page::Mail)
    }

    pub fn open_ticket(&mut self, title: &str) {
        let kind = PropKind::Machine(builtin::id::TICKETS.parse().unwrap(), Bay::TICKETS);
        self.open(&kind);
        self.press(TICKET, title);
    }

    fn drops(&mut self, seconds: f32) -> usize {
        self.cues.clear();
        self.wait(seconds);
        let cues = self.cues.iter();
        cues.filter(|cue| **cue == Cue::MailDrop).count()
    }

    fn flag_is_up(&self) -> bool {
        let mut commands = self.app.ui.canvas.commands.iter();
        commands.any(|command| {
            matches!(command, Draw::Image { picture: Picture::Sheet(it), source, .. }
                if *it == Sheet::Mailbox && source.x == FLAG_UP)
        })
    }
}

fn mailbox() -> PropKind {
    PropKind::Machine(builtin::id::MAIL.parse().unwrap(), Bay::MAIL)
}

fn mails(floor: &FakeFloor) -> usize {
    floor.view().mails.unread()
}

fn mail_event(floor: &FakeFloor, mail: MailId) {
    let subject = floor.view().mails.get(mail).unwrap().mail.subject.clone();
    floor.event(1, Activity::SendMail { mail, subject });
}

#[test]
fn an_employee_brings_each_letter() {
    let (first, second) = (office(), floor(2, "/projects/beta", &["Mira"]));
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    assert!(!desktop.flag_is_up());
    let one = first.mail(1, None, "Which format?", asks("CSV?"), NOON);
    mail_event(&first, one);
    let two = first.mail(1, None, "Second mail", text("Text"), NOON);
    mail_event(&first, two);
    desktop.frame();
    // The mail is in the window already. The room waits for the employee.
    assert!(desktop.worker(1, 1).carries_letter());
    assert!(!desktop.flag_is_up());
    assert!(desktop.app.is_moving());
    let place = Place::Machine(Bay::MAIL);
    for _ in 0..200 {
        if desktop.worker(1, 1).place == place && !desktop.worker(1, 1).carries_letter() {
            break;
        }
        assert!(!desktop.shows("Mail Which format?"));
        desktop.wait(0.1);
    }
    desktop.sees(&["Mail Which format?"]);
    assert!(!desktop.flag_is_up());
    desktop.wait(1.0);
    assert!(desktop.flag_is_up());
    assert_eq!(desktop.drops(1.5), 1);
    desktop.sees(&["Mail Second mail"]);
    assert_eq!(desktop.drops(8.0), 0);
    assert!(!desktop.shows("Mail Second mail"));

    // The user reads both, so the flag goes down.
    desktop.open_mail();
    desktop.press(ROW, "Which format?");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(mails(&first), 0);
    desktop.wait(0.1);
    assert!(!desktop.flag_is_up());

    // Letters of another floor do not fall here, and not later.
    install_bays(&second);
    let other = second.mail(1, None, "For beta", text("Text"), NOON);
    mail_event(&second, other);
    assert_eq!(desktop.drops(30.0), 0);
    desktop.app.visit(floor_id(2));
    assert_eq!(desktop.drops(2.0), 0);
    assert!(desktop.flag_is_up() && !desktop.shows("Mail For beta"));
}

#[test]
fn the_mailbox_says_only_its_name() {
    let floor = office();
    floor.mail(1, None, "Which format?", asks("CSV?"), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let place = desktop.prop(&mailbox());
    desktop.point(place);
    desktop.sees(&["Mail"]);
    assert!(!desktop.shows("unread") && !desktop.shows("Which format?"));
    desktop.point(FLOOR);
    desktop.wait(3.0);
    assert!(!desktop.app.is_moving(), "a mail in the box does not move");
}

#[test]
fn a_mail_shows_the_latest_message_first() {
    let floor = office();
    let today = NOON + 86_400;
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.sees(&["No mail."]);
    desktop.key(Key::KEY_ESCAPE);

    add(&floor, "Export");
    give(&floor, 1);
    let mail = floor.mail(1, Some(1), "Which format?", asks("`CSV` or JSON?"), today);
    floor
        .answer(
            mail,
            with_file("Excel, see the file.", "export.csv"),
            today + 60,
        )
        .unwrap();
    floor.add_message(1, mail, text("Good, I plan it."), today + 120);
    floor.mail(2, None, "Old theme", text("I removed it."), NOON);
    assert_eq!(mails(&floor), 2);
    desktop.now = today + 600;
    desktop.open_mail();
    assert_eq!(desktop.items(ROW), ["Which format?", "Old theme"]);
    desktop.sees(&[
        "#1 Which format?",
        "Ada: Good, I plan it.",
        "Bob: I removed it.",
        "[*]",
        "Today, 12:02",
        "to You",
        "Today, 12:01",
        "to Ada",
        "export.csv",
    ]);
    assert!(is_above(
        &desktop,
        "Good, I plan it.",
        "Excel, see the file."
    ));
    assert!(is_above(&desktop, "Excel, see the file.", "CSV or JSON?"));
    // Only the mail that the user sees is read.
    assert_eq!(mails(&floor), 1);
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["Yesterday, 12:00"]);
    assert_eq!(mails(&floor), 0);
    assert!(!desktop.shows("[*]"));
    for word in ["Question", "unread", "2 mails"] {
        assert!(!desktop.shows(word), "{word}");
    }

    // The number opens the ticket, and the file opens the printer.
    desktop.key(Key::KEY_UP);
    desktop.press(CHIP, "export.csv");
    assert!(matches!(desktop.app.prop().unwrap().page(), Page::Printer));
    desktop.sees(&["Used in Mail from Ada"]);
    desktop.press("Used in", "Mail from Ada");
    assert!(desktop.is_mail());
    desktop.press(TICKET, "#1");
    assert!(matches!(desktop.app.prop().unwrap().page(), Page::Tickets));
    desktop.sees(&["#1 Export"]);
}

/// A mail of each type, the newest first: "Plan", "Clock", "Answered", "Open", "Done", "News". "Done" has
/// work and a question too, and "Clock" has a question.
fn typed() -> Arc<FakeFloor> {
    let floor = office();
    let list = todos(&[
        (1, "Clock", TodoStatus::InProgress, None, Some(1)),
        (2, "Done", TodoStatus::Completed, None, Some(1)),
        (3, "Part", TodoStatus::Completed, Some(2), Some(1)),
        (4, "Plan", TodoStatus::Pending, None, Some(1)),
    ]);
    floor.change(|view| view.todos = list.into());
    floor.submit(1);
    floor.submit(2);
    floor.mail(1, None, "News", text("Text"), NOON);
    let about = |todo: u32, subject: &str, form: MailForm, at: i64| {
        let author = MailAuthor::Agent {
            id: agent_id(1),
            name: "Ada".into(),
        };
        let topic = Topic::Todo(TodoId::new(todo).unwrap());
        let tree = floor.view().todos.clone();
        floor.change_office(|tickets, mails| {
            let mail = mails.send(subject.into(), Some(topic), form, Vec::new(), author, at);
            let mut ended = ended_work(tickets, &tree).into_iter();
            if let Some(work) = ended.find(|work| work.topic == topic) {
                mails.end_report(&work, Some(mail.unwrap()));
            }
        });
    };
    about(2, "Done", asks("All is done. Is it good?"), NOON + 1);
    floor.mail(1, None, "Open", asks("Which one?"), NOON + 2);
    let answered = floor.mail(2, None, "Answered", asks("This one?"), NOON + 3);
    floor.answer(answered, text("Yes"), NOON + 4).unwrap();
    about(1, "Clock", asks("Can I bring it in?"), NOON + 5);
    about(4, "Plan", text("I start later."), NOON + 6);
    floor
}

#[test]
fn the_filter_shows_the_chosen_types() {
    let floor = typed();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    let all = ["Plan", "Clock", "Answered", "Open", "Done", "News"];
    assert_eq!(desktop.items(ROW), all);
    let types: [(&str, &[&str]); 4] = [
        ("Work", &["Clock"]),
        ("Reports", &["Done"]),
        ("Questions", &["Answered", "Open"]),
        ("Updates", &["Plan", "News"]),
    ];
    for (name, mails) in types {
        desktop.press(FILTER, "");
        let names = ["All", "Work", "Reports", "Questions", "Updates"];
        assert_eq!(desktop.items(CHOICE), names);
        desktop.press(CHOICE, name);
        desktop.key(Key::KEY_ESCAPE);
        assert_eq!(desktop.items(ROW), mails, "{name}");
        desktop.press(FILTER, "");
        desktop.press(CHOICE, "All");
        desktop.key(Key::KEY_ESCAPE);
        assert_eq!(desktop.items(ROW), all);
    }

    // The list stays open for more types, and one of them is enough.
    desktop.press(FILTER, "");
    desktop.press(CHOICE, "Questions");
    desktop.press(CHOICE, "Work");
    desktop.sees(&[
        "[x] Work",
        "[ ] Reports",
        "[x] Questions",
        "Work, Questions",
    ]);
    // A click outside closes only the list, and the button there does not take it. Escape does the same.
    let reply = desktop.find("Reply").unwrap().center();
    desktop.click_at(reply);
    assert!(desktop.items(CHOICE).is_empty() && !desktop.shows("Reply to"));
    assert_eq!(desktop.items(ROW), ["Clock", "Answered", "Open"]);
    desktop.press(FILTER, "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.is_mail() && desktop.items(CHOICE).is_empty());

    // The filter stays after another window, and after the window closes.
    desktop.press(ROW, "Clock");
    desktop.go("Show work", "");
    desktop.go("< Mail", "");
    assert_eq!(desktop.items(ROW), ["Clock", "Answered", "Open"]);
    desktop.key(Key::KEY_ESCAPE);
    desktop.open_mail();
    assert_eq!(desktop.items(ROW), ["Clock", "Answered", "Open"]);
}

#[test]
fn the_filter_keeps_the_open_mail_and_reads_no_other() {
    let floor = office();
    floor.mail(1, None, "Old", asks("Which one?"), NOON);
    floor.mail(1, None, "Open", text("The open mail"), NOON + 1);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    assert_eq!(mails(&floor), 1);
    desktop.press(FILTER, "");
    desktop.press(CHOICE, "Questions");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.items(ROW), ["Old"]);
    desktop.sees(&["The open mail"]);
    // The archive does not open another mail either.
    desktop.press("Archive", "");
    desktop.frame();
    desktop.sees(&["The open mail", "Unarchive"]);
    assert_eq!(mails(&floor), 1);

    desktop.press(FILTER, "");
    desktop.press(CHOICE, "Questions");
    desktop.press(CHOICE, "Work");
    desktop.key(Key::KEY_ESCAPE);
    desktop.sees(&["No matching mail.", "The open mail"]);
    desktop.press(FILTER, "");
    desktop.press(CHOICE, "All");
    desktop.key(Key::KEY_ESCAPE);
    desktop.press(ROW, "Old");
    desktop.press("Archive", "");
    desktop.frame();
    desktop.sees(&["All mail is archived."]);
}

#[test]
fn the_user_replies_above_the_chain() {
    let floor = office();
    let mail = floor.mail(1, None, "Names", asks(&lines(30)), NOON);
    floor.mail(2, None, "Other", text("Text"), NOON - 60);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("Reply", "");
    desktop.sees(&["Reply to Ada", "Write", "Preview", "Attach..."]);
    assert!(desktop.control("Send", "").is_none(), "there is no text");
    // The box has the focus, so the arrows do not move the list.
    desktop.write("The `screen` names");
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["Reply to Ada", "The `screen` names"]);
    assert!(is_above(&desktop, "The `screen` names", "to You"));

    // The user scrolls down for the context. The text comes back with the next letter.
    let chain = desktop.control(CHAIN, "").unwrap();
    let low = Point {
        x: chain.x + 20.0,
        y: chain.bottom() - 10.0,
    };
    for _ in 0..40 {
        desktop.wheel(low, -3.0);
    }
    desktop.sees(&["Line 29 of it"]);
    let is_above_the_chain =
        |desktop: &Desktop| desktop.find("The `screen` names").unwrap().y < chain.y;
    assert!(is_above_the_chain(&desktop));
    desktop.write("!");
    desktop.sees(&["The `screen` names!"]);
    assert!(!is_above_the_chain(&desktop));
    desktop.press("Preview", "");
    desktop.sees(&["The screen names!"]);
    desktop.press("Write", "");

    // Each mail has its draft. It stays when the window closes.
    desktop.press(ROW, "Other");
    assert!(!desktop.shows("Reply to"));
    desktop.press("Reply", "");
    desktop.write("Later");
    desktop.press(ROW, "Names");
    desktop.sees(&["The `screen` names!"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
    desktop.open_mail();
    desktop.sees(&["The `screen` names!"]);

    // The form is open and disabled until the engine has the message.
    floor.hold_saves();
    desktop.press("Send", "");
    desktop.write("lost");
    assert!(desktop.control("Send", "").is_none() && desktop.control("Cancel", "").is_none());
    floor.finish_reply(Some("The disk is full."));
    desktop.frame();
    assert_eq!(desktop.message(), "The disk is full.");
    desktop.sees(&["The `screen` names!"]);
    floor.set_ticket_time(NOON + 300);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!(desktop.message(), "");
    let view = floor.view();
    let sent = view.mails.get(mail).unwrap().mail.last();
    assert_eq!(sent.body, "The `screen` names!");
    assert!(desktop.control("Send", "").is_none());
    desktop.sees(&["to Ada", "Today, 12:05", "Ada: You: The screen names!"]);

    // Cancel drops the other draft.
    desktop.press(ROW, "Other");
    desktop.sees(&["Later"]);
    desktop.press("Cancel", "");
    assert!(!desktop.shows("Later"));
    desktop.press("Reply", "");
    assert!(!desktop.shows("Later"));
}

#[test]
fn the_wheel_scrolls_a_long_reply_before_the_chain() {
    let floor = office();
    floor.mail(1, None, "Names", asks(&lines(30)), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("Reply", "");
    for i in 0..20 {
        desktop.write(&format!("Row {i}."));
        desktop.key(Key::KEY_ENTER);
    }
    assert!(!desktop.shows("Row 3."));
    let field = desktop.control(FIELD, "").unwrap();
    for _ in 0..10 {
        desktop.wheel(field.center(), 3.0);
    }
    desktop.sees(&["Row 0.", "Reply to Ada"]);
}

#[test]
fn a_reply_takes_files() {
    let (_folder, [shot, notes, _]) = files();
    let floor = office();
    let mail = floor.mail(1, None, "Names", asks("Which?"), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    // A drop opens the reply.
    drop_files(&mut desktop, &[&notes]);
    desktop.sees(&["Reply to Ada"]);
    desktop.write(" and ");
    drop_files(&mut desktop, &[&shot]);
    desktop.write(" and @no");
    assert_eq!(desktop.items("Mention")[0], "notes.md");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.items("Mention").is_empty());
    assert!(desktop.app.ui.takes_images);
    desktop.app.ui.pasted = Some(image());
    desktop.frame();
    desktop.app.ui.pasted = None;
    assert!(desktop.items(CHIP).contains(&"image.png"));
    desktop.press("Send", "");
    desktop.frame();
    let view = floor.view();
    let last = view.mails.get(mail).unwrap();
    let message = last.mail.last();
    assert!(message.body.starts_with(
        "[notes.md](attachment:notes.md) and ![shot.png](attachment:shot.png) and @no"
    ));
    let names: Vec<&str> = message
        .attachments
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names[..2], ["notes.md", "shot.png"]);
    let printer = &view.printer;
    assert!(printer.newest().iter().all(|file| file.is_used()));
}

#[test]
fn an_archived_mail_comes_back_with_a_message() {
    let floor = office();
    let one = floor.mail(1, None, "First", text("Text"), NOON - 60);
    floor.mail(1, None, "Second", text("Text"), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("Archive", "");
    assert_eq!(desktop.items(ROW), ["First"]);
    desktop.press("Archive", "");
    desktop.sees(&["All mail is archived."]);
    desktop.press("Show archived", "");
    assert_eq!(desktop.items(ROW), ["Second", "First"]);
    desktop.press(ROW, "Second");
    floor.take_commands();
    desktop.press("Unarchive", "");
    let mail = MailId::new(2).unwrap();
    let archived = false;
    let change = Command::Mail(MailChange::Archive { mail, archived });
    assert_eq!(floor.take_commands(), [change]);
    desktop.press("Hide archived", "");
    assert_eq!(desktop.items(ROW), ["Second"]);
    floor.add_message(1, one, text("News"), NOON + 60);
    desktop.frame();
    assert_eq!(desktop.items(ROW), ["First", "Second"]);
}

#[test]
fn the_user_deletes_a_mail() {
    let floor = office();
    for (subject, at) in [("First", 0), ("Second", 60), ("Third", 120)] {
        floor.mail(1, None, subject, with_file("Text", "report.md"), NOON + at);
    }
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(ROW, "Second");
    let [delete, archive] = ["Delete...", "Archive"].map(|name| desktop.control(name, "").unwrap());
    assert!(delete.right() < archive.x);
    floor.take_commands();
    // Each other step answers the question with no.
    desktop.press("Delete...", "");
    desktop.sees(&["Delete this mail?"]);
    assert!(desktop.control("Reply", "").is_none() && desktop.control("Archive", "").is_none());
    desktop.press("Keep", "");
    desktop.press("Delete...", "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.is_mail() && !desktop.shows("Delete this mail?"));
    desktop.press("Delete...", "");
    desktop.press(ROW, "First");
    assert!(!desktop.shows("Delete this mail?"));
    desktop.press(ROW, "Second");
    desktop.press("Reply", "");
    assert!(desktop.control("Delete...", "").is_none());
    desktop.press("Cancel", "");
    let is_delete = |command: &Command| matches!(command, Command::Mail(MailChange::Delete { .. }));
    assert!(!floor.take_commands().iter().any(is_delete));

    // The next mail of the list is then open, and after the last one the mail before it.
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    let mail = MailId::new(2).unwrap();
    let change = Command::Mail(MailChange::Delete { mail });
    assert!(floor.take_commands().contains(&change));
    assert_eq!(desktop.items(ROW), ["Third", "First"]);
    desktop.sees(&["Today, 12:00"]);
    let unused = |floor: &FakeFloor| {
        let view = floor.view();
        let files = view.printer.newest();
        files.iter().filter(|file| !file.is_used()).count()
    };
    assert_eq!(unused(&floor), 1);
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    desktop.sees(&["Today, 12:02"]);
    floor.fail_next("Could not save the mails.");
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    assert_eq!(desktop.message(), "Could not save the mails.");
    desktop.press("Yes, delete", "");
    desktop.sees(&["No mail."]);
    assert!(desktop.control("Delete...", "").is_none());
    assert_eq!(unused(&floor), 3);
}

#[test]
fn a_draft_goes_with_its_mail() {
    let floor = office();
    let mail = floor.mail(1, None, "First", text("Text"), NOON);
    floor.mail(1, None, "Second", text("Text"), NOON - 60);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("Reply", "");
    desktop.write("My words");
    floor
        .execute(Command::Mail(MailChange::Delete { mail }))
        .unwrap();
    desktop.frame();
    assert_eq!(desktop.items(ROW), ["Second"]);
    assert!(!desktop.shows("My words"));
    assert!(desktop.control("Archive", "").is_some());
}

#[test]
fn a_ticket_stays_usable_without_its_mail() {
    let floor = office();
    add(&floor, "Export");
    give(&floor, 1);
    floor.mail(1, Some(1), "Which format?", asks("CSV or JSON?"), NOON);
    floor.mail(1, Some(1), "How many?", asks("One or two?"), NOON - 60);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let delete = |desktop: &mut Desktop, subject: &str| {
        desktop.open_mail();
        desktop.press(ROW, subject);
        desktop.press("Delete...", "");
        desktop.press("Yes, delete", "");
        desktop.key(Key::KEY_ESCAPE);
        desktop.open_ticket("Export");
    };
    delete(&mut desktop, "Which format?");
    desktop.sees(&["Needs you", "One or two?"]);
    assert!(desktop.control("Try again", "").is_none());
    desktop.key(Key::KEY_ESCAPE);
    delete(&mut desktop, "How many?");
    desktop.sees(&["Needs you", "How many?"]);
    assert!(!desktop.shows("One or two?") && desktop.control("Reply", "").is_none());
    desktop.press("Try again", "");
    desktop.sees(&["[*] #1 Export"]);
    desktop.key(Key::KEY_ESCAPE);

    give(&floor, 1);
    floor.decline(1, 1, "The guide says no.", NOON);
    delete(&mut desktop, "Export");
    desktop.sees(&["Declined", "The guide says no."]);
    assert!(desktop.control("Try again", "").is_some());
    assert!(desktop.control("Reply", "").is_none());
}

#[test]
fn the_ticket_shows_its_question() {
    let floor = office();
    add(&floor, "Export");
    give(&floor, 1);
    let mail = floor.mail(1, Some(1), "Which format?", asks("CSV or JSON?"), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_ticket("Export");
    desktop.sees(&["[?] #1 Export", "Needs you", "to You", "CSV or JSON?"]);
    assert_eq!(mails(&floor), 0, "the user sees it");
    assert!(desktop.control("Try again", "").is_none());
    desktop.press("Reply", "");
    assert!(desktop.is_mail());
    desktop.write("JSON");
    desktop.sees(&["#1 Which format?", "Reply to Ada"]);
    desktop.press("Send", "");
    desktop.frame();
    let view = floor.view();
    assert_eq!(view.mails.get(mail).unwrap().mail.last().body, "JSON");
    let status = view.tickets.get(TicketId::new(1).unwrap()).unwrap().status;
    assert_eq!(status, TicketStatus::Planning);
    // The end of the reply goes back to the ticket.
    desktop.sees(&["[~] #1 Export"]);
    assert!(!desktop.shows("CSV or JSON?"));
}

#[test]
fn a_done_ticket_shows_its_report() {
    let floor = office();
    let done = (
        31,
        "Correct the footer",
        TodoStatus::Completed,
        None,
        Some(1),
    );
    floor.change(|view| view.todos = todos(&[done]).into());
    add(&floor, "Footer");
    give(&floor, 1);
    plan(&floor, 1, &[31]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    // The to-dos are there until the report comes.
    desktop.open_ticket("Footer");
    desktop.sees(&["[x] #31 Correct the footer"]);
    assert!(desktop.control("Reply", "").is_none());
    let report = with_file("All pages are right.", "report.md");
    floor.mail(1, Some(1), "Footer", report, NOON);
    desktop.frame();
    desktop.sees(&["Done", "to You", "All pages are right.", "report.md"]);
    assert!(!desktop.shows("#31 Correct the footer"));
    assert!(desktop.control("Show on whiteboard", "").is_some());
    desktop.press("x Planned", "");
    desktop.sees(&["#31 Correct the footer"]);
    assert!(!desktop.shows("All pages are right."));
    desktop.press("x Done", "");
    desktop.press(CHIP, "report.md");
    assert!(matches!(desktop.app.prop().unwrap().page(), Page::Printer));
    desktop.key(Key::KEY_ESCAPE);
    desktop.press("Reply", "");
    assert!(desktop.is_mail());
    desktop.sees(&["Reply to Ada", "All pages are right."]);
}

#[test]
fn a_declined_ticket_shows_the_reason_as_a_mail() {
    let floor = office();
    add(&floor, "Comic Sans");
    give(&floor, 1);
    floor.decline(1, 1, "The guide allows `one` font.", NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_ticket("Comic Sans");
    desktop.sees(&["Declined", "to You", "The guide allows one font."]);
    assert!(desktop.control("Reply", "").is_some());
    floor.take_commands();
    desktop.press("Try again", "");
    let ticket = TicketId::new(1).unwrap();
    let retry = Command::Ticket(TicketChange::Retry { ticket });
    assert_eq!(floor.take_commands(), [retry]);
    desktop.sees(&["[*] #1 Comic Sans", "From You, 12:00"]);
}

#[test]
fn a_mail_stays_after_its_agent_and_its_ticket() {
    let floor = office();
    add(&floor, "Footer");
    give(&floor, 1);
    floor.mail(
        1,
        Some(1),
        "long ".repeat(50).trim_end(),
        text("Text"),
        NOON,
    );
    floor.change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(1)));
    floor.change_tickets(|list| {
        list.delete(TicketId::new(1).unwrap()).unwrap();
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    for size in [(960, 512), (640, 360)] {
        desktop.open_mail();
        desktop.size = size;
        desktop.frame();
        desktop.sees(&["#1", "Ada", "to You"]);
        let row = ["Delete...", "Archive", "Reply"].map(|name| desktop.control(name, "").unwrap());
        assert!(row[0].right() < row[1].x && row[1].right() < row[2].x);

        assert!(
            desktop.control(TICKET, "#1").is_none(),
            "there is no ticket"
        );
        desktop.press("Reply", "");
        desktop.write("Hello");
        let inside = |area: Rect| {
            area.x >= 0.0
                && area.y >= 0.0
                && area.right() <= size.0 as f32
                && area.bottom() <= size.1 as f32
        };
        for name in [FIELD, "Send", "Cancel", "Attach..."] {
            assert!(inside(desktop.control(name, "").unwrap()), "{name}");
        }
        desktop.press("Cancel", "");
        desktop.key(Key::KEY_ESCAPE);
        desktop.size = (960, 512);
        desktop.frame();
    }
}

fn started(floor: &FakeFloor, to: u32, subject: &str, body: &str) -> MailId {
    let result = floor.send_user_mail(agent_id(to), subject.into(), text(body));
    result.recv().unwrap().unwrap()
}

#[test]
fn the_user_writes_a_new_mail() {
    let floor = typed();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    let unread = mails(&floor);
    desktop.press(NEW, "");
    // The team lead gets it, and the first letters are for the subject.
    desktop.sees(&["To", "Ada", "Subject", FIELD]);
    desktop.write("Bigger text");
    assert!(!desktop.offers("Send"));
    desktop.key(Key::KEY_TAB);
    desktop.write("The chat is too small.");
    assert!(desktop.offers("Send"));
    desktop.press("To", "");
    assert_eq!(desktop.items(CHOICE), ["Ada", "Bob"]);
    // Escape closes only the list.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.is_mail() && desktop.items(CHOICE).is_empty());
    desktop.press("To", "");
    desktop.press(CHOICE, "Bob");

    // Another mail, and the end of the window, keep the text.
    desktop.press(ROW, "News");
    assert!(desktop.offers("Reply") && !desktop.shows("The chat is too small."));
    desktop.press(NEW, "");
    desktop.sees(&["Bob", "Bigger text", "The chat is too small."]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
    desktop.open_mail();
    desktop.sees(&["Bigger text", "The chat is too small."]);
    assert_eq!(mails(&floor), unread - 1, "only the opened mail is read");

    // The filter would hide the sent mail.
    desktop.press(FILTER, "");
    desktop.press(CHOICE, "Work");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.items(ROW), ["Clock"]);
    floor.set_ticket_time(NOON + 600);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!(desktop.items(ROW)[..2], ["Bigger text", "Plan"]);
    desktop.sees(&["Bob: You: The chat is too small.", "to Bob"]);
    assert!(desktop.offers("Reply"));
    let view = floor.view();
    let mail = &view.mails.newest().unwrap().mail;
    assert_eq!(mail.recipient.as_ref().unwrap().id, agent_id(2));

    // The next one starts empty, and Cancel drops it and shows the mail again.
    desktop.press(NEW, "");
    assert!(!desktop.offers("Send"));
    desktop.write("Wrong");
    desktop.press("Cancel", "");
    desktop.sees(&["to Bob"]);
    desktop.press(NEW, "");
    assert!(!desktop.shows("Wrong"));
}

#[test]
fn a_filter_with_updates_stays_after_a_new_mail() {
    let floor = typed();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(FILTER, "");
    desktop.press(CHOICE, "Updates");
    desktop.key(Key::KEY_ESCAPE);
    desktop.press(NEW, "");
    desktop.write("Hello");
    desktop.key(Key::KEY_TAB);
    desktop.write("Text");
    floor.set_ticket_time(NOON + 600);
    desktop.press("Send", "");
    desktop.frame();
    assert_eq!(desktop.items(ROW), ["Hello", "Plan", "News"]);
}

#[test]
fn a_new_mail_waits_for_its_files() {
    let floor = office();
    floor.mail(1, None, "News", text("Text"), NOON);
    let (_folder, [first, ..]) = files();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(NEW, "");
    desktop.write("A file");
    drop_files(&mut desktop, &[&first]);
    assert_eq!(desktop.items(CHIP).len(), 1);
    floor.hold_saves();
    desktop.press("Send", "");
    for name in ["Send", "Cancel", "Attach...", "To"] {
        assert!(!desktop.offers(name), "{name}");
    }
    drop_files(&mut desktop, &[&first]);
    desktop.sees(&["Wait until the message is sent."]);
    floor.finish_new_mail(Some("The disk is full."));
    desktop.frame();
    desktop.sees(&["The disk is full.", "A file"]);
    assert!(desktop.offers("Send"));

    // The user reads another mail while the new one goes. It stays open.
    floor.hold_saves();
    desktop.press("Send", "");
    desktop.press(ROW, "News");
    floor.finish_new_mail(None);
    desktop.frame();
    assert_eq!(desktop.items(ROW).len(), 2);
    desktop.sees(&["to You"]);
    desktop.press(NEW, "");
    assert!(!desktop.shows("The disk is full.") && desktop.items(CHIP).is_empty());
}

#[test]
fn nobody_answers_for_an_agent_that_left() {
    let floor = office();
    started(&floor, 2, "Bigger text", "The chat is too small.");
    floor.mail(2, None, "News", text("From Bob"), NOON + 60);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(NEW, "");
    desktop.write("Hello");
    desktop.key(Key::KEY_TAB);
    desktop.write("Text");
    desktop.press("To", "");
    desktop.press(CHOICE, "Bob");
    desktop.press(ROW, "Bigger text");
    assert!(desktop.offers("Reply") && !desktop.shows("left the office."));
    desktop.press("Reply", "");
    desktop.write("Please");
    assert!(desktop.offers("Send"));

    floor.change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(2)));
    desktop.frame();
    desktop.sees(&["Bob left the office.", "Please"]);
    assert!(!desktop.offers("Send"));
    desktop.press("Cancel", "");
    assert!(!desktop.offers("Reply") && desktop.offers("Archive"));
    let (_folder, [first, ..]) = files();
    drop_files(&mut desktop, &[&first]);
    assert!(!desktop.shows("Reply to") && desktop.items(CHIP).is_empty());

    // The new mail needs another agent.
    desktop.press(NEW, "");
    desktop.sees(&["Bob", "left the office."]);
    assert!(!desktop.offers("Send"));
    desktop.press("To", "");
    assert_eq!(desktop.items(CHOICE), ["Ada"]);
    desktop.press(CHOICE, "Ada");
    desktop.frame();
    assert!(desktop.offers("Send") && !desktop.shows("left the office."));

    // The team lead answers a mail that Bob started.
    desktop.press(ROW, "News");
    assert!(desktop.offers("Reply") && !desktop.shows("left the office."));
}

#[test]
fn the_new_mail_fits_in_a_small_window() {
    let floor = office();
    let (_folder, [first, ..]) = files();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.size = (640, 360);
    desktop.frame();
    desktop.press(NEW, "");
    drop_files(&mut desktop, &[&first]);
    let names = [
        NEW,
        FILTER,
        "To",
        "Subject",
        "Mic",
        "Write",
        "Preview",
        FIELD,
        "Attach...",
        "Cancel",
    ];
    for name in names {
        let area = desktop.control(name, "");
        let area = area.unwrap_or_else(|| panic!("no {name}"));
        assert!(area.x >= 0.0 && area.right() <= 640.0, "{name}");
        assert!(area.y >= 0.0 && area.bottom() <= 360.0, "{name}");
    }
    assert!(desktop.control(FIELD, "").unwrap().height >= 40.0);
    // The file browser covers the form.
    desktop.press("Attach...", "");
    assert!(!desktop.offers("To") && !desktop.offers("Subject"));
}

#[test]
fn the_printer_names_the_agent_that_got_a_mail() {
    let floor = office();
    let form = with_file("See the file.", "plan.md");
    let sent = floor.send_user_mail(agent_id(2), "Plan".into(), form);
    sent.recv().unwrap().unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press(CHIP, "plan.md");
    desktop.press("Used in", "Mail to Bob");
    assert!(desktop.is_mail());
}

#[test]
fn a_mail_of_a_tool_names_it() {
    let floor = office();
    let form = with_file("The build is red.", "log.txt");
    let author = MailAuthor::External("Nightly CI".into());
    let mail = floor
        .inbound_mail(agent_id(2), "Red build".into(), form, author)
        .unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.sees(&["Bob: Nightly CI: The build is red.", "to Bob"]);
    // Its file has the same name in the Printer.
    desktop.press(CHIP, "log.txt");
    desktop.sees(&["From    Nightly CI", "Used in"]);
    desktop.press("Used in", "Mail from Nightly CI");
    assert!(desktop.is_mail());

    // The agent answers the tool, and then the user.
    let reply = |author, body| {
        floor.change_office(|_, mails| {
            mails
                .reply(mail, text(body), Vec::new(), author, NOON)
                .unwrap();
        });
    };
    let bob = || MailAuthor::Agent {
        id: agent_id(2),
        name: "Bob".into(),
    };
    reply(bob(), "I look at it.");
    desktop.frame();
    desktop.sees(&["to Nightly CI"]);
    assert!(!desktop.shows("to You"));
    reply(MailAuthor::User, "Thank you.");
    reply(bob(), "It is green.");
    desktop.frame();
    desktop.sees(&["to You", "to Nightly CI"]);
}
