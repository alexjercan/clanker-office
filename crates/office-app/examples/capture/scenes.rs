//! The scenes with the names of their reference pictures. To add a scene, add one line to `SCENES` and,
//! if no other scene has the same state, one function that fills the `Stage`.

use std::path::PathBuf;
use std::sync::Arc;

use office_app::input::{Key, Modifiers};
use office_app::ui::clock::Phases;
use office_app::ui::prop::Page;
use office_core::agent::{Avatar, Away, AwayReason, ProcessState, TurnState};
use office_core::harness::{AgentConfig, Harness};
use office_core::ids::{FloorId, JobId, QuestionId};
use office_core::job::{JobState, JobView};
use office_core::machine::Facing::{self, Down, Left, Right, Up};
use office_core::machine::{Bay, MachinesView, Skin, Sprite};
use office_core::question::{Question, QuestionItem};
use office_core::todo::TodoStatus;
use office_sim::map::PropKind;

use serde_json::json;
use tempfile::TempDir;

use crate::common::{
    FakeFloor, FakeOffice, FakeSettings, TEST_MODEL, agent, agent_id, assistant, floor_id, machine,
    todos, user,
};

/// What an employee does.
#[derive(Clone, Copy, PartialEq)]
pub enum Pose {
    /// On the way to a tile.
    Walk,
    /// On the way with its box.
    Carry,
    /// The box stands on the desk.
    Unpack,
    /// A fired employee.
    Packs,
    Leaves,
    Seat,
    /// At the desk after a turn.
    Rest,
    Lounge,
    /// At a spot of the server rack.
    Rack(usize),
    /// The seat of its desk number on the sofa.
    Sofa,
    /// It uses the machine in this bay, at this spot.
    Bay(u8, usize),
    /// On the way to the mailbox with a letter.
    Brings,
    /// On the way to the desk of this other agent with a folder.
    HandsIn(u32),
    /// It puts a letter into the mailbox.
    Drops,
    /// It writes at a spot of the whiteboard.
    Board(usize),
    /// At a spot of the coffee table.
    Table(usize),
    /// It talks to this other agent.
    Visits(u32),
}

/// One employee. The position is in pixels of the room of version 1. A pose at a fixed spot ignores it.
#[derive(Clone, Copy)]
pub struct Stand(pub u32, pub Pose, pub i32, pub i32, pub Facing);

pub const fn walk(id: u32, x: i32, y: i32, facing: Facing) -> Stand {
    Stand(id, Pose::Walk, x, y, facing)
}

const fn carry(id: u32, x: i32, y: i32, facing: Facing) -> Stand {
    Stand(id, Pose::Carry, x, y, facing)
}

pub const fn at(id: u32, pose: Pose) -> Stand {
    Stand(id, pose, 0, 0, Up)
}

pub const fn lounge(id: u32) -> Stand {
    at(id, Pose::Lounge)
}

pub const fn rest(id: u32) -> Stand {
    at(id, Pose::Rest)
}

pub const fn rack(id: u32) -> Stand {
    at(id, Pose::Rack(0))
}

pub const fn seat(id: u32) -> Stand {
    at(id, Pose::Seat)
}

/// Input before the last frame, at the time zero. The caret blinks from this time.
#[derive(Clone, Copy)]
pub enum Step {
    Click(f32, f32),
    /// A click on a prop of the room that opens a window.
    Open(f32, f32),
    /// Click a thing of the room, then let a part of its animation pass. No later frame lets time pass.
    Use(fn(&PropKind) -> bool, f32),
    /// Open a window that no prop of this branch opens.
    Show(fn() -> Page),
    /// Move the pointer.
    Point(f32, f32),
    Key(Key),
    /// A key with modifiers.
    Chord(Key, Modifiers),
    Text(&'static str),
    /// The dictation service sends text.
    Hear(&'static str),
    /// Rows of the wheel.
    Wheel(f32),
    /// Press the button and hold it. A `Point` moves it.
    Hold(f32, f32),
    Release,
    /// Click the first visible control with a name.
    Press(&'static str),
    /// The same for one of several controls with this name.
    Choose(&'static str, &'static str),
    /// Let this time pass.
    Wait(f64),
    /// Move the pointer to such a control.
    Hover(&'static str, &'static str),
    /// Turn the wheel over the first control with a name until such a control is visible.
    Scroll(&'static str, &'static str, &'static str),
    /// Scroll up from the newest message until a row is visible.
    Reveal(&'static str),
    /// Drop files of the scene on the window.
    Drop(&'static [&'static str]),
    /// Type the folder of these files.
    Folder,
    Type(char),
    /// Shift and Enter.
    NewLine,
    /// The office changes.
    Change(fn(&Stage)),
    Resize(i32, i32),
    /// The player of a sound file is at this second.
    Play(f32),
}

/// The fixture data of one scene.
pub struct Stage {
    pub name: &'static str,
    pub floor: Arc<FakeFloor>,
    /// The floor with the room of the scene in version 2.
    pub room: FloorId,
    pub settings: Arc<FakeSettings>,
    pub size: (i32, i32),
    /// Days since the start of 1970.
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    /// In pixels of the reference picture.
    pub pointer: Option<(f32, f32)>,
    pub steps: Vec<Step>,
    pub toasts: Vec<(u32, String)>,
    /// The rest of the time of the popups. They stay long without it.
    pub toast_seconds: Vec<(u32, f32)>,
    /// The employees before the last frame, if they moved.
    pub before: Option<&'static [Stand]>,
    pub fired: Vec<(u32, &'static str, u8)>,
    /// All input is for a window, which has the same place in both layouts.
    pub is_window: bool,
    /// In place of the employees of the scene, if a theme differs.
    pub stands: Option<&'static [Stand]>,
    pub office: Arc<FakeOffice>,
    /// The folder of the user at the start of the app.
    pub start_folder: PathBuf,
    /// The project that does not open.
    pub opens: Option<PathBuf>,
    /// The app starts without a project.
    pub is_start: bool,
    /// The content of the presented files.
    pub files: Option<TempDir>,
}

impl Stage {
    pub fn new(name: &'static str) -> Self {
        let floor = FakeFloor::new(1, "/project");
        Self {
            name,
            office: FakeOffice::new(std::slice::from_ref(&floor)),
            floor,
            room: floor_id(FRONT_DESK),
            start_folder: PathBuf::from("/project"),
            opens: None,
            is_start: false,
            files: None,
            settings: FakeSettings::new(),
            size: (960, 512),
            day: 0,
            hour: 12,
            minute: 0,
            pointer: None,
            steps: Vec::new(),
            toasts: Vec::new(),
            toast_seconds: Vec::new(),
            before: None,
            fired: Vec::new(),
            is_window: false,
            stands: None,
        }
    }

    /// The floor with this number, in its own room.
    pub fn on_floor(&mut self, number: u32) {
        self.floor = FakeFloor::new(number, "/project");
        self.office = FakeOffice::new(std::slice::from_ref(&self.floor));
        self.room = floor_id(number);
    }

    /// The Unix time that the clock of the scene shows.
    pub const fn now(&self) -> i64 {
        ((self.day * 24 + self.hour) * 60 + self.minute) * 60
    }

    pub fn hire(&self, id: u32, name: &str, desk: u8) {
        self.floor
            .change(|view| view.agents.push(agent(id, name, desk)));
    }

    pub fn report(&self, id: u32, parent: u32) {
        self.floor
            .change_agent(id, |agent| agent.summary.parent = Some(agent_id(parent)));
        self.floor.change_agent(id, |agent| {
            agent.summary.reporting_to = Some(agent_id(parent))
        });
    }

    pub fn turn(&self, id: u32) {
        self.floor
            .change_agent(id, |agent| agent.summary.turn = TurnState::Active);
    }

    pub fn job(&self, id: u32, state: JobState, seconds: u64, argv: &[&str]) {
        self.floor.change_agent(id, |agent| {
            agent.summary.background_active = 1;
            agent.jobs.push(JobView {
                id: JobId::new(1).unwrap(),
                state,
                argv: argv.iter().map(|&word| word.into()).collect(),
                error: None,
                exit_code: None,
                started_at: Some(0),
                ended_at: None,
                duration_ms: Some(seconds),
                output_revision: 0,
            });
        });
    }

    pub fn away(&self, id: u32, reason: AwayReason, status: &str) {
        self.floor.change_agent(id, |agent| {
            agent.summary.away = Some(Away {
                reason,
                detail: None,
                until: None,
                substitute: None,
            });
            agent.summary.status = status.into();
            agent.summary.process = ProcessState::Failed;
        });
    }

    fn ask(&self, id: u32, text: &str, options: &[&str]) {
        let item = |text: &str| QuestionItem {
            text: text.into(),
            options: options.iter().map(|&option| option.into()).collect(),
            allow_multiple: true,
            allow_freeform: options.is_empty(),
        };
        self.floor.change_agent(id, |agent| {
            agent.summary.waiting = true;
            agent.question = Some(Question {
                id: QuestionId::new(1).unwrap(),
                items: vec![item(text), item(text)],
            });
        });
    }

    /// Open the window of a prop.
    pub fn open_prop(&mut self, (x, y): (f32, f32)) {
        self.is_window = true;
        self.steps.push(Step::Open(x, y));
    }

    /// Select a text with a drag.
    pub fn mark(&mut self, (x, y): (f32, f32), to: (f32, f32)) {
        let steps = [Step::Hold(x, y), Step::Point(to.0, to.1), Step::Release];
        self.steps.extend(steps);
    }

    /// Show a control below the visible part. The item can be empty.
    pub fn scroll(&mut self, over: &'static str, name: &'static str, item: &'static str) {
        self.steps.push(Step::Scroll(over, name, item));
    }

    pub fn open(&mut self, x: f32, y: f32) {
        self.pointer = Some((x, y));
        self.steps.push(Step::Click(x, y));
    }
}

/// One PNG file.
pub struct Scene {
    pub name: &'static str,
    /// Seconds since the start of the app. It selects the frames of the animations.
    pub elapsed: f64,
    pub build: fn(&mut Stage),
    pub stands: &'static [Stand],
    pub phases: Phases,
}

impl Scene {
    const fn phases(mut self, caret: f64, people: f64, props: f64) -> Self {
        self.phases = Phases {
            caret,
            people,
            props,
        };
        self
    }
}

pub const fn scene(
    name: &'static str,
    elapsed: f64,
    build: fn(&mut Stage),
    stands: &'static [Stand],
) -> Scene {
    Scene {
        name,
        elapsed,
        build,
        stands,
        phases: Phases {
            caret: 0.0,
            people: 0.0,
            props: 0.0,
        },
    }
}

const ADA_BOB: &[Stand] = &[lounge(1), lounge(2)];
const LEADS: &[Stand] = &[lounge(1), lounge(2), lounge(3), lounge(4)];
const MARK: &[Stand] = &[lounge(1), lounge(2), lounge(3)];
const TEAM: &[Stand] = &[lounge(1), lounge(2), lounge(3), lounge(4), lounge(5)];
const TREE: &[Stand] = &[
    lounge(1),
    lounge(2),
    lounge(3),
    lounge(4),
    lounge(5),
    lounge(6),
    lounge(7),
    lounge(8),
];

pub const SCENES: &[Scene] = &[
    scene("away-new", 0.5, away_new, NEW),
    scene(
        "away-sign-phosphor-green-night",
        0.0,
        away_sign_night,
        LEADS,
    ),
    scene("away-sign-retro-90s", 1.7, away_sign, LEADS),
    scene(
        "away-sign-warm-amber",
        1.0,
        away_sign_hover,
        &[at(3, Pose::Table(0)), at(4, Pose::Table(1))],
    ),
    scene("away-tooltip", 0.0, away_tooltip, &[lounge(1)]),
    scene(
        "bubble-markdown",
        1.35,
        bubble_markdown,
        &[seat(1), lounge(2), lounge(3), lounge(4), lounge(5)],
    )
    .phases(0.15, 0.0, 0.0),
    scene("bubble-memo", 0.0, bubble_memo, MARK),
    scene("bubble-memo-up", 2.5, bubble_memo_up, MARK),
    scene("bubble-phosphor-green", 1.7, bubble_job, CLEO_SEAT),
    scene(
        "bubble-question",
        0.65,
        bubble_question,
        &[
            walk(1, 362, 256, Left),
            lounge(2),
            lounge(3),
            lounge(4),
            walk(5, 676, 256, Right),
        ],
    ),
    scene(
        "bubble-question-recording",
        8.35,
        bubble_question_recording,
        &[seat(1)],
    ),
    scene("bubble-recording", 1.0, bubble_recording, &[lounge(1)]),
    scene("bubble-retro-90s", 3.7, bubble_job, CLEO_SEAT).phases(0.0, 1.3, 0.0),
    scene("bubble-steer", 1.5, bubble_steer, HELPER).phases(0.5, 0.0, 0.0),
    scene("bubble-stop", 3.0, bubble_stop, HELPER),
    scene("bubble-warm-amber", 1.5, bubble, CLEO_SEAT),
    scene("hover-boss", 0.0, hover_boss, &[lounge(1), lounge(2)]),
    scene("hover-clock-phosphor-green", 2.7, hover_clock, ADA_BOB),
    scene("hover-clock-retro-90s", 3.5, hover_clock, ADA_BOB),
    scene("hover-clock-warm-amber", 0.5, hover_clock, ADA_BOB),
    scene(
        "hover-desk-phosphor-green",
        1.5,
        hover_desk,
        &[
            walk(1, 514, 256, Right),
            lounge(2),
            walk(3, 375, 256, Right),
        ],
    ),
    scene(
        "hover-desk-retro-90s",
        1.9,
        hover_desk,
        &[
            walk(1, 556, 256, Right),
            lounge(2),
            walk(3, 418, 256, Right),
        ],
    ),
    scene(
        "hover-desk-warm-amber",
        1.5,
        hover_desk,
        &[
            walk(1, 471, 256, Right),
            lounge(2),
            walk(3, 358, 256, Right),
        ],
    ),
    scene(
        "hover-door-phosphor-green",
        2.4,
        hover_door,
        &[walk(1, 613, 256, Right), walk(2, 366, 288, Right)],
    ),
    scene(
        "hover-door-retro-90s",
        2.7,
        hover_door,
        &[walk(1, 121, 192, Right), at(2, Pose::Unpack)],
    ),
    scene(
        "hover-door-warm-amber",
        3.4,
        hover_door,
        &[at(1, Pose::Unpack), at(2, Pose::Unpack)],
    ),
    scene(
        "hover-free-desk-phosphor-green",
        3.0,
        hover_free_desk,
        ADA_BOB,
    ),
    scene("hover-free-desk-retro-90s", 3.7, hover_free_desk, ADA_BOB),
    scene("hover-free-desk-warm-amber", 0.7, hover_free_desk, ADA_BOB),
    scene("hover-rack-phosphor-green", 2.7, hover_rack, ADA_BOB),
    scene("hover-rack-retro-90s", 3.7, hover_rack_retro, ADA_BOB),
    scene("hover-rack-warm-amber", 0.7, hover_rack_warm, ADA_BOB),
    scene(
        "hover-table-phosphor-green",
        3.7,
        hover_table,
        &[rack(1), lounge(2)],
    ),
    scene(
        "hover-table-retro-90s",
        3.4,
        hover_table,
        &[walk(1, 546, 96, Right), walk(2, 655, 288, Right)],
    ),
    scene(
        "hover-table-warm-amber",
        2.75,
        hover_table,
        &[walk(1, 352, 96, Right), walk(2, 566, 288, Right)],
    ),
    scene(
        "hover-whiteboard-phosphor-green",
        1.0,
        hover_whiteboard,
        &[walk(1, 288, 157, Down), lounge(2), at(3, Pose::Board(1))],
    ),
    scene(
        "hover-whiteboard-retro-90s",
        1.0,
        hover_whiteboard,
        &[walk(1, 288, 192, Down), lounge(2), at(3, Pose::Board(1))],
    ),
    scene(
        "hover-whiteboard-warm-amber",
        1.15,
        hover_whiteboard,
        &[walk(1, 288, 132, Down), lounge(2), at(3, Pose::Board(1))],
    ),
    scene("large-room", 0.35, large_room, &[rest(1)]),
    scene("light-clock-tooltip", 0.0, light_clock, &[lounge(1)]),
    scene("light-fade", 0.35, light_fade, &[walk(1, 119, 256, Right)]),
    scene(
        "light-morning",
        0.25,
        light_morning,
        &[carry(1, 318, 128, Left)],
    ),
    scene(
        "room-badge-hourglass",
        0.35,
        room_hourglass,
        &[lounge(1), seat(2), seat(3), seat(4), seat(5)],
    ),
    scene("room-badge-speech", 1.7, room_speech, TEAM),
    scene(
        "room-coffee-break",
        0.35,
        room_coffee,
        &[
            seat(1),
            at(2, Pose::Table(0)),
            at(3, Pose::Table(1)),
            at(4, Pose::Table(2)),
            at(5, Pose::Table(3)),
        ],
    ),
    scene(
        "room-day-phosphor-green",
        1.15,
        ada_bob_cleo,
        &[
            at(1, Pose::Unpack),
            walk(2, 256, 251, Down),
            carry(3, 288, 320, Down),
        ],
    ),
    scene(
        "room-day-retro-90s",
        1.0,
        ada_bob_cleo,
        &[
            at(1, Pose::Unpack),
            walk(2, 256, 234, Down),
            carry(3, 288, 320, Down),
        ],
    ),
    scene(
        "room-day-warm-amber",
        0.0,
        ada_bob_cleo,
        &[
            at(1, Pose::Unpack),
            at(2, Pose::Unpack),
            carry(3, 288, 268, Down),
        ],
    ),
    scene("room-error-badge", 3.95, room_error, &[seat(1)]),
    scene("room-error-tooltip", 0.1, room_error_tooltip, &[rest(1)]),
    scene(
        "room-evening-phosphor-green",
        0.15,
        evening,
        &[
            walk(1, 160, 77, Up),
            walk(2, 424, 288, Right),
            walk(3, 298, 352, Right),
        ],
    ),
    scene(
        "room-evening-retro-90s",
        0.9,
        evening,
        &[
            walk(1, 172, 64, Right),
            walk(2, 433, 288, Right),
            walk(3, 320, 348, Up),
        ],
    ),
    scene(
        "room-evening-warm-amber",
        0.25,
        evening,
        &[
            walk(1, 160, 111, Up),
            walk(2, 392, 288, Right),
            walk(3, 290, 352, Right),
        ],
    ),
    scene("room-fired-box", 1.65, room_fired, FIRED_BOX).phases(0.35, 0.0, 0.0),
    scene("room-fired-packs", 1.5, room_fired, FIRED_PACKS),
    scene("room-hierarchy", 0.7, room_hierarchy, TREE),
    scene(
        "room-hired-box",
        1.9,
        room_hired_box,
        &[
            seat(1),
            lounge(2),
            lounge(3),
            lounge(4),
            lounge(5),
            carry(8, 595, 128, Right),
        ],
    ),
    scene(
        "room-night-phosphor-green",
        0.25,
        night,
        &[
            at(1, Pose::Board(0)),
            walk(2, 629, 288, Right),
            walk(3, 320, 169, Up),
        ],
    ),
    scene(
        "room-night-retro-90s",
        0.5,
        night,
        &[
            at(1, Pose::Board(0)),
            walk(2, 637, 288, Right),
            walk(3, 320, 143, Up),
        ],
    ),
    scene(
        "room-night-warm-amber",
        0.4,
        night,
        &[
            at(1, Pose::Board(0)),
            walk(2, 608, 288, Right),
            walk(3, 320, 169, Up),
        ],
    ),
    scene(
        "room-peer-visit",
        0.4,
        room_peer_visit,
        &[
            seat(1),
            Stand(2, Pose::Visits(1), 96, 192, Left),
            seat(3),
            seat(4),
            seat(5),
        ],
    ),
    scene(
        "room-question-phosphor-green",
        6.5,
        room_question_job,
        ADA_SEAT,
    )
    .phases(0.0, 0.0, 0.5),
    scene("room-question-retro-90s", 15.9, room_question_job, ADA_SEAT),
    scene("room-question-warm-amber", 0.1, room_question, ADA_SEAT),
    scene(
        "room-team",
        0.0,
        team,
        &[seat(1), seat(2), seat(3), seat(4), seat(5)],
    ),
    scene(
        "toast",
        1.7,
        toast,
        &[rest(1), lounge(2), lounge(3), lounge(4), lounge(5)],
    ),
    scene(
        "toast-crowd",
        0.5,
        toast_crowd,
        &[
            walk(1, 483, 256, Left),
            walk(2, 608, 235, Up),
            walk(3, 781, 256, Left),
            lounge(4),
            seat(5),
        ],
    ),
    scene(
        "toast-peer",
        2.6,
        toast_peer,
        &[
            Stand(1, Pose::Visits(2), 704, 288, Down),
            walk(2, 704, 320, Up),
            rest(3),
            lounge(4),
            rest(5),
        ],
    ),
];

/// Scenes for the parts that only version 2 has. They have no reference picture.
/// Its room is the most like the one of version 1.
const FRONT_DESK: u32 = 4;

pub const NEW_SCENES: &[Scene] = &[
    scene(
        "v2-bays",
        0.5,
        bays,
        &[
            at(1, Pose::Bay(1, 0)),
            at(2, Pose::Bay(2, 0)),
            at(3, Pose::Bay(2, 1)),
        ],
    ),
    scene(
        "v2-sleep",
        0.5,
        sleepers,
        &[at(1, Pose::Sofa), at(2, Pose::Sofa), lounge(3)],
    ),
];

const CLEO_SEAT: &[Stand] = &[seat(1), lounge(2), rest(3)];
const ADA_SEAT: &[Stand] = &[seat(1), lounge(2), lounge(3)];
const HELPER: &[Stand] = &[lounge(1), seat(2)];
const NEW: &[Stand] = &[
    lounge(1),
    lounge(3),
    lounge(4),
    lounge(5),
    lounge(7),
    lounge(8),
];
const FIRED_BOX: &[Stand] = &[
    lounge(1),
    Stand(2, Pose::Leaves, 332, 64, Right),
    lounge(3),
    lounge(4),
    lounge(5),
    lounge(6),
    lounge(7),
    lounge(8),
];
const FIRED_PACKS: &[Stand] = &[
    lounge(1),
    at(2, Pose::Packs),
    lounge(3),
    lounge(4),
    lounge(5),
    lounge(6),
    lounge(7),
    lounge(8),
];

const CLOCK: (f32, f32) = (432.0, 16.0);
const BOSS: (f32, f32) = (720.0, 272.0);

fn ada(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
}

fn ada_bob(stage: &mut Stage) {
    ada(stage);
    stage.hire(2, "Bob", 2);
}

fn ada_bob_cleo(stage: &mut Stage) {
    ada_bob(stage);
    stage.hire(3, "Cleo", 6);
    stage.report(3, 1);
}

fn team(stage: &mut Stage) {
    let harnesses = [
        Harness::Pi,
        Harness::Claude,
        Harness::Agy,
        Harness::Codex,
        Harness::Copilot,
    ];
    for (id, harness) in (1..).zip(harnesses) {
        let name = ["pi", "claude", "agy", "codex", "copilot"][id as usize - 1];
        stage.hire(id, name, id as u8);
        stage.floor.change_agent(id, |agent| {
            agent.summary.config =
                AgentConfig::new(harness, TEST_MODEL, harness.levels()[0]).unwrap()
        });
    }
}

fn tree(stage: &mut Stage) {
    let names = [
        "Boss",
        "One",
        "Two",
        "Three",
        "Four",
        "First free",
        "Child",
        "Chosen",
    ];
    for (id, name) in (1..).zip(names) {
        stage.hire(id, name, id as u8);
        if id > 1 {
            stage.report(id, 1);
        }
    }
    // Chosen has a selected face.
    let face = Avatar::new(5).unwrap();
    stage
        .floor
        .change_agent(8, |agent| agent.summary.avatar = face);
}

fn cancelled_boss(stage: &mut Stage) {
    stage.floor.set_transcript(
        1,
        &[
            user("Wait for cancellation"),
            assistant("Partial answer [Turn cancelled]"),
        ],
    );
    stage.open(BOSS.0, BOSS.1);
}

fn away_new(stage: &mut Stage) {
    tree(stage);
    stage
        .floor
        .change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(2)));
    stage.away(6, AwayReason::Exited, "CLI exited");
    stage
        .toasts
        .push((6, "First free is away: CLI exited.".into()));
    cancelled_boss(stage);
}

pub fn leads(stage: &mut Stage) {
    for (id, name) in (1..).zip(["Lead", "Second lead", "Member", "Other member"]) {
        stage.hire(id, name, id as u8);
    }
    stage.away(1, AwayReason::Exited, "CLI exited");
    stage.away(2, AwayReason::Exited, "CLI exited");
}

fn away_sign(stage: &mut Stage) {
    leads(stage);
}

fn away_sign_night(stage: &mut Stage) {
    leads(stage);
    (stage.hour, stage.minute) = (23, 30);
}

fn away_sign_hover(stage: &mut Stage) {
    leads(stage);
    stage.pointer = Some(CLOCK);
    let text = "pi turn 2: Office check-in replies for the temporary leads of the office";
    stage.toasts = vec![(3, text.into()), (4, text.into())];
}

fn away_tooltip(stage: &mut Stage) {
    stage.hire(1, "Sleeper", 1);
    stage.hire(2, "Broken", 2);
    stage.away(
        2,
        AwayReason::StartFailed,
        "Saved provider session ID is missing or invalid",
    );
    stage
        .toasts
        .push((2, "Broken is away: harness could not start.".into()));
    stage.pointer = Some((240.0, 180.0));
}

/// The conversation of the test that made the reference pictures.
fn long_talk(stage: &mut Stage, count: usize) {
    let mut records = vec![user("Hello office"), assistant("pi turn 1: Hello office")];
    let items = "- item\n".repeat(8);
    for line in 0..count {
        let text = format!("Line {line}\n\n{items}");
        records.push(user(&text));
        records.push(assistant(&format!("pi turn {}: {text}", line + 4)));
    }
    stage.floor.set_transcript(1, &records);
}

fn bubble_markdown(stage: &mut Stage) {
    team(stage);
    long_talk(stage, 3);
    stage.open(80.0, 198.0);
    stage.steps.push(Step::Point(480.0, 250.0));
}

fn mark(stage: &mut Stage) {
    for (id, name) in (1..).zip(["Mark", "Emma", "Zoe"]) {
        stage.hire(id, name, id as u8);
        if id > 1 {
            stage.report(id, 1);
        }
    }
    stage.job(1, JobState::Running, 1000, &["sleep", "60"]);
    stage.open(BOSS.0, BOSS.1);
}

pub const MEMO: &str = "To-do #1 is **done**.\n\n- No files changed.\n- `make test` passed.";

fn bubble_memo(stage: &mut Stage) {
    mark(stage);
    let text = format!("pi turn 2: Clanker message #1 from agent #2\nSender name: Emma\n\n{MEMO}");
    let memo = json!({
        "type": "peer_in", "message": 1, "sender": "Emma", "recipient": "Mark", "text": MEMO,
        "state": "done",
    });
    let records = [
        user("Use every tool"),
        assistant("pi turn 1: Use every tool"),
        memo,
        assistant(&text),
    ];
    stage.floor.set_transcript(1, &records);
}

fn bubble_memo_up(stage: &mut Stage) {
    bubble_memo(stage);
    stage.steps.push(Step::Key(Key::KEY_PAGE_UP));
}

fn bubble(stage: &mut Stage) {
    ada_bob_cleo(stage);
    stage
        .floor
        .change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(9)));
    stage.floor.set_transcript(
        3,
        &[
            assistant("Started to-do #4"),
            assistant(
                "pi turn 2: Clanker background job #1 exited (exit code 1). Use background_output to \
                 read its output.",
            ),
            user("Hello from the lounge"),
            assistant("pi turn 3: Hello from the lounge"),
        ],
    );
    stage.open(240.0, 358.0);
}

/// The job of an earlier test still runs.
fn bubble_job(stage: &mut Stage) {
    bubble(stage);
    stage.job(1, JobState::Running, 1000, &["sleep", "60"]);
}

fn bubble_question(stage: &mut Stage) {
    team(stage);
    stage.floor.set_transcript(
        1,
        &[
            user("Hello office"),
            assistant("pi turn 1: Hello office"),
            user("Wait for cancellation"),
            assistant("Partial answer"),
        ],
    );
    let question = format!("Which wall? {}End.", "A long question scrolls. ".repeat(60));
    let south = format!("South {}", "with a long reason ".repeat(20));
    stage.ask(1, &question, &["North", &south]);
    stage.open(372.0, 272.0);
    stage.steps.push(Step::Point(400.0, 60.0));
}

fn bubble_question_recording(stage: &mut Stage) {
    ada(stage);
    stage.floor.set_transcript(
        1,
        &[
            user("Hello office"),
            assistant("pi turn 1: Hello office"),
            user("send this now"),
            assistant("pi turn 1: send this now"),
            user("Wait for cancellation"),
            assistant("Partial answer"),
        ],
    );
    stage.ask(1, "Which color?", &[]);
    stage.open(80.0, 198.0);
    stage.steps.push(Step::Click(369.0, 432.0));
    stage.steps.push(Step::Hear("dark blue"));
}

fn bubble_recording(stage: &mut Stage) {
    ada(stage);
    stage.open(BOSS.0, BOSS.1);
    stage.steps.push(Step::Text("Typed "));
    stage.steps.push(Step::Click(847.0, 195.0));
    stage.steps.push(Step::Hear("hello world"));
}

fn helper(stage: &mut Stage) {
    stage.hire(1, "Boss", 1);
    stage.hire(2, "Helper", 2);
    stage.report(2, 1);
}

fn bubble_stop(stage: &mut Stage) {
    helper(stage);
    stage.turn(2);
    stage.job(1, JobState::Running, 1000, &["sleep", "60"]);
    stage.floor.set_transcript(
        2,
        &[user("Wait for cancellation"), assistant("Partial answer")],
    );
    stage.open(240.0, 198.0);
}

fn bubble_steer(stage: &mut Stage) {
    bubble_stop(stage);
    stage.steps.push(Step::Text("Go left"));
}

fn hover_boss(stage: &mut Stage) {
    helper(stage);
    stage.pointer = Some(BOSS);
}

const COUNTER: &str = "import time\nfor i in range(100): time.sleep(1)";

fn hover_for(stage: &mut Stage, milliseconds: u64) {
    ada_bob(stage);
    let command = ["python3", "-c", COUNTER];
    stage.job(1, JobState::Running, milliseconds, &command);
}

fn hover(stage: &mut Stage) {
    hover_for(stage, 4800);
}

fn hover_clock(stage: &mut Stage) {
    hover(stage);
    stage.pointer = Some(CLOCK);
}

fn work(stage: &mut Stage) {
    use TodoStatus::{Blocked, Cancelled, Completed, InProgress};
    ada_bob_cleo(stage);
    let list = todos(&[
        (1, "Release version 2", InProgress, None, Some(1)),
        (2, "Draw the interface", InProgress, Some(1), Some(2)),
        (3, "Draw the room", Completed, Some(2), None),
        (4, "Draw the clock", InProgress, Some(2), Some(3)),
        (5, "Write the documents", Blocked, Some(1), None),
        (6, "Publish the release", Cancelled, Some(1), None),
    ]);
    stage.floor.change(|view| view.todos = Arc::new(list));
}

fn hover_desk(stage: &mut Stage) {
    work(stage);
    stage.pointer = Some((80.0, 180.0));
}

fn hover_whiteboard(stage: &mut Stage) {
    work(stage);
    stage.pointer = Some((320.0, 32.0));
}

fn hover_door(stage: &mut Stage) {
    hover(stage);
    stage.pointer = Some((512.0, 32.0));
}

fn hover_free_desk(stage: &mut Stage) {
    hover(stage);
    stage.pointer = Some((560.0, 180.0));
}

fn hover_rack_for(stage: &mut Stage, milliseconds: u64) {
    hover_for(stage, milliseconds);
    stage.pointer = Some((896.0, 80.0));
}

fn hover_rack(stage: &mut Stage) {
    hover_rack_for(stage, 4800);
}

fn hover_rack_retro(stage: &mut Stage) {
    hover_rack_for(stage, 4000);
}

fn hover_rack_warm(stage: &mut Stage) {
    hover_rack_for(stage, 4100);
}

fn hover_table(stage: &mut Stage) {
    hover(stage);
    stage.pointer = Some((832.0, 336.0));
}

fn large_room(stage: &mut Stage) {
    ada(stage);
    stage.size = (1920, 1052);
}

fn light_clock(stage: &mut Stage) {
    ada(stage);
    (stage.hour, stage.minute) = (6, 30);
    stage.pointer = Some(CLOCK);
}

fn light_fade(stage: &mut Stage) {
    ada(stage);
    (stage.hour, stage.minute) = (17, 45);
}

fn light_morning(stage: &mut Stage) {
    ada(stage);
    (stage.hour, stage.minute) = (8, 0);
}

fn evening(stage: &mut Stage) {
    ada_bob_cleo(stage);
    (stage.hour, stage.minute) = (18, 30);
}

fn night(stage: &mut Stage) {
    ada_bob_cleo(stage);
    (stage.hour, stage.minute) = (23, 30);
}

fn room_hourglass(stage: &mut Stage) {
    team(stage);
    stage.job(1, JobState::Running, 1000, &["sleep", "60"]);
    for id in 2..=5 {
        stage.turn(id);
    }
}

fn room_speech(stage: &mut Stage) {
    team(stage);
    stage.turn(1);
    stage.toasts.push((4, "Codex turn 1".into()));
}

fn room_coffee(stage: &mut Stage) {
    team(stage);
    stage.turn(1);
}

fn room_error(stage: &mut Stage) {
    ada(stage);
    stage.floor.change_agent(1, |agent| {
        agent.summary.process = ProcessState::Failed;
        agent.summary.status = "Test provider error".into();
    });
}

fn room_error_tooltip(stage: &mut Stage) {
    room_error(stage);
    stage.pointer = Some((80.0, 198.0));
}

fn room_fired(stage: &mut Stage) {
    tree(stage);
    stage
        .floor
        .change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(2)));
    cancelled_boss(stage);
    stage.fired.push((2, "One", 2));
}

fn room_hierarchy(stage: &mut Stage) {
    tree(stage);
    stage.pointer = Some(BOSS);
}

fn room_hired_box(stage: &mut Stage) {
    tree(stage);
    stage
        .floor
        .change_agent(8, |agent| agent.summary.avatar = Avatar::new(3).unwrap());
    stage.floor.change(|view| {
        view.agents
            .retain(|agent| ![6, 7].contains(&agent.summary.id.get()))
    });
    stage.turn(1);
}

fn room_question(stage: &mut Stage) {
    ada_bob_cleo(stage);
    stage.ask(1, "Which color?", &[]);
}

/// The agent still has the job of an earlier test.
fn room_question_job(stage: &mut Stage) {
    room_question(stage);
    stage.job(1, JobState::Running, 1000, &["sleep", "60"]);
}

fn room_peer_visit(stage: &mut Stage) {
    team(stage);
    for id in 3..=5 {
        stage.turn(id);
    }
    stage.toasts = vec![
        (
            1,
            "pi turn 2: Clanker background job #1 exited (exit code 0). Use background_output"
                .into(),
        ),
        (2, "-> pi: Report".into()),
    ];
}

fn toast(stage: &mut Stage) {
    team(stage);
    stage.toasts.push((1, "pi turn 1: Clean the to-dos".into()));
    // The pointer holds the popup, so the popup stays when the employee goes to the desk.
    const BEFORE: &[Stand] = &[
        walk(1, 667, 256, Right),
        lounge(2),
        lounge(3),
        lounge(4),
        lounge(5),
    ];
    stage.before = Some(BEFORE);
    stage.pointer = Some((700.0, 210.0));
}

fn toast_crowd(stage: &mut Stage) {
    team(stage);
    let text = "Say something at the same time as all the others, please";
    stage.toasts = vec![
        (1, format!("pi turn 10: {text}")),
        (2, format!("claude turn 4: {text}")),
        (3, format!("agy turn 3: {text}")),
        (4, "Codex turn 4".into()),
        (5, format!("copilot turn 7: {text}")),
    ];
}

fn toast_peer(stage: &mut Stage) {
    team(stage);
    let text = "-> claude: Please verify the build, the tests, and the documents";
    stage.toasts.push((1, text.into()));
    const BEFORE: &[Stand] = &[
        walk(1, 704, 261, Down),
        walk(2, 704, 320, Up),
        seat(3),
        lounge(4),
        seat(5),
    ];
    stage.before = Some(BEFORE);
    stage.pointer = Some((720.0, 210.0));
}

fn bays(stage: &mut Stage) {
    ada_bob_cleo(stage);
    let sprites = [
        Sprite::Skin(Skin::Terminal),
        Sprite::Skin(Skin::Radar),
        Sprite::Skin(Skin::Cabinet),
        Sprite::Picture("assets/office/coffee_table.png".into()),
        Sprite::Skin(Skin::Terminal),
        Sprite::Skin(Skin::Radar),
    ];
    let machines = Bay::all()
        .zip(sprites)
        .map(|(bay, sprite)| machine(bay, sprite))
        .collect();
    stage.floor.change(|view| {
        view.machines = Arc::new(MachinesView {
            machines,
            problem: None,
        });
    });
}

fn sleepers(stage: &mut Stage) {
    ada_bob_cleo(stage);
    for id in 1..=2 {
        stage
            .floor
            .change_agent(id, |agent| agent.summary.process = ProcessState::Sleeping);
    }
}
