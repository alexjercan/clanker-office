//! The work of to-dos in separate copies of the project, with a real Git: from the start to the approval.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{
    Floor, Hold, LIMIT, Mcp, World, create, inputs, named_rows, set_todo, ticket, until, wait_row,
};
use office_core::agent::AgentState;
use office_core::api::{Command, OfficeApi, OpenState, WorkChange};
use office_core::event::{Activity, AgentEvent};

use office_core::harness::Harness;
use office_core::ids::{AgentId, CommentId, MailId, TicketId, TodoId};
use office_core::mail::{MailAuthor, Topic};
use office_core::state::StateFolder;
use office_core::ticket::TicketStatus;
use office_core::todo::TODOS_FILE;
use office_core::todo::{
    TodoAssignee, TodoChange, TodoEventKind, TodoFields, TodoPriority, TodoStatus,
};
use office_core::transcript::{MAIL_RECEIVED, WORK_RECEIVED};
use office_core::work::{
    ChangePart, Changes, FileLines, FileMode, LineKind, LinePlace, LineSide, WorkNotice,
    WorkRecord, WorkSource, WorkState,
};
use serde_json::{Value, json};

const TITLE: &str = "Draw the clock";
/// Work would arrive long before this time.
const QUIET: Duration = Duration::from_millis(500);

/// A project with one commit.
fn world() -> World {
    let world = World::new();
    world.repository(world.folder.path());
    world
}

/// A to-do that the agent works on.
fn todo(floor: &Floor<'_>, agent: AgentId) -> TodoId {
    floor.todo(TodoFields {
        title: Some(TITLE.into()),
        status: Some(TodoStatus::InProgress),
        assigned_to: Some(Some(agent)),
        ..TodoFields::default()
    })
}

fn work(floor: &Floor<'_>, todo: TodoId) -> WorkRecord {
    let todos = floor.view().todos.clone();
    let work = todos.get(todo).unwrap().record.work.clone();
    work.expect("the to-do has work")
}

fn status(floor: &Floor<'_>, todo: TodoId) -> TodoStatus {
    floor.view().todos.get(todo).unwrap().record.status
}

fn change(floor: &Floor<'_>, todo: TodoId, change: WorkChange) -> Result<(), String> {
    let result = floor.api.change_work(todo, change);
    result.recv_timeout(LIMIT).unwrap()
}

fn changes(floor: &Floor<'_>, source: WorkSource) -> Result<Changes, String> {
    let result = floor.api.work_changes(source);
    result.recv_timeout(LIMIT).unwrap()
}

/// The lines of the first file of the first entry.
fn first_file(floor: &Floor<'_>, source: WorkSource, mode: FileMode) -> FileLines {
    let changes = changes(floor, source).unwrap();
    let entry = &changes.entries[0];
    let lines = floor
        .api
        .work_file(source, entry.part.clone(), entry.files[0].clone(), mode);
    lines.recv_timeout(LIMIT).unwrap().unwrap()
}

/// The first prompt with all these parts.
fn wait_prompt(world: &World, harness: Harness, parts: &[&str]) -> String {
    until(&format!("a prompt with {parts:?}"), || {
        let mut texts = inputs(world, harness).into_iter();
        texts.find(|text| parts.iter().all(|part| text.contains(part)))
    })
}

struct Copy {
    path: PathBuf,
    branch: String,
}

fn start(mcp: &Mcp, todo: TodoId) -> Copy {
    let started = mcp.ok("work_start", json!({"todo_id": todo}));
    let text = |key: &str| started[key].as_str().unwrap().to_owned();
    Copy {
        path: text("path").into(),
        branch: text("branch"),
    }
}

/// Change a file in a copy and hand it in.
fn hand_in(world: &World, mcp: &Mcp, todo: TodoId, copy: &Copy, text: &str) {
    fs::write(copy.path.join("app.txt"), text).unwrap();
    world.commit(&copy.path, "Draw");
    mcp.ok(
        "work_submit",
        json!({"todo_id": todo, "summary": "It ticks."}),
    );
}

fn place(line: u32, text: &str) -> LinePlace {
    LinePlace {
        file: "app.txt".into(),
        side: LineSide::New,
        line,
        line_text: text.into(),
        commit: None,
    }
}

fn comment(line: u32, text: &str) -> WorkChange {
    WorkChange::Comment {
        place: place(line, "TWO"),
        text: text.into(),
    }
}

fn send_back(text: &str) -> WorkChange {
    WorkChange::SendBack { text: text.into() }
}

#[test]
fn a_team_takes_work_from_the_start_to_the_approval() {
    let world = world();
    let floor = world.open();
    let lead = floor.hire("Lea", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let rob = floor.hire("Rob", Harness::Pi, Some(lead));
    floor.wait_state(rob, AgentState::Idle);
    let [lead_mcp, ada_mcp, rob_mcp] =
        [Harness::Claude, Harness::Codex, Harness::Pi].map(|harness| world.mcp(harness));

    let id = todo(&floor, ada);
    let arguments = json!({"todo_id": id});
    assert_eq!(
        rob_mcp.error("work_start", arguments.clone()),
        "Only the agent of the to-do and the team lead can change its work."
    );
    let none = "To-do #1 has no work.";
    assert_eq!(ada_mcp.error("work_get", arguments.clone()), none);
    let copy = start(&ada_mcp, id);
    assert_eq!(copy.branch, "todo-1-draw-the-clock");
    assert!(copy.path.starts_with(floor.state_folder().join("work")));
    // The same copy again, also for the team lead.
    assert_eq!(start(&lead_mcp, id).path, copy.path);
    assert_eq!(world.project().read_dir().unwrap().count(), 2);

    let submit = json!({"todo_id": id, "summary": "It ticks."});
    let error = ada_mcp.error("work_submit", submit.clone());
    assert_eq!(error, "The work has no change.");
    fs::write(copy.path.join("app.txt"), "one\nTWO\nthree\n").unwrap();
    fs::write(copy.path.join("new file.txt"), "tick\n").unwrap();
    let error = ada_mcp.error("work_submit", submit.clone());
    assert_eq!(
        error,
        "These files are not committed:\napp.txt\nnew file.txt"
    );
    let open = ada_mcp.ok("work_get", arguments.clone());
    assert_eq!(open["not_committed"], json!(["app.txt", "new file.txt"]));
    world.commit(&copy.path, "Draw");
    let state = ada_mcp.ok("work_submit", submit.clone());
    assert_eq!(state["state"], "ready_for_review");
    let events = floor.api.drain_events().events;
    assert!(events.contains(&AgentEvent {
        agent: ada,
        activity: Activity::SubmitWork {
            todo: id,
            recipient: Some(lead),
        },
    }));
    assert!(!events.iter().any(|event| matches!(
        &event.activity,
        Activity::Todo { tool } if tool == "work_submit"
    )));
    assert_eq!(status(&floor, id), TodoStatus::InProgress);
    wait_prompt(
        &world,
        Harness::Claude,
        &["Ada handed in the work of to-do #1", "It ticks."],
    );
    until("the lead has a row", || {
        (named_rows(&floor, lead, WORK_RECEIVED) == ["#1: Draw the clock"]).then_some(())
    });
    assert!(floor.view().mails.mails.is_empty());

    // Nobody can end the to-do without an approval.
    let end = json!({"id": id, "status": "completed"});
    let error = ada_mcp.error("todo_update", end);
    assert_eq!(error, "The work of to-do #1 is not approved.");
    let error = lead_mcp.error("todo_delete", json!({"id": id}));
    assert_eq!(
        error,
        "The work of to-do #1 is not approved. Only the user can delete it."
    );

    let note = |line: u32, text: &str| json!({"todo_id": id, "file": "app.txt", "line": line, "side": "new", "text": text});
    let error = ada_mcp.error("work_comment", note(2, "Mine"));
    assert_eq!(
        error,
        "You cannot comment on your own work. Answer a comment with work_reply."
    );
    let error = rob_mcp.error("work_comment", note(9, "Where?"));
    assert_eq!(error, "The file \"app.txt\" has no line 9 on this side.");
    rob_mcp.ok("work_comment", note(2, "Too loud"));
    for tool in ["work_send_back", "work_approve"] {
        let arguments = json!({"todo_id": id, "text": "x", "authority": "x"});
        let mut arguments = arguments.as_object().unwrap().clone();
        let extra = if tool == "work_approve" {
            "text"
        } else {
            "authority"
        };
        arguments.remove(extra);
        assert_eq!(
            rob_mcp.error(tool, Value::Object(arguments)),
            "Only the team lead can send work back or approve it."
        );
    }
    lead_mcp.ok(
        "work_send_back",
        json!({"todo_id": id, "text": "Almost done."}),
    );
    wait_prompt(
        &world,
        Harness::Codex,
        &[
            "Lea sent back the work of to-do #1",
            "Almost done.",
            "Comment #1 at app.txt:2",
            "> TWO",
            "Too loud",
        ],
    );
    let reply = json!({"todo_id": id, "comment_id": 1, "text": "Quiet now."});
    let state = ada_mcp.ok("work_reply", reply);
    assert_eq!(state["state"], "in_progress");
    assert_eq!(state["comments"][0]["replies"][0]["agent_name"], "Ada");
    let error = lead_mcp.error("work_send_back", json!({"todo_id": id, "text": "x"}));
    assert_eq!(error, "The work of to-do #1 is not ready for review.");
    hand_in(&world, &ada_mcp, id, &copy, "one\ntwo!\nthree\n");

    let approve = json!({"todo_id": id, "authority": "Approve it if the tests pass."});
    let state = lead_mcp.ok("work_approve", approve);
    assert_eq!(state["state"], "approved");
    let events = floor.api.drain_events().events;
    assert!(events.contains(&AgentEvent {
        agent: ada,
        activity: Activity::ApproveWork { todo: id },
    }));
    assert!(!events.iter().any(|event| matches!(
        &event.activity,
        Activity::Todo { tool } if tool == "work_approve"
    )));
    assert_eq!(status(&floor, id), TodoStatus::Completed);
    let view = floor.view();
    let history = &view.todos.get(id).unwrap().record.history;
    let work_events: Vec<_> = history
        .iter()
        .filter_map(|event| {
            use TodoEventKind::*;
            matches!(
                event.kind,
                WorkStarted | WorkSubmitted | WorkSentBack | WorkApproved
            )
            .then_some((&event.kind, event.author.agent()))
        })
        .collect();
    use TodoEventKind::*;
    assert_eq!(
        work_events,
        [
            (&WorkStarted, Some(ada)),
            (&WorkSubmitted, Some(ada)),
            (&WorkSentBack, Some(lead)),
            (&WorkSubmitted, Some(ada)),
            (&WorkApproved, Some(lead)),
        ]
    );
    assert!(history.iter().any(|event| event.kind
        == StatusChanged {
            from: TodoStatus::InProgress,
            to: TodoStatus::Completed,
        }
        && event.author.agent() == Some(lead)));
    // The lead knows it already.
    assert_eq!(work(&floor, id).notice, None);
    let approval = work(&floor, id).approval.unwrap();
    assert_eq!(
        approval.authority.as_deref(),
        Some("Approve it if the tests pass.")
    );
    let project = world.project();
    let log = world.git(&project, &["log", "--format=%s|%an|%b"]);
    assert_eq!(log, "Draw the clock|Test User|\nFirst|Test User|");
    assert_eq!(
        fs::read_to_string(project.join("app.txt")).unwrap(),
        "one\ntwo!\nthree\n"
    );
    assert!(world.git(&project, &["status", "--porcelain"]).is_empty());
    assert!(!copy.path.exists());
    assert_eq!(
        world.git(&project, &["branch", "--format=%(refname:short)"]),
        "main"
    );

    // The changes stay for the user until the to-do goes.
    let source = WorkSource::Todo(id);
    let titles: Vec<_> = changes(&floor, source)
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.title.clone())
        .collect();
    assert_eq!(titles, ["Draw", "Draw"]);
    let error = ada_mcp.error("work_start", arguments);
    assert_eq!(error, "This to-do is completed or cancelled.");
    lead_mcp.ok("todo_delete", json!({"id": id}));
    until("the kept commits go away", || {
        world
            .git(&project, &["for-each-ref", "refs/clanker-office"])
            .is_empty()
            .then_some(())
    });
    assert!(floor.api.drain_notices().is_empty());
}

#[test]
fn the_user_reviews_the_work_of_an_agent_without_a_lead() {
    let world = world();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    let mcp = world.mcp(Harness::Codex);
    let id = todo(&floor, ada);
    let copy = start(&mcp, id);
    assert_eq!(
        change(&floor, id, comment(2, "Early")).unwrap_err(),
        "The work of to-do #1 is not ready for review."
    );
    hand_in(&world, &mcp, id, &copy, "one\nTWO\nthree\n");
    let mails = floor.view().mails.clone();
    let mail = &mails.mails[0].mail;
    assert_eq!(
        (mail.subject.as_str(), mail.topic),
        (TITLE, Some(Topic::Todo(id)))
    );
    assert_eq!(mail.last().body, "It ticks.");

    // Drafts stay until they are sent, and the agent does not see them.
    change(&floor, id, comment(2, "First")).unwrap();
    change(&floor, id, comment(3, "Second")).unwrap();
    change(&floor, id, comment(1, "Third")).unwrap();
    let edit = |number: u32, text: Option<&str>| WorkChange::EditComment {
        comment: CommentId::new(number).unwrap(),
        text: text.map(str::to_owned),
    };
    change(&floor, id, edit(1, Some("Changed"))).unwrap();
    change(&floor, id, edit(3, None)).unwrap();
    assert!(change(&floor, id, edit(1, Some(" "))).is_err());
    let seen = mcp.ok("work_get", json!({"todo_id": id}));
    assert_eq!(seen["comments"], json!([]));

    change(&floor, id, send_back("")).unwrap();
    let prompt = wait_prompt(&world, Harness::Codex, &["The user sent back the work"]);
    assert!(prompt.contains("Changed") && prompt.contains("Second"));
    assert!(!prompt.contains("Third"));
    assert_eq!(work(&floor, id).state, WorkState::InProgress);
    let sent = change(&floor, id, edit(1, None)).unwrap_err();
    assert_eq!(sent, "The comment was sent already.");

    floor.wait_state(ada, AgentState::Idle);
    hand_in(&world, &mcp, id, &copy, "one\ntwo\nTHREE\n");
    let error = change(&floor, id, send_back(" ")).unwrap_err();
    assert_eq!(error, "The text is empty.");

    // The approval is only for the state that was handed in.
    fs::write(copy.path.join("late.txt"), "late").unwrap();
    let changed = "The work changed after it was handed in. The agent must hand it in again.";
    let error = change(&floor, id, WorkChange::Approve).unwrap_err();
    assert_eq!(error, changed);
    world.commit(&copy.path, "Late");
    let error = change(&floor, id, WorkChange::Approve).unwrap_err();
    assert_eq!(error, changed);
    let submit = json!({"todo_id": id, "summary": "Again"});
    mcp.ok("work_submit", submit.clone());

    // Local changes of the user in the same file stop it.
    let file = world.project().join("app.txt");
    fs::write(&file, "mine\n").unwrap();
    let error = change(&floor, id, WorkChange::Approve).unwrap_err();
    assert_eq!(
        error,
        "The project folder has other changes in the same files:\napp.txt"
    );
    // Other changes in the same lines send the work back.
    fs::write(&file, "one\ntwo\n3\n").unwrap();
    world.commit(&world.project(), "Mine");
    let error = change(&floor, id, WorkChange::Approve).unwrap_err();
    assert_eq!(
        error,
        "The work and the project have different changes in the same lines:\napp.txt"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n3\n");
    wait_prompt(
        &world,
        Harness::Codex,
        &["does not fit into the project", "app.txt", "work_update"],
    );
    let updated = mcp.ok("work_update", json!({"todo_id": id}));
    assert_eq!(updated["conflicts"], json!(["app.txt"]));
    assert!(mcp.error("work_submit", submit).contains("app.txt"));
    hand_in(&world, &mcp, id, &copy, "one\ntwo\n3 THREE\n");
    fs::write(world.project().join("other.txt"), "open\n").unwrap();
    change(&floor, id, WorkChange::Approve).unwrap();
    assert!(floor.api.drain_events().events.contains(&AgentEvent {
        agent: ada,
        activity: Activity::ApproveWork { todo: id },
    }));
    assert_eq!(work(&floor, id).approval.unwrap().by, MailAuthor::User);
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n3 THREE\n");
    let open = first_file(&floor, WorkSource::Project, FileMode::Changes);
    assert_eq!(open.lines()[1].kind, LineKind::Added);
    assert_eq!(status(&floor, id), TodoStatus::Completed);
}

/// Stop the app, change the saved work, and start again.
fn change_saved(world: &mut World, change: impl FnOnce(&mut Value)) {
    let folder = world.state(&world.project());
    world.shutdown();
    let folder = StateFolder::open(folder).unwrap().unwrap();
    let mut file: Value =
        serde_json::from_slice(&fs::read(folder.file(TODOS_FILE)).unwrap()).unwrap();
    change(&mut file["tasks"][0]["work"]);
    folder
        .replace(TODOS_FILE, file.to_string().as_bytes())
        .unwrap();
    world.start();
}

#[test]
fn each_state_survives_a_restart() {
    let mut world = world();
    let id = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Codex, None);
        let id = todo(&floor, ada);
        let copy = start(&world.mcp(Harness::Codex), id);
        fs::write(copy.path.join("app.txt"), "one\nTWO\nthree\n").unwrap();
        id
    };
    world.restart();
    let copy = {
        let floor = world.open();
        let ada = floor.view().agents[0].summary.id;
        let changes = changes(&floor, WorkSource::Todo(id)).unwrap();
        assert_eq!(changes.entries[0].part, ChangePart::Open);
        floor.turn(ada, "hello");
        let mcp = world.mcp(Harness::Codex);
        let copy = start(&mcp, id);
        hand_in(&world, &mcp, id, &copy, "one\nTWO\nthree\n");
        change(&floor, id, comment(2, "Why?")).unwrap();
        copy
    };
    world.restart();
    let work_now = {
        let floor = world.open();
        let work = work(&floor, id);
        assert_eq!(work.state, WorkState::ReadyForReview);
        assert_eq!(work.comments[0].text, "Why?");
        work
    };

    // The app ended before the project got the work.
    let head = world.git(&world.project(), &["rev-parse", "HEAD"]);
    let next = work_now.head.unwrap();
    let approval = json!({"by": "user", "at": 1});
    let landing = json!({"from": head, "to": next, "approval": approval});
    change_saved(&mut world, |work| work["landing"] = landing.clone());
    {
        let floor = world.open();
        let notice = until("a notice", || floor.api.drain_notices().pop());
        assert_eq!(
            notice,
            "The approval of the work of to-do #1 was interrupted. The project did not change. Approve it again."
        );
        assert_eq!(work(&floor, id).state, WorkState::ReadyForReview);
        assert_eq!(work(&floor, id).landing, None);
    }
    // It ended after that, and before the state was on the disk.
    world.shutdown();
    world.git(&world.project(), &["merge", "-q", "--ff-only", &next]);
    change_saved(&mut world, |work| work["landing"] = landing);
    {
        let floor = world.open();
        until("the approval ends", || {
            (work(&floor, id).state == WorkState::Approved && !copy.path.exists()).then_some(())
        });
        assert_eq!(status(&floor, id), TodoStatus::Completed);
        assert!(floor.api.drain_notices().is_empty());
    }
    world.restart();
    let floor = world.open();
    assert_eq!(work(&floor, id).state, WorkState::Approved);
}

#[test]
fn only_the_user_can_delete_work_that_is_not_approved() {
    let mut world = world();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    let mcp = world.mcp(Harness::Codex);
    let id = todo(&floor, ada);
    let copy = start(&mcp, id);
    fs::write(copy.path.join("app.txt"), "x\n").unwrap();
    world.commit(&copy.path, "Draw");
    let delete = TodoChange::Delete {
        id,
        recursive: false,
    };
    floor.run(Command::Todo(delete));
    let branches =
        |world: &World| world.git(&world.project(), &["branch", "--format=%(refname:short)"]);
    until("the copy goes away", || {
        (!copy.path.exists() && branches(&world) == "main").then_some(())
    });

    // A copy that was removed by hand is an error, and the agent learns how to get it back.
    let id = todo(&floor, ada);
    let copy = start(&mcp, id);
    fs::remove_dir_all(&copy.path).unwrap();
    let error = mcp.error("work_start", json!({"todo_id": id}));
    assert!(error.contains("is gone") && error.contains("git worktree add --force"));
    let error = changes(&floor, WorkSource::Todo(id)).unwrap_err();
    assert!(error.contains("The copy of the project is gone"), "{error}");
    world.git(
        &world.project(),
        &[
            "worktree",
            "add",
            "-q",
            "--force",
            copy.path.to_str().unwrap(),
            &copy.branch,
        ],
    );
    assert_eq!(start(&mcp, id).path, copy.path);

    // The app forgot the to-do of a copy with changes. The copy stays, and the user knows it.
    fs::write(copy.path.join("app.txt"), "y\n").unwrap();
    let state = world.state(&world.project());
    drop(floor);
    world.shutdown();
    let folder = StateFolder::open(state).unwrap().unwrap();
    let mut file: Value =
        serde_json::from_slice(&fs::read(folder.file(TODOS_FILE)).unwrap()).unwrap();
    file["tasks"] = json!([]);
    folder
        .replace(TODOS_FILE, file.to_string().as_bytes())
        .unwrap();
    world.start();
    let floor = world.open();
    let notice = until("a notice", || floor.api.drain_notices().pop());
    assert!(notice.contains("so it stays") && notice.contains(&copy.branch));
    assert!(copy.path.exists());
}

#[test]
fn a_job_can_run_in_the_copy() {
    let world = world();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    let mcp = world.mcp(Harness::Codex);
    let id = todo(&floor, ada);
    let job = |todo: Option<TodoId>| {
        let mut arguments =
            json!({"description": "Print the job folder", "argv": ["sh", "-c", "pwd -P"]});
        if let Some(todo) = todo {
            arguments["todo_id"] = json!(todo);
        }
        arguments
    };
    let error = mcp.error("background_start", job(Some(id)));
    assert_eq!(error, "To-do #1 has no work.");
    let copy = start(&mcp, id);
    for (todo, folder) in [(Some(id), &copy.path), (None, &world.project())] {
        let started = mcp.ok("background_start", job(todo));
        let job = json!({"job_id": started["job_id"]});
        let output = until("the job ends", || {
            let job = mcp.ok("background_output", job.clone());
            (job["state"] == "exited").then(|| job["output"].as_str().unwrap().to_owned())
        });
        let folder = folder.canonicalize().unwrap();
        assert_eq!(Path::new(output.trim()), folder);
    }
}

#[test]
fn the_message_about_work_waits_for_its_reader() {
    let world = world();
    let floor = world.open();
    let lead = floor.hire("Lea", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let mcp = world.mcp(Harness::Codex);
    let id = todo(&floor, ada);
    let copy = start(&mcp, id);
    floor.hold(lead);
    hand_in(&world, &mcp, id, &copy, "one\nTWO\nthree\n");
    std::thread::sleep(QUIET);
    assert!(named_rows(&floor, lead, WORK_RECEIVED).is_empty());
    floor.run(Command::Cancel { agent: lead });
    until("the lead gets the message", || {
        (!named_rows(&floor, lead, WORK_RECEIVED).is_empty()).then_some(())
    });
    floor.wait_state(lead, AgentState::Idle);

    // The work moves with the to-do.
    let bob = floor.hire("Bob", Harness::Pi, Some(lead));
    floor.run(Command::Todo(TodoChange::Update {
        id,
        fields: TodoFields {
            assigned_to: Some(Some(bob)),
            ..TodoFields::default()
        },
    }));
    change(&floor, id, send_back("Smaller, please.")).unwrap();
    wait_prompt(&world, Harness::Pi, &["Smaller, please."]);
    assert!(named_rows(&floor, ada, WORK_RECEIVED).is_empty());
    let bob_mcp = world.mcp(Harness::Pi);
    assert_eq!(start(&bob_mcp, id).path, copy.path);
    let error = mcp.error("work_update", json!({"todo_id": id}));
    assert!(error.starts_with("Only the agent of the to-do"), "{error}");

    // A cancelled to-do keeps its work, but nobody gets a message.
    set_todo(&floor, id.get(), TodoStatus::Cancelled);
    assert_eq!(
        bob_mcp.error("work_start", json!({"todo_id": id})),
        "This to-do is completed or cancelled."
    );
    assert!(copy.path.exists());
}

#[test]
fn a_project_without_git_says_so() {
    let world = World::new();
    let project = world.project();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Codex, None);
    let mcp = world.mcp(Harness::Codex);
    let id = todo(&floor, ada);
    let missing = "Git is not installed.";
    assert_eq!(mcp.error("work_start", json!({"todo_id": id})), missing);
    assert_eq!(changes(&floor, WorkSource::Project).unwrap_err(), missing);
    world.link("git");
    let error = mcp.error("work_start", json!({"todo_id": id}));
    assert_eq!(error, "The project is not a Git repository.");
    assert_eq!(project.read_dir().unwrap().count(), 0);
    let free = floor.todo(TodoFields::default());
    assert_eq!(
        mcp.error("work_start", json!({"todo_id": free})),
        "Nobody has this to-do. Assign it first."
    );
    assert!(matches!(
        world.opened(world.office().open(&project)),
        OpenState::Ready(_)
    ));
}

const APPROVED: &str = "The user approved the work of to-do";

/// How many prompts of the agents have this text.
fn prompts(world: &World, harness: Harness, part: &str) -> usize {
    let texts = inputs(world, harness);
    texts.iter().filter(|text| text.contains(part)).count()
}

#[test]
fn the_lead_learns_one_time_that_the_user_approved() {
    let mut world = world();
    let id = {
        let floor = world.open();
        let lead = floor.hire("Lea", Harness::Claude, None);
        let ada = floor.hire("Ada", Harness::Codex, Some(lead));
        let mcp = world.mcp(Harness::Codex);
        let id = todo(&floor, ada);
        let copy = start(&mcp, id);
        floor.hold(lead);
        hand_in(&world, &mcp, id, &copy, "one\nTWO\nthree\n");
        change(&floor, id, WorkChange::Approve).unwrap();
        assert_eq!(work(&floor, id).notice, Some(WorkNotice::Approved));
        std::thread::sleep(QUIET);
        assert!(named_rows(&floor, lead, WORK_RECEIVED).is_empty());
        id
    };
    world.restart();
    let lead = {
        let floor = world.open();
        let lead = floor.view().agents[0].summary.id;
        wait_prompt(
            &world,
            Harness::Claude,
            &[APPROVED, TITLE, "on the branch main"],
        );
        until("the message is delivered", || {
            work(&floor, id).notice.is_none().then_some(())
        });
        floor.wait_state(lead, AgentState::Idle);
        assert_eq!(
            named_rows(&floor, lead, WORK_RECEIVED),
            ["#1: Draw the clock"]
        );
        lead
    };
    world.restart();
    let floor = world.open();
    // The lead did this work.
    let id = todo(&floor, lead);
    floor.turn(lead, "hello");
    let mcp = world.mcp(Harness::Claude);
    let copy = start(&mcp, id);
    hand_in(&world, &mcp, id, &copy, "one\n2\nthree\n");
    mcp.ok(
        "work_comment",
        json!({"todo_id": id, "file": "app.txt", "line": 2, "side": "new", "text": "Mine"}),
    );
    change(&floor, id, WorkChange::Approve).unwrap();
    until("the lead gets the message", || {
        (named_rows(&floor, lead, WORK_RECEIVED).len() == 2).then_some(())
    });
    floor.wait_state(lead, AgentState::Idle);
    std::thread::sleep(QUIET);
    assert_eq!(prompts(&world, Harness::Claude, APPROVED), 2);
    // The review came before the message of the first work, so nobody needs it.
    assert_eq!(prompts(&world, Harness::Claude, "Review it."), 0);
}

#[test]
fn a_decision_of_the_user_answers_the_questions_about_the_work() {
    let world = world();
    let floor = world.open();
    let lead = floor.hire("Lea", Harness::Claude, None);
    let ada = floor.hire("Ada", Harness::Codex, Some(lead));
    let [lead_mcp, mcp] = [Harness::Claude, Harness::Codex].map(|harness| world.mcp(harness));
    let hold = Hold::on(&world, "ticket #1");
    create(&floor, "Clock");
    wait_row(&floor, lead, "#1: Clock");
    let id = todo(&floor, ada);
    let other = floor.todo(TodoFields {
        status: Some(TodoStatus::Blocked),
        ..TodoFields::default()
    });
    let plan = json!({"id": 1, "todo_ids": [id, other]});
    lead_mcp.ok("ticket_plan", plan);
    hold.only("no prompt has this text");
    floor.wait_state(lead, AgentState::Idle);

    let number = TicketId::new(1).unwrap();
    let ask = |topic: &str, about: u32| {
        let mail = json!({"subject": "Good?", "body": "Can it go in?", topic: about,
            "needs_answer": true});
        let mail = lead_mcp.ok("mail_send", mail);
        MailId::new(u32::try_from(mail["id"].as_u64().unwrap()).unwrap()).unwrap()
    };
    let waits = |mail: MailId| {
        let mails = floor.view().mails.clone();
        let mail = &mails.get(mail).unwrap().mail;
        assert_eq!(mail.messages.len(), 1, "nobody wrote for the user");
        mail.needs_answer()
    };
    let copy = start(&mcp, id);
    hand_in(&world, &mcp, id, &copy, "one\nTWO\nthree\n");
    let about_work = ask("todo_id", id.get());
    let about_other = ask("todo_id", other.get());
    let about_ticket = ask("ticket_id", 1);
    assert_eq!(ticket(&floor, number).status, TicketStatus::NeedsYou);

    // The ticket has other open work, so its question can be about that.
    change(&floor, id, send_back("Smaller.")).unwrap();
    assert!(!waits(about_work) && waits(about_other) && waits(about_ticket));
    assert_eq!(ticket(&floor, number).status, TicketStatus::NeedsYou);
    set_todo(&floor, other.get(), TodoStatus::Cancelled);
    hand_in(&world, &mcp, id, &copy, "one\ntwo!\nthree\n");
    assert!(waits(about_ticket));
    change(&floor, id, send_back("Smaller again.")).unwrap();
    assert!(!waits(about_ticket) && waits(about_other));
    assert_eq!(ticket(&floor, number).status, TicketStatus::Planned);

    // The approval ends the ticket. The lead gets only the order for the report.
    hand_in(&world, &mcp, id, &copy, "one\nto\nthree\n");
    let about_work = ask("todo_id", id.get());
    let about_ticket = ask("ticket_id", 1);
    assert_eq!(ticket(&floor, number).status, TicketStatus::NeedsYou);
    change(&floor, id, WorkChange::Approve).unwrap();
    assert!(!waits(about_work) && !waits(about_ticket));
    assert_eq!(ticket(&floor, number).status, TicketStatus::Done);
    until("the order for the report", || {
        let rows = named_rows(&floor, lead, MAIL_RECEIVED);
        rows.contains(&"Report for ticket #1: Clock".to_owned())
            .then_some(())
    });
    floor.wait_state(lead, AgentState::Idle);
    std::thread::sleep(QUIET);
    assert_eq!(prompts(&world, Harness::Claude, APPROVED), 0);
}

#[test]
fn todo_history_keeps_actors_attachments_and_mail_on_disk() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let tools = world.mcp(Harness::Claude);
    let id = floor.todo(TodoFields {
        title: Some("History".into()),
        tags: Some(vec!["backlog".into()]),
        ..TodoFields::default()
    });
    let author = MailAuthor::Agent {
        id: ada,
        name: "Ada".into(),
    };
    tools.ok("todo_claim", json!({"id": id}));
    fs::write(world.project().join("notes.txt"), "Review notes").unwrap();
    tools.ok(
        "todo_update",
        json!({"id": id, "priority": "high", "paths": ["notes.txt"]}),
    );
    let attachment = floor.view().todos.get(id).unwrap().record.files[0].clone();
    assert_eq!(attachment.name, "notes.txt");
    let mail = tools.ok(
        "mail_send",
        json!({"todo_id": id, "subject": "Review", "body": "See notes."}),
    );
    let mail: MailId = serde_json::from_value(mail["id"].clone()).unwrap();
    tools.ok(
        "todo_update",
        json!({"id": id, "assigned_to": null, "file_ids": []}),
    );
    tools.error(
        "todo_update",
        json!({"id": id, "priority": "low", "paths": ["absent.txt"]}),
    );

    use TodoEventKind::*;
    let ada_snapshot = TodoAssignee {
        id: ada,
        name: "Ada".into(),
    };
    let expected = [
        Created,
        StatusChanged {
            from: TodoStatus::Pending,
            to: TodoStatus::InProgress,
        },
        AssignmentChanged {
            from: None,
            to: Some(ada_snapshot.clone()),
        },
        PriorityChanged {
            from: TodoPriority::Normal,
            to: TodoPriority::High,
        },
        FileAttached {
            attachment: attachment.clone(),
        },
        MailSent {
            mail,
            subject: "Review".into(),
        },
        AssignmentChanged {
            from: Some(ada_snapshot.clone()),
            to: None,
        },
        FileDetached { attachment },
    ];
    let view = floor.view();
    let history = &view.todos.get(id).unwrap().record.history;
    assert_eq!(
        history.iter().map(|event| &event.kind).collect::<Vec<_>>(),
        expected.each_ref()
    );
    assert_eq!(history[0].author, MailAuthor::User);
    assert!(
        history[1..]
            .iter()
            .all(|event| event.author == author && event.at > 0)
    );
    let bytes = fs::read(world.state(&world.project()).join(TODOS_FILE)).unwrap();
    let saved: office_core::todo::TodoFile = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved.tasks[0].history, *history);

    let assigned = floor.todo(TodoFields {
        title: Some("Assigned when fired".into()),
        assigned_to: Some(Some(ada)),
        tags: Some(vec!["backlog".into()]),
        ..TodoFields::default()
    });
    floor.run(Command::Fire { agent: ada });
    let view = until("the agent and the assignment are removed", || {
        let view = floor.view();
        (view.agents.is_empty() && view.todos.get(assigned)?.record.assigned_to.is_none())
            .then_some(view)
    });
    let task = &view.todos.get(assigned).unwrap().record;
    assert_eq!(
        task.history.last().unwrap().kind,
        AssignmentChanged {
            from: Some(ada_snapshot),
            to: None
        }
    );
    let bytes = fs::read(world.state(&world.project()).join(TODOS_FILE)).unwrap();
    let saved: office_core::todo::TodoFile = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        saved.tasks.iter().find(|row| row.id == assigned),
        Some(task)
    );
}
