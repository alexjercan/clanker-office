//! The scenes of the server rack.

use office_app::input::Key;
use office_core::ids::JobId;
use office_core::job::{JobState, JobView};
use office_core::machine::Facing::{Down, Right, Up};

use crate::computer::themes;
use crate::scenes::{Pose, Scene, Stage, Stand, at, rack, scene, walk};

const RACK: (f32, f32) = (880.0, 80.0);
const ADA: u32 = 1;
const BOB: u32 = 2;
const CLEO: u32 = 3;
const PYTHON: &str = "/nix/store/phzh0ymkfypfmmcgcdmj6rhd73iypiax-python3-3.14.10/bin/python3";

/// The parts of a job that differ.
pub struct Job<'a> {
    pub id: u32,
    pub state: JobState,
    /// Minutes after 12 o'clock.
    pub at: i64,
    pub ms: u64,
    pub exit_code: Option<i32>,
    pub argv: &'a [&'a str],
}

impl Stage {
    pub fn work(&self, agent: u32, job: &Job) {
        let at = Some(self.now() - (self.minute - job.at) * 60);
        let is_active = job.state.is_active();
        self.floor.change_agent(agent, |agent| {
            agent.summary.background_active += u32::from(is_active);
            agent.jobs.push(JobView {
                id: JobId::new(job.id).unwrap(),
                state: job.state,
                argv: job.argv.iter().map(|&word| word.into()).collect(),
                error: None,
                exit_code: job.exit_code,
                started_at: at,
                ended_at: at.filter(|_| !is_active),
                duration_ms: Some(job.ms),
                output_revision: 0,
            });
        });
    }

    fn open_rack(&mut self) {
        // No employee can be between the pointer and the rack.
        self.before = Some(HIDDEN);
        self.open_prop(RACK);
    }

    pub fn toast(&mut self, agent: u32, text: &str) {
        self.toasts.push((agent, text.into()));
    }
}

fn team(stage: &Stage) {
    stage.hire(ADA, "Ada", 1);
    stage.hire(BOB, "Bob", 2);
    stage.hire(CLEO, "Cleo", 3);
}

/// A build with this number of lines.
fn build(stage: &mut Stage, minute: i64, ms: u64, end: u32) {
    team(stage);
    stage.date([minute + i64::from(ms > 60_000); 3]);
    let script = format!(
        "import time\nfor i in range(1, {end}): print(f'[{{i:3}}/420] CC build/module_{{i}}.o', \
         flush=True)\ntime.sleep(600)"
    );
    let job = Job {
        id: 1,
        state: JobState::Running,
        at: minute,
        ms,
        exit_code: None,
        argv: &["python3", "-c", &script],
    };
    stage.work(ADA, &job);
    let lines: String = (1..end)
        .map(|i| format!("[{i:3}/420] CC build/module_{i}.o\n"))
        .collect();
    stage.floor.set_output(ADA, 1, &lines, false);
}

fn jobs(stage: &mut Stage) {
    build(stage, 10, 2800, 60);
    let job = Job {
        id: 1,
        state: JobState::Exited,
        at: 10,
        ms: 0,
        exit_code: Some(1),
        argv: &["false"],
    };
    stage.work(CLEO, &job);
    stage.open_rack();
}

fn minutes(stage: &mut Stage) {
    build(stage, 18, 63_000, 90);
    stage.open_rack();
}

fn empty(stage: &mut Stage) {
    stage.open_rack();
    stage.before = None;
}

fn ended(stage: &mut Stage) {
    team(stage);
    let times = [6, 25, 19];
    stage.date(times);
    let minute = stage.by_theme(times);
    let job = Job {
        id: 4,
        state: JobState::Running,
        at: minute,
        ms: stage.by_theme([1900, 2000, 2200]),
        exit_code: None,
        argv: &[PYTHON, "-c", "import time"],
    };
    stage.work(ADA, &job);
    let job = Job {
        id: 3,
        state: JobState::Exited,
        at: minute,
        ms: stage.by_theme([0, 100, 100]),
        exit_code: Some(3),
        argv: &[PYTHON, "-c", "print('bob was here'); raise SystemExit(3)"],
    };
    stage.work(BOB, &job);
    stage.floor.set_output(BOB, 3, "bob was here\n", false);
    stage.open_rack();
    stage.key(Key::KEY_DOWN);
    if stage.by_theme([false, false, true]) {
        stage.turn(BOB);
    }
    if stage.by_theme([false, true, true]) {
        stage.toast(
            ADA,
            "pi turn 4: Clanker background job #2 cancelled. Use background_output",
        );
    }
    if stage.by_theme([true, false, false]) {
        stage.toast_seconds = vec![(ADA, 0.205), (BOB, 0.205)];
    }
    stage.toast(
        BOB,
        "pi turn 4: Clanker background job #3 exited (exit code 3). Use background_output",
    );
    stage.stands = Some(stage.by_theme([
        const { &[HIDDEN_ADA, walk(2, 736, 320, Right), HIDDEN_CLEO] },
        const {
            &[
                walk(1, 795, 256, Right),
                walk(2, 738, 192, Right),
                HIDDEN_CLEO,
            ]
        },
        const { &[at(1, Pose::Rack(1)), rack(2), HIDDEN_CLEO] },
    ]));
}

fn order(stage: &mut Stage) {
    team(stage);
    let times = [6, 25, 19];
    stage.date(times);
    let minute = stage.by_theme(times);
    let first = stage.by_theme([5, 25, 19]);
    type Started = (u32, u32, JobState, i64, u64, &'static [&'static str]);
    let jobs: [Started; 4] = [
        (ADA, 1, JobState::Exited, first, 0, &["true", "1"]),
        (BOB, 2, JobState::Exited, minute, 0, &["true", "2"]),
        (BOB, 1, JobState::Running, minute, 2300, &["sleep", "301"]),
        (ADA, 2, JobState::Running, minute, 1300, &["sleep", "302"]),
    ];
    for (agent, id, state, at, ms, argv) in jobs {
        let job = Job {
            id,
            state,
            at,
            ms,
            exit_code: (!state.is_active()).then_some(0),
            argv,
        };
        stage.work(agent, &job);
    }
    let seconds = [(ADA, 0, 0), (BOB, 1, 2), (BOB, 0, 1), (ADA, 1, 3)];
    for (agent, index, second) in seconds {
        stage.floor.change_agent(agent, |agent| {
            let at = &mut agent.jobs[index].started_at;
            *at = at.map(|at| at + second);
        });
    }
    stage.open_rack();
    for _ in 0..3 {
        stage.key(Key::KEY_DOWN);
    }
    let ended = "pi turn 2: Clanker background job #2 exited (exit code 0). Use background_output";
    if stage.by_theme([true, true, false]) {
        stage.toast(BOB, ended);
    }
    if stage.by_theme([false, false, true]) {
        stage.turn(BOB);
    }
    stage.stands = Some(stage.by_theme([
        const { &[HIDDEN_ADA, walk(2, 864, 106, Up), HIDDEN_CLEO] },
        const { &[walk(1, 864, 198, Down), at(2, Pose::Rack(1)), HIDDEN_CLEO] },
        const { &[HIDDEN_ADA, rack(2), HIDDEN_CLEO] },
    ]));
}

fn two_jobs(stage: &mut Stage, ms: [u64; 3]) {
    team(stage);
    stage.date([6; 3]);
    let job = Job {
        id: 4,
        state: JobState::Running,
        at: 6,
        ms: stage.by_theme(ms),
        exit_code: None,
        argv: &["sleep", "300"],
    };
    stage.work(ADA, &job);
    let job = Job {
        id: 4,
        state: JobState::Exited,
        at: 6,
        ms: 0,
        exit_code: Some(0),
        argv: &["true"],
    };
    stage.work(BOB, &job);
    stage.open_rack();
    stage.stands = stage.by_theme([
        None,
        None,
        Some(const { &[rack(1), HIDDEN_BOB, HIDDEN_CLEO] }),
    ]);
}

fn stop_hover(stage: &mut Stage) {
    two_jobs(stage, [10_700, 2800, 6800]);
    stage.hover("Stop", "sleep 300");
}

fn delete_hover(stage: &mut Stage) {
    two_jobs(stage, [11_500, 3600, 7600]);
    stage.hover("\u{d7} Delete", "true");
}

const HIDDEN_ADA: Stand = walk(1, 544, 256, Right);
const HIDDEN_BOB: Stand = walk(2, 576, 256, Right);
const HIDDEN_CLEO: Stand = walk(3, 608, 256, Right);
const HIDDEN: &[Stand] = &[HIDDEN_ADA, HIDDEN_BOB, HIDDEN_CLEO];

pub const RACK_SCENES: &[Scene] = themes! {
    "rack", jobs, HIDDEN;
    "rack-delete-hover", delete_hover, HIDDEN;
    "rack-empty", empty, &[];
    "rack-ended", ended, HIDDEN;
    "rack-minutes", minutes, HIDDEN;
    "rack-order", order, HIDDEN;
    "rack-stop-hover", stop_hover, HIDDEN;
};
