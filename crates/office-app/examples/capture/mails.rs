//! The scenes of the mailbox: the room, its window and the mails in the tabs of the tickets. They are new in version 2.

use office_app::input::Key;
use office_core::api::{Command, FloorApi, MailChange};
use office_core::ids::{MailId, TodoId};
use office_core::machine::Bay;
use office_core::mail::{MailAuthor, MailForm, Topic};
use office_core::ticket::{NewAttachment, TicketSource};

use crate::common::agent_id;
use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, Step, at, lounge, scene, seat};
use crate::tickets::{
    ADA, BOB, CLEO, EXPORT, FONT, FOOTER, MINUTE, NOON, TEAM, bytes, picture, planned_tickets,
    tickets,
};
use office_core::machine::Facing::Down;

const MAIL: &str = "Mail";
pub const REPLY: &str = "Reply";
pub const TICKET: &str = "Ticket";
const QUESTION: &str = "Which export format?";
const THEME: &str = "Can I remove the old theme?";
const FIRST: &str = "The project has **CSV** and **JSON** already. Which new format do you want?\n\n\
                     1. **Excel** - many users ask for it, about 3 to-dos\n\
                     2. **PDF** - good for printing, about 5 to-dos";
const ANSWER: &str = "Excel. Keep the CSV export too. The file looks like this now:";
const SECOND: &str = "Good, I plan Excel and keep CSV. One more question: which names do the columns \
                      have?\n\n\
                      1. The names from the **screen**, for example \"Created at\"\n\
                      2. The names from the **database**, for example \"created_at\"";
const REPORT: &str = "The footer has the right text now, on all 4 pages.\n\n\
                      ## What changed\n\n\
                      - `footer.html`: \"Contcat\" is now \"Contact\"\n\
                      - One new test looks for the old text\n\n\
                      ## Checks\n\n\
                      All 42 tests pass. The pictures before and after are in the files.";
const REASON: &str = "I did not plan this ticket. The style guide of the project allows only **one** font.\n\n\
                      - `docs/style.md`, section 2\n\n\
                      If you want a new font, change the style guide first, or tell me to ignore it here.";
const MORNING: &str = "The night was quiet.\n\n\
                       - Bob corrected the footer\n- The search is still slow";
const NEW_MAIL: &str = "New mail";
const FILTER: &str = "Filter";
const CHOICE: &str = "Choice";
/// The to-do "Use them on the page".
const COLORS: u32 = 23;
const TILE: f32 = 32.0;
const INK: [u8; 3] = [0x2a, 0x2a, 0x3c];
const RED: [u8; 3] = [0xc4, 0x4a, 0x4a];
const GREEN: [u8; 3] = [0x3f, 0x9a, 0x5a];

fn form(body: &str) -> MailForm {
    MailForm {
        body: body.into(),
        ..MailForm::default()
    }
}

fn asks(body: &str) -> MailForm {
    MailForm {
        needs_answer: true,
        ..form(body)
    }
}

pub fn with(body: &str, attach: Vec<NewAttachment>) -> MailForm {
    MailForm {
        attach,
        ..form(body)
    }
}

pub const fn minute(minutes: i64) -> i64 {
    NOON + minutes * MINUTE
}

/// The footer of a page with the wrong and with the right word.
fn before_after() -> Vec<u8> {
    let mut parts = Vec::new();
    for (top, color) in [(8, RED), (48, GREEN)] {
        parts.push((8, top, 184, 32, INK));
        parts.push((16, top + 12, 60, 8, [0xc8, 0xcc, 0xdc]));
        parts.push((120, top + 12, 64, 8, color));
    }
    picture(200, 88, &parts)
}

fn columns() -> Vec<u8> {
    let mut parts = vec![(0, 0, 160, 14, INK)];
    for row in 0..4 {
        for column in 0..3 {
            parts.push((6 + column * 52, 20 + row * 14, 40, 6, [0xc8, 0xcc, 0xdc]));
        }
    }
    picture(160, 80, &parts)
}

impl Stage {
    fn read(&self, mail: MailId) {
        let read = Command::Mail(MailChange::Read { mail });
        self.floor.execute(read).unwrap();
    }

    fn archive(&self, mail: MailId) {
        let archived = true;
        let change = Command::Mail(MailChange::Archive { mail, archived });
        self.floor.execute(change).unwrap();
    }

    pub fn open_mail(&mut self) {
        self.open_prop(mailbox());
    }
}

fn mailbox() -> (f32, f32) {
    let place = Bay::MAIL.footprint();
    let middle = |tile: u8| (f32::from(tile) + 0.5) * TILE;
    (middle(place.x), middle(place.y))
}

/// The mails of a morning, on top of the tickets.
pub fn mails(stage: &mut Stage) {
    planned_tickets(stage);
    let floor = stage.floor.clone();
    let refused = floor.decline(ADA, 7, REASON, minute(-107));
    let version = "The start page shows the version.";
    let version = floor.mail(BOB, Some(8), "Show the version", form(version), minute(-84));
    let theme = "Nobody uses the theme **Old Paper**. Can I remove it?";
    let theme = floor.mail(CLEO, None, THEME, asks(theme), minute(-82));
    floor
        .answer(theme, form("Yes, remove it."), minute(-80))
        .unwrap();
    let morning = floor.mail(
        ADA,
        None,
        "Report: Saturday morning",
        form(MORNING),
        minute(-62),
    );
    let files = vec![
        bytes("before-after.png", before_after()),
        bytes("report.md", vec![b'.'; 3000]),
    ];
    floor.mail(BOB, Some(9), FOOTER, with(REPORT, files), minute(-58));
    let question = floor.mail(ADA, Some(11), QUESTION, asks(FIRST), minute(-17));
    let files = vec![bytes("export.csv", vec![b','; 4000])];
    floor
        .answer(question, with(ANSWER, files), minute(-14))
        .unwrap();
    floor.change_tickets(|list| {
        let ticket = office_core::ids::TicketId::new(11).unwrap();
        list.give(ticket, agent_id(ADA), minute(-13)).unwrap();
    });
    floor.add_message(ADA, question, asks(SECOND), minute(-8));
    for old in [version, theme, morning] {
        stage.read(old);
    }
    stage.archive(refused);
}

fn window(stage: &mut Stage) {
    mails(stage);
    stage.open_mail();
}

/// All types of mails, and the open list with the types.
fn filter(stage: &mut Stage) {
    mails(stage);
    stage.floor.submit(COLORS);
    let author = MailAuthor::Agent {
        id: agent_id(CLEO),
        name: "Cleo".into(),
    };
    let topic = Some(Topic::Todo(TodoId::new(COLORS).unwrap()));
    let text = form("The settings page has the dark colors now. Can I bring it into the office?");
    stage.floor.change_office(|_, mails| {
        let subject = "Use them on the page".into();
        mails
            .send(subject, topic, text, Vec::new(), author, minute(-4))
            .unwrap();
    });
    stage.open_mail();
    stage.press(FILTER);
}

fn filter_open(stage: &mut Stage) {
    filter(stage);
    stage.choose(CHOICE, "Work");
    stage.choose(CHOICE, "Questions");
}

fn filter_work(stage: &mut Stage) {
    filter(stage);
    stage.choose(CHOICE, "Work");
    stage.steps.push(Step::Key(Key::KEY_ESCAPE));
}

/// The filter hides the open mail, and all others.
fn filter_none(stage: &mut Stage) {
    window(stage);
    stage.press(FILTER);
    stage.choose(CHOICE, "Work");
    stage.steps.push(Step::Key(Key::KEY_ESCAPE));
}

/// The toolbar is the fullest with the button for the way back.
fn small_filter(stage: &mut Stage) {
    printer(stage);
    stage.choose("Used in", "Mail from Bob");
    stage.steps.push(Step::Resize(640, 360));
    stage.press(FILTER);
    for name in ["Work", "Reports", "Questions", "Updates"] {
        stage.choose(CHOICE, name);
    }
}

fn scrolled(stage: &mut Stage) {
    window(stage);
    stage.hover("Messages", "");
    stage.steps.push(Step::Wheel(-20.0));
}

fn report(stage: &mut Stage) {
    window(stage);
    stage.choose(MAIL, FOOTER);
}

fn answered(stage: &mut Stage) {
    window(stage);
    stage.choose(MAIL, THEME);
}

fn archived(stage: &mut Stage) {
    window(stage);
    stage.press("Show archived");
    stage.choose(MAIL, FONT);
}

fn delete(stage: &mut Stage) {
    window(stage);
    stage.press("Delete...");
}

/// The next mail is open.
fn deleted(stage: &mut Stage) {
    delete(stage);
    stage.press("Yes, delete");
}

fn small_delete(stage: &mut Stage) {
    delete(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn tab_deleted(stage: &mut Stage) {
    mails(stage);
    let mail = stage.floor.view().mails.newest().unwrap().mail.id;
    let change = Command::Mail(MailChange::Delete { mail });
    stage.floor.execute(change).unwrap();
    stage.open_tickets();
    stage.choose(TICKET, EXPORT);
}

fn empty(stage: &mut Stage) {
    tickets(stage);
    stage.open_mail();
}

/// The box with a text and one file.
fn reply(stage: &mut Stage) {
    window(stage);
    stage.press(REPLY);
    std::fs::write(stage.file("columns.png"), columns()).unwrap();
    for text in [
        "The names from the **screen**. But use one word for the date:",
        "",
        "- \"Created\", not \"Created at\"",
        "",
    ] {
        stage.steps.push(Step::Text(text));
        stage.steps.push(Step::NewLine);
    }
    stage.steps.push(Step::Text("The order is the same as in "));
    stage.steps.push(Step::Drop(&["columns.png"]));
}

fn reply_scrolled(stage: &mut Stage) {
    reply(stage);
    stage.hover("Attachment", "columns.png");
    stage.steps.push(Step::Wheel(-20.0));
}

fn reply_empty(stage: &mut Stage) {
    window(stage);
    stage.press(REPLY);
}

fn reply_preview(stage: &mut Stage) {
    reply(stage);
    stage.press("Preview");
}

fn reply_mention(stage: &mut Stage) {
    reply(stage);
    stage.steps.push(Step::Text(" @"));
}

fn reply_recording(stage: &mut Stage) {
    reply(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("and please add the time zone"));
}

fn reply_long(stage: &mut Stage) {
    reply(stage);
    for _ in 0..8 {
        stage.steps.push(Step::NewLine);
        stage.steps.push(Step::Text("One more line"));
    }
}

fn reply_error(stage: &mut Stage) {
    reply(stage);
    stage.steps.push(Step::Change(|stage| {
        stage
            .floor
            .fail_next("The message could not be saved: the disk is full.");
    }));
    stage.press("Send");
}

fn sent(stage: &mut Stage) {
    reply(stage);
    stage.floor.set_ticket_time(minute(4));
    stage.press("Send");
}

/// The new mail with a text and one file.
fn new(stage: &mut Stage) {
    window(stage);
    stage.press(NEW_MAIL);
    std::fs::write(stage.file("columns.png"), columns()).unwrap();
    stage.steps.push(Step::Text("Bigger text in the chat"));
    stage.press("Message");
    for text in [
        "The text in the chat is **too small** on my second screen.",
        "",
        "- Can you make it one step bigger?",
    ] {
        stage.steps.push(Step::Text(text));
        stage.steps.push(Step::NewLine);
    }
    stage.steps.push(Step::Text("- The picture shows it: "));
    stage.steps.push(Step::Drop(&["columns.png"]));
    stage.press("To");
    stage.choose(CHOICE, "Bob");
}

fn new_empty(stage: &mut Stage) {
    window(stage);
    stage.press(NEW_MAIL);
}

fn new_to(stage: &mut Stage) {
    new(stage);
    stage.press("To");
}

fn new_recording(stage: &mut Stage) {
    new(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("please also check it"));
}

fn new_preview(stage: &mut Stage) {
    new(stage);
    stage.press("Preview");
}

fn new_error(stage: &mut Stage) {
    new(stage);
    stage.steps.push(Step::Change(|stage| {
        stage
            .floor
            .fail_next("The message could not be saved: the disk is full.");
    }));
    stage.press("Send");
}

fn new_sent(stage: &mut Stage) {
    new(stage);
    stage.floor.set_ticket_time(minute(4));
    stage.press("Send");
}

fn bob_leaves(stage: &mut Stage) {
    // The simulation still has Bob until the next frame.
    stage.fired.push((BOB, "Bob", 2));
    stage.steps.push(Step::Change(|stage| {
        stage.floor.change(|view| {
            view.agents
                .retain(|agent| agent.summary.id != agent_id(BOB));
        });
    }));
}

/// Bob left after the mail came.
fn new_sent_left(stage: &mut Stage) {
    new_sent(stage);
    bob_leaves(stage);
}

/// Bob left before the user sent the mail.
fn new_left(stage: &mut Stage) {
    new(stage);
    bob_leaves(stage);
}

fn small_new(stage: &mut Stage) {
    new(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_new_recording(stage: &mut Stage) {
    new_recording(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_new_left(stage: &mut Stage) {
    new_left(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn many(stage: &mut Stage) {
    tickets(stage);
    for i in 0..30 {
        let subject = format!("A very long subject that does not fit into the list, number {i}");
        stage
            .floor
            .mail(BOB, None, &subject, form("Nothing new."), minute(i - 200));
    }
    stage.open_mail();
}

/// Bob does not work here any more, and the ticket of the mail is gone.
fn left(stage: &mut Stage) {
    mails(stage);
    stage.floor.change(|view| {
        view.agents
            .retain(|agent| agent.summary.id != agent_id(BOB));
    });
    stage.floor.change_tickets(|list| {
        list.delete(office_core::ids::TicketId::new(9).unwrap())
            .unwrap();
    });
    stage.open_mail();
    stage.choose(MAIL, FOOTER);
}

fn small(stage: &mut Stage) {
    window(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_reply(stage: &mut Stage) {
    reply(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn tab(stage: &mut Stage, title: &'static str) {
    mails(stage);
    stage.open_tickets();
    stage.choose(TICKET, title);
}

fn tab_needs_you(stage: &mut Stage) {
    tab(stage, EXPORT);
}

fn tab_done(stage: &mut Stage) {
    tab(stage, FOOTER);
}

fn tab_planned(stage: &mut Stage) {
    tab_done(stage);
    stage.press("x Planned");
}

fn tab_declined(stage: &mut Stage) {
    tab(stage, FONT);
}

fn tab_small(stage: &mut Stage) {
    tab_done(stage);
    stage.steps.push(Step::Resize(640, 360));
}

/// A file of a mail, and of a ticket.
fn printer(stage: &mut Stage) {
    mails(stage);
    let view = stage.floor.view();
    let file = view.printer.newest();
    let file = file.iter().find(|view| view.file.name == "report.md");
    let file = file.unwrap().file.id;
    stage.ticket(
        2,
        "Read the report",
        "",
        vec![NewAttachment {
            name: "report.md".into(),
            data: office_core::ticket::AttachmentData::Printer(file),
        }],
        TicketSource::user(),
    );
    stage.open_printer();
    stage.choose("File", "report.md");
}

/// A build server writes to Bob, and he answers.
fn external(stage: &mut Stage) {
    mails(stage);
    let ci = MailAuthor::External("Nightly CI".into());
    let form = MailForm {
        body: "2 of 193 tests failed on Windows. The log is in the file.".into(),
        attach: vec![bytes("test.log", b"2 tests failed\n".to_vec())],
        ..MailForm::default()
    };
    stage.floor.set_ticket_time(minute(5));
    let subject = "The tests fail on Windows".into();
    let mail = stage.floor.inbound_mail(agent_id(BOB), subject, form, ci);
    let mail = mail.unwrap();
    stage.floor.change_office(|_, mails| {
        let form = MailForm {
            body: "I look at the two tests of the cart now.".into(),
            ..MailForm::default()
        };
        let bob = MailAuthor::Agent {
            id: agent_id(BOB),
            name: "Bob".into(),
        };
        mails.reply(mail, form, Vec::new(), bob, minute(7)).unwrap();
    });
    stage.open_mail();
}

fn external_file(stage: &mut Stage) {
    external(stage);
    stage.choose("Attachment", "test.log");
}

fn room(stage: &mut Stage, count: i64) {
    stage.install_tickets();
    for i in 0..count {
        stage
            .floor
            .mail(ADA, None, QUESTION, asks(FIRST), minute(i));
    }
}

fn room_empty(stage: &mut Stage) {
    room(stage, 0);
}

fn room_one(stage: &mut Stage) {
    room(stage, 1);
}

/// The first mail is on its way.
fn room_letter(stage: &mut Stage) {
    room(stage, 0);
    stage.steps.push(Step::Change(|stage| {
        stage.floor.mail(ADA, None, QUESTION, asks(FIRST), NOON);
    }));
}

fn room_many(stage: &mut Stage) {
    room(stage, 14);
}

fn room_hover(stage: &mut Stage) {
    room(stage, 3);
    stage.is_window = true;
    stage.pointer = Some(mailbox());
}

const BRINGS: &[Stand] = &[
    Stand(ADA, Pose::Brings, 176, 384, Down),
    lounge(BOB),
    lounge(CLEO),
];
const DROPS: &[Stand] = &[at(ADA, Pose::Drops), lounge(BOB), lounge(CLEO)];
/// Bob is gone.
const LEFT: &[Stand] = &[lounge(ADA), lounge(CLEO)];
const HOVER: &[Stand] = &[seat(ADA), lounge(BOB), lounge(CLEO)];

pub const MAIL_ROOMS: &[Scene] = &[
    scene("v2-mail-room-empty", 0.5, room_empty, TEAM),
    scene("v2-mail-room-brings", 0.5, room_letter, BRINGS),
    scene("v2-mail-room-letter", 0.2, room_letter, DROPS),
    scene("v2-mail-room-slot", 0.55, room_letter, DROPS),
    scene("v2-mail-room-flag", 1.2, room_letter, DROPS),
    scene("v2-mail-room-one", 0.5, room_one, TEAM),
    scene("v2-mail-room-many", 0.5, room_many, TEAM),
    scene("v2-mail-room-hover", 0.5, room_hover, HOVER),
];

pub const MAIL_SCENES: &[Scene] = themes! {
    "v2-mail-read", window, TEAM;
    "v2-mail-scrolled", scrolled, TEAM;
    "v2-mail-filter-open", filter_open, TEAM;
    "v2-mail-filter-work", filter_work, TEAM;
    "v2-mail-filter-none", filter_none, TEAM;
    "v2-mail-small-filter", small_filter, TEAM;
    "v2-mail-report", report, TEAM;
    "v2-mail-answered", answered, TEAM;
    "v2-mail-archived", archived, TEAM;
    "v2-mail-delete", delete, TEAM;
    "v2-mail-deleted", deleted, TEAM;
    "v2-mail-small-delete", small_delete, TEAM;
    "v2-mail-ticket-deleted", tab_deleted, TEAM;
    "v2-mail-empty", empty, TEAM;
    "v2-mail-reply", reply, TEAM;
    "v2-mail-reply-scrolled", reply_scrolled, TEAM;
    "v2-mail-reply-empty", reply_empty, TEAM;
    "v2-mail-reply-preview", reply_preview, TEAM;
    "v2-mail-reply-mention", reply_mention, TEAM;
    "v2-mail-reply-recording", reply_recording, TEAM;
    "v2-mail-reply-long", reply_long, TEAM;
    "v2-mail-reply-error", reply_error, TEAM;
    "v2-mail-sent", sent, TEAM;
    "v2-mail-new", new, TEAM;
    "v2-mail-new-empty", new_empty, TEAM;
    "v2-mail-new-to", new_to, TEAM;
    "v2-mail-new-recording", new_recording, TEAM;
    "v2-mail-new-preview", new_preview, TEAM;
    "v2-mail-new-error", new_error, TEAM;
    "v2-mail-new-sent", new_sent, TEAM;
    "v2-mail-new-sent-left", new_sent_left, TEAM;
    "v2-mail-new-left", new_left, TEAM;
    "v2-mail-small-new", small_new, TEAM;
    "v2-mail-small-new-recording", small_new_recording, TEAM;
    "v2-mail-small-new-left", small_new_left, TEAM;
    "v2-mail-many", many, TEAM;
    "v2-mail-left", left, LEFT;
    "v2-mail-small", small, TEAM;
    "v2-mail-small-reply", small_reply, TEAM;
    "v2-mail-ticket-needs-you", tab_needs_you, TEAM;
    "v2-mail-ticket-done", tab_done, TEAM;
    "v2-mail-ticket-planned", tab_planned, TEAM;
    "v2-mail-ticket-declined", tab_declined, TEAM;
    "v2-mail-ticket-small", tab_small, TEAM;
    "v2-mail-printer", printer, TEAM;
    "v2-mail-external", external, TEAM;
    "v2-printer-external", external_file, TEAM;
};
