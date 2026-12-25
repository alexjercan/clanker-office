//! The scenes of the coffee table.

use office_app::input::Key;
use office_core::machine::Facing::{Down, Left, Right};

use crate::common::{assistant, user};
use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, Step, at, leads, lounge, scene, walk};

const TABLE: (f32, f32) = (832.0, 336.0);
const TAB: &str = "Tab";
const RETRO: &str = "Team Retro";
const ALL_HANDS: &str = "All-Hands";
const PI: u32 = 1;
const CLAUDE: u32 = 2;
const AGY: u32 = 3;
const CODEX: u32 = 4;
const COPILOT: u32 = 5;
/// The start of the question, as far as a popup shows it.
const RETRO_PROMPT: &str =
    "Quick friendly team retro at the coffee table: what went well, what blocker";
const COMBINE_PROMPT: &str =
    "You combine the notes of the team retro. Merge duplicates, keep only what is";
const NAMES: [&str; 5] = ["pi", "claude", "agy", "codex", "copilot"];
/// The meetings read the answers after this time.
const REFRESH: f64 = 1.0;

/// The answers of the fake CLIs of the C tests.
fn answer(name: &str, turn: usize, prompt: &str) -> Option<String> {
    Some(match name {
        "codex" => format!("Codex turn {turn}"),
        "agy" => {
            format!("agy turn {turn}: {prompt}\n[AGY requested permission; chat did not grant it.]")
        }
        _ => format!("{name} turn {turn}: {prompt}"),
    })
}

/// This agent still works.
fn answer_without_agy(name: &str, turn: usize, prompt: &str) -> Option<String> {
    answer(name, turn, prompt).filter(|_| name != "agy")
}

impl Stage {
    fn open_table(&mut self) {
        self.before = Some(HIDDEN);
        self.open_prop(TABLE);
    }

    fn wait(&mut self) {
        self.steps.push(Step::Wait(REFRESH));
        self.steps.push(Step::Wait(REFRESH));
    }

    fn say(&mut self, text: &'static str) {
        self.steps.push(Step::Text(text));
        self.key(Key::KEY_ENTER);
        self.wait();
    }

    fn move_away(&mut self) {
        self.steps.push(Step::Point(5.0, 5.0));
    }
}

fn team(stage: &mut Stage) {
    for (id, name) in (1..).zip(NAMES) {
        stage.hire(id, name, id as u8);
        if id != PI {
            stage.report(id, PI);
        }
    }
    stage.floor.set_answers(answer);
}

fn open_team(stage: &mut Stage) {
    team(stage);
    stage.open_table();
}

fn start_retro(stage: &mut Stage) {
    stage.open_table();
    stage.choose(TAB, RETRO);
    stage.press("Start Retro");
    stage.wait();
}

/// The popup of the last answer of these agents.
fn speak(stage: &mut Stage, agents: &[u32], turn: usize, prompt: &str) {
    for id in agents {
        let text = answer(NAMES[*id as usize - 1], turn, prompt).expect("each agent answers");
        stage.toast(*id, &text);
    }
}

fn combine(stage: &mut Stage) {
    team(stage);
    start_retro(stage);
}

fn takeaways(stage: &mut Stage) {
    combine(stage);
    speak(stage, &[AGY], 1, RETRO_PROMPT);
    speak(stage, &[PI], 2, COMBINE_PROMPT);
    stage.stands = Some(stage.by_theme([CODEX_LEAVES, MEETING, MEETING]));
}

fn retro_running(stage: &mut Stage) {
    team(stage);
    stage.floor.set_answers(answer_without_agy);
    start_retro(stage);
    stage.move_away();
    if stage.by_theme([false, true, false]) {
        speak(stage, &[PI, CLAUDE, CODEX, COPILOT], 1, RETRO_PROMPT);
        stage.toast_seconds = vec![(PI, 0.3), (CLAUDE, 0.3), (CODEX, 0.1), (COPILOT, 0.1)];
    }
}

fn retro_reply(stage: &mut Stage) {
    combine(stage);
    stage.say("Apply them to AGENTS.md");
    stage.move_away();
}

fn missed(stage: &mut Stage) {
    team(stage);
    for id in PI..=COPILOT {
        stage.floor.add_record(id, user("Retro"));
        stage.floor.add_record(id, assistant("Answer"));
    }
    stage.question(PI, &[("Which color?", &[], true)]);
    stage.open_table();
    stage.choose(TAB, ALL_HANDS);
    stage.say("Release is on Friday");
}

fn missed_now(stage: &mut Stage) {
    missed(stage);
    // The popup of agy is over already in two of the pictures.
    if stage.by_theme([true, false, false]) {
        speak(stage, &[AGY], 2, "Release is on Friday");
    }
    speak(stage, &[CLAUDE, CODEX, COPILOT], 2, "Release is on Friday");
}

fn thanks(stage: &mut Stage) {
    missed(stage);
    stage.steps.push(Step::Change(|stage| {
        stage.floor.change_agent(PI, |agent| {
            agent.summary.waiting = false;
            agent.question = None;
        });
    }));
    stage.say("Thanks");
}

fn recording(stage: &mut Stage) {
    thanks(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("hello world"));
    stage.stands = Some(stage.by_theme([LOUNGE, STROLL, AGY_GOES_DOWN]));
}

fn all_hands(stage: &mut Stage) {
    thanks(stage);
    stage.say("hello world again");
    stage.say("send this now");
}

fn team_away(stage: &mut Stage) {
    leads(stage);
    (stage.hour, stage.minute) = (23, 30);
    for id in [3, 4] {
        stage
            .floor
            .change_agent(id, |agent| agent.summary.acting_lead = true);
    }
    stage.open_table();
    stage.before = None;
}

fn empty(stage: &mut Stage) {
    stage.open_table();
    stage.before = None;
}

const fn hidden(id: u32) -> Stand {
    walk(id, 384 + 32 * id as i32, 256, Right)
}

const HIDDEN: &[Stand] = &[
    hidden(PI),
    hidden(CLAUDE),
    hidden(AGY),
    hidden(CODEX),
    hidden(COPILOT),
];
const LOUNGE: &[Stand] = &[
    lounge(PI),
    lounge(CLAUDE),
    lounge(AGY),
    lounge(CODEX),
    lounge(COPILOT),
];
const CODEX_LEAVES: &[Stand] = &[
    at(PI, Pose::Table(0)),
    hidden(CLAUDE),
    at(AGY, Pose::Table(2)),
    walk(CODEX, 875, 394, Down),
    hidden(COPILOT),
];
const STROLL: &[Stand] = &[
    lounge(PI),
    lounge(CLAUDE),
    walk(AGY, 851, 288, Right),
    walk(CODEX, 852, 384, Left),
    lounge(COPILOT),
];
const AGY_GOES_DOWN: &[Stand] = &[
    lounge(PI),
    lounge(CLAUDE),
    walk(AGY, 896, 304, Down),
    lounge(CODEX),
    lounge(COPILOT),
];
const MEETING: &[Stand] = &[
    at(PI, Pose::Table(0)),
    at(CLAUDE, Pose::Table(1)),
    at(AGY, Pose::Table(2)),
    at(CODEX, Pose::Table(3)),
    at(COPILOT, Pose::Table(4)),
];

pub const COFFEE_SCENES: &[Scene] = themes! {
    "coffee-all-hands", all_hands, LOUNGE;
    "coffee-all-hands-missed", missed_now, MEETING;
    "coffee-empty", empty, &[];
    "coffee-recording", recording, LOUNGE;
    "coffee-retro-reply", retro_reply, LOUNGE;
    "coffee-retro-running", retro_running, MEETING;
    "coffee-takeaways", takeaways, MEETING;
    "coffee-team", open_team, LOUNGE;
    "coffee-team-away", team_away, &[lounge(3), lounge(4)];
};
