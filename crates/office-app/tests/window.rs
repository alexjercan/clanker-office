//! The real program under its own X server, with real input and fakes for the harnesses. It needs the
//! tools of `nix develop .#ci`.

#![cfg(target_os = "linux")]

#[path = "../../office-engine/tests/common/mod.rs"]
mod world;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use office_core::agent::AgentState;
use office_core::api::AgentForm;
use office_core::harness::Harness;
use office_core::ids::AgentId;

use serde_json::json;
use world::{Mcp, World, form, until};

const WIDTH: usize = 960;
const TITLE: &str = "project - Office";
/// Its place on the sofa. After a start all agents sleep, until they get work.
const BOSS: (u32, u32) = (784, 178);
/// A free place of the room.
const FLOOR: (u32, u32) = (400, 420);
/// Opens the Building Directory.
const ELEVATOR: (u32, u32) = (512, 32);
/// Opens the form for a new agent.
const DESK_3: (u32, u32) = (400, 145);
const FORM_NAME: (u32, u32) = (300, 118);
const FORM_HIRE: (u32, u32) = (804, 449);
/// The message box of the computer.
const COMPOSER: (u32, u32) = (400, 440);
const SECOND_RECENT: (u32, u32) = (280, 188);
const ENTER_OFFICE: (u32, u32) = (826, 447);
const WHITEBOARD: (u32, u32) = (320, 32);
const NEW_TODO: (u32, u32) = (171, 38);
const PRINTER: (u32, u32) = (704, 64);
const OPEN_FILE: (u32, u32) = (740, 69);
const RACK: (u32, u32) = (896, 64);
const STOP_JOB: (u32, u32) = (459, 73);
const COFFEE_TABLE: (u32, u32) = (832, 272);
const RETRO_TAB: (u32, u32) = (300, 38);
const START_RETRO: (u32, u32) = (775, 77);
const CLOCK: (u32, u32) = (432, 16);
const COZY_THEME: (u32, u32) = (480, 260);
/// The first bay for a machine.
const MACHINE: (u32, u32) = (96, 448);
/// Inside each window of a prop, and inside the clock window.
const CONTENT: ((usize, usize), (usize, usize)) = ((250, 120), (450, 280));
const APPROVE: (u32, u32) = (721, 447);
/// The first reply in a computer, and an empty place in the same rows.
const REPLY: (usize, usize) = (150, 185);
const NO_REPLY: (usize, usize) = (400, 185);
const REPLY_SIZE: (usize, usize) = (100, 50);
/// The rug of the lounge.
const RUG: (usize, usize) = (850, 335);
/// The color of the bubble.
const PAPER: [u8; 3] = [0xff, 0xfd, 0xf7];
/// The bubble has at least so many pixels of paper.
const BUBBLE: usize = 20_000;
/// Slow enough for a program that looks at the input each 5 ms.
const PRESS: Duration = Duration::from_millis(40);
/// Several frames.
const MOMENT: Duration = Duration::from_millis(300);
const QUIET: Duration = Duration::from_secs(2);
/// A part of one processor. Without a sleep, the program needs all of it.
const QUIET_PART: f64 = 0.5;

/// A process that ends with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Screen {
    _server: Running,
    display: String,
    window: String,
}

impl Screen {
    fn new() -> Self {
        let server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
            // Without `-noreset` the server restarts after each xdotool, and refuses the app then.
            .args(["-nolisten", "tcp", "-noreset"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts");
        let mut server = Running(server);
        let mut number = String::new();
        BufReader::new(server.0.stdout.take().unwrap())
            .read_line(&mut number)
            .unwrap();
        Self {
            _server: server,
            display: format!(":{}", number.trim()),
            window: String::new(),
        }
    }

    fn run(&self, program: &str, arguments: &[&str]) -> Option<Vec<u8>> {
        let output = Command::new(program)
            .args(arguments)
            .env("DISPLAY", &self.display)
            .output()
            .unwrap_or_else(|error| panic!("{program}: {error}"));
        output.status.success().then_some(output.stdout)
    }

    fn xdo(&self, arguments: &[&str]) {
        assert!(self.run("xdotool", arguments).is_some(), "{arguments:?}");
    }

    fn find_window(&mut self, title: &str) {
        self.window = until("the window has its title", || {
            let found = self.run("xdotool", &["search", "--name", title])?;
            Some(String::from_utf8(found).unwrap().trim().to_owned())
        });
        // There is no window manager, so nothing else gives the focus.
        self.xdo(&["windowfocus", "--sync", &self.window]);
    }

    fn click(&self, (x, y): (u32, u32)) {
        let (x, y) = (x.to_string(), y.to_string());
        self.xdo(&["mousemove", "--window", &self.window, &x, &y]);
        sleep(PRESS);
        self.xdo(&["mousedown", "1"]);
        sleep(PRESS);
        self.xdo(&["mouseup", "1"]);
    }

    fn key(&self, key: &str) {
        self.xdo(&["keydown", key]);
        sleep(PRESS);
        self.xdo(&["keyup", key]);
    }

    fn write(&self, text: &str) {
        let delay = PRESS.as_millis().to_string();
        self.xdo(&["type", "--delay", &delay, text]);
    }

    fn picture(&self) -> Vec<[u8; 3]> {
        let picture = ["-window", &self.window, "-depth", "8", "rgb:-"];
        let bytes = self.run("import", &picture).expect("the window is there");
        bytes.as_chunks().0.to_vec()
    }

    fn paper(&self) -> usize {
        let picture = self.picture();
        picture.iter().filter(|pixel| **pixel == PAPER).count()
    }

    fn wait_bubble(&self, is_open: bool) {
        until("the bubble opens or closes", || {
            ((self.paper() > BUBBLE) == is_open).then_some(())
        });
    }

    /// The pixels of an area, for a comparison.
    fn area(&self, (x, y): (usize, usize), (width, height): (usize, usize)) -> Vec<[u8; 3]> {
        let picture = self.picture();
        let rows = (y..y + height).map(|row| &picture[row * WIDTH + x..][..width]);
        rows.flatten().copied().collect()
    }

    fn wait_room(&self) {
        until("the room is there", || {
            let [red, green, _] = self.picture()[RUG.1 * WIDTH + RUG.0];
            (red > green.saturating_add(40)).then_some(())
        });
    }

    fn wait_reply(&self) {
        until("the computer shows the reply", || {
            let is_there = self.area(REPLY, REPLY_SIZE) != self.area(NO_REPLY, REPLY_SIZE);
            is_there.then_some(())
        });
    }

    /// A window covers the room with a shade.
    fn wait_window(&self) {
        until("a window opens", || {
            let [red, green, _] = self.picture()[RUG.1 * WIDTH + RUG.0];
            (red <= green.saturating_add(40)).then_some(())
        });
    }

    fn save(&self, name: &str) {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/captures/window");
        fs::create_dir_all(folder).unwrap();
        let path = format!("{folder}/{name}.png");
        let saved = self.run("import", &["-window", &self.window, &path]);
        assert!(saved.is_some());
    }
}

/// The processor time of a process in seconds.
fn processor_time(process: u32) -> f64 {
    let text = fs::read_to_string(format!("/proc/{process}/stat")).unwrap();
    // The name in the second field can have spaces.
    let (_, fields) = text.rsplit_once(')').unwrap();
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let ticks = |index: usize| fields[index].parse::<f64>().unwrap();
    (ticks(11) + ticks(12)) / 100.0
}

/// The office of the user, with only private folders.
fn start(world: &World, screen: &Screen) -> Running {
    let mut command = Command::new(env!("CARGO_BIN_EXE_office"));
    command
        .arg(world.project())
        .current_dir(world.project())
        .env_clear()
        .env("PATH", world.path("bin"))
        .env("HOME", world.path("home"))
        .env("TMPDIR", world.path("tmp"))
        .env("FAKE_STATE", world.path("fake"))
        .env("XDG_STATE_HOME", world.path("state"))
        .env("XDG_CONFIG_HOME", world.path("config"))
        .env("XDG_DATA_HOME", world.path("data"))
        .env("XDG_RUNTIME_DIR", world.path("tmp"))
        .env("DISPLAY", &screen.display)
        .env(
            "OFFICE_RESOURCES",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
        );
    for name in [
        "LD_LIBRARY_PATH",
        "LIBGL_DRIVERS_PATH",
        "__GLX_VENDOR_LIBRARY_NAME",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    Running(command.spawn().unwrap())
}

/// A project without sounds, with or without a boss.
fn prepare(world: &World, project: &Path, has_boss: bool) -> Option<AgentId> {
    let team = [form("Boss", Harness::Pi, None)];
    let team = prepare_team(world, project, if has_boss { &team } else { &[] });
    team.first().copied()
}

/// A project without sounds. Its agents have the IDs 1, 2 and so on.
fn prepare_team(world: &World, project: &Path, team: &[AgentForm]) -> Vec<AgentId> {
    let floor = world.open_at(project);
    let mut settings = floor.api.settings();
    settings.sounds = false;
    floor.api.save_settings(settings);
    let hire = |form: &AgentForm| {
        let id = floor.hire_form(form.clone());
        floor.wait_state(id, AgentState::Idle);
        id
    };
    let ids: Vec<AgentId> = team.iter().map(hire).collect();
    assert!(ids.iter().map(|id| id.get()).eq(1..=team.len() as u32));
    ids
}

/// A world with one project, and the app on it.
fn office(team: &[AgentForm]) -> (World, Screen, Running) {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    prepare_team(&world, &world.project(), team);
    world.shutdown();
    let mut screen = Screen::new();
    let app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    (world, screen, app)
}

/// Wake the boss with a message. The result is its connection to the office.
fn wake_boss(world: &World, screen: &Screen, harness: Harness) -> Mcp {
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("Hello");
    screen.key("Return");
    wait_transcript(world, &world.project(), "Echo: Hello");
    screen.key("Escape");
    screen.wait_bubble(false);
    world.mcp(harness)
}

fn change_floor(screen: &mut Screen, title: &str, name: &str) {
    screen.click(ELEVATOR);
    screen.wait_window();
    sleep(MOMENT);
    screen.click(SECOND_RECENT);
    sleep(MOMENT);
    screen.save(name);
    screen.click(ENTER_OFFICE);
    screen.find_window(title);
    screen.wait_room();
}

/// The saved conversation of the first agent.
fn transcript(world: &World, project: &Path) -> String {
    agent_transcript(world, project, 1)
}

fn agent_transcript(world: &World, project: &Path, agent: u32) -> String {
    let file = format!("transcripts/agent-{agent}.jsonl");
    fs::read_to_string(world.state(project).join(file)).unwrap_or_default()
}

fn wait_transcript(world: &World, project: &Path, text: &str) {
    until("the text is in the transcript", || {
        transcript(world, project).contains(text).then_some(())
    });
}

#[test]
fn a_new_agent_answers_in_its_computer() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let project = world.project();
    prepare(&world, &project, false);
    world.shutdown();
    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();

    screen.click(DESK_3);
    screen.wait_window();
    screen.click(FORM_NAME);
    screen.write("Ada");
    screen.save("hire");
    screen.click(FORM_HIRE);
    screen.wait_room();
    screen.key("3");
    screen.wait_window();
    screen.click(COMPOSER);
    screen.write("Hello Ada");
    screen.key("Return");
    wait_transcript(&world, &project, "Echo: Hello Ada");
    screen.wait_reply();
    screen.save("hire-reply");
}

#[test]
fn an_agent_works_while_the_user_is_on_another_floor() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let (alpha, beta) = (world.project(), world.add_project("beta"));
    prepare(&world, &beta, false);
    prepare(&world, &alpha, true);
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

    change_floor(&mut screen, "beta - Office", "elevator-beta");
    screen.save("beta");
    assert!(!transcript(&world, &alpha).contains("Echo: gate"));
    fs::write(world.path("fake/gate"), "").unwrap();
    wait_transcript(&world, &alpha, "Echo: gate");

    change_floor(&mut screen, TITLE, "elevator-project");
    screen.key("1");
    screen.wait_window();
    screen.wait_reply();
    screen.save("result");
}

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
        include_str!("../../office-machines/tests/fixtures/machine.py")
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
}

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

#[test]
fn a_theme_stays_after_a_restart() {
    let (world, screen, mut app) = office(&[]);
    let (place, size) = CONTENT;
    screen.click(CLOCK);
    sleep(MOMENT);
    let before = screen.area(place, size);
    screen.click(COZY_THEME);
    // The pointer must not be above a row.
    screen.xdo(&["mousemove", "--window", &screen.window, "480", "450"]);
    sleep(MOMENT);
    let cozy = screen.area(place, size);
    screen.save("theme");
    assert_ne!(before, cozy);
    let stopped = Command::new("kill").arg(app.0.id().to_string()).status();
    assert!(stopped.unwrap().success());
    assert!(app.0.wait().unwrap().success());

    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    screen.click(CLOCK);
    screen.xdo(&["mousemove", "--window", &screen.window, "480", "450"]);
    until("the clock has the saved theme", || {
        (screen.area(place, size) == cozy).then_some(())
    });
    screen.save("theme-restart");
}

#[test]
fn a_message_in_the_bubble_gets_a_reply() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let boss = prepare(&world, &world.project(), true).unwrap();
    world.shutdown();

    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();

    screen.click(BOSS);
    screen.wait_bubble(true);
    // The first click outside closes the bubble. The next one on the agent opens it with the draft.
    screen.write("Hello ");
    // This key makes a picture in the current folder in a normal Raylib program.
    screen.key("F12");
    screen.click(FLOOR);
    screen.wait_bubble(false);
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("office");
    screen.save("draft");
    screen.key("Return");
    let transcript = world
        .state(&world.project())
        .join("transcripts/agent-1.jsonl");
    until("the reply is saved", || {
        let text = fs::read_to_string(&transcript).ok()?;
        text.contains("Echo: Hello office").then_some(())
    });
    sleep(Duration::from_millis(500));
    screen.save("reply");
    screen.key("Escape");
    screen.wait_bubble(false);

    // The agent goes back to the lounge. Then nothing moves.
    let process = app.0.id();
    until("the program is quiet", || {
        let before = processor_time(process);
        sleep(QUIET);
        let part = (processor_time(process) - before) / QUIET.as_secs_f64();
        (part < QUIET_PART).then_some(())
    });
    let stopped = Command::new("kill").arg(process.to_string()).status();
    assert!(stopped.unwrap().success());
    assert!(app.0.wait().unwrap().success());
    let files = fs::read_dir(world.project()).unwrap().count();
    assert_eq!(files, 0, "the app wrote into the project");

    world.start();
    let floor = world.open();
    assert_eq!(floor.prompts(boss), ["Hello office"]);
    assert_eq!(floor.replies(boss), ["Echo: Hello office"]);
}
