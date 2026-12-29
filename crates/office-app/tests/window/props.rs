//! The things in the room.

use crate::drop::drop_files;
use crate::screen::*;
use crate::world::*;
use office_core::api::AgentForm;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::rack::COMMANDS_FILE;
use office_core::todo::TODOS_FILE;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::thread::sleep;

/// The description in the form of a to-do.
const DESCRIPTION: (u32, u32) = (775, 330);
/// Edit below a to-do, and Add or Save below its form.
const LAST_BUTTON: (u32, u32) = (924, 454);
/// Only a saved to-do has it.
const ADD_SUBTASK: (u32, u32) = (861, 454);

#[test]
fn an_agent_claims_a_todo_of_the_user() {
    let boss = AgentForm {
        auto_claim_todos: true,
        ..form("Boss", Harness::Claude, None)
    };
    let (world, screen, _app) = office(&[boss]);
    screen.click(WHITEBOARD);
    screen.wait_window();
    screen.click(NEW_TODO);
    screen.write("Paint the wall");
    screen.key("Return");
    let claimed = "Clanker automatically claimed project to-do #1 for you.";
    wait_transcript(&world, &world.project(), claimed);
    let list = world.mcp(Harness::Claude).ok("todo_list", json!({}));
    let list = list.to_string();
    assert!(
        list.contains("Paint the wall") && list.contains("in_progress"),
        "{list}"
    );
    sleep(MOMENT);
    screen.save("whiteboard");
}

/// The user adds a to-do with a file, reads it, and changes it.
#[test]
fn a_todo_has_a_file_and_the_user_edits_it() {
    let (world, screen, _app) = office(&[]);
    let notes = world.path("notes.md");
    fs::write(&notes, "# Notes").unwrap();
    let wait_todo = |title: &str| {
        until(title, || {
            let path = world.state(&world.project()).join(TODOS_FILE);
            let file: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            let todo = file["tasks"][0].clone();
            (todo["title"] == title).then_some(todo)
        })
    };
    screen.click(WHITEBOARD);
    screen.wait_window();
    screen.click(NEW_TODO);
    screen.write("Paint");
    drop_files(&screen, DESCRIPTION, &[&notes]);
    sleep(MOMENT);
    screen.save("todo-form");
    screen.click(LAST_BUTTON);
    let added = wait_todo("Paint");
    assert_eq!(added["files"][0]["name"], "notes.md", "{added}");
    // The form closes later than the to-do is on the disk. Until then, its buttons do nothing.
    screen.wait_button("the form closes after its save", ADD_SUBTASK);
    screen.save("todo-view");
    screen.click(LAST_BUTTON);
    sleep(MOMENT);
    screen.key("Tab");
    screen.write(" it");
    screen.key("Return");
    let changed = wait_todo("Paint it");
    assert_eq!(changed["files"], added["files"]);
    assert_eq!(changed["description"], added["description"]);
}

#[test]
fn the_user_stops_a_job_at_the_rack() {
    let (world, screen, _app) = office(&[form("Boss", Harness::Copilot, None)]);
    let mcp = wake_boss(&world, &screen, Harness::Copilot);
    mcp.ok(
        "background_start",
        json!({"description": "Keep a Rack job running", "argv": ["sleep", "100"]}),
    );
    let jobs = || mcp.ok("background_list", json!({})).to_string();
    until("the Rack job starts", || {
        jobs().contains("running").then_some(())
    });
    screen.click(RACK);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("rack");
    screen.click(STOP_JOB);
    until("the job stops", || {
        (!jobs().contains("running")).then_some(())
    });
    sleep(MOMENT);
    screen.save("rack-stopped");
}

/// The user saves a command of the project, starts it, and stops it.
#[test]
fn the_user_runs_a_command_at_the_rack() {
    let (world, screen, _app) = office(&[]);
    let started = world.project().join("started");
    fs::write(
        world.project().join("serve.sh"),
        "echo $$ > started\nexec sleep 100\n",
    )
    .unwrap();
    screen.click(RACK);
    screen.wait_window();
    screen.click(ADD_COMMAND);
    sleep(MOMENT);
    screen.write("Serve");
    screen.key("Tab");
    screen.write("Serve the page");
    screen.key("Tab");
    screen.write("sh serve.sh");
    sleep(MOMENT);
    screen.save("rack-form");
    screen.click(SAVE_COMMAND);
    until("the command is saved", || {
        let file = fs::read_to_string(world.state(&world.project()).join(COMMANDS_FILE)).ok()?;
        file.contains("serve.sh").then_some(())
    });
    // The file can be there some time before the window has the row.
    sleep(MOMENT);
    screen.click(BACK_TO_JOBS);
    until("the button starts", || {
        let [red, green, _] = screen.pixel(FIRST_COMMAND);
        (green > red.saturating_add(60)).then_some(())
    });
    screen.click(FIRST_COMMAND);
    let process = until("the command runs", || {
        let text = fs::read_to_string(&started).ok()?;
        text.trim().parse::<u32>().ok()
    });
    let runs = || Path::new(&format!("/proc/{process}")).exists();
    assert!(runs());
    until("the button stops", || {
        let [red, green, _] = screen.pixel(FIRST_COMMAND);
        (red > 200 && red >= green).then_some(())
    });
    screen.save("rack-command");
    screen.click(FIRST_COMMAND);
    until("the command stops", || (!runs()).then_some(()));
    sleep(MOMENT);
    screen.save("rack-command-stopped");
}

#[test]
fn a_retro_goes_on_while_the_user_is_on_another_floor() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (alpha, beta) = (world.project(), world.add_project("beta"));
    // The first one gets the room of floor 1.
    let boss = form("Boss", Harness::Claude, None);
    let ada = form("Ada", Harness::Copilot, Some(AgentId::new(1).unwrap()));
    prepare_team(&world, &alpha, &[boss, ada]);
    prepare(&world, &beta, false);
    world.shutdown();
    fs::write(world.path("fake/hold"), "").unwrap();
    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    screen.click(COFFEE_TABLE);
    screen.wait_window();
    screen.click(RETRO_TAB);
    sleep(MOMENT);
    screen.click(START_RETRO);
    let question = "Quick friendly team retro at the coffee table";
    for agent in [1, 2] {
        until("the agent has the question", || {
            agent_transcript(&world, &alpha, agent)
                .contains(question)
                .then_some(())
        });
    }
    sleep(MOMENT);
    screen.save("retro");
    screen.key("Escape");
    screen.wait_room();
    change_floor(
        &mut screen,
        SECOND_RECENT,
        "beta - Office",
        "retro-elevator",
    );

    let combine = "You combine the notes of the team retro";
    assert!(!transcript(&world, &alpha).contains(combine));
    fs::remove_file(world.path("fake/hold")).unwrap();
    wait_transcript(&world, &alpha, &format!("Echo: {combine}"));
    assert!(!agent_transcript(&world, &alpha, 2).contains(combine));

    change_floor(&mut screen, FIRST_RECENT, TITLE, "retro-back");
    screen.click(COFFEE_TABLE);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("retro-end");
}
