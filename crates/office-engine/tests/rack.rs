//! Saved commands and visits to the Server Rack across floors.

mod common;

use std::fs;

use common::{LIMIT, World, until};
use office_core::api::{CloseResult, OfficeApi};
use office_core::harness::Harness;
use office_core::job::JobState;
use office_core::rack::{COMMANDS_FILE, CommandForm, JOBS_FILE, JobKey, JobLoad, JobProfile};
use office_core::todo::TodoPriority;
use serde_json::json;

fn command(name: &str, line: &str, load: JobLoad, timeout_seconds: Option<u32>) -> CommandForm {
    CommandForm {
        name: name.into(),
        description: format!("Run {name}"),
        line: line.into(),
        cwd: ".".into(),
        profile: JobProfile {
            load,
            gpu: false,
            priority: TodoPriority::Normal,
        },
        timeout_seconds,
        singleton: true,
    }
}

#[test]
fn a_saved_service_blocks_exclusive_work_across_floors_until_stopped() {
    let mut world = World::new();
    let other = world.add_project("other");
    let game = world.open();
    let check = world.open_at(&other);
    let id = game
        .api
        .save_command(
            None,
            command("Play Game", "sleep 100", JobLoad::Medium, None),
        )
        .recv_timeout(LIMIT)
        .unwrap()
        .unwrap();
    let job = game
        .api
        .start_command(id)
        .recv_timeout(LIMIT)
        .unwrap()
        .unwrap();
    assert_eq!(
        job,
        game.api
            .start_command(id)
            .recv_timeout(LIMIT)
            .unwrap()
            .unwrap()
    );
    until("the service runs", || {
        game.api
            .rack_jobs()
            .iter()
            .any(|row| row.job.state == JobState::Running)
            .then_some(())
    });
    assert!(matches!(
        world.office().close(game.api.id(), false),
        CloseResult::Working(_)
    ));
    let cmd = check
        .api
        .save_command(
            None,
            command(
                "Full Check",
                "sh -c 'printf checked'",
                JobLoad::Exclusive,
                Some(30),
            ),
        )
        .recv_timeout(LIMIT)
        .unwrap()
        .unwrap();
    let check_job = check
        .api
        .start_command(cmd)
        .recv_timeout(LIMIT)
        .unwrap()
        .unwrap();
    until("the check waits for the service on another floor", || {
        check
            .api
            .rack_jobs()
            .iter()
            .find(|row| {
                row.job.id == check_job
                    && row.job.state == JobState::Queued
                    && row.waits_for.as_deref() == Some("Play Game")
            })
            .map(|_| ())
    });
    assert_eq!(game.api.rack_jobs().len(), 1);
    game.api
        .rack_stop(JobKey {
            agent: None,
            id: job,
        })
        .unwrap();
    let result = until("the check has one saved result", || {
        check.api.rack_commands().unwrap()[0].result.clone()
    });
    assert_eq!(result.output.text, "checked");
    assert_eq!(
        check.api.rack_commands().unwrap()[0]
            .result
            .as_ref()
            .unwrap()
            .job
            .exit_code,
        Some(0)
    );
    assert!(check.state_folder().join(COMMANDS_FILE).is_file());
    assert!(check.state_folder().join(JOBS_FILE).is_file());
    assert!(!other.join(COMMANDS_FILE).exists());
    let check_key = JobKey {
        agent: None,
        id: check_job,
    };
    check.api.rack_delete(check_key).unwrap();
    assert!(check.api.rack_jobs().is_empty());
    assert_eq!(
        check.api.rack_commands().unwrap()[0]
            .result
            .as_ref()
            .unwrap()
            .output
            .text,
        "checked"
    );
    drop(check);
    drop(game);
    world.restart();
    let check = world.open_at(&other);
    assert!(check.api.rack_jobs().is_empty());
    let saved = check.api.rack_commands().unwrap();
    assert_eq!(saved[0].result.as_ref().unwrap().output.text, "checked");
}

#[test]
fn a_queued_agent_job_wakes_only_its_owner_after_restart() {
    let mut world = World::new();
    let agent = {
        let floor = world.open();
        let agent = floor.hire("Ada", Harness::Claude, None);
        floor.turn(agent, "hello");
        let service = floor
            .api
            .save_command(
                None,
                command("Play Game", "sleep 100", JobLoad::Medium, None),
            )
            .recv_timeout(LIMIT)
            .unwrap()
            .unwrap();
        floor
            .api
            .start_command(service)
            .recv_timeout(LIMIT)
            .unwrap()
            .unwrap();
        until("the service runs", || {
            floor
                .api
                .rack_jobs()
                .iter()
                .any(|row| row.job.state == JobState::Running)
                .then_some(())
        });
        let mcp = world.mcp(Harness::Claude);
        let result = mcp.ok(
            "background_start",
            json!({
                "description": "Run the full check",
                "argv": ["sh", "-c", "echo ran"],
                "load": "exclusive"
            }),
        );
        assert_eq!(result["state"], "queued");
        until("the v3 job was saved without a start time", || {
            let file = floor.state_folder().join(office_core::floor::FLOOR_FILE);
            let floor = office_core::floor::FloorFile::parse(&fs::read(file).ok()?).ok()?;
            let saved = floor
                .agents
                .iter()
                .find(|record| record.id == agent)?
                .jobs
                .first()?;
            (saved.state == JobState::Running && saved.started_at.is_none()).then_some(())
        });
        agent
    };
    world.restart();
    let floor = world.open();
    floor.wait_reply(agent, "Clanker background job #1 failed");
    let row = floor
        .api
        .rack_jobs()
        .into_iter()
        .find(|row| row.key.agent == Some(agent))
        .unwrap();
    assert_eq!(row.description, "Run the full check");
    assert_eq!(row.job.state, JobState::Failed);
    assert!(row.job.started_at.is_none());
}

#[test]
fn a_process_does_not_start_if_its_admission_cannot_be_saved() {
    let world = World::new();
    let floor = world.open();
    let agent = floor.hire("Ada", Harness::Claude, None);
    floor.turn(agent, "hello");
    fs::create_dir(floor.state_folder().join(JOBS_FILE)).unwrap();
    let mcp = world.mcp(Harness::Claude);
    let response = mcp.ok(
        "background_start",
        json!({
            "description": "Check the admission save",
            "argv": ["sh", "-c", "echo launched > rack-launched"]
        }),
    );
    assert_eq!(response["state"], "queued");
    until("the save failure ends the job", || {
        floor
            .api
            .rack_jobs()
            .iter()
            .any(|row| {
                row.job.state == JobState::Failed
                    && row
                        .job
                        .error
                        .as_deref()
                        .is_some_and(|error| error.contains("save"))
            })
            .then_some(())
    });
    assert!(!world.project().join("rack-launched").exists());
    assert!(floor.agent(agent).jobs[0].started_at.is_none());
}

#[test]
fn damaged_optional_sidecars_are_reported_and_preserved() {
    let mut world = World::new();
    let folder = world.open().state_folder();
    assert!(!folder.join(COMMANDS_FILE).exists());
    assert!(!folder.join(JOBS_FILE).exists());
    world.shutdown();
    let state = office_core::state::StateFolder::open(folder)
        .unwrap()
        .unwrap();
    state.replace(JOBS_FILE, b"{").unwrap();
    state.replace(COMMANDS_FILE, b"{").unwrap();
    world.start();
    let floor = world.open();
    let notices = floor.api.drain_notices();
    assert!(notices.iter().any(|notice| notice.contains(JOBS_FILE)));
    assert!(notices.iter().any(|notice| notice.contains(COMMANDS_FILE)));
    assert!(floor.api.rack_commands().is_err());
    assert_eq!(state.read(JOBS_FILE).unwrap().unwrap(), b"{");
    assert_eq!(state.read(COMMANDS_FILE).unwrap().unwrap(), b"{");
}
