//! The Tickets machine: its animation in the room, its window and the editor.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use office_app::input::{Key, Poll};
use office_app::preview::Pasted;
use office_app::ui::canvas::{Draw, Picture, Point, Rect};
use office_app::ui::prop::Page;
use office_core::agent::TurnState;
use office_core::api::{Command, FloorApi, TicketChange};
use office_core::ids::{TicketId, TodoId};
use office_core::machine::{Bay, MachinesView};
use office_core::printer::FileData;
use office_core::ticket::{
    AttachmentData, BrowserPage, GameReport, NewAttachment, TicketForm, TicketHandler,
    TicketSource, TicketStatus,
};
use office_core::todo::{TodoChange, TodoFields, TodoStatus};
use office_machines::{OfficeMachine, builtin};
use office_sim::cues::Cue;
use office_sim::map::PropKind;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::common::{FakeFloor, agent_id, todos};
use crate::desktop::{Desktop, FLOOR, HELD, PROJECT, floor};

const ROW: &str = "Ticket";
const CHIP: &str = "Attachment";
const MENTION: &str = "Mention";
const DESCRIPTION: &str = "Description";
const NOON: i64 = 43_200;

fn id(number: u32) -> TicketId {
    TicketId::new(number).unwrap()
}

fn todo(number: u32) -> TodoId {
    TodoId::new(number).unwrap()
}

pub fn form(title: &str, body: &str) -> TicketForm {
    TicketForm {
        title: title.into(),
        body: body.into(),
        ..TicketForm::default()
    }
}

/// The machines for tickets and mail.
pub fn install_bays(floor: &FakeFloor) {
    let machines = builtin::machines();
    let views = machines.iter().map(OfficeMachine::view);
    let is_shown = |id: &str| [builtin::id::TICKETS, builtin::id::MAIL].contains(&id);
    let shown = views.filter(|view| is_shown(view.id.as_str())).collect();
    floor.change(|view| {
        view.machines = Arc::new(MachinesView {
            machines: shown,
            problem: None,
        });
    });
}

pub fn office() -> Arc<FakeFloor> {
    let floor = floor(1, PROJECT, &["Ada", "Bob"]);
    install_bays(&floor);
    floor.change_tickets(|_| {});
    floor
}

pub fn add(floor: &FakeFloor, title: &str) -> TicketId {
    floor
        .save(None, form(title, ""), TicketSource::user())
        .unwrap()
}

pub fn give(floor: &FakeFloor, ticket: u32) {
    floor.change_tickets(|list| list.give(id(ticket), agent_id(1), NOON - 180).unwrap());
}

pub fn plan(floor: &FakeFloor, ticket: u32, linked: &[u32]) {
    let tree = floor.view().todos.clone();
    let linked = linked.iter().map(|number| todo(*number)).collect();
    floor.change_tickets(|list| {
        list.plan(id(ticket), agent_id(1), linked, &tree, NOON - 60)
            .unwrap();
    });
}

fn tool(at: i64, name: &str, preview: &str, state: &str) -> Value {
    json!({"at": at, "type": "tool", "name": name, "preview": preview, "state": state})
}

/// Drop files on the window.
pub fn drop_files(desktop: &mut Desktop, files: &[&Path]) {
    desktop.app.ui.input.add(Poll {
        mouse: FLOOR,
        files: files.iter().map(|file| file.to_path_buf()).collect(),
        ..Poll::default()
    });
    desktop.frame();
}

/// A folder with an image and two texts.
pub fn files() -> (TempDir, [PathBuf; 3]) {
    let folder = tempfile::tempdir().unwrap();
    let paths = ["shot.png", "notes.md", "trace.txt"].map(|name| folder.path().join(name));
    fs::write(&paths[0], image().png).unwrap();
    fs::write(&paths[1], "# Notes").unwrap();
    fs::write(&paths[2], "a trace").unwrap();
    (folder, paths)
}

pub fn image() -> Pasted {
    Pasted::new(40, 20, vec![0x60; 40 * 20 * 4]).unwrap()
}

impl Desktop {
    pub fn open_tickets(&mut self) {
        let kind = PropKind::Machine(builtin::id::TICKETS.parse().unwrap(), Bay::TICKETS);
        self.open(&kind);
        assert!(matches!(self.app.prop().unwrap().page(), Page::Tickets));
    }

    /// The text of the open editor, as the save gets it.
    fn submit(&mut self, floor: &FakeFloor) -> office_core::ticket::Ticket {
        self.press("Create ticket", "");
        self.frame();
        let view = floor.view();
        let ticket = &view.tickets.tickets.last().unwrap().ticket;
        (**ticket).clone()
    }

    pub fn pixels(&self) -> Vec<Rect> {
        let commands = self.app.ui.canvas.commands.iter();
        commands
            .filter_map(|command| match command {
                Draw::Image {
                    picture: Picture::Pixels(_),
                    target,
                    ..
                } => Some(*target),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn new_tickets_print_one_after_the_other() {
    let (first, second) = (office(), floor(2, "/projects/beta", &["Mira"]));
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    let prints = |desktop: &mut Desktop, seconds: f32| {
        desktop.cues.clear();
        desktop.wait(seconds);
        let cues = desktop.cues.iter();
        cues.filter(|cue| **cue == Cue::TicketPrint).count()
    };
    add(&first, "Dark mode");
    add(&first, "Small margins");
    add(&first, "Deleted at once");
    first.change_tickets(|list| {
        list.delete(id(3)).unwrap();
    });
    assert_eq!(prints(&mut desktop, 1.0), 1);
    desktop.sees(&["+ #1 Dark mode"]);
    assert!(!desktop.shows("+ #2 Small margins"));
    assert!(desktop.app.is_moving());
    assert_eq!(prints(&mut desktop, 1.5), 1);
    desktop.sees(&["+ #2 Small margins"]);
    assert!(!desktop.shows("+ #1 Dark mode"));
    assert_eq!(prints(&mut desktop, 5.0), 0);
    assert!(!desktop.shows("+ #"));

    // The tickets of another floor do not come out here, and not later.
    add(&second, "For beta");
    assert_eq!(prints(&mut desktop, 1.0), 0);
    assert!(!desktop.shows("For beta"));
    desktop.app.visit(crate::common::floor_id(2));
    assert_eq!(prints(&mut desktop, 1.0), 0);
}

#[test]
fn the_machine_tells_its_state() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let kind = PropKind::Machine(builtin::id::TICKETS.parse().unwrap(), Bay::TICKETS);
    let machine = desktop.prop(&kind);
    desktop.point(machine);
    desktop.sees(&["Tickets", "Goes to Ada (team lead)"]);
    add(&floor, "One");
    add(&floor, "Two");
    give(&floor, 1);
    floor.change_tickets(|list| list.handler = TicketHandler::Nobody);
    desktop.wait(6.0);
    desktop.sees(&["Tickets", "Goes to nobody"]);
    assert!(!desktop.shows("1 new"));
}

#[test]
fn the_list_has_marks_and_hides_what_ended() {
    let floor = office();
    let page = BrowserPage {
        nonce: "one".into(),
        url: "http://localhost/plans".into(),
        title: Some("Plans".into()),
        selector: "#plans > div".into(),
    };
    floor
        .save(None, form("Card", ""), TicketSource::browser(page))
        .unwrap();
    for title in ["Refused", "Silent", "Read", "Fresh"] {
        add(&floor, title);
    }
    give(&floor, 2);
    floor.change_tickets(|list| {
        let ada = agent_id(1);
        list.decline(id(2), ada, "It is `not` possible.".into(), None, NOON)
            .unwrap();
        list.give(id(3), ada, NOON).unwrap();
        list.end_planning(id(3), ada, Some("The agent gave no result.".into()), NOON)
            .unwrap();
        list.give(id(4), ada, NOON).unwrap();
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    assert_eq!(
        desktop.items(ROW),
        ["Fresh", "Read", "Silent", "Refused", "Card"]
    );
    desktop.sees(&[
        "[*] #5 Fresh",
        "[~] #4 Read",
        "[?] #3 Silent",
        "[-] #2 Refused",
        "[*] #1 Card",
        "Browser",
    ]);
    // The newest ticket is open. There are no counts.
    desktop.sees(&["From You, 12:00"]);
    assert!(!desktop.shows("2 new"));
    for _ in 0..4 {
        desktop.key(Key::KEY_DOWN);
    }
    desktop.sees(&[
        "Browser, 12:00",
        "Plans http://localhost/plans",
        "#plans > div",
    ]);

    desktop.press(ROW, "Refused");
    desktop.sees(&["Declined by Ada, 12:00", "It is not possible.", "x New"]);
    desktop.press("Hide done", "");
    assert_eq!(desktop.items(ROW), ["Fresh", "Read", "Silent", "Card"]);
    desktop.sees(&["From You, 12:00", "Show done"]);
    desktop.press(ROW, "Silent");
    desktop.sees(&["Needs you", "The agent gave no result."]);
    floor.take_commands();
    desktop.press("Try again", "");
    let change = TicketChange::Retry { ticket: id(3) };
    assert_eq!(floor.take_commands(), [Command::Ticket(change)]);
    desktop.sees(&["[*] #3 Silent", "From You, 12:00", "Edit"]);
}

#[test]
fn a_ticket_from_a_game_names_the_game_and_the_scene() {
    let floor = office();
    for (nonce, scene) in [("one", None), ("two", Some("The wreck".into()))] {
        let report = GameReport {
            nonce: nonce.into(),
            game: "Nova Protocol 0.19.0".into(),
            scene,
        };
        floor
            .save(None, form("Red door", ""), TicketSource::game(report))
            .unwrap();
    }
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["Game, 12:00", "Nova Protocol 0.19.0", "Scene", "The wreck"]);
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["Game, 12:00", "Nova Protocol 0.19.0"]);
    assert!(!desktop.shows("Scene"));
}

/// A tool that sends tickets over the bridge.
fn external(url: Option<&str>, fields: &[(&str, &str)]) -> TicketSource {
    let field = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    TicketSource {
        source: "Nightly CI".into(),
        nonce: Some("ci".into()),
        url: url.map(str::to_owned),
        fields: fields.iter().map(field).collect(),
    }
}

#[test]
fn a_ticket_of_a_tool_shows_its_own_facts() {
    let floor = office();
    // "Page" has a meaning only for the browser.
    let fields = [("Page", "7"), ("Branch", "main"), ("Note", "")];
    let source = external(Some("https://ci.example/runs/7"), &fields);
    floor.save(None, form("Red build", ""), source).unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&[
        "Nightly CI  12:00",
        "From   Nightly CI, 12:00",
        "URL    https://ci.example/runs/7",
        "Page   7",
        "Branch main",
        "Note",
    ]);
}

#[test]
fn many_facts_scroll_with_the_text() {
    let floor = office();
    let names: Vec<String> = (0..40).map(|i| format!("Step {i}")).collect();
    let fields: Vec<_> = names.iter().map(|name| (&**name, "ok")).collect();
    let source = external(None, &fields);
    floor
        .save(None, form("Red build", "The end"), source)
        .unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["From    Nightly CI", "Step 0  ok"]);
    assert!(!desktop.shows("The end"));
    let place = desktop.find("Step 5").unwrap().center();
    for _ in 0..60 {
        desktop.wheel(place, -3.0);
    }
    desktop.sees(&["Step 39 ok", "The end"]);
}

#[test]
fn a_long_name_of_a_fact_leaves_space_for_its_value() {
    let floor = office();
    let long = "Name ".repeat(60);
    let source = external(None, &[(long.trim(), "The value")]);
    floor.save(None, form("Red build", ""), source).unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["Name Name", "The value"]);
}

#[test]
fn the_tabs_show_each_stage() {
    let floor = office();
    add(&floor, "Dark mode");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    // The later tabs are disabled.
    desktop.sees(&["Planning", "Planned", "Done"]);
    assert!(desktop.control("Planning", "").is_none());

    give(&floor, 1);
    floor.change_agent(1, |agent| {
        agent.summary.turn = TurnState::Active;
        agent.summary.status = "Thinking".into();
    });
    floor.set_transcript(
        1,
        &[
            tool(NOON - 400, "Read", "old.rs", "done"),
            tool(NOON - 180, "Ticket", "#1: Dark mode", "done"),
            tool(NOON - 120, "Read", "src/theme.rs", "done"),
        ],
    );
    desktop.frame();
    // The window follows the status until the user selects a tab.
    desktop.sees(&["by Ada, 11:57", "for 3 minutes"]);
    desktop.sees(&["11:58", "Read src/theme.rs", "now", "Thinking"]);
    assert!(!desktop.shows("old.rs"));
    floor.add_record(1, tool(NOON - 90, "Bash", "cargo test", "running"));
    desktop.frame();
    desktop.sees(&["cargo test"]);
    assert!(!desktop.shows("Thinking"));
    desktop.press("x New", "");
    desktop.sees(&["From You, 12:00"]);
    assert!(desktop.control("Edit", "").is_none());
    desktop.press("Planning", "");

    let tree = todos(&[
        (1, "Colors", TodoStatus::InProgress, None, Some(1)),
        (2, "Dark colors", TodoStatus::Completed, Some(1), Some(2)),
        (3, "Contrast", TodoStatus::Pending, Some(1), None),
        (4, "Something else", TodoStatus::Pending, None, None),
    ]);
    floor.change(|view| view.todos = Arc::new(tree));
    plan(&floor, 1, &[1]);
    desktop.frame();
    desktop.sees(&[
        "Planned by Ada, 11:59",
        "#1 Colors",
        "#2 Dark colors",
        "#3 Contrast",
    ]);
    assert!(!desktop.shows("Something else") && !desktop.shows("1 of"));
    desktop.press("x Planning", "");
    desktop.sees(&["for 2 minutes", "11:58", "Read src/theme.rs"]);
    floor.set_transcript(1, &[]);
    desktop.frame();
    desktop.sees(&["The transcript does not have these steps any more."]);

    // The whiteboard opens with the to-do, and its form opens the ticket again.
    desktop.press("Planned", "");
    desktop.press("Show on whiteboard", "");
    assert!(matches!(
        desktop.app.prop().unwrap().page(),
        Page::Whiteboard
    ));
    desktop.sees(&["To-do #1"]);
    desktop.press("To-do", "Something else");
    assert!(desktop.control("Show ticket", "").is_none());
    desktop.press("To-do", "Contrast");
    desktop.press("Show ticket", "");
    desktop.sees(&["#1 Dark mode", "Planned by Ada, 11:59"]);

    for number in [1, 3] {
        let fields = TodoFields {
            status: Some(TodoStatus::Completed),
            ..TodoFields::default()
        };
        let change = TodoChange::Update {
            id: todo(number),
            fields,
        };
        floor.change_todos(change).unwrap();
    }
    desktop.frame();
    desktop.sees(&["[x] #1 Dark mode", "Done 12:00", "#3 Contrast"]);
    desktop.press("x Planning", "");
    desktop.press("Open chat with Ada", "");
    assert!(!desktop.has_window());
    assert_eq!(desktop.app.computer().unwrap().agent(), Some(agent_id(1)));
}

#[test]
fn the_user_writes_a_ticket() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["No tickets."]);
    desktop.press("New ticket", "");
    // The title has the focus. Without a title there is nothing to create.
    assert!(desktop.control("Create ticket", "").is_none());
    desktop.write("Dark mode");
    desktop.key(Key::KEY_TAB);
    desktop.write("Use `dark` colors");
    desktop.press("Preview", "");
    desktop.sees(&["Use dark colors"]);
    desktop.press("Write", "");
    desktop.write(".");

    // The draft stays when the window closes.
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
    desktop.open_tickets();
    desktop.sees(&["Dark mode", "Use `dark` colors."]);

    // The form is open and disabled until the engine has the ticket.
    floor.hold_saves();
    desktop.press("Create ticket", "");
    desktop.write("lost");
    assert!(desktop.control("Cancel", "").is_none());
    assert!(desktop.control("Create ticket", "").is_none());
    desktop.sees(&["Use `dark` colors."]);
    assert!(!desktop.shows("lost"));
    floor.finish_save(Some("Could not copy a file."));
    desktop.frame();
    assert_eq!(desktop.message(), "Could not copy a file.");
    desktop.sees(&["Use `dark` colors."]);
    let ticket = desktop.submit(&floor);
    assert_eq!(ticket.title, "Dark mode");
    assert_eq!(ticket.body, "Use `dark` colors.");
    assert_eq!(desktop.message(), "");
    desktop.sees(&["#1 Dark mode", "From You, 12:00", "Use dark colors."]);
    assert_eq!(desktop.items(ROW), ["Dark mode"]);

    // Cancel drops the draft.
    desktop.press("New ticket", "");
    desktop.write("Other");
    desktop.press("Cancel", "");
    desktop.sees(&["#1 Dark mode"]);
    desktop.press("New ticket", "");
    assert!(!desktop.shows("Other"));
}

#[test]
fn an_at_sign_offers_the_files() {
    let (folder, [shot, notes, trace]) = files();
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("New ticket", "");
    desktop.write("Files");
    drop_files(&mut desktop, &[&notes, &shot]);
    assert_eq!(desktop.items(CHIP), ["notes.md", "shot.png"]);
    desktop.fill(DESCRIPTION, "me@example.com ");
    assert!(desktop.items(MENTION).is_empty());

    // The keyboard: Up and Down move, Enter takes a file.
    desktop.write("see @");
    let another = "+ Attach another file...";
    assert_eq!(desktop.items(MENTION), ["notes.md", "shot.png", another]);
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_ENTER);
    desktop.write(" and @no");
    assert_eq!(desktop.items(MENTION), ["notes.md", another]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.items(MENTION).is_empty());
    // It does not open again for the same sign.
    desktop.write("t");
    assert!(desktop.items(MENTION).is_empty());
    desktop.write(" (@NOTES");
    desktop.key(Key::KEY_TAB);
    desktop.write(")");
    desktop.key(Key::KEY_ENTER);
    desktop.write("@nothing");
    // No file has this name, so Enter is a new line.
    desktop.key(Key::KEY_ENTER);
    desktop.write("@");
    // The mouse selects too.
    desktop.press(MENTION, "shot.png");
    desktop.write(" ");

    // One more file from the disk.
    desktop.write("@");
    desktop.press(MENTION, another);
    let path = folder.path().join("").to_string_lossy().into_owned();
    desktop.fill("Path", &path);
    desktop.until("list of files", |desktop| {
        desktop.items("File to attach").contains(&"trace.txt")
    });
    desktop.press("File to attach", "trace.txt");
    let ticket = desktop.submit(&floor);
    let (notes_link, shot_link) = (
        "[notes.md](attachment:notes.md)",
        "![shot.png](attachment:shot.png)",
    );
    assert_eq!(
        ticket.body,
        format!(
            "me@example.com see {shot_link} and @not ({notes_link})\n@nothing\n{shot_link} \
             [trace.txt](attachment:trace.txt)"
        )
    );
    let names: Vec<&str> = ticket
        .attachments
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["notes.md", "shot.png", "trace.txt"]);
    drop(trace);
}

#[test]
fn chips_drops_and_images_go_to_the_caret() {
    let (_folder, [shot, notes, trace]) = files();
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    // A drop on the open window begins a ticket.
    drop_files(&mut desktop, &[&shot, &notes]);
    desktop.sees(&["Create ticket"]);
    desktop.settle();
    desktop.key(Key::KEY_ENTER);
    desktop.press(CHIP, "notes.md");
    // The picker of the button only attaches the file.
    desktop.press("Attach...", "");
    desktop.fill("Path", &trace.to_string_lossy());
    desktop.until("the file", |desktop| {
        desktop.items("File to attach") == ["trace.txt"]
    });
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.items(CHIP).len(), 3);
    assert!(!desktop.shows("attachment:trace.txt"));

    // An image from the clipboard gets a name.
    assert!(desktop.app.ui.takes_images);
    desktop.app.ui.pasted = Some(image());
    desktop.frame();
    desktop.app.ui.pasted = None;
    desktop.app.ui.takes_images = false;
    assert_eq!(desktop.items(CHIP).len(), 4);
    desktop.until("the size", |desktop| !desktop.app.is_loading());
    desktop.sees(&["trace.txt 7 B x"]);

    // The text stays when its file goes away.
    desktop.press("Remove", "notes.md");
    assert_eq!(desktop.message(), "The text still uses notes.md.");
    desktop.sees(&["[notes.md](attachment:notes.md)"]);
    desktop.press("Remove", "trace.txt");
    desktop.press("Preview", "");
    desktop.sees(&["Missing attachment: notes.md"]);

    desktop.press("Write", "");
    desktop.press("Title", "");
    desktop.write("Shots");
    let ticket = desktop.submit(&floor);
    assert!(
        ticket.body.starts_with(
            "![shot.png](attachment:shot.png)\n[notes.md](attachment:notes.md)\n\
         [notes.md](attachment:notes.md)"
        ),
        "{}",
        ticket.body
    );
    assert!(ticket.body.contains("![image.png](attachment:image.png)"));
    let names: Vec<&str> = ticket
        .attachments
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["shot.png", "image.png"]);
}

#[test]
fn the_text_of_the_path_selects_entries() {
    let (folder, _) = files();
    fs::write(folder.path().join(".hidden"), "").unwrap();
    fs::create_dir(folder.path().join("more")).unwrap();
    fs::write(folder.path().join("more/inside.txt"), "").unwrap();
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("New ticket", "");
    desktop.press("Attach...", "");
    let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
    desktop.fill("Path", &path(""));
    desktop.settle();
    let all = ["notes.md", "shot.png", "trace.txt"];
    assert_eq!(desktop.items("File to attach"), all);
    // The letters do not read the folder again.
    fs::write(path("other-notes.md"), "").unwrap();
    desktop.write("no");
    assert!(!desktop.app.is_loading());
    assert_eq!(desktop.items("File to attach"), ["notes.md"]);
    assert!(desktop.items("Folder").is_empty());
    desktop.write("x");
    desktop.sees(&["There is no such file or folder."]);
    for _ in 0..3 {
        desktop.key(Key::KEY_BACKSPACE);
    }
    assert!(!desktop.app.is_loading());
    assert_eq!(desktop.items("File to attach"), all);
    desktop.write(".h");
    assert_eq!(desktop.items("File to attach"), [".hidden"]);

    // Enter takes the entry with this name.
    desktop.fill("Path", &path("MORE"));
    desktop.settle();
    desktop.key(Key::KEY_ENTER);
    desktop.settle();
    assert_eq!(desktop.items("File to attach"), ["inside.txt"]);
    desktop.press("Up", "");
    desktop.settle();
    assert_eq!(desktop.items("Folder"), ["more"]);
    desktop.fill("Path", &path("none/x"));
    desktop.settle();
    desktop.sees(&["There is no such file or folder."]);
}

#[test]
fn a_file_of_the_printer_gets_no_second_copy() {
    let (_folder, [shot, notes, _]) = files();
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("New ticket", "");
    desktop.press("Attach...", "");
    desktop.press("Printer", "");
    desktop.sees(&["The printer is empty."]);
    floor.present(1, &shot, desktop.now - 20);
    floor.present(1, &notes, desktop.now - 10);
    desktop.frame();
    assert_eq!(desktop.items("File"), ["notes.md", "shot.png"]);
    assert!(desktop.control("Path", "").is_none());
    // The same button goes back to the folder.
    desktop.press("Printer", "");
    assert!(desktop.control("Path", "").is_some());
    desktop.press("Printer", "");
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.items(CHIP), ["shot.png"]);
    // It is an attachment only once.
    desktop.press("Attach...", "");
    desktop.press("Printer", "");
    desktop.press("File", "shot.png");
    assert_eq!(desktop.items(CHIP), ["shot.png"]);

    desktop.press("Title", "");
    desktop.write("With a file");
    let ticket = desktop.submit(&floor);
    assert_eq!(ticket.attachments.len(), 1);
    assert_eq!(ticket.attachments[0].file.get(), 1);
    assert_eq!(floor.view().printer.newest().len(), 2);
}

#[test]
fn a_ticket_shows_its_files() {
    let (_folder, [shot, notes, _]) = files();
    let floor = office();

    let body = "Look ![shot.png](attachment:shot.png) and [the notes](attachment:notes.md) ![gone.png](attachment:gone.png)\n\n> A quote\n\n```\nlet x = 1;\n```";
    let mut content = form("Files", body);
    content.attach = vec![
        NewAttachment::from_file(shot, &[]),
        NewAttachment::from_file(notes, &[]),
    ];
    floor.save(None, content, TicketSource::user()).unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.until("the image", |desktop| !desktop.pixels().is_empty());
    let image = desktop.pixels()[0];
    assert_eq!((image.width, image.height), (40.0, 20.0));
    desktop.sees(&[
        "the notes",
        "A quote",
        "let x = 1;",
        "Missing attachment: gone.png",
    ]);
    assert!(!desktop.shows("```") && !desktop.shows("> A quote"));

    // A click shows the file in the printer, and the printer shows the ticket.
    for (control, name) in [
        ("Open file", "notes.md"),
        ("Image", "shot.png"),
        (CHIP, "notes.md"),
    ] {
        desktop.press(control, name);
        desktop.settle();
        assert!(matches!(desktop.app.prop().unwrap().page(), Page::Printer));
        desktop.sees(&["From    You, today 12:00", "Used in #1 Files"]);
        desktop.press("Copy path", "");
        let copied = desktop.copied.take().unwrap();
        let copied = Path::new(&copied).file_name().unwrap().to_str().unwrap();
        assert!(["1-shot.png", "2-notes.md"].contains(&copied) && copied.ends_with(name));
        desktop.press("Used in", "#1");
        assert!(matches!(desktop.app.prop().unwrap().page(), Page::Tickets));
        desktop.settle();
    }
}

#[test]
fn only_a_new_ticket_changes() {
    let (_folder, [_, notes, trace]) = files();
    let floor = office();
    let mut content = form("Draft", "Old text");
    content.attach = vec![NewAttachment {
        name: "old.bin".into(),
        data: AttachmentData::New(FileData::Bytes(vec![1, 2, 3])),
    }];
    floor.save(None, content, TicketSource::user()).unwrap();
    add(&floor, "Second");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press(ROW, "Draft");
    desktop.press("Edit", "");
    desktop.settle();
    desktop.press("Remove", "old.bin");
    assert_eq!(desktop.message(), "");
    drop_files(&mut desktop, &[&notes]);
    // Another ticket does not drop the changes.
    desktop.press(ROW, "Second");
    desktop.press(ROW, "Draft");
    desktop.sees(&["Old text"]);
    assert!(!desktop.shows("attachment:notes.md"));
    desktop.press("Edit", "");
    desktop.press("Save", "");
    desktop.frame();
    let view = floor.view();
    let ticket = &view.tickets.get(id(1)).unwrap().ticket;
    assert_eq!(ticket.body, "Old text[notes.md](attachment:notes.md)");
    assert_eq!(ticket.attachments.len(), 1);

    // The agent takes the ticket while the user writes.
    desktop.press("Edit", "");
    drop_files(&mut desktop, &[&trace]);
    give(&floor, 1);
    desktop.press("Save", "");
    desktop.frame();
    assert_eq!(
        desktop.message(),
        "This ticket is not new any more, so it cannot change."
    );
    assert_eq!(desktop.items(CHIP), ["notes.md", "trace.txt"]);
}

#[test]
fn a_deletion_needs_an_answer() {
    let floor = office();
    add(&floor, "One");
    add(&floor, "Two");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("Delete...", "");
    desktop.sees(&["Delete #2?"]);
    desktop.press("Keep", "");
    desktop.press("Delete...", "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && !desktop.shows("Delete #2?"));
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    let change = TicketChange::Delete { ticket: id(2) };
    assert_eq!(floor.take_commands(), [Command::Ticket(change)]);
    assert_eq!(desktop.items(ROW), ["One"]);
    desktop.sees(&["From You, 12:00"]);
    // Another program deletes the open ticket.
    floor.change_tickets(|list| {
        list.delete(id(1)).unwrap();
    });
    desktop.frame();
    assert_eq!(desktop.message(), "Someone deleted this ticket.");
    desktop.sees(&["No tickets."]);
}

#[test]
fn the_user_selects_who_gets_the_tickets() {
    let floor = office();
    add(&floor, "One");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["Goes to", "Team lead (Ada)"]);
    let choose = |desktop: &mut Desktop, name: &str| {
        desktop.press("Goes to", "");
        assert_eq!(
            desktop.items("Choice"),
            ["Team lead (Ada)", "Ada", "Bob", "Nobody"]
        );
        desktop.press("Choice", name);
    };
    for (name, handler) in [
        ("Bob", TicketHandler::Agent(agent_id(2))),
        ("Nobody", TicketHandler::Nobody),
        ("Team lead (Ada)", TicketHandler::TeamLead),
    ] {
        choose(&mut desktop, name);
        let change = TicketChange::SetHandler(handler);
        assert_eq!(floor.take_commands(), [Command::Ticket(change)]);
        desktop.sees(&[name]);
    }
    // Escape closes only the list.
    desktop.press("Goes to", "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.items("Choice").is_empty());
}

#[test]
fn a_small_window_keeps_all_controls() {
    let (_folder, [shot, notes, trace]) = files();
    let floor = office();
    let long = "A title that is much longer than one row of a small window can show at one time";
    add(&floor, long);
    give(&floor, 1);
    floor.change(|view| {
        view.todos = Arc::new(todos(&[(1, "Colors", TodoStatus::Pending, None, None)]));
    });
    plan(&floor, 1, &[1]);
    add(&floor, "Second");
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.size = (640, 360);
    desktop.frame();
    let screen = Rect::new(0.0, 0.0, 640.0, 360.0);
    let check = |desktop: &Desktop, names: &[&str]| {
        let areas: Vec<Rect> = names
            .iter()
            .map(|name| {
                let area = desktop.control(name, "");
                area.unwrap_or_else(|| panic!("no {name} in {:?}", desktop.controls()))
            })
            .collect();
        for (i, area) in areas.iter().enumerate() {
            let ends = Point::new(area.right() - 1.0, area.bottom() - 1.0);
            let starts = Point::new(area.x, area.y);
            assert!(
                screen.contains(starts) && screen.contains(ends),
                "{}",
                names[i]
            );
            for (other, name) in areas[..i].iter().zip(names) {
                let apart = area.x >= other.right()
                    || other.x >= area.right()
                    || area.y >= other.bottom()
                    || other.y >= area.bottom();
                assert!(apart, "{} is over {name}", names[i]);
            }
        }
    };
    check(
        &desktop,
        &[
            "New ticket",
            "Hide done",
            "Goes to",
            "X",
            "New",
            "Delete...",
            "Edit",
        ],
    );
    desktop.press(ROW, long);
    check(
        &desktop,
        &["Planned", "Delete...", "Show on whiteboard", "To-dos"],
    );
    desktop.press("New ticket", "");
    desktop.write("Files");
    drop_files(&mut desktop, &[&shot, &notes, &trace]);
    desktop.settle();
    check(
        &desktop,
        &[
            "Title",
            "Write",
            "Preview",
            DESCRIPTION,
            "Attach...",
            "Cancel",
            "Create ticket",
        ],
    );
    let field = desktop.control(DESCRIPTION, "").unwrap();
    assert!(field.height >= 40.0, "{field:?}");
    // The list of the files is in the window too.
    desktop.key_with(Key::KEY_A, HELD);
    desktop.write("@");
    for name in ["shot.png", "+ Attach another file..."] {
        let area = desktop.control(MENTION, name).unwrap();
        assert!(screen.contains(Point::new(area.right() - 1.0, area.bottom() - 1.0)));
    }
}

#[test]
fn a_ticket_starts_again_after_a_problem() {
    let floor = office();
    add(&floor, "One");
    give(&floor, 1);
    floor.change_tickets(|list| {
        list.decline(id(1), agent_id(1), "No.".into(), None, NOON)
            .unwrap();
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.sees(&["x New", "x Planning", "Declined"]);
    assert!(desktop.control("Planned", "").is_none());
    floor.fail_next("Not now.");
    desktop.press("Try again", "");
    assert_eq!(desktop.message(), "Not now.");
    desktop.press("Try again", "");
    assert_eq!(desktop.message(), "");
    let view = floor.view();
    assert_eq!(view.tickets.tickets[0].status, TicketStatus::New);
    // The old attempt is not a stage of the new one.
    assert!(desktop.control("Planning", "").is_none());
    desktop.sees(&["From You, 12:00"]);
}
