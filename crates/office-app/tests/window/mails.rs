//! The mailbox, its window, and the mails in the tabs of the tickets.

use std::fs;
use std::sync::Arc;
use std::thread::sleep;

use office_core::harness::Harness;
use office_core::ids::MailId;
use office_core::mail::{MAIL_FILE, Mail, MailAuthor, MailList};
use office_core::ticket::{Ticket, TicketState, TicketStatus};
use office_core::todo::TodoTree;
use serde_json::json;

use crate::drop::drop_files;
use crate::printer::restart;
use crate::screen::*;
use crate::tickets::{self, LEFT_BUTTON, PANE, RIGHT_BUTTON, TRY_AGAIN, changes, wait_ticket};
use crate::world::*;

/// The lower part, as for the tickets.
const MAILBOX: (u32, u32) = (928, 82);
/// The mailbox in the room.
const BOX: ((usize, usize), (usize, usize)) = ((896, 20), (64, 85));
/// The second row of the list of tickets.
const SECOND_TICKET: (u32, u32) = (538, 280);
const REPLY_FIELD: (u32, u32) = (805, 343);
/// At the right of "Delete...".
const ARCHIVE: (u32, u32) = (773, 454);

fn mails(world: &World) -> MailList {
    let data = fs::read(world.state(&world.project()).join(MAIL_FILE));
    data.map_or_else(
        |_| MailList::default(),
        |data| MailList::parse(&data, |_| true).unwrap(),
    )
}

fn wait_mail(world: &World, id: u32, what: &str, is_it: impl Fn(&Mail) -> bool) -> Arc<Mail> {
    let id = MailId::new(id).unwrap();
    until(what, || {
        mails(world).get(id).filter(|mail| is_it(mail)).cloned()
    })
}

fn has_status(ticket: &Ticket, status: TicketStatus) -> bool {
    ticket.status(&TodoTree::default()).0 == status
}

fn open(screen: &Screen) {
    screen.click(MAILBOX);
    screen.wait_window();
    sleep(MOMENT);
}

fn close(screen: &Screen) {
    screen.key("Escape");
    screen.wait_room();
}

/// The question, the answer and the report of a ticket, while the lead has other work.
#[test]
fn a_question_by_mail_does_not_stop_the_lead() {
    let (world, mut screen, mut app) = office(&[form("Boss", Harness::Claude, None)]);
    let hold = Hold::new(&world);
    let empty = screen.area(BOX.0, BOX.1);
    tickets::open(&screen);
    tickets::create(&screen, "Export", "A new format");
    wait_ticket(&world, 1, "the lead gets the ticket", |ticket| {
        has_status(ticket, TicketStatus::Planning)
    });
    tickets::create(&screen, "Footer", "A typo");
    wait_ticket(&world, 2, "the second ticket is there", |_| true);
    close(&screen);
    wait_transcript(&world, &world.project(), "#1: Export");
    let mcp = world.mcp(Harness::Claude);
    let question = json!({"subject": "Which format?", "body": "**CSV** or Excel?",
        "ticket_id": 1, "needs_answer": true});
    mcp.ok("mail_send", question);
    until("the employee brings the letter", || {
        (screen.area(BOX.0, BOX.1) != empty).then_some(())
    });
    screen.save("mail-room");
    wait_ticket(&world, 1, "the ticket needs the user", |ticket| {
        has_status(ticket, TicketStatus::NeedsYou)
    });

    // The lead has the next ticket now.
    hold.only("ticket #2");
    wait_transcript(&world, &world.project(), "#2: Footer");
    tickets::open(&screen);
    changes(&screen, PANE, || screen.click(SECOND_TICKET));
    screen.save("mail-ticket-needs-you");
    wait_mail(&world, 1, "the user read it", |mail| !mail.unread);
    changes(&screen, PANE, || screen.click(RIGHT_BUTTON));
    let notes = world.path("notes.md");
    fs::write(&notes, "# Notes").unwrap();
    screen.write("Excel, as in ");
    drop_files(&screen, REPLY_FIELD, &[&notes]);
    sleep(MOMENT);
    screen.save("mail-reply");
    screen.click(RIGHT_BUTTON);
    let mail = wait_mail(&world, 1, "the answer is saved", |mail| {
        mail.messages.len() == 2
    });
    assert_eq!(mail.last().author, MailAuthor::User);
    assert_eq!(
        mail.last().body,
        "Excel, as in [notes.md](attachment:notes.md)"
    );
    wait_ticket(&world, 1, "the ticket waits for the lead", |ticket| {
        matches!(ticket.state, TicketState::Planning { reply: Some(_), .. })
    });
    // The window goes back to the ticket.
    tickets::wait_saved(&screen);
    screen.save("mail-answered");
    close(&screen);

    // The lead ends its plan, and takes the first ticket again.
    for title in ["Fix the footer", "Export to Excel"] {
        mcp.ok("todo_create", json!({"title": title, "status": "blocked"}));
    }
    mcp.ok("ticket_plan", json!({"id": 2, "todo_ids": [1]}));
    hold.only("ticket #1");
    wait_ticket(&world, 1, "the lead reads the answer", |ticket| {
        matches!(ticket.state, TicketState::Planning { reply: None, .. })
    });
    mcp.ok("ticket_plan", json!({"id": 1, "todo_ids": [2]}));
    hold.only("Write the report");
    mcp.ok("todo_update", json!({"id": 2, "status": "completed"}));
    wait_transcript(&world, &world.project(), "Report for ticket #1: Export");
    fs::write(world.project().join("report.md"), "# Report").unwrap();
    let report = json!({"subject": "Export", "body": "Excel works.", "ticket_id": 1,
        "paths": ["report.md"]});
    mcp.ok("mail_send", report);
    wait_mail(&world, 2, "the report is saved", |mail| mail.report);
    drop(hold);

    // The next start shows the same.
    restart(&world, &mut screen, &mut app);
    assert!(screen.area(BOX.0, BOX.1) != empty, "one mail is unread");
    tickets::open(&screen);
    changes(&screen, PANE, || screen.click(SECOND_TICKET));
    screen.save("mail-ticket-done");
    wait_mail(&world, 2, "the user read it", |mail| !mail.unread);
    close(&screen);
    until("the flag is down", || {
        (screen.area(BOX.0, BOX.1) == empty).then_some(())
    });

    // Without the report, the ticket shows its to-dos.
    open(&screen);
    screen.click(LEFT_BUTTON);
    sleep(MOMENT);
    screen.save("mail-delete");
    screen.click(RIGHT_BUTTON);
    until("the report is deleted", || {
        let mails = mails(&world);
        let is_left = |id| mails.get(MailId::new(id).unwrap()).is_some();
        (is_left(1) && !is_left(2)).then_some(())
    });
    close(&screen);
    tickets::open(&screen);
    changes(&screen, PANE, || screen.click(SECOND_TICKET));
    screen.save("mail-ticket-deleted");
    end(&world, &mut app);
}

/// A refusal, a draft, the archive and one more attempt.
#[test]
fn a_refusal_comes_by_mail() {
    let (world, mut screen, mut app) = office(&[form("Boss", Harness::Pi, None)]);
    let hold = Hold::new(&world);
    tickets::open(&screen);
    tickets::create(&screen, "Colors", "Red");
    wait_transcript(&world, &world.project(), "#1: Colors");
    close(&screen);
    let reason = json!({"id": 1, "reason": "The colors are *good*."});
    world.mcp(Harness::Pi).ok("ticket_decline", reason);
    wait_ticket(&world, 1, "the ticket is declined", |ticket| {
        has_status(ticket, TicketStatus::Declined)
    });
    drop(hold);
    restart(&world, &mut screen, &mut app);
    tickets::open(&screen);
    screen.save("mail-ticket-declined");

    // The draft stays when the window closes.
    changes(&screen, PANE, || screen.click(RIGHT_BUTTON));
    screen.write("I want");
    sleep(MOMENT);
    screen.save("mail-from-ticket");
    changes(&screen, PANE, || screen.key("Escape"));
    close(&screen);
    open(&screen);
    screen.click(REPLY_FIELD);
    screen.key("ctrl+End");
    screen.write(" red.");
    sleep(MOMENT);
    screen.save("mail-draft");
    screen.click(RIGHT_BUTTON);
    let mail = wait_mail(&world, 1, "the answer is saved", |mail| {
        mail.messages.len() == 2
    });
    assert_eq!(mail.last().body, "I want red.");
    wait_mail(&world, 1, "the lead gets the answer", |mail| !mail.waits());
    tickets::wait_saved(&screen);
    screen.click(ARCHIVE);
    wait_mail(&world, 1, "the mail is archived", |mail| mail.archived);
    sleep(MOMENT);
    screen.save("mail-archived");
    close(&screen);

    tickets::open(&screen);
    screen.click(TRY_AGAIN);
    wait_ticket(&world, 1, "the ticket starts again", |ticket| {
        !has_status(ticket, TicketStatus::Declined)
    });
    screen.xdo(&["windowsize", "--sync", &screen.window, "640", "360"]);
    sleep(MOMENT);
    screen.save("mail-small");
    end(&world, &mut app);
}
