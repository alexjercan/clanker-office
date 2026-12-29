//! The coffee table: the team, a retro, a message for everybody, and dictation.

use std::sync::Arc;

use office_app::input::Key;
use office_core::agent::{Away, AwayReason, TurnState};
use office_core::api::{Command, FloorApi};
use office_sim::map::PropKind;
use office_sim::sim::Place;

use crate::common::{FakeFloor, SettingsCall, agent_id, assistant, floor_id};
use crate::desktop::{Desktop, FLOOR, PROJECT, floor};

const TABLE: PropKind = PropKind::CoffeeTable;
const QUESTION: &str = "Quick friendly team retro at the coffee table";
const COMBINE: &str = "You combine the notes of the team retro";
const TAKEAWAYS: &str = "1. Say it in AGENTS.md.";
const NAMES: [&str; 3] = ["Boss", "Ada", "Bob"];
const TABS: [&str; 3] = ["Team", "Team Retro", "All-Hands"];

fn team() -> Arc<FakeFloor> {
    let floor = floor(1, PROJECT, &NAMES);
    for id in [2, 3] {
        floor.change_agent(id, |agent| agent.summary.reporting_to = Some(agent_id(1)));
    }
    floor
}

/// Bob thinks for a long time about a retro. The others answer at once.
fn slow_bob(name: &str, turn: usize, prompt: &str) -> Option<String> {
    if prompt.starts_with(COMBINE) {
        return Some(TAKEAWAYS.into());
    }
    let waits = name == "Bob" && prompt.starts_with(QUESTION);
    (!waits).then(|| format!("{name} in turn {turn}"))
}

/// The prompts of an agent since the last call.
fn prompts(floor: &FakeFloor) -> Vec<(u32, String)> {
    let commands = floor.take_commands().into_iter();
    commands
        .map(|command| match command {
            Command::Prompt { agent, text } => (agent.get(), text),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn answer(floor: &FakeFloor, agent: u32, text: &str) {
    floor.add_record(agent, assistant(text));
    floor.change_agent(agent, |agent| agent.summary.turn = TurnState::Idle);
}

impl Desktop {
    fn open_table(&mut self, tab: &str) {
        self.open(&TABLE);
        self.press("Tab", tab);
    }

    fn close_table(&mut self) {
        self.key(Key::KEY_ESCAPE);
        assert!(!self.has_window());
    }
}

#[test]
fn each_tab_has_its_controls() {
    let floor = team();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.point(desktop.prop(&TABLE));
    desktop.sees(&["Coffee table", "Click for the team"]);
    desktop.open(&TABLE);
    let mut names: Vec<&str> = desktop.controls().iter().map(|control| control.0).collect();
    names.dedup();
    assert_eq!(names, ["X", "Tab", "Call Break", "Employees"]);
    desktop.sees(&["Boss", "Reports to you", "Reports to Boss"]);
    let close = desktop.control("X", "").unwrap();
    for (tab, hidden) in TABS.into_iter().zip([
        ["Message", "Mic", "Start Retro"],
        ["Send", "Call Break", "Employees"],
        ["Send", "Start Retro", "Call Break"],
    ]) {
        desktop.press("Tab", tab);
        for name in hidden {
            assert!(!desktop.offers(name), "{tab} has {name}");
        }
        assert_eq!(desktop.control("X", ""), Some(close), "{tab} has its size");
    }
}

#[test]
fn a_break_calls_only_idle_employees() {
    let floor = team();
    floor.change_agent(3, |agent| agent.summary.turn = TurnState::Active);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.wait(12.0);
    desktop.open(&TABLE);
    desktop.press("Call Break", "");
    assert!(!desktop.has_window(), "the room is visible");
    assert!(
        floor.take_commands().is_empty(),
        "a break sends no messages"
    );
    desktop.wait(5.0);
    let spots: Vec<_> = [1, 2].map(|id| desktop.worker(1, id).area()).into();
    assert_ne!((spots[0].x, spots[0].y), (spots[1].x, spots[1].y));
    for id in [1, 2] {
        assert_eq!(desktop.worker(1, id).place, Place::CoffeeTable);
    }
    assert_eq!(desktop.worker(1, 3).place, Place::Desk);
    // The break ends without a click.
    desktop.wait(120.0);
    for id in [1, 2] {
        assert_ne!(desktop.worker(1, id).place, Place::CoffeeTable);
    }
}

#[test]
fn one_agent_combines_a_retro() {
    let floor = team();
    floor.set_answers(slow_bob);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_table("Team Retro");
    desktop.sees(&["Everybody answers here, and the boss combines the takeaways."]);
    desktop.press("Start Retro", "");
    let sent = prompts(&floor);
    let agents: Vec<u32> = sent.iter().map(|(agent, _)| *agent).collect();
    assert_eq!(agents, [1, 2, 3]);
    assert!(sent.iter().all(|(_, text)| text.starts_with(QUESTION)));
    desktop.wait(6.0);
    for id in [1, 2, 3] {
        assert_eq!(desktop.worker(1, id).place, Place::CoffeeTable);
    }
    desktop.sees(&["Boss in turn 1", "Ada in turn 1"]);
    // The takeaways need all answers, and a running retro does not start again.
    assert!(!desktop.offers("Start Retro") && !desktop.shows("Combined takeaways"));
    desktop.write("Too early");
    assert!(!desktop.offers("Send"));
    assert!(prompts(&floor).is_empty());

    answer(&floor, 3, "Bob had no blocker");
    desktop.wait(1.0);
    let sent = prompts(&floor);
    let [(1, prompt)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert!(prompt.starts_with(COMBINE));
    let notes = "\n\nBoss: Boss in turn 1\n\nAda: Ada in turn 1\n\nBob: Bob had no blocker";
    assert!(prompt.ends_with(notes), "{prompt}");
    desktop.sees(&["Combined takeaways", TAKEAWAYS, "AGENTS.md"]);
    assert!(desktop.offers("Start Retro"));

    // A reply goes only to the agent with the takeaways.
    desktop.key(Key::KEY_ENTER);
    let reply = (1, "Too early".to_owned());
    assert_eq!(prompts(&floor), [reply]);
    desktop.wait(1.0);
    desktop.sees(&["To Boss", "Boss in turn 3"]);
    desktop.close_table();
    desktop.point(FLOOR);
    desktop.wait(12.0);
    desktop.point(desktop.prop(&TABLE));
    desktop.sees(&["Team Retro: 1 of 1 answered"]);
}

#[test]
fn a_retro_goes_on_without_the_user() {
    let first = team();
    let second = floor(2, "/projects/beta", &["Mira"]);
    first.set_answers(slow_bob);
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    desktop.open_table("Team Retro");
    desktop.press("Start Retro", "");
    desktop.wait(1.0);
    assert_eq!(prompts(&first).len(), 3);
    desktop.app.visit(floor_id(2));
    desktop.wait(1.0);
    assert_eq!(desktop.app.active(), Some(floor_id(2)));
    answer(&first, 3, "Bob had no blocker");
    desktop.wait(1.0);
    let sent = prompts(&first);
    assert!(
        sent.len() == 1 && sent[0].1.starts_with(COMBINE),
        "{sent:?}"
    );
    // The other floor has its own table.
    desktop.open_table("Team Retro");
    assert!(!desktop.shows(TAKEAWAYS) && desktop.offers("Start Retro"));
    desktop.close_table();
    desktop.click_at(desktop.prop(&PropKind::Elevator));
    desktop.key(Key::KEY_ESCAPE);
    assert!(prompts(&second).is_empty());

    desktop.app.visit(floor_id(1));
    desktop.wait(1.0);
    desktop.open(&TABLE);
    desktop.sees(&[TAKEAWAYS]);
}

#[test]
fn a_message_for_everybody_tells_who_missed_it() {
    let floor = team();
    floor.set_answers(|name, _, prompt| Some(format!("{name} heard: {prompt}")));
    floor.change_agent(1, |agent| agent.summary.waiting = true);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_table("All-Hands");
    desktop.write("Release is on Friday");
    desktop.press("Send", "");
    assert_eq!(desktop.message(), "1 of 3 agents did not get the message.");
    desktop.wait(1.0);
    desktop.sees(&["To everybody", "Ada heard: Release is on Friday"]);
    let list = desktop.control("Messages", "").unwrap();
    desktop.wheel(list.center(), 50.0);
    desktop.sees(&["Did not get it. Answer its question first."]);
    assert!(!desktop.offers("Send"), "the sent text is gone");
    assert_eq!(prompts(&floor).len(), 3);

    // The text stays when the window closes or another tab opens.
    floor.change_agent(1, |agent| agent.summary.waiting = false);
    desktop.write("Thanks");
    desktop.close_table();
    desktop.open_table("Team Retro");
    assert!(!desktop.shows("Friday") && !desktop.shows("Thanks"));
    desktop.press("Tab", "All-Hands");
    desktop.press("Send", "");
    assert_eq!(desktop.message(), "");
    desktop.wait(1.0);
    desktop.sees(&["Bob heard: Thanks"]);
    prompts(&floor);

    // A private message is not part of the meeting.
    let command = Command::Prompt {
        agent: agent_id(3),
        text: "Only for you".into(),
    };
    floor.execute(command).unwrap();
    desktop.wait(1.0);
    assert!(!desktop.shows("Only for you"));
}

#[test]
fn nobody_gets_a_message_that_the_engine_refuses() {
    let floor = floor(1, PROJECT, &["Ada"]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_table("All-Hands");
    desktop.write("Hello");
    floor.fail_next("The disk is full.");
    desktop.press("Send", "");
    assert_eq!(desktop.message(), "1 of 1 agents did not get the message.");
    desktop.sees(&["Not sent", "The disk is full."]);
    // The text is still in the field.
    assert!(desktop.offers("Send"));

    // An empty office has nobody for a message or a break.
    floor.change(|view| view.agents.clear());
    desktop.frame();
    assert!(!desktop.offers("Send"));
    desktop.press("Tab", "Team");
    assert!(!desktop.offers("Call Break"));
    desktop.sees(&["Nobody works here yet. Click a free desk to hire somebody."]);
}

#[test]
fn an_away_employee_returns_from_the_table() {
    let floor = team();
    floor.change_agent(2, |agent| {
        agent.summary.away = Some(Away {
            reason: AwayReason::StartFailed,
            detail: None,
            until: None,
            substitute: None,
        });
    });
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&TABLE);
    assert_eq!(desktop.items("Return"), ["Ada"]);
    floor.fail_next("The harness could not start.");
    desktop.press("Return", "Ada");
    assert_eq!(desktop.message(), "The harness could not start.");
    floor.take_commands();
    desktop.press("Return", "Ada");
    let agent = agent_id(2);
    assert_eq!(floor.take_commands(), [Command::Return { agent }]);
    assert_eq!(desktop.message(), "Employee returned.");
}

#[test]
fn the_microphone_writes_into_the_message() {
    let floor = team();
    floor.set_answers(|name, _, prompt| Some(format!("{name} heard: {prompt}")));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_table("All-Hands");
    let missing = "Open the clock settings and select Dictation.";
    desktop.settings.fail_next(missing);
    desktop.press("Mic", "");
    assert_eq!(desktop.message(), missing);
    desktop.press("Mic", "");
    assert_eq!(desktop.message(), "");
    desktop.settings.say("hello world");
    desktop.frame();
    assert!(desktop.offers("Rec") && !desktop.offers("Send"));
    desktop.press("Rec", "");
    desktop.settings.say("again");
    desktop.settings.finish();
    desktop.frame();
    desktop.press("Send", "");
    assert_eq!(prompts(&floor)[0].1, "hello world again");

    // Enter stops the recording, and sends the message after the last text.
    desktop.press("Mic", "");
    desktop.settings.say("send this");
    desktop.key(Key::KEY_ENTER);
    assert!(floor.take_commands().is_empty());
    desktop.settings.say("now");
    desktop.settings.finish();
    desktop.frame();
    assert_eq!(prompts(&floor)[0].1, "send this now");

    // The end of the window stops the recording, and the end of the tab drops it.
    desktop.settings.take_calls();
    desktop.press("Mic", "");
    desktop.press("X", "");
    assert!(!desktop.has_window());
    let stopped = [SettingsCall::StartDictation, SettingsCall::StopDictation];
    assert_eq!(desktop.settings.take_calls(), stopped);
    desktop.settings.finish();
    desktop.frame();
    let canceled = [SettingsCall::StartDictation, SettingsCall::CancelDictation];
    desktop.open(&TABLE);
    assert!(desktop.offers("Mic") && !desktop.offers("Send"));
    desktop.press("Mic", "");
    desktop.press("Tab", "Team Retro");
    assert_eq!(desktop.settings.take_calls(), canceled);
}
