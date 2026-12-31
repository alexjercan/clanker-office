//! All five harnesses through the real engine: start, turn, resume, cancel, steer, compaction and failure.

mod common;

use common::{World, form, until};
use office_core::agent::{AgentState, Avatar, AwayReason, ProcessState, TurnState};
use office_core::api::{AgentForm, Command, Outcome};
use office_core::harness::Harness;
use office_core::transcript::{RecordBody, ToolState};

/// Run a test with each harness at the same time. Each one has its own office.
fn each(test: impl Fn(&mut World, Harness) + Sync) {
    std::thread::scope(|scope| {
        for harness in Harness::ALL {
            let test = &test;
            std::thread::Builder::new()
                .name(harness.id().to_owned())
                .spawn_scoped(scope, move || test(&mut World::new(), harness))
                .unwrap();
        }
    });
}

#[test]
fn all_harnesses_start_run_a_turn_and_resume() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        assert_eq!(floor.turn(id, "first"), "Echo: first");
        assert_eq!(floor.turn(id, "tools"), "Echo: tools");
        let tools = floor.texts(id, |body| match body {
            RecordBody::Tool(call) => Some(format!("{:?}", call.state)),
            _ => None,
        });
        assert_eq!(tools[..2], ["Done", "Failed"], "{harness:?}");
        assert_eq!(floor.prompts(id), ["first", "tools"]);
        let used = floor.agent(id).summary.context;
        assert!(used.used.is_some() && used.capacity > 0, "{used:?}");
        assert_eq!(floor.agent(id).summary.status, "Ready");

        drop(floor);
        world.restart();
        let floor = world.open();
        let agent = floor.agent(id);
        assert_eq!(agent.summary.process, ProcessState::Sleeping);
        assert_eq!(agent.summary.context, used);
        assert_eq!(floor.replies(id), ["Echo: first", "Echo: tools"]);
        assert_eq!(world.starts(harness), 1, "an open starts no harness");
        assert_eq!(floor.turn(id, "recall"), "First: first");
        assert_eq!(world.starts(harness), 2);
    });
}

#[test]
fn all_harnesses_cancel_a_turn_and_take_a_new_prompt() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        floor.hold(id);
        floor.run(Command::Cancel { agent: id });
        floor.wait_state(id, AgentState::Idle);
        assert!(floor.agent(id).summary.away.is_none());

        // A prompt during a turn redirects the agent. Pi gets it in the same turn.
        floor.hold(id);
        floor.prompt(id, "other");
        floor.wait_reply(id, "Echo: other");
        floor.wait_state(id, AgentState::Idle);
        assert_eq!(floor.prompts(id), ["wait", "wait", "other"]);
        assert_eq!(world.starts(harness), 1);
    });
}

#[test]
fn all_harnesses_compact_the_conversation() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        floor.turn(id, "first");
        let before = floor.agent(id).summary.context.used;
        floor.run(Command::Compact {
            agent: id,
            instructions: None,
        });
        floor.until("the compaction ends", id, |agent| {
            agent.summary.turn == TurnState::Idle && agent.summary.context.used < before
        });
        assert_eq!(floor.turn(id, "recall"), "First: first");
    });
}

#[test]
fn a_failed_turn_shows_its_error_and_the_agent_stops() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        floor.prompt(id, "fail");
        let agent = floor.until("the error", id, |agent| {
            agent.summary.status.contains("Test provider error") && !agent.summary.checking
        });
        assert!(agent.summary.away.is_none(), "{agent:#?}");
        // The next prompt starts the harness again if the failure ended it.
        assert_eq!(floor.turn(id, "again"), "Echo: again");
    });
}

#[test]
fn an_exit_during_a_turn_makes_the_agent_away_until_a_manual_return() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        floor.turn(id, "first");
        floor.prompt(id, "exit");
        let agent = floor.wait_away(id);
        assert_eq!(agent.summary.away.unwrap().reason, AwayReason::Exited);
        floor.until("the process is gone", id, |agent| {
            agent.summary.process == ProcessState::Failed
        });
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert_eq!(world.starts(harness), 1, "a crash needs a manual return");
        let error = floor.error(Command::Prompt {
            agent: id,
            text: "hello".into(),
        });
        assert!(error.contains("is away"), "{error}");
        floor.run(Command::Return { agent: id });
        floor.wait_state(id, AgentState::Idle);
        assert_eq!(floor.turn(id, "recall"), "First: first");
    });
}

#[test]
fn a_missing_harness_refuses_the_hire_and_makes_an_old_agent_away() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        floor.turn(id, "first");
        drop(floor);
        world.restart();
        world.uninstall(harness);
        let floor = world.open();
        let error = floor.error(Command::Hire {
            desk: None,
            form: AgentForm {
                avatar: Avatar::new(2).unwrap(),
                ..form("Bob", harness, None)
            },
        });
        assert!(error.contains("on PATH"), "{error}");
        floor.prompt(id, "hello");
        let agent = floor.wait_away(id);
        let away = agent.summary.away.unwrap();
        assert_eq!(away.reason, AwayReason::HarnessUnavailable);
        // The prompt is not lost.
        let unsent = floor.until("the text comes back", id, |agent| agent.has_unsent);
        assert!(!unsent.opening_queued);
        assert_eq!(
            floor.run(Command::TakeUnsent { agent: id }),
            Outcome::Unsent(Some("hello".into()))
        );
    });
}

#[test]
fn pi_takes_a_steer_in_the_same_turn_and_a_refused_one_in_the_next() {
    let world = World::new();
    let floor = world.open();
    let id = floor.hire("Ada", Harness::Pi, None);
    floor.hold(id);
    floor.prompt(id, "faster");
    floor.wait_state(id, AgentState::Idle);
    assert_eq!(floor.replies(id).last().unwrap(), "Echo: faster");
    assert_eq!(floor.prompts(id), ["wait", "faster"]);

    // Pi refuses this text, so it waits for the next turn.
    floor.hold(id);
    floor.prompt(id, "refused");
    floor.until("Pi refuses the text", id, |agent| {
        agent.summary.status == "Queue is full"
    });
    assert!(floor.agent(id).opening_queued);
    floor.run(Command::Cancel { agent: id });
    floor.wait_reply(id, "Echo: refused");
    let queued = floor.texts(id, |body| match body {
        RecordBody::Queued { text } => Some(text.clone()),
        _ => None,
    });
    assert!(queued.is_empty(), "{queued:?}");
}

#[test]
fn a_side_question_does_not_change_the_conversation() {
    each(|world, harness| {
        let floor = world.open();
        let id = floor.hire("Ada", harness, None);
        let ask = |text: &str| Command::SideQuestion {
            agent: id,
            text: text.into(),
        };
        assert_eq!(
            floor.error(ask("why")),
            "The agent has no conversation yet."
        );
        floor.turn(id, "first");
        floor.run(ask("why"));
        let answer = until("the side question ends", || {
            floor
                .texts(id, |body| match body {
                    RecordBody::Btw { answer, state, .. } if *state != ToolState::Running => {
                        Some(format!("{state:?} {}", answer.clone().unwrap_or_default()))
                    }
                    _ => None,
                })
                .pop()
        });
        assert!(
            answer.starts_with("Done ") && answer.contains("why"),
            "{answer}"
        );
        assert!(!floor.agent(id).summary.side_question);
        assert_eq!(floor.turn(id, "recall"), "First: first");
        assert_eq!(world.starts(harness), 1);
    });
}
