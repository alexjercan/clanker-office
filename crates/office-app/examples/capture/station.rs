//! The scenes of the server rack with commands, of the load of the computer, and of the Git repository.

use office_app::input::Key;
use office_app::ui::jobs::Jobs;
use office_app::ui::prop::Page;
use office_app::ui::utilization::Utilization;
use office_core::repository::{GitHub, GitHubProblem};

use crate::common::station;
use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, scene, seat};

const TEAM: &[Stand] = &[seat(1), seat(2), seat(3), seat(4), seat(5)];
const SMALL: (i32, i32) = (640, 360);
const LARGE: (i32, i32) = (1920, 1024);
const COMMAND: &str = "Command";
const LONG_LINE: &str = "cargo run --release --features debug,replay -- --window 1920x1080 \
                         --scene asteroid-field --seed 4711 --record \
                         target/captures/asteroid-field.replay --log debug";

fn team(stage: &mut Stage) {
    stage.day = 20_815;
    stage.hour = 16;
    stage.minute = 24;
    stage.is_window = true;
    for (id, name) in (1..).zip(["Mark", "Emma", "Sunny", "Robert", "Clank"]) {
        stage.hire(id, name, id as u8);
    }
}

pub fn rack(stage: &mut Stage) {
    team(stage);
    let now = stage.now();
    station::add_commands(&stage.floor, now);
    station::add_jobs(&stage.floor, now);
    stage
        .steps
        .push(Step::Show(|| Page::ServerRack(Jobs::default())));
}

/// The first row is the job that is in the queue. The second one runs.
fn job(stage: &mut Stage) {
    rack(stage);
    stage.key(Key::KEY_DOWN);
}

fn command(stage: &mut Stage) {
    rack(stage);
    stage.steps.push(Step::Choose(COMMAND, "Play Game"));
}

fn failed(stage: &mut Stage) {
    rack(stage);
    stage.scroll(COMMAND, COMMAND, "Build Release");
    stage.steps.push(Step::Choose(COMMAND, "Build Release"));
}

fn edit(stage: &mut Stage) {
    command(stage);
    stage.press("Edit");
}

fn long(stage: &mut Stage) {
    edit(stage);
    // The list of the commands has the same name as the text box.
    for _ in 0..3 {
        stage.key(Key::KEY_TAB);
    }
    stage.key(Key::KEY_END);
    stage.steps.push(Step::Text(" "));
    stage.steps.push(Step::Text(LONG_LINE));
}

fn list(stage: &mut Stage) {
    edit(stage);
    stage.press("Timeout");
}

fn delete(stage: &mut Stage) {
    rack(stage);
    stage.scroll(COMMAND, COMMAND, "Run Check");
    stage.steps.push(Step::Choose(COMMAND, "Run Check"));
    stage.press("Edit");
    stage.press("Delete...");
    stage.steps.push(Step::Wait(0.1));
}

fn add(stage: &mut Stage) {
    rack(stage);
    stage.press("+ Add");
}

pub fn utilization(stage: &mut Stage) {
    team(stage);
    let now = stage.now();
    station::add_commands(&stage.floor, now);
    station::add_jobs(&stage.floor, now);
    stage.floor.set_utilization(station::utilization());
    stage
        .steps
        .push(Step::Show(|| Page::Utilization(Utilization::default())));
}

fn no_gpu(stage: &mut Stage) {
    utilization(stage);
    let mut view = station::without_gpu();
    view.scanning = true;
    stage.floor.set_utilization(view);
}

/// The driver tells the memory of the GPU, but not the part of each process.
fn unknown(stage: &mut Stage) {
    utilization(stage);
    let mut view = station::utilization();
    view.project.gpu_memory = None;
    for process in &mut view.processes {
        process.usage.gpu_memory = None;
    }
    stage.floor.set_utilization(view);
}

pub fn git(stage: &mut Stage) {
    team(stage);
    let now = stage.now();
    station::add_repository(&stage.floor, now);
    stage.steps.push(Step::Show(|| Page::Git(Box::default())));
    // The files of the commit come one frame later.
    stage.steps.push(Step::Wait(0.1));
}

fn push(stage: &mut Stage) {
    git(stage);
    stage.press("Push");
    stage.steps.push(Step::Wait(0.1));
}

pub fn github(stage: &mut Stage) {
    git(stage);
    stage.press("GitHub");
    stage.steps.push(Step::Wait(0.1));
}

fn offline(stage: &mut Stage) {
    github(stage);
    let github = GitHub::Disconnected(GitHubProblem::NoLogin);
    stage.floor.set_github(Ok(github));
}

fn no_upstream(stage: &mut Stage) {
    git(stage);
    let history = station::local_history(stage.now());
    stage.floor.set_history(Ok(Some(history)));
}

fn no_git(stage: &mut Stage) {
    git(stage);
    stage.floor.set_history(Ok(None));
}

fn detail_small(stage: &mut Stage) {
    stage.size = SMALL;
    git(stage);
    stage.steps.push(Step::Choose(
        "Commit",
        "Auto-reopen active floors and resume Working agents after restart",
    ));
    stage.steps.push(Step::Wait(0.1));
}

/// The same scenes in another window.
macro_rules! sizes {
    ($($name:ident, $scene:ident, $size:expr;)*) => {
        $(fn $name(stage: &mut Stage) {
            stage.size = $size;
            $scene(stage);
        })*
    };
}

sizes! {
    rack_small, job, SMALL;
    command_small, command, SMALL;
    edit_small, edit, SMALL;
    utilization_small, utilization, SMALL;
    unknown_small, unknown, SMALL;
    git_small, git, SMALL;
    push_small, push, SMALL;
    github_small, github, SMALL;
    rack_large, job, LARGE;
    edit_large, edit, LARGE;
    utilization_large, utilization, LARGE;
    git_large, git, LARGE;
    github_large, github, LARGE;
}

pub const STATION_SCENES: &[Scene] = themes! {
    "v2-rack-job", job, TEAM;
    "v2-rack-queued", rack, TEAM;
    "v2-rack-command", command, TEAM;
    "v2-rack-failed", failed, TEAM;
    "v2-rack-edit", edit, TEAM;
    "v2-rack-long", long, TEAM;
    "v2-rack-list", list, TEAM;
    "v2-rack-delete", delete, TEAM;
    "v2-rack-add", add, TEAM;
    "v2-rack-small", rack_small, TEAM;
    "v2-rack-command-small", command_small, TEAM;
    "v2-rack-edit-small", edit_small, TEAM;
    "v2-rack-large", rack_large, TEAM;
    "v2-rack-edit-large", edit_large, TEAM;
    "v2-use", utilization, TEAM;
    "v2-use-no-gpu", no_gpu, TEAM;
    "v2-use-unknown", unknown, TEAM;
    "v2-use-unknown-small", unknown_small, TEAM;
    "v2-use-small", utilization_small, TEAM;
    "v2-use-large", utilization_large, TEAM;
    "v2-git", git, TEAM;
    "v2-git-push", push, TEAM;
    "v2-git-github", github, TEAM;
    "v2-git-offline", offline, TEAM;
    "v2-git-no-upstream", no_upstream, TEAM;
    "v2-git-no-git", no_git, TEAM;
    "v2-git-small", git_small, TEAM;
    "v2-git-push-small", push_small, TEAM;
    "v2-git-detail-small", detail_small, TEAM;
    "v2-git-github-small", github_small, TEAM;
    "v2-git-large", git_large, TEAM;
    "v2-git-github-large", github_large, TEAM;
};
