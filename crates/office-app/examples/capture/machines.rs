//! The windows of the machines in the bays. They are new in version 2 and have no reference pictures.

use office_core::machine::{
    Bay, MachineCall, MachineStatus, MachineTool, MachineView, MachinesView, SecretVariable, Skin,
    Sprite,
};

use office_machines::{OfficeMachine, builtin};
use serde_json::{Value, json};

use crate::common::{agent_id, machine};
use crate::dialogs::{approval, toaster_approval};
use crate::scenes::{Pose, Scene, Stage, Stand, Step, at, lounge, scene};

const ADA: u32 = 1;
const BOB: u32 = 2;
/// Tiles in pixels.
const TILE: f32 = 32.0;
const TAB: &str = "Tab";

/// The machines show JSON like this.
fn pretty(value: Value) -> String {
    serde_json::to_string_pretty(&value).unwrap()
}

fn call(agent: Option<u32>, tool: &str, arguments: Value, result: &str) -> MachineCall {
    MachineCall {
        agent: agent.map(agent_id),
        tool: format!("machine-1_{tool}"),
        arguments: pretty(arguments),
        result: result.into(),
        failed: false,
        started_at: 0,
        duration_ms: 42,
    }
}

fn toaster() -> MachineView {
    let mut toaster = machine(Bay::all().next().unwrap(), Sprite::Skin(Skin::Terminal));
    let tool = |name: &str, description: &str| MachineTool {
        name: format!("machine-1_{name}"),
        description: description.into(),
    };
    toaster.name = "Toaster".into();
    toaster.approval = Some(toaster_approval("1"));
    toaster.tools = vec![
        tool(
            "toast",
            "Toast bread. Give the number of slices and the level from 1 to 9.",
        ),
        tool("report", "Write a report of the day in Markdown."),
        tool("clean", "Empty the crumb tray."),
    ];
    toaster.secrets = vec![
        SecretVariable {
            name: "TOASTER_KEY".into(),
            is_set: true,
        },
        SecretVariable {
            name: "BAKERY_TOKEN".into(),
            is_set: false,
        },
    ];
    toaster
}

fn install(stage: &mut Stage, machine: MachineView) {
    stage.hire(ADA, "Ada", 1);
    stage.hire(BOB, "Bob", 2);
    stage.floor.change(|view| {
        view.machines = MachinesView {
            machines: vec![machine],
            problem: None,
        }
        .into();
    });
}

/// The machine of the tickets as the app shows it.
fn tickets_room(stage: &mut Stage) {
    let machines = office_machines::builtin::machines();
    let mut views = machines.iter().map(OfficeMachine::view);
    let tickets = views.find(|view| view.id.as_str() == builtin::id::TICKETS);
    install(stage, tickets.expect("it is always there"));
}

fn tickets_tools(stage: &mut Stage) {
    tickets_room(stage);
    open(stage);
    stage.choose(TAB, "Tools");
}

fn open(stage: &mut Stage) {
    let place = Bay::all().next().unwrap().footprint();
    let middle = |tile: u8| (f32::from(tile) + 0.5) * TILE;
    stage.open_prop((middle(place.x), middle(place.y)));
}

fn idle(stage: &mut Stage) {
    install(stage, toaster());
    open(stage);
}

fn with_calls(stage: &mut Stage) -> MachineView {
    let now = stage.now();
    let mut toaster = toaster();
    let report = "# Toast of today\n\n- 12 slices, **3** of them black\n- Tray: `full`\n\n\
                  | Hour | Slices |\n| --- | --- |\n| 08 | 9 |\n| 09 | 3 |";
    let data = pretty(json!({"slices": 2, "seconds": 95, "events": ["down", "hot", "up"]}));
    toaster.calls = vec![
        call(Some(ADA), "report", json!({}), report),
        MachineCall {
            failed: true,
            duration_ms: 30_000,
            ..call(Some(BOB), "clean", json!({}), "The tray is stuck.")
        },
        call(None, "toast", json!({"slices": 2, "level": 4}), &data),
    ];
    for (minutes, call) in [25, 9, 1].into_iter().zip(&mut toaster.calls) {
        call.started_at = now - minutes * 60;
    }
    toaster
}

fn calls(stage: &mut Stage) {
    let machine = with_calls(stage);
    install(stage, machine);
    open(stage);
}

fn markdown_call(stage: &mut Stage) {
    calls(stage);
    stage.choose("Call", "report");
}

fn failed(stage: &mut Stage) {
    let mut machine = with_calls(stage);
    let error = "The program of the machine ended with exit code 1.\n\
                 Traceback: No module named 'bread'";
    machine.status = MachineStatus::Failed(error.into());
    install(stage, machine);
    open(stage);
    stage.choose("Call", "clean");
}

fn tools(stage: &mut Stage) {
    idle(stage);
    stage.choose(TAB, "Tools");
    stage.press("Arguments (a JSON object)");
    stage.steps.push(Step::Text(r#"{"slices": 2}"#));
}

fn secrets(stage: &mut Stage) {
    idle(stage);
    stage.choose(TAB, "Secrets");
    stage.press("New value");
    stage.steps.push(Step::Text("not-for-pictures"));
}

fn restart(stage: &mut Stage) {
    install(stage, toaster());
    stage
        .floor
        .change(|view| view.restart_offer = vec![agent_id(ADA), agent_id(BOB)]);
}

/// The file of the machine changes after the window opened.
fn approval_changed(stage: &mut Stage) {
    approval(stage);
    stage.steps.push(Step::Change(|stage| {
        stage.floor.change(|view| {
            let mut machines = (*view.machines).clone();
            let mut next = toaster_approval("2");
            next.args.push("--burn".into());
            machines.machines[0].approval = Some(next);
            view.machines = machines.into();
        });
    }));
}

const TEAM: &[Stand] = &[lounge(ADA), lounge(BOB)];

pub const MACHINE_SCENES: &[Scene] = &[
    scene("v2-approval-changed", 1.0, approval_changed, &[]),
    scene("v2-inspector-idle", 1.0, idle, TEAM),
    scene("v2-inspector-calls", 1.0, calls, TEAM),
    scene("v2-inspector-markdown", 1.0, markdown_call, TEAM),
    scene("v2-inspector-failed", 1.0, failed, TEAM),
    scene("v2-inspector-tools", 1.0, tools, TEAM),
    scene("v2-inspector-secrets", 1.0, secrets, TEAM),
    scene("v2-restart", 1.0, restart, TEAM),
    scene(
        "v2-tickets-room",
        0.5,
        tickets_room,
        &[at(ADA, Pose::Bay(1, 0)), lounge(BOB)],
    ),
    scene("v2-tickets-tools", 1.0, tickets_tools, TEAM),
];
