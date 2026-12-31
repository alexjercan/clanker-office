//! The built-in tools of the agents, through the real HTTP server and the real engine.

mod common;

use std::fs;

use common::{World, form, until};
use office_core::agent::{AgentState, Avatar, ProcessState};
use office_core::api::{AgentForm, Command, MachineChange, Outcome};
use office_core::content::SkillId;
use office_core::event::Activity;
use office_core::harness::Harness;
use office_core::machine::MachineStatus;
use office_core::question::Answer;
use office_core::todo::{TodoFields, TodoStatus};
use office_core::transcript::{PeerMessage, RecordBody};
use serde_json::{Value, json};

fn peers(body: &RecordBody) -> Option<String> {
    match body {
        RecordBody::PeerOut(PeerMessage {
            recipient,
            text,
            state,
            ..
        }) => Some(format!("to {recipient}: {text} {state:?}")),
        RecordBody::PeerIn(PeerMessage {
            sender,
            text,
            state,
            ..
        }) => Some(format!("from {sender}: {text} {state:?}")),
        _ => None,
    }
}

#[test]
fn all_harnesses_reach_the_server_with_their_own_credential() {
    let world = World::new();
    let floor = world.open();
    let mut ids = Vec::new();
    for harness in Harness::ALL {
        ids.push(floor.hire(harness.label(), harness, None));
    }
    for (harness, id) in Harness::ALL.into_iter().zip(&ids) {
        let mcp = world.mcp(harness);
        let agents = mcp.ok("list_agents", json!({}));
        assert_eq!(agents["agents"].as_array().unwrap().len(), 5, "{agents}");
        // The job belongs to the caller.
        mcp.ok(
            "background_start",
            json!({"description": "Check job ownership", "argv": ["sh", "-c", "exit 0"]}),
        );
        assert_eq!(floor.agent(*id).jobs.len(), 1);
    }
    let mut mcp = world.mcp(Harness::Claude);
    mcp.token.push('x');
    let (status, _) = mcp.post(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
}

#[test]
fn messages_reach_the_neighbours_only() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let bob = floor.hire("Bob", Harness::Copilot, Some(ada));
    let eve = floor.hire("Eve", Harness::Agy, Some(lead));
    let mcp = world.mcp(Harness::Codex);
    let sent = mcp.ok(
        "send_message",
        json!({"agent_id": lead, "message": "hello"}),
    );
    assert_eq!(sent, json!({"message_id": 1, "state": "queued"}));
    floor.wait_reply(
        lead,
        "Clanker message #1 from agent #2\nSender name: Ada\n\nhello",
    );
    assert_eq!(floor.texts(lead, peers), ["from Ada: hello Done"]);
    until("the sender knows", || {
        (floor.texts(ada, peers) == ["to Lead: hello Done"]).then_some(())
    });
    // A brother and a child are neighbours too. A reply names its message.
    mcp.ok(
        "send_message",
        json!({"agent_id": eve, "message": "b", "reply_to": 1}),
    );
    floor.wait_reply(eve, "from agent #2 (reply to message #1)");
    mcp.ok("send_message", json!({"agent_id": bob, "message": "c"}));
    floor.wait_reply(bob, "c");

    let send = |id: u32, reply: Value| {
        let mut arguments = json!({"agent_id": id, "message": "x"});
        if !reply.is_null() {
            arguments["reply_to"] = reply;
        }
        arguments
    };
    assert_eq!(
        mcp.error("send_message", send(9, Value::Null)),
        "Unknown agent"
    );
    assert_eq!(
        mcp.error("send_message", send(ada.get(), Value::Null)),
        "Send messages to another agent"
    );
    assert_eq!(
        mcp.error("send_message", send(lead.get(), json!(99))),
        "Unknown reply_to message ID"
    );
    let error = world
        .mcp(Harness::Copilot)
        .error("send_message", send(lead.get(), Value::Null));
    assert!(
        error.starts_with("You can message only your parent"),
        "{error}"
    );
    // The refused messages are in the transcript of the sender.
    let failed = floor.texts(bob, peers);
    assert!(
        failed.iter().any(|row| row == "to Lead: x Failed"),
        "{failed:?}"
    );
}

#[test]
fn a_full_message_queue_refuses_the_next_message() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    floor.hold(ada);
    let mcp = world.mcp(Harness::Claude);
    let message = json!({"agent_id": ada, "message": "x"});
    for _ in 0..16 {
        mcp.ok("send_message", message.clone());
    }
    assert_eq!(floor.agent(ada).summary.queued_messages, 16);
    assert_eq!(
        mcp.error("send_message", message),
        "Destination message queue is full"
    );
    floor.run(Command::Cancel { agent: ada });
    floor.until("all messages arrive", ada, |agent| {
        agent.summary.queued_messages == 0 && agent.summary.state() == AgentState::Idle
    });
    assert_eq!(floor.texts(ada, peers).len(), 16);
}

#[test]
fn a_message_steers_pi_during_its_turn() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Pi, Some(lead));
    floor.hold(ada);
    world.mcp(Harness::Claude).ok(
        "send_message",
        json!({"agent_id": ada, "message": "stop now"}),
    );
    floor.wait_reply(ada, "stop now");
    floor.wait_state(ada, AgentState::Idle);
    assert_eq!(floor.texts(ada, peers), ["from Lead: stop now Done"]);
    assert_eq!(floor.prompts(ada), ["wait"]);
}

#[test]
fn edit_agent_changes_the_name_the_model_and_the_instructions() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Pi, Some(lead));
    floor.turn(ada, "first");
    let mcp = world.mcp(Harness::Claude);
    let edited = mcp.ok(
        "edit_agent",
        json!({"agent_id": ada, "name": "Ada L", "initial_prompt": "Be brief."}),
    );
    assert_eq!(edited, json!({"agent_id": ada, "state": "edited"}));
    assert_eq!(floor.agent(ada).summary.name, "Ada L");
    assert_eq!(world.starts(Harness::Pi), 1, "a new name needs no restart");
    // The new instructions go with the next prompt.
    let reply = floor.turn(ada, "hello");
    assert!(
        reply.contains("Be brief.") && reply.contains("hello"),
        "{reply}"
    );
    assert!(!floor.turn(ada, "bye").contains("Be brief."));

    // A model without a provider keeps the provider.
    mcp.ok("edit_agent", json!({"agent_id": ada, "model_id": "other"}));
    let agent = floor.wait_state(ada, AgentState::Idle);
    assert_eq!(agent.summary.config.model(), "local/other");
    mcp.ok("edit_agent", json!({"agent_id": ada, "provider": "remote"}));
    let agent = floor.wait_state(ada, AgentState::Idle);
    assert_eq!(agent.summary.config.model(), "remote/other");
    until("Pi starts again", || {
        (world.starts(Harness::Pi) == 3).then_some(())
    });
    assert!(floor.turn(ada, "recall").contains("first"));

    for (arguments, error) in [
        (json!({"agent_id": 9, "name": "x"}), "Unknown agent"),
        (json!({"agent_id": ada, "thinking": "huge"}), ""),
        (
            json!({"agent_id": lead, "provider": "other"}),
            "Invalid agent configuration",
        ),
        (
            json!({"agent_id": ada, "provider": "a/b"}),
            "Invalid agent configuration",
        ),
    ] {
        let found = mcp.error("edit_agent", arguments);
        assert!(found.contains(error) && !found.is_empty(), "{found}");
    }
    floor.hold(ada);
    assert_eq!(
        mcp.error("edit_agent", json!({"agent_id": ada, "model_id": "busy"})),
        "Cannot change configuration while the agent is working or waiting for an answer."
    );
    // Another harness starts with an empty conversation.
    floor.run(Command::Cancel { agent: ada });
    floor.wait_state(ada, AgentState::Idle);
    mcp.ok(
        "edit_agent",
        json!({"agent_id": ada, "harness": "codex", "model_id": "fake-model", "thinking": "high"}),
    );
    floor.wait_state(ada, AgentState::Idle);
    assert!(floor.records(ada).is_empty());
    assert!(floor.turn(ada, "new").contains("Echo: "));
    assert_eq!(world.starts(Harness::Codex), 1);
}

#[test]
fn list_skills_reads_the_attached_skills() {
    let world = World::new();
    let skill = world.folders().user_content().join("skills/team-notes");
    fs::create_dir_all(&skill).unwrap();
    let file = skill.join("SKILL.md");
    fs::write(
        &file,
        "---\nname: team-notes\ndescription: Notes\n---\nWrite notes.\n",
    )
    .unwrap();
    let floor = world.open();
    let id: SkillId = "team-notes".parse().unwrap();
    let mut hire = form("Ada", Harness::Claude, None);
    hire.skills = vec!["no-such-skill".parse().unwrap()];
    assert_eq!(
        floor.error(Command::Hire {
            desk: None,
            form: hire.clone()
        }),
        "Invalid attached skills."
    );
    hire.skills = vec![id];
    let ada = floor.hire_form(hire);
    floor.wait_state(ada, AgentState::Idle);
    let mcp = world.mcp(Harness::Claude);
    let skills = mcp.ok("list_skills", json!({}));
    assert!(skills.to_string().contains("Write notes."), "{skills}");
    fs::remove_file(file).unwrap();
    assert_eq!(
        mcp.error("list_skills", json!({})),
        "Attached skill team-notes is missing or invalid: skills/team-notes/SKILL.md."
    );
}

#[test]
fn to_do_tools_change_the_list_and_the_change_is_on_the_disk() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    let file = floor.state_folder().join(office_core::todo::TODOS_FILE);
    let created = mcp.ok(
        "todo_create",
        json!({"title": "Build", "description": "all"}),
    );
    assert!(
        fs::read_to_string(&file).unwrap().contains("Build"),
        "{created}"
    );
    mcp.ok("todo_create", json!({"title": "Part", "parent_id": 1}));
    let list = mcp.ok("todo_list", json!({}));
    assert!(list.to_string().contains("Part"), "{list}");
    assert!(
        mcp.ok("todo_get", json!({"id": 1}))
            .to_string()
            .contains("all")
    );
    mcp.ok("todo_claim", json!({"id": 2}));
    let task = |id: u32| {
        let todos = floor.view().todos.clone();
        let task = todos.get(office_core::ids::TodoId::new(id).unwrap());
        task.map(|task| (task.record.status, task.record.assigned_to))
    };
    assert_eq!(task(2), Some((TodoStatus::InProgress, Some(ada))));
    mcp.ok("todo_update", json!({"id": 2, "status": "completed"}));
    assert!(fs::read_to_string(&file).unwrap().contains("completed"));

    for (tool, arguments) in [
        ("todo_get", json!({"id": 9})),
        ("todo_claim", json!({"id": 9})),
        ("todo_update", json!({"id": 9, "title": "x"})),
        ("todo_delete", json!({"id": 1})),
        ("todo_create", json!({"title": "x".repeat(257)})),
        ("todo_create", json!({"title": "x", "assigned_to": 7})),
        ("todo_list", json!({"root_id": 9})),
    ] {
        let error = mcp.error(tool, arguments);
        assert!(!error.is_empty(), "{tool}");
    }
    mcp.ok("todo_delete", json!({"id": 1, "recursive": true}));
    assert_eq!(task(1), None);
}

#[test]
fn background_jobs_run_report_and_keep_the_complete_output() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    let script = "i=0; while [ $i -lt 3000 ]; do echo line $i; i=$((i+1)); done; exit 4";
    let started = mcp.ok(
        "background_start",
        json!({"description": "Write the job output", "argv": ["sh", "-c", script]}),
    );
    assert_eq!(started["job_id"], 1, "{started}");
    // The end of the job starts a turn.
    floor.wait_reply(
        ada,
        "Clanker background job #1 exited (exit code 4). Use background_output to read its output.",
    );
    let output = mcp.ok("background_output", json!({"job_id": 1}));
    let text = output["output"].as_str().unwrap();
    assert!(
        text.ends_with("line 2999\n") && !text.contains("line 1\n"),
        "{output}"
    );
    let job = floor.agent(ada).jobs[0].id;
    let log = floor.api.job_log(ada, job).unwrap();
    let complete = fs::read_to_string(&log).unwrap();
    assert!(complete.starts_with("line 0\nline 1\n") && complete.ends_with("line 2999\n"));
    let report = floor.texts(ada, |body| match body {
        RecordBody::Background {
            title,
            detail,
            state,
            ..
        } => Some(format!("{title}, {detail}, {state:?}")),
        _ => None,
    });
    assert_eq!(report, ["Background job #1: sh, Exit code 4, Failed"]);
    assert!(
        mcp.ok("background_list", json!({}))
            .to_string()
            .contains("exited")
    );
    mcp.ok("background_delete", json!({"job_id": 1}));
    until("the log is gone", || (!log.exists()).then_some(()));
    assert_eq!(
        mcp.error("background_output", json!({"job_id": 1})),
        "This background job was removed. A finished job is removed after one hour."
    );

    let sleep = json!({"description": "Hold a job slot", "argv": ["sleep", "100"]});
    for _ in 0..4 {
        mcp.ok("background_start", sleep.clone());
    }
    assert_eq!(
        mcp.error("background_start", sleep),
        "This agent has four running background jobs."
    );
    assert_eq!(floor.agent(ada).summary.background_active, 4);
    let error = mcp.error("background_delete", json!({"job_id": 2}));
    assert!(
        error.starts_with("The background job is still running."),
        "{error}"
    );
    mcp.ok("background_stop", json!({"job_id": 2}));
    floor.wait_reply(ada, "Clanker background job #2 cancelled.");
    assert_eq!(
        mcp.error("background_stop", json!({"job_id": 77})),
        "Background job not found for this agent."
    );
    for id in 3..=5 {
        mcp.ok("background_stop", json!({"job_id": id}));
    }
    let missing = mcp.ok(
        "background_start",
        json!({"description": "Test an unknown executable", "argv": ["no-such-program"]}),
    );
    assert_eq!(missing["state"], "queued", "{missing}");
    floor.wait_reply(ada, "Clanker background job #6 failed.");
    let short = json!({"description": "Test the job timeout", "argv": ["sh", "-c", "sleep 100"], "timeout_seconds": 1});
    mcp.ok("background_start", short);
    floor.wait_reply(ada, "Clanker background job #7 timed_out.");
}

#[test]
fn a_question_waits_for_the_answer_of_the_user() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let bob = floor.hire("Bob", Harness::Codex, Some(ada));
    let mcp = world.mcp(Harness::Claude);
    let ask = json!({"questions": [
        {"question": "Which color?", "options": ["Red", "Blue"], "allowMultiple": false, "allowFreeform": true}
    ]});
    assert_eq!(
        mcp.error("ask_user", ask.clone()),
        "Ask a question during an active turn."
    );
    floor.hold(ada);
    floor.hold(bob);
    assert_eq!(
        world.mcp(Harness::Codex).error("ask_user", ask.clone()),
        "Ask your parent agent with send_message. Find its ID with list_agents."
    );
    mcp.ok("ask_user", ask.clone());
    let agent = floor.wait_state(ada, AgentState::WaitingForUser);
    let question = agent.question.unwrap();
    assert_eq!(question.items[0].text, "Which color?");
    // Only tools without a change work now.
    mcp.ok("list_agents", json!({}));
    assert!(!mcp.error("todo_create", json!({"title": "x"})).is_empty());
    let prompt = Command::Prompt {
        agent: ada,
        text: "hello".into(),
    };
    assert_eq!(floor.error(prompt), "Waiting");
    floor.until("the turn ends", ada, |agent| !agent.summary.turn.is_busy());
    let answer = |answers| Command::Answer {
        agent: ada,
        question: question.id,
        answers,
    };
    assert_eq!(
        floor.error(answer(vec![Answer::default()])),
        "Answer each question before submitting."
    );
    floor.run(answer(vec![Answer {
        choices: vec![1],
        text: String::new(),
    }]));
    floor.wait_reply(ada, "Blue");
    floor.wait_state(ada, AgentState::Idle);
    assert_eq!(
        floor.error(answer(vec![Answer::default()])),
        "Question is no longer pending."
    );

    floor.hold(ada);
    // The question can end the process, so its credential can be a new one.
    world.mcp(Harness::Claude).ok("ask_user", ask);
    let question = floor
        .wait_state(ada, AgentState::WaitingForUser)
        .question
        .unwrap();
    until("the user can dismiss it", || {
        floor
            .api
            .execute(Command::DismissQuestion {
                agent: ada,
                question: question.id,
            })
            .ok()
    });
    floor.wait_reply(ada, "dismissed");
}

#[test]
fn a_question_survives_a_restart_and_its_answer_wakes_the_agent() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    floor.hold(ada);
    let ask = json!({"questions": [
        {"question": "Go?", "options": ["Stay"], "allowMultiple": false, "allowFreeform": true}
    ]});
    world.mcp(Harness::Codex).ok("ask_user", ask);
    floor.wait_state(ada, AgentState::WaitingForUser);
    drop(floor);
    world.restart();
    let floor = world.open();
    let agent = floor.agent(ada);
    assert_eq!(agent.summary.state(), AgentState::WaitingForUser);
    assert_eq!(agent.summary.process, ProcessState::Sleeping);
    floor.run(Command::Answer {
        agent: ada,
        question: agent.question.unwrap().id,
        answers: vec![Answer {
            choices: Vec::new(),
            text: "Yes, go".into(),
        }],
    });
    floor.wait_reply(ada, "Yes, go");
    assert!(floor.agent(ada).question.is_none());
}

#[test]
fn an_external_machine_needs_trust_and_works_through_the_server() {
    let world = World::new();
    let project = world.project();
    fs::create_dir(project.join(".office")).unwrap();
    fs::write(
        project.join("machine.py"),
        include_str!("../../office-machines/tests/fixtures/machine.py"),
    )
    .unwrap();
    let machines = json!({"version": 1, "machines": [
        {"id": "tests", "command": "python3", "args": ["machine.py"]}
    ]});
    fs::write(project.join(".office/machines.json"), machines.to_string()).unwrap();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    let names = || {
        let list = mcp.rpc("tools/list", json!({}));
        let tools = list["tools"].as_array().unwrap().clone();
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let count = names().len();
    let machine = || floor.view().machines.machines.last().unwrap().clone();
    let approval = until("the machine needs an approval", || machine().approval);
    assert!(
        !world.path("fake/starts").exists(),
        "no start without trust"
    );
    assert!(floor.view().restart_offer.is_empty());
    let change = |change| Command::Machine {
        machine: "tests".parse().unwrap(),
        change,
    };
    assert!(
        !floor
            .error(change(MachineChange::Approve { hash: "0".into() }))
            .is_empty()
    );
    floor.run(change(MachineChange::Approve {
        hash: approval.hash,
    }));
    until("the machine is ready", || {
        (machine().status == MachineStatus::Ready).then_some(())
    });

    // The agent has the old list, so the user can restart it.
    until("the restart offer", || {
        (floor.view().restart_offer == [ada]).then_some(())
    });
    floor.run(Command::DismissRestart);
    assert!(floor.view().restart_offer.is_empty());
    let tools = names();
    assert_eq!(tools.len(), count + 6);
    let echo = tools.iter().find(|name| name.ends_with("echo")).unwrap();
    assert_eq!(mcp.ok(echo, json!({"a": 1})), json!({"a": 1}));
    let events = floor.api.drain_events().events;
    let used = events
        .iter()
        .any(|event| event.agent == ada && matches!(event.activity, Activity::Machine { .. }));
    assert!(used, "{events:?}");
}

#[test]
fn new_tools_restart_the_agents_after_their_work() {
    let world = World::new();
    let project = world.project();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let bob = floor.hire("Bob", Harness::Codex, None);
    for harness in [Harness::Claude, Harness::Codex] {
        world.mcp(harness).rpc("tools/list", json!({}));
    }
    floor.turn(ada, "first");
    floor.hold(bob);
    fs::create_dir(project.join(".office")).unwrap();
    fs::write(
        project.join("machine.py"),
        include_str!("../../office-machines/tests/fixtures/machine.py"),
    )
    .unwrap();
    let machines = json!({"version": 1, "machines": [
        {"id": "tests", "command": "python3", "args": ["machine.py"]}
    ]});
    fs::write(project.join(".office/machines.json"), machines.to_string()).unwrap();
    let approval = until("the machine needs an approval", || {
        floor
            .view()
            .machines
            .machines
            .last()
            .unwrap()
            .approval
            .clone()
    });
    floor.run(Command::Machine {
        machine: "tests".parse().unwrap(),
        change: MachineChange::Approve {
            hash: approval.hash,
        },
    });
    until("the restart offer", || {
        (floor.view().restart_offer == [ada, bob]).then_some(())
    });
    floor.run(Command::RestartAgents);
    assert!(floor.view().restart_offer.is_empty());
    until("Ada starts again", || {
        (world.starts(Harness::Claude) == 2).then_some(())
    });
    assert_eq!(world.starts(Harness::Codex), 1, "Bob still works");
    floor.run(Command::Cancel { agent: bob });
    until("Bob starts again", || {
        (world.starts(Harness::Codex) == 2).then_some(())
    });
    floor.wait_state(ada, AgentState::Idle);
    assert_eq!(floor.turn(ada, "recall"), "First: first");
}

#[test]
fn fire_removes_the_tree_after_the_save() {
    let world = World::new();
    let floor = world.open();
    let lead = floor.hire("Lead", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let eve = floor.hire("Eve", Harness::Copilot, None);
    floor.turn(ada, "first");
    let todo = floor.todo(TodoFields {
        assigned_to: Some(Some(eve)),
        status: Some(TodoStatus::Blocked),
        ..TodoFields::default()
    });
    let log = world.mcp(Harness::Codex);
    log.ok(
        "background_start",
        json!({"description": "Hold a job slot", "argv": ["sleep", "100"]}),
    );
    until("the old transcript and log exist", || {
        let folder = floor.state_folder();
        (folder.join("transcripts/agent-2.jsonl").exists() && folder.join("job-2-1.log").exists())
            .then_some(())
    });
    floor.hold(ada);
    assert_eq!(
        floor.error(Command::Fire { agent: lead }),
        "Finish active work or answer pending questions in this agent tree before deleting it."
    );
    assert_eq!(
        floor.error(Command::Fire { agent: ada }),
        "Wait for the agent to stop before deleting it."
    );
    floor.run(Command::Cancel { agent: ada });
    floor.wait_state(ada, AgentState::Idle);
    floor.run(Command::Fire { agent: lead });
    let view = floor.view();
    assert_eq!(view.agents.len(), 1);
    assert_eq!(view.selected, Some(eve));
    let folder = floor.state_folder();
    until("the files are gone", || {
        let files = ["transcripts/agent-2.jsonl", "job-2-1.log"];
        files
            .iter()
            .all(|file| !folder.join(file).exists())
            .then_some(())
    });
    let saved = fs::read_to_string(folder.join("floor.json")).unwrap();
    assert!(!saved.contains("Ada") && saved.contains("Eve"));
    let (status, _) = log.post(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
    floor.run(Command::Fire { agent: eve });
    until("the to-do has no agent", || {
        let todos = floor.view().todos.clone();
        todos
            .get(todo)
            .unwrap()
            .record
            .assigned_to
            .is_none()
            .then_some(())
    });
    // An ID is never used again.
    let new = floor.hire("New", Harness::Claude, None);
    assert_eq!(new.get(), 4);
    assert_eq!(floor.run(Command::Select { agent: new }), Outcome::Done);
}

#[test]
fn two_agents_cannot_have_the_same_look() {
    const TAKEN: &str = "That look is already used by another employee.";
    let look = |look| Avatar::new(look).unwrap();
    let new = |name: &str, avatar| AgentForm {
        avatar,
        ..form(name, Harness::Claude, None)
    };
    let hire = |form| Command::Hire { desk: None, form };
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire_form(new("Ada", look(5)));
    assert_eq!(floor.error(hire(new("Bob", look(5)))), TAKEN);
    let bob = floor.hire_form(new("Bob", look(6)));
    for id in [ada, bob] {
        floor.wait_state(id, AgentState::Idle);
    }
    let edit = |agent, form| Command::Edit { agent, form };
    assert_eq!(floor.error(edit(bob, new("Bob", look(5)))), TAKEN);
    floor.run(edit(bob, new("Robert", look(6))));
    floor.run(edit(bob, new("Robert", look(7))));
    assert_eq!(floor.agent(bob).summary.avatar, look(7));
    floor.run(Command::Fire { agent: ada });
    let eve = floor.hire_form(new("Eve", look(5)));
    floor.wait_state(eve, AgentState::Idle);
    let file = floor.state_folder().join("floor.json");
    drop(floor);
    world.restart();

    // An older office can have the same look twice. Both agents keep it.
    let mut saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for agent in saved["agents"].as_array_mut().unwrap() {
        agent["avatar"] = json!(5);
    }
    fs::write(&file, saved.to_string()).unwrap();
    let floor = world.open();
    floor.run(edit(bob, new("Bob", look(5))));
    let bob = floor.agent(bob).summary;
    assert_eq!((bob.name.as_str(), bob.avatar), ("Bob", look(5)));
}

#[test]
fn a_free_to_do_is_claimed_and_its_prompt_follows() {
    let world = World::new();
    let floor = world.open();
    let mut hire = form("Ada", Harness::Claude, None);
    hire.auto_claim_todos = true;
    let ada = floor.hire_form(hire);
    floor.wait_state(ada, AgentState::Idle);
    let todo = floor.todo(TodoFields::default());
    floor.wait_reply(
        ada,
        "Clanker automatically claimed project to-do #1 for you.",
    );
    let task = floor.view().todos.get(todo).unwrap().record.clone();
    assert_eq!(
        (task.status, task.assigned_to),
        (TodoStatus::InProgress, Some(ada))
    );
    let calls = floor.texts(ada, |body| match body {
        RecordBody::Tool(call) => Some(format!("{} {} {:?}", call.name, call.preview, call.state)),
        _ => None,
    });
    assert_eq!(calls, ["todo_claim #1: A task Done"]);
}

#[test]
fn a_hidden_user_interface_does_not_block_the_agents() {
    const CALLS: usize = 300;
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let mcp = world.mcp(Harness::Claude);
    for _ in 0..CALLS {
        mcp.ok("todo_list", json!({}));
    }
    floor.turn(ada, "hello");
    // Nobody read the events. The newest ones are there, and the view has the last state.
    let batch = floor.api.drain_events();
    assert!(batch.events.len() < CALLS && batch.lost > 0);
    assert_eq!(floor.agent(ada).summary.state(), AgentState::Idle);
    assert_eq!(floor.api.drain_events().lost, 0);
}
