//! Agents that cannot work: account checks, temporary leads, and the return.

mod common;

use std::time::Duration;

use common::{World, form, until};
use office_core::agent::{AgentState, AwayReason, ProcessState};
use office_core::api::{Command, Outcome};
use office_core::event::{Activity, AgentEvent};
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::time;
use office_core::todo::{TodoFields, TodoStatus};
use office_core::transcript::RecordBody;
use serde_json::json;

fn reason(floor: &common::Floor<'_>, id: AgentId) -> AwayReason {
    floor.wait_away(id).summary.away.unwrap().reason
}

#[test]
fn failover_gives_a_temporary_lead_and_the_lead_returns_after_the_reset() {
    let world = World::new();
    let floor = world.open();
    let boss = floor.hire("Boss", Harness::Agy, None);
    let lead = floor.hire("Lead", Harness::Codex, Some(boss));
    let ada = floor.hire("Ada", Harness::Claude, Some(lead));
    let bob = floor.hire("Bob", Harness::Copilot, Some(lead));
    floor.turn(lead, "first");
    floor.api.drain_events();
    let reset = time::now() + 3;
    world.set(Harness::Codex, "account", "exhausted");
    world.set(Harness::Codex, "reset", &reset.to_string());
    // This message is in the queue when the lead goes away.
    floor.hold(lead);
    world.mcp(Harness::Copilot).ok(
        "send_message",
        json!({"agent_id": lead, "message": "lost?"}),
    );
    floor.run(Command::Cancel { agent: lead });
    floor.wait_reply(lead, "lost?");
    floor.wait_state(lead, AgentState::Idle);

    floor.prompt(lead, "fail");
    let view = floor.wait_away(lead);
    let away = view.summary.away.unwrap();
    assert_eq!(away.reason, AwayReason::UsageLimit);
    assert_eq!(away.until, Some(reset));
    floor.until("Ada leads", ada, |agent| agent.summary.acting_lead);
    let away = floor.agent(lead).summary.away.unwrap();
    assert_eq!(
        away.substitute,
        Some(ada),
        "the first desk of the reports leads"
    );
    assert_eq!(floor.agent(ada).summary.reporting_to, Some(boss));
    assert_eq!(floor.agent(bob).summary.reporting_to, Some(ada));
    assert_eq!(floor.agent(bob).summary.parent, Some(lead));

    // The tools of the agents see the new tree.
    let mcp = world.mcp(Harness::Copilot);
    let agents = mcp.ok("list_agents", json!({}));
    let entry = agents["agents"][1].clone();
    assert_eq!(entry["state"], "away", "{agents}");
    assert_eq!(entry["away_reason"], "usage limit");
    assert_eq!(entry["away_until"], reset);
    mcp.ok("send_message", json!({"agent_id": ada, "message": "lead?"}));
    floor.wait_reply(ada, "lead?");
    let error = mcp.error("send_message", json!({"agent_id": lead, "message": "x"}));
    assert!(error.contains("Lead is away"), "{error}");
    let error = floor.error(Command::Prompt {
        agent: lead,
        text: "x".into(),
    });
    assert!(error.contains("Lead is away"), "{error}");

    // The account works again at the reset, and the agent returns without the user.
    world.set(Harness::Codex, "account", "yes");
    floor.wait_state(lead, AgentState::Idle);
    assert!(!floor.agent(ada).summary.acting_lead);
    assert_eq!(floor.agent(bob).summary.reporting_to, Some(lead));
    assert_eq!(floor.turn(lead, "recall"), "First: first");
    // The event comes with the next step of the floor.
    let mut events = Vec::new();
    until("the return event", || {
        events.extend(floor.api.drain_events().events);
        let returned = |event: &AgentEvent| matches!(event.activity, Activity::Returned { .. });
        events.iter().any(returned).then_some(())
    });
    let of_lead: Vec<&Activity> = events
        .iter()
        .filter(|event| event.agent == lead)
        .map(|event| &event.activity)
        .filter(|activity| matches!(activity, Activity::Away { .. } | Activity::Returned { .. }))
        .collect();
    assert_eq!(
        of_lead,
        [
            &Activity::Away {
                text: "Away: usage limit. Temporary lead: Ada".into(),
                substitute: Some(ada),
            },
            &Activity::Returned {
                substitute: Some(ada)
            },
        ]
    );
}

#[test]
fn a_lost_message_gives_a_notice_to_its_sender() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    floor.hold(ada);
    let mcp = world.mcp(Harness::Claude);
    mcp.ok("send_message", json!({"agent_id": ada, "message": "work"}));
    // The process of Ada goes away with the message in the queue.
    world.set(Harness::Codex, "mode", "exit-at-start");
    let start = |text: &str| Command::Prompt {
        agent: ada,
        text: text.into(),
    };
    // Codex cannot steer, so the prompt cancels the turn. Its process ends with this text.
    floor.run(start("exit"));
    assert_eq!(reason(&floor, ada), AwayReason::Exited);
    floor.wait_reply(lead, "Clanker could not deliver message #1. Ada is away");
    let delivery = floor.texts(lead, |body| match body {
        RecordBody::Tool(call) => Some(format!("{} {:?}", call.name, call.state)),
        _ => None,
    });
    assert_eq!(delivery.len(), 1, "{delivery:?}");
    let failed = floor.texts(lead, |body| match body {
        RecordBody::PeerOut(peer) => Some(format!("{:?}", peer.state)),
        _ => None,
    });
    assert_eq!(failed, ["Failed"]);
}

#[test]
fn a_signed_out_account_and_two_failed_turns_make_an_agent_away() {
    std::thread::scope(|scope| {
        for harness in Harness::ALL {
            scope.spawn(move || {
                let world = World::new();
                let floor = world.open();
                let id = floor.hire("Ada", harness, None);
                floor.prompt(id, "fail");
                floor.until("the check ends", id, |agent| {
                    agent.summary.status.contains("Test provider error") && !agent.summary.checking
                });
                assert_eq!(floor.turn(id, "good"), "Echo: good");
                // A good turn clears the count.
                for _ in 0..2 {
                    assert!(floor.agent(id).summary.away.is_none(), "{harness:?}");
                    floor.prompt(id, "fail");
                    let probes = world.records(harness, "probes").len();
                    until("the probe", || {
                        (world.records(harness, "probes").len() > probes).then_some(())
                    });
                    floor.until("the check ends", id, |agent| !agent.summary.checking);
                }
                assert_eq!(reason(&floor, id), AwayReason::FailedTurns);
                world.set(harness, "account", "out");
                floor.run(Command::Return { agent: id });
                floor.wait_state(id, AgentState::Idle);
                floor.prompt(id, "fail");
                assert_eq!(reason(&floor, id), AwayReason::SignedOut);
                world.set(harness, "account", "yes");
                floor.run(Command::Return { agent: id });
                floor.wait_state(id, AgentState::Idle);
                floor.prompt(id, "fail");
                assert_eq!(reason(&floor, id), AwayReason::FailedAfterReturn);
            });
        }
    });
}

#[test]
fn a_failed_start_is_not_tried_again() {
    std::thread::scope(|scope| {
        for harness in Harness::ALL {
            scope.spawn(move || {
                let mut world = World::new();
                world.set(harness, "mode", "exit-at-start");
                let floor = world.open();
                let mut hire = form("Ada", harness, None);
                hire.auto_claim_todos = true;
                let id = floor.hire_form(hire);
                let why = reason(&floor, id);
                assert!(
                    matches!(why, AwayReason::StartFailed | AwayReason::Exited),
                    "{why:?}"
                );
                // This work would wake a sleeping agent.
                floor.todo(TodoFields {
                    assigned_to: Some(Some(id)),
                    ..TodoFields::default()
                });
                let starts = world.records(harness, "argv").len();
                std::thread::sleep(Duration::from_millis(1200));
                assert_eq!(world.records(harness, "argv").len(), starts, "{harness:?}");
                assert_eq!(floor.agent(id).summary.process, ProcessState::Failed);

                // It stays away after a restart of the app.
                drop(floor);
                world.restart();
                world.set(harness, "mode", "");
                let floor = world.open();
                std::thread::sleep(Duration::from_millis(600));
                assert_eq!(world.records(harness, "argv").len(), starts);
                assert_eq!(floor.agent(id).summary.state(), AgentState::Away);
                floor.run(Command::Return { agent: id });
                floor.wait_reply(id, "automatically claimed");
                let error = floor.error(Command::Return { agent: id });
                assert_eq!(error, "The agent is already available.");
            });
        }
    });
}

#[test]
fn an_away_agent_gives_back_its_claim_and_its_question() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    floor.hold(ada);
    let ask = json!({"questions": [
        {"question": "Go?", "options": ["Yes"], "allowMultiple": false, "allowFreeform": true}
    ]});
    world.mcp(Harness::Codex).ok("ask_user", ask);
    let question = floor
        .wait_state(ada, AgentState::WaitingForUser)
        .question
        .unwrap();
    floor.until("the turn ends", ada, |agent| !agent.summary.turn.is_busy());
    // After a restart the agent sleeps, and its harness is gone.
    drop(floor);
    world.restart();
    world.uninstall(Harness::Codex);
    let floor = world.open();
    floor.run(Command::DismissQuestion {
        agent: ada,
        question: question.id,
    });
    assert_eq!(reason(&floor, ada), AwayReason::HarnessUnavailable);
    floor.until("no question", ada, |agent| agent.question.is_none());
    floor.wait_reply(ada, "The question was cancelled because the agent is away.");
    let todo = floor.todo(TodoFields {
        assigned_to: Some(Some(ada)),
        ..TodoFields::default()
    });
    std::thread::sleep(Duration::from_millis(400));
    let task = floor.view().todos.get(todo).unwrap().record.status;
    assert_eq!(task, TodoStatus::Pending);
    assert_eq!(
        floor.run(Command::TakeUnsent { agent: ada }),
        Outcome::Unsent(None)
    );
}
