//! The scenes of the Tickets machine: the room and its window. They are new in version 2.

use std::path::PathBuf;

use office_app::input::Key;
use office_app::preview::Pasted;
use office_core::agent::TurnState;
use office_core::api::FloorApi;
use office_core::ids::{TicketId, TodoId};
use office_core::machine::{Bay, MachinesView};
use office_core::printer::FileData;
use office_core::ticket::{
    AttachmentData, BrowserPage, GameReport, NewAttachment, TicketForm, TicketSource,
};
use office_core::todo::TodoStatus::{Completed, InProgress, Pending};
use office_machines::{OfficeMachine, builtin};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::{Task, agent_id, todos};
use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, Step, at, lounge, scene, seat};

pub const ADA: u32 = 1;
pub const BOB: u32 = 2;
pub const CLEO: u32 = 3;
const TILE: f32 = 32.0;
pub const MINUTE: i64 = 60;
pub const NOON: i64 = 12 * 60 * MINUTE;
const TICKET: &str = "Ticket";
const NEW_TICKET: &str = "New ticket";
pub const CARD: &str = "Make this card match the others";
pub const WINDOW_SIZE: &str = "Keep the size of the window";
const SEARCH: &str = "Search is slow with 3000 records";
pub const EXPORT: &str = "New export format";
const DARK: &str = "Dark mode for the settings page";
pub const FOOTER: &str = "Typo in the footer";
const VERSION: &str = "Show the version on the start page";
pub const FONT: &str = "Use Comic Sans everywhere";
const CARD_TEXT: &str = "Make this card match the others. The border is thicker, and the button is \
                         lower than in Basic and Team.\n\n\
                         ![browser-14.png](attachment:browser-14.png)\n\n\
                         > Pro $20 per month\n> Best value\n\n\
                         ```html\n<div class=\"plan big\">\n  <h3>Pro</h3> <b>$20</b>\n```";
const SIZE_TEXT: &str = "Office always opens with the **same size**. Remember the last one.\n\n\
                         ## What I expect\n\n- The size and the place come back\n\
                         - A screen that is gone is no problem\n\
                         - The details are in [notes.md](attachment:notes.md)\n\n\
                         ```json\n{\"width\": 1920, \"height\": 1052}\n```";
const PAPER: [u8; 3] = [0xf5, 0xf5, 0xf0];
const DARK_INK: [u8; 3] = [0x2a, 0x2a, 0x3c];
const LIGHT_INK: [u8; 3] = [0xc8, 0xcc, 0xdc];
const BLUE: [u8; 3] = [0x3f, 0x74, 0xc4];

fn id(number: u32) -> TicketId {
    TicketId::new(number).unwrap()
}

/// A picture of rectangles: left, top, width, height and color.
pub fn picture(
    width: usize,
    height: usize,
    parts: &[(usize, usize, usize, usize, [u8; 3])],
) -> Vec<u8> {
    let mut pixels = vec![0xff; width * height * 4];
    let whole = (0, 0, width, height, PAPER);
    for &(left, top, across, down, color) in std::iter::once(&whole).chain(parts) {
        for y in top..top + down {
            for x in left..left + across {
                pixels[(y * width + x) * 4..][..3].copy_from_slice(&color);
            }
        }
    }
    Pasted::new(width as u32, height as u32, pixels)
        .unwrap()
        .png
}

/// Three cards of a page. The one in the middle is too large.
pub fn cards() -> Vec<u8> {
    let mut parts = Vec::new();
    for (left, top, height, border, color) in [
        (8, 10, 54, 1, LIGHT_INK),
        (66, 10, 62, 2, DARK_INK),
        (126, 10, 54, 1, LIGHT_INK),
    ] {
        parts.push((left, top, 54, height, color));
        let inside = (54 - 2 * border, height - 2 * border);
        parts.push((left + border, top + border, inside.0, inside.1, PAPER));
        parts.push((left + 5, top + 6, 20, 4, DARK_INK));
        parts.push((left + 5, top + 14, 12, 8, DARK_INK));
        parts.push((left + 5, top + height - 14, 44, 8, BLUE));
    }
    picture(188, 80, &parts)
}

pub fn app_window() -> Vec<u8> {
    let mut parts = vec![(0, 0, 46, 100, DARK_INK)];
    for i in 0..3 {
        parts.push((6, 10 + i * 14, 34, 6, [0x5a, 0x5e, 0x78]));
        parts.push((54, 28 + i * 16, 144, 12, LIGHT_INK));
    }
    picture(208, 100, &parts)
}

pub fn bytes(name: &str, data: Vec<u8>) -> NewAttachment {
    NewAttachment {
        name: name.into(),
        data: AttachmentData::New(FileData::Bytes(data)),
    }
}

pub fn page(title: &str, path: &str, selector: &str) -> TicketSource {
    TicketSource::browser(BrowserPage {
        nonce: path.into(),
        url: format!("http://127.0.0.1:5173/{path}"),
        title: Some(title.into()),
        selector: selector.into(),
    })
}

impl Stage {
    pub fn install_tickets(&mut self) {
        self.minute = 5;
        for (id, name, desk) in [(ADA, "Ada", 1), (BOB, "Bob", 2), (CLEO, "Cleo", 6)] {
            self.hire(id, name, desk);
        }
        let machines = builtin::machines();
        let views = machines.iter().map(OfficeMachine::view);
        let is_shown = |id: &str| [builtin::id::TICKETS, builtin::id::MAIL].contains(&id);
        let shown = views.filter(|view| is_shown(view.id.as_str())).collect();
        self.floor.change(|view| {
            view.machines = MachinesView {
                machines: shown,
                problem: None,
            }
            .into();
        });
        self.floor.change_tickets(|_| {});
        self.files = Some(TempDir::new().unwrap());
    }

    /// Minutes from noon.
    pub fn ticket(
        &self,
        minutes: i64,
        title: &str,
        body: &str,
        attach: Vec<NewAttachment>,
        source: TicketSource,
    ) {
        self.floor.set_ticket_time(NOON + minutes * MINUTE);
        let form = TicketForm {
            title: title.into(),
            body: body.into(),
            attach,
            ..TicketForm::default()
        };
        self.floor.save(None, form, source).unwrap();
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.files.as_ref().unwrap().path().join(name)
    }

    pub fn open_tickets(&mut self) {
        let place = Bay::TICKETS.footprint();
        let middle = |tile: u8| (f32::from(tile) + 0.5) * TILE;
        self.open_prop((middle(place.x), middle(place.y)));
    }
}

fn tool(at: i64, name: &str, preview: &str) -> Value {
    json!({"at": at, "type": "tool", "name": name, "preview": preview, "state": "done"})
}

const PLAN: &[Task] = &[
    (21, DARK, InProgress, None, Some(ADA)),
    (22, "Add the dark colors", Completed, Some(21), Some(BOB)),
    (23, "Use them on the page", InProgress, Some(21), Some(CLEO)),
    (24, "Check the contrast", Pending, Some(21), Some(BOB)),
    (31, "Correct the footer", Completed, None, Some(CLEO)),
    (32, "Read the version", Completed, None, Some(BOB)),
];

/// All states of a ticket in one list.
pub fn tickets(stage: &mut Stage) {
    planned_tickets(stage);
    stage.floor.change_tickets(|list| {
        let at = |minutes: i64| NOON + minutes * MINUTE;
        let ada = agent_id(ADA);
        let reason = "The style guide of the project allows only **one** font:\n\n\
                      - `docs/style.md`, section 2"
            .into();
        list.decline(id(7), ada, reason, None, at(-107)).unwrap();
        let reason = "Ada stopped before the ticket had a plan.".into();
        list.end_planning(id(11), ada, Some(reason), at(-15))
            .unwrap();
    });
}

/// Ada has #7, #11 and #12. The others have a plan or wait.
pub fn planned_tickets(stage: &mut Stage) {
    stage.install_tickets();
    stage.floor.change(|view| view.todos = todos(PLAN).into());
    let user = || TicketSource::user();
    for _ in 1..7 {
        stage.ticket(-200, "Old", "", Vec::new(), user());
    }
    let shot = |name: &str, data| vec![bytes(name, data)];
    let site = |path: &str| page("Home", path, "footer > p");
    stage.ticket(-108, FONT, "It is **more fun**.", Vec::new(), site("font"));
    stage.ticket(-89, VERSION, "", Vec::new(), user());
    stage.ticket(-65, FOOTER, "Copyrihgt", Vec::new(), site("footer"));
    let settings = page("Settings", "settings", "main.settings");
    let text = "The settings page stays white when the rest of the app is dark.\n\n\
                ![browser-10.png](attachment:browser-10.png)\n\n> Settings\n> Theme: Dark";
    let files = shot("browser-10.png", app_window());
    stage.ticket(-39, DARK, text, files, settings);
    stage.ticket(-20, EXPORT, "Export the plan.", Vec::new(), user());
    let trace = shot("trace.txt", vec![b'.'; 9000]);
    let text = "See [trace.txt](attachment:trace.txt).";
    stage.ticket(-2, SEARCH, text, trace, user());
    let files = vec![
        bytes("before.png", app_window()),
        bytes("notes.md", vec![b'.'; 2100]),
    ];
    stage.ticket(2, WINDOW_SIZE, SIZE_TEXT, files, user());
    let files = shot("browser-14.png", cards());
    let source = page("Pricing", "pricing", "#plans > div:nth-of-type(2)");
    stage.ticket(4, CARD, CARD_TEXT, files, source);

    let tree = stage.floor.view().todos.clone();
    let ada = agent_id(ADA);
    let at = |minutes: i64| NOON + minutes * MINUTE;
    let todo = |number| TodoId::new(number).unwrap();
    stage.floor.set_ticket_time(at(-30));
    stage.floor.change_tickets(|list| {
        for old in 1..7 {
            list.delete(id(old)).unwrap();
        }
        list.give(id(7), ada, at(-108)).unwrap();

        for (ticket, start, linked) in [(8, -89, 32), (9, -65, 31), (10, -38, 21)] {
            list.give(id(ticket), ada, at(start)).unwrap();
            list.plan(id(ticket), ada, vec![todo(linked)], &tree, at(start + 2))
                .unwrap();
        }
        list.give(id(11), ada, at(-19)).unwrap();

        list.give(id(12), ada, at(-1)).unwrap();
    });
    stage.floor.change_agent(ADA, |agent| {
        agent.summary.turn = TurnState::Active;
        agent.summary.status = "Writes a to-do".into();
    });
    let create = "mcp__clanker__todo_create";
    stage.floor.set_transcript(
        ADA,
        &[
            tool(at(-1), "Ticket", &format!("#12: {SEARCH}")),
            tool(at(-1), "Read", "trace.txt"),
            tool(at(0), "Read", "src/search.rs"),
            tool(at(0), "Grep", "fn filter"),
            tool(at(1), "mcp__clanker__todo_list", "List project to-dos"),
            tool(at(1), create, "Create to-do: Make an index for the search"),
            tool(at(2), create, "Create to-do: Test it with 3000 records"),
        ],
    );
}

pub fn window(stage: &mut Stage) {
    tickets(stage);
    stage.open_tickets();
}

fn selected(stage: &mut Stage) {
    window(stage);
    stage.mark((539.0, 203.0), (600.0, 224.0));
}

fn scrolled(stage: &mut Stage) {
    window(stage);
    stage.move_to(600.0, 300.0);
    stage.steps.push(Step::Wheel(-6.0));
}

fn from_user(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, WINDOW_SIZE);
}

fn planning(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, SEARCH);
}

fn planned(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, DARK);
}

fn planned_new(stage: &mut Stage) {
    planned(stage);
    stage.press("x New");
}

fn done(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, FOOTER);
}

fn steps_gone(stage: &mut Stage) {
    planned(stage);
    stage.press("x Planning");
}

fn declined(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, FONT);
}

fn needs_user(stage: &mut Stage) {
    window(stage);
    stage.choose(TICKET, EXPORT);
}

fn delete(stage: &mut Stage) {
    from_user(stage);
    stage.press("Delete...");
}

fn game(stage: &mut Stage) {
    stage.install_tickets();
    let files = vec![
        bytes("marked.png", app_window()),
        bytes("log.txt", vec![b'.'; 9000]),
    ];
    let report = GameReport {
        nonce: "game".into(),
        game: "Nova Protocol 0.19.0".into(),
        scene: Some("Cadet: The wreck".into()),
    };
    let text = "The door stays red after the repair.\n\n\
                ![marked.png](attachment:marked.png)";
    let title = "The door stays red after the repair.";
    stage.ticket(4, title, text, files, TicketSource::game(report));
    stage.open_tickets();
}

/// The source of a build server.
pub fn build_server() -> TicketSource {
    let fields = [
        ("Branch", "master"),
        ("Commit", "fa6d6f7"),
        ("Job", "Tests on Windows"),
    ];
    let field = |(name, value): (&str, &str)| (name.to_owned(), value.to_owned());
    TicketSource {
        source: "Nightly CI".into(),
        nonce: Some("ci".into()),
        url: Some("https://ci.example.com/shop/runs/412".into()),
        fields: fields.map(field).to_vec(),
    }
}

fn external(stage: &mut Stage) {
    tickets(stage);
    let text = "2 of 193 tests failed:\n\n- `cart::the_total_is_right`\n- `cart::an_empty_cart_has_no_button`";
    let files = vec![bytes("test.log", b"2 tests failed\n".to_vec())];
    stage.ticket(4, "The tests fail on Windows", text, files, build_server());
    stage.open_tickets();
}

fn small_external(stage: &mut Stage) {
    external(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn selector(stage: &mut Stage) {
    window(stage);
    stage.press("Goes to");
    stage.hover("Choice", "Bob");
}

fn empty(stage: &mut Stage) {
    stage.install_tickets();
    stage.open_tickets();
}

/// The editor with two files and a text.
fn write(stage: &mut Stage) {
    window(stage);
    stage.press(NEW_TICKET);
    stage.steps.push(Step::Text(WINDOW_SIZE));
    stage.steps.push(Step::Key(Key::KEY_TAB));
    for (name, data) in [("before.png", app_window()), ("notes.md", vec![b'.'; 2100])] {
        std::fs::write(stage.file(name), data).unwrap();
    }
    stage
        .steps
        .push(Step::Text("Office always opens with the **same size**: "));
    stage.steps.push(Step::Drop(&["before.png"]));
    stage.steps.push(Step::NewLine);
    let text = "## What I expect";
    for text in ["", text, "- The size and the place come back"] {
        stage.steps.push(Step::Text(text));
        stage.steps.push(Step::NewLine);
    }
    stage.steps.push(Step::Text("- The details are in "));
}

fn recording(stage: &mut Stage) {
    write(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("of the notes"));
}

fn mention(stage: &mut Stage) {
    write(stage);
    stage.steps.push(Step::Drop(&["notes.md"]));
    stage.steps.push(Step::Text(" and @"));
}

fn preview(stage: &mut Stage) {
    write(stage);
    stage.steps.push(Step::Drop(&["notes.md"]));
    stage.press("Preview");
}

fn removed(stage: &mut Stage) {
    preview(stage);
    stage.choose("Remove", "notes.md");
}

fn picker(stage: &mut Stage) {
    write(stage);
    std::fs::create_dir(stage.file("screens")).unwrap();
    stage.press("Attach...");
    stage.press("Path");
    stage.steps.push(Step::Key(Key::KEY_END));
    for _ in "/project/".chars() {
        stage.steps.push(Step::Key(Key::KEY_BACKSPACE));
    }
    stage.steps.push(Step::Folder);
    stage.steps.push(Step::Text("/"));
}

/// Only the entries with these letters.
fn picker_part(stage: &mut Stage) {
    picker(stage);
    stage.steps.push(Step::Text("not"));
}

fn picker_printer(stage: &mut Stage) {
    write(stage);
    stage.press("Attach...");
    stage.press("Printer");
}

fn edit(stage: &mut Stage) {
    from_user(stage);
    stage.press("Edit");
}

fn small(stage: &mut Stage) {
    window(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn small_write(stage: &mut Stage) {
    mention(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn print(stage: &mut Stage) {
    stage.install_tickets();
    for title in [WINDOW_SIZE, SEARCH] {
        stage.ticket(0, title, "", Vec::new(), TicketSource::user());
    }
    // The first frame of a floor shows no old tickets.
    stage.steps.push(Step::Change(|stage| {
        let source = page("Pricing", "pricing", "#plans");
        stage.ticket(4, CARD, "", Vec::new(), source);
    }));
}

fn quiet(stage: &mut Stage) {
    stage.install_tickets();
}

fn hover(stage: &mut Stage) {
    tickets(stage);
    let place = Bay::TICKETS.footprint();
    let middle = |tile: u8| (f32::from(tile) + 0.5) * TILE;
    stage.is_window = true;
    stage.move_to(middle(place.x), middle(place.y));
}

fn reads(stage: &mut Stage) {
    tickets(stage);
}

pub const TEAM: &[Stand] = &[seat(ADA), lounge(BOB), lounge(CLEO)];
const READER: &[Stand] = &[at(ADA, Pose::Bay(1, 0)), lounge(BOB), lounge(CLEO)];

pub const TICKET_ROOMS: &[Scene] = &[
    scene("v2-tickets-room-print", 0.45, print, TEAM),
    scene("v2-tickets-room-fall", 1.1, print, TEAM),
    scene("v2-tickets-room-new", 2.0, print, TEAM),
    scene("v2-tickets-room-quiet", 0.5, quiet, TEAM),
    scene("v2-tickets-room-hover", 0.5, hover, TEAM),
    scene("v2-tickets-room-reads", 0.5, reads, READER),
];

pub const TICKET_SCENES: &[Scene] = themes! {
    "v2-tickets-browser", window, TEAM;
    "v2-select-ticket", selected, TEAM;
    "v2-tickets-scrolled", scrolled, TEAM;
    "v2-tickets-user", from_user, TEAM;
    "v2-tickets-planning", planning, TEAM;
    "v2-tickets-planned", planned, TEAM;
    "v2-tickets-planned-new", planned_new, TEAM;
    "v2-tickets-steps-gone", steps_gone, TEAM;
    "v2-tickets-done", done, TEAM;
    "v2-tickets-declined", declined, TEAM;
    "v2-tickets-needs-you", needs_user, TEAM;
    "v2-tickets-delete", delete, TEAM;
    "v2-tickets-selector", selector, TEAM;
    "v2-tickets-game", game, TEAM;
    "v2-tickets-external", external, TEAM;
    "v2-tickets-small-external", small_external, TEAM;
    "v2-tickets-empty", empty, TEAM;
    "v2-tickets-write", write, TEAM;
    "v2-tickets-recording", recording, TEAM;
    "v2-tickets-mention", mention, TEAM;
    "v2-tickets-preview", preview, TEAM;
    "v2-tickets-removed", removed, TEAM;
        "v2-tickets-picker", picker, TEAM;
    "v2-tickets-picker-part", picker_part, TEAM;
    "v2-tickets-picker-printer", picker_printer, TEAM;

    "v2-tickets-edit", edit, TEAM;
    "v2-tickets-small", small, TEAM;
    "v2-tickets-small-write", small_write, TEAM;
};
