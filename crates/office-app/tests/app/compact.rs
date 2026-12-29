//! The windows at the size of a small window beside others.

use office_app::input::Key;
use office_app::ui::canvas::{Color, Draw, Point, Rect};
use office_app::ui::jobs::Jobs;
use office_app::ui::prop::Page;
use office_app::ui::utilization::Utilization;
use office_core::ids::{AgentId, JobId};
use office_core::machine::{MachineStatus, MachineView};
use office_core::repository::GitHub;
use office_sim::map::PropKind;

use crate::common::{agent_id, station};
use crate::desktop::{CELL, Desktop, PROJECT, floor};
use crate::machines::{call, install, toaster};
use crate::printer::Files;

const TEAM: [&str; 5] = ["Mark", "Emma", "Sunny", "Robert", "Clank"];
const NOON: i64 = 43_200;
const COMMIT: &str = "Auto-reopen active floors and resume Working agents after restart";
/// The sizes of the Office. One window covers it, below the tabs.
const SIZES: [(i32, i32); 5] = [(400, 300), (420, 320), (460, 340), (520, 380), (560, 400)];
const NARROW: [(i32, i32); 2] = [(400, 300), (460, 340)];
/// The height of the visible part of a glyph.
const GLYPH: f32 = 12.0;

fn resize(desktop: &mut Desktop, size: (i32, i32)) {
    desktop.size = size;
    desktop.frame();
}

fn station_floor(page: Page, size: (i32, i32)) -> Desktop {
    let floor = floor(1, PROJECT, &TEAM);
    station::add_commands(&floor, NOON);
    station::add_jobs(&floor, NOON);
    station::add_repository(&floor, NOON);
    floor.set_utilization(station::utilization());
    floor.set_github(Ok(GitHub::Connected(station::github(NOON))));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    resize(&mut desktop, size);
    desktop.app.show(page);
    desktop.frame();
    desktop.wait(0.1);
    desktop
}

fn rack(size: (i32, i32)) -> Desktop {
    station_floor(Page::ServerRack(Jobs::default()), size)
}

fn git(size: (i32, i32)) -> Desktop {
    station_floor(Page::Git(Box::default()), size)
}

fn printer(size: (i32, i32)) -> (Files, Desktop) {
    let files = Files::new();
    let long = "a-very-long-name-of-a-report-with-many-words-and-numbers-2026.md";
    files.present(1, long, "# Report\n\nThe text.\n", NOON - 300);
    files.present(2, "notes.md", "# Notes\n\nAll tests passed.\n", NOON - 200);
    files.picture(1, "room.png", (640, 360), NOON - 100);
    files.present(2, "run.log", "All tests passed.\n", NOON - 50);
    let mut desktop = files.desktop();
    desktop.open_printer();
    resize(&mut desktop, size);
    desktop.settle();
    (files, desktop)
}

fn machine(size: (i32, i32), change: impl FnOnce(&mut MachineView)) -> Desktop {
    let floor = floor(1, PROJECT, &TEAM);
    let mut machine = toaster();
    machine.calls = vec![
        call("clean", Some(1), "Clean."),
        call("toast", None, "{\n  \"burnt\": true\n}"),
    ];
    change(&mut machine);
    let kind = PropKind::Machine(machine.id.clone(), machine.bay.unwrap());
    install(&floor, machine);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&kind);
    resize(&mut desktop, size);
    desktop
}

fn is_inside(area: Rect, outer: Rect) -> bool {
    area.x >= outer.x
        && area.y >= outer.y
        && area.right() <= outer.right()
        && area.bottom() <= outer.bottom()
}

/// The glyphs of the window and of the tabs. The room is behind the last fill below the tabs.
fn glyphs(desktop: &Desktop) -> Vec<(char, Point)> {
    let screen = Rect::at(0, 0, desktop.size.0, desktop.size.1);
    let top = desktop.app.ui.title_height() as f32;
    let window = Rect {
        y: top,
        height: screen.height - top,
        ..screen
    }
    .shrink(desktop.app.ui.border as f32);
    let commands = &desktop.app.ui.canvas.commands;
    let start = commands.iter().rposition(
        |command| matches!(command, Draw::Fill { area, .. } if is_inside(window, *area)),
    );
    let mut clip = screen;
    let mut found = Vec::new();
    for command in &commands[start.expect("the window covers the room")..] {
        match command {
            Draw::Clip(area) => clip = area.unwrap_or(screen),
            Draw::Glyph { glyph, at, .. } if *glyph != ' ' => {
                let area = Rect::new(at.x, at.y, CELL, GLYPH);
                if clip.overlaps(&area) {
                    found.push((*glyph, *at));
                }
            }
            _ => {}
        }
    }
    found
}

/// All controls and texts are in the window, and none covers a part of another one.
fn check(desktop: &Desktop, name: &str) {
    let (width, height) = desktop.size;
    let case = Rect::at(0, 0, width, height);
    let controls = &desktop.app.ui.controls;
    assert!(controls.iter().any(|it| it.name == "X"), "{name}: no X");
    for (i, one) in controls.iter().enumerate() {
        let label = format!("{name} {width}x{height}: {} {:?}", one.name, one.item);
        assert!(!one.area.is_empty(), "{label} is empty");
        assert!(is_inside(one.area, case), "{label}: {:?}", one.area);
        for other in &controls[i + 1..] {
            let is_apart = !one.area.overlaps(&other.area);
            let is_nested = is_inside(one.area, other.area) || is_inside(other.area, one.area);
            assert!(
                is_apart || is_nested,
                "{label} {:?} and {} {:?} {:?}",
                one.area,
                other.name,
                other.item,
                other.area
            );
        }
    }
    let glyphs = glyphs(desktop);
    for (i, (glyph, at)) in glyphs.iter().enumerate() {
        let area = Rect::new(at.x, at.y, CELL, GLYPH);
        assert!(
            area.x >= case.x && area.right() <= case.right(),
            "{name} {width}x{height}: {glyph} at {at:?} is outside"
        );
        for (other, place) in &glyphs[i + 1..] {
            // Bold text draws a glyph two times.
            let is_same = glyph == other && at.y == place.y;
            let is_apart = (at.x - place.x).abs() >= CELL - 1.0 || (at.y - place.y).abs() >= GLYPH;
            assert!(
                is_same || is_apart,
                "{name} {width}x{height}: {glyph} {at:?} and {other} {place:?} in\n{}",
                desktop.text()
            );
        }
    }
}

fn offers(desktop: &Desktop, name: &str, wanted: &[&str]) {
    for control in wanted {
        assert!(
            desktop.offers(control),
            "{name} {:?}: no {control}",
            desktop.size
        );
    }
}

#[test]
fn the_rack_fits() {
    for size in SIZES {
        let mut desktop = rack(size);
        check(&desktop, "list");
        offers(
            &desktop,
            "list",
            &["+ Add", "Command", "Job", "Start command", "Stop command"],
        );
        desktop.press("Job", "");
        check(&desktop, "job");
        offers(&desktop, "job", &["< Jobs"]);
        desktop.press("< Jobs", "");
        desktop.press("Command", "Start Web App");
        check(&desktop, "command");
        desktop.press("Edit", "");
        check(&desktop, "form");
        let form = [
            "Name",
            "Description",
            "Command",
            "Folder",
            "Load",
            "GPU",
            "Priority",
            "Timeout",
            "Delete...",
            "Cancel",
            "Save",
        ];
        offers(&desktop, "form", &form);
    }
}

#[test]
fn the_load_fits() {
    for size in SIZES {
        let desktop = station_floor(Page::Utilization(Utilization::default()), size);
        check(&desktop, "load");
        offers(&desktop, "load", &["Scan disk"]);
        desktop.sees(&["52%", "16.7 / 31 GB", "3.4 / 8 GB", "Processes", "2.1 GB"]);
    }
}

#[test]
fn the_repository_fits() {
    for size in SIZES {
        let mut desktop = git(size);
        check(&desktop, "commits");
        offers(&desktop, "commits", &["Commits", "GitHub", "Sync", "Push"]);
        desktop.press("Commit", COMMIT);
        desktop.wait(0.1);
        check(&desktop, "commit");
        desktop.sees(&["crates/office-app/src/app.rs", "+41"]);
        desktop.press("GitHub", "");
        desktop.wait(0.1);
        check(&desktop, "github");
        offers(
            &desktop,
            "github",
            &["Refresh", "Pull requests", "CI", "Releases"],
        );
        desktop.sees(&["Office 2"]);
    }
}

#[test]
fn the_printer_fits() {
    for size in SIZES {
        let (_files, mut desktop) = printer(size);
        check(&desktop, "files");
        for name in ["run.log", "room.png", "notes.md"] {
            desktop.show_file(name);
            check(&desktop, name);
            offers(&desktop, name, &["Delete...", "Copy path", "Keep"]);
            desktop.press("Delete...", "");
            check(&desktop, "question");
            offers(&desktop, "question", &["Cancel", "Yes, delete"]);
            desktop.press("Cancel", "");
            if desktop.offers("< Files") {
                desktop.press("< Files", "");
            }
        }
        let long = desktop.items("File").last().unwrap().to_string();
        desktop.show_file(&long);
        check(&desktop, "long name");
    }
}

#[test]
fn a_machine_fits() {
    for size in SIZES {
        let mut desktop = machine(size, |_| {});
        check(&desktop, "calls");
        offers(&desktop, "calls", &["Tab", "Refresh", "Revoke approval"]);
        for (tab, row, item, wanted) in [
            ("Calls", "Call", "clean", None),
            ("Tools", "Tool", "toast", Some("Run test")),
            ("Secrets", "Secret", "BAKERY_TOKEN", Some("Remove")),
        ] {
            desktop.press("Tab", tab);
            check(&desktop, tab);
            desktop.press(row, item);
            check(&desktop, item);
            offers(&desktop, item, wanted.as_slice());
            let back = format!("< {tab}");
            if desktop.offers(&back) {
                desktop.press(&back, "");
            }
        }
        let error = "The program of the machine ended with exit code 1.";
        let failed = machine(size, |machine| {
            machine.status = MachineStatus::Failed(error.into());
        });
        check(&failed, "failed");
        offers(&failed, "failed", &["Start again", "Revoke approval"]);
        failed.sees(&["exit code 1."]);
    }
}

/// Go to the details and back with the button and with Escape. The next Escape closes the window.
fn goes_back(desktop: &mut Desktop, (row, item): (&str, &str), back: &str) {
    assert!(!desktop.offers(back));
    for uses_key in [false, true] {
        desktop.press(row, item);
        assert!(
            desktop.offers(back) && desktop.items(row).is_empty(),
            "{back}"
        );
        if uses_key {
            desktop.key(Key::KEY_ESCAPE);
        } else {
            desktop.press(back, "");
        }
        assert!(!desktop.offers(back) && desktop.offers(row), "{back}");
    }
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.has_window(), "{back}");
}

#[test]
fn a_narrow_window_shows_the_list_or_the_details() {
    for size in NARROW {
        goes_back(&mut rack(size), ("Command", "Play Game"), "< Jobs");
        goes_back(&mut rack(size), ("Job", ""), "< Jobs");
        let (_files, mut desktop) = printer(size);
        goes_back(&mut desktop, ("File", "notes.md"), "< Files");
        let mut desktop = machine(size, |_| {});
        goes_back(&mut desktop, ("Call", "clean"), "< Calls");
        for (tab, row, back) in [
            ("Tools", "Tool", "< Tools"),
            ("Secrets", "Secret", "< Secrets"),
        ] {
            let mut desktop = machine(size, |_| {});
            desktop.press("Tab", tab);
            goes_back(&mut desktop, (row, ""), back);
        }
    }
}

/// The color of the first glyph of each row. The selected row has another one.
fn row_colors(desktop: &Desktop, row: &str) -> Vec<Color> {
    let controls = desktop.app.ui.controls.iter();
    let rows = controls.filter(|control| control.name == row);
    let color = |area: Rect| {
        let mut commands = desktop.app.ui.canvas.commands.iter().rev();
        commands.find_map(|command| match command {
            Draw::Glyph { at, color, .. } if area.contains(*at) => Some(*color),
            _ => None,
        })
    };
    rows.map(|control| color(control.area).expect("a text in the row"))
        .collect()
}

/// Escape leaves the details while one of their fields has the focus. The keys are then for the list.
fn keys_select_after_escape(desktop: &mut Desktop, (row, item): (&str, &str), field: &str) {
    desktop.press(row, item);
    desktop.settle();
    desktop.press(field, "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.offers(row) && !desktop.offers(field), "{field}");
    let before = row_colors(desktop, row);
    desktop.key(Key::KEY_DOWN);
    assert_ne!(before, row_colors(desktop, row), "{row}");
}

// Each test opens the first row, so that there is one below it.

#[test]
fn the_keys_select_a_job_after_escape_from_its_output() {
    let job = ("Job", "python3 tools/render_sprites.py --room rack");
    keys_select_after_escape(&mut rack(NARROW[0]), job, "Output");
}

#[test]
fn the_keys_select_a_command_after_escape_from_its_output() {
    let command = ("Command", "Play Game");
    keys_select_after_escape(&mut rack(NARROW[0]), command, "Output");
}

#[test]
fn the_keys_select_a_file_after_escape_from_its_text() {
    let (_files, mut desktop) = printer(NARROW[0]);
    keys_select_after_escape(&mut desktop, ("File", "run.log"), "Preview");
}

#[test]
fn the_keys_select_a_tool_after_escape_from_its_arguments() {
    let mut desktop = machine(NARROW[0], |_| {});
    desktop.press("Tab", "Tools");
    let field = "Arguments (a JSON object)";
    keys_select_after_escape(&mut desktop, ("Tool", "toast"), field);
}

#[test]
fn the_keys_select_a_secret_after_escape_from_its_value() {
    let mut desktop = machine(NARROW[0], |_| {});
    desktop.press("Tab", "Secrets");
    keys_select_after_escape(&mut desktop, ("Secret", "TOASTER_KEY"), "New value");
}

#[test]
fn both_ways_back_forget_a_secret_that_is_not_saved() {
    for uses_key in [false, true] {
        let mut desktop = machine(NARROW[0], |_| {});
        desktop.press("Tab", "Secrets");
        desktop.press("Secret", "TOASTER_KEY");
        desktop.press("New value", "");
        desktop.write("not-saved");
        assert!(desktop.offers("Save"));
        if uses_key {
            desktop.key(Key::KEY_ESCAPE);
        } else {
            desktop.press("< Secrets", "");
        }
        desktop.press("Secret", "TOASTER_KEY");
        assert!(!desktop.offers("Save"), "{uses_key}");
    }
}

#[test]
fn a_link_opens_the_details_in_a_narrow_window() {
    let (agent, job): (AgentId, JobId) = (agent_id(5), JobId::new(4).unwrap());
    let desktop = station_floor(Page::ServerRack(Jobs::at(agent, job)), NARROW[0]);
    desktop.sees(&["Clank, job #4 queued 31.0s"]);
    assert!(desktop.offers("< Jobs"));
}

#[test]
fn a_saved_command_shows_its_details_in_a_narrow_window() {
    let mut desktop = rack(NARROW[0]);
    desktop.press("Command", "Start Web App");
    desktop.press("Edit", "");
    desktop.press("Name", "");
    desktop.write(" 2");
    desktop.press("Save", "");
    desktop.frame();
    assert!(!desktop.shows("Edit command"));
    desktop.sees(&["Start Web App 2", "Serve the web app on this computer."]);
    offers(&desktop, "command", &["< Jobs", "Edit"]);
}
