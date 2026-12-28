//! The use of the computer by the real processes of a floor, and the size of its files.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::{Floor, LIMIT, World, until};
use office_core::api::Command;
use office_core::harness::Harness;
use office_core::rack::{CommandForm, JobKey, JobProfile};
use office_core::utilization::{ProcessOwner, UtilizationView};
use serde_json::json;

fn measured(floor: &Floor<'_>, what: &str, found: impl Fn(&UtilizationView) -> bool) {
    until(what, || {
        let view = floor.api.utilization();
        found(&view).then_some(())
    });
}

#[test]
fn agents_and_jobs_have_their_own_numbers_until_they_end() {
    let world = World::new();
    let floor = world.open();
    let start = Instant::now();
    let first = floor.api.utilization();
    // The first call must not wait for the system.
    assert!(start.elapsed() < Duration::from_secs(1) && first.at.is_none());
    measured(&floor, "the computer has numbers", |view| {
        view.host
            .cpu
            .is_some_and(|cpu| (0.0..=100.0).contains(&cpu))
            && view.host.memory < view.memory_total
            && view.project.memory == Some(0)
    });
    let ada = floor.hire("Ada", Harness::Codex, None);
    let owner = ProcessOwner::Agent(ada);
    measured(&floor, "the agent has numbers", |view| {
        let mut rows = view.processes.iter();
        rows.any(|row| row.owner == owner && row.usage.cpu.is_some() && row.usage.memory > Some(0))
            && view.project.memory > Some(0)
            && view.project.memory < view.host.memory
    });
    let mcp = world.mcp(Harness::Codex);
    mcp.ok(
        "background_start",
        json!({"argv": ["sleep", "600"], "description": "Wait"}),
    );
    let is_job =
        |owner: ProcessOwner| matches!(owner, ProcessOwner::Job(key) if key.agent == Some(ada));
    measured(&floor, "the job has numbers", |view| {
        let mut rows = view.processes.iter();
        rows.any(|row| is_job(row.owner) && row.usage.memory > Some(0))
    });
    floor.run(Command::Fire { agent: ada });
    measured(&floor, "all processes ended", |view| {
        view.processes.is_empty() && view.project.memory == Some(0)
    });
}

#[test]
fn a_command_of_the_user_has_numbers_for_its_run() {
    let world = World::new();
    let floor = world.open();
    let form = CommandForm {
        name: "Play Game".into(),
        description: "Play the game".into(),
        line: "sleep 600".into(),
        cwd: ".".into(),
        profile: JobProfile::default(),
        timeout_seconds: None,
        singleton: true,
    };
    let saved = floor.api.save_command(None, form).recv_timeout(LIMIT);
    let started = floor.api.start_command(saved.unwrap().unwrap());
    let id = started.recv_timeout(LIMIT).unwrap().unwrap();
    let key = JobKey { agent: None, id };
    measured(&floor, "the command has numbers", |view| {
        let mut rows = view.processes.iter();
        rows.any(|row| row.owner == ProcessOwner::Job(key) && row.usage.memory > Some(0))
            && view.project.memory > Some(0)
    });
    floor.api.rack_stop(key).unwrap();
    measured(&floor, "the command ended", |view| {
        view.processes.is_empty()
    });
}

#[test]
fn a_scan_of_the_disk_ends_with_all_parts() {
    let world = World::new();
    let project = world.project();
    fs::create_dir_all(project.join("target")).unwrap();
    fs::write(project.join("target/app"), [0; 500]).unwrap();
    fs::write(project.join("main.rs"), [0; 30]).unwrap();
    let floor = world.open();
    assert_eq!(floor.api.utilization().disk, None);
    floor.api.scan_disk();
    // A second request does not start a second scan.
    floor.api.scan_disk();
    measured(&floor, "the scan ends", |view| {
        view.disk.is_some() && !view.scanning
    });
    let disk = floor.api.utilization().disk.unwrap();
    assert_eq!((disk.project, disk.build, disk.works), (30, 500, 0));
    assert!(disk.state > 0 && !disk.partial);
}
