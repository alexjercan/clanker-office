//! The Tickets machine and its window.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::thread::sleep;

use office_core::harness::Harness;
use office_core::ids::TicketId;
use office_core::ticket::{TICKETS_FILE, Ticket, TicketHandler, TicketList, TicketStatus};
use office_core::todo::TodoTree;
use serde_json::json;

use crate::drop::drop_files;
use crate::printer::{copy_path, stored};
use crate::screen::*;
use crate::world::*;

pub const NEW_TICKET: (u32, u32) = (451, 217);
const HIDE_DONE: (u32, u32) = (526, 217);
const GOES_TO: (u32, u32) = (861, 217);
/// The rows of the open selector.
const FIRST_HANDLER: (u32, u32) = (840, 243);
const HANDLER_STEP: u32 = 23;
/// The tabs. A finished one is wider.
const X_NEW: (u32, u32) = (695, 275);
const X_PLANNING: (u32, u32) = (770, 275);
pub const DESCRIPTION: (u32, u32) = (808, 353);
const WRITE: (u32, u32) = (861, 283);
const PREVIEW: (u32, u32) = (915, 283);
/// The buttons at the bottom.
pub const LEFT_BUTTON: (u32, u32) = (700, 454);
pub const RIGHT_BUTTON: (u32, u32) = (924, 454);
/// Beside the reply.
pub const TRY_AGAIN: (u32, u32) = (861, 454);
/// The end of "Delete...". Only a saved ticket or mail has it. The "Cancel" of a form is shorter.
const DELETE: (u32, u32) = (730, 454);
const KEEP: (u32, u32) = (840, 454);
/// The first chip, and the button before the chips.
const FIRST_CHIP: (u32, u32) = (780, 423);
const ATTACH: (u32, u32) = (707, 423);
const PATH: (u32, u32) = (853, 248);
const FIRST_ENTRY: (u32, u32) = (808, 279);
/// The right part of the window.
pub const PANE: ((usize, usize), (usize, usize)) = ((680, 240), (262, 220));
const LIST: ((usize, usize), (usize, usize)) = ((418, 240), (240, 220));

pub fn list(world: &World) -> TicketList {
    let data = fs::read(world.state(&world.project()).join(TICKETS_FILE));
    data.map_or_else(
        |_| TicketList::default(),
        |data| TicketList::parse(&data, |_| true, |_| true).unwrap(),
    )
}

pub fn wait_ticket(
    world: &World,
    id: u32,
    what: &str,
    is_it: impl Fn(&Ticket) -> bool,
) -> Arc<Ticket> {
    let id = TicketId::new(id).unwrap();
    until(what, || {
        let list = list(world);
        list.get(id).filter(|ticket| is_it(ticket)).cloned()
    })
}

fn status(ticket: &Ticket) -> TicketStatus {
    // Only a planned ticket needs the to-dos.
    ticket.status(&TodoTree::default()).0
}

pub fn open(screen: &Screen) {
    screen.click(TICKETS);
    screen.wait_window();
    sleep(MOMENT);
}

/// Write a ticket in the open window.
pub fn create(screen: &Screen, title: &str, text: &str) {
    screen.click(NEW_TICKET);
    screen.write(title);
    screen.key("Tab");
    screen.write(text);
    sleep(MOMENT);
    screen.click(RIGHT_BUTTON);
    wait_saved(screen);
}

/// The form closes later than its text is on the disk. Until then, its buttons and Escape do nothing.
pub fn wait_saved(screen: &Screen) {
    screen.wait_button("the form closes after its save", DELETE);
}

/// The picture of a part changes after an action.
pub fn changes(screen: &Screen, part: ((usize, usize), (usize, usize)), act: impl FnOnce()) {
    let before = screen.area(part.0, part.1);
    act();
    until("the picture changes", || {
        (screen.area(part.0, part.1) != before).then_some(())
    });
    sleep(MOMENT);
}

/// From the window over the agent and its to-dos to the end.
#[test]
fn a_ticket_of_the_user_gets_done() {
    let (world, screen, mut app) = office(&[form("Boss", Harness::Claude, None)]);
    let connections = connections(&world, Harness::Claude);
    let hold = world.path("fake/hold");
    fs::write(&hold, "").unwrap();
    let machine = ((660, 20), (300, 110));
    open(&screen);
    screen.save("tickets-empty");
    create(&screen, "Dark mode", "The page is *white*");
    let ticket = wait_ticket(&world, 1, "the agent gets the ticket", |ticket| {
        status(ticket) == TicketStatus::Planning
    });
    assert_eq!(ticket.title, "Dark mode");
    assert_eq!(ticket.body, "The page is *white*");
    assert_eq!(ticket.source.source, office_core::ticket::USER_SOURCE);
    wait_transcript(&world, &world.project(), "#1: Dark mode");
    sleep(MOMENT);
    screen.save("tickets-planning");
    // The bubble of the new ticket goes away.
    screen.key("Escape");
    screen.wait_room();
    screen.save("tickets-room");
    until("the machine is quiet", || {
        let before = screen.area(machine.0, machine.1);
        sleep(QUIET);
        (screen.area(machine.0, machine.1) == before).then_some(())
    });

    let mcp = new_mcp(&world, Harness::Claude, connections);
    let shown = mcp.ok("ticket_get", json!({"id": 1})).to_string();
    assert!(shown.contains("The page is *white*"), "{shown}");
    for title in ["Dark colors", "Contrast"] {
        mcp.ok("todo_create", json!({"title": title}));
    }
    mcp.ok("ticket_plan", json!({"id": 1, "todo_ids": [1, 2]}));
    wait_ticket(&world, 1, "the ticket has a plan", |ticket| {
        ticket.todos().len() == 2
    });
    fs::remove_file(&hold).unwrap();
    open(&screen);
    screen.save("tickets-planned");
    changes(&screen, PANE, || screen.click(X_PLANNING));
    screen.save("tickets-steps");
    changes(&screen, PANE, || screen.click(X_NEW));
    screen.save("tickets-first-tab");
    changes(&screen, LIST, || {
        for id in [1, 2] {
            mcp.ok("todo_update", json!({"id": id, "status": "completed"}));
        }
    });
    let ticket = wait_ticket(&world, 1, "the ticket is done", |ticket| {
        ticket
            .history
            .last()
            .is_some_and(|line| line.status == TicketStatus::Done)
    });
    let steps: Vec<TicketStatus> = ticket.history.iter().map(|line| line.status).collect();
    assert_eq!(
        steps,
        [
            TicketStatus::New,
            TicketStatus::Planning,
            TicketStatus::Planned,
            TicketStatus::Done
        ]
    );
    screen.save("tickets-done");
    changes(&screen, LIST, || screen.click(HIDE_DONE));
    screen.save("tickets-hidden");
    end(&world, &mut app);
}

/// The connection of the process that the ticket starts.
fn new_mcp(world: &World, harness: Harness, before: usize) -> Mcp {
    until("the agent has its tools", || {
        (connections(world, harness) > before).then_some(())
    });
    world.mcp(harness)
}

fn connections(world: &World, harness: Harness) -> usize {
    world.records(harness, "mcp").len()
}

/// A picture with one color.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    let pixels = [0x30, 0x90, 0xd0, 0xff].repeat((width * height) as usize);
    office_app::preview::Pasted::new(width, height, pixels)
        .unwrap()
        .png
}

/// A drop, the `@` list, a chip, the clipboard and the button.
#[test]
fn files_go_into_a_ticket_in_each_way() {
    let (world, screen, mut app) = office(&[]);
    let files = world.path("files");
    fs::create_dir(&files).unwrap();
    let path = |name: &str| files.join(name);
    fs::write(path("shot.png"), png(60, 30)).unwrap();
    fs::write(path("notes.md"), "# Notes").unwrap();
    fs::write(path("trace.txt"), "a trace").unwrap();
    open(&screen);
    drop_files(&screen, DESCRIPTION, &[&path("shot.png")]);
    sleep(MOMENT);
    screen.save("tickets-dropped");
    // The button attaches a file. The text does not change.
    screen.click(ATTACH);
    sleep(MOMENT);
    screen.click(PATH);
    screen.key("ctrl+a");
    screen.write(path("notes.md").to_str().unwrap());
    sleep(MOMENT);
    screen.save("tickets-picker");
    screen.click(FIRST_ENTRY);
    sleep(MOMENT);
    screen.write(" a@b.c @");
    sleep(MOMENT);
    screen.save("tickets-mention");
    screen.key("Down");
    screen.key("Return");
    screen.write(" ");
    screen.click(FIRST_CHIP);
    let picture = clipboard(&screen, &["-target", "image/png"], &png(50, 20));
    sleep(MOMENT);
    let edits = ((470, 140), (350, 280));
    changes(&screen, edits, || screen.key("ctrl+v"));
    drop(picture);
    screen.save("tickets-pasted");
    // The list also attaches a file.
    screen.write(" @");
    sleep(MOMENT);
    for _ in 0..3 {
        screen.key("Down");
    }
    screen.key("Return");
    sleep(MOMENT);
    screen.click(PATH);
    screen.key("ctrl+a");
    screen.write(path("trace.txt").to_str().unwrap());
    sleep(MOMENT);
    screen.key("Return");
    sleep(MOMENT);
    changes(&screen, PANE, || screen.click(PREVIEW));
    screen.save("tickets-preview");
    screen.click(WRITE);
    screen.key("Tab");
    screen.write("Files");
    sleep(MOMENT);
    screen.save("tickets-written");
    screen.click(RIGHT_BUTTON);
    let ticket = wait_ticket(&world, 1, "the ticket is there", |_| true);
    assert_eq!(ticket.title, "Files");
    let (shot, image) = (
        "![shot.png](attachment:shot.png)",
        "![image.png](attachment:image.png)",
    );
    let (notes, trace) = (
        "[notes.md](attachment:notes.md)",
        "[trace.txt](attachment:trace.txt)",
    );
    assert_eq!(
        ticket.body,
        format!("{shot} a@b.c {notes} {shot}{image} {trace}")
    );
    let copy = |name: &str| {
        let mut files = ticket.attachments.iter();
        let file = files.find(|file| file.name == name).unwrap().file;
        stored(&world)
            .get(file)
            .map(|file| copy_path(&world, file))
            .unwrap()
    };
    let read = |name: &str| fs::read(copy(name)).unwrap();
    assert_eq!(read("shot.png"), png(60, 30));
    assert_eq!(read("notes.md"), b"# Notes");
    assert_eq!(read("trace.txt"), b"a trace");
    let pasted = image_size(&copy("image.png"));
    assert_eq!(pasted, (50, 20));
    sleep(MOMENT);
    screen.save("tickets-with-files");
    end(&world, &mut app);
}

/// The width and the height in the header of a PNG file.
pub fn image_size(path: &Path) -> (u32, u32) {
    let data = fs::read(path).unwrap();
    let number = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

/// The selector, a change, the deletion, a refusal and one more attempt, also in a small window.
#[test]
fn the_user_changes_repeats_and_deletes_tickets() {
    let (world, screen, mut app) = office(&[form("Boss", Harness::Pi, None)]);
    let handler = |wanted: TicketHandler| {
        until("the handler is saved", || {
            (list(&world).handler == wanted).then_some(())
        });
    };
    open(&screen);
    screen.click(GOES_TO);
    sleep(MOMENT);
    screen.save("tickets-goes-to");
    // The team lead, the agent and nobody.
    screen.click((FIRST_HANDLER.0, FIRST_HANDLER.1 + 2 * HANDLER_STEP));
    handler(TicketHandler::Nobody);
    create(&screen, "Colors", "Red");
    wait_ticket(&world, 1, "the ticket is there", |_| true);
    sleep(MOMENT);
    screen.click(RIGHT_BUTTON);
    sleep(MOMENT);
    screen.click(DESCRIPTION);
    screen.key("ctrl+a");
    screen.write("Blue");
    sleep(MOMENT);
    screen.save("tickets-edit");
    screen.click(RIGHT_BUTTON);
    wait_ticket(&world, 1, "the ticket has another text", |ticket| {
        ticket.body == "Blue"
    });
    wait_saved(&screen);
    create(&screen, "Second", "Text");
    wait_ticket(&world, 2, "the second ticket is there", |_| true);
    sleep(MOMENT);
    screen.click(LEFT_BUTTON);
    sleep(MOMENT);
    screen.save("tickets-delete");
    screen.click(KEEP);
    sleep(MOMENT);
    screen.click(LEFT_BUTTON);
    sleep(MOMENT);
    assert_eq!(list(&world).len(), 2);
    screen.click(RIGHT_BUTTON);
    until("the ticket is gone", || {
        (list(&world).len() == 1).then_some(())
    });

    // The agent refuses the ticket. Nobody gets it for the next attempt.
    let connections = connections(&world, Harness::Pi);
    let hold = world.path("fake/hold");
    fs::write(&hold, "").unwrap();
    screen.click(GOES_TO);
    sleep(MOMENT);
    screen.click(FIRST_HANDLER);
    handler(TicketHandler::TeamLead);
    wait_ticket(&world, 1, "the agent gets the ticket", |ticket| {
        status(ticket) == TicketStatus::Planning
    });
    wait_transcript(&world, &world.project(), "#1: Colors");
    let mcp = new_mcp(&world, Harness::Pi, connections);
    mcp.ok("ticket_decline", json!({"id": 1, "reason": "Too *blue*"}));
    wait_ticket(&world, 1, "the ticket is declined", |ticket| {
        status(ticket) == TicketStatus::Declined
    });
    sleep(MOMENT);
    screen.save("tickets-declined");
    screen.click(GOES_TO);
    sleep(MOMENT);
    screen.click((FIRST_HANDLER.0, FIRST_HANDLER.1 + 2 * HANDLER_STEP));
    handler(TicketHandler::Nobody);
    screen.click(TRY_AGAIN);
    wait_ticket(&world, 1, "the ticket is new again", |ticket| {
        status(ticket) == TicketStatus::New
    });
    fs::remove_file(&hold).unwrap();

    screen.xdo(&["windowsize", "--sync", &screen.window, "640", "360"]);
    sleep(MOMENT);
    screen.save("tickets-small");
    // The same buttons at their new places.
    screen.click((44, 47));
    screen.write("Small");
    sleep(MOMENT);
    screen.save("tickets-small-form");
    screen.click((614, 312));
    wait_ticket(&world, 3, "the small window makes a ticket", |ticket| {
        ticket.title == "Small"
    });
    end(&world, &mut app);
}
