//! The windows of the server rack, the load, the Git repository, the printer and a machine at the size of
//! a small window beside others. Each theme has its own size.

use crate::computer::themes;
use crate::machines::{TEAM as MACHINE_TEAM, calls, failed, idle};
use crate::printer::{FILE, image_page, used, video_page};
use crate::scenes::{Scene, Stage, Stand, Step, scene, seat};
use crate::station::{git, github, rack, utilization};

const TEAM: &[Stand] = &[seat(1), seat(2), seat(3)];
const STATION_TEAM: &[Stand] = &[seat(1), seat(2), seat(3), seat(4), seat(5)];
/// The sizes of the Office. One window covers it, below the tabs.
const SIZES: [(i32, i32); 3] = [(416, 316), (476, 356), (576, 416)];
const TITLE: &str = "Auto-reopen active floors and resume Working agents after restart";

fn compact(stage: &mut Stage) {
    let (width, height) = stage.by_theme(SIZES);
    stage.steps.push(Step::Resize(width, height));
}

/// A scene at this size, with steps after the change of the size.
macro_rules! compact {
    ($($name:ident, $scene:ident, [$($step:expr),*];)*) => {
        $(fn $name(stage: &mut Stage) {
            $scene(stage);
            compact(stage);
            let steps: Vec<Step> = vec![$($step),*];
            stage.steps.extend(steps);
        })*
    };
}

compact! {
    rack_list, rack, [];
    rack_job, rack, [Step::Press("Job")];
    rack_command, rack, [Step::Choose("Command", "Play Game")];
    rack_edit, rack, [Step::Choose("Command", "Start Web App"), Step::Press("Edit")];
    rack_delete, rack, [
        Step::Choose("Command", "Start Web App"),
        Step::Press("Edit"),
        Step::Press("Delete..."),
        Step::Wait(0.1)
    ];
    load, utilization, [];
    commits, git, [];
    commit, git, [Step::Choose("Commit", TITLE), Step::Wait(0.1)];
    pull_requests, github, [];
    printer_list, used, [];
    printer_file, used, [Step::Choose(FILE, "test-report.md")];
    printer_delete, used, [Step::Choose(FILE, "test-report.md"), Step::Press("Delete...")];
    printer_image, image_page, [Step::Choose(FILE, "build-times.png")];
    printer_video, video_page, [Step::Choose(FILE, "game-run.mp4")];
    machine_calls, calls, [];
    machine_failed, failed, [];
    machine_call, calls, [Step::Choose("Call", "report")];
    machine_tool, idle, [Step::Choose("Tab", "Tools"), Step::Choose("Tool", "toast")];
    machine_secret, idle, [Step::Choose("Tab", "Secrets"), Step::Choose("Secret", "TOASTER_KEY")];
}

pub const COMPACT_SCENES: &[Scene] = themes! {
    "v2-compact-rack", rack_list, STATION_TEAM;
    "v2-compact-rack-job", rack_job, STATION_TEAM;
    "v2-compact-rack-command", rack_command, STATION_TEAM;
    "v2-compact-rack-edit", rack_edit, STATION_TEAM;
    "v2-compact-rack-delete", rack_delete, STATION_TEAM;
    "v2-compact-use", load, STATION_TEAM;
    "v2-compact-git", commits, STATION_TEAM;
    "v2-compact-git-commit", commit, STATION_TEAM;
    "v2-compact-git-github", pull_requests, STATION_TEAM;
    "v2-compact-printer", printer_list, TEAM;
    "v2-compact-printer-file", printer_file, TEAM;
    "v2-compact-printer-delete", printer_delete, TEAM;
    "v2-compact-printer-image", printer_image, TEAM;
    "v2-compact-printer-video", printer_video, TEAM;
    "v2-compact-machine", machine_calls, MACHINE_TEAM;
    "v2-compact-machine-failed", machine_failed, MACHINE_TEAM;
    "v2-compact-machine-call", machine_call, MACHINE_TEAM;
    "v2-compact-machine-tool", machine_tool, MACHINE_TEAM;
    "v2-compact-machine-secret", machine_secret, MACHINE_TEAM;
};
