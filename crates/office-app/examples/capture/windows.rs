//! Several windows beside each other, their tabs in a small office, and a recording that goes on in a
//! window behind another one.

use office_app::input::{Key, Modifiers};

use crate::computer::themes;
use crate::mails::mails;
use crate::scenes::{Scene, Stage, Step, scene};
use crate::tickets::TEAM;

const ANSWER: &str = "Take Excel first, and ";
const ALT: Modifiers = Modifiers {
    alt: true,
    shift: false,
    control: false,
    logo: false,
};
const CONTROL: Modifiers = Modifiers {
    control: true,
    alt: false,
    shift: false,
    logo: false,
};
/// A free place of the room. A click there gives the keyboard to the room.
const FLOOR: (f32, f32) = (665.0, 130.0);
const SMALL: Step = Step::Resize(640, 360);

/// Press the key of a desk while another window is open.
fn open_ada(stage: &mut Stage) {
    stage.click(FLOOR.0, FLOOR.1);
    stage.open_desk(1);
}

/// The computer covers the mailbox, so its window opens last.
fn windows(stage: &mut Stage) {
    mails(stage);
    stage.open_board();
    stage.open_mail();
    open_ada(stage);
}

/// The user speaks to Ada, and reads a mail.
fn recording(stage: &mut Stage) {
    mails(stage);
    stage.open_mail();
    open_ada(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear(ANSWER));
    stage.steps.push(Step::Wait(12.0));
    stage.press("Reply");
}

/// The shortcut in the window of the mail does not stop the recording of the other window.
fn question(stage: &mut Stage) {
    recording(stage);
    stage.steps.push(Step::Chord(Key::KEY_R, CONTROL));
}

fn list(stage: &mut Stage) {
    windows(stage);
    stage.steps.push(Step::Chord(Key::KEY_LEFT, ALT));
}

fn small(stage: &mut Stage) {
    windows(stage);
    stage.steps.push(SMALL);
}

fn small_room(stage: &mut Stage) {
    small(stage);
    stage.choose("Tab", "Room");
}

fn small_recording(stage: &mut Stage) {
    recording(stage);
    stage.steps.push(SMALL);
}

fn small_question(stage: &mut Stage) {
    small_recording(stage);
    stage.steps.push(Step::Chord(Key::KEY_R, CONTROL));
}

pub const WINDOW_SCENES: &[Scene] = themes! {
    "v2-windows", windows, TEAM;
    "v2-windows-recording", recording, TEAM;
    "v2-windows-question", question, TEAM;
    "v2-windows-list", list, TEAM;
    "v2-windows-small", small, TEAM;
    "v2-windows-small-room", small_room, TEAM;
    "v2-windows-small-recording", small_recording, TEAM;
    "v2-windows-small-question", small_question, TEAM;
};
