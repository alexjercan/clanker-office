//! Processes and the microphone on Windows. `tools/test_windows.sh` runs these tests in Wine.

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write, stdin};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use office_core::api::DictationEvent;
use office_core::settings::VoiceSettings;
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::{ErrorOutput, Process};
use office_harnesses::usage::Reading;
use office_harnesses::voice::{
    CHUNK_BYTES, Dictation, MicrophoneError, check_microphone, recorder_unavailable,
};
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
    for beat in 0..u64::MAX {
        fs::write(folder.join(name), format!("{beat}")).unwrap();
        sleep(BEAT);
    }
}

#[test]
#[ignore = "another test starts it as its own process"]
fn echo() {
    let mut text = String::new();
    fs::write(test_folder().join("ready"), "").unwrap();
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
    // The time of the stop is for the last work, not for the start of the program.
    wait_file(&folder.path().join("ready"));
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

/// `tools/test_windows.sh` gives Wine an input that is not real, and tells which one.
/// In the file, each sample is one higher than the last one.
const MICROPHONE: &str = "TEST_MICROPHONE";
const MICROPHONE_NONE: &str = "none";
const MICROPHONE_FILE: &str = "file";
/// Read one request with the audio, answer with a text, and return the samples.
fn serve(listener: &TcpListener) -> Vec<u8> {
    let (mut stream, _) = listener.accept().unwrap();
    let mut data = Vec::new();
    let mut part = [0; 4096];
    // The last boundary of the form ends with this.
    while !data.ends_with(b"--\r\n") {
        let count = stream.read(&mut part).unwrap();
        assert!(count > 0, "the request is not complete");
        data.extend_from_slice(&part[..count]);
    }
    let body = r#"{"text":"hello"}"#;
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", body.len());
    write!(stream, "{head}\r\nConnection: close\r\n\r\n{body}").unwrap();
    let mark = b"\x10\0data";
    let at = data.windows(mark.len()).position(|part| part == mark);
    let at = at.unwrap() + mark.len();
    let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    data[at + 4..at + 4 + size].to_vec()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_microphone_gives_text() {
    let input = std::env::var(MICROPHONE).expect("start this test with tools/test_windows.sh");
    let environment = Environment::default();
    let folder = Path::new(".");
    assert_eq!(recorder_unavailable(&environment), None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = VoiceSettings {
        url: format!("http://{}/", listener.local_addr().unwrap()),
        ..VoiceSettings::default()
    };
    let microphone = check_microphone(folder, &environment).await;
    let (dictation, mut events) = Dictation::start(settings, folder, &environment).unwrap();
    let mut event = async || tokio::time::timeout(LIMIT, events.recv()).await.unwrap();
    match input.as_str() {
        MICROPHONE_NONE => {
            assert_eq!(microphone, Err(MicrophoneError::NotDetected));
            let message = "Could not start Windows audio recording: \
                           There is no microphone. Connect one, and check the default input.";
            let error = Some(DictationEvent::Error(message.to_owned()));
            assert_eq!(event().await, error);
            assert_eq!(event().await, None);
        }
        MICROPHONE_FILE => {
            assert_eq!(microphone, Ok(()));
            let (sender, requests) = std::sync::mpsc::channel();
            std::thread::spawn(move || while sender.send(serve(&listener)).is_ok() {});
            // The first text comes while the microphone still records.
            let text = Some(DictationEvent::Text("hello".to_owned()));
            assert_eq!(event().await, text);
            assert!(dictation.state().recording);
            dictation.stop();
            // The file is faster than speech. So the number of the other texts is open.
            let mut texts = 1;
            while let Some(next) = event().await {
                assert_eq!(Some(next), text);
                texts += 1;
            }
            let parts: Vec<_> = requests.try_iter().collect();
            assert!(texts > 1 && parts.len() == texts, "{texts}");
            let (last, full) = parts.split_last().unwrap();
            assert!(
                full.iter()
                    .all(|part| (CHUNK_BYTES * 3 / 4..=CHUNK_BYTES).contains(&part.len()))
            );
            assert!(last.len() <= CHUNK_BYTES);
            let audio = parts.concat();
            let samples: Vec<_> = audio
                .chunks(2)
                .map(|sample| u16::from_le_bytes(sample.try_into().unwrap()))
                .collect();
            // Wine reads the file faster than a device, and it skips parts. But nothing is silent,
            // comes two times, or comes in the wrong order.
            let step = |pair: &[u16]| pair[1].wrapping_sub(pair[0]);
            assert!(
                samples
                    .windows(2)
                    .all(|pair| (1..0x4000).contains(&step(pair)))
            );
        }
        other => panic!("{MICROPHONE} is {other}"),
    }
    assert!(!dictation.state().recording);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_has_its_children_until_its_end() {
    let folder = tempfile::tempdir().unwrap();
    let launch = helper("family", folder.path(), "parent");
    let process = Process::start(&launch, folder.path(), ErrorOutput::Discard).unwrap();
    let family = process.family().unwrap();
    for name in ["parent", "child"] {
        wait_file(&folder.path().join(name));
    }
    let reading = Reading::take();
    assert!(reading.cpu.is_some_and(|cpu| cpu.total > 0));
    assert!(reading.memory.is_some_and(|memory| memory.total > 0));
    let usage = reading.family(&family).unwrap();
    assert!(usage.processes.len() >= 2 && usage.memory > 0, "{usage:?}");
    process.stop().await;
    assert_eq!(Reading::take().family(&family), None);
}
