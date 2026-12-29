//! Agents sleep, wake, go away and return.

use crate::screen::*;
use crate::world::*;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use serde_json::{Value, json};
use std::thread::sleep;

/// The place of the first agent when it sleeps on the sofa.
const SOFA: ((usize, usize), (usize, usize)) = ((630, 340), (100, 80));
const RETURN: (u32, u32) = (347, 217);

fn state(mcp: &Mcp, agent: u32) -> String {
    let list = mcp.ok("list_agents", json!({}));
    let mut agents = list["agents"].as_array().unwrap().iter();
    let found = agents.find(|entry| entry["agent_id"] == agent).unwrap();
    found["state"].as_str().unwrap().to_owned()
}

#[test]
fn an_idle_agent_sleeps_and_wakes_in_the_same_session() {
    let boss = AgentId::new(1);
    let team = [
        form("Boss", Harness::Claude, None),
        form("Ada", Harness::Pi, boss),
        form("Bob", Harness::Copilot, None),
    ];
    let (world, screen, mut app) = office_with(&team, &[("OFFICE_IDLE_SLEEP_SECS", "1")]);
    // The job starts during the turn. After it, the agent can sleep before the job is there.
    let hold = Hold::new(&world);
    send(&screen, 1, "Hello");
    wait_agent(&world, 1, "Hello");
    let job = json!({"description": "Keep the first floor busy", "argv": ["sleep", "100"]});
    let mcp = world.mcp(Harness::Claude);
    mcp.ok("background_start", job);
    drop(hold);
    wait_agent(&world, 1, "Echo: Hello");
    leave(&screen);
    send(&screen, 2, "Remember me");
    wait_agent(&world, 2, "Echo: Remember me");
    leave(&screen);
    send(&screen, 3, "wait");
    wait_agent(&world, 3, "wait");
    let question = json!({"questions": [{"question": "Which color?", "options": ["Red"],
        "allowMultiple": false, "allowFreeform": true}]});
    world.mcp(Harness::Copilot).ok("ask_user", question);
    leave(&screen);

    until("Ada sleeps", || {
        (state(&mcp, 2) == "sleeping").then_some(())
    });
    let runs = |name| runs(&world, name);
    until("the process ends", || (!runs("pi")).then_some(()));
    sleep(QUIET);
    assert!(runs("claude"), "a job keeps its agent awake");
    assert!(runs("copilot"), "a question keeps its agent awake");
    let (place, size) = SOFA;
    let first = screen.area(place, size);
    screen.save("sleep");
    until("the Zzz move", || {
        (screen.area(place, size) != first).then_some(())
    });

    let starts = world.starts(Harness::Pi);
    mcp.ok("send_message", json!({"agent_id": 2, "message": "Wake up"}));
    wait_agent(&world, 2, "Wake up");
    until("Ada works again", || {
        (world.starts(Harness::Pi) == starts + 1).then_some(())
    });
    until("Ada sleeps again", || {
        (state(&mcp, 2) == "sleeping").then_some(())
    });
    send(&screen, 2, "recall");
    wait_agent(&world, 2, "First: Remember me");
    sleep(MOMENT);
    screen.save("sleep-wake");
    end(&world, &mut app);
}

#[test]
fn an_away_lead_has_a_substitute_until_its_return() {
    let boss = AgentId::new(1);
    let team = [
        form("Boss", Harness::Claude, None),
        form("Lead", Harness::Pi, boss),
        form("Ada", Harness::Copilot, AgentId::new(2)),
    ];
    let (world, screen, mut app) = office(&team);
    send(&screen, 1, "Hello");
    wait_agent(&world, 1, "Echo: Hello");
    leave(&screen);
    let mcp = world.mcp(Harness::Claude);
    let agent = |id: u64| -> Value {
        let list = mcp.ok("list_agents", json!({}));
        let agents = list["agents"].as_array().unwrap().clone();
        let found = agents.into_iter().find(|agent| agent["agent_id"] == id);
        found.unwrap_or_else(|| panic!("{list}"))
    };
    world.set(Harness::Pi, "mode", "exit-at-start");
    send(&screen, 2, "Hello");
    until("the lead is away", || {
        (agent(2)["state"] == "away").then_some(())
    });
    until("Ada leads", || (agent(3)["parent_id"] == 1).then_some(()));
    sleep(MOMENT);
    screen.save("away-computer");
    leave(&screen);
    sleep(MOMENT);
    screen.save("away-room");

    world.set(Harness::Pi, "mode", "");
    screen.key("2");
    screen.wait_window();
    screen.click(RETURN);
    until("the lead returns", || {
        (agent(2)["state"] == "idle").then_some(())
    });
    assert_eq!(agent(3)["parent_id"], 2);
    // The refused message is still in the box.
    screen.click(COMPOSER);
    screen.key("Return");
    wait_agent(&world, 2, "Echo: Hello");
    leave(&screen);
    sleep(MOMENT);
    screen.save("away-return");
    end(&world, &mut app);
}
