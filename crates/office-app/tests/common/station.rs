//! The commands, the load of the computer and the Git repository of the approved pictures.

use office_core::ids::JobId;
use office_core::job::{JobOutput, JobState, JobView};
use office_core::rack::{CommandForm, CommandResult, JobKey, JobLoad, JobProfile};
use office_core::repository::{
    CheckRun, CheckState, Commit, CommitRef, GitHub, GitHubOverview, Head, History, PullRequest,
    PushPlan, RefKind, Release, RemoteBranch, Upstream,
};
use office_core::todo::TodoPriority;
use office_core::utilization::{DiskUsage, ProcessOwner, ProcessUsage, Usage, UtilizationView};
use office_core::work::{ChangeKind, FileChange, LineCount};

use super::{FakeFloor, agent_id};

const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;
const GIB: f64 = (1u64 << 30) as f64;

pub const GAME: &str = "   Compiling nova-game v0.8.0
    Finished dev profile in 14.2s
     Running target/debug/nova
INFO  window: 1920x1080
INFO  gpu: GeForce RTX 3060 Ti
INFO  assets: loaded
INFO  scene: asteroid field
INFO  audio: ready
INFO  scene: docking";
const TESTS: &str = "   Compiling office-app v2.0.0
    Finished test profile in 41.8s
     Running tests/window.rs
test window::rack_opens ... ok
test window::rack_stops_a_job ... ok
test window::mail_filter ... ok
test window::printer_zoom ... ok
test window::whiteboard_tags ... ok
test window::back_button ... ok";
const BUILD: &str = "   Compiling office-engine v2.0.0
   Compiling office-app v2.0.0
error[E0425]: cannot find value 'job' in this scope
  --> src/ui/rack.rs:84:17
error: could not compile office-app";

pub fn command(name: &str, description: &str, line: &str, load: JobLoad) -> CommandForm {
    CommandForm {
        name: name.into(),
        description: description.into(),
        line: line.into(),
        cwd: ".".into(),
        profile: JobProfile {
            load,
            ..JobProfile::default()
        },
        timeout_seconds: Some(1800),
        singleton: true,
    }
}

pub fn job(id: u32, state: JobState, start: i64, seconds: i64, line: &str) -> JobView {
    let waits = matches!(state, JobState::Queued | JobState::Starting);
    let ms = seconds.unsigned_abs() * 1000;
    JobView {
        id: JobId::new(id).unwrap(),
        state,
        argv: line.split(' ').map(Into::into).collect(),
        error: None,
        exit_code: (state == JobState::Exited).then_some(0),
        started_at: (!waits).then_some(start),
        ended_at: (!state.is_active()).then_some(start + seconds),
        duration_ms: (!waits).then_some(ms),
        output_revision: 0,
    }
}

/// The commands. The first one runs, and the last one failed.
pub fn add_commands(floor: &FakeFloor, now: i64) {
    let mut play = command(
        "Play Game",
        "Start the game with the debug tools.",
        "cargo run --features debug",
        JobLoad::Medium,
    );
    play.profile.gpu = true;
    play.profile.priority = TodoPriority::High;
    play.timeout_seconds = None;
    let play = floor.add_command(play);
    let mut web = command(
        "Start Web App",
        "Serve the web app on this computer.",
        "npm run dev",
        JobLoad::Light,
    );
    web.timeout_seconds = None;
    floor.add_command(web);
    floor.add_command(command(
        "Run Check",
        "Run all checks of the project.",
        "bash tools/check.sh",
        JobLoad::Exclusive,
    ));
    let mut build = command(
        "Build Release",
        "Build the packages for Linux and Windows.",
        "bash tools/package.sh",
        JobLoad::Heavy,
    );
    build.timeout_seconds = Some(3600);
    let build = floor.add_command(build);
    let line = "cargo run --features debug";
    let game = job(21, JobState::Running, now - 252, 252, line);
    floor.run_command(play, game, None);
    floor.set_user_output(21, GAME);
    let line = "bash tools/package.sh";
    let mut failed = job(20, JobState::Exited, now - 3600, 400, line);
    failed.exit_code = Some(101);
    floor.change_rack(|rack| {
        let mut commands = rack.commands.iter_mut();
        let row = commands.find(|row| row.command.id == build).unwrap();
        row.result = Some(CommandResult {
            job: failed,
            output: JobOutput {
                text: BUILD.into(),
                truncated: false,
                revision: 1,
            },
        });
    });
}

/// The jobs of the agents 1 to 5: Mark, Emma, Sunny, Robert and Clank.
pub fn add_jobs(floor: &FakeFloor, now: i64) {
    type Entry = (
        u32,
        JobView,
        &'static str,
        Option<(i64, Option<&'static str>)>,
        &'static str,
    );
    let mut build = job(
        6,
        JobState::Exited,
        now - 26 * MINUTE,
        200,
        "cargo xwin build --release",
    );
    build.exit_code = Some(101);
    let jobs: [Entry; 5] = [
        (
            2,
            job(
                12,
                JobState::Running,
                now - 108,
                108,
                "cargo test -p office-app --test window",
            ),
            "Test the windows of the app after the change of the mail filter",
            None,
            TESTS,
        ),
        (
            4,
            job(7, JobState::Queued, 0, 0, "bash tools/check.sh"),
            "Run all checks for the review of the scheduler",
            Some((now - 125, Some("Play Game"))),
            "",
        ),
        (
            5,
            job(
                4,
                JobState::Queued,
                0,
                0,
                "python3 tools/render_sprites.py --room rack",
            ),
            "Render the sprites of the server room again",
            Some((now - 31, None)),
            "",
        ),
        (
            3,
            job(
                9,
                JobState::Exited,
                now - 14 * MINUTE,
                51,
                "cargo clippy -p office-engine -- -D warnings",
            ),
            "Check the lints of the engine",
            None,
            "    Checking office-engine v2.0.0\n    Finished dev profile in 51.6s",
        ),
        (4, build, "Build the package for Windows", None, BUILD),
    ];
    for (agent, job, description, queued, output) in jobs {
        let id = job.id.get();
        floor.change(|view| {
            let mut agents = view.agents.iter_mut();
            let agent = agents.find(|entry| entry.summary.id == agent_id(agent));
            agent.unwrap().jobs.push(job);
        });
        floor.describe_job(agent, id, description, queued);
        floor.set_output(agent, id, output, false);
    }
}

/// The numbers of the agents, of the command that runs, and of the job of Emma.
pub fn utilization() -> UtilizationView {
    let bytes = |gib: f64| (gib * GIB) as u64;
    let usage = |cpu, gib, gpu: Option<(f32, f64)>| Usage {
        cpu: Some(cpu),
        memory: Some(bytes(gib)),
        gpu: gpu.map(|(percent, _)| percent),
        gpu_memory: gpu.map(|(_, gib)| bytes(gib)),
    };
    let row = |owner, cpu, gib, gpu| ProcessUsage {
        owner,
        usage: usage(cpu, gib, gpu),
        partial: false,
    };
    let agent = |id| ProcessOwner::Agent(agent_id(id));
    let job = |agent: Option<u32>, id| {
        ProcessOwner::Job(JobKey {
            agent: agent.map(agent_id),
            id: JobId::new(id).unwrap(),
        })
    };
    UtilizationView {
        at: Some(0),
        host: usage(52.0, 16.7, Some((51.0, 3.4))),
        memory_total: Some(bytes(31.0)),
        gpu_memory_total: Some(bytes(8.0)),
        project: usage(38.0, 9.0, Some((46.0, 2.5))),
        processes: vec![
            row(agent(1), 2.0, 0.6, None),
            row(agent(2), 2.0, 0.8, None),
            row(agent(3), 1.0, 0.7, None),
            row(agent(4), 1.0, 0.7, None),
            row(agent(5), 1.0, 0.6, None),
            row(job(None, 21), 16.0, 2.1, Some((46.0, 2.5))),
            row(job(Some(2), 12), 15.0, 3.4, None),
        ],
        disk: Some(DiskUsage {
            build: bytes(60.2),
            works: bytes(21.4),
            project: bytes(1.3),
            printer: bytes(0.4),
            state: bytes(0.2),
            partial: false,
            scanned_at: 0,
        }),
        scanning: false,
    }
}

/// The same computer without the tool for the GPU, before the first scan.
pub fn without_gpu() -> UtilizationView {
    let mut view = utilization();
    let processes = view.processes.iter_mut().map(|process| &mut process.usage);
    for usage in processes.chain([&mut view.host, &mut view.project]) {
        usage.gpu = None;
        usage.gpu_memory = None;
    }
    view.gpu_memory_total = None;
    view.disk = None;
    view
}

/// The start of a full commit ID.
pub fn commit_id(short: &str) -> String {
    format!("{short:0<40}")
}

type Row = (
    &'static str,
    &'static str,
    i64,
    &'static [&'static str],
    &'static [&'static str],
);

/// Two merges, four commits that are not on the remote, and a tag. `minutes` is the age.
const COMMITS: [Row; 11] = [
    (
        "61aa979",
        "Auto-reopen active floors and resume Working agents after restart",
        4,
        &["ff6822a"],
        &["HEAD", "master"],
    ),
    (
        "ff6822a",
        "Add F10 in-app bug report overlay",
        82,
        &["36a8d85", "854e612"],
        &[],
    ),
    (
        "854e612",
        "Keep the text and the picture if the ticket is not saved",
        113,
        &["b20c7e4"],
        &["work/82"],
    ),
    (
        "b20c7e4",
        "Draw the window of the bug report",
        157,
        &["fe0cbc1"],
        &[],
    ),
    (
        "36a8d85",
        "Update browser extension for dictation with pauses",
        194,
        &["fe0cbc1", "89bd547"],
        &["origin/master"],
    ),
    (
        "89bd547",
        "Put the spoken text before the marker of the click",
        242,
        &["56f1155"],
        &["work/84"],
    ),
    (
        "fe0cbc1",
        "Implement pause-aware dictation in voice.rs",
        276,
        &["56f1155"],
        &[],
    ),
    (
        "56f1155",
        "Add full-screen image viewer to Printer",
        369,
        &["6778fcc"],
        &[],
    ),
    (
        "6778fcc",
        "Add named files to the to-dos",
        8 * 24 * 60,
        &["9953d44"],
        &["v2.0.0"],
    ),
    (
        "9953d44",
        "Show the tags while the user types",
        8 * 24 * 60 + 90,
        &["7055a80"],
        &[],
    ),
    (
        "7055a80",
        "Open a floor that is open already at once",
        9 * 24 * 60,
        &[],
        &[],
    ),
];

fn commit_ref(name: &str) -> CommitRef {
    let kind = if name == "HEAD" {
        RefKind::Head
    } else if name.starts_with("origin/") {
        RefKind::Remote
    } else if name.starts_with('v') {
        RefKind::Tag
    } else {
        RefKind::Branch
    };
    CommitRef {
        kind,
        name: name.into(),
    }
}

pub fn origin() -> RemoteBranch {
    RemoteBranch {
        remote: "origin".into(),
        branch: "master".into(),
    }
}

pub fn history(now: i64) -> History {
    let commits = COMMITS
        .iter()
        .enumerate()
        .map(|(row, (id, title, minutes, parents, refs))| Commit {
            hash: commit_id(id),
            title: (*title).into(),
            author: "Alex Jercan".into(),
            at: now - minutes * MINUTE,
            parents: parents.iter().map(|id| commit_id(id)).collect(),
            refs: refs.iter().map(|name| commit_ref(name)).collect(),
            unpushed: row < 4,
        });
    History {
        head: Head::Branch {
            name: "master".into(),
            commit: Some(commit_id("61aa979")),
        },
        upstream: Some(Upstream {
            at: origin(),
            commit: Some(commit_id("36a8d85")),
            ahead: 4,
            behind: 0,
        }),
        commits: commits.collect(),
        more: false,
    }
}

pub fn push_plan() -> PushPlan {
    PushPlan {
        branch: "master".into(),
        commit: commit_id("61aa979"),
        to: origin(),
        url: "git@github.com:alexjercan/clanker-office.git".into(),
    }
}

/// The same without an upstream branch.
pub fn local_history(now: i64) -> History {
    let mut history = history(now);
    history.upstream = None;
    for commit in &mut history.commits {
        commit.unpushed = false;
        commit.refs.retain(|known| known.kind != RefKind::Remote);
    }
    history
}

pub fn github(now: i64) -> GitHubOverview {
    let url = |path: &str| format!("https://github.com/alexjercan/clanker-office/{path}");
    let request = |number: u64, title: &str, branch: &str, checks| PullRequest {
        number,
        title: title.into(),
        author: "Alex Jercan".into(),
        branch: branch.into(),
        draft: false,
        checks: Some(checks),
        url: url(&format!("pull/{number}")),
    };
    let run = |id: u32, name: &str, branch: &str, state, seconds| CheckRun {
        name: name.into(),
        branch: branch.into(),
        commit: commit_id("61aa979"),
        state,
        started_at: Some(now - seconds),
        ended_at: (state != CheckState::Running).then_some(now),
        url: url(&format!("actions/runs/{id}")),
    };
    let release = |tag: &str, name: &str, days| Release {
        tag: tag.into(),
        name: name.into(),
        at: Some(now - days * DAY),
        url: url(&format!("releases/tag/{tag}")),
    };
    let (passed, failed) = (CheckState::Passed, CheckState::Failed);
    let running = CheckState::Running;
    GitHubOverview {
        repository: "alexjercan/clanker-office".into(),
        pulls: vec![
            request(3, "Add the shared job queue", "job-queue", passed),
            request(2, "Show the graph of the commits", "git-window", running),
            request(1, "Move the sounds into one file", "sound-pack", failed),
        ],
        runs: vec![
            run(4, "Check", "master", running, 130),
            run(3, "Check", "job-queue", passed, 702),
            run(2, "Probe full (windows)", "sound-pack", failed, 243),
            run(1, "Package", "v2.0.0", passed, 1107),
        ],
        releases: vec![
            release("v2.0.0", "Office 2", 8),
            release("v1.4.0", "Mail and tickets", 26),
            release("v1.3.1", "Fixes", 40),
        ],
        at: now,
        error: None,
    }
}

fn file(path: &str, lines: Option<(u32, u32)>) -> FileChange {
    FileChange {
        path: path.into(),
        old_path: None,
        kind: ChangeKind::Modified,
        lines: lines.map(|(added, removed)| LineCount { added, removed }),
    }
}

/// Connect everything.
pub fn add_repository(floor: &FakeFloor, now: i64) {
    floor.set_history(Ok(Some(history(now))));
    floor.set_push_plan(Ok(push_plan()));
    floor.set_github(Ok(GitHub::Connected(github(now))));
    let files = vec![
        file("crates/office-app/src/app.rs", Some((41, 6))),
        file("crates/office-engine/src/office.rs", Some((88, 12))),
    ];
    floor.set_commit_files(&commit_id("61aa979"), files);
    let files = vec![
        file("crates/office-app/src/ui/report.rs", Some((312, 0))),
        file("assets/report.png", None),
    ];
    floor.set_commit_files(&commit_id("ff6822a"), files);
}
