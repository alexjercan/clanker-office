//! The machines of a project.

use crate::screen::*;
use crate::world::*;
use office_core::harness::Harness;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::thread::sleep;

const MACHINE_SOURCE: &str = include_str!("../../../office-machines/tests/fixtures/machine.py");
const REFUSE: (u32, u32) = (663, 447);
/// The buttons of the inspector of an approved machine.
const REVOKE: (u32, u32) = (746, 38);
const SECRETS: (u32, u32) = (597, 38);
const SECRET_VALUE: (u32, u32) = (660, 213);
/// The button of the banner.
const RESTART: (u32, u32) = (624, 446);

#[test]
fn a_machine_starts_after_approve_and_gives_its_tools() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let project = world.project();
    prepare(&world, &project, true);
    world.shutdown();
    // The program says when it starts.
    let source = concat!(
        "import pathlib\npathlib.Path('started').touch()\n",
        include_str!("../../../office-machines/tests/fixtures/machine.py")
    );
    fs::write(project.join("machine.py"), source).unwrap();
    fs::create_dir(project.join(".office")).unwrap();
    let machines = json!({"version": 1, "machines": [
        {"id": "tests", "command": "python3", "args": ["machine.py"]}
    ]});
    fs::write(project.join(".office/machines.json"), machines.to_string()).unwrap();

    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    // The window opens by itself. Its buttons need a moment.
    sleep(QUIET);
    screen.save("approval");
    assert!(!project.join("started").exists(), "no start before Approve");
    screen.click(APPROVE);
    until("the machine starts", || {
        project.join("started").exists().then_some(())
    });
    screen.wait_room();
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("Hello");
    screen.key("Return");
    wait_transcript(&world, &project, "Echo: Hello");
    let echo = until("the tool is in the list", || {
        let list = world.mcp(Harness::Pi).rpc("tools/list", json!({}));
        let tools = list["tools"].as_array().unwrap();
        let mut names = tools.iter().map(|tool| tool["name"].as_str().unwrap());
        names.find(|name| name.ends_with("echo")).map(str::to_owned)
    });
    screen.save("machine");

    // The inspector shows a call at once.
    screen.key("Escape");
    screen.wait_bubble(false);
    screen.click(MACHINE);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("inspector-idle");
    let (place, size) = CONTENT;
    let idle = screen.area(place, size);
    let mcp = world.mcp(Harness::Pi);
    assert_eq!(mcp.ok(&echo, json!({"slices": 2})), json!({"slices": 2}));
    until("the call is in the inspector", || {
        (screen.area(place, size) != idle).then_some(())
    });
    sleep(MOMENT);
    screen.save("inspector-call");

    // The tickets are always there, in the bay before it.
    screen.key("Escape");
    screen.wait_room();
    screen.click(TICKETS);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("inspector-tickets");
}

/// A project with one machine. Its first line tells that it runs.
fn add_machine(project: &Path, source: &str, more: serde_json::Value) {
    let source = format!("import pathlib\npathlib.Path('started').touch()\n{source}");
    fs::write(project.join("machine.py"), source).unwrap();
    fs::create_dir(project.join(".office")).unwrap();
    let mut machine = json!({"id": "tests", "command": "python3", "args": ["machine.py"]});
    let fields = more.as_object().unwrap().clone();
    machine.as_object_mut().unwrap().extend(fields);
    let machines = json!({"version": 1, "machines": [machine]});
    fs::write(project.join(".office/machines.json"), machines.to_string()).unwrap();
}

fn tools(mcp: &Mcp) -> Vec<String> {
    let list = mcp.rpc("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap().iter();
    tools
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}

fn has(mcp: &Mcp, end: &str) -> Option<String> {
    tools(mcp).into_iter().find(|name| name.ends_with(end))
}

fn open(world: &World, project: &Path) -> (Screen, Running) {
    let mut screen = Screen::new();
    let app = start(world, &screen);
    let name = project.file_name().unwrap().to_str().unwrap();
    screen.find_window(&format!("{name} - Office"));
    sleep(QUIET);
    (screen, app)
}

#[test]
fn only_the_approved_program_starts() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let project = world.project();
    prepare(&world, &project, true);
    world.shutdown();
    add_machine(&project, MACHINE_SOURCE, json!({}));
    let started = project.join("started");
    let wait_start = || {
        until("the machine starts", || started.exists().then_some(()));
        fs::remove_file(&started).unwrap();
    };

    // Refuse. The prop asks again.
    let (screen, mut app) = open(&world, &project);
    screen.click(REFUSE);
    screen.wait_room();
    sleep(QUIET);
    assert!(!started.exists(), "refused");
    screen.save("machine-refused");
    screen.click(MACHINE);
    screen.wait_window();
    sleep(QUIET);
    screen.save("machine-again");
    screen.click(APPROVE);
    wait_start();
    end(&world, &mut app);

    // The approval stays for the same program only.
    let (screen, mut app) = open(&world, &project);
    screen.wait_room();
    wait_start();
    end(&world, &mut app);
    let mut source = fs::read_to_string(project.join("machine.py")).unwrap();
    source.push_str("# changed\n");
    fs::write(project.join("machine.py"), source).unwrap();
    let (screen, mut app) = open(&world, &project);
    screen.save("machine-changed");
    assert!(!started.exists(), "a changed program");
    screen.click(APPROVE);
    wait_start();
    screen.wait_room();

    let mcp = wake_boss(&world, &screen, Harness::Pi);
    until("the tool is in the list", || has(&mcp, "echo"));
    screen.click(MACHINE);
    screen.wait_window();
    sleep(MOMENT);
    screen.save("machine-revoke");
    screen.click(REVOKE);
    until("the tool is gone", || {
        has(&mcp, "echo").is_none().then_some(())
    });
    until("the program ends", || {
        let left = children(&world);
        (!left.iter().any(|line| line.contains("machine.py"))).then_some(())
    });
    end(&world, &mut app);
    let (screen, _app) = open(&world, &project);
    screen.save("machine-revoked");
    assert!(!started.exists(), "a revoked program");
}

const TOKEN: &str = "s3cret-value-of-the-user";

/// All files below a folder with this text.
fn files_with(folder: &Path, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            found.extend(files_with(&path, text));
        } else if String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(text) {
            found.push(path.file_name().unwrap().to_str().unwrap().to_owned());
        }
    }
    found
}

#[test]
fn a_secret_reaches_only_its_program() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let project = world.project();
    prepare(&world, &project, true);
    world.shutdown();
    // The program proves that it has the value.
    let proof = "import hashlib, os\nvalue = os.environ.get('SERVICE_TOKEN', '')\n\
                 pathlib.Path('proof').write_text(hashlib.sha256(value.encode()).hexdigest())\n";
    let source = format!("{proof}{MACHINE_SOURCE}");
    add_machine(&project, &source, json!({"secrets": ["SERVICE_TOKEN"]}));
    let (screen, mut app) = open(&world, &project);
    screen.save("secret-approval");
    screen.click(APPROVE);
    screen.wait_room();
    let mcp = wake_boss(&world, &screen, Harness::Pi);
    screen.click(MACHINE);
    screen.wait_window();
    sleep(MOMENT);
    screen.click(SECRETS);
    sleep(MOMENT);
    screen.save("secret-empty");
    screen.click(SECRET_VALUE);
    screen.write(TOKEN);
    sleep(MOMENT);
    screen.save("secret-typed");
    screen.key("Return");
    let wanted = office_core::state::sha256_hex(TOKEN.as_bytes());
    until("the program has the secret", || {
        let proof = fs::read_to_string(project.join("proof")).ok()?;
        (proof == wanted).then_some(())
    });
    let tool = until("the tool is back", || has(&mcp, "secret"));
    let answer = mcp.call(&tool, json!({})).to_string();
    assert!(
        answer.contains("The token is") && !answer.contains(TOKEN),
        "{answer}"
    );
    sleep(MOMENT);
    screen.save("secret-saved");
    end(&world, &mut app);
    assert_eq!(files_with(&project, TOKEN), [""; 0]);
    let own = [
        ("state", true),
        ("config", false),
        ("home", false),
        ("fake", false),
        ("tmp", false),
    ];
    for (folder, is_store) in own {
        let folder = world.path(folder);
        let expected: &[&str] = if is_store {
            &["machine-secrets.json"]
        } else {
            &[]
        };
        let found = if folder.exists() {
            files_with(&folder, TOKEN)
        } else {
            Vec::new()
        };
        assert_eq!(found, expected);
    }
}

#[test]
fn new_tools_offer_a_restart_and_stay_on_their_floor() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (project, beta) = (world.project(), world.add_project("beta"));
    prepare(&world, &beta, true);
    prepare_team(&world, &project, &[form("Boss", Harness::Claude, None)]);
    world.shutdown();
    add_machine(&project, MACHINE_SOURCE, json!({}));
    let (mut screen, mut app) = open(&world, &project);
    screen.click(APPROVE);
    screen.wait_room();
    let mcp = wake_boss(&world, &screen, Harness::Claude);
    let echo = until("the tool is in the list", || has(&mcp, "echo"));
    let grow = has(&mcp, "grow").unwrap();
    let starts = world.starts(Harness::Claude);
    mcp.ok(&grow, json!({}));
    // A new list for this agent would end the offer.
    sleep(QUIET);
    screen.save("banner");
    assert_eq!(
        world.starts(Harness::Claude),
        starts,
        "no restart without the user"
    );
    screen.click(RESTART);
    until("the agent restarts", || {
        (world.starts(Harness::Claude) == starts + 1).then_some(())
    });
    screen.wait_room();
    sleep(MOMENT);
    screen.save("banner-after");
    let mcp = world.mcp(Harness::Claude);
    until("the new tool is in the list", || has(&mcp, "extra"));

    change_floor(&mut screen, "beta - Office", "banner-elevator");
    send(&screen, 1, "Hello");
    wait_transcript(&world, &beta, "Echo: Hello");
    let other = world.mcp(Harness::Pi);
    assert!(has(&other, "extra").is_none(), "{:?}", tools(&other));
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": echo, "arguments": {}}});
    let (_, body) = other.post(&call);
    assert!(body.contains("error"), "{body}");
    end(&world, &mut app);
}
