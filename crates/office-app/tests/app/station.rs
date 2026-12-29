//! The windows of the server rack with commands, of the load of the computer, and of the Git repository.

use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::canvas::Point;
use office_app::ui::jobs::Jobs;
use office_app::ui::prop::Page;
use office_app::ui::utilization::Utilization;
use office_core::api::FloorApi;
use office_core::ids::{CommandId, JobId};
use office_core::rack::{JobKey, JobLoad, SavedCommand};
use office_core::repository::{GitHub, GitHubProblem, Head};
use office_core::todo::TodoPriority;
use office_core::utilization::{Usage, UtilizationView};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, RackCall, station};
use crate::desktop::{Desktop, PROJECT, floor};

const TEAM: [&str; 5] = ["Mark", "Emma", "Sunny", "Robert", "Clank"];
const TITLE: &str = "Auto-reopen active floors and resume Working agents after restart";
const NOON: i64 = 43_200;
const SMALL: (i32, i32) = (640, 360);
const UNSAVED: &str = "Save or cancel your changes first.";

fn show(floor: &Arc<FakeFloor>, page: Page) -> Desktop {
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.app.show(page);
    desktop.frame();
    desktop
}

fn rack() -> (Arc<FakeFloor>, Desktop) {
    let floor = floor(1, PROJECT, &TEAM);
    station::add_commands(&floor, NOON);
    station::add_jobs(&floor, NOON);
    let desktop = show(&floor, Page::ServerRack(Jobs::default()));
    (floor, desktop)
}

fn load(view: UtilizationView) -> (Arc<FakeFloor>, Desktop) {
    let floor = floor(1, PROJECT, &TEAM);
    station::add_commands(&floor, NOON);
    station::add_jobs(&floor, NOON);
    floor.set_utilization(view);
    let desktop = show(&floor, Page::Utilization(Utilization::default()));
    (floor, desktop)
}

fn git() -> (Arc<FakeFloor>, Desktop) {
    let floor = floor(1, PROJECT, &TEAM);
    station::add_repository(&floor, NOON);
    let mut desktop = show(&floor, Page::Git(Box::default()));
    desktop.wait(0.1);
    (floor, desktop)
}

fn id(command: u32) -> CommandId {
    CommandId::new(command).unwrap()
}

fn saved(floor: &FakeFloor, name: &str) -> Option<SavedCommand> {
    let commands = floor.rack_commands().unwrap();
    let row = commands.iter().find(|row| row.command.name == name)?;
    Some(row.command.clone())
}

#[test]
fn the_rack_starts_and_stops_commands() {
    let (floor, mut desktop) = rack();
    assert_eq!(desktop.items("Stop command"), ["Play Game"]);
    let idle = ["Start Web App", "Run Check", "Build Release"];
    assert_eq!(desktop.items("Start command"), idle);
    desktop.press("Start command", "Run Check");
    assert_eq!(floor.take_rack_calls(), [RackCall::Start(id(3))]);
    // The command that starts is selected.
    desktop.sees(&["Run all checks of the project.", "$ bash tools/check.sh"]);
    desktop.press("Stop command", "Play Game");
    assert_eq!(
        floor.take_rack_calls(),
        [RackCall::Stop(JobKey {
            agent: None,
            id: JobId::new(21).unwrap()
        })]
    );
    floor.fail_next("The queue is not available.");
    desktop.press("Start command", "Start Web App");
    desktop.frame();
    assert_eq!(desktop.message(), "The queue is not available.");
}

#[test]
fn damaged_commands_do_not_hide_the_jobs() {
    let (floor, mut desktop) = rack();
    floor.change_rack(|rack| rack.problem = Some("commands.json is damaged.".into()));
    desktop.frame();
    desktop.sees(&["Background jobs: 3 active, 2 finished"]);
    assert_eq!(desktop.message(), "commands.json is damaged.");
    assert!(!desktop.offers("Start command"));
}

#[test]
fn a_command_shows_its_live_and_its_last_output() {
    let (floor, mut desktop) = rack();
    desktop.press("Command", "Play Game");
    desktop.sees(&["Medium, GPU", "Running", "No timeout", "scene: docking"]);
    floor.set_user_output(21, "The game ended");
    desktop.frame();
    desktop.sees(&["The game ended"]);
    // The buttons to start and to stop are only in the list.
    assert_eq!(desktop.items("Stop command").len(), 1);
    desktop.press("Command", "Build Release");
    desktop.sees(&["Heavy", "Exited 101", "6m 40s", "could not compile"]);
    assert!(!desktop.shows("The game ended"));
    desktop.press("Command", "Run Check");
    desktop.sees(&["Exclusive", "30m"]);
    assert!(!desktop.shows("could not compile"));
}

#[test]
fn a_job_tells_its_description_and_its_place_in_the_queue() {
    let (_, mut desktop) = rack();
    desktop.sees(&["Background jobs: 3 active, 2 finished"]);
    desktop.sees(&["Clank, job #4 queued 31.0s", "Queued Jan 01, 11:59"]);
    desktop.sees(&["Render the sprites of the server room again"]);
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_DOWN);
    desktop.sees(&["Robert, job #7 waits for Play Game"]);
}

#[test]
fn a_command_changes_only_after_save() {
    let (floor, mut desktop) = rack();
    desktop.press("Command", "Start Web App");
    desktop.press("Edit", "");
    desktop.sees(&["Edit command", "npm run dev"]);
    desktop.press("Name", "");
    desktop.write(" 2");
    // Another row must not drop the text.
    desktop.press("Command", "Run Check");
    assert_eq!(desktop.message(), UNSAVED);
    desktop.press("+ Add", "");
    desktop.sees(&["Start Web App 2", "Edit command"]);
    assert!(saved(&floor, "Start Web App 2").is_none());
    desktop.press("Priority", "");
    desktop.click("Urgent");
    desktop.press("GPU", "");
    desktop.press("Save", "");
    let command = saved(&floor, "Start Web App 2").unwrap();
    assert_eq!(command.id, id(2));
    assert_eq!(command.priority, TodoPriority::Urgent);
    assert!(command.gpu);
    assert!(!desktop.shows("Edit command"));
    desktop.sees(&["Serve the web app on this computer.", "Light, GPU"]);
}

#[test]
fn a_new_command_needs_its_texts() {
    let (floor, mut desktop) = rack();
    desktop.press("+ Add", "");
    desktop.sees(&["New command"]);
    assert!(!desktop.offers("Delete..."));
    // The name has the focus, and Tab goes to the next box.
    desktop.write("Format");
    assert!(!desktop.offers("Save"));
    desktop.key(Key::KEY_TAB);
    desktop.write("Format the code.");
    desktop.key(Key::KEY_TAB);
    desktop.write("cargo fmt && ls");
    desktop.press("Save", "");
    let problem = "Shell operators need an explicit shell and a quoted script.";
    assert_eq!(desktop.message(), problem);
    desktop.sees(&["New command", "cargo fmt && ls"]);
    // The click on Save took the focus.
    desktop.press("Command", "");
    desktop.key(Key::KEY_END);
    for _ in 0.."&& ls".len() {
        desktop.key(Key::KEY_BACKSPACE);
    }
    desktop.write("--all");
    desktop.press("Save", "");
    let command = saved(&floor, "Format").unwrap();
    assert_eq!(command.command, ["cargo", "fmt", "--all"]);
    desktop.sees(&["Format the code.", "$ cargo fmt --all"]);
}

#[test]
fn an_exclusive_command_has_a_timeout() {
    let (floor, mut desktop) = rack();
    desktop.press("Command", "Run Check");
    desktop.press("Edit", "");
    desktop.press("Timeout", "");
    desktop.click("No timeout");
    desktop.key(Key::KEY_ESCAPE);
    desktop.press("Save", "");
    let command = saved(&floor, "Run Check").unwrap();
    assert_eq!(command.load, JobLoad::Exclusive);
    assert_eq!(command.timeout(), Some(1800));
}

#[test]
fn a_command_goes_after_a_question() {
    let (floor, mut desktop) = rack();
    desktop.press("Command", "Play Game");
    desktop.press("Edit", "");
    // A command that runs stays.
    assert!(!desktop.offers("Delete..."));
    desktop.press("Cancel", "");
    desktop.press("Command", "Run Check");
    desktop.press("Edit", "");
    desktop.press("Delete...", "");
    desktop.sees(&["Delete Run Check?"]);
    // Escape and a click outside of the question mean no.
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.shows("Delete Run Check?"));
    desktop.press("Delete...", "");
    // The last row of the window is beside the question.
    let window = desktop.app.window_area("Server Rack").unwrap();
    desktop.click_at(Point::new(window.x + 30.0, window.bottom() - 12.0));
    assert!(!desktop.shows("Delete Run Check?"));
    desktop.sees(&["Edit command"]);
    assert!(floor.take_rack_calls().is_empty());
    desktop.press("Delete...", "");
    floor.fail_next("The disk is full.");
    desktop.press("Delete", "");
    desktop.frame();
    assert_eq!(desktop.message(), "The disk is full.");
    desktop.sees(&["Edit command"]);
    floor.take_rack_calls();
    desktop.press("Delete...", "");
    desktop.press("Delete", "");
    assert_eq!(floor.take_rack_calls(), [RackCall::Delete(id(3))]);
    assert!(saved(&floor, "Run Check").is_none());
    desktop.frame();
    assert!(!desktop.shows("Edit command"));
}

#[test]
fn escape_goes_back_one_step_at_the_rack() {
    let (_, mut desktop) = rack();
    desktop.press("Command", "Run Check");
    desktop.press("Edit", "");
    desktop.press("Load", "");
    desktop.sees(&["Medium"]);
    desktop.key(Key::KEY_ESCAPE);
    desktop.sees(&["Edit command"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.shows("Edit command") && desktop.has_window());
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
}

#[test]
fn the_text_of_a_command_stays_if_the_window_closes() {
    let (_, mut desktop) = rack();
    desktop.press("+ Add", "");
    desktop.write("Format");
    desktop.press("X", "");
    assert!(!desktop.has_window());
    desktop.app.show(Page::ServerRack(Jobs::default()));
    desktop.frame();
    desktop.sees(&["New command", "Format"]);
}

#[test]
fn the_load_of_the_computer_has_a_scan_of_the_disk() {
    let (floor, mut desktop) = load(station::utilization());
    desktop.sees(&["52%", "16.7 / 31 GB", "51%", "3.4 / 8 GB", "83.5 GB"]);
    desktop.sees(&["Work copies", "21.4 GB", "Play Game", "2.1 GB"]);
    desktop.wait(1.0);
    assert_eq!(floor.scans(), 1);
    desktop.press("Scan disk", "");
    assert_eq!(floor.scans(), 2);
    let mut view = station::utilization();
    view.scanning = true;
    view.disk.as_mut().unwrap().partial = true;
    floor.set_utilization(view);
    desktop.frame();
    desktop.sees(&[">83.5 GB"]);
    assert!(!desktop.offers("Scan disk"));
}

/// These offices are too low for a bar below each name, and too high for the smallest rows.
#[test]
fn the_disk_rows_fit_in_an_office_of_a_middle_height() {
    for height in (600..=720).step_by(4).chain([700]) {
        let (_, mut desktop) = load(station::utilization());
        desktop.size = (1280, height);
        desktop.frame();
        desktop.frame();
        let window = desktop.app.window_area("Utilization").unwrap();
        let row = desktop.find("Office state").expect("the last row");
        // The message line is below the page.
        let end = window.bottom() - row.height;
        assert!(row.bottom() <= end, "{height}: {row:?} in {window:?}");
    }
}

#[test]
fn the_timeout_of_a_command_has_space_for_its_text() {
    for size in [(1040, 624), (1120, 700), (640, 408)] {
        let (_, mut desktop) = rack();
        desktop.size = size;
        desktop.frame();
        desktop.press("+ Add", "");
        let area = desktop.control("Timeout", "").expect("the box");
        assert!(area.width >= 60.0, "{size:?}: {area:?}");
    }
}

#[test]
fn a_computer_without_a_gpu_shows_the_other_values() {
    let (_, desktop) = load(station::without_gpu());
    desktop.sees(&["52%", "16.7 / 31 GB", "Unavailable", "Build output"]);
    assert_eq!(desktop.text().matches("Unavailable").count(), 2);
    assert!(!desktop.shows("0%") && !desktop.shows("0.0 GB"));
}

#[test]
fn the_commits_show_their_files_and_copy_their_texts() {
    let (floor, mut desktop) = git();
    desktop.sees(&["HEAD", "origin/master", "work/82", "v2.0.0", "61aa979"]);
    desktop.sees(&["crates/office-app/src/app.rs", "+41", "-6", "Today, 11:56"]);
    // The keys select another commit.
    desktop.key(Key::KEY_DOWN);
    desktop.wait(0.1);
    desktop.sees(&["crates/office-app/src/ui/report.rs", "binary"]);
    desktop.press("Copy commit ID", "36a8d85");
    let hash = station::commit_id("36a8d85");
    assert_eq!(desktop.copied.as_deref(), Some(hash.as_str()));
    // A copy does not select the commit.
    desktop.sees(&["crates/office-app/src/ui/report.rs"]);
    desktop.press("Commit", TITLE);
    desktop.wait(0.1);
    // The second one is in the details.
    let ids = desktop.items("Copy commit ID");
    assert_eq!(ids.iter().filter(|id| **id == "61aa979").count(), 2);
    desktop.press("Copy commit ID", "61aa979");
    let hash = station::commit_id("61aa979");
    assert_eq!(desktop.copied.as_deref(), Some(hash.as_str()));
    desktop.press("Copy title", "");
    assert_eq!(desktop.copied.as_deref(), Some(TITLE));

    // A new commit comes without a click.
    let mut history = station::history(NOON);
    history.commits[0].title = "Something new".into();
    floor.set_history(Ok(Some(history)));
    desktop.wait(2.5);
    desktop.sees(&["Something new"]);
}

#[test]
fn a_push_shows_the_complete_address_first() {
    let (floor, mut desktop) = git();
    desktop.size = SMALL;
    let address = format!("https://example.com/{}/end-of-address.git", "a".repeat(150));
    let mut plan = station::push_plan();
    plan.url = address.clone();
    floor.set_push_plan(Ok(plan.clone()));
    desktop.frame();
    desktop.press("Push", "");
    desktop.wait(0.1);
    desktop.sees(&["Push master to origin/master?", "61aa979"]);
    let shown: String = desktop.text().split_whitespace().collect();
    assert!(shown.contains(&address), "{shown}");
    desktop.press("Cancel", "");
    assert!(floor.take_pushes().is_empty());
    assert!(!desktop.shows("Push master to"));
    desktop.press("Push", "");
    desktop.wait(0.1);
    desktop.key(Key::KEY_ESCAPE);
    assert!(floor.take_pushes().is_empty() && desktop.has_window());
    desktop.press("Push", "");
    desktop.wait(0.1);
    // The last button is the one of the question.
    floor.fail_next("The remote has newer commits.");
    desktop.press("Push", "");
    assert_eq!(floor.take_pushes(), [plan]);
    desktop.frame();
    assert_eq!(desktop.message(), "The remote has newer commits.");
}

#[test]
fn a_sync_tells_its_error() {
    let (floor, mut desktop) = git();
    desktop.press("Sync", "");
    assert_eq!(floor.take_syncs(), [("master".into(), station::origin())]);
    desktop.frame();
    assert_eq!(desktop.message(), "");
    floor.fail_next("master and origin/master have different commits.");
    desktop.press("Sync", "");
    desktop.frame();
    assert_eq!(
        desktop.message(),
        "master and origin/master have different commits."
    );
}

#[test]
fn a_repository_can_be_missing_or_local() {
    let (floor, mut desktop) = git();
    let history = station::local_history(NOON);
    floor.set_history(Ok(Some(history)));
    desktop.wait(2.5);
    desktop.sees(&["master has no upstream branch", TITLE.split_at(20).0]);
    assert!(!desktop.offers("Push") && !desktop.offers("Sync"));
    let mut history = station::local_history(NOON);
    history.head = Head::Detached(station::commit_id("61aa979"));
    floor.set_history(Ok(Some(history)));
    desktop.wait(2.5);
    desktop.sees(&["HEAD is not on a branch"]);
    let mut history = station::history(NOON);
    history.upstream.as_mut().unwrap().ahead = 0;
    floor.set_history(Ok(Some(history)));
    desktop.wait(2.5);
    assert!(!desktop.offers("Push") && desktop.offers("Sync"));
    floor.set_history(Err("Git is not installed.".into()));
    desktop.wait(2.5);
    desktop.sees(&["Git is not installed."]);
    floor.set_history(Ok(None));
    desktop.wait(2.5);
    desktop.sees(&["The project folder is not in a Git repository."]);
    for name in ["Commits", "GitHub", "Sync", "Push"] {
        assert!(!desktop.offers(name), "{name}");
    }
}

#[test]
fn github_opens_pages_in_the_browser() {
    let (floor, mut desktop) = git();
    assert_eq!(floor.github_requests(), 0);
    desktop.press("GitHub", "");
    desktop.wait(0.1);
    desktop.sees(&["Add the shared job queue", "11m 42s", "Mail and tickets"]);
    assert!(!desktop.offers("Push"));
    let root = "https://github.com/alexjercan/clanker-office";
    for (name, item, page) in [
        ("Pull requests", "Show the graph of the commits", "pull/2"),
        ("CI", "Package", "actions/runs/1"),
        ("Releases", "v1.4.0", "releases/tag/v1.4.0"),
    ] {
        desktop.press(name, item);
        assert_eq!(desktop.browsed, Some(format!("{root}/{page}")));
    }
    assert_eq!(floor.github_requests(), 1);
    let mut overview = station::github(NOON);
    overview.error = Some("GitHub does not answer.".into());
    overview.releases[0].url.clear();
    floor.set_github(Ok(GitHub::Connected(overview)));
    desktop.press("Refresh", "");
    desktop.wait(0.1);
    // The old lists stay. A row without an address is not a link.
    desktop.sees(&["GitHub does not answer.", "Mail and tickets", "v2.0.0"]);
    assert_eq!(desktop.items("Releases"), ["v1.4.0", "v1.3.1"]);
    floor.set_github(Ok(GitHub::Disconnected(GitHubProblem::NoLogin)));
    desktop.press("Refresh", "");
    desktop.wait(0.1);
    assert_eq!(floor.github_requests(), 3);
    desktop.sees(&["GitHub is not connected", "gh is not logged in"]);
}

#[test]
fn a_small_window_shows_one_commit_alone() {
    let (_, mut desktop) = git();
    desktop.size = SMALL;
    desktop.frame();
    assert!(!desktop.shows("crates/office-app/src/app.rs"));
    desktop.press("Commit", TITLE);
    desktop.wait(0.1);
    desktop.sees(&[TITLE, "crates/office-app/src/app.rs"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.shows("origin/master"));
    desktop.press("Commit", TITLE);
    desktop.press("< Commits", "");
    desktop.sees(&["origin/master"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window());
}

#[test]
fn the_tv_and_the_git_station_open_their_windows() {
    let floor = floor(1, PROJECT, &TEAM);
    station::add_repository(&floor, NOON);
    floor.set_utilization(station::utilization());
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Tv);
    desktop.frame();
    desktop.sees(&["Processes", "16.7 / 31 GB"]);
    desktop.key(Key::KEY_ESCAPE);
    desktop.open(&PropKind::GitStation);
    desktop.wait(0.1);
    desktop.sees(&["origin/master", TITLE.split_at(20).0]);
}

#[test]
fn the_processes_have_the_names_of_their_agents_and_jobs() {
    let mut view = station::utilization();
    view.processes[0].partial = true;
    let (floor, mut desktop) = load(view);
    let text = desktop.text();
    // The names of the agents are in the room too.
    let (_, text) = text.split_once("Processes").unwrap();
    let place = |name: &str| text.find(name).unwrap_or_else(|| panic!("{name}: {text}"));
    // The busiest is first, and a command has its own name.
    assert!(place("Play Game") < place("Test the windows"));
    assert!(place("Test the windows") < place("Mark"));
    desktop.sees(&[">0.6 GB"]);
    // The job left the list before the next numbers.
    floor.change_rack(|rack| rack.jobs.clear());
    desktop.frame();
    assert!(!desktop.shows("Play Game") && !desktop.shows("Test the windows"));
    desktop.sees(&["0.6 GB"]);
}

#[test]
fn older_commits_come_at_the_end_of_the_list() {
    let (floor, mut desktop) = git();
    let mut history = station::history(NOON);
    let last = history.commits.pop().unwrap();
    for index in 0..450 {
        let mut commit = last.clone();
        commit.hash = station::commit_id(&format!("{index:07}"));
        commit.title = format!("Old commit {index}.");
        history.commits.push(commit);
    }
    floor.set_history(Ok(Some(history)));
    desktop.wait(2.5);
    assert!(!desktop.shows("Old commit 449."));
    for _ in 0..500 {
        desktop.key(Key::KEY_DOWN);
    }
    desktop.sees(&["Old commit 449."]);
}

#[test]
fn an_edited_command_shows_its_new_line() {
    let (floor, mut desktop) = rack();
    // This command has a result of its old line.
    desktop.press("Command", "Build Release");
    desktop.sees(&["$ bash tools/package.sh", "Exited 101"]);
    let mut command = station::command("Build Release", "Build it.", "make all", JobLoad::Heavy);
    let save = floor.save_command(Some(id(4)), command.clone());
    save.recv().unwrap().unwrap();
    desktop.frame();
    desktop.sees(&["$ make all", "Exited 101", "could not compile"]);
    assert!(!desktop.shows("$ bash tools/package.sh"));
    // A job that runs keeps the line of its start.
    desktop.press("Command", "Play Game");
    command.name = "Play Game".into();
    let save = floor.save_command(Some(id(1)), command);
    save.recv().unwrap().unwrap();
    desktop.frame();
    desktop.sees(&["$ cargo run --features debug"]);
}

#[test]
fn an_unknown_part_of_the_project_is_not_other() {
    type Change = fn(&mut Usage, bool);
    let changes: [Change; 4] = [
        |usage, known| usage.cpu = known.then_some(0.0),
        |usage, known| usage.memory = known.then_some(0),
        |usage, known| usage.gpu = known.then_some(0.0),
        |usage, known| usage.gpu_memory = known.then_some(0),
    ];
    for change in changes {
        let picture = |known| {
            let mut view = station::utilization();
            change(&mut view.project, known);
            let (_, desktop) = load(view);
            // The use of the complete computer stays.
            desktop.sees(&["52%", "16.7 / 31 GB", "51%", "3.4 / 8 GB"]);
            assert!(!desktop.shows("Unavailable"));
            format!("{:?}", desktop.app.ui.canvas)
        };
        assert_ne!(picture(false), picture(true));
    }
}
