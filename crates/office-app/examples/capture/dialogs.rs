//! Windows that are new in version 2. They have no reference pictures.

use office_app::input::Key;
use office_core::agent::TurnState;
use office_core::api::OpenState;
use office_core::machine::{
    ApprovedFile, Bay, MachineApproval, MachineStatus, MachinesView, SecretVariable, Skin, Sprite,
};

use crate::common::{FakeFloor, agent, machine};
use crate::directory::DOOR;
use crate::scenes::{Scene, Stage, Stand, Step, lounge, scene};

const PROJECT: &str = "/home/user/projects/kitchen";

fn opening(stage: &mut Stage, state: OpenState) {
    stage.is_start = true;
    stage.office.close_all();
    stage.start_folder = PROJECT.into();
    stage.office.set_opening(state);
    stage.opens = Some(PROJECT.into());
}

fn import(stage: &mut Stage) {
    opening(stage, OpenState::OffersImport);
}

fn repair(stage: &mut Stage) {
    let state = OpenState::Damaged {
        error: "floor.json: agents[2].desk: 9 is not a desk number (1 to 8)".into(),
        repair: vec![
            "Remove agent #3 (Zoe). Its conversation stays in transcripts/agent-3.jsonl.".into(),
            "Clear the assignee of to-do #7.".into(),
        ],
    };
    opening(stage, state);
}

fn too_many(stage: &mut Stage) {
    opening(stage, OpenState::TooManyFloors);
}

fn failed(stage: &mut Stage) {
    let error = "Another Clanker Office uses this project. Close it first.";
    opening(stage, OpenState::Failed(error.into()));
}

/// The content of an approval window.
pub fn toaster_approval(hash: &str) -> MachineApproval {
    MachineApproval {
        hash: hash.into(),
        project: PROJECT.into(),
        command: "python3".into(),
        args: vec!["tools/toaster.py".into(), "--slots=2".into()],
        env: vec![("TOASTER_MODE".into(), "crispy bread".into())],
        secrets: vec!["TOASTER_KEY".into()],
        files: vec![ApprovedFile {
            path: "tools/toaster.py".into(),
            sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into(),
        }],
        note: Some("The command can use more files than the listed ones."),
        changed: true,
    }
}

pub fn approval(stage: &mut Stage) {
    stage.is_window = true;
    let mut toaster = machine(Bay::all().next().unwrap(), Sprite::Skin(Skin::Terminal));
    toaster.name = "Toaster".into();
    toaster.status = MachineStatus::NeedsApproval;
    toaster.approval = Some(toaster_approval("1"));
    toaster.secrets = vec![SecretVariable {
        name: "TOASTER_KEY".into(),
        is_set: false,
    }];
    stage.floor.change(|view| {
        view.machines = MachinesView {
            machines: vec![toaster],
            problem: None,
        }
        .into();
    });
}

fn notice(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    stage
        .floor
        .notice("Could not save the to-do list.\nNo space left on the device.");
    stage.floor.notice("The browser review has no connection.");
}

/// The active floor has a question, and another floor works.
fn live(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    stage.question(1, &[("Which wall?", &["North", "South"], false)]);
    let kitchen = FakeFloor::new(2, PROJECT);
    kitchen.change(|view| view.agents = vec![agent(1, "Boss", 1), agent(2, "Helper", 2)]);
    for id in [1, 2] {
        kitchen.change_agent(id, |agent| {
            agent.summary.turn = TurnState::Active;
        });
    }
    kitchen.change_agent(1, |agent| agent.summary.background_active = 1);
    stage.office.add_floor(&kitchen);
    stage.office.add_closed(3, "/home/user/projects/garden");
    stage.is_window = true;
    stage.click(DOOR.0, DOOR.1);
}

fn live_evict(stage: &mut Stage) {
    live(stage);
    stage.key(Key::KEY_DOWN);
    stage.steps.push(Step::Press("Evict..."));
}

const ADA: &[Stand] = &[lounge(1)];

pub const DIALOG_SCENES: &[Scene] = &[
    scene("v2-start-import", 1.0, import, &[]),
    scene("v2-start-repair", 1.0, repair, &[]),
    scene("v2-start-too-many", 1.0, too_many, &[]),
    scene("v2-start-failed", 1.0, failed, &[]),
    scene("v2-approval", 1.0, approval, &[]),
    scene("v2-notice", 1.0, notice, ADA),
    scene("v2-directory-live", 1.0, live, ADA),
    scene("v2-directory-live-evict", 1.0, live_evict, ADA),
];
