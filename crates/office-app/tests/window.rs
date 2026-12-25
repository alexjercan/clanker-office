//! The real program under its own X server, with real input and fakes for the harnesses. It needs the
//! tools of `nix develop .#ci`.

#![cfg(target_os = "linux")]

#[path = "../../office-engine/tests/common/mod.rs"]
mod world;

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use office_core::harness::Harness;
use office_core::ids::AgentId;

use world::{World, until};

const WIDTH: usize = 960;
const TITLE: &str = "project - Office";
/// Its place on the sofa. After a start all agents sleep, until they get work.
const BOSS: (u32, u32) = (784, 178);
/// A free place of the room.
const FLOOR: (u32, u32) = (400, 420);
/// The rug of the lounge.
const RUG: (usize, usize) = (850, 335);
/// The color of the bubble.
const PAPER: [u8; 3] = [0xff, 0xfd, 0xf7];
/// The bubble has at least so many pixels of paper.
const BUBBLE: usize = 20_000;
/// Slow enough for a program that looks at the input each 5 ms.
const PRESS: Duration = Duration::from_millis(40);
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
            .args(["-nolisten", "tcp"])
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

#[test]
fn a_message_in_the_bubble_gets_a_reply() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let floor = world.open();
    let boss = floor.hire("Boss", Harness::Pi, None);
    assert_eq!(boss, AgentId::new(1).unwrap());
    let mut settings = floor.api.settings();
    settings.sounds = false;
    floor.api.save_settings(settings);
    drop(floor);
    world.shutdown();

    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window(TITLE);
    until("the room is there", || {
        let [red, green, _] = screen.picture()[RUG.1 * WIDTH + RUG.0];
        (red > green.saturating_add(40)).then_some(())
    });

    screen.click(BOSS);
    screen.wait_bubble(true);
    // The first click outside closes the bubble. The next one on the agent opens it with the draft.
    screen.write("Hello ");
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

    world.start();
    let floor = world.open();
    assert_eq!(floor.prompts(boss), ["Hello office"]);
    assert_eq!(floor.replies(boss), ["Echo: Hello office"]);
}
