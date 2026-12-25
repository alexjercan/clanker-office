//! The start, the end, and the state on the disk.

use crate::screen::*;
use crate::world::*;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::state::StateFolder;
use serde_json::{Value, json};
use std::fs;
use std::process::{Command, Stdio};
use std::thread::sleep;

const IMPORT: (u32, u32) = (724, 339);
const REPAIR: (u32, u32) = (724, 386);

#[test]
fn the_state_of_version_1_is_imported_after_a_click() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    world.shutdown();
    let project = world.project().canonicalize().unwrap();
    let old = StateFolder::create(world.folders().old_floor(&project)).unwrap();
    let state = json!({
        "agents": [{
            "id": 1, "parentId": 0, "desk": 1, "avatar": 2, "collapsed": false, "name": "Old Ada",
            "provider": "claude", "model": "opus", "thinking": "high", "compactThreshold": 0,
            "autoClaimTodos": false, "toolSerial": 0,
            "transcript": "\u{1e}You: Hello\u{1f}1700000000\u{1e}Agent: Hi",
            "initialPrompt": {"text": "Lead.", "revision": 1, "appliedRevision": 1},
            "skills": [], "detachedFiles": {}, "presentedFiles": {}, "session": false,
        }],
        "version": 1, "selected": 1, "lastId": 1, "lastMessage": 0,
        "todos": {"last_id": 0, "collapsed": false, "tasks": []}, "promptPresets": [],
    });
    let state = state.to_string();
    old.replace("agents.json", state.as_bytes()).unwrap();

    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window("Office$");
    sleep(QUIET);
    screen.save("import");
    assert!(!world.state(&project).join("floor.json").exists());
    screen.click(IMPORT);
    screen.find_window(TITLE);
    screen.wait_room();
    send(&screen, 1, "New");
    wait_transcript(&world, &project, "Echo: New");
    sleep(MOMENT);
    screen.save("import-after");
    end(&world, &mut app);
    assert_eq!(fs::read(old.file("agents.json")).unwrap(), state.as_bytes());

    // It asks one time only.
    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
}

#[test]
fn a_damaged_office_is_repaired_after_a_click() {
    let (mut world, _screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    end(&world, &mut app);
    let file = world.state(&world.project()).join("floor.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["agents"][0]["desk"] = json!(99);
    let bad = state.to_string();
    fs::write(&file, &bad).unwrap();

    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window("Office$");
    sleep(QUIET);
    screen.save("repair");
    assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    screen.click(REPAIR);
    screen.find_window(TITLE);
    screen.wait_room();
    end(&world, &mut app);
    let copies = fs::read_dir(file.parent().unwrap()).unwrap();
    let copy = copies
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_str().unwrap().contains("floor.json.damaged-"));
    assert_eq!(fs::read_to_string(copy.unwrap()).unwrap(), bad);
    world.start();
    let ada = AgentId::new(1).unwrap();
    assert_eq!(world.open().agent(ada).summary.name, "Ada");
}

#[test]
fn the_close_button_saves_all_and_stops_all() {
    let team = [
        form("Boss", Harness::Claude, None),
        form("Ada", Harness::Codex, None),
    ];
    let (mut world, mut screen, mut app) = office(&team);
    let manager = Command::new("openbox")
        .args(["--sm-disable", "--config-file", "/dev/null"])
        .envs([
            ("DISPLAY", screen.display.as_str()),
            ("HOME", "/nonexistent"),
        ])
        .stderr(Stdio::null())
        .spawn();
    let _manager = Running(manager.unwrap());
    sleep(QUIET);
    screen.find_window(TITLE);
    send(&screen, 1, "Hello");
    wait_agent(&world, 1, "Echo: Hello");
    let mcp = world.mcp(Harness::Claude);
    mcp.ok("background_start", json!({"argv": ["sleep", "100"]}));
    mcp.ok("todo_create", json!({"title": "Paint the wall"}));
    leave(&screen);
    // This agent is in a turn, and its computer has a draft.
    send(&screen, 2, "wait");
    wait_agent(&world, 2, "wait");
    screen.write("A draft");
    sleep(MOMENT);
    let left = children(&world);
    for name in ["/bin/claude ", "/bin/codex ", "sleep 100 "] {
        assert!(left.iter().any(|line| line.contains(name)), "{left:?}");
    }
    // The window manager sends the message of the close button.
    screen.xdo(&["windowquit", &screen.window]);
    wait_end(&world, &mut app);

    world.start();
    let floor = world.open();
    let (boss, ada) = (AgentId::new(1).unwrap(), AgentId::new(2).unwrap());
    assert_eq!(floor.replies(boss), ["Echo: Hello"]);
    assert_eq!(floor.prompts(ada), ["wait"]);
    assert_eq!(floor.view().todos.save().tasks.len(), 1);
}
