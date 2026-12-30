//! The scenes of the bug report over the room and over a window.

use office_app::input::Key;

use crate::common::FakeFloor;
use crate::computer::themes;
use crate::scenes::{Scene, Stage, Step, scene};
use crate::tickets::{TEAM, tickets, window};

const TITLE: &str = "The lamp at the sofa stays on";
const TEXT: &str = "It is noon, and all other lamps are off.";

fn room(stage: &mut Stage) {
    tickets(stage);
    stage.key(Key::KEY_F10);
    stage.steps.push(Step::Text(TITLE));
    stage.key(Key::KEY_ENTER);
    stage.key(Key::KEY_ENTER);
    stage.steps.push(Step::Text(TEXT));
}

/// Three open floors. Two of them have a folder with the same name.
fn floors(stage: &mut Stage) {
    for (id, path) in [
        (2, "/home/user/games/nova-protocol"),
        (3, "/home/user/old/nova-protocol"),
    ] {
        stage.office.add_floor(&FakeFloor::new(id, path));
    }
    room(stage);
    stage.press("Floor");
}

fn floor_chosen(stage: &mut Stage) {
    floors(stage);
    stage
        .steps
        .push(Step::Choose("Choice", "games/nova-protocol"));
}

fn floors_small(stage: &mut Stage) {
    stage.size = (640, 360);
    floors(stage);
}

fn over_window(stage: &mut Stage) {
    window(stage);
    stage.key(Key::KEY_F10);
}

fn recording(stage: &mut Stage) {
    room(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("The one at the plant too."));
}

fn failed(stage: &mut Stage) {
    room(stage);
    stage
        .floor
        .fail_next("Could not save the ticket: No space left on device.");
    stage.press("Send");
}

fn small(stage: &mut Stage) {
    stage.size = (640, 360);
    room(stage);
}

fn large(stage: &mut Stage) {
    stage.size = (1920, 1024);
    room(stage);
}

pub const FEEDBACK_SCENES: &[Scene] = themes! {
    "v2-report-room", room, TEAM;
    "v2-report-floors", floors, TEAM;
    "v2-report-floor-chosen", floor_chosen, TEAM;
    "v2-report-floors-small", floors_small, TEAM;
    "v2-report-window", over_window, TEAM;
    "v2-report-recording", recording, TEAM;
    "v2-report-failed", failed, TEAM;
    "v2-report-small", small, TEAM;
    "v2-report-large", large, TEAM;
};
