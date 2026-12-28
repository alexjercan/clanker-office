//! The numbers of a real process and its child.

#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::{ErrorOutput, Process};
use office_harnesses::usage::Reading;

const LIMIT: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread")]
async fn a_family_uses_time_until_its_end() {
    let environment = Environment::inherit();
    let launch = Launch {
        program: environment.find_program("sh").unwrap(),
        // The work runs in a child.
        arguments: ["-c", "(while :; do :; done) & wait"]
            .map(Into::into)
            .into(),
        environment,
    };
    let folder = tempfile::tempdir().unwrap();
    let process = Process::start(&launch, folder.path(), ErrorOutput::Discard).unwrap();
    let family = process.family().unwrap();
    let start = Instant::now();
    let usage = loop {
        let reading = Reading::take();
        assert!(reading.cpu.is_some() && reading.memory.is_some());
        let usage = reading.family(&family).unwrap();
        if usage.processes.len() == 2 && usage.time > 5 {
            break usage;
        }
        assert!(start.elapsed() < LIMIT, "{usage:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(usage.memory > 0 && !usage.partial);
    process.stop().await;
    while Reading::take().family(&family).is_some() {
        assert!(start.elapsed() < LIMIT, "the family is still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
