//! The computer of a desk.

use office_app::input::{Event, Key, Modifiers, Poll};
use office_app::ui::canvas::{Point, Rect};
use office_core::agent::{Avatar, Away, AwayReason, Desk, TurnState};
use office_core::api::{AgentForm, Command, FloorApi, SettingsApi};
use office_core::harness::{AgentConfig, Harness, Thinking};
use office_core::ids::QuestionId;
use office_core::question::{Answer, Question, QuestionItem};
use office_sim::map::{PropKind, RoomMap};
use serde_json::{Value, json};

use crate::common::{FakeFloor, agent_id, assistant, floor_id, user};
use crate::desktop::{Desktop, FLOOR, HELD, alpha, floor, prompt};

const PLAIN: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
    logo: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..PLAIN
};
const DIGITS: [[Key; 2]; 8] = [
    [Key::KEY_ONE, Key::KEY_KP_1],
    [Key::KEY_TWO, Key::KEY_KP_2],
    [Key::KEY_THREE, Key::KEY_KP_3],
    [Key::KEY_FOUR, Key::KEY_KP_4],
    [Key::KEY_FIVE, Key::KEY_KP_5],
    [Key::KEY_SIX, Key::KEY_KP_6],
    [Key::KEY_SEVEN, Key::KEY_KP_7],
    [Key::KEY_EIGHT, Key::KEY_KP_8],
];

fn desk_point(desktop: &Desktop, desk: u8) -> Point {
    let map = RoomMap::office(floor_id(1), &[]);
    let kind = PropKind::Desk(Desk::new(desk).unwrap());
    let area = map.props().iter().find(|prop| prop.kind == kind);
    let area = area.unwrap().sprite;
    // Below the plate with the name.
    let at = Point::new((area.x + area.width / 2) as f32, (area.y + 49) as f32);
    desktop.room(at)
}

impl Desktop {
    pub fn desk(&self) -> Option<u8> {
        self.app.computer().map(|computer| computer.desk().get())
    }

    pub fn typed(&self) -> &str {
        &self.app.computer().unwrap().chat().unwrap().draft
    }

    pub fn open_desk(&mut self, desk: u8) {
        self.key(DIGITS[usize::from(desk) - 1][0]);
        assert_eq!(self.desk(), Some(desk));
    }

    fn replace(&mut self, text: &str) {
        self.key_with(Key::KEY_A, HELD);
        self.key(Key::KEY_BACKSPACE);
        self.write(text);
        assert_eq!(self.typed(), text);
    }

    fn choose(&mut self, field: &str, item: &str) {
        self.press(field, "");
        self.press("Choice", item);
        assert!(self.items("Choice").is_empty());
    }
}

fn open(floor: &std::sync::Arc<FakeFloor>, desk: u8) -> Desktop {
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open_desk(desk);
    desktop
}

pub fn call(name: &str, input: Value, output: &str) -> Value {
    json!({
        "type": "tool", "name": name, "state": "done",
        "report": {"harness": "pi", "input": input, "output": {"content": [{"type": "text", "text": output}]}},
    })
}

#[test]
fn a_free_desk_has_a_form_for_a_new_agent() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop
        .settings
        .set_prompts(&[("Team Lead", "Lead."), ("Engineer", "Build things.")]);
    desktop.settings.set_skills(&["questions", "todos"]);
    desktop.click_at(desk_point(&desktop, 3));
    assert_eq!(desktop.desk(), Some(3));
    desktop.sees(&["Hire an agent", "Desk 3"]);
    desktop.press("Hire", "");
    desktop.sees(&["Enter a name."]);

    desktop.fill("Name", "Ada");
    desktop.choose("Harness", "Claude Code");
    desktop.press("Avatar", "6");
    desktop.press("Thinking", "High");
    desktop.choose("Reports to", "Boss");
    desktop.press("Preset", "");
    assert_eq!(desktop.items("Choice"), ["Team Lead", "Engineer"]);
    desktop.press("Choice", "Engineer");
    assert_eq!(desktop.items("Skill"), ["questions", "todos"]);
    desktop.fill("Auto-compact at", "many");
    desktop.press("Hire", "");
    desktop.sees(&["Enter a token count such as 250K, or leave it blank."]);
    desktop.fill("Auto-compact at", "90K");
    desktop.press("Auto-claim to-dos", "");
    desktop.press("Skill", "todos");
    assert!(floor.take_commands().is_empty());

    // The engine can still refuse. The form stays.
    floor.fail_next("No more agents.");
    desktop.press("Hire", "");
    desktop.sees(&["No more agents."]);
    floor.take_commands();
    desktop.press("Hire", "");
    assert_eq!(desktop.desk(), None);
    let commands = floor.take_commands();
    let [Command::Hire { desk, form }] = commands.as_slice() else {
        panic!("{commands:?}");
    };
    assert_eq!(*desk, Desk::new(3));
    assert_eq!(form.name, "Ada");
    assert_eq!(form.config.harness(), Harness::Claude);
    assert_eq!(form.config.thinking(), Thinking::High);
    assert_eq!(form.avatar.get(), 6);
    assert_eq!(form.parent, Some(agent_id(1)));
    assert_eq!(
        (form.compact_threshold, form.auto_claim_todos),
        (90_000, true)
    );
    assert_eq!(form.initial_prompt, "Build things.");
    let skills: Vec<&str> = form.skills.iter().map(|skill| skill.as_str()).collect();
    assert_eq!(skills, ["todos"]);
}

#[test]
fn a_look_that_another_agent_has_cannot_be_chosen() {
    let floor = floor(1, "/projects/alpha", &["Ada", "Bob", "Cleo"]);
    let look = |id, look| {
        floor.change_agent(id, |agent| {
            agent.summary.avatar = Avatar::new(look).unwrap();
        });
    };
    look(3, 9);
    let mut desktop = open(&floor, 8);
    let first = desktop.control("Avatar", "3").unwrap();
    let step = desktop.control("Avatar", "4").unwrap().x - first.x;
    assert_eq!(desktop.items("Avatar").len(), 13);
    for taken in ["1", "2", "9"] {
        assert!(desktop.control("Avatar", taken).is_none(), "{taken}");
    }
    let hired = |desktop: &mut Desktop| {
        floor.take_commands();
        floor.fail_next("Not now.");
        desktop.press("Hire", "");
        match floor.take_commands().as_slice() {
            [Command::Hire { form, .. }] => form.avatar.get(),
            commands => panic!("{commands:?}"),
        }
    };
    desktop.fill("Name", "Dan");
    assert_eq!(hired(&mut desktop), 3, "the first free look");
    // The place of look 2.
    let middle = first.center();
    desktop.click_at(Point {
        x: middle.x - step,
        ..middle
    });
    assert_eq!(hired(&mut desktop), 3);
    desktop.press("Avatar", "16");
    assert_eq!(hired(&mut desktop), 16);

    // The look of an agent that left is free again.
    floor.change(|view| view.agents.retain(|agent| agent.summary.id != agent_id(2)));
    desktop.frame();
    desktop.press("Avatar", "2");
    assert_eq!(hired(&mut desktop), 2);
}

#[test]
fn the_looks_are_in_two_rows_in_each_window() {
    let floor = floor(1, "/projects/alpha", &[]);
    for size in [(1280, 720), (960, 512), (640, 360)] {
        let mut desktop = Desktop::new(std::slice::from_ref(&floor));
        desktop.size = size;
        desktop.frame();
        desktop.open_desk(4);
        let mut areas: Vec<Rect> = Vec::new();
        for i in 1..=16 {
            let look = i.to_string();
            let harness = desktop.find("Reports to").unwrap().center();
            for _ in 0..20 {
                if desktop.control("Avatar", &look).is_some() {
                    break;
                }
                desktop.wheel(harness, -1.0);
            }
            areas.push(desktop.control("Avatar", &look).expect(&look));
        }
        let (top, bottom) = areas.split_at(8);
        for (above, below) in top.iter().zip(bottom) {
            assert_eq!(above.y, top[0].y, "{size:?}");
            assert_eq!((below.x, below.y), (above.x, bottom[0].y), "{size:?}");
            assert!(below.y >= above.bottom(), "{size:?}");
        }
        assert!(top.windows(2).all(|pair| pair[1].x >= pair[0].right()));
        let label = desktop.find("Harness").unwrap();
        assert!(label.y >= bottom[0].bottom(), "{size:?}");
        assert!(top.iter().all(|area| area.width >= 24.0), "{size:?}");
    }
}

#[test]
fn settings_change_an_agent_but_not_its_identity() {
    let floor = floor(1, "/projects/alpha", &["Ada", "Bob", "Cleo"]);
    floor.change_agent(2, |agent| agent.summary.parent = Some(agent_id(1)));
    floor.change_agent(3, |agent| agent.summary.parent = Some(agent_id(2)));
    let mut desktop = open(&floor, 1);
    desktop.settings.set_skills(&["todos"]);
    desktop.press("Settings", "");
    for locked in ["Name", "Avatar", "Harness"] {
        assert!(desktop.control(locked, "").is_none(), "{locked} is locked");
    }
    // Everybody else is below Ada.
    desktop.press("Reports to", "");
    assert_eq!(desktop.items("Choice"), ["You (Boss)"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.items("Choice").is_empty());
    assert_eq!(desktop.desk(), Some(1), "Escape closed only the menu");

    desktop.fill("Auto-compact at", "80K");
    desktop.fill("Instructions", "Lead the team.");
    desktop.press("Skill", "todos");
    desktop.press("Save", "");
    desktop.sees(&["Saved."]);
    let config = AgentConfig::new(Harness::Pi, "test/gpt", Thinking::Minimal).unwrap();
    let old = floor.view().agents[0].summary.clone();
    assert_eq!(
        floor.take_commands(),
        [Command::Edit {
            agent: agent_id(1),
            form: AgentForm {
                name: "Ada".into(),
                config,
                avatar: old.avatar,
                parent: None,
                compact_threshold: 80_000,
                auto_claim_todos: old.auto_claim_todos,
                initial_prompt: "Lead the team.".into(),
                skills: vec!["todos".parse().unwrap()],
            },
        }]
    );
    desktop.key(Key::KEY_ESCAPE);
    desktop.open_desk(2);
    desktop.press("Settings", "");
    desktop.press("Reports to", "");
    // Cleo is below Bob, so she cannot be his boss.
    assert_eq!(desktop.items("Choice"), ["You (Boss)", "Ada"]);
}

#[test]
fn fire_asks_first() {
    let floor = alpha();
    let mut desktop = open(&floor, 2);
    desktop.press("Settings", "");
    let fire = desktop.control("Fire...", "").unwrap();
    let save = desktop.control("Save", "").unwrap();
    assert!(save.x - fire.right() > 400.0, "Fire is far from Save");
    desktop.press("Fire...", "");
    desktop.sees(&["Fire Helper?"]);
    let keep = desktop.control("Keep", "").unwrap();
    let confirm = desktop.control("Yes, fire", "").unwrap();
    assert!(confirm.x - keep.right() > 60.0);
    assert!(confirm.x > fire.right(), "a double click does not confirm");
    desktop.press("Keep", "");
    assert!(floor.take_commands().is_empty());

    floor.fail_next("Wait for the agent to stop.");
    desktop.press("Fire...", "");
    desktop.press("Yes, fire", "");
    desktop.sees(&["Wait for the agent to stop."]);
    floor.take_commands();
    desktop.press("Fire...", "");
    desktop.press("Yes, fire", "");
    assert_eq!(desktop.desk(), None);
    let agent = agent_id(2);
    assert_eq!(floor.take_commands(), [Command::Fire { agent }]);
}

#[test]
fn the_digits_open_the_computers() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    for (keys, desk) in DIGITS.iter().zip(1..) {
        for key in keys {
            desktop.key(*key);
            assert_eq!(desktop.desk(), Some(desk));
            desktop.key(Key::KEY_ESCAPE);
            assert_eq!(desktop.desk(), None);
        }
    }
    for modifiers in [
        HELD,
        Modifiers { alt: true, ..PLAIN },
        Modifiers {
            logo: true,
            ..PLAIN
        },
    ] {
        desktop.key_with(Key::KEY_TWO, modifiers);
        assert_eq!(desktop.desk(), None);
    }

    // The digit that opens the computer is not text. The next ones are.
    let input = &mut desktop.app.ui.input;
    for (key, text) in [(Key::KEY_ONE, '1'), (Key::KEY_TWO, '2')] {
        let modifiers = PLAIN;
        input.push(Event::Key { key, modifiers });
        input.push(Event::Text(text));
    }
    desktop.frame();
    assert_eq!((desktop.desk(), desktop.typed()), (Some(1), "2"));
    desktop.write("34");
    assert_eq!((desktop.desk(), desktop.typed()), (Some(1), "234"));
    desktop.key(Key::KEY_ESCAPE);

    // A bubble gets the digits as text.
    desktop.click_worker(2);
    desktop.key(Key::KEY_FIVE);
    desktop.write("5");
    assert_eq!((desktop.draft(), desktop.desk()), ("5", None));
}

#[test]
fn a_click_on_a_desk_opens_its_computer_beside_the_bubble() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.click_worker(1);
    desktop.write("A draft");
    desktop.click_at(desk_point(&desktop, 6));
    assert_eq!(desktop.desk(), Some(6));
    assert!(desktop.app.bubble().is_some());
    // The bubble becomes the computer of its agent.
    desktop.move_window("Desk 6", Point::new(900.0, 500.0));
    desktop.click_at(desk_point(&desktop, 1));
    assert_eq!(desktop.desk(), Some(1));
    assert!(desktop.app.bubble().is_none());
    assert_eq!(desktop.typed(), "A draft");
    assert_eq!(desktop.app.windows(), ["Desk 6", "Boss"]);
}

#[test]
fn a_click_outside_keeps_the_computer() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    // A drag that starts in the window can end outside.
    desktop.open_desk(4);
    desktop.fill("Name", "Selected");
    let name = desktop.control("Name", "").unwrap().center();
    let drag = |mouse, click| Poll {
        mouse,
        click,
        button_down: true,
        ..Poll::default()
    };
    desktop.app.ui.input.add(drag(name, true));
    desktop.frame();
    desktop.app.ui.input.add(drag(FLOOR, false));
    desktop.frame();
    desktop.put_aside("Desk 4");
    desktop.point(FLOOR);
    assert_eq!(desktop.desk(), Some(4));

    desktop.press("Reports to", "");
    assert!(!desktop.items("Choice").is_empty());
    desktop.click_at(FLOOR);
    assert!(desktop.items("Choice").is_empty());
    assert_eq!((desktop.desk(), desktop.app.focus()), (Some(4), None));
}

#[test]
fn the_computer_shows_the_work_and_keeps_the_draft() {
    let floor = alpha();
    let mut records = vec![user("Make many calls")];
    for i in 0..6 {
        records.push(call(
            "bash",
            json!({"command": format!("echo {i}")}),
            &format!("output {i}"),
        ));
    }
    records.push(assistant("pi turn 1: done"));
    floor.set_transcript(1, &records);
    let mut desktop = open(&floor, 1);
    desktop.sees(&["Make many calls", "6 TOOL CALLS", "pi turn 1: done"]);
    assert!(!desktop.shows("echo 1"));
    desktop.press("Group", "");
    desktop.sees(&["EXEC", "echo 0", "echo 2"]);
    desktop.press("bash", "");
    desktop.sees(&["SHELL OUTPUT"]);
    desktop.press("Group", "");
    assert!(!desktop.shows("echo 0"));

    // Send is Stop during a turn, until there is text to send.
    assert!(desktop.shows("Send") && !desktop.shows("Stop"));
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    desktop.frame();
    assert!(desktop.shows("Stop") && !desktop.shows("Send"));
    desktop.write("Go left");
    assert!(desktop.shows("Send") && !desktop.shows("Stop"));
    desktop.key(Key::KEY_ENTER);
    desktop.press("Stop", "");
    let agent = agent_id(1);
    assert_eq!(
        floor.take_commands(),
        [prompt("Go left"), Command::Cancel { agent }]
    );
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Idle);

    // The pages, the computer and the bubble have one draft.
    desktop.replace("Not sent");
    desktop.press("Settings", "");
    desktop.press("Activity", "");
    assert_eq!(desktop.typed(), "Not sent");
    desktop.press("X", "");
    desktop.wait(1.0);
    desktop.click_worker(1);
    assert_eq!(desktop.draft(), "Not sent");
    desktop.write(" yet");
    desktop.key(Key::KEY_ESCAPE);
    desktop.open_desk(1);
    assert_eq!(desktop.typed(), "Not sent yet");
}

#[test]
fn a_long_conversation_scrolls_back() {
    let floor = alpha();
    let records: Vec<Value> = (0..40).map(|i| user(&format!("Message {i:02}"))).collect();
    floor.set_transcript(1, &records);
    let mut desktop = open(&floor, 1);
    desktop.sees(&["Message 39"]);
    let wheel = |mouse, wheel| Poll {
        mouse,
        wheel,
        ..Poll::default()
    };
    let middle = desktop.app.window_area("Boss").unwrap().center();
    desktop.app.ui.input.add(wheel(middle, 1.0));
    desktop.frame();
    assert!(!desktop.shows("Message 39"));
    // The place stays while the agent writes.
    let first = desktop.find("Message 3").map(|area| area.y);
    let mut more = records.clone();
    more.push(assistant("New answer"));
    floor.set_transcript(1, &more);
    desktop.frame();
    assert!(!desktop.shows("New answer"));
    assert_eq!(desktop.find("Message 3").map(|area| area.y), first);
    desktop.app.ui.input.add(wheel(middle, 90.0));
    desktop.frame();
    desktop.sees(&["Message 00"]);
    desktop.app.ui.input.add(wheel(middle, -90.0));
    desktop.frame();
    desktop.sees(&["New answer"]);
}

#[test]
fn a_question_takes_the_place_of_the_message_box() {
    let floor = alpha();
    let id = QuestionId::new(1).unwrap();
    let items = vec![QuestionItem {
        text: "Which color?".into(),
        options: vec!["Red".into(), "Blue".into()],
        allow_multiple: false,
        allow_freeform: true,
    }];
    let mut desktop = open(&floor, 1);
    desktop.write("Kept");
    floor.change_agent(1, |agent| {
        agent.question = Some(Question { id, items });
        agent.summary.waiting = true;
    });
    desktop.frame();
    desktop.sees(&["Which color?", "[ ] Red", "Type an answer..."]);
    desktop.key(Key::KEY_DOWN);
    desktop.key(Key::KEY_DOWN);
    desktop.write("Green");
    desktop.press("Submit", "");
    let answers = vec![Answer {
        choices: Vec::new(),
        text: "Green".into(),
    }];
    assert_eq!(
        floor.take_commands(),
        [Command::Answer {
            agent: agent_id(1),
            question: id,
            answers
        }]
    );
    floor.change_agent(1, |agent| {
        agent.question = None;
        agent.summary.waiting = false;
    });
    desktop.frame();
    assert_eq!(desktop.typed(), "Kept");
}

#[test]
fn a_long_question_keeps_the_header_of_a_low_window() {
    let floor = alpha();
    let id = QuestionId::new(1).unwrap();
    let items = vec![QuestionItem {
        text: format!("First words. {}", "A long question scrolls. ".repeat(60)),
        options: vec!["Red".into(), "Blue".into()],
        allow_multiple: false,
        allow_freeform: true,
    }];
    for size in [(960, 512), (640, 360)] {
        let mut desktop = open(&floor, 1);
        desktop.size = size;
        let items = items.clone();
        floor.change_agent(1, |agent| {
            agent.question = Some(Question { id, items });
            agent.summary.waiting = true;
        });
        desktop.frame();
        desktop.frame();
        let header = desktop.find("Context").unwrap();
        let question = desktop.find("First words.").unwrap();
        assert!(question.y > header.bottom(), "{size:?}");
        desktop.sees(&["[ ] Blue", "Type an answer..."]);
    }
}

#[test]
fn a_side_question_works_in_the_computer() {
    let floor = alpha();
    let mut desktop = open(&floor, 1);
    desktop.send("/btw Is it done?");
    assert_eq!(
        floor.take_commands(),
        [Command::SideQuestion {
            agent: agent_id(1),
            text: "Is it done?".into(),
        }]
    );
    floor.set_transcript(
        1,
        &[json!({
            "type": "btw", "question": "Is it done?", "answer": "Almost.", "state": "done",
        })],
    );
    desktop.frame();
    desktop.sees(&["Is it done?"]);
    assert!(!desktop.shows("Almost."));
    desktop.press("/btw", "");
    desktop.sees(&["Almost."]);
}

#[test]
fn every_message_has_a_copy_button() {
    let floor = alpha();
    floor.set_transcript(1, &[user("First\nmessage"), assistant("**Bold** answer")]);
    let mut desktop = open(&floor, 1);
    assert_eq!(desktop.items("Copy").len(), 2);
    desktop.press("Copy", "");
    assert_eq!(desktop.copied.as_deref(), Some("**Bold** answer"));
    desktop.sees(&["Copied!"]);
    desktop.wait(3.0);
    assert!(!desktop.shows("Copied!"));
}

#[test]
fn old_messages_have_their_date() {
    let floor = alpha();
    let mut old = user("Long ago");
    // The fixture clock is at noon of the first day of 1970.
    old["at"] = json!(3_600);
    let mut new = user("Now");
    new["at"] = json!(3 * 86_400 + 43_140);
    floor.set_transcript(1, &[old, user("No time"), new]);
    let mut desktop = open(&floor, 1);
    desktop.now += 3 * 86_400;
    desktop.frame();
    desktop.sees(&["You Jan 01, 01:00", "You 11:59"]);
}

#[test]
fn an_away_agent_returns_from_its_computer() {
    let floor = alpha();
    floor.change_agent(1, |agent| {
        agent.summary.away = Some(Away {
            reason: AwayReason::UsageLimit,
            detail: None,
            until: None,
            substitute: None,
        });
    });
    let mut desktop = open(&floor, 1);
    desktop.sees(&["Boss, Away"]);
    desktop.write("Keep this draft");
    floor.fail_next("Boss is away. Click Return first.");
    desktop.press("Send", "");
    desktop.sees(&["Boss is away. Click Return first."]);
    assert_eq!(desktop.typed(), "Keep this draft");
    floor.take_commands();
    desktop.press("Return", "");
    let agent = agent_id(1);
    assert_eq!(floor.take_commands(), [Command::Return { agent }]);
    floor.change_agent(1, |agent| agent.summary.away = None);
    desktop.frame();
    assert!(desktop.control("Return", "").is_none());
    desktop.key(Key::KEY_ENTER);
    assert_eq!(floor.take_commands(), [prompt("Keep this draft")]);
}

#[test]
fn closing_the_computer_ends_the_dictation() {
    let floor = alpha();
    let mut desktop = open(&floor, 1);
    desktop.press("Mic", "");
    desktop.settings.say("hello world");
    desktop.frame();
    desktop.sees(&["Rec"]);
    assert_eq!(desktop.typed(), "hello world");
    desktop.press("X", "");
    assert!(!desktop.settings.dictation().recording);
    desktop.settings.finish();
    desktop.frame();
    desktop.open_desk(1);
    desktop.sees(&["Mic"]);
    assert_eq!(desktop.typed(), "hello world");
}

#[test]
fn text_after_a_click_on_the_conversation_goes_to_the_message_box() {
    let floor = alpha();
    floor.set_transcript(1, &[user("Select this text")]);
    let mut desktop = open(&floor, 1);
    let text = desktop.find("Select this text").unwrap();
    desktop.click_at(text.center());
    desktop.write("typed after a click");
    assert_eq!(desktop.typed(), "typed after a click");
}

/// All these events arrive in one slow frame. The old draft has its caret at its end.
#[test]
fn input_of_a_slow_frame_keeps_its_order() {
    const OLD: &str = "old text";
    let key = |key| Event::Key {
        key,
        modifiers: PLAIN,
    };
    let with = |key, modifiers| Event::Key { key, modifiers };
    let text = Event::Text;
    let all = with(Key::KEY_A, HELD);
    let backspace = key(Key::KEY_BACKSPACE);
    let cases: Vec<(Vec<Event>, String)> = vec![
        (vec![all, backspace], String::new()),
        (vec![all, text('x')], "x".into()),
        (
            vec![backspace, text('x'), key(Key::KEY_LEFT), text('y')],
            "old texyx".into(),
        ),
        (
            vec![key(Key::KEY_HOME), text('z'), key(Key::KEY_END), text('z')],
            "zold textz".into(),
        ),
        (vec![with(Key::KEY_ENTER, SHIFT)], format!("{OLD}\n")),
        (vec![key(Key::KEY_ENTER), text('x')], "x".into()),
        (vec![with(Key::KEY_HOME, SHIFT), text('x')], "x".into()),
        ("aabbcc".chars().map(text).collect(), format!("{OLD}aabbcc")),
    ];
    let floor = alpha();
    let mut desktop = open(&floor, 1);
    for (events, expected) in cases {
        desktop.replace(OLD);
        for event in &events {
            desktop.app.ui.input.push(*event);
        }
        desktop.frame();
        assert_eq!(desktop.typed(), expected, "{events:?}");
    }
    // The click on Send does not overtake the text.
    desktop.replace(OLD);
    floor.take_commands();
    let at = desktop.control("Send", "").unwrap().center();
    for c in "abc".chars() {
        desktop.app.ui.input.push(text(c));
    }
    let modifiers = PLAIN;
    desktop.app.ui.input.push(Event::Click { at, modifiers });
    desktop.frame();
    assert_eq!(floor.take_commands(), [prompt("old textabc")]);
}

#[test]
fn a_window_gets_the_keys_of_the_room() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_desk(1);
    desktop.key(Key::KEY_TWO);
    assert_eq!(desktop.desk(), Some(1));
    desktop.key(Key::KEY_ESCAPE);
    desktop.point(desktop.prop(&PropKind::Whiteboard));
    desktop.sees(&["To-dos"]);
    desktop.open_desk(2);
    // The window covers the room, so there is no tooltip.
    let window = desktop.app.window_area("Helper").unwrap();
    desktop.point(window.center());
    assert!(!desktop.shows("The board is empty"));
    // The agent of the desk leaves.
    floor.change(|view| {
        view.agents.pop();
    });
    desktop.point(FLOOR);
    assert_eq!(desktop.desk(), None);
}
