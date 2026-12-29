//! The Building Directory, the windows at the start of a project, the approval of machines, and the notices.

use std::path::Path;

use office_app::input::{Event, Key, Modifiers, Poll};
use office_app::ui::canvas::{Color, Draw, Point};
use office_core::agent::TurnState;
use office_core::api::{Command, MachineChange, OfficeApi, OpenAnswer, OpenState};
use office_core::ids::QuestionId;
use office_core::machine::{
    ApprovedFile, Bay, MachineApproval, MachineStatus, MachineView, MachinesView, SecretVariable,
    Skin, Sprite,
};
use office_core::question::{Question, QuestionItem};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, machine};
use crate::desktop::{Desktop, FLOOR, HELD, PROJECT, alpha, floor};

const BETA: &str = "/projects/beta";
const GAMMA: &str = "/projects/gamma";
const ENTER: &str = "Enter Office \u{2192}";

fn question(floor: &FakeFloor) {
    let id = QuestionId::new(1).unwrap();
    let items = vec![QuestionItem {
        text: "Which wall?".into(),
        options: vec!["North".into()],
        allow_multiple: false,
        allow_freeform: false,
    }];
    floor.change_agent(1, |agent| agent.question = Some(Question { id, items }));
}

impl Desktop {
    fn open_door(&mut self) {
        self.click_at(self.prop(&PropKind::Elevator));
        assert!(self.app.directory().is_some());
        self.sees(&["Building Directory - Switch Office"]);
    }

    fn active_floor(&self) -> Option<u32> {
        self.app.active().map(|floor| floor.get())
    }

    /// The lamp of a floor that is not chosen in the list.
    fn has_lamp(&self, name: &str) -> bool {
        let led: Color = self.app.ui.theme.led;
        let row = self.control("Recent", name).unwrap();
        let mut commands = self.app.ui.canvas.commands.iter();
        commands.any(|command| {
            matches!(command, Draw::Fill { area, color }
                if *color == led && row.contains(area.center()))
        })
    }
}

#[test]
fn the_elevator_opens_the_directory() {
    let second = floor(2, BETA, &["Mira"]);
    let mut desktop = Desktop::new(&[alpha(), second]);
    desktop.office.add_closed(5, "/projects/gamma");
    desktop.office.set_folder(PROJECT, &[]);
    desktop.office.set_folder(BETA, &[]);
    desktop.open_door();
    desktop.sees(&["F1", PROJECT, "F2", BETA, "F5", "/projects/gamma"]);
    // Each of these closes the window, and the room does not get the click.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.directory().is_none());
    desktop.open_door();
    desktop.press("X", "");
    assert!(desktop.app.directory().is_none());
    desktop.open_door();
    desktop.press(ENTER, "");
    assert!(desktop.app.directory().is_none());
    assert_eq!(desktop.active_floor(), Some(1));

    desktop.open_door();
    desktop.press("Recent", "beta");
    desktop.press(ENTER, "");
    assert_eq!(desktop.active_floor(), Some(2));
    assert!(desktop.app.directory().is_none());
    desktop.sees(&["Mira"]);
}

#[test]
fn all_floors_and_the_start_have_the_same_theme_and_sounds() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, BETA, &["Mira"])]);
    for path in [PROJECT, BETA, GAMMA] {
        desktop.office.set_folder(path, &[]);
    }
    let first = desktop.app.ui.theme.screen;
    desktop.open(&PropKind::Clock);
    desktop.press("Theme", "90s Cozy Pixel OS");
    desktop.press("Sounds", "");
    desktop.key(Key::KEY_ESCAPE);
    let colors = desktop.app.ui.theme.screen;
    assert_ne!(colors, first);
    desktop.cues.clear();

    // A floor that was open before, and a new one.
    desktop.open_door();
    assert_eq!(desktop.app.ui.theme.screen, colors);
    desktop.press("Recent", "beta");
    desktop.press(ENTER, "");
    assert_eq!(desktop.active_floor(), Some(2));
    assert_eq!(desktop.app.ui.theme.screen, colors);
    desktop.office.add_floor(&floor(3, GAMMA, &["Otto"]));
    desktop.app.open(Path::new(GAMMA));
    desktop.frame();
    assert_eq!(desktop.active_floor(), Some(3));
    assert_eq!(desktop.app.ui.theme.screen, colors);
    assert!(desktop.cues.is_empty(), "{:?}", desktop.cues);

    // A change on another floor comes back to the first one.
    desktop.open(&PropKind::Clock);
    desktop.press("Theme", "Warm Amber CRT");
    desktop.press("Sounds", "");
    desktop.key(Key::KEY_ESCAPE);
    desktop.app.open(Path::new(PROJECT));
    desktop.frame();
    assert_eq!(desktop.active_floor(), Some(1));
    assert_eq!(desktop.app.ui.theme.screen, first);
    desktop.cues.clear();
    desktop.open_door();
    assert!(!desktop.cues.is_empty());

    // The start screen without a floor.
    let mut start = Desktop::closed(&[]);
    start.settings.set_theme("retro-90s");
    start.frame();
    assert!(start.app.directory().is_some());
    assert_eq!(start.app.ui.theme.screen, colors);
}

#[test]
fn recent_rows_stay_in_floor_number_order() {
    let second = floor(2, BETA, &["Mira"]);
    let mut desktop = Desktop::new(&[second, alpha()]);
    desktop.office.add_closed(3, "/projects/gamma");
    desktop.office.set_folder(PROJECT, &[]);
    desktop.office.set_folder(BETA, &[]);

    let rows = |desktop: &Desktop| {
        ["alpha", "beta", "gamma"].map(|name| desktop.control("Recent", name).unwrap().y)
    };
    desktop.open_door();
    let first = rows(&desktop);
    assert!(first[0] < first[1] && first[1] < first[2]);
    desktop.press("Recent", "alpha");
    desktop.press(ENTER, "");
    assert_eq!(desktop.active_floor(), Some(1));

    desktop.open_door();
    assert_eq!(rows(&desktop), first);
}

#[test]
fn the_directory_reveals_its_choice_at_start_switch_and_after_eviction() {
    let newest = "/projects/latest";
    let mut desktop = Desktop::closed(&[floor(8, newest, &["Mira"])]);
    for number in 1..8 {
        desktop
            .office
            .add_closed(number, &format!("/projects/team-{number}"));
    }
    desktop.office.set_folder(newest, &[]);
    desktop.frame();
    assert!(desktop.control("Recent", "latest").is_some(), "at startup");
    // The test adds the folder after constructing the startup directory.
    desktop.press("Recent", "latest");
    desktop.press(ENTER, "");
    assert_eq!(desktop.active_floor(), Some(8));

    desktop.open_door();
    let row = desktop.control("Recent", "latest").expect("on switch");
    desktop.wheel(row.center(), 20.0);
    assert!(desktop.control("Recent", "latest").is_none());
    desktop.frame();
    assert!(
        desktop.control("Recent", "latest").is_none(),
        "scroll stays"
    );
    desktop.press("Recent", "team-1");
    desktop.press("Evict...", "");
    desktop.press("Yes, evict", "");
    desktop.frame();
    assert!(
        desktop.control("Recent", "latest").is_some(),
        "after eviction"
    );
    assert_eq!(desktop.active_floor(), Some(8));
}

/// The window hides the elevator of Reception. The room slides to it, and not further.
#[test]
fn a_small_window_reaches_the_elevator() {
    for size in [(640, 512), (640, 360)] {
        let reception = floor(3, BETA, &["Mira"]);
        let mut desktop = Desktop::new(&[reception, alpha()]);
        desktop.office.set_folder(PROJECT, &[]);
        desktop.office.set_folder(BETA, &[]);
        desktop.size = size;
        // The mouse is in the middle, so the center of the room stays.
        let middle = Point::new(size.0 as f32 / 2.0, size.1 as f32 / 2.0);
        desktop.point(middle);
        desktop.wait(1.0);
        assert!(!desktop.app.is_sliding());
        let elevator = desktop.prop(&PropKind::Elevator);
        assert!(elevator.x < 0.0, "the window hides it");
        desktop.point(Point::new(4.0, 4.0));
        assert!(desktop.app.is_sliding());
        desktop.wait(1.0);
        assert!(!desktop.app.is_sliding());
        // Now the corner of the room is in the corner of the window.
        let corner = desktop.room(Point::new(0.0, 0.0));
        desktop.click_at(Point::new(elevator.x - corner.x, elevator.y - corner.y));
        assert!(desktop.app.directory().is_some(), "{size:?}");
        desktop.press("Recent", "alpha");
        desktop.press(ENTER, "");
        assert_eq!(desktop.active_floor(), Some(1));
    }
}

/// The other side of the room, with the Git station of Reception and the Server Rack of Plaza.
#[test]
fn a_small_window_reaches_the_right_side_and_a_window_stops_the_room() {
    let mut desktop = Desktop::new(&[floor(2, BETA, &["Mira"])]);
    desktop.size = (640, 512);
    let rack = desktop.prop(&PropKind::ServerRack);
    assert!(rack.x > 640.0, "the window hides it");
    desktop.point(Point::new(636.0, 256.0));
    desktop.wait(1.0);
    desktop.click_at(Point::new(rack.x - 160.0, rack.y));
    assert!(desktop.has_window());
    // The room behind a window does not move.
    desktop.point(Point::new(4.0, 256.0));
    desktop.wait(1.0);
    assert!(!desktop.app.is_sliding());
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
    // A room that fits does not move.
    desktop.size = (960, 512);
    desktop.point(Point::new(4.0, 4.0));
    assert!(!desktop.app.is_sliding());
    desktop.open(&PropKind::ServerRack);
}

/// The office saves the visit of a live floor. On a busy disk this needs some time, but the room is there.
#[test]
fn a_live_floor_does_not_wait_for_the_office() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, BETA, &["Mira"])]);
    let office = desktop.office.clone();
    for path in [PROJECT, BETA] {
        office.set_folder(path, &[]);
    }
    desktop.open_door();
    office.hold_openings(true);
    desktop.key(Key::KEY_TWO);
    assert_eq!(desktop.active_floor(), Some(2));
    desktop.wait(0.5);
    assert!(!desktop.shows("Opening the office..."));
    // The room gets the click, and the end of the save does not close the window.
    desktop.open_door();
    office.hold_openings(false);
    desktop.frame();
    assert!(desktop.app.directory().is_some());
    office.hold_openings(true);
    desktop.key(Key::KEY_ONE);
    assert_eq!(desktop.active_floor(), Some(1));

    // The user still sees a problem.
    office.set_opening(OpenState::Failed("The disk is full.".into()));
    desktop.frame();
    desktop.sees(&["Could not open the office", "The disk is full."]);
    desktop.press("Back", "");
    assert_eq!(desktop.active_floor(), Some(1));
    desktop.open_door();
}

/// The visited floor is on top of the list, so the numbers have another order.
fn three_floors() -> Desktop {
    let floors = [
        floor(3, "/projects/gamma", &["Otto"]),
        alpha(),
        floor(2, BETA, &["Mira"]),
    ];
    let mut desktop = Desktop::new(&floors);
    desktop.office.add_closed(12, "/projects/delta");
    for path in [PROJECT, BETA, "/projects/gamma"] {
        desktop.office.set_folder(path, &[]);
    }
    desktop.open_door();
    desktop
}

#[test]
fn the_number_of_a_floor_enters_it() {
    let mut desktop = three_floors();
    let start = desktop.active_floor();
    // No floor has these numbers.
    for key in [Key::KEY_FOUR, Key::KEY_NINE, Key::KEY_ZERO] {
        desktop.key(key);
        assert!(desktop.app.directory().is_some());
    }
    desktop.key_with(
        Key::KEY_TWO,
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
    );
    assert!(desktop.app.directory().is_some());
    assert_eq!(desktop.active_floor(), start);
    for (key, number) in [
        (Key::KEY_TWO, 2),
        (Key::KEY_KP_3, 3),
        (Key::KEY_ONE, 1),
        // The open floor only closes the window.
        (Key::KEY_ONE, 1),
    ] {
        if desktop.app.directory().is_none() {
            desktop.open_door();
        }
        desktop.key(key);
        assert_eq!(desktop.active_floor(), Some(number));
        assert!(desktop.app.directory().is_none());
        // The room does not get the key.
        assert!(desktop.app.computer().is_none());
    }

    // The folder browser has no use for the numbers.
    desktop.open_door();
    desktop.key(Key::KEY_TAB);
    desktop.key(Key::KEY_TWO);
    assert_eq!(desktop.active_floor(), Some(2));
}

#[test]
fn a_number_in_the_path_or_in_the_question_enters_nothing() {
    let mut desktop = three_floors();
    let start = desktop.active_floor();
    desktop.press("Path", "");
    let key = Key::KEY_TWO;
    let modifiers = Modifiers::default();
    desktop.app.ui.input.push(Event::Key { key, modifiers });
    desktop.write("2");
    let path = desktop.app.directory().unwrap().path();
    assert!(path.to_string_lossy().contains('2'), "{path:?}");
    desktop.press("Recent", "beta");
    desktop.press("Evict...", "");
    desktop.key(Key::KEY_ONE);
    desktop.sees(&["Evict beta?"]);
    assert_eq!(desktop.active_floor(), start);
}

#[test]
fn a_double_click_enters_a_floor() {
    let mut desktop = three_floors();
    let start = desktop.active_floor();
    // Two slow clicks, and fast clicks on two floors.
    desktop.press("Recent", "beta");
    desktop.wait(0.5);
    desktop.press("Recent", "beta");
    desktop.press("Recent", "alpha");
    desktop.press("Recent", "beta");
    assert_eq!(desktop.active_floor(), start);
    assert!(desktop.app.directory().is_some());
    desktop.press("Recent", "beta");
    assert_eq!(desktop.active_floor(), Some(2));
    assert!(desktop.app.directory().is_none() && desktop.app.computer().is_none());
}

#[test]
fn a_floor_without_its_folder_says_why() {
    let mut desktop = three_floors();
    desktop.office.add_closed(7, "/projects/gone");
    desktop.frame();
    desktop.key(Key::KEY_SEVEN);
    desktop.sees(&["This folder does not exist."]);
    assert!(
        desktop
            .office
            .opened()
            .iter()
            .all(|path| path != Path::new("/projects/gone"))
    );
}

#[test]
fn a_floor_shows_its_work_and_its_question() {
    let (first, second) = (alpha(), floor(2, BETA, &["Mira", "Otto"]));
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    desktop.open_door();
    assert!(!desktop.has_lamp("beta"));
    second.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    desktop.frame();
    assert!(desktop.has_lamp("beta"));
    second.change_agent(1, |agent| agent.summary.turn = TurnState::Idle);
    second.change_agent(2, |agent| agent.summary.background_active = 1);
    desktop.frame();
    assert!(desktop.has_lamp("beta"));
    assert!(!desktop.shows("?"));
    question(&first);
    desktop.frame();
    desktop.sees(&["?"]);
}

#[test]
fn the_folder_browser_opens_a_new_project() {
    let mut desktop = Desktop::new(&[alpha()]);
    let office = desktop.office.clone();
    office.set_folder("/", &["projects"]);
    office.set_folder("/projects", &["alpha", "delta"]);
    office.set_folder("/projects/delta", &[]);
    office.set_folder(PROJECT, &["src"]);
    desktop.open_door();
    assert_eq!(desktop.items("Folder"), ["src"]);
    desktop.press("Up", "");
    assert_eq!(desktop.items("Folder"), ["alpha", "delta"]);
    desktop.press("Folder", "delta");
    desktop.sees(&["No subfolders"]);
    assert_eq!(
        desktop.app.directory().unwrap().path(),
        Path::new("/projects/delta")
    );

    // The errors are in the window, and the office stays.
    for (path, problem) in [
        ("projects", "The path must start at the root folder."),
        ("/projects/gone", "This folder does not exist."),
    ] {
        desktop.fill("Path", path);
        desktop.key(Key::KEY_ENTER);
        desktop.sees(&[problem]);
        assert_eq!(office.opened(), [Path::new(PROJECT)]);
    }
    desktop.fill("Path", "/projects/delta");
    office.set_opening(OpenState::TooManyFloors);
    desktop.key(Key::KEY_ENTER);
    desktop.sees(&["Too many floors are open", "/projects/delta"]);
    desktop.press("Retry", "");
    assert_eq!(office.answers(), [OpenAnswer::Retry]);
    office.add_floor(&floor(7, "/projects/delta", &["Dora"]));
    desktop.frame();
    assert_eq!(desktop.active_floor(), Some(7));
    assert!(desktop.app.directory().is_none());
}

#[test]
fn a_long_list_follows_the_keys() {
    let mut desktop = Desktop::new(&[alpha()]);
    for i in 0..30 {
        desktop
            .office
            .add_closed(40 - i, &format!("/projects/team-{i:02}"));
    }
    desktop.open_door();
    assert!(!desktop.shows("team-09"));
    for _ in 0..21 {
        desktop.key(Key::KEY_DOWN);
    }
    desktop.sees(&["F31", "team-09"]);
    assert!(!desktop.shows(PROJECT));

    // The bar beside the list moves it too.
    let rows = desktop.control("Recent", "team-09").unwrap();
    let bar = rows.right() + 5.0;
    let drag = |y, click| Poll {
        mouse: Point::new(bar, y),
        click,
        button_down: true,
        ..Poll::default()
    };
    desktop.app.ui.input.add(drag(330.0, true));
    desktop.frame();
    desktop.app.ui.input.add(drag(20.0, false));
    desktop.frame();
    desktop.sees(&[PROJECT, "F11"]);
}

#[test]
fn evict_asks_first_and_names_the_work() {
    let (first, second) = (alpha(), floor(2, BETA, &["Mira", "Otto"]));
    let mut desktop = Desktop::new(&[first, second.clone()]);
    desktop.office.add_closed(3, "/projects/gamma");
    desktop.open_door();

    // A project that is not open only leaves the list.
    desktop.press("Recent", "gamma");
    desktop.press("Evict...", "");
    desktop.sees(&["Evict gamma?"]);
    desktop.press("Keep", "");
    assert_eq!(desktop.items("Recent").len(), 3);
    desktop.press("Evict...", "");
    desktop.press("Yes, evict", "");
    assert_eq!(desktop.items("Recent"), ["alpha", "beta"]);

    second.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    second.change_agent(2, |agent| agent.summary.turn = TurnState::Active);
    second.change_agent(2, |agent| agent.summary.background_active = 1);
    desktop.press("Recent", "beta");
    desktop.press("Evict...", "");
    desktop.sees(&["2 agents work and 1 job runs. Evict beta?"]);
    assert_eq!(desktop.office.floors().len(), 2);
    desktop.press("Yes, evict", "");
    assert_eq!(desktop.items("Recent"), ["alpha"]);
    assert_eq!(desktop.active_floor(), Some(1));
}

#[test]
fn work_that_starts_after_the_question_asks_again() {
    let (first, second) = (alpha(), floor(2, BETA, &["Mira"]));
    let mut desktop = Desktop::new(&[first, second.clone()]);
    desktop.open_door();
    desktop.press("Recent", "beta");
    desktop.press("Evict...", "");
    desktop.sees(&["Evict beta?"]);
    let confirm = desktop.control("Yes, evict", "").unwrap();
    // The click and the news come with one frame.
    second.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    let (at, modifiers) = (confirm.center(), Modifiers::default());
    desktop.app.ui.input.push(Event::Click { at, modifiers });
    desktop.frame();
    assert_eq!(desktop.office.floors().len(), 2);
    desktop.sees(&["1 agent works. Evict beta?"]);
    desktop.press("Yes, evict", "");
    assert_eq!(desktop.office.floors().len(), 1);
}

#[test]
fn evict_of_the_active_floor_goes_to_another_one() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, BETA, &["Mira"])]);
    desktop.open_door();
    desktop.press("Evict...", "");
    desktop.press("Yes, evict", "");
    assert_eq!(desktop.active_floor(), Some(2));
    assert!(desktop.app.directory().is_some());
    // The last one leaves the form of the start.
    desktop.press("Recent", "beta");
    desktop.press("Evict...", "");
    desktop.press("Yes, evict", "");
    desktop.frame();
    assert_eq!(desktop.active_floor(), None);
    desktop.sees(&["Building Directory", "No recent offices yet."]);
    assert!(!desktop.shows("Switch Office"));
    assert!(desktop.control("X", "").is_none());
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.directory().is_some());
}

#[test]
fn a_project_that_is_not_ready_says_why() {
    let mut desktop = Desktop::closed(&[]);
    desktop.app.open(Path::new(PROJECT));
    desktop.frame();
    // Most projects open at once.
    assert!(!desktop.shows("Opening the office..."));
    desktop.wait(0.5);
    desktop.sees(&["Opening the office...", PROJECT]);

    let office = desktop.office.clone();
    office.set_opening(OpenState::Damaged {
        error: "floor.json: line 3".into(),
        repair: vec!["Remove agent #4".into()],
    });
    desktop.frame();
    desktop.sees(&["floor.json: line 3", "- Remove agent #4"]);
    desktop.press("Repair", "");
    desktop.press("Retry", "");
    office.set_opening(OpenState::TooManyFloors);
    desktop.frame();
    desktop.sees(&["Too many floors are open"]);
    desktop.press("Retry", "");
    office.set_opening(OpenState::Failed("The folder is locked.".into()));
    desktop.frame();
    desktop.sees(&["Could not open the office", "The folder is locked."]);
    desktop.press("Retry", "");
    assert_eq!(
        office.answers(),
        [
            OpenAnswer::Repair,
            OpenAnswer::Retry,
            OpenAnswer::Retry,
            OpenAnswer::Retry,
        ]
    );
    desktop.press("Back", "");
    desktop.sees(&["Building Directory", "No recent offices yet."]);
}

/// A machine that wants to start a program.
fn toaster(hash: &str, last: &str) -> MachineView {
    let mut machine = machine(Bay::all().next().unwrap(), Sprite::Skin(Skin::Terminal));
    machine.name = "Toaster".into();
    machine.status = MachineStatus::NeedsApproval;
    let mut args = vec!["tools/toaster.py".to_owned()];
    args.extend((0..40).map(|i| format!("--slot={i}")));
    args.push(last.into());
    machine.approval = Some(MachineApproval {
        hash: hash.into(),
        project: PROJECT.into(),
        command: "python3".into(),
        args,
        env: vec![("MODE".into(), "crispy\tbread".into())],
        secrets: vec!["TOASTER_KEY".into()],
        files: vec![ApprovedFile {
            path: "tools/toaster.py".into(),
            sha256: "ab".repeat(32),
        }],
        note: Some("The command can use more files."),
        changed: false,
    });
    machine.secrets = vec![SecretVariable {
        name: "TOASTER_KEY".into(),
        is_set: true,
    }];
    machine
}

fn install(floor: &FakeFloor, machine: MachineView) {
    floor.change(|view| {
        view.machines = MachinesView {
            machines: vec![machine],
            problem: None,
        }
        .into();
    });
}

fn change(floor: &FakeFloor) -> Vec<MachineChange> {
    let commands = floor.take_commands().into_iter();
    commands
        .map(|command| match command {
            Command::Machine { change, .. } => change,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn a_machine_starts_only_after_approve() {
    let floor = alpha();
    install(&floor, toaster("one", "--last"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.sees(&["Start the machine \"Toaster\"?", "\"python3\""]);
    // The window came by itself, so an early click does nothing.
    desktop.click("Approve");
    assert!(floor.take_commands().is_empty());
    // Nothing is cut. The rest comes with the wheel or the keys.
    let mut seen = desktop.text();
    for _ in 0..20 {
        desktop.key(Key::KEY_PAGE_DOWN);
        seen.push_str(&desktop.text());
    }
    for text in [
        "--slot=0",
        "--slot=39",
        "--last",
        "MODE=\"crispy\\tbread\"",
        "TOASTER_KEY",
        &"ab".repeat(32),
        "The command can use more files.",
        PROJECT,
    ] {
        assert!(
            seen.replace(' ', "").contains(&text.replace(' ', "")),
            "{text}:\n{seen}"
        );
    }
    desktop.wait(0.5);
    assert!(floor.take_commands().is_empty());
    desktop.press("Approve", "");
    let hash = "one".into();
    assert_eq!(change(&floor), [MachineChange::Approve { hash }]);
    assert!(desktop.app.approval().is_none());
}

#[test]
fn an_approval_can_wait_or_be_refused() {
    let floor = alpha();
    install(&floor, toaster("one", "--last"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(1.0);
    desktop.press("Later", "");
    desktop.wait(1.0);
    assert!(desktop.app.approval().is_none() && floor.take_commands().is_empty());

    // A click on the machine asks again.
    let id = toaster("one", "--last").id;
    let at = desktop.prop(&PropKind::Machine(id, Bay::TICKETS));
    desktop.click_at(at);
    assert!(desktop.app.approval().is_some());
    desktop.wait(1.0);
    floor.fail_next("The program changed. Read the approval again.");
    desktop.press("Refuse", "");
    desktop.sees(&["The program changed. Read the approval again."]);
    floor.take_commands();
    desktop.press("Refuse", "");
    assert_eq!(change(&floor), [MachineChange::Refuse]);
    assert!(desktop.app.approval().is_none());

    // Another program is another question.
    install(&floor, toaster("two", "--other"));
    desktop.wait(1.0);
    desktop.press("Approve", "");
    let hash = "two".into();
    assert_eq!(change(&floor), [MachineChange::Approve { hash }]);
}

const CHANGED: &str = "The content changed while this window was open.";

#[test]
fn a_change_of_an_open_approval_needs_a_new_look() {
    let floor = alpha();
    install(&floor, toaster("one", "--last"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(1.0);
    for _ in 0..20 {
        desktop.key(Key::KEY_PAGE_DOWN);
    }
    desktop.sees(&["The command can use more files."]);
    assert!(!desktop.shows("ARGUMENTS") && !desktop.shows(CHANGED));

    // The window shows the new content from its start, and it says why.
    install(&floor, toaster("two", "--other"));
    desktop.frame();
    desktop.sees(&[CHANGED, "This project wants to start", "ARGUMENTS"]);
    assert!(!desktop.shows("The command can use more files."));
    // The line stays after the wait.
    desktop.wait(1.0);
    desktop.sees(&[CHANGED]);
    desktop.press("Approve", "");
    let hash = "two".into();
    assert_eq!(change(&floor), [MachineChange::Approve { hash }]);
}

#[test]
fn a_change_of_an_open_approval_locks_the_buttons_again() {
    let floor = alpha();
    install(&floor, toaster("one", "--last"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(1.0);
    install(&floor, toaster("two", "--other"));
    desktop.frame();
    for button in ["Approve", "Refuse"] {
        desktop.click(button);
        desktop.wait(0.1);
    }
    assert!(floor.take_commands().is_empty());
    assert!(desktop.app.approval().is_some());
    desktop.wait(0.5);
    desktop.press("Refuse", "");
    assert_eq!(change(&floor), [MachineChange::Refuse]);
}

#[test]
fn a_click_in_the_frame_of_a_change_approves_nothing() {
    let floor = alpha();
    install(&floor, toaster("one", "--last"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(1.0);
    let at = desktop.control("Approve", "").unwrap().center();
    desktop.point(at);
    let modifiers = Modifiers::default();
    install(&floor, toaster("two", "--other"));
    desktop.app.ui.input.push(Event::Click { at, modifiers });
    desktop.advance(1.0);
    assert!(floor.take_commands().is_empty());
    desktop.sees(&[CHANGED]);
    // The time of a slow frame does not count, because the user saw nothing in it.
    desktop.app.ui.input.push(Event::Click { at, modifiers });
    desktop.frame();
    assert!(floor.take_commands().is_empty());
    assert!(desktop.app.approval().is_some());
}

#[test]
fn notices_come_one_after_the_other() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    floor.notice("The disk is full.");
    floor.notice("The network is down.");
    floor.notice("The disk is full.");
    desktop.frame();
    desktop.sees(&["OFFICE NOTICE 1/2", "The disk is full."]);
    desktop.press("Copy", "");
    let copied = desktop.copied.clone().unwrap();
    assert!(copied.ends_with("The disk is full."), "{copied}");

    // A window behind the box works, but not below the box.
    desktop.key(Key::KEY_THREE);
    assert!(desktop.app.computer().is_some());
    desktop.press("Dismiss", "");
    desktop.sees(&["OFFICE NOTICE", "The network is down."]);
    assert!(desktop.app.computer().is_some());
    desktop.press("Dismiss", "");
    assert!(!desktop.shows("OFFICE NOTICE"));
    desktop.click_at(FLOOR);
}

const SPACE: Key = Key::KEY_SPACE;

impl Desktop {
    /// A key with its character, as the window gives them.
    fn type_key(&mut self, key: Key, c: char) {
        self.app.ui.input.add(Poll {
            keys: vec![key],
            text: vec![c],
            ..Poll::default()
        });
        self.frame();
    }

    fn in_directory(&self) -> bool {
        self.app.directory().is_some()
    }
}

#[test]
fn control_space_and_s_open_the_directory() {
    let mut desktop = Desktop::new(&[alpha()]);
    let shifted = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    // Ctrl is up, or still down.
    for modifiers in [Modifiers::default(), shifted, HELD] {
        desktop.key_with(SPACE, HELD);
        assert!(!desktop.in_directory());
        desktop.key_with(Key::KEY_S, modifiers);
        desktop.sees(&["Building Directory - Switch Office"]);
        desktop.key(Key::KEY_ESCAPE);
        assert!(!desktop.in_directory());
    }
    for (keys, text, modifiers) in [
        // All keys are down in one slow frame.
        (vec![Key::KEY_LEFT_CONTROL, SPACE, Key::KEY_S], vec![], HELD),
        // Ctrl went up in the same frame.
        (
            vec![Key::KEY_LEFT_CONTROL, SPACE, Key::KEY_S],
            vec!['s'],
            Modifiers::default(),
        ),
        // Windows gives a character for Ctrl+Space.
        (
            vec![Key::KEY_LEFT_CONTROL, SPACE, Key::KEY_S],
            vec![' '],
            HELD,
        ),
    ] {
        desktop.app.ui.input.add(Poll {
            keys,
            text,
            modifiers,
            control_gives_space: true,
            ..Poll::default()
        });
        desktop.app.ui.input.add(Poll::default());
        desktop.frame();
        assert!(desktop.in_directory());
        desktop.key(Key::KEY_ESCAPE);
        assert!(!desktop.in_directory());
    }
}

#[test]
fn the_shortcut_types_nothing_and_keeps_the_windows() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.click_worker(1);
    desktop.write("Hello");
    desktop.key_with(SPACE, HELD);
    desktop.type_key(Key::KEY_S, 's');
    assert!(desktop.in_directory());
    // The window behind it gets no input.
    desktop.write("1x");
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.in_directory());
    assert_eq!(desktop.draft(), "Hello");
    desktop.write(" you");
    assert_eq!(desktop.draft(), "Hello you");
    desktop.key(Key::KEY_ESCAPE);

    // The computer, a window of the room and the bug report.
    desktop.key(Key::KEY_ONE);
    desktop.key_with(SPACE, HELD);
    desktop.key(Key::KEY_S);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_some() && !desktop.in_directory());
    desktop.key(Key::KEY_ESCAPE);
    desktop.open(&PropKind::Whiteboard);
    desktop.key(Key::KEY_F10);
    desktop.write("A bug");
    desktop.key_with(SPACE, HELD);
    desktop.key(Key::KEY_S);
    assert!(desktop.in_directory());
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.app.feedback().is_some());
    desktop.sees(&["A bug"]);
}

#[test]
fn another_key_ends_the_shortcut() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.click_worker(1);
    // Another key does its usual work, and the S after it is text.
    desktop.key_with(SPACE, HELD);
    desktop.app.ui.input.add(Poll {
        keys: vec![Key::KEY_A, Key::KEY_S],
        text: vec!['a', 's'],
        ..Poll::default()
    });
    desktop.frame();
    assert_eq!(desktop.draft(), "as");
    // A space without Ctrl is text too.
    desktop.key_with(SPACE, HELD);
    desktop.type_key(SPACE, ' ');
    desktop.type_key(Key::KEY_S, 's');
    assert_eq!(desktop.draft(), "as s");
    // Escape ends only the shortcut.
    desktop.key_with(SPACE, HELD);
    desktop.key(Key::KEY_ESCAPE);
    desktop.type_key(Key::KEY_S, 's');
    assert_eq!(desktop.draft(), "as ss");
    // So does the time.
    desktop.key_with(SPACE, HELD);
    desktop.wait(1.5);
    desktop.key_with(SPACE, HELD);
    desktop.wait(2.1);
    desktop.type_key(Key::KEY_S, 's');
    assert_eq!(desktop.draft(), "as sss");
    assert!(!desktop.in_directory());
    // A held space types nothing, also after Ctrl is up.
    desktop.key_with(SPACE, HELD);
    for _ in 0..3 {
        desktop.app.ui.input.add(Poll {
            text: vec![' '],
            repeats: vec![SPACE],
            ..Poll::default()
        });
        desktop.frame();
    }
    desktop.type_key(Key::KEY_S, 's');
    assert!(desktop.in_directory());
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.draft(), "as sss");
}

/// All keys went down and up before the app looked at the input.
#[test]
fn a_slow_frame_on_windows_types_nothing() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.click_worker(1);
    desktop.write("Hello");
    desktop.app.ui.input.add(Poll {
        keys: vec![Key::KEY_LEFT_CONTROL, SPACE, Key::KEY_S],
        text: vec![' ', 's'],
        control_gives_space: true,
        ..Poll::default()
    });
    desktop.frame();
    assert!(desktop.in_directory());
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.draft(), "Hello");
}

#[test]
fn a_held_space_does_not_hide_the_next_input() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.click_worker(1);
    let with_repeat = |desktop: &mut Desktop, poll: Poll| {
        desktop.key_with(SPACE, HELD);
        desktop.app.ui.input.add(Poll {
            repeats: vec![SPACE],
            ..poll
        });
        desktop.frame();
    };
    let key = |key, text: &str| Poll {
        keys: vec![key],
        text: text.chars().collect(),
        ..Poll::default()
    };
    // The repeat has a character, or it has none.
    for text in ["s", " s"] {
        with_repeat(&mut desktop, key(Key::KEY_S, text));
        assert!(desktop.in_directory(), "{text:?}");
        desktop.key(Key::KEY_ESCAPE);
    }
    assert_eq!(desktop.draft(), "");
    for text in ["a", " a"] {
        with_repeat(&mut desktop, key(Key::KEY_A, text));
        desktop.type_key(Key::KEY_S, 's');
        assert!(!desktop.in_directory(), "{text:?}");
    }
    assert_eq!(desktop.draft(), "asas");
    for text in ["", " "] {
        with_repeat(&mut desktop, key(Key::KEY_ESCAPE, text));
        desktop.type_key(Key::KEY_S, 's');
        assert!(desktop.app.bubble().is_some() && !desktop.in_directory());
    }
    assert_eq!(desktop.draft(), "asasss");
    // A click leaves the bubble, and it ends the shortcut.
    let click = Poll {
        click: true,
        mouse: FLOOR,
        text: vec![' '],
        ..Poll::default()
    };
    with_repeat(&mut desktop, click);
    assert_eq!(desktop.app.focus(), None);
    desktop.key(Key::KEY_S);
    assert!(!desktop.in_directory());
}

/// The time starts at the first press.
#[test]
fn a_held_space_does_not_extend_the_shortcut() {
    for modifiers in [HELD, Modifiers::default()] {
        let mut desktop = Desktop::new(&[alpha()]);
        desktop.key_with(SPACE, HELD);
        for _ in 0..5 {
            desktop.app.ui.input.add(Poll {
                repeats: vec![SPACE],
                modifiers,
                ..Poll::default()
            });
            desktop.wait(0.5);
        }
        desktop.key(Key::KEY_S);
        assert!(!desktop.in_directory());
    }
}

#[test]
fn the_shortcut_needs_an_open_floor() {
    let mut desktop = Desktop::closed(&[alpha()]);
    desktop.frame();
    desktop.key_with(SPACE, HELD);
    desktop.app.open(PROJECT.as_ref());
    desktop.frame();
    desktop.key(Key::KEY_S);
    assert!(!desktop.in_directory());
}

#[test]
fn a_bug_report_waits_on_its_floor() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, BETA, &["Mira"])]);
    desktop.office.set_folder(PROJECT, &[]);
    desktop.office.set_folder(BETA, &[]);
    let first = desktop.app.active();
    desktop.key(Key::KEY_F10);
    desktop.write("A bug");
    desktop.key_with(SPACE, HELD);
    desktop.key(Key::KEY_S);
    desktop.key(Key::KEY_TWO);
    assert!(desktop.app.active() != first && desktop.app.feedback().is_none());
    desktop.key_with(SPACE, HELD);
    desktop.key(Key::KEY_S);
    desktop.key(Key::KEY_ONE);
    assert_eq!(desktop.app.active(), first);
    desktop.sees(&["BUG REPORT", "A bug"]);
}
