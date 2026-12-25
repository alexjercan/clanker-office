//! Processes on Windows. `clanker/development.md` tells how to run these tests with Wine.

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write, stdin};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::{ErrorOutput, Process};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const FOLDER: &str = "TEST_FOLDER";
const LEVEL: &str = "TEST_LEVEL";
const BEAT: Duration = Duration::from_millis(20);
const QUIET: Duration = Duration::from_millis(400);
const LIMIT: Duration = Duration::from_secs(20);

fn helper(name: &str, folder: &Path, extra: &str) -> Launch {
    let mut environment = Environment::inherit();
    environment.set(FOLDER, folder);
    environment.set(LEVEL, extra);
    let arguments = [name, "--exact", "--ignored", "--nocapture"];
    Launch {
        program: std::env::current_exe().unwrap(),
        arguments: arguments.iter().map(OsString::from).collect(),
        environment,
    }
}

fn test_folder() -> PathBuf {
    PathBuf::from(std::env::var_os(FOLDER).expect("only for another test"))
}

/// It writes to a file until something ends it. It has a child that does the same.
#[test]
#[ignore = "another test starts it as its own process"]
fn family() {
    let folder = test_folder();
    let is_parent = std::env::var(LEVEL).unwrap() == "parent";
    let name = if is_parent { "parent" } else { "child" };
    let _child = is_parent.then(|| {
        Command::new(std::env::current_exe().unwrap())
            .args(["family", "--exact", "--ignored"])
            .env(LEVEL, "child")
            .spawn()
            .unwrap()
    });
    for beat in 0.. {
        fs::write(folder.join(name), format!("{beat}")).unwrap();
        sleep(BEAT);
    }
}

#[test]
#[ignore = "another test starts it as its own process"]
fn echo() {
    let mut text = String::new();
    stdin().read_to_string(&mut text).unwrap();
    // The end of the input is a request to end. The program has time for its last work.
    fs::write(test_folder().join("end"), &text).unwrap();
    println!("text: {text}");
    let mut arguments: Vec<_> = std::env::args().collect();
    println!("{:?}", arguments.pop());
    std::io::stdout().flush().unwrap();
    std::process::exit(7);
}

fn wait_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < LIMIT, "{}", path.display());
        sleep(BEAT);
    }
}

fn is_quiet(folder: &Path) -> bool {
    let read = || ["parent", "child"].map(|name| fs::read(folder.join(name)).unwrap());
    let before = read();
    sleep(QUIET);
    before == read()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_the_children_too() {
    let folder = tempfile::tempdir().unwrap();
    for is_dropped in [false, true] {
        let launch = helper("family", folder.path(), "parent");
        let mut process = Process::start(&launch, folder.path(), ErrorOutput::Discard).unwrap();
        for name in ["parent", "child"] {
            wait_file(&folder.path().join(name));
        }
        assert!(!process.has_exited());
        assert!(!is_quiet(folder.path()), "both work");
        if is_dropped {
            drop(process);
        } else {
            process.stop().await;
        }
        assert!(is_quiet(folder.path()), "dropped: {is_dropped}");
        for name in ["parent", "child"] {
            fs::remove_file(folder.path().join(name)).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_gets_its_input_and_gives_its_output() {
    let folder = tempfile::tempdir().unwrap();
    let mut launch = helper("echo", folder.path(), "");
    let argument = r#"a "quoted" \ argument\"#;
    launch.arguments.push(argument.into());
    let mut process = Process::start(&launch, folder.path(), ErrorOutput::Discard).unwrap();
    let mut input = process.take_input().unwrap();
    input.write_all("Gr\u{fc}\u{df}e".as_bytes()).await.unwrap();
    drop(input);
    let mut output = String::new();
    let mut pipe = process.take_output().unwrap();
    pipe.read_to_string(&mut output).await.unwrap();
    assert!(output.contains("text: Gr\u{fc}\u{df}e"), "{output}");
    assert!(output.contains(&format!("{argument:?}")), "{output}");
    assert_eq!(process.finish().await, Some(7));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_lets_the_program_do_its_last_work() {
    let folder = tempfile::tempdir().unwrap();
    let launch = helper("echo", folder.path(), "");
    let process = Process::start(&launch, folder.path(), ErrorOutput::Discard).unwrap();
    process.stop().await;
    assert!(folder.path().join("end").exists());
}

#[test]
fn the_names_of_variables_have_no_case() {
    let mut environment = Environment::default();
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("claude.exe"), "").unwrap();
    fs::write(folder.path().join("claude.cmd"), "").unwrap();
    environment.set("Path", folder.path());
    let found = Some(folder.path().join("claude.exe"));
    assert_eq!(environment.find_program("claude"), found);
    assert_eq!(environment.find_program("claude.exe"), found);
    assert_eq!(environment.get("PATH"), Some(folder.path().as_os_str()));
    environment.remove("path");
    assert_eq!(environment.get("Path"), None);
}
