//! The complete user interface on fixture data, without a window. The canvas tells what the user sees.

mod back;
mod building;
mod coffee;
#[path = "../common/mod.rs"]
mod common;
mod compact;
mod computer;
mod decor;
mod depth;
mod desktop;
mod feedback;
mod machines;
mod mails;
mod microphone;
mod player;
mod printer;
mod props;
mod refs;
mod scroll;
mod selection;
mod settings;
mod station;
mod tickets;
mod video;
mod whiteboard;
mod windows;
mod work;

use std::sync::Arc;

use office_app::assets::Sheet;
use office_app::input::Key;
use office_app::ui::canvas::{Draw, Picture, Point};
use office_core::agent::{Away, AwayReason, Desk, ProcessState, TurnState};
use office_core::api::{Command, FloorApi, SettingsApi};
use office_core::event::Activity;
use office_core::ids::QuestionId;
use office_core::machine::{Bay, MachinesView, Skin, Sprite};
use office_core::question::{Answer, Question, QuestionItem};
use office_core::todo::TodoStatus;
use office_sim::map::{Prop, PropKind, Zone, spot_tile};
use office_sim::sim::{Errand, Place, Visit, Worker};

use common::{agent_id, assistant, floor_id, machine, todos, user};
use desktop::{Desktop, FLOOR, FRAME, HELD, PROJECT, alpha, floor, prompt, reply};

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
    desktop.point(desktop.prop(&PropKind::Elevator));
    desktop.sees(&["Elevator - F2 | Switch floor"]);
    desktop.click_worker(1);
    desktop.sees(&["I am on floor two"]);
    desktop.send("For floor two");
    assert_eq!(second.take_commands(), [prompt("For floor two")]);
    assert!(first.take_commands().is_empty());
    assert_eq!(first.draft(agent_id(1)), "For floor one");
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
    desktop.key(Key::KEY_ESCAPE);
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

    // A second click on the agent gives the keyboard to the bubble again.
    desktop.click_at(FLOOR);
    assert_eq!(desktop.app.focus(), None);
    desktop.click_worker(1);
    assert_eq!(desktop.app.focus().as_deref(), Some("Boss"));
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

    // Escape stops the recording first, and then it closes the bubble.
    desktop.click("Mic");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.bubble().is_some() && !desktop.settings.dictation().recording);
    desktop.settings.finish();
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.bubble().is_none());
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
    desktop.point(desktop.prop(&PropKind::Whiteboard));
    desktop.sees(&["To-dos", "The board is empty"]);
    desktop.point(desktop.prop(&PropKind::Elevator));
    desktop.sees(&["Elevator - F1 | Switch floor"]);
    desktop.point(desktop.prop(&PropKind::ServerRack));
    desktop.sees(&["No jobs"]);
    desktop.point(desktop.prop(&PropKind::Desk(Desk::new(8).unwrap())));
    desktop.sees(&["Desk 8", "Free"]);
    let area = desktop.worker(1, 2).area();
    let at = Point::new((area.x + 16) as f32, (area.y + 20) as f32);
    desktop.point(desktop.room(at));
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
    desktop.point(desktop.prop(&PropKind::Whiteboard));
    desktop.sees(&[
        "To-dos: 0 of 15 done",
        "#1 In progress: Boss, Paint the wall",
        "+5 more",
    ]);
    desktop.point(desktop.room(Point::new(80.0, 145.0)));
    desktop.sees(&["Desk 1: Boss", "Works on #1 Paint the wall"]);
}

#[test]
fn each_thing_of_each_room_has_a_name() {
    for number in 1..=5 {
        let mut desktop = Desktop::new(&[floor(number, PROJECT, &["Boss"])]);
        let map = desktop.app.sim_mut().unwrap().map().clone();
        // A place where the prop is in front of the others.
        let place = |prop: &Prop| {
            let area = prop.sprite;
            (area.y..area.bottom())
                .flat_map(|y| (area.x..area.x + area.width).map(move |x| (x as f32, y as f32)))
                .find(|(x, y)| map.prop_at(*x, *y) == Some(prop))
        };
        for prop in map.props() {
            let name = match prop.kind {
                PropKind::Tv => "TV",
                PropKind::GitStation => "Git & GitHub",
                PropKind::Fridge => "Fridge",
                PropKind::Kitchenette(_) => "Kitchenette",
                PropKind::SnackMachine => "Snack machine",
                PropKind::Table => "Table",
                PropKind::Sofa(_) => "Sofa",
                PropKind::Beanbag(_) => "Beanbag",
                PropKind::Counter(_) => "Counter",
                PropKind::Bookshelf => "Bookshelf",
                PropKind::Planter => "Planter",
                PropKind::Dartboard => "Dartboard",
                PropKind::Picture(_) => "Picture",
                PropKind::Partition(_) => {
                    if let Some((x, y)) = place(prop) {
                        desktop.point(desktop.room(Point::new(x, y)));
                        assert!(!desktop.shows("Wall"), "floor {number}");
                    }
                    continue;
                }
                _ => continue,
            };
            let (x, y) = place(prop).unwrap_or_else(|| panic!("floor {number}: {prop:?}"));
            desktop.point(desktop.room(Point::new(x, y)));
            desktop.sees(&[name]);
        }
    }
}

/// In the first room, one desk is close to the next one.
#[test]
fn a_name_does_not_cover_the_employee_at_the_desk_above() {
    let names = ["Ada", "Bob", "Cleo", "Dan", "Eve", "Finn", "Gus", "Hana"];
    let floor = floor(1, PROJECT, &names);
    for number in 1..=8 {
        floor.change_agent(number, |agent| agent.summary.turn = TurnState::Active);
    }
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(30.0);
    for (above, name) in (1..).zip(&names[2..]) {
        let employee = desktop.worker(1, above);
        assert!(employee.arrived && employee.place == Place::Desk);
        let feet = employee.area().bottom() as f32;
        let text = desktop.find(name).unwrap();
        assert!(text.y >= feet, "{name}: {text:?} {feet}");
    }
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

#[test]
fn an_employee_is_between_the_two_rows_of_a_machine() {
    let floor = alpha();
    // The employees stand behind this one.
    let bay = Bay::try_from(5).unwrap();
    let sprite = Sprite::Skin(Skin::Terminal);
    floor.change(|view| {
        view.machines = Arc::new(MachinesView {
            machines: vec![machine(bay, sprite)],
            problem: None,
        });
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.size = (960, 512);
    let sim = desktop.app.sim_mut().unwrap();
    let info = sim.worker(agent_id(1)).unwrap().info.clone();
    let spot = sim.map().spots(Zone::Bay(bay))[1];
    let tile = spot_tile(spot);
    let mut worker = Worker::standing(info, tile, spot.facing, Place::Machine(bay));
    worker.arrived = true;
    worker.errands = vec![Errand::new(Place::Machine(bay), Visit::Tool, 60.0)];
    worker.errands[0].spot = Some(1);
    let area = worker.area();
    sim.scene_mut().0[0] = Some(worker);
    desktop.advance(FRAME);

    let commands = &desktop.app.ui.canvas.commands;
    let sheet = |command: &Draw| match command {
        Draw::Image {
            picture: Picture::Sheet(sheet),
            target,
            ..
        } => Some((*sheet, target.y)),
        _ => None,
    };
    // Each draw of the machine has the clip of its row before it.
    let rows: Vec<(usize, f32)> = commands
        .windows(2)
        .enumerate()
        .filter_map(|(i, pair)| match (&pair[0], sheet(&pair[1])) {
            (Draw::Clip(Some(row)), Some((Sheet::Terminal, _))) => Some((i, row.y)),
            _ => None,
        })
        .collect();
    let employee = commands.iter().position(
        |command| matches!(sheet(command), Some((Sheet::Employee(_), y)) if y == area.y as f32),
    );
    let (upper, lower) = (rows[0], rows[1]);
    assert_eq!(rows.len(), 2);
    assert!(upper.0 < employee.unwrap() && employee.unwrap() < lower.0);
    assert_eq!((upper.1, lower.1), (384.0, 416.0));
    // The console covers only the feet.
    assert_eq!(area.bottom() - lower.1 as i32, 6);
}
