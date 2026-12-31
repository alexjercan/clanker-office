//! Idle agents sleep, and only work wakes them.

mod common;

use std::time::Duration;

use common::{Floor, World, form, until};
use office_core::agent::{AgentState, ProcessState};
use office_core::api::{AgentForm, Command};
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::todo::TodoFields;
use office_core::transcript::RecordBody;
use serde_json::json;

const SLEEP: Duration = Duration::from_millis(300);
/// An agent without work sleeps long before this time.
const AWAKE: Duration = Duration::from_millis(1200);

fn stays_awake(floor: &Floor<'_>, id: AgentId, why: &str) {
    let end = std::time::Instant::now() + AWAKE;
    while std::time::Instant::now() < end {
        let agent = floor.agent(id);
        assert_eq!(
            agent.summary.process,
            ProcessState::Running,
            "{why}: {agent:#?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn idle_harnesses_sleep_and_wake_with_the_same_session() {
    std::thread::scope(|scope| {
        for harness in Harness::ALL
            .into_iter()
            .filter(|harness| *harness != Harness::Agy)
        {
            scope.spawn(move || {
                let world = World::with_sleep(SLEEP);
                let floor = world.open();
                let id = floor.hire("Ada", harness, None);
                floor.turn(id, "first");
                let used = floor.agent(id).summary.context;
                let agent = floor.wait_asleep(id);
                assert_eq!(agent.summary.state(), AgentState::Sleeping);
                assert_eq!(agent.summary.status, "Sleeping");
                assert_eq!(agent.summary.context, used, "the usage stays");
                // Two prompts during the wake go in their order.
                floor.prompt(id, "one");
                assert!(floor.agent(id).opening_queued);
                floor.prompt(id, "two");
                floor.wait_reply(id, "Echo: two");
                assert_eq!(floor.prompts(id), ["first", "one", "two"], "{harness:?}");
                assert_eq!(world.starts(harness), 2);
                floor.wait_asleep(id);
                floor.prompt(id, "recall");
                floor.wait_reply(id, "First: first");
            });
        }
    });
}

#[test]
fn a_used_agy_session_stays_alive_across_the_idle_timeout() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Agy, None);
    assert_eq!(floor.turn(ada, "first"), "Echo: first");
    stays_awake(&floor, ada, "AGY can still have CLI-owned background work");
    assert_eq!(floor.turn(ada, "recall"), "First: first");
    assert_eq!(world.starts(Harness::Agy), 1);
}

#[test]
fn a_session_without_a_turn_starts_new_after_the_sleep() {
    std::thread::scope(|scope| {
        for harness in Harness::ALL {
            scope.spawn(move || {
                let world = World::with_sleep(SLEEP);
                let floor = world.open();
                let id = floor.hire("Ada", harness, None);
                floor.wait_asleep(id);
                floor.prompt(id, "recall");
                floor.wait_reply(id, "First: recall");
                assert!(floor.agent(id).summary.away.is_none());
            });
        }
    });
}

#[test]
fn work_keeps_an_agent_awake() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.hold(ada);
    stays_awake(&floor, ada, "a turn runs");
    floor.run(Command::Cancel { agent: ada });
    floor.wait_asleep(ada);

    floor.prompt(ada, "hello");
    floor.wait_reply(ada, "Echo: hello");
    let mcp = world.mcp(Harness::Claude);
    mcp.ok(
        "background_start",
        json!({"description": "Keep the agent awake with a job", "argv": ["sleep", "100"]}),
    );
    stays_awake(&floor, ada, "a background job runs");
    mcp.ok("background_stop", json!({"job_id": 1}));
    floor.wait_reply(ada, "Clanker background job #1 cancelled.");
    floor.wait_asleep(ada);
}

#[test]
fn a_message_and_a_to_do_wake_an_agent() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    floor.turn(ada, "first");
    floor.wait_asleep(ada);
    floor.hold(lead);
    world.mcp(Harness::Claude).ok(
        "send_message",
        json!({"agent_id": ada, "message": "wake up"}),
    );
    floor.wait_reply(ada, "wake up");
    floor.wait_asleep(ada);

    floor.todo(TodoFields {
        assigned_to: Some(Some(ada)),
        ..TodoFields::default()
    });
    floor.wait_reply(ada, "claimed project to-do #1 for you");
    floor.wait_asleep(ada);
    // A free to-do does not wake an agent without automatic claims.
    floor.todo(TodoFields::default());
    std::thread::sleep(AWAKE);
    assert_eq!(world.starts(Harness::Codex), 3);
}

#[test]
fn a_free_to_do_wakes_one_agent_only() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let auto = |name, harness| AgentForm {
        auto_claim_todos: true,
        avatar: floor.free_look(),
        ..form(name, harness, None)
    };
    let ada = floor.hire_form(auto("Ada", Harness::Claude));
    let bob = floor.hire_form(auto("Bob", Harness::Codex));
    floor.wait_asleep(ada);
    floor.wait_asleep(bob);
    floor.todo(TodoFields::default());
    until("one agent works on it", || {
        let claimed = |id| {
            let replies = floor.replies(id);
            replies
                .iter()
                .filter(|text| text.contains("claimed"))
                .count()
        };
        (claimed(ada) + claimed(bob) == 1).then_some(())
    });
    floor.wait_asleep(ada);
    floor.wait_asleep(bob);
    let starts = world.starts(Harness::Claude) + world.starts(Harness::Codex);
    assert_eq!(starts, 3);
}

#[test]
fn a_finished_job_and_an_answer_wake_an_agent() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    floor.hold(ada);
    let mcp = world.mcp(Harness::Codex);
    mcp.ok(
        "background_start",
        json!({"description": "Finish a job while a question is open", "argv": ["sleep", "2"]}),
    );
    let ask = json!({"questions": [
        {"question": "Go?", "options": ["Yes"], "allowMultiple": false, "allowFreeform": true}
    ]});
    mcp.ok("ask_user", ask);
    stays_awake(&floor, ada, "a question is open");
    let question = floor
        .wait_state(ada, AgentState::WaitingForUser)
        .question
        .unwrap();
    // The notice of the job waits for the answer.
    until("the job ends", || {
        let job = floor.agent(ada).jobs[0].state;
        (!job.is_active()).then_some(())
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(floor.agent(ada).summary.state(), AgentState::WaitingForUser);
    floor.run(Command::DismissQuestion {
        agent: ada,
        question: question.id,
    });
    floor.wait_reply(ada, "Clanker background job #1 exited (exit code 0).");
    let replies = floor.replies(ada);
    let answer = replies.iter().position(|text| text.contains("dismissed"));
    let job = replies
        .iter()
        .position(|text| text.contains("background job"));
    assert!(answer < job, "{replies:?}");
}

#[test]
fn an_agent_above_its_threshold_compacts_one_time() {
    let world = World::with_sleep(SLEEP);
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.turn(ada, "first");
    floor.wait_asleep(ada);
    let edited = AgentForm {
        compact_threshold: 500,
        ..form("Ada", Harness::Claude, None)
    };
    floor.run(Command::Edit {
        agent: ada,
        form: edited,
    });
    floor.until("the compaction", ada, |agent| {
        agent.summary.context.used == Some(50)
    });
    floor.wait_asleep(ada);
    let compactions = || {
        let calls = floor.texts(ada, |body| match body {
            RecordBody::Tool(call) => Some(call.name.clone()),
            _ => None,
        });
        calls.len()
    };
    assert_eq!(compactions(), 1);
    std::thread::sleep(AWAKE);
    assert_eq!((compactions(), world.starts(Harness::Claude)), (1, 2));
}

#[test]
fn a_compaction_that_fails_does_not_loop() {
    let world = World::with_sleep(SLEEP);
    world.set(Harness::Pi, "mode", "no-compact");
    let floor = world.open();
    let ada = floor.hire_form(AgentForm {
        compact_threshold: 500,
        ..form("Ada", Harness::Pi, None)
    });
    floor.wait_state(ada, AgentState::Idle);
    floor.prompt(ada, "first");
    let failed = || {
        floor.texts(ada, |body| match body {
            RecordBody::Tool(call) => Some(format!("{:?}", call.state)),
            _ => None,
        })
    };
    until("the compaction fails", || {
        (failed() == ["Failed"]).then_some(())
    });
    floor.wait_asleep(ada);
    std::thread::sleep(AWAKE);
    assert_eq!(failed(), ["Failed"]);
    assert_eq!(world.starts(Harness::Pi), 1);
}
