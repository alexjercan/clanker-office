//! More than one project at a time.

use crate::screen::*;
use crate::world::*;
use office_core::harness::Harness;
use serde_json::json;
use std::fs;
use std::net::TcpStream;
use std::path::Path;
use std::thread::sleep;

#[test]
fn an_agent_works_while_the_user_is_on_another_floor() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (alpha, beta) = (world.project(), world.add_project("beta"));
    // The first one gets the room of floor 1.
    prepare(&world, &alpha, true);
    prepare(&world, &beta, false);
    world.shutdown();
    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("gate");
    screen.key("Return");
    wait_transcript(&world, &alpha, "gate");
    screen.key("Escape");
    screen.wait_bubble(false);

    change_floor(&mut screen, SECOND_RECENT, "beta - Office", "elevator-beta");
    screen.save("beta");
    assert!(!transcript(&world, &alpha).contains("Echo: gate"));
    fs::write(world.path("fake/gate"), "").unwrap();
    wait_transcript(&world, &alpha, "Echo: gate");

    change_floor(&mut screen, FIRST_RECENT, TITLE, "elevator-project");
    screen.key("1");
    screen.wait_window();
    screen.wait_reply();
    screen.save("result");
}

/// The row of the other floor in the directory.
const OTHER_ROW: ((usize, usize), (usize, usize)) = ((90, 100), (380, 60));
const EVICT: (u32, u32) = (117, 447);
const KEEP: (u32, u32) = (747, 447);
const YES_EVICT: (u32, u32) = (838, 447);

/// A program that writes until something stops it.
fn beat(world: &World) -> (std::path::PathBuf, serde_json::Value) {
    let file = world.path("beat");
    let script = "while :; do echo x >> \"$1\"; sleep 0.05; done";
    let job = json!({"description": "Write a heartbeat while the floor is open", "argv": ["sh", "-c", script, "sh", file]});
    (file, job)
}

fn is_alive(file: &Path) -> bool {
    let before = fs::read(file).unwrap_or_default().len();
    sleep(MOMENT);
    fs::read(file).unwrap_or_default().len() > before
}

fn open_directory(screen: &Screen) {
    screen.click(ELEVATOR);
    screen.wait_window();
    sleep(MOMENT);
}

/// Two projects, each with one agent. The app shows the first.
fn two_floors(variables: &[(&str, &str)]) -> (World, Screen, Running) {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (alpha, beta) = (world.project(), world.add_project("beta"));
    prepare_team(&world, &alpha, &[form("Ada", Harness::Claude, None)]);
    prepare_team(&world, &beta, &[form("Bob", Harness::Pi, None)]);
    world.shutdown();
    let mut screen = Screen::new();
    let app = start_with(&world, &screen, variables);
    screen.find_window(TITLE);
    screen.wait_room();
    (world, screen, app)
}

#[test]
fn the_directory_shows_the_work_and_the_question_of_another_floor() {
    let (world, mut screen, mut app) = two_floors(&[]);
    send(&screen, 1, "wait");
    wait_transcript(&world, &world.project(), "wait");
    let mcp = world.mcp(Harness::Claude);
    let (file, job) = beat(&world);
    mcp.ok("background_start", job);
    leave(&screen);
    change_floor(&mut screen, SECOND_RECENT, "beta - Office", "floors-first");
    open_directory(&screen);
    assert!(is_alive(&file), "the job runs on the hidden floor");
    screen.save("floors-work");
    let (place, size) = OTHER_ROW;
    let work = screen.area(place, size);
    mcp.ok(
        "ask_user",
        json!({"questions": [{"question": "Which color?", "options": ["Red"],
        "allowMultiple": false, "allowFreeform": true}]}),
    );
    until("the row changes", || {
        (screen.area(place, size) != work).then_some(())
    });
    sleep(MOMENT);
    screen.save("floors-question");
    // A name of a tool is in the list of its own floor only, and a credential works there only.
    leave(&screen);
    send(&screen, 1, "Hello");
    wait_transcript(&world, &world.path("beta"), "Echo: Hello");
    let other = world.mcp(Harness::Pi);
    assert_ne!(mcp.url, other.url);
    let mixed = Mcp {
        url: other.url.clone(),
        token: mcp.token.clone(),
    };
    let (status, _) = mixed.post(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    assert!(status.contains("401"), "{status}");
    assert!(is_alive(&file));
    end(&world, &mut app);
    assert!(!is_alive(&file), "the job ends with the app");
}

#[test]
fn a_double_click_and_a_number_enter_a_floor() {
    let (_world, mut screen, _app) = two_floors(&[]);
    open_directory(&screen);
    screen.double_click(SECOND_RECENT);
    screen.find_window("beta - Office");
    screen.wait_room();
    // The other floor is on top now, but the numbers stay.
    for (key, title) in [("1", TITLE), ("KP_2", "beta - Office"), ("1", TITLE)] {
        open_directory(&screen);
        screen.key(key);
        screen.find_window(title);
        screen.wait_room();
    }
}

#[test]
fn an_eviction_ends_all_work_of_its_floor_only() {
    let (mut world, mut screen, mut app) = two_floors(&[]);
    send(&screen, 1, "Hello");
    wait_transcript(&world, &world.project(), "Echo: Hello");
    let alpha = world.mcp(Harness::Claude);
    let (file, job) = beat(&world);
    alpha.ok("background_start", job);
    leave(&screen);
    change_floor(&mut screen, SECOND_RECENT, "beta - Office", "evict-first");
    send(&screen, 1, "Hello");
    wait_transcript(&world, &world.path("beta"), "Echo: Hello");
    let beta = world.mcp(Harness::Pi);
    leave(&screen);
    assert!(runs(&world, "claude") && runs(&world, "pi"));

    open_directory(&screen);
    screen.click(FIRST_RECENT);
    sleep(MOMENT);
    screen.click(EVICT);
    sleep(MOMENT);
    screen.save("evict-question");
    screen.click(KEEP);
    sleep(MOMENT);
    assert!(is_alive(&file), "Keep changes nothing");
    screen.click(EVICT);
    sleep(MOMENT);
    screen.click(YES_EVICT);
    let port = |mcp: &Mcp| {
        let host = mcp.url.strip_prefix("http://").unwrap();
        TcpStream::connect(host.split_once('/').unwrap().0).is_ok()
    };
    until("the port closes", || (!port(&alpha)).then_some(()));
    until("the processes end", || {
        (!runs(&world, "claude")).then_some(())
    });
    assert!(!is_alive(&file), "the job stops");
    assert!(runs(&world, "pi"));
    assert!(port(&beta), "the other floor continues");
    sleep(MOMENT);
    screen.save("evict-after");
    let recent = fs::read_to_string(world.folders().app().join("recent.json")).unwrap();
    let recent: serde_json::Value = serde_json::from_str(&recent).unwrap();
    let floors = recent["floors"].as_array().unwrap();
    assert_eq!(floors.len(), 1, "{recent}");
    assert_eq!(floors[0]["floor"], 2, "the number does not change");
    // The lock is free: another office can open the project.
    world.start();
    world.open();
    world.shutdown();
    leave(&screen);
    screen.find_window("beta - Office");
    beta.ok("list_agents", json!({}));

    open_directory(&screen);
    screen.click(EVICT);
    sleep(MOMENT);
    screen.click(YES_EVICT);
    until("the last port closes", || (!port(&beta)).then_some(()));
    screen.find_window("^Office$");
    sleep(MOMENT);
    screen.save("evict-last");
    assert_eq!(children(&world), [""; 0]);
    end(&world, &mut app);
}
