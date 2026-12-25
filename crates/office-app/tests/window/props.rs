//! The things in the room.

use crate::screen::*;
use crate::world::*;
use office_core::api::AgentForm;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::thread::sleep;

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

#[test]
fn a_file_of_an_agent_opens_from_the_printer() {
    let (world, screen, _app) = office(&[form("Boss", Harness::Agy, None)]);
    let opened = world.path("opened");
    let script = format!("#!/bin/sh\nprintf %s \"$1\" > '{}'\n", opened.display());
    world.install("xdg-open", &script);
    let mcp = wake_boss(&world, &screen, Harness::Agy);
    let file = world.project().join("notes.txt");
    fs::write(&file, "Some notes\n").unwrap();
    mcp.ok("attach_files", json!({"paths": [file]}));
    screen.click(PRINTER);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("printer");
    screen.click(OPEN_FILE);
    until("the default application starts", || {
        let path = fs::read_to_string(&opened).ok()?;
        (Path::new(&path) == file).then_some(())
    });
}

#[test]
fn the_user_stops_a_job_at_the_rack() {
    let (world, screen, _app) = office(&[form("Boss", Harness::Copilot, None)]);
    let mcp = wake_boss(&world, &screen, Harness::Copilot);
    mcp.ok("background_start", json!({"argv": ["sleep", "100"]}));
    let jobs = || mcp.ok("background_list", json!({})).to_string();
    assert!(jobs().contains("running"), "{}", jobs());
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

#[test]
fn a_retro_goes_on_while_the_user_is_on_another_floor() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (alpha, beta) = (world.project(), world.add_project("beta"));
    prepare(&world, &beta, false);
    let boss = form("Boss", Harness::Claude, None);
    let ada = form("Ada", Harness::Copilot, Some(AgentId::new(1).unwrap()));
    prepare_team(&world, &alpha, &[boss, ada]);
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
    change_floor(&mut screen, "beta - Office", "retro-elevator");

    let combine = "You combine the notes of the team retro";
    assert!(!transcript(&world, &alpha).contains(combine));
    fs::remove_file(world.path("fake/hold")).unwrap();
    wait_transcript(&world, &alpha, &format!("Echo: {combine}"));
    assert!(!agent_transcript(&world, &alpha, 2).contains(combine));

    change_floor(&mut screen, TITLE, "retro-back");
    screen.click(COFFEE_TABLE);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("retro-end");
}
