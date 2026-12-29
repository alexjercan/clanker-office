//! The clock.

use crate::screen::*;
use crate::world::*;
use office_core::harness::Harness;
use office_harnesses::voice::CHUNK_BYTES;
use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::thread::sleep;

#[test]
fn a_theme_stays_after_a_restart() {
    let (world, screen, mut app) = office(&[]);
    let (place, size) = CONTENT;
    screen.click(CLOCK);
    sleep(MOMENT);
    let mut pictures = Vec::new();
    for theme in [PHOSPHOR_THEME, AMBER_THEME] {
        screen.click(theme);
        sleep(MOMENT);
        pictures.push(screen.area(place, size));
    }
    screen.click(COZY_THEME);
    // The pointer must not be above a row.
    screen.xdo(&["mousemove", "--window", &screen.window, "480", "408"]);
    sleep(MOMENT);
    let cozy = screen.area(place, size);
    screen.save("theme");
    assert!(!pictures.contains(&cozy) && pictures[0] != pictures[1]);
    end(&world, &mut app);

    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    screen.click(CLOCK);
    screen.xdo(&["mousemove", "--window", &screen.window, "480", "408"]);
    until("the clock has the saved theme", || {
        (screen.area(place, size) == cozy).then_some(())
    });
    screen.save("theme-restart");
}

const ACCOUNTS: (u32, u32) = (420, 141);
/// The pages below are higher than the first page, so their tabs are higher too.
const OFFICE_TAB: (u32, u32) = (301, 141);
const DICTATION: (u32, u32) = (539, 141);
const MODELS: (u32, u32) = (658, 141);
const REFRESH: (u32, u32) = (680, 183);
/// The first account.
const CODEX: ((usize, usize), (usize, usize)) = ((246, 208), (450, 60));
const SPEECH_URL: (u32, u32) = (476, 319);
const SAVE_SPEECH: (u32, u32) = (690, 378);
const FIRST_REMOVE: (u32, u32) = (684, 300);
/// The page is smaller without the first model.
const MODEL_ID: (u32, u32) = (596, 338);
const ADD_MODEL: (u32, u32) = (675, 378);
/// In the computer.
const MIC: (u32, u32) = (686, 390);
const SPEECH: &str = "hello world";

/// A speech service that hears the same words in each recording.
fn speech_service() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/inference", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim().to_lowercase();
                if let Some(value) = line.strip_prefix("content-length: ") {
                    length = value.parse().unwrap();
                }
                if line.is_empty() {
                    break;
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let body = json!({"text": SPEECH}).to_string();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}", body.len());
            write!(stream, "{head}\r\nConnection: close\r\n\r\n{body}").unwrap();
        }
    });
    url
}

fn install_recorder(world: &World) {
    let python = world.path("bin/python3");
    let recorder = include_str!("../../../office-harnesses/tests/fixtures/fake_recorder.py");
    world.install("pw-record", &format!("#!{}\n{recorder}", python.display()));
    let speech = b"\x34\x12\xcc\xed".repeat(CHUNK_BYTES / 4);
    fs::write(world.path("fake/pcm"), speech).unwrap();
}

/// The end of a page that is higher than the window.
fn scroll_down(screen: &Screen) {
    screen.send(&[
        screen.moves_to(SPEECH_URL),
        "click --repeat 10 --delay 40 5".into(),
    ]);
    sleep(MOMENT);
}

/// Open the page and set the address of the service.
fn set_speech(world: &World, screen: &Screen, url: &str) {
    screen.click(CLOCK);
    sleep(MOMENT);
    screen.click(ACCOUNTS);
    sleep(MOMENT);
    screen.click(DICTATION);
    sleep(MOMENT);
    screen.click(SPEECH_URL);
    screen.key("ctrl+a");
    screen.write(url);
    scroll_down(screen);
    screen.save("clock-dictation-end");
    screen.click(SAVE_SPEECH);
    saved(world, "voice.json", url, true);
}

/// Wait until a file of the user has a text, or does not have it.
fn saved(world: &World, name: &str, text: &str, is_there: bool) {
    let file = world.folders().app().join(name);
    until(&format!("{name}: {text}"), || {
        let data = fs::read_to_string(&file).unwrap_or_default();
        (data.contains(text) == is_there).then_some(())
    });
}

#[test]
fn all_pages_of_the_clock_work() {
    let (world, screen, mut app) = office(&[]);
    install_recorder(&world);
    screen.click(CLOCK);
    sleep(MOMENT);
    screen.click(ACCOUNTS);
    sleep(QUIET);
    let (place, size) = CODEX;
    let signed_in = screen.area(place, size);
    screen.save("clock-accounts");
    world.set(Harness::Codex, "account", "out");
    screen.click(REFRESH);
    until("Codex is signed out", || {
        (screen.area(place, size) != signed_in).then_some(())
    });
    sleep(MOMENT);
    screen.save("clock-accounts-out");

    let url = speech_service();
    leave(&screen);
    set_speech(&world, &screen, &url);
    sleep(QUIET);
    screen.save("clock-dictation");

    screen.click(MODELS);
    sleep(MOMENT);
    screen.click(FIRST_REMOVE);
    saved(&world, "models.json", "gpt-6.2-sol", false);
    sleep(MOMENT);
    screen.save("clock-models");
    scroll_down(&screen);
    screen.save("clock-models-end");
    screen.click(MODEL_ID);
    screen.write("my-model");
    screen.click(ADD_MODEL);
    saved(&world, "models.json", "my-model", true);
    sleep(MOMENT);
    screen.save("clock-model-added");
    screen.click(OFFICE_TAB);
    sleep(MOMENT);
    screen.save("clock-office");
    end(&world, &mut app);
}

#[test]
fn speech_becomes_a_message() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    install_recorder(&world);
    set_speech(&world, &screen, &speech_service());
    leave(&screen);
    screen.key("1");
    screen.wait_window();
    screen.click(COMPOSER);
    screen.write("Say ");
    let draft = || screen.area((218, 376), (250, 28));
    let before = draft();
    screen.click(MIC);
    sleep(MOMENT);
    screen.save("speech-recording");
    // The cursor blinks, so the text must stay for some time.
    until("the words are in the message", || {
        let one = draft() != before;
        sleep(MOMENT);
        sleep(MOMENT);
        (one && draft() != before).then_some(())
    });
    sleep(QUIET);
    screen.click(MIC);
    until("the recorder ends", || {
        let left = children(&world);
        (!left.iter().any(|line| line.contains("pw-record"))).then_some(())
    });
    sleep(MOMENT);
    screen.save("speech-text");
    screen.click(COMPOSER);
    screen.key("Return");
    wait_transcript(&world, &world.project(), &format!("Echo: Say {SPEECH}"));
    end(&world, &mut app);
}

#[test]
fn the_window_can_have_other_sizes() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    screen.xdo(&["windowmove", "--sync", &screen.window, "0", "0"]);
    for (width, height) in [(1280, 800), (640, 360), (960, 512)] {
        let (columns, rows) = (width.to_string(), height.to_string());
        screen.xdo(&["windowsize", "--sync", &screen.window, &columns, &rows]);
        until("the picture has the new size", || {
            let picture = screen.picture();
            // X fills new parts with black. The app has this color nowhere.
            let last = picture.last() != Some(&[0; 3]);
            (picture.len() == width * height && last).then_some(())
        });
        sleep(MOMENT);
        screen.save(&format!("size-{width}"));
        let text = format!("Width {width}");
        screen.key("1");
        sleep(MOMENT);
        screen.write(&text);
        screen.save(&format!("size-{width}-computer"));
        screen.key("Return");
        wait_transcript(&world, &world.project(), &format!("Echo: {text}"));
        screen.key("Escape");
    }
    end(&world, &mut app);
}

#[test]
fn text_goes_through_the_clipboard() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    let clipboard = |arguments: &[&str]| {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard"]).args(arguments);
        command.env("DISPLAY", &screen.display);
        command
    };
    let mut source = clipboard(&["-in"]);
    let mut source = source.stdin(Stdio::piped()).spawn().unwrap();
    let text = "Gr\u{fc}\u{df}e from outside";
    let mut input = source.stdin.take().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    drop(input);
    assert!(source.wait().unwrap().success());

    screen.key("1");
    screen.wait_window();
    screen.click(COMPOSER);
    screen.key("ctrl+v");
    screen.write(" and inside");
    screen.key("ctrl+a");
    screen.key("ctrl+c");
    sleep(MOMENT);
    let copied = clipboard(&["-out"]).output().unwrap().stdout;
    assert_eq!(
        String::from_utf8(copied).unwrap(),
        format!("{text} and inside")
    );
    screen.key("Return");
    let echo = format!("Echo: {text} and inside");
    wait_transcript(&world, &world.project(), &echo);
    end(&world, &mut app);
}
