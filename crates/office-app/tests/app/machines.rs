//! The window of a machine, and the offer to restart agents.

use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::canvas::Point;
use office_core::api::{Command, MachineChange};
use office_core::machine::{
    Bay, MachineApproval, MachineCall, MachineStatus, MachineTool, MachineView, MachinesView,
    SecretVariable, Skin, Sprite,
};
use office_machines::{OfficeMachine, builtin};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, agent_id, machine};
use crate::desktop::{Desktop, FLOOR, PROJECT, alpha};

const ARGUMENTS: &str = "Arguments (a JSON object)";
const VALUE: &str = "not-for-your-eyes";
const KEY: &str = "TOASTER_KEY";

fn approval() -> MachineApproval {
    MachineApproval {
        hash: "one".into(),
        project: PROJECT.into(),
        command: "python3".into(),
        args: Vec::new(),
        env: Vec::new(),
        secrets: vec![KEY.into()],
        files: Vec::new(),
        note: None,
        changed: false,
    }
}

fn toaster() -> MachineView {
    let mut machine = machine(Bay::all().next().unwrap(), Sprite::Skin(Skin::Terminal));
    machine.name = "Toaster".into();
    let tools = ["toast", "clean"].map(|name| MachineTool {
        name: format!("{}_{name}", machine.id),
        description: format!("Use it to {name}."),
    });
    machine.tools = tools.into();
    machine.approval = Some(approval());
    machine.secrets = vec![
        SecretVariable {
            name: KEY.into(),
            is_set: false,
        },
        SecretVariable {
            name: "BAKERY_TOKEN".into(),
            is_set: true,
        },
    ];
    machine
}

fn call(tool: &str, agent: Option<u32>, result: &str) -> MachineCall {
    MachineCall {
        agent: agent.map(agent_id),
        tool: format!("{}_{tool}", toaster().id),
        arguments: "{\n  \"slices\": 2\n}".into(),
        result: result.into(),
        failed: false,
        started_at: 43_140,
        duration_ms: 95,
    }
}

fn install(floor: &FakeFloor, machine: MachineView) {
    floor.change(|view| {
        view.machines = Arc::new(MachinesView {
            machines: vec![machine],
            problem: None,
        });
    });
}

fn changes(floor: &FakeFloor) -> Vec<MachineChange> {
    let commands = floor.take_commands().into_iter();
    commands
        .map(|command| match command {
            Command::Machine { machine, change } if machine == toaster().id => change,
            other => panic!("{other:?}"),
        })
        .collect()
}

fn open(floor: &Arc<FakeFloor>, machine: MachineView) -> Desktop {
    let mut bays = Bay::all();
    let bay = bays.find(|bay| bay.footprint() == machine.footprint);
    let kind = PropKind::Machine(machine.id.clone(), bay.unwrap());
    install(floor, machine);
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open(&kind);
    desktop
}

#[test]
fn the_inspector_shows_the_calls() {
    let floor = alpha();
    let mut desktop = open(&floor, toaster());
    desktop.sees(&["MACHINE", "Toaster: Ready", "No calls yet."]);
    let mut machine = toaster();
    machine.calls = vec![
        call("clean", Some(1), "# Tray\n\n- Empty"),
        call("toast", None, "{\n  \"burnt\": true\n}"),
    ];
    install(&floor, machine.clone());
    desktop.frame();
    // The newest call is first and open. It is live, so the next one replaces it.
    assert_eq!(desktop.items("Call"), ["toast", "clean"]);
    desktop.sees(&["toast, by You", "done after 95 ms", "\"burnt\": true"]);
    desktop.press("Call", "clean");
    desktop.sees(&["clean, by Boss", "- Empty"]);
    assert!(!desktop.text().contains('#'), "Markdown has its format");

    machine.calls.push(MachineCall {
        failed: true,
        ..call("toast", Some(9), "It burns.")
    });
    install(&floor, machine);
    desktop.frame();
    // The selected call stays open.
    desktop.sees(&["clean, by Boss"]);
    for _ in 0..3 {
        desktop.key(Key::KEY_UP);
    }
    desktop.sees(&["toast, by Employee left", "failed after 95 ms", "It burns."]);
}

#[test]
fn the_user_tests_and_restarts_a_machine() {
    let floor = alpha();
    let mut desktop = open(&floor, toaster());
    desktop.press("Tab", "Tools");
    assert_eq!(desktop.items("Tool"), ["toast", "clean"]);
    desktop.press("Tool", "clean");
    desktop.sees(&["Use it to clean."]);
    desktop.fill(ARGUMENTS, "{\"tray\": 1}");
    floor.fail_next("The arguments are not a JSON object.");
    desktop.press("Run test", "");
    assert_eq!(desktop.message(), "The arguments are not a JSON object.");
    desktop.sees(&["\"tray\": 1"]);
    floor.take_commands();
    desktop.press("Run test", "");
    let test = MachineChange::Test {
        tool: toaster().tools[1].name.clone(),
        arguments: "{\"tray\": 1}".into(),
    };
    assert_eq!(changes(&floor), [test]);
    assert_eq!(desktop.message(), "The test runs. Its call will show here.");
    let mut machine = toaster();
    machine.calls = vec![call("clean", None, "Clean.")];
    install(&floor, machine.clone());
    desktop.frame();
    desktop.sees(&["clean, by You", "Clean."]);
    assert_eq!(desktop.message(), "");

    desktop.press("Refresh", "");
    assert_eq!(changes(&floor), [MachineChange::Refresh]);
    assert_eq!(desktop.message(), "The machine starts.");
    machine.status = MachineStatus::Starting;
    install(&floor, machine.clone());
    desktop.frame();
    assert!(desktop.control("Refresh", "").is_none());
    // The end of the program is an error with an offer.
    let error = "The program of the machine ended with exit code 1.";
    machine.status = MachineStatus::Failed(error.into());
    install(&floor, machine);
    desktop.frame();
    desktop.sees(&[error]);
    desktop.press("Tab", "Tools");
    assert!(desktop.control("Run test", "").is_none());
    desktop.press("Start again", "");
    assert_eq!(changes(&floor), [MachineChange::Refresh]);
}

#[test]
fn the_tickets_have_no_program_to_start_or_test() {
    let machines = office_machines::builtin::machines();
    let mut views = machines.iter().map(OfficeMachine::view);
    let tickets = views.find(|view| view.id.as_str() == builtin::id::TICKETS);
    let floor = alpha();
    let mut desktop = open(&floor, tickets.unwrap());
    desktop.sees(&["Tickets: Ready", "No calls yet."]);
    assert!(desktop.control("Refresh", "").is_none());
    assert!(desktop.control("Revoke approval", "").is_none());
    desktop.press("Tab", "Tools");
    let tools = ["ticket_list", "ticket_get", "ticket_plan", "ticket_decline"];
    assert_eq!(desktop.items("Tool"), tools);
    assert!(desktop.control("Run test", "").is_none());
    desktop.press("Tab", "Secrets");
    desktop.sees(&["This machine has no secret variables."]);
}

#[test]
fn a_revoked_machine_needs_a_new_approval() {
    let floor = alpha();
    let mut desktop = open(&floor, toaster());
    desktop.press("Revoke approval", "");
    assert_eq!(changes(&floor), [MachineChange::Revoke]);
    assert!(!desktop.has_window());
    let mut machine = toaster();
    machine.status = MachineStatus::Refused;
    let kind = PropKind::Machine(machine.id.clone(), Bay::all().next().unwrap());
    install(&floor, machine);
    desktop.wait(1.0);
    assert!(
        desktop.app.approval().is_none(),
        "it asks only after a click"
    );
    desktop.click_at(desktop.prop(&kind));
    assert!(desktop.app.approval().is_some() && !desktop.has_window());

    // A machine that goes away closes its window.
    desktop.key(Key::KEY_ESCAPE);
    install(&floor, toaster());
    desktop.frame();
    desktop.open(&kind);
    floor.change(|view| view.machines = Arc::default());
    desktop.frame();
    assert!(!desktop.has_window());
}

#[test]
fn a_secret_value_is_never_on_the_screen() {
    let floor = alpha();
    let mut desktop = open(&floor, toaster());
    let is_hidden = |desktop: &Desktop| {
        assert!(!desktop.text().contains(VALUE));
        let has_value =
            |control: &(&str, &str)| control.0.contains(VALUE) || control.1.contains(VALUE);
        assert!(!desktop.controls().iter().any(has_value));
        assert_eq!(desktop.copied, None);
    };
    desktop.press("Tab", "Secrets");
    assert_eq!(desktop.items("Secret"), [KEY, "BAKERY_TOKEN"]);
    desktop.sees(&[&format!("{KEY} is not set")]);
    assert!(desktop.control("Save", "").is_none() && desktop.control("Remove", "").is_none());
    desktop.fill("New value", VALUE);
    is_hidden(&desktop);
    // The user cannot copy it.
    desktop.key_with(Key::KEY_A, crate::desktop::HELD);
    desktop.key_with(Key::KEY_C, crate::desktop::HELD);
    desktop.key_with(Key::KEY_X, crate::desktop::HELD);
    is_hidden(&desktop);
    desktop.fill("New value", VALUE);
    // An error keeps the value in the field, but does not show it.
    floor.fail_next("The disk is full.");
    desktop.press("Save", "");
    assert_eq!(desktop.message(), "The disk is full.");
    is_hidden(&desktop);
    floor.take_commands();
    desktop.press("Save", "");
    let commands = changes(&floor);
    let [
        MachineChange::SetSecret {
            name,
            value: Some(value),
        },
    ] = commands.as_slice()
    else {
        panic!("{commands:?}");
    };
    assert_eq!((name.as_str(), value.0.as_str()), (KEY, VALUE));
    assert!(!format!("{commands:?}").contains(VALUE), "not in a log");
    assert_eq!(desktop.message(), "Saved. The machine starts again.");
    assert!(desktop.control("Save", "").is_none(), "the field is empty");

    // Another variable or another tab forgets the text.
    desktop.fill("New value", VALUE);
    desktop.press("Secret", "BAKERY_TOKEN");
    assert!(desktop.control("Save", "").is_none());
    desktop.fill("New value", VALUE);
    desktop.press("Tab", "Tools");
    desktop.press("Tab", "Secrets");
    assert!(desktop.control("Save", "").is_none());
    assert!(changes(&floor).is_empty());
    desktop.press("Remove", "");
    let removed = MachineChange::SetSecret {
        name: "BAKERY_TOKEN".into(),
        value: None,
    };
    assert_eq!(changes(&floor), [removed]);
    assert_eq!(desktop.message(), "Removed. The machine starts again.");
    is_hidden(&desktop);
}

#[test]
fn the_restart_offer_does_not_block_the_room() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    assert!(!desktop.shows("NEW TOOLS"));
    floor.change(|view| view.restart_offer = vec![agent_id(1), agent_id(2)]);
    desktop.frame();
    desktop.sees(&["NEW TOOLS", "Boss and Helper do not"]);
    // The room, the bubble and the keys still work.
    desktop.click_worker(1);
    assert!(desktop.app.bubble().is_some());
    desktop.sees(&["NEW TOOLS"]);
    desktop.key(Key::KEY_ESCAPE);
    // A click on the banner does not reach the room.
    let restart = desktop.control("Restart", "").unwrap();
    desktop.click_at(Point::new(restart.x - 200.0, restart.center().y));
    assert!(desktop.app.bubble().is_none() && !desktop.has_window());
    // Another window covers the offer, and it comes back.
    desktop.key(Key::KEY_THREE);
    assert!(!desktop.shows("NEW TOOLS"));
    desktop.key(Key::KEY_ESCAPE);
    desktop.sees(&["NEW TOOLS"]);
    assert!(floor.take_commands().is_empty());

    floor.fail_next("An agent does not stop.");
    desktop.press("Restart", "");
    desktop.sees(&["OFFICE NOTICE", "An agent does not stop.", "NEW TOOLS"]);
    desktop.press("Dismiss", "");
    desktop.press("Restart", "");
    assert_eq!(
        floor.take_commands(),
        [Command::RestartAgents, Command::RestartAgents]
    );
    desktop.press("Not now", "");
    assert_eq!(floor.take_commands(), [Command::DismissRestart]);
    floor.change(|view| view.restart_offer.clear());
    desktop.frame();
    assert!(!desktop.shows("NEW TOOLS"));
    desktop.click_at(FLOOR);
}
