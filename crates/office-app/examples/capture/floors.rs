//! The five rooms, by day, in the evening and at night. They are new in version 2.1.

use std::sync::Arc;

use office_core::agent::{ProcessState, TurnState};
use office_core::machine::{Bay, MachinesView, Skin, Sprite};

use office_sim::map::PropKind;

use crate::common::machine;
use crate::scenes::{Pose, Scene, Stage, Stand, Step, at, lounge, scene, seat};

const NAMES: [&str; 8] = ["Ada", "Bob", "Cleo", "Dan", "Eve", "Finn", "Gus", "Hana"];

/// The tickets and the mail, and the machines of the project in the other bays.
fn room<const FLOOR: u32>(stage: &mut Stage, hour: i64, has_own: bool) {
    stage.on_floor(FLOOR);
    stage.hour = hour;
    stage.install_tickets();
    stage.floor.change(|view| view.agents.clear());
    if has_own {
        stage.floor.change(|view| {
            let mut machines = view.machines.machines.clone();
            let skins = [Skin::Terminal, Skin::Radar, Skin::Cabinet, Skin::Terminal];
            let own = Bay::external().zip(skins);
            machines.extend(own.map(|(bay, skin)| machine(bay, Sprite::Skin(skin))));
            view.machines = Arc::new(MachinesView {
                machines,
                problem: None,
            });
        });
    }
    for (number, name) in (1..).zip(NAMES) {
        stage.hire(number, name, number as u8);
    }
}

fn turns(stage: &mut Stage, numbers: impl Iterator<Item = u32>) {
    for number in numbers {
        let turn = TurnState::Active;
        stage
            .floor
            .change_agent(number, |agent| agent.summary.turn = turn);
    }
}

/// All work at their desks, and some of them speak.
fn day<const FLOOR: u32>(stage: &mut Stage) {
    room::<FLOOR>(stage, 12, false);
    turns(stage, 1..=8);
    for (number, text) in [(3, "I run the tests now"), (8, "The door opens again")] {
        stage.toasts.push((number, text.into()));
    }
}

/// All have a break.
fn evening<const FLOOR: u32>(stage: &mut Stage) {
    room::<FLOOR>(stage, 19, true);
}

/// Some sleep, and the others use the machines.
fn night<const FLOOR: u32>(stage: &mut Stage) {
    room::<FLOOR>(stage, 23, true);
    for number in 1..=3 {
        stage.floor.change_agent(number, |agent| {
            agent.summary.process = ProcessState::Sleeping;
        });
    }
    turns(stage, 4..=8);
}

const DAY: &[Stand] = &[
    seat(1),
    seat(2),
    seat(3),
    seat(4),
    seat(5),
    seat(6),
    seat(7),
    seat(8),
];
const EVENING: &[Stand] = &[
    lounge(1),
    lounge(2),
    lounge(3),
    lounge(4),
    lounge(5),
    lounge(6),
    lounge(7),
    lounge(8),
];
const NIGHT: &[Stand] = &[
    at(1, Pose::Sofa),
    at(2, Pose::Sofa),
    at(3, Pose::Sofa),
    at(4, Pose::Bay(1, 0)),
    at(5, Pose::Bay(3, 0)),
    at(6, Pose::Bay(4, 1)),
    at(7, Pose::Bay(5, 0)),
    at(8, Pose::Bay(6, 1)),
];

/// The user plays with the things of the room.
fn play<const FLOOR: u32>(stage: &mut Stage, hour: i64) {
    room::<FLOOR>(stage, hour, false);
    let dart = Step::Use(|kind| *kind == PropKind::Dartboard, 0.3);
    stage.steps = vec![
        dart,
        dart,
        dart,
        Step::Use(|kind| *kind == PropKind::Lamp, 0.0),
        Step::Use(|kind| matches!(kind, PropKind::Kitchenette(_)), 0.0),
        Step::Use(|kind| *kind == PropKind::Bookshelf, 0.0),
        Step::Use(|kind| *kind == PropKind::SnackMachine, 0.0),
        Step::Use(|kind| *kind == PropKind::Fridge, 0.2),
        Step::Use(|kind| matches!(kind, PropKind::Picture(_)), 0.15),
    ];
}

/// One lamp is on by day.
fn play_day<const FLOOR: u32>(stage: &mut Stage) {
    play::<FLOOR>(stage, 12);
}

/// One lamp is off at night.
fn play_night<const FLOOR: u32>(stage: &mut Stage) {
    play::<FLOOR>(stage, 23);
}

macro_rules! floors {
    ($($name:literal, $floor:literal;)*) => {
        &[$(
            scene(concat!("v2-floor-", $name, "-day"), 1.0, day::<$floor>, DAY),
            scene(concat!("v2-floor-", $name, "-evening"), 1.0, evening::<$floor>, EVENING),
            scene(concat!("v2-floor-", $name, "-night"), 1.0, night::<$floor>, NIGHT),
            scene(concat!("v2-floor-", $name, "-play-day"), 1.0, play_day::<$floor>, DAY),
            scene(concat!("v2-floor-", $name, "-play-night"), 1.0, play_night::<$floor>, DAY),
        )*]
    };
}

pub const FLOOR_SCENES: &[Scene] = floors! {
    "1-studio", 1;
    "2-plaza", 2;
    "3-reception", 3;
    "4-front-desk", 4;
    "5-alcoves", 5;
};
