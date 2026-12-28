//! Recover interrupted turns without reopening idle floors.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::sync::mpsc;
use std::time::Duration;

use common::{World, until};
use office_core::agent::{AgentState, Away, AwayReason, ProcessState};
use office_core::api::{CloseResult, Command, OfficeApi, OpenState};
use office_core::floor::{FLOOR_FILE, FLOOR_LOCK, FloorFile};
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::resume::{ResumeFile, ResumeFloors};
use office_core::state::StateFolder;
use office_engine::FLOOR_LIMIT;
use office_harnesses::environment::Environment;
use serde_json::json;

const RESUME_PROMPT: &str = "Office restarted while you were in the middle of a turn.";

fn pending(world: &World) -> ResumeFloors {
    ResumeFile::new(world.folders()).load().unwrap()
}

#[test]
fn live_turns_survive_shutdown_and_are_consumed_after_recovery() {
    let mut world = World::new();
    let idle_floor = world.add_project("idle");
    let idle_id = world.open_at(&idle_floor).api.id();
    let project = world.project().canonicalize().unwrap();
    let (id, ada) = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Claude, None);
        assert!(pending(&world).is_empty());
        floor.turn(ada, "first");
        until("the finished turn is cleared", || {
            pending(&world).is_empty().then_some(())
        });
        floor.hold(ada);
        until("the active turn is written", || {
            (pending(&world).get(&project) == Some(&BTreeSet::from([ada]))).then_some(())
        });
        floor.run(Command::Cancel { agent: ada });
        floor.wait_state(ada, AgentState::Idle);
        until("the cancelled turn is cleared", || {
            pending(&world).is_empty().then_some(())
        });
        floor.hold(ada);
        (floor.api.id(), ada)
    };

    world.shutdown();
    assert_eq!(pending(&world)[&project], BTreeSet::from([ada]));
    world.start();
    until("the interrupted floor reopens", || world.office().floor(id));
    assert!(world.office().floor(idle_id).is_none());
    {
        let floor = world.floor(id);
        floor.wait_reply(ada, RESUME_PROMPT);
        floor.wait_state(ada, AgentState::Idle);
        until("the completed recovery turn is cleared", || {
            pending(&world).is_empty().then_some(())
        });
        assert_eq!(floor.turn(ada, "recall"), "First: first");
    }

    world.restart();
    assert!(
        world
            .office()
            .floors()
            .iter()
            .all(|floor| floor.live.is_none())
    );
}

#[test]
fn recovery_uses_markers_written_while_the_app_was_running() {
    let mut world = World::new();
    let project = world.project().canonicalize().unwrap();
    let missing = world.path("missing");
    let file = world.folders().app().join("resume.json");
    let (id, ada, idle, away, asking, failed, crash_markers, mut saved) = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Claude, None);
        let idle = floor.hire("Idle", Harness::Claude, None);
        let away = floor.hire("Away", Harness::Claude, None);
        let failed = floor.hire("Failed", Harness::Claude, None);
        let asking = floor.hire("Asking", Harness::Codex, None);
        floor.hold(asking);
        world.mcp(Harness::Codex).ok("ask_user", json!({"questions": [
            {"question": "Go?", "options": ["Yes"], "allowMultiple": false, "allowFreeform": true}
        ]}));
        floor.wait_state(asking, AgentState::WaitingForUser);
        // Even a first turn can have a saved conversation before it ends.
        floor.hold(ada);
        until("the active turn is written", || {
            pending(&world)
                .get(&project)
                .filter(|agents| agents.contains(&ada))
                .map(|_| ())
        });
        let state = floor.state_folder().join(FLOOR_FILE);
        let saved = until("the first turn has a saved conversation", || {
            let saved = fs::read(&state).ok()?;
            let saved: FloorFile = serde_json::from_slice(&saved).unwrap();
            saved
                .agents
                .iter()
                .find(|agent| agent.id == ada)
                .is_some_and(|agent| agent.session.as_ref().is_some_and(|session| session.used))
                .then_some(saved)
        });
        let crash_markers = fs::read(&file).unwrap();
        let id = floor.api.id();
        assert_eq!(world.office().close(id, true), CloseResult::Closing);
        (id, ada, idle, away, asking, failed, crash_markers, saved)
    };
    world.shutdown();
    assert!(
        pending(&world).is_empty(),
        "closing a floor clears its entry"
    );

    // Restore the state written before shutdown to simulate a crash. Inject
    // stale entries for blocked agents and a project that has since disappeared.
    fs::write(&file, crash_markers).unwrap();
    let resume = ResumeFile::new(world.folders());
    let mut agents = pending(&world).remove(&project).unwrap();
    agents.extend([away, asking, failed, AgentId::new(30).unwrap()]);
    resume.set(&project, agents).unwrap();
    resume.set(&missing, BTreeSet::from([ada])).unwrap();

    let path = world.state(&project).join(FLOOR_FILE);
    for agent in &mut saved.agents {
        if agent.id == away {
            agent.away = Some(Away {
                reason: AwayReason::Exited,
                detail: None,
                until: None,
                substitute: None,
            });
        }
        if agent.id == failed {
            agent.turn_failures = 1;
        }
    }
    fs::write(path, serde_json::to_vec(&saved).unwrap()).unwrap();

    let claude = world.starts(Harness::Claude);
    let codex = world.starts(Harness::Codex);
    world.start();
    until("the floor reopens", || world.office().floor(id));
    let floor = world.floor(id);
    floor.wait_reply(ada, RESUME_PROMPT);
    floor.wait_state(ada, AgentState::Idle);
    until("the missing folder entry is removed", || {
        pending(&world).is_empty().then_some(())
    });
    assert_eq!(world.office().floors().len(), 1);
    assert_eq!(world.starts(Harness::Claude), claude + 1);
    assert_eq!(world.starts(Harness::Codex), codex);
    assert_eq!(floor.agent(idle).summary.state(), AgentState::Sleeping);
    assert_eq!(floor.agent(away).summary.state(), AgentState::Away);
    assert_eq!(
        floor.agent(asking).summary.state(),
        AgentState::WaitingForUser
    );
    assert_eq!(floor.agent(failed).summary.state(), AgentState::Sleeping);
    assert_eq!(floor.turn(ada, "recall"), "First: wait");
}

#[test]
fn recovery_respects_the_live_floor_limit() {
    let mut world = World::new();
    world.shutdown();
    let resume = ResumeFile::new(world.folders());
    for number in 0..=FLOOR_LIMIT {
        let project = world
            .add_project(&format!("floor-{number}"))
            .canonicalize()
            .unwrap();
        resume
            .set(&project, BTreeSet::from([AgentId::new(1).unwrap()]))
            .unwrap();
    }

    world.start();
    until("the maximum number of floors reopens", || {
        let open = world
            .office()
            .floors()
            .iter()
            .filter(|floor| floor.live.is_some())
            .count();
        (open == FLOOR_LIMIT).then_some(())
    });
    until("only the floor beyond the limit stays pending", || {
        (pending(&world).len() == 1).then_some(())
    });
}

#[test]
fn startup_can_return_while_another_process_holds_the_resume_lock() {
    let mut world = World::new();
    let (id, ada) = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Claude, None);
        floor.hold(ada);
        (floor.api.id(), ada)
    };
    world.shutdown();
    assert!(!pending(&world).is_empty());

    let folder = StateFolder::open(world.folders().app()).unwrap().unwrap();
    let lock = folder.lock("resume.lock").unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            world.start();
            let office = world.office();
            sender
                .send((office.floor(id).is_some(), office.drain_notices()))
                .unwrap();
        });
        let result = receiver.recv_timeout(common::LIMIT);
        drop(lock);
        let (opened, notices) = result.expect("startup returns while resume.lock is still held");
        assert!(!opened);
        assert!(notices.is_empty(), "{notices:?}");
    });

    until(
        "the interrupted floor reopens after the lock is released",
        || world.office().floor(id),
    );
    let floor = world.floor(id);
    floor.wait_reply(ada, RESUME_PROMPT);
    assert!(world.office().drain_notices().is_empty());
}

fn recovery_notice(world: &World) -> Vec<String> {
    until("the recovery file error is reported", || {
        let notices = world.office().drain_notices();
        (!notices.is_empty()).then_some(notices)
    })
}

#[test]
fn missing_recovery_data_is_normal_and_corrupt_or_other_versions_give_one_notice() {
    let mut world = World::new();
    world.office().shutdown();
    assert!(world.office().drain_notices().is_empty());
    world.shutdown();
    let app = StateFolder::open(world.folders().app()).unwrap().unwrap();
    let file = app.file("resume.json");
    assert!(!file.exists());
    for (data, error) in [
        ("{", "EOF"),
        (
            r#"{"version":2,"floors":{}}"#,
            "version: 2 is not supported",
        ),
    ] {
        app.replace("resume.json", data.as_bytes()).unwrap();
        world.start();
        let notices = recovery_notice(&world);
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].contains("resume.json") && notices[0].contains(error),
            "{notices:?}"
        );
        assert!(world.office().floors().is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), data);
        world.shutdown();
    }
}

#[test]
fn a_damaged_recovery_file_is_reported_once_across_startup_and_floors() {
    let mut world = World::new();
    world.shutdown();
    let app = StateFolder::open(world.folders().app()).unwrap().unwrap();
    app.replace("resume.json", b"{").unwrap();

    world.start();
    let notices = recovery_notice(&world);
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("resume.json") && notices[0].contains("EOF"));
    let floor = world.open();
    assert!(floor.api.drain_notices().is_empty());
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.hold(ada);
    // Keep an active turn while the writer attempts and retries its save.
    std::thread::sleep(Duration::from_millis(2200));
    assert!(floor.api.drain_notices().is_empty());
    assert!(world.office().drain_notices().is_empty());
    assert_eq!(app.read("resume.json").unwrap().unwrap(), b"{");
}

#[test]
fn startup_skips_a_floor_that_another_office_has_open() {
    let mut world = World::new();
    let held = world.project().canonicalize().unwrap();
    let free = world.add_project("free").canonicalize().unwrap();
    let (held_id, ada) = {
        let floor = world.open();
        (floor.api.id(), floor.hire("Ada", Harness::Claude, None))
    };
    world.shutdown();
    let resume = ResumeFile::new(world.folders());
    let agents = BTreeSet::from([ada]);
    resume.set(&held, agents.clone()).unwrap();
    resume.set(&free, agents.clone()).unwrap();
    let other = StateFolder::open(world.state(&held)).unwrap().unwrap();
    let _lock = other.try_lock(FLOOR_LOCK).unwrap().unwrap();

    world.start();
    // The held floor is the only recent floor, so startup tries it first.
    until("the free floor reopens", || {
        world
            .office()
            .floors()
            .into_iter()
            .find(|floor| floor.path == free && floor.live.is_some())
    });

    assert!(world.office().floor(held_id).is_none());
    assert!(world.office().drain_notices().is_empty());
    assert_eq!(pending(&world)[&held], agents);
    assert_eq!(
        world.opened(world.office().open(&held)),
        OpenState::Failed("Another Clanker Office has this project open.".to_owned())
    );
}

#[test]
fn a_held_resume_lock_does_not_prevent_shutdown() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let app = StateFolder::open(world.folders().app()).unwrap().unwrap();
    let lock = app.lock("resume.lock").unwrap();
    floor.hold(ada);
    drop(floor);

    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            world.office().shutdown();
            sender.send(world.office().drain_notices()).unwrap();
        });
        let result = receiver.recv_timeout(Duration::from_secs(8));
        drop(lock);
        let notices = result.expect("shutdown finishes while resume.lock is still held");
        assert!(
            notices
                .iter()
                .any(|text| text.contains("resume.lock") && text.contains("timed out")),
            "{notices:?}"
        );
    });
    world.shutdown();
    assert!(pending(&world).is_empty());
}

#[test]
fn a_second_shutdown_keeps_the_recovery_prompt_until_the_harness_can_take_it() {
    let mut world = World::new();
    let project = world.project().canonicalize().unwrap();
    let (id, ada) = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Codex, None);
        floor.hold(ada);
        (floor.api.id(), ada)
    };
    world.shutdown();

    let program = world.path("bin/codex");
    let original = fs::read_to_string(&program).unwrap();
    let shell = Environment::inherit().find_program("sh").unwrap();
    world.install("codex", &format!("#!{}\nexec sleep 100\n", shell.display()));
    world.start();
    until("the floor reopens", || world.office().floor(id));
    {
        let floor = world.floor(id);
        until("the harness starts but cannot take the prompt", || {
            (floor.agent(ada).summary.process == ProcessState::Starting).then_some(())
        });
        assert_eq!(pending(&world)[&project], BTreeSet::from([ada]));
    }
    world.shutdown();
    assert_eq!(pending(&world)[&project], BTreeSet::from([ada]));

    world.install("codex", &original);
    world.start();
    until("the floor reopens again", || world.office().floor(id));
    let floor = world.floor(id);
    floor.wait_reply(ada, RESUME_PROMPT);
    until("the recovered turn is cleared", || {
        pending(&world).is_empty().then_some(())
    });
}

#[test]
fn a_locked_resume_file_does_not_block_the_floor_view_or_commands() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let folder = StateFolder::open(world.folders().app()).unwrap().unwrap();
    let lock = folder.lock("resume.lock").unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            floor.hold(ada);
            assert_eq!(floor.agent(ada).summary.state(), AgentState::Active);
            floor.run(Command::Cancel { agent: ada });
            floor.wait_state(ada, AgentState::Idle);
            sender.send(()).unwrap();
        });
        let result = receiver.recv_timeout(common::LIMIT);
        drop(lock);
        result.expect("the floor stays responsive while resume.lock is held");
    });
    floor.hold(ada);
    until("the latest active turn is written", || {
        (!pending(&world).is_empty()).then_some(())
    });
}

#[test]
fn retrying_recovery_writes_only_reports_new_errors() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let app = StateFolder::open(world.folders().app()).unwrap().unwrap();
    let set_version = |version| {
        let data = json!({"version": version, "floors": {}});
        app.replace("resume.json", data.to_string().as_bytes())
            .unwrap();
    };
    let wait_error = |version| {
        let error = format!("version: {version} is not supported");
        until("the recovery writer reports the error", || {
            floor
                .api
                .drain_notices()
                .iter()
                .any(|text| text.contains(&error))
                .then_some(())
        });
    };
    set_version(2);
    floor.hold(ada);
    wait_error(2);
    // Let more than one retry run after the user dismisses the notice.
    std::thread::sleep(Duration::from_millis(2200));
    assert!(floor.api.drain_notices().is_empty());

    set_version(3);
    wait_error(3);
    set_version(1);
    until("a retry saves the active turn", || {
        let floors = pending(&world);
        floors
            .values()
            .any(|agents| agents.contains(&ada))
            .then_some(())
    });

    // A successful write resets the notice, so this new failure is visible.
    set_version(3);
    floor.run(Command::Cancel { agent: ada });
    wait_error(3);
    set_version(1);
}

#[test]
fn forgetting_a_floor_clears_its_pending_recovery() {
    let mut world = World::new();
    let (id, ada, state) = {
        let floor = world.open();
        let ada = floor.hire("Ada", Harness::Claude, None);
        floor.hold(ada);
        (floor.api.id(), ada, floor.state_folder().join(FLOOR_FILE))
    };
    world.shutdown();
    let saved = fs::read(&state).unwrap();
    fs::write(&state, b"{").unwrap();
    world.start();
    until("the recovery notices the damaged floor", || {
        world
            .office()
            .drain_notices()
            .iter()
            .any(|notice| notice.contains("Could not reopen"))
            .then_some(())
    });
    let project = world.project().canonicalize().unwrap();
    assert_eq!(pending(&world)[&project], BTreeSet::from([ada]));
    world.office().forget(id);
    until("the floor is forgotten", || {
        world.office().floors().is_empty().then_some(())
    });
    assert!(pending(&world).is_empty());
    world.shutdown();
    fs::write(state, saved).unwrap();
    world.start();
    assert!(world.office().floors().is_empty());
}

#[test]
fn recovering_floors_keeps_the_directory_order_and_numbers() {
    let mut world = World::new();
    let older = world.add_project("zzz");
    let newer = world.add_project("aaa");
    let (old_id, new_id) = {
        let first = world.open_at(&older);
        let second = world.open_at(&newer);
        let ada = first.hire("Ada", Harness::Claude, None);
        let bob = second.hire("Bob", Harness::Codex, None);
        first.hold(ada);
        second.hold(bob);
        (first.api.id(), second.api.id())
    };
    world.restart();
    until("both floors reopen", || {
        (world.office().floor(old_id).is_some() && world.office().floor(new_id).is_some())
            .then_some(())
    });
    let entries = world.office().floors();
    assert_eq!(
        entries.iter().map(|floor| floor.floor).collect::<Vec<_>>(),
        [new_id, old_id]
    );
}
