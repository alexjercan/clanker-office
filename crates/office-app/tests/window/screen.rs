//! The program, its X server and its input.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Condvar, Mutex};
use std::thread::{available_parallelism, sleep};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tempfile::TempDir;

use office_core::agent::AgentState;
use office_core::api::AgentForm;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::settings::LookSettings;

use crate::world::{Mcp, World, form, until};

pub const WIDTH: usize = 960;
pub const HEIGHT: usize = 512;
pub const TITLE: &str = "project - Office";
/// Its place on the sofa. After a start all agents sleep, until they get work.
pub const BOSS: (u32, u32) = (656, 400);
/// A free place of the room.
pub const FLOOR: (u32, u32) = (368, 176);
/// Opens the Building Directory.
pub const ELEVATOR: (u32, u32) = (480, 32);
/// Opens the form for a new agent.
pub const DESK_3: (u32, u32) = (112, 241);
pub const FORM_NAME: (u32, u32) = (344, 214);
pub const FORM_HIRE: (u32, u32) = (725, 399);
/// The message box of the computer.
pub const COMPOSER: (u32, u32) = (438, 390);
pub const FIRST_RECENT: (u32, u32) = (280, 130);
pub const SECOND_RECENT: (u32, u32) = (280, 188);
pub const ENTER_OFFICE: (u32, u32) = (826, 447);
pub const WHITEBOARD: (u32, u32) = (256, 32);
pub const NEW_TODO: (u32, u32) = (216, 135);
pub const PRINTER: (u32, u32) = (160, 64);

pub const RACK: (u32, u32) = (640, 64);
pub const STOP_JOB: (u32, u32) = (709, 263);
pub const ADD_COMMAND: (u32, u32) = (722, 135);
/// From the details of a job or a command to the lists.
pub const BACK_TO_JOBS: (u32, u32) = (239, 135);
/// Starts and stops the first command.
pub const FIRST_COMMAND: (u32, u32) = (726, 170);
pub const SAVE_COMMAND: (u32, u32) = (725, 135);
pub const COFFEE_TABLE: (u32, u32) = (672, 368);
pub const RETRO_TAB: (u32, u32) = (378, 135);
pub const START_RETRO: (u32, u32) = (696, 174);
pub const CLOCK: (u32, u32) = (432, 16);
pub const PHOSPHOR_THEME: (u32, u32) = (480, 210);
pub const COZY_THEME: (u32, u32) = (480, 251);
pub const AMBER_THEME: (u32, u32) = (480, 292);
/// The first bay for the machines of a project. The tickets and the mail are before it.
pub const MACHINE: (u32, u32) = (416, 336);
/// The lower part. No employee stands before it.
pub const TICKETS: (u32, u32) = (864, 82);
/// Inside each window of a prop, and inside the clock window.
pub const CONTENT: ((usize, usize), (usize, usize)) = ((241, 148), (470, 230));
pub const APPROVE: (u32, u32) = (721, 447);
/// The first reply in a computer, and an empty place in the same rows.
pub const REPLY: (usize, usize) = (238, 283);
pub const NO_REPLY: (usize, usize) = (398, 283);
pub const REPLY_SIZE: (usize, usize) = (100, 50);
/// The rug of the lounge, in the rooms of the floors 1 and 2. A window of a prop covers it.
pub const RUG: (usize, usize) = (598, 300);
/// Also a warm color. A window of an agent covers it.
pub const BOARDS: (usize, usize) = (368, 300);
/// The color of the bubble.
pub const PAPER: [u8; 3] = [0xff, 0xfd, 0xf7];
/// The bubble has at least so many pixels of paper.
pub const BUBBLE: usize = 20_000;
/// Slow enough for a program that looks at the input each 5 ms.
pub const PRESS: Duration = Duration::from_millis(40);
/// Several frames.
pub const MOMENT: Duration = Duration::from_millis(300);
pub const QUIET: Duration = Duration::from_secs(2);
/// A part of one processor. Without a sleep, the program needs all of it.
pub const QUIET_PART: f64 = 0.5;

/// A process that ends with the test.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Tool(Running);

impl Tool {
    pub fn send(&mut self, commands: &[String]) {
        let input = self.0.0.stdin.as_mut().unwrap();
        input
            .write_all((commands.join("\n") + "\n").as_bytes())
            .unwrap();
        input.flush().unwrap();
    }

    pub fn end(mut self) {
        drop(self.0.0.stdin.take());
        assert!(self.0.0.wait().unwrap().success());
    }
}

/// One app draws with one processor, and its X server, its tools and its agents need some too.
const PROCESSORS: usize = 3;

static RUNNING: Mutex<usize> = Mutex::new(0);
static FREE: Condvar = Condvar::new();

thread_local! {
    /// Each test has its own thread. The place is free again at the end of the thread.
    static PLACE: Place = Place::wait();
}

/// Too many apps at the same time are too slow for the time limits.
struct Place;

impl Place {
    fn wait() -> Self {
        let places = available_parallelism().map_or(1, |count| (count.get() / PROCESSORS).max(1));
        let running = RUNNING.lock().unwrap();
        *FREE
            .wait_while(running, |running| *running >= places)
            .unwrap() += 1;
        Self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *RUNNING.lock().unwrap() -= 1;
        FREE.notify_one();
    }
}

pub struct Screen {
    _server: Running,
    /// The server writes its pixels into a file of this folder.
    memory: TempDir,
    pub display: String,
    pub window: String,
}

impl Screen {
    pub fn new() -> Self {
        PLACE.with(|_| {});
        let memory = tempfile::tempdir().unwrap();
        let server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
            // Without `-noreset` the server restarts after each xdotool, and refuses the app then.
            .args(["-nolisten", "tcp", "-noreset", "-fbdir"])
            .arg(memory.path())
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
            memory,
            display: format!(":{}", number.trim()),
            window: String::new(),
        }
    }

    pub fn run(&self, program: &str, arguments: &[&str]) -> Option<Vec<u8>> {
        let output = Command::new(program)
            .args(arguments)
            .env("DISPLAY", &self.display)
            .output()
            .unwrap_or_else(|error| panic!("{program}: {error}"));
        output.status.success().then_some(output.stdout)
    }

    pub fn xdo(&self, arguments: &[&str]) {
        assert!(self.run("xdotool", arguments).is_some(), "{arguments:?}");
    }

    /// All pixels of the server. It is much faster than `picture`.
    pub fn pixels(&self) -> Vec<u8> {
        fs::read(self.memory.path().join("Xvfb_screen0")).unwrap()
    }

    /// The text of an xdotool command that moves the pointer.
    pub fn moves_to(&self, (x, y): (u32, u32)) -> String {
        format!("mousemove --window {} {x} {y}", self.window)
    }

    /// One xdotool sends all commands without a pause.
    pub fn send(&self, commands: &[String]) {
        let mut tool = self.tool();
        tool.send(commands);
        tool.end();
    }

    /// An xdotool that waits for commands, so that the start of a program is no part of a time.
    pub fn tool(&self) -> Tool {
        let tool = Command::new("xdotool")
            .arg("-")
            .env("DISPLAY", &self.display)
            .stdin(Stdio::piped())
            .spawn()
            .expect("xdotool starts");
        Tool(Running(tool))
    }

    pub fn find_window(&mut self, title: &str) {
        self.window = until("the window has its title", || {
            let found = self.run("xdotool", &["search", "--onlyvisible", "--name", title])?;
            Some(String::from_utf8(found).unwrap().trim().to_owned())
        });
        // There is no window manager, so nothing else gives the focus.
        self.xdo(&["windowfocus", "--sync", &self.window]);
    }

    pub fn click(&self, (x, y): (u32, u32)) {
        let (x, y) = (x.to_string(), y.to_string());
        // The button goes down and up at once.
        self.xdo(&["mousemove", "--window", &self.window, &x, &y, "click", "1"]);
    }

    /// One program sends both clicks, so that a busy computer does not make two slow clicks of them.
    pub fn double_click(&self, place: (u32, u32)) {
        self.send(&[self.moves_to(place), "click --repeat 2 --delay 40 1".into()]);
    }

    pub fn key(&self, key: &str) {
        self.xdo(&["keydown", key]);
        sleep(PRESS);
        self.xdo(&["keyup", key]);
    }

    pub fn write(&self, text: &str) {
        let delay = PRESS.as_millis().to_string();
        self.xdo(&["type", "--delay", &delay, text]);
    }

    pub fn picture(&self) -> Vec<[u8; 3]> {
        let picture = ["-window", &self.window, "-depth", "8", "rgb:-"];
        let bytes = self.run("import", &picture).expect("the window is there");
        bytes.as_chunks().0.to_vec()
    }

    pub fn pixel(&self, (x, y): (u32, u32)) -> [u8; 3] {
        self.picture()[y as usize * WIDTH + x as usize]
    }

    pub fn paper(&self) -> usize {
        let picture = self.picture();
        picture.iter().filter(|pixel| **pixel == PAPER).count()
    }

    pub fn wait_bubble(&self, is_open: bool) {
        until("the bubble opens or closes", || {
            ((self.paper() > BUBBLE) == is_open).then_some(())
        });
    }

    /// The pixels of an area, for a comparison.
    pub fn area(&self, (x, y): (usize, usize), (width, height): (usize, usize)) -> Vec<[u8; 3]> {
        let picture = self.picture();
        let rows = (y..y + height).map(|row| &picture[row * WIDTH + x..][..width]);
        rows.flatten().copied().collect()
    }

    /// No window covers the places where a first window opens.
    fn is_room(&self) -> bool {
        let picture = self.picture();
        [RUG, BOARDS].iter().all(|(x, y)| {
            let [red, green, _] = picture[y * WIDTH + x];
            red > green.saturating_add(30)
        })
    }

    pub fn wait_room(&self) {
        until("the room is there", || self.is_room().then_some(()));
    }

    pub fn wait_reply(&self) {
        until("the computer shows the reply", || {
            let is_there = self.area(REPLY, REPLY_SIZE) != self.area(NO_REPLY, REPLY_SIZE);
            is_there.then_some(())
        });
    }

    /// A button is there and on. Its label is brighter than the one of a button that is off.
    fn has_button(&self, (x, y): (u32, u32)) -> bool {
        let area = self.area((x as usize - 12, y as usize - 6), (24, 12));
        area.iter().any(|[red, ..]| *red > 200)
    }

    pub fn wait_button(&self, what: &str, at: (u32, u32)) {
        until(what, || self.has_button(at).then_some(()));
    }

    pub fn wait_window(&self) {
        until("a window opens", || (!self.is_room()).then_some(()));
    }

    pub fn save(&self, name: &str) {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/captures/window");
        fs::create_dir_all(folder).unwrap();
        let path = format!("{folder}/{name}.png");
        let saved = self.run("import", &["-window", &self.window, &path]);
        assert!(saved.is_some());
    }
}

/// Another program that has this data in the clipboard.
pub fn clipboard(screen: &Screen, arguments: &[&str], data: &[u8]) -> Running {
    let mut command = Command::new("xclip");
    // It stays in the foreground, so that the test can stop it.
    command.args(["-quiet", "-selection", "clipboard", "-in"]);
    command.args(arguments).env("DISPLAY", &screen.display);
    let command = command.stdin(Stdio::piped()).stderr(Stdio::null());
    let mut owner = Running(command.spawn().unwrap());
    owner.0.stdin.take().unwrap().write_all(data).unwrap();
    owner
}

/// The processor time of a process in seconds.
pub fn processor_time(process: u32) -> f64 {
    let text = fs::read_to_string(format!("/proc/{process}/stat")).unwrap();
    // The name in the second field can have spaces.
    let (_, fields) = text.rsplit_once(')').unwrap();
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let ticks = |index: usize| fields[index].parse::<f64>().unwrap();
    (ticks(11) + ticks(12)) / 100.0
}

/// The host for the browsers. The app starts without it, but a notice about it covers the buttons.
const HOST: &str = "clanker-office-design-host";

/// A time zone where it is about noon. The room is darker in the evening.
fn noon() -> String {
    const DAY_HOURS: u64 = 24;
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let hour = (time.as_secs() / 3600 % DAY_HOURS) as i64;
    // The sign is the one of POSIX: a zone in the west has a plus.
    format!("<noon>{}", hour - 12)
}

/// The office of the user, with only private folders.
pub fn start(world: &World, screen: &Screen) -> Running {
    start_with(world, screen, &[])
}

pub fn start_with(world: &World, screen: &Screen, variables: &[(&str, &str)]) -> Running {
    let program = Path::new(env!("CARGO_BIN_EXE_office"));
    let host = program.with_file_name(HOST);
    assert!(
        host.is_file(),
        "{} is missing. Build it first: cargo build -p office-mcp --bin {HOST}. A release test needs --release.",
        host.display()
    );
    let mut command = Command::new(program);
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
        // Many tests run at the same time. More threads for each picture only slow them down.
        .env("LP_NUM_THREADS", "1")
        // Without a device, the first sound gives a notice, and it covers the settings.
        .env(
            "ALSA_CONFIG_PATH",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/window/silent.conf"),
        )
        .env("TZ", noon())
        .env(
            "OFFICE_RESOURCES",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
        )
        .envs(variables.iter().copied());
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

/// The processes that the app started, without its own process.
pub fn children(world: &World) -> Vec<String> {
    let folder = world.folder.path().to_str().unwrap();
    let part = |process: &Path, name: &str| {
        let text = fs::read(process.join(name)).unwrap_or_default();
        String::from_utf8_lossy(&text).replace('\0', " ")
    };
    fs::read_dir("/proc")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|process| part(process, "environ").contains(folder))
        .map(|process| part(&process, "cmdline"))
        .filter(|command| !command.starts_with(env!("CARGO_BIN_EXE_office")))
        // The sound library starts the message bus of the desktop if there is none.
        .filter(|command| !command.contains("dbus"))
        .collect()
}

/// Does a fake harness of this world run?
pub fn runs(world: &World, harness: &str) -> bool {
    let program = world.path("bin").join(harness);
    let program = program.to_str().unwrap();
    // The first words are the interpreter and its script. Other arguments can have any text.
    let is_program = |command: &String| command.split(' ').take(2).any(|word| word == program);
    children(world).iter().any(is_program)
}

/// End the app like the session of the desktop. It must stop all that it started.
pub fn end(world: &World, app: &mut Running) {
    let stopped = Command::new("kill").arg(app.0.id().to_string()).status();
    assert!(stopped.unwrap().success());
    wait_end(world, app);
}

pub fn wait_end(world: &World, app: &mut Running) {
    let status = until("the app ends", || app.0.try_wait().unwrap());
    assert!(status.success(), "{status}");
    assert_eq!(children(world), [""; 0]);
}

/// A project in an app without sounds, with or without a boss.
pub fn prepare(world: &World, project: &Path, has_boss: bool) -> Option<AgentId> {
    let team = [form("Boss", Harness::Pi, None)];
    let team = prepare_team(world, project, if has_boss { &team } else { &[] });
    team.first().copied()
}

/// A project in an app without sounds. Its agents have the IDs 1, 2 and so on.
pub fn prepare_team(world: &World, project: &Path, team: &[AgentForm]) -> Vec<AgentId> {
    let floor = world.open_at(project);
    LookSettings::save_sounds(&world.folders(), false).unwrap();
    let hire = |form: &AgentForm| {
        let id = floor.hire_form(AgentForm {
            avatar: floor.free_look(),
            ..form.clone()
        });
        floor.wait_state(id, AgentState::Idle);
        id
    };
    let ids: Vec<AgentId> = team.iter().map(hire).collect();
    assert!(ids.iter().map(|id| id.get()).eq(1..=team.len() as u32));
    ids
}

/// A world with one project, and the app on it.
pub fn office(team: &[AgentForm]) -> (World, Screen, Running) {
    office_with(team, &[])
}

pub fn office_with(team: &[AgentForm], variables: &[(&str, &str)]) -> (World, Screen, Running) {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    prepare_team(&world, &world.project(), team);
    world.shutdown();
    let mut screen = Screen::new();
    let app = start_with(&world, &screen, variables);
    screen.find_window(TITLE);
    screen.wait_room();
    (world, screen, app)
}

/// Wake the boss with a message. The result is its connection to the office.
pub fn wake_boss(world: &World, screen: &Screen, harness: Harness) -> Mcp {
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("Hello");
    screen.key("Return");
    wait_transcript(world, &world.project(), "Echo: Hello");
    screen.key("Escape");
    screen.wait_bubble(false);
    world.mcp(harness)
}

pub fn change_floor(screen: &mut Screen, row: (u32, u32), title: &str, name: &str) {
    screen.click(ELEVATOR);
    screen.wait_window();
    sleep(MOMENT);
    screen.click(row);
    sleep(MOMENT);
    screen.save(name);
    screen.click(ENTER_OFFICE);
    screen.find_window(title);
    screen.wait_room();
}

/// Open the computer of the agent at a desk, and send a message.
pub fn send(screen: &Screen, desk: u32, text: &str) {
    screen.key(&desk.to_string());
    screen.wait_window();
    screen.click(COMPOSER);
    screen.write(text);
    screen.key("Return");
}

pub fn leave(screen: &Screen) {
    screen.key("Escape");
    screen.wait_room();
}

/// The saved conversation of the first agent.
pub fn transcript(world: &World, project: &Path) -> String {
    agent_transcript(world, project, 1)
}

pub fn agent_transcript(world: &World, project: &Path, agent: u32) -> String {
    let file = format!("transcripts/agent-{agent}.jsonl");
    fs::read_to_string(world.state(project).join(file)).unwrap_or_default()
}

pub fn wait_agent(world: &World, agent: u32, text: &str) {
    until("the text is in the transcript of the agent", || {
        agent_transcript(world, &world.project(), agent)
            .contains(text)
            .then_some(())
    });
}

pub fn wait_transcript(world: &World, project: &Path, text: &str) {
    until("the text is in the transcript", || {
        transcript(world, project).contains(text).then_some(())
    });
}
