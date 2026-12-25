//! The complete user interface on fixture data, without a window. The canvas tells what the user sees.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::tz::TimeZone;
use office_app::app::App;
use office_app::input::{Event, Key, Modifiers, Poll};
use office_app::ui::Screen;
use office_app::ui::canvas::{Draw, Point, Rect};
use office_app::ui::clock::Clock;
use office_core::agent::{Away, AwayReason, ProcessState, TurnState};
use office_core::api::{Command, FloorApi, OfficeApi, OpenAnswer, OpenState};
use office_core::event::Activity;
use office_core::ids::QuestionId;
use office_core::question::{Answer, Question, QuestionItem};
use office_core::resources::Resources;
use office_core::theme::Themes;
use office_core::todo::TodoStatus;
use office_sim::sim::{Place, Worker};

use common::{
    FakeFloor, FakeOffice, FakeSettings, agent, agent_id, assistant, floor_id, todos, user,
};

const PROJECT: &str = "/projects/alpha";
const CELL: f32 = 8.0;
const FRAME: f32 = 1.0 / 60.0;
const HELD: Modifiers = Modifiers {
    shift: false,
    control: true,
    alt: false,
    logo: false,
};
/// A place of the room without a prop.
const FLOOR: Point = Point { x: 400.0, y: 420.0 };
const WHITEBOARD: Point = Point { x: 320.0, y: 32.0 };
const ELEVATOR: Point = Point { x: 512.0, y: 32.0 };

struct Desktop {
    app: App,
    office: Arc<FakeOffice>,
    settings: Arc<FakeSettings>,
    elapsed: f64,
}

impl Desktop {
    fn closed(floors: &[Arc<FakeFloor>]) -> Self {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let themes = Themes::load(&Resources::at(root).unwrap()).unwrap();
        let (office, settings) = (FakeOffice::new(floors), FakeSettings::new());
        let app = App::new(office.clone(), settings.clone(), themes, PROJECT.into());
        Self {
            app,
            office,
            settings,
            elapsed: 0.0,
        }
    }

    /// Open the project of the first floor.
    fn new(floors: &[Arc<FakeFloor>]) -> Self {
        let mut desktop = Self::closed(floors);
        desktop.app.open(&floors[0].view().path);
        desktop.frame();
        desktop.point(FLOOR);
        desktop
    }

    fn advance(&mut self, delta: f32) {
        self.elapsed += f64::from(delta);
        let screen = Screen {
            width: 960,
            height: 512,
            scale: 1,
            cell: CELL as i32,
        };
        let clock = Clock {
            elapsed: self.elapsed,
            delta,
            now: 43_200,
            zone: TimeZone::UTC,
        };
        self.app.ui.input.begin_frame();
        self.app.frame(&screen, clock);
    }

    /// Draw frames until the app used all input. The last one shows the result.
    fn frame(&mut self) {
        self.advance(FRAME);
        while self.app.ui.input.has_news() {
            self.advance(FRAME);
        }
        self.advance(FRAME);
    }

    fn wait(&mut self, seconds: f32) {
        for _ in 0..(seconds / FRAME) as u32 {
            self.advance(FRAME);
        }
    }

    fn point(&mut self, mouse: Point) {
        self.app.ui.input.add(Poll {
            mouse,
            ..Poll::default()
        });
        self.frame();
    }

    fn click_at(&mut self, at: Point) {
        self.point(at);
        let modifiers = Modifiers::default();
        self.app.ui.input.push(Event::Click { at, modifiers });
        self.frame();
    }

    fn click(&mut self, label: &str) {
        let area = self
            .find(label)
            .unwrap_or_else(|| panic!("no {label} in:\n{}", self.text()));
        self.click_at(area.center());
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Modifiers::default());
    }

    fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        self.app.ui.input.push(Event::Key { key, modifiers });
        self.frame();
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.app.ui.input.push(Event::Text(c));
        }
        self.frame();
    }

    fn send(&mut self, text: &str) {
        self.write(text);
        self.key(Key::KEY_ENTER);
    }

    fn text(&self) -> String {
        self.app.ui.canvas.text()
    }

    fn shows(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    fn sees(&self, texts: &[&str]) {
        for text in texts {
            assert!(self.shows(text), "no {text:?} in:\n{}", self.text());
        }
    }

    /// The last place of a text on one row. The last drawn text is in front.
    fn find(&self, wanted: &str) -> Option<Rect> {
        let glyphs: Vec<(char, Point)> = self
            .app
            .ui
            .canvas
            .commands
            .iter()
            .filter_map(|command| match command {
                Draw::Glyph { glyph, at, .. } => Some((*glyph, *at)),
                _ => None,
            })
            .collect();
        // Spaces have no glyph, so compare the columns.
        let wanted: Vec<(usize, char)> = wanted
            .chars()
            .enumerate()
            .filter(|(_, c)| *c != ' ')
            .collect();
        let start = (0..glyphs.len()).rev().find(|&start| {
            let first = glyphs[start].1;
            let mut found = glyphs[start..].iter().filter(|(glyph, _)| *glyph != ' ');
            wanted.iter().all(|(column, c)| {
                found.next().is_some_and(|(glyph, at)| {
                    let column = (column - wanted[0].0) as f32 * CELL;
                    glyph == c && at.y == first.y && (at.x - first.x - column).abs() < 1.0
                })
            })
        })?;
        let at = glyphs[start].1;
        let columns = wanted.last()?.0 + 1;
        Some(Rect {
            x: at.x,
            y: at.y,
            width: columns as f32 * CELL,
            height: 2.0 * CELL,
        })
    }

    fn worker(&self, floor: u32, agent: u32) -> &Worker {
        let sim = self.app.sim(floor_id(floor)).unwrap();
        sim.worker(agent_id(agent)).unwrap()
    }

    fn click_worker(&mut self, agent: u32) {
        let floor = self.app.active().unwrap().get();
        let area = self.worker(floor, agent).area();
        self.click_at(Point {
            x: (area.x + 16) as f32,
            y: (area.y + 20) as f32,
        });
    }

    fn draft(&self) -> &str {
        &self.app.bubble().expect("the bubble is open").chat.draft
    }

    fn problem(&self) -> Option<&str> {
        self.app.bubble().unwrap().chat.notice.as_deref()
    }
}

fn floor(id: u32, path: &str, names: &[&str]) -> Arc<FakeFloor> {
    let floor = FakeFloor::new(id, path);
    floor.change(|view| {
        for (i, name) in names.iter().enumerate() {
            view.agents.push(agent(i as u32 + 1, name, i as u8 + 1));
        }
    });
    floor
}

fn alpha() -> Arc<FakeFloor> {
    floor(1, PROJECT, &["Boss", "Helper"])
}

fn prompt(text: &str) -> Command {
    Command::Prompt {
        agent: agent_id(1),
        text: text.into(),
    }
}

fn reply(text: &str) -> Activity {
    Activity::Reply {
        text: text.into(),
        direct: true,
    }
}

#[test]
fn two_live_floors_with_equal_agents_do_not_mix() {
    let first = alpha();
    let second = floor(2, "/projects/beta", &["Mira", "Otto"]);
    second.set_transcript(1, &[assistant("I am on floor two")]);
    first.set_transcript(1, &[assistant("I am on floor one")]);
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    desktop.sees(&["Boss", "Helper"]);
    assert!(!desktop.shows("Mira"));

    // The floor that nobody looks at goes on.
    second.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    second.event(1, reply("Beta is done"));
    second.notice("Something is wrong");
    desktop.wait(12.0);
    assert_eq!(desktop.worker(2, 1).place, Place::Desk);
    assert!(desktop.worker(2, 1).arrived);
    assert_eq!(desktop.worker(1, 1).place, Place::Lounge);
    desktop.sees(&["F2: Something is wrong"]);
    desktop.click("Dismiss");
    assert!(!desktop.shows("Something is wrong"));

    second.event(1, reply("Beta is done again"));
    desktop.frame();
    assert_eq!(desktop.worker(2, 1).toast.text, "Beta is done again");
    assert!(desktop.worker(1, 1).toast.text.is_empty());
    assert!(!desktop.shows("Beta is done again"));

    // The other floor is there in the first frame, and the window of the old floor is closed.
    desktop.click_worker(1);
    desktop.sees(&["I am on floor one"]);
    desktop.write("For floor one");
    desktop.app.visit(floor_id(2));
    desktop.advance(FRAME);
    desktop.sees(&["Mira", "Otto", "Beta is done again"]);
    assert!(!desktop.shows("Boss") && desktop.app.bubble().is_none());
    assert_eq!(desktop.app.title(), "beta - Office");
    desktop.wait(1.0);
    desktop.point(ELEVATOR);
    desktop.sees(&["Elevator - F2 | Switch floor"]);
    desktop.click_worker(1);
    desktop.sees(&["I am on floor two"]);
    desktop.send("For floor two");
    assert_eq!(second.take_commands(), [prompt("For floor two")]);
    assert!(first.take_commands().is_empty());
    assert_eq!(first.draft(agent_id(1)), "For floor one");
}

#[test]
fn the_elevator_opens_the_list_of_floors() {
    let second = floor(2, "/projects/beta", &["Mira"]);
    let mut desktop = Desktop::new(&[alpha(), second.clone()]);
    desktop.click_at(ELEVATOR);
    desktop.sees(&["F1  /projects/alpha", "F2  /projects/beta"]);
    // The list is in front of the room.
    desktop.click_at(FLOOR);
    desktop.click("Visit");
    assert_eq!(desktop.app.active(), Some(floor_id(2)));

    // A floor that works needs a second click.
    second.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    desktop.click_at(ELEVATOR);
    desktop.click("Close");
    assert_eq!(desktop.office.floors().len(), 2);
    desktop.click("Stop its agents and close");
    desktop.frame();
    assert_eq!(desktop.app.active(), Some(floor_id(1)));
    desktop.sees(&["Boss"]);
}

#[test]
fn the_bubble_sends_text_and_keeps_a_draft() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.click_worker(1);
    desktop.sees(&["Boss - Idle", "Say something to Boss..."]);
    desktop.send("Hello office");
    assert_eq!(floor.take_commands(), [prompt("Hello office")]);
    assert_eq!(desktop.draft(), "");
    floor.set_transcript(1, &[user("Hello office"), assistant("pi turn 1: hello")]);
    desktop.frame();
    desktop.sees(&["Hello office", "pi turn 1: hello"]);

    desktop.write("Unsent words");
    desktop.click_at(FLOOR);
    assert!(desktop.app.bubble().is_none());
    assert_eq!(floor.draft(agent_id(1)), "Unsent words");
    desktop.click_worker(1);
    desktop.sees(&["Unsent words"]);

    // An error keeps the text.
    floor.fail_next("Agent is away.");
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.draft(), "Unsent words");
    desktop.sees(&["Agent is away."]);
    desktop.key(Key::KEY_ENTER);
    assert_eq!(desktop.problem(), None);
    floor.take_commands();

    // A second click on the agent closes the bubble, and Escape does too.
    desktop.click_worker(1);
    assert!(desktop.app.bubble().is_none());
    desktop.click_worker(1);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.bubble().is_none());
}

#[test]
fn the_bubble_knows_the_commands() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    let agent = agent_id(1);
    desktop.click_worker(1);
    desktop.send("/btw What?");
    assert_eq!(
        desktop.problem(),
        Some("/btw is available only on the computer of the agent.")
    );
    assert!(floor.take_commands().is_empty());
    desktop.key_with(Key::KEY_A, HELD);
    desktop.send("/new");
    desktop.send("/compact");
    desktop.send("/compact Keep the names");
    desktop.send("/clear now");
    let compact = |text: Option<&str>| Command::Compact {
        agent,
        instructions: text.map(Into::into),
    };
    assert_eq!(
        floor.take_commands(),
        [
            Command::Reset { agent },
            compact(None),
            compact(Some("Keep the names")),
            prompt("/clear now"),
        ]
    );
}

#[test]
fn the_button_stops_a_turn_until_there_is_text() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.click_worker(1);
    assert!(desktop.shows("Send") && !desktop.shows("Stop"));
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    desktop.wait(10.0);
    assert!(desktop.shows("Stop") && !desktop.shows("Send"));
    desktop.write("Go left");
    assert!(desktop.shows("Send") && !desktop.shows("Stop"));
    desktop.key_with(Key::KEY_A, HELD);
    desktop.key(Key::KEY_BACKSPACE);
    desktop.click("Stop");
    let agent = agent_id(1);
    assert_eq!(floor.take_commands(), [Command::Cancel { agent }]);

    // The prompt that no harness received comes back before the new text.
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Idle);
    desktop.write("and more");
    floor.return_text(1, "Queued text");
    desktop.frame();
    assert_eq!(desktop.draft(), "Queued text\nand more");
}

#[test]
fn a_question_has_pages_and_answers() {
    let floor = alpha();
    let id = QuestionId::new(3).unwrap();
    let item = |text: &str, options: &[&str], allow_freeform| QuestionItem {
        text: text.into(),
        options: options.iter().map(|&option| option.into()).collect(),
        allow_multiple: false,
        allow_freeform,
    };
    let items = vec![
        item("Which wall?", &["North", "South"], false),
        item("Which **color**?", &["Red"], true),
    ];
    floor.change_agent(1, |agent| {
        agent.summary.waiting = true;
        agent.question = Some(Question { id, items });
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(10.0);
    desktop.click_worker(1);
    desktop.sees(&["(1/2) Which wall?", "[ ] North", "[ ] South", "Next"]);
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_SPACE);
    desktop.sees(&["[x] South"]);
    desktop.key(Key::KEY_ENTER);
    desktop.sees(&["(2/2) Which **color**?", "Back", "Submit"]);
    desktop.key(Key::KEY_DOWN);
    desktop.send("Dark blue");
    let agent = agent_id(1);
    let answer = |choices: &[usize], text: &str| Answer {
        choices: choices.to_vec(),
        text: text.into(),
    };
    assert_eq!(
        floor.take_commands(),
        [Command::Answer {
            agent,
            question: id,
            answers: vec![answer(&[1], ""), answer(&[], "Dark blue")],
        }]
    );
    desktop.click("Dismiss");
    assert_eq!(
        floor.take_commands(),
        [Command::DismissQuestion {
            agent,
            question: id
        }]
    );
    floor.change_agent(1, |agent| agent.question = None);
    desktop.frame();
    desktop.sees(&["Say something to Boss..."]);
}

#[test]
fn only_enter_sends_a_dictation() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.click_worker(1);
    desktop.settings.fail_next("No microphone.");
    desktop.click("Mic");
    desktop.sees(&["No microphone."]);
    desktop.write("Typed");
    desktop.click("Mic");
    desktop.sees(&["Rec"]);
    desktop.settings.say("hello world");
    desktop.frame();
    assert_eq!(desktop.draft(), "Typed hello world");
    desktop.click("Rec");
    desktop.settings.say("again");
    desktop.settings.finish();
    desktop.frame();
    assert_eq!(desktop.draft(), "Typed hello world again");
    assert!(floor.take_commands().is_empty());

    // Enter ends the recording, and the last text still belongs to the prompt.
    desktop.key_with(Key::KEY_R, HELD);
    desktop.sees(&["Rec"]);
    desktop.key(Key::KEY_ENTER);
    assert!(floor.take_commands().is_empty());
    desktop.settings.say("now");
    desktop.settings.finish();
    desktop.frame();
    assert_eq!(
        floor.take_commands(),
        [prompt("Typed hello world again now")]
    );

    // Closing the bubble ends the recording.
    desktop.click("Mic");
    desktop.key(Key::KEY_ESCAPE);
    desktop.click_worker(1);
    desktop.sees(&["Mic"]);
}

#[test]
fn a_click_on_a_popup_opens_the_bubble() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    floor.event(1, reply("The build works"));
    desktop.frame();
    let area = desktop.find("The build works").unwrap();
    desktop.point(area.center());
    // The pointer keeps the popup.
    desktop.wait(20.0);
    desktop.sees(&["The build works"]);
    desktop.click_at(area.center());
    assert_eq!(desktop.app.bubble().unwrap().agent(), agent_id(1));
    assert!(!desktop.shows("The build works"));
    // The open bubble shows the next reply already.
    floor.event(1, reply("One more"));
    desktop.frame();
    assert!(!desktop.shows("One more"));
    desktop.key(Key::KEY_ESCAPE);

    floor.event(2, reply("Free again"));
    desktop.point(FLOOR);
    desktop.sees(&["Free again"]);
    desktop.wait(8.0);
    assert!(!desktop.shows("Free again"));
}

#[test]
fn tooltips_tell_the_state_of_the_room() {
    let floor = alpha();
    floor.change_agent(2, |agent| {
        agent.summary.parent = Some(agent_id(1));
        agent.summary.reporting_to = Some(agent_id(1));
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.point(WHITEBOARD);
    desktop.sees(&["To-dos", "The board is empty"]);
    desktop.point(ELEVATOR);
    desktop.sees(&["Elevator - F1 | Switch floor"]);
    desktop.point(Point::new(890.0, 70.0));
    desktop.sees(&["No jobs"]);
    desktop.point(Point::new(560.0, 270.0));
    desktop.sees(&["Desk 8", "Free"]);
    let area = desktop.worker(1, 2).area();
    desktop.point(Point::new((area.x + 16) as f32, (area.y + 20) as f32));
    desktop.sees(&["Helper", "Idle", "Reports to Boss", "pi, test/gpt, minimal"]);

    let titles: Vec<String> = (1..=14).map(|number| format!("Chair {number}")).collect();
    let mut tasks = vec![(1, "Paint the wall", TodoStatus::InProgress, None, Some(1))];
    tasks.extend(
        titles
            .iter()
            .zip(2..)
            .map(|(title, id)| (id, title.as_str(), TodoStatus::Pending, None, None)),
    );
    let list = Arc::new(todos(&tasks));
    floor.change(|view| view.todos = list);
    desktop.point(WHITEBOARD);
    desktop.sees(&[
        "To-dos: 0 of 15 done",
        "#1 In progress: Boss, Paint the wall",
        "+5 more",
    ]);
    desktop.point(Point::new(80.0, 145.0));
    desktop.sees(&["Desk 1: Boss", "Works on #1 Paint the wall"]);
}

#[test]
fn an_away_agent_has_a_sign_and_no_bubble() {
    let floor = alpha();
    floor.change_agent(1, |agent| {
        agent.summary.process = ProcessState::Failed;
        agent.summary.away = Some(Away {
            reason: AwayReason::StartFailed,
            detail: None,
            until: None,
            substitute: None,
        });
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.sees(&["Boss: Away", "harness could not start"]);
    floor.event(
        1,
        Activity::Away {
            text: "Boss is away.".into(),
            substitute: None,
        },
    );
    desktop.frame();
    desktop.click("Boss is away.");
    assert!(desktop.app.bubble().is_none());
}

#[test]
fn a_project_that_is_not_ready_says_why() {
    let mut desktop = Desktop::closed(&[]);
    desktop.app.open(Path::new(PROJECT));
    desktop.frame();
    desktop.sees(&[PROJECT, "Opening..."]);

    desktop.office.set_opening(OpenState::OffersImport);
    desktop.frame();
    desktop.click("Import");
    desktop.click("Start empty");
    desktop.office.set_opening(OpenState::Damaged {
        error: "floor.json: line 3".into(),
        repair: vec!["Remove agent #4".into()],
    });
    desktop.frame();
    desktop.sees(&["floor.json: line 3", "- Remove agent #4"]);
    desktop.click("Repair");
    desktop.office.set_opening(OpenState::TooManyFloors);
    desktop.frame();
    desktop.click("Try again");
    assert_eq!(
        desktop.office.answers(),
        [
            OpenAnswer::Import,
            OpenAnswer::StartEmpty,
            OpenAnswer::Repair,
            OpenAnswer::Retry,
        ]
    );
    let error = "The folder is locked.";
    desktop.office.set_opening(OpenState::Failed(error.into()));
    desktop.frame();
    desktop.sees(&["Could not open the project.", error]);
    desktop.click("Cancel");
    desktop.sees(&["Floors: none yet", "Open"]);
}

#[test]
fn a_quiet_office_needs_no_fast_frames() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(3.0);
    assert!(!desktop.app.is_moving());
    // The same state gives the same picture, so the window draws nothing.
    let before = desktop.app.ui.canvas.clone();
    desktop.advance(0.0);
    assert!(before == desktop.app.ui.canvas);
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    desktop.wait(7.0);
    assert!(desktop.app.is_moving());
}
