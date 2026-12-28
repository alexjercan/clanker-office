//! The mails: an agent writes and goes on, the answer of the user comes back, and ended work has a report.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::{
    Floor, Hold, World, create, inputs, number, rows, set_handler, set_todo, ticket, until,
    wait_row, wait_status,
};
use office_core::agent::ProcessState;
use office_core::api::{
    Command, FileChange, MailChange, OfficeApi, OpenAnswer, OpenState, Outcome, TicketChange,
};
use office_core::event::Activity;
use office_core::harness::Harness;
use office_core::ids::{AgentId, MailId};
use office_core::mail::{MAIL_FILE, MailAuthor, MailForm, MailList, MailView};
use office_core::printer::{FileOwner, PRINTER_FILE};
use office_core::ticket::{
    AttachmentData, NewAttachment, TICKETS_FILE, TicketHandler, TicketStatus,
};
use office_core::todo::{TodoChange, TodoFields, TodoStatus};
use office_core::transcript::MAIL_RECEIVED;
use serde_json::{Value, json};

const SLEEP: Duration = Duration::from_millis(300);
/// Work would arrive long before this time.
const QUIET: Duration = Duration::from_millis(700);

fn mail_id(id: u32) -> MailId {
    MailId::new(id).unwrap()
}

fn mail(floor: &Floor<'_>, id: u32) -> MailView {
    let mails = floor.view().mails.clone();
    mails.get(mail_id(id)).expect("the mail exists").clone()
}

fn mail_rows(floor: &Floor<'_>, agent: AgentId) -> Vec<String> {
    common::named_rows(floor, agent, MAIL_RECEIVED)
}

fn wait_mail_row(floor: &Floor<'_>, agent: AgentId, row: &str) {
    until(&format!("the agent has {row:?}"), || {
        let rows = mail_rows(floor, agent);
        rows.iter().any(|text| text == row).then_some(())
    });
}

fn answer(body: &str) -> MailForm {
    MailForm {
        body: body.into(),
        ..MailForm::default()
    }
}

/// The result comes after the message is on the disk.
fn reply(floor: &Floor<'_>, id: u32, form: MailForm) -> Result<(), String> {
    let result = floor.api.reply_mail(mail_id(id), form);
    result.recv_timeout(common::LIMIT).unwrap()
}

/// The prompt with all these parts, in this order.
fn wait_prompt(world: &World, harness: Harness, parts: &[&str]) {
    until(&format!("a prompt with {parts:?}"), || {
        let texts = inputs(world, harness);
        let has_all = |text: &&String| {
            let mut rest = text.as_str();
            parts.iter().all(|part| {
                let place = rest.find(part);
                rest = place.map_or("", |place| &rest[place + part.len()..]);
                place.is_some()
            })
        };
        texts.iter().find(has_all).map(|_| ())
    });
}

fn sent(floor: &Floor<'_>) -> Vec<(MailId, String)> {
    let events = floor.api.drain_events().events;
    let events = events.into_iter().filter_map(|event| match event.activity {
        Activity::SendMail { mail, subject } => Some((mail, subject)),
        _ => None,
    });
    events.collect()
}

fn status(floor: &Floor<'_>, id: u32) -> TicketStatus {
    ticket(floor, number(id)).status
}

fn ticket_mail(floor: &Floor<'_>, id: u32) -> Option<u32> {
    ticket(floor, number(id)).mail.map(MailId::get)
}

#[test]
fn new_mail_wakes_the_selected_agent_and_does_not_follow_the_lead() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let bob = floor.hire("Bob", Harness::Codex, None);
    floor.wait_asleep(bob);
    let hold = Hold::new(&world);
    floor.prompt(lead, "Check mail permissions.");
    wait_prompt(&world, Harness::Claude, &["Check mail permissions."]);
    let image = world.path("shot.png");
    fs::write(&image, "image").unwrap();
    let mut draft = answer("Please review.");
    draft.attach = vec![NewAttachment::from_file(image, &[])];
    let result = floor.api.send_user_mail(bob, "Review".into(), draft);
    let id = result.recv_timeout(common::LIMIT).unwrap().unwrap();
    let saved = fs::read(floor.state_folder().join(MAIL_FILE)).unwrap();
    let saved = MailList::parse(&saved, |_| true).unwrap();
    assert_eq!(saved.get(id).unwrap().agent(), Some((bob, "Bob")));
    let view = mail(&floor, id.get());
    let file = &view.files[0][0];
    assert_eq!(fs::read_to_string(&file.path).unwrap(), "image");
    let printer = floor.view().printer.clone();
    assert_eq!(printer.get(file.file).unwrap().file.owner, FileOwner::User);
    wait_mail_row(&floor, bob, "#1: Review");
    wait_prompt(
        &world,
        Harness::Codex,
        &["The user sent mail #1", "Please review."],
    );
    assert!(!mail(&floor, 1).mail.waits());
    let change = json!({"id": id, "body": "Reviewed."});
    let wrong = world
        .mcp(Harness::Claude)
        .error("mail_reply", change.clone());
    assert_eq!(wrong, "Only the recipient can reply to this mail.");
    world.mcp(Harness::Codex).ok("mail_reply", change);
    drop(hold);
    reply(&floor, 1, answer("Thanks.")).unwrap();
    wait_prompt(
        &world,
        Harness::Codex,
        &["The user answered in mail #1", "Thanks."],
    );
    floor.wait_asleep(bob);
    floor.run(Command::Fire { agent: bob });
    reply(&floor, 1, answer("Follow-up.")).unwrap();
    assert!(mail(&floor, 1).mail.waits());
    assert_eq!(mail(&floor, 1).mail.agent(), Some((bob, "Bob")));
    assert!(mail_rows(&floor, lead).is_empty());
    let result = floor
        .api
        .send_user_mail(bob, "Gone".into(), answer("Hello"));
    assert_eq!(
        result.recv_timeout(common::LIMIT).unwrap().unwrap_err(),
        "Unknown agent"
    );
}

#[test]
fn a_question_frees_the_lead_and_the_answer_brings_the_ticket_back() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let hold = Hold::new(&world);
    create(&floor, "Export");
    create(&floor, "Footer");
    wait_row(&floor, ada, "#1: Export");
    floor.api.drain_events();
    let tools = world.mcp(Harness::Claude);
    fs::write(world.project().join("shot.png"), "image").unwrap();
    let question = json!({"subject": "Which format?", "body": "CSV or Excel?", "ticket_id": 1,
        "needs_answer": true, "paths": ["shot.png"]});
    let mail_entry = tools.ok("mail_send", question);
    assert_eq!(
        (&mail_entry["id"], &mail_entry["ticket_id"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(sent(&floor), [(mail_id(1), "Which format?".to_owned())]);

    // The ticket waits for the user. The file is in the printer.
    assert_eq!(status(&floor, 1), TicketStatus::NeedsYou);
    assert_eq!(ticket_mail(&floor, 1), Some(1));
    let view = mail(&floor, 1);
    assert!(view.mail.unread && view.mail.needs_answer());
    let file = &view.files[0][0];
    assert_eq!(fs::read_to_string(&file.path).unwrap(), "image");
    let printer = floor.view().printer.clone();
    let stored = printer.get(file.file).unwrap();
    assert_eq!(stored.mails, [mail_id(1)]);
    assert!(matches!(&stored.file.owner, FileOwner::Agent { name, .. } if name == "Ada"));
    let delete = Command::File(FileChange::Delete { file: file.file });
    assert_eq!(
        floor.error(delete),
        "A ticket, a mail, or a to-do uses this file, so it stays."
    );
    let retry = TicketChange::Retry { ticket: number(1) };
    floor.error(Command::Ticket(retry));

    // The lead plans the next ticket. The answer waits for the end of its turn.
    hold.only("ticket #2");
    wait_row(&floor, ada, "#2: Footer");
    let mut excel = answer("Excel, please.");
    excel.attach = vec![NewAttachment {
        name: "shot.png".into(),
        data: AttachmentData::Printer(file.file),
    }];
    reply(&floor, 1, excel).unwrap();
    assert_eq!(status(&floor, 1), TicketStatus::Planning);
    let view = mail(&floor, 1);
    assert!(view.mail.waits() && !view.mail.unread);
    assert_eq!(view.mail.last().author, MailAuthor::User);
    assert_eq!(view.files[0][0].file, view.files[1][0].file, "one copy");
    std::thread::sleep(QUIET);
    assert_eq!(rows(&floor, ada).len(), 2);
    let early = tools.error("ticket_plan", json!({"id": 1, "todo_ids": [1]}));
    assert!(
        early.contains("Only the agent that has this ticket now"),
        "{early}"
    );
    for title in ["Fix the footer", "Export to Excel"] {
        tools.ok("todo_create", json!({"title": title, "status": "blocked"}));
    }
    tools.ok("ticket_plan", json!({"id": 2, "todo_ids": [1]}));

    // Now it gets the ticket again, with the full chain.
    hold.only("ticket #1");
    until("the lead has the ticket again", || {
        (rows(&floor, ada) == ["#1: Export", "#2: Footer", "#1: Export"]).then_some(())
    });
    let parts = [
        "ticket #1",
        "Which format?",
        "CSV or Excel?",
        "Excel, please.",
        "ticket_plan",
    ];
    wait_prompt(&world, Harness::Claude, &parts);
    assert!(!mail(&floor, 1).mail.waits());
    assert!(
        mail_rows(&floor, ada).is_empty(),
        "the answer comes one time"
    );
    tools.ok("ticket_plan", json!({"id": 1, "todo_ids": [2]}));
    assert_eq!(status(&floor, 1), TicketStatus::Planned);
    assert_eq!(ticket_mail(&floor, 1), None);

    // The last to-do ends, so the lead writes the report.
    hold.only("Write the report");
    set_todo(&floor, 2, TodoStatus::Completed);
    wait_mail_row(&floor, ada, "Report for ticket #1: Export");
    assert_eq!(
        (status(&floor, 1), ticket_mail(&floor, 1)),
        (TicketStatus::Done, None)
    );
    let report = json!({"subject": "Export", "body": "Done.", "ticket_id": 1, "file_ids": [1]});
    tools.ok("mail_send", report);
    assert_eq!(ticket_mail(&floor, 1), Some(2));
    let view = mail(&floor, 2);
    assert!(view.mail.report && view.files[0].len() == 1);
    drop(hold);

    // The same work needs no second report. New work needs one, in the same mail.
    set_todo(&floor, 2, TodoStatus::Blocked);
    assert_eq!(status(&floor, 1), TicketStatus::Planned);
    set_todo(&floor, 2, TodoStatus::Completed);
    std::thread::sleep(QUIET);
    assert_eq!(mail_rows(&floor, ada).len(), 1);
    let hold = Hold::on(&world, "Write the report");
    reply(&floor, 2, answer("Add a header.")).unwrap();
    wait_mail_row(&floor, ada, "#2: Export");
    let parts = [
        "mail #2",
        "Add a header.",
        "The status of ticket #1 is done",
        "ticket_plan",
    ];
    wait_prompt(&world, Harness::Claude, &parts);
    tools.ok(
        "todo_create",
        json!({"title": "Header", "status": "blocked"}),
    );
    tools.ok("ticket_plan", json!({"id": 1, "todo_ids": [3]}));
    set_todo(&floor, 3, TodoStatus::Completed);
    let row = "Report for ticket #1: Export";
    until("the lead writes the second report", || {
        let found = mail_rows(&floor, ada);
        (found.iter().filter(|text| *text == row).count() == 2).then_some(())
    });
    wait_prompt(&world, Harness::Claude, &["Call mail_reply with mail #2"]);
    tools.ok("mail_reply", json!({"id": 2, "body": "It has a header."}));
    assert_eq!(mail(&floor, 2).mail.messages.len(), 3);
    drop(hold);
    std::thread::sleep(QUIET);
    assert_eq!(mail_rows(&floor, ada).len(), 3);
}

#[test]
fn a_refusal_is_a_mail_and_a_reply_can_start_the_ticket_again() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    let hold = Hold::new(&world);
    create(&floor, "Colors");
    wait_row(&floor, ada, "#1: Colors");
    floor.api.drain_events();
    let decline = json!({"id": 1, "reason": "The colors are good."});
    world
        .mcp(Harness::Codex)
        .ok("ticket_decline", decline.clone());
    assert_eq!(
        (status(&floor, 1), ticket_mail(&floor, 1)),
        (TicketStatus::Declined, Some(1))
    );
    let view = mail(&floor, 1);
    assert_eq!(view.mail.subject, "Colors");
    assert_eq!(view.mail.last().body, "The colors are good.");
    let events = sent(&floor);
    assert_eq!(events, [(mail_id(1), "Colors".to_owned())], "one walk");

    // Archived mails come back with a new message.
    let archive = MailChange::Archive {
        mail: mail_id(1),
        archived: true,
    };
    floor.run(Command::Mail(archive));
    assert!(mail(&floor, 1).mail.archived && !mail(&floor, 1).mail.unread);

    // The answer wakes the agent.
    drop(hold);
    floor.wait_asleep(ada);
    let hold = Hold::new(&world);
    reply(&floor, 1, answer("I want red.")).unwrap();
    assert!(!mail(&floor, 1).mail.archived);
    assert_eq!(
        status(&floor, 1),
        TicketStatus::Declined,
        "the lead decides"
    );
    wait_mail_row(&floor, ada, "#1: Colors");
    let parts = [
        "I want red.",
        "The status of ticket #1 is declined",
        "ticket_plan",
    ];
    wait_prompt(&world, Harness::Codex, &parts);
    let tools = world.mcp(Harness::Codex);
    tools.ok("todo_create", json!({"title": "Red", "status": "blocked"}));
    tools.ok("ticket_plan", json!({"id": 1, "todo_ids": [1]}));
    assert_eq!(status(&floor, 1), TicketStatus::Planned);

    // `Try again` works without a message. The next refusal knows the old chain, but it is a new mail.
    create(&floor, "Fonts");
    hold.only("ticket #2");
    wait_row(&floor, ada, "#2: Fonts");
    let tools = world.mcp(Harness::Codex);
    let no = |reason: &str| json!({"id": 2, "reason": reason});
    tools.ok("ticket_decline", no("The fonts are good."));
    floor.run(Command::Ticket(TicketChange::Retry { ticket: number(2) }));
    drop(hold);
    let _hold = Hold::on(&world, "The fonts are good.");
    until("the lead has the ticket again", || {
        (rows(&floor, ada).len() == 3).then_some(())
    });
    wait_prompt(
        &world,
        Harness::Codex,
        &["ticket #2", "The fonts are good.", "What to do"],
    );
    let tools = world.mcp(Harness::Codex);
    tools.ok("ticket_decline", no("Still good."));
    assert_eq!(ticket_mail(&floor, 2), Some(3));
}

#[test]
fn bigger_tasks_have_a_report_with_one_reminder() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let bob = floor.hire("Bob", Harness::Pi, Some(ada));
    // One of the user alone, and one without subtasks.
    let task = |title: &str, agent| {
        floor.todo(TodoFields {
            title: Some(title.into()),
            assigned_to: Some(agent),
            status: Some(TodoStatus::Blocked),
            ..TodoFields::default()
        })
    };
    let single = task("Single", Some(bob));
    let big = task("Big", Some(bob));
    floor.run(Command::Todo(TodoChange::Create {
        parent: Some(big),
        created_by: None,
        fields: TodoFields {
            title: Some("Part".into()),
            ..TodoFields::default()
        },
    }));
    set_todo(&floor, single.get(), TodoStatus::Completed);
    std::thread::sleep(QUIET);
    assert!(mail_rows(&floor, bob).is_empty(), "the task is still open");
    floor.wait_asleep(bob);
    // The task ends with its last subtask.
    set_todo(&floor, 3, TodoStatus::Completed);
    // The fake writes no mail.
    let expected = [
        "Report for to-do #2: Big",
        "Reminder for the report for to-do #2: Big",
    ];
    until("the agent has one reminder", || {
        (mail_rows(&floor, bob) == expected).then_some(())
    });
    floor.wait_asleep(bob);
    std::thread::sleep(QUIET);
    assert_eq!(mail_rows(&floor, bob), expected, "no third request");
    assert!(floor.view().mails.mails.is_empty() && mail_rows(&floor, ada).is_empty());

    // The user stops the turn of a report.
    let hold = Hold::on(&world, "Write the report");
    set_todo(&floor, 3, TodoStatus::Blocked);
    let new = floor.run(Command::Todo(TodoChange::Create {
        parent: None,
        created_by: Some(bob),
        fields: TodoFields {
            title: Some("Next".into()),
            ..TodoFields::default()
        },
    }));
    let Outcome::Todo(Some(next)) = new else {
        panic!("{new:?}");
    };
    floor.run(Command::Todo(TodoChange::Create {
        parent: Some(next),
        created_by: Some(bob),
        fields: TodoFields {
            title: Some("Step".into()),
            status: Some(TodoStatus::Completed),
            ..TodoFields::default()
        },
    }));
    set_todo(&floor, next.get(), TodoStatus::Completed);
    wait_mail_row(&floor, bob, "Report for to-do #4: Next");
    floor.run(Command::Cancel { agent: bob });
    drop(hold);
    floor.wait_asleep(bob);
    assert_eq!(mail_rows(&floor, bob).len(), 3, "no reminder after a stop");
}

#[test]
fn an_answer_for_an_agent_that_left_goes_to_the_team_lead() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let bob = floor.hire("Bob", Harness::Codex, None);
    set_handler(&floor, TicketHandler::Agent(bob));
    let hold = Hold::new(&world);
    for title in ["Colors", "Fonts"] {
        create(&floor, title);
    }
    wait_row(&floor, bob, "#1: Colors");
    let tools = world.mcp(Harness::Codex);
    tools.ok(
        "ticket_decline",
        json!({"id": 1, "reason": "They are good."}),
    );
    hold.only("ticket #2");
    wait_row(&floor, bob, "#2: Fonts");
    let ask =
        json!({"subject": "Which font?", "body": "Serif?", "ticket_id": 2, "needs_answer": true});
    tools.ok("mail_send", ask);
    set_handler(&floor, TicketHandler::Nobody);
    drop(hold);
    floor.until("Bob is free", bob, |agent| !agent.summary.turn.is_busy());
    floor.run(Command::Fire { agent: bob });
    let hold = Hold::new(&world);
    reply(&floor, 1, answer("Not for me.")).unwrap();
    wait_mail_row(&floor, lead, "#1: Colors");
    let parts = [
        "Bob wrote this mail and left",
        "They are good.",
        "Not for me.",
    ];
    wait_prompt(&world, Harness::Claude, &parts);
    assert_eq!(ticket(&floor, number(1)).ticket.handler(), Some(lead));
    let tools = world.mcp(Harness::Claude);
    tools.ok("todo_create", json!({"title": "Red", "status": "blocked"}));
    tools.ok("ticket_plan", json!({"id": 1, "todo_ids": [1]}));

    // The ticket with the question goes to the lead too, although nobody gets new tickets.
    reply(&floor, 2, answer("Yes.")).unwrap();
    assert_eq!(status(&floor, 2), TicketStatus::Planning);
    hold.only("ticket #2");
    wait_row(&floor, lead, "#2: Fonts");
    wait_prompt(&world, Harness::Claude, &["ticket #2", "Serif?", "Yes."]);
}

#[test]
fn an_away_agent_gets_the_answer_after_its_return() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Pi, None);
    let hold = Hold::new(&world);
    floor.prompt(ada, "hello");
    until("the harness runs", || {
        (!inputs(&world, Harness::Pi).is_empty()).then_some(())
    });
    let news =
        json!({"subject": "News", "body": "A theme is old. Remove it?", "needs_answer": true});
    world.mcp(Harness::Pi).ok("mail_send", news);
    drop(hold);
    world.set(Harness::Pi, "account", "out");
    until("the turn ended", || {
        (!floor.agent(ada).summary.turn.is_busy()).then_some(())
    });
    floor.prompt(ada, "fail");
    floor.wait_away(ada);
    reply(&floor, 1, answer("Yes, remove it.")).unwrap();
    std::thread::sleep(QUIET);
    assert!(mail_rows(&floor, ada).is_empty() && mail(&floor, 1).mail.waits());
    world.set(Harness::Pi, "account", "in");
    floor.run(Command::Return { agent: ada });
    wait_mail_row(&floor, ada, "#1: News");
    assert!(!mail(&floor, 1).mail.waits());
}

#[test]
fn each_state_survives_a_restart() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let hold = Hold::new(&world);
    for title in ["Asked", "Answered", "Declined", "Done"] {
        create(&floor, title);
    }
    let ask = |id: u32| json!({"subject": "Which?", "body": format!("Question {id}"), "ticket_id": id, "needs_answer": true});
    wait_row(&floor, ada, "#1: Asked");
    let tools = world.mcp(Harness::Claude);
    tools.ok("mail_send", ask(1));
    hold.only("ticket #2");
    wait_row(&floor, ada, "#2: Answered");
    tools.ok("mail_send", ask(2));
    hold.only("ticket #3");
    wait_row(&floor, ada, "#3: Declined");
    tools.ok("ticket_decline", json!({"id": 3, "reason": "No."}));
    hold.only("ticket #4");
    wait_row(&floor, ada, "#4: Done");
    tools.ok("todo_create", json!({"title": "Work", "status": "blocked"}));
    tools.ok("ticket_plan", json!({"id": 4, "todo_ids": [1]}));
    set_todo(&floor, 1, TodoStatus::Completed);
    let report = json!({"subject": "Done", "body": "It works.", "ticket_id": 4});
    tools.ok("mail_send", report);
    for id in [1, 3] {
        floor.run(Command::Mail(MailChange::Read { mail: mail_id(id) }));
    }
    let archive = MailChange::Archive {
        mail: mail_id(4),
        archived: true,
    };
    floor.run(Command::Mail(archive));
    // The lead still works on ticket #4, so this answer waits.
    reply(&floor, 2, answer("The answer")).unwrap();
    let old = floor.view().mails.clone();
    let file = floor.state_folder().join(MAIL_FILE);
    drop((hold, floor));
    let hold_file = world.path("fake/hold");
    fs::write(&hold_file, "").unwrap();
    world.shutdown();
    let saved = MailList::parse(&fs::read(&file).unwrap(), |_| true).unwrap();
    assert_eq!(saved.len(), 4);
    fs::write(&hold_file, "ticket #2").unwrap();
    world.start();
    let floor = world.open();
    assert_eq!(floor.view().mails.mails.len(), old.mails.len());
    let flags = |id| {
        let mail = mail(&floor, id).mail;
        (mail.unread, mail.archived, mail.report)
    };
    assert_eq!(flags(1), (false, false, false));
    assert_eq!(flags(3), (false, false, false));
    assert_eq!(flags(4), (false, true, true));
    let states = [1, 3, 4].map(|id| (status(&floor, id), ticket_mail(&floor, id)));
    let expected = [
        (TicketStatus::NeedsYou, Some(1)),
        (TicketStatus::Declined, Some(3)),
        (TicketStatus::Done, Some(4)),
    ];
    assert_eq!(states, expected);
    // The answer starts the agent again.
    until("the lead has ticket #2 again", || {
        let rows = rows(&floor, ada);
        (rows.iter().filter(|row| *row == "#2: Answered").count() == 2).then_some(())
    });
    wait_prompt(
        &world,
        Harness::Claude,
        &["ticket #2", "Question 2", "The answer"],
    );
    assert_eq!(status(&floor, 2), TicketStatus::Planning);
    fs::remove_file(&hold_file).unwrap();
    wait_status(&floor, number(2), TicketStatus::NeedsYou);
    assert_eq!(ticket_mail(&floor, 2), None, "the agent gave no result");
    assert!(mail_rows(&floor, ada).is_empty(), "no report for old work");
}

#[test]
fn a_deleted_mail_leaves_its_ticket_a_way_on() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let hold = Hold::new(&world);
    for title in ["Asked", "Answered", "Declined", "Done"] {
        create(&floor, title);
    }
    fs::write(world.project().join("shot.png"), "image").unwrap();
    let ask = |subject: &str, ticket: u32| json!({"subject": subject, "body": "Tell me.", "ticket_id": ticket, "needs_answer": true});
    let tools = world.mcp(Harness::Claude);
    wait_row(&floor, ada, "#1: Asked");
    let mut first = ask("Which?", 1);
    first["paths"] = json!(["shot.png"]);
    tools.ok("mail_send", first);
    tools.ok("mail_send", ask("How many?", 1));
    hold.only("ticket #2");
    wait_row(&floor, ada, "#2: Answered");
    tools.ok("mail_send", ask("When?", 2));
    hold.only("ticket #3");
    wait_row(&floor, ada, "#3: Declined");
    tools.ok("ticket_decline", json!({"id": 3, "reason": "No."}));
    hold.only("ticket #4");
    wait_row(&floor, ada, "#4: Done");
    tools.ok("todo_create", json!({"title": "Work", "status": "blocked"}));
    tools.ok("ticket_plan", json!({"id": 4, "todo_ids": [1]}));
    set_todo(&floor, 1, TodoStatus::Completed);
    let report = json!({"subject": "Done", "body": "It works.", "ticket_id": 4});
    tools.ok("mail_send", report);
    tools.ok(
        "mail_send",
        json!({"subject": "News", "body": "Remove it?", "needs_answer": true}),
    );
    // The lead still works on ticket #4, so these answers wait.
    reply(&floor, 3, answer("The lost answer")).unwrap();
    reply(&floor, 6, answer("The lost news")).unwrap();

    let delete = |id: u32| Command::Mail(MailChange::Delete { mail: mail_id(id) });
    let reason = |id: u32| {
        let ticket = ticket(&floor, number(id));
        ticket.reason
    };
    floor.run(delete(1));
    let state = |id| (status(&floor, id), ticket_mail(&floor, id));
    assert_eq!(state(1), (TicketStatus::NeedsYou, Some(2)));
    assert_eq!(reason(1).as_deref(), Some("How many?"));
    // Its file goes only after some time.
    let printer = floor.view().printer.clone();
    let file = printer.newest()[0];
    assert!(!file.is_used() && file.file.expires_at().is_some());
    assert_eq!(floor.copies().len(), 1);
    for id in [2, 3, 4, 5, 6] {
        floor.run(delete(id));
    }
    let expected = [
        (TicketStatus::NeedsYou, None),
        (TicketStatus::Planning, None),
        (TicketStatus::Declined, None),
        (TicketStatus::Done, None),
    ];
    assert_eq!([1, 2, 3, 4].map(state), expected);
    assert_eq!(reason(1).as_deref(), Some("How many?"));
    assert_eq!(reason(3).as_deref(), Some("No."));
    assert!(floor.view().mails.mails.is_empty());
    let gone = "Mail not found in this project.";
    assert_eq!(tools.error("mail_get", json!({"id": 5})), gone);
    let again = json!({"id": 5, "body": "Hello"});
    assert_eq!(tools.error("mail_reply", again), gone);
    assert_eq!(floor.error(delete(5)), gone);
    assert_eq!(reply(&floor, 5, answer("Hello")).unwrap_err(), gone);
    let new = tools.ok("mail_send", json!({"subject": "New", "body": "x"}));
    assert_eq!(new["id"], 7, "a number is never used again");
    floor.run(delete(7));

    drop((hold, floor));
    let hold_file = world.path("fake/hold");
    fs::write(&hold_file, "").unwrap();
    world.shutdown();
    fs::write(&hold_file, "ticket #2").unwrap();
    world.start();
    let floor = world.open();
    assert!(floor.view().mails.mails.is_empty());
    assert_eq!(floor.copies().len(), 1);
    let state = |id| (status(&floor, id), ticket_mail(&floor, id));
    // The ticket is new again for a moment, until the lead gets it.
    wait_status(&floor, number(2), TicketStatus::Planning);
    assert_eq!([1, 2, 3, 4].map(state), expected);
    // The answered ticket goes back to the lead, without the answer.
    until("the lead has ticket #2 again", || {
        let rows = rows(&floor, ada);
        (rows.iter().filter(|row| *row == "#2: Answered").count() == 2).then_some(())
    });
    let texts = inputs(&world, Harness::Claude);
    assert!(!texts.iter().any(|text| text.contains("The lost")));
    fs::remove_file(&hold_file).unwrap();
    wait_status(&floor, number(2), TicketStatus::NeedsYou);
    floor.run(Command::Ticket(TicketChange::Retry { ticket: number(1) }));
    until("the lead has ticket #1 again", || {
        let rows = rows(&floor, ada);
        (rows.iter().filter(|row| *row == "#1: Asked").count() == 2).then_some(())
    });
    std::thread::sleep(QUIET);
    assert!(mail_rows(&floor, ada).is_empty(), "no answer and no report");
}

#[test]
fn a_missing_file_is_damage_and_old_work_gets_no_report() {
    let mut world = World::new();
    let floor = world.open();
    // Nobody is here, so nobody writes a report.
    let task = |title: &str, parent| {
        let fields = TodoFields {
            title: Some(title.into()),
            ..TodoFields::default()
        };
        let created_by = None;
        floor.run(Command::Todo(TodoChange::Create {
            parent,
            created_by,
            fields,
        }))
    };
    let Outcome::Todo(big) = task("Big", None) else {
        panic!("no to-do");
    };
    task("Part", big);
    set_todo(&floor, 2, TodoStatus::Completed);
    let folder = floor.state_folder();
    drop(floor);
    world.shutdown();
    for name in [MAIL_FILE, PRINTER_FILE] {
        fs::remove_file(folder.join(name)).unwrap();
    }
    world.start();
    let opening = world.office().open(&world.project());
    let OpenState::Damaged { error, repair } = world.opened(opening) else {
        panic!("the damage was not found");
    };
    for name in [MAIL_FILE, PRINTER_FILE] {
        let missing = format!("{name}: the file is missing, but this office is not new");
        assert!(error.contains(&missing), "{error}");
        assert!(!folder.join(name).exists());
    }
    assert_eq!(
        repair,
        ["The new printer is empty.", "The new file has no mails."]
    );
    let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
        panic!("the repair failed");
    };
    let floor = world.floor(id);
    let ada = floor.hire("Ada", Harness::Claude, None);
    std::thread::sleep(QUIET);
    assert!(mail_rows(&floor, ada).is_empty() && floor.view().mails.mails.is_empty());
    assert!(folder.join(MAIL_FILE).exists() && folder.join(PRINTER_FILE).exists());
}

fn change_file(path: &Path, change: impl FnOnce(&mut Value)) -> String {
    let mut state: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut state);
    let text = state.to_string();
    fs::write(path, &text).unwrap();
    text
}

#[test]
fn errors_and_damage_lose_no_mail() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let hold = Hold::new(&world);
    create(&floor, "Colors");
    wait_row(&floor, ada, "#1: Colors");
    let tools = world.mcp(Harness::Claude);
    let missing = json!({"subject": "a", "body": "b", "paths": ["nothing.png"]});
    let error = tools.error("mail_send", missing);
    assert_eq!(error, "A file path could not be resolved.");
    let wrong = json!({"subject": "a", "body": "b", "ticket_id": 9});
    let error = tools.error("mail_send", wrong);
    assert_eq!(error, "Ticket #9 not found in this project.");
    let error = tools.error(
        "mail_send",
        json!({"subject": "a", "body": "b", "file_ids": [9]}),
    );
    assert!(error.contains("not found"), "{error}");
    let token = world.mcp(Harness::Claude).token;
    let secret = token.strip_prefix("Bearer ").unwrap();
    let body = format!("The key is {secret}.");
    tools.ok(
        "mail_send",
        json!({"subject": "Which?", "body": body, "ticket_id": 1, "needs_answer": true}),
    );
    assert!(!mail(&floor, 1).mail.last().body.contains(secret));

    let folder = floor.state_folder();
    let file = folder.join(MAIL_FILE);
    let good = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    // A folder in the place of the file.
    fs::create_dir_all(file.join("block")).unwrap();
    let image = world.path("shot.png");
    fs::write(&image, "image").unwrap();
    let mut lost = answer("Red.");
    lost.attach = vec![NewAttachment::from_file(image, &[])];
    assert_eq!(
        reply(&floor, 1, lost).unwrap_err(),
        "Could not save the mails."
    );
    assert_eq!(mail(&floor, 1).mail.messages.len(), 1);
    assert_eq!(status(&floor, 1), TicketStatus::NeedsYou);
    until("the copy is gone", || {
        floor.copies().is_empty().then_some(())
    });
    let error = tools.error("mail_send", json!({"subject": "a", "body": "b"}));
    assert_eq!(error, "Could not save the mails.");
    fs::remove_dir_all(&file).unwrap();
    fs::write(&file, &good).unwrap();
    until("the disk works again", || {
        reply(&floor, 1, answer("Red.")).ok()
    });
    drop((hold, floor));
    world.shutdown();

    // The ticket and the mail both have damage. The repair keeps what is good.
    let bad = change_file(&file, |state| state["mails"][0]["id"] = json!(0));
    change_file(&folder.join(TICKETS_FILE), |state| {
        state["tickets"][0]["state"] =
            json!({"status": "needs_you", "handler": 1, "reason": "Which?", "mail": 1});
    });
    world.start();
    let opening = world.office().open(&world.project());
    let OpenState::Damaged { error, .. } = world.opened(opening) else {
        panic!("the damage was not found");
    };
    assert!(
        error.contains("mail.json") && error.contains("there is no mail #1"),
        "{error}"
    );
    let OpenState::Ready(id) = world.answer(opening, OpenAnswer::Repair) else {
        panic!("the repair failed");
    };
    let floor = world.floor(id);
    assert!(floor.view().mails.mails.is_empty());
    let left = ticket(&floor, number(1));
    assert_eq!((left.status, left.mail), (TicketStatus::NeedsYou, None));
    assert_ne!(floor.agent(ada).summary.process, ProcessState::Failed);
    let names = fs::read_dir(&folder).unwrap();
    let mut names = names.map(|entry| entry.unwrap().path());
    let copy = names.find(|path| path.to_string_lossy().contains("mail.json.damaged-"));
    assert_eq!(fs::read_to_string(copy.unwrap()).unwrap(), bad);
}
