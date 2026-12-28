//! Employees that walk behind and in front of the props. The scenes are new in version 2.
use std::sync::Arc;

use office_core::agent::TurnState;
use office_core::machine::Facing::{Down, Left, Right, Up};
use office_core::machine::{Bay, MachinesView, Skin, Sprite};

use crate::common::machine;
use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, at, scene, walk};

const NAMES: [&str; 8] = ["Ada", "Bob", "Cleo", "Dan", "Eve", "Finn", "Gus", "Hana"];
/// It stands at the last machine.
const THINKS: u32 = 7;

/// The tickets, the mail, and a machine in each other bay.
fn machines(stage: &mut Stage) {
    stage.install_tickets();
    stage.floor.change(|view| {
        view.agents.clear();
        let mut machines = view.machines.machines.clone();
        let skins = [Skin::Terminal, Skin::Radar, Skin::Cabinet, Skin::Terminal];
        let others = Bay::external().zip(skins);
        machines.extend(others.map(|(bay, skin)| machine(bay, Sprite::Skin(skin))));
        view.machines = Arc::new(MachinesView {
            machines,
            problem: None,
        });
    });
    for (number, name) in (1..).zip(NAMES) {
        stage.hire(number, name, number as u8);
    }
    stage
        .floor
        .change_agent(THINKS, |agent| agent.summary.turn = TurnState::Active);
}

fn props(stage: &mut Stage) {
    for (number, name) in (1..).zip(NAMES) {
        stage.hire(number, name, number as u8);
    }
}

/// All are behind the machines. Cleo uses one, and Gus thinks at one.
const MACHINES: &[Stand] = &[
    walk(1, 136, 448, Left),
    Stand(2, Pose::Brings, 236, 448, Right),
    at(3, Pose::Bay(3, 0)),
    walk(4, 330, 448, Right),
    Stand(5, Pose::Carry, 424, 448, Left),
    Stand(6, Pose::HandsIn(1), 480, 448, Left),
    walk(THINKS, 512, 448, Down),
    walk(8, 586, 448, Left),
];
/// Behind a desk, the water, the sofa and a lamp, and in front of the printer, the rack and the table.
const PROPS: &[Stand] = &[
    walk(1, 60, 128, Right),
    walk(2, 210, 288, Left),
    walk(3, 712, 160, Right),
    walk(4, 790, 160, Left),
    walk(5, 890, 160, Right),
    walk(6, 684, 104, Up),
    walk(7, 880, 104, Up),
    Stand(8, Pose::Carry, 800, 360, Up),
];

pub const DEPTH_SCENES: &[Scene] = themes! {
    "v2-depth-machines", machines, MACHINES;
    "v2-depth-props", props, PROPS;
};
