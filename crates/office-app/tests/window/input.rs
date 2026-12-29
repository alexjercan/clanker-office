//! Fast input: no click, step or key is lost, and the picture follows at once.

use crate::screen::*;
use crate::world::*;
use office_core::floor::draft_file;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::settings::SOUNDS_FILE;
use std::fs;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The first character of the message box.
const TEXT: (u32, u32) = (144, 440);
const CELL: u32 = 6;
/// The first row of a high message box.
const TOP_ROW: u32 = 355;
/// A click without a time between down and up. The `click` of xdotool waits at its end.
const SHORT_CLICK: &str = "mousedown 1\nmouseup 1";
const SOUNDS: (u32, u32) = (480, 375);
/// More than the queues of Raylib hold for one look at the input.
const PANGRAM: &str = "the.quick.brown.fox.jumps.over.the.lazy.dog.0123456789.";
const LINES: usize = 40;
const WHEEL_STEPS: usize = 10;
/// The visible lines before and after the wheel, if each step has its effect.
const LINE_AFTER_WHEEL: &str = "26";

fn computer(screen: &Screen) {
    screen.key("1");
    screen.wait_window();
    screen.click(COMPOSER);
}

/// Send the message box. Returns the message that the agent got.
fn message(world: &World, screen: &Screen) -> String {
    let count = |text: &str| text.matches(r#""type":"user""#).count();
    let before = count(&transcript(world, &world.project()));
    screen.key("Return");
    until("the message is in the transcript", || {
        let text = transcript(world, &world.project());
        let line = text.lines().filter(|line| count(line) > 0).nth(before)?;
        let record: serde_json::Value = serde_json::from_str(line).ok()?;
        Some(record["text"].as_str().unwrap().to_owned())
    })
}

/// Each click puts the caret between two dots, the pointer moves on at once, and a letter shows the place.
#[test]
fn each_short_click_works_at_its_place_and_in_order() {
    const MARKS: u32 = 30;
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    computer(&screen);
    screen.send(&[format!("type --delay 0 {}", ".".repeat(2 * MARKS as usize))]);
    let click = |mark: u32| {
        [
            screen.moves_to((TEXT.0 + CELL * (2 * mark + 1), TEXT.1)),
            SHORT_CLICK.to_owned(),
            screen.moves_to(FLOOR),
            "key --delay 0 x".to_owned(),
        ]
    };
    // From the right to the left, so that a letter does not move the next places.
    let clicks: Vec<String> = (0..MARKS).rev().flat_map(click).collect();
    screen.send(&clicks);
    assert_eq!(message(&world, &screen), ".x.".repeat(MARKS as usize));
    end(&world, &mut app);
}

#[test]
fn each_click_of_a_burst_counts() {
    let (world, screen, mut app) = office(&[]);
    let sounds = || fs::read_to_string(world.folders().app().join(SOUNDS_FILE)).unwrap();
    let mut is_on = false;
    screen.click(CLOCK);
    screen.wait_window();
    for clicks in [7, 10, 11, 1] {
        screen.send(&[
            screen.moves_to(SOUNDS),
            format!("click --repeat {clicks} --delay 0 1"),
        ]);
        is_on ^= clicks % 2 == 1;
        // The saver needs a moment. Without a change there is nothing to wait for.
        sleep(QUIET);
        assert_eq!(
            sounds().trim(),
            if is_on { "on" } else { "off" },
            "{clicks}"
        );
    }
    end(&world, &mut app);
}

#[test]
fn each_step_of_the_wheel_counts() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    computer(&screen);
    // GLFW takes a key only one time in each millisecond, so the Return needs its normal pause.
    let line = |line| {
        [
            format!("type --delay 0 {line:02}"),
            "key shift+Return".into(),
        ]
    };
    let lines: Vec<String> = (0..LINES).flat_map(line).collect();
    screen.send(&lines);
    sleep(MOMENT);
    screen.send(&[
        screen.moves_to(COMPOSER),
        format!("click --repeat {WHEEL_STEPS} --delay 0 4"),
        screen.moves_to((TEXT.0, TOP_ROW)),
        SHORT_CLICK.into(),
        "key --delay 0 x".into(),
    ]);
    let text = message(&world, &screen);
    let (_, rest) = text.split_once('x').unwrap();
    assert!(rest.starts_with(LINE_AFTER_WHEEL), "{text}");
    end(&world, &mut app);
}

#[test]
fn fast_text_arrives_complete_and_before_the_next_key() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    computer(&screen);
    let text = PANGRAM.repeat(8);
    screen.send(&[
        format!("type --delay 0 {text}"),
        "key --delay 0 Return".into(),
        "type --delay 0 next".into(),
    ]);
    screen.key("Return");
    wait_transcript(&world, &world.project(), "Echo: next");
    let transcript = transcript(&world, &world.project());
    let places = [&text, "next"].map(|text| transcript.find(&format!(r#""text":"{text}""#)));
    assert!(places[0].is_some() && places[0] < places[1], "{transcript}");
    end(&world, &mut app);
}

/// The time from a move of the pointer to the picture with its hover frame. If other programs need the
/// processors, all pictures are late by about the same time. A room that waits for its next slow picture is
/// late by a different time after each move, with and without other programs.
#[test]
fn the_picture_follows_the_pointer_in_a_quiet_room() {
    const SAMPLES: usize = 40;
    const LATE: Duration = Duration::from_secs(5);
    /// The fastest tenth. A quiet computer needs 8 ms, and a busy one 26 ms.
    const LIMIT: Duration = Duration::from_millis(40);
    /// From the fastest tenth to the slowest quarter: 10 ms, and 20 ms on a busy computer. The old pace of a
    /// quiet room gave 48 ms and more.
    const SPREAD: Duration = Duration::from_millis(30);
    const TRIES: usize = 3;
    let (world, screen, mut app) = office(&[]);
    let mut tool = screen.tool();
    let mut measure = || {
        let mut times: Vec<Duration> = (0..SAMPLES)
            .map(|at| {
                // Never in step with the frames.
                sleep(MOMENT / 2 + Duration::from_millis(at as u64 * 13 % 80));
                let place = if at % 2 == 0 { DESK_3 } else { FLOOR };
                let (before, start) = (screen.pixels(), Instant::now());
                tool.send(&[screen.moves_to(place)]);
                while screen.pixels() == before {
                    assert!(start.elapsed() < LATE, "no hover frame");
                }
                start.elapsed()
            })
            .collect();
        times.sort();
        let fastest = times[SAMPLES / 10];
        (fastest, times[SAMPLES * 3 / 4] - fastest)
    };
    let mut found = Vec::new();
    let is_fast = (0..TRIES).any(|_| {
        let (fastest, spread) = measure();
        found.push((fastest, spread));
        fastest <= LIMIT && spread <= SPREAD
    });
    println!("move to picture, the fastest and the spread: {found:?}");
    assert!(is_fast, "{found:?}");
    tool.end();
    end(&world, &mut app);
}

fn signal(process: &Running, signal: &str) {
    let done = Command::new("kill")
        .args([signal, &process.0.id().to_string()])
        .status();
    assert!(done.unwrap().success());
}

/// The app used all input before this text. Then the clipboard can change.
fn wait_draft(world: &World, text: &str) {
    let file = world
        .state(&world.project())
        .join(draft_file(AgentId::new(1).unwrap()));
    until("the draft is saved", || {
        (fs::read_to_string(&file).ok()? == text).then_some(())
    });
}

/// Escape closes the directory each time. Without it, Escape closes the computer, and the message is lost.
#[test]
fn control_space_and_s_open_the_directory_and_type_nothing() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    computer(&screen);
    screen.write("a");
    screen.key("ctrl+space");
    screen.key("s");
    sleep(MOMENT);
    screen.save("shortcut-directory");
    screen.key("Escape");
    screen.write("b");
    let press = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    // Ctrl stays down, and then all keys are down together.
    for keys in [
        ["keydown ctrl", "key space", "key s", "keyup ctrl"].as_slice(),
        &[
            "keydown ctrl",
            "keydown space",
            "keydown s",
            "keyup s",
            "keyup space",
            "keyup ctrl",
        ],
    ] {
        screen.send(&press(keys));
        screen.key("Escape");
        screen.write("c");
    }
    assert_eq!(message(&world, &screen), "abcc");
    end(&world, &mut app);
}

/// Nobody has text, or its owner does not answer. The user sees a notice, and the app goes on.
#[test]
fn a_clipboard_without_text_does_not_stop_the_app() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    computer(&screen);
    screen.key("ctrl+v");
    screen.write("a");
    wait_draft(&world, "a");
    sleep(MOMENT);
    screen.save("clipboard-empty");
    let picture = clipboard(&screen, &["-target", "image/png"], b"text");
    sleep(MOMENT);
    screen.key("ctrl+v");
    screen.write("b");
    wait_draft(&world, "ab");
    drop(picture);
    let hangs = clipboard(&screen, &[], b"text");
    until("the clipboard has the text", || {
        let text = screen.run("xclip", &["-selection", "clipboard", "-out"])?;
        (text == b"text").then_some(())
    });
    signal(&hangs, "-STOP");
    screen.key("ctrl+v");
    screen.write("c");
    assert_eq!(message(&world, &screen), "abc");
    signal(&hangs, "-CONT");
    screen.key("ctrl+v");
    assert_eq!(message(&world, &screen), "text");
    drop(hangs);
    end(&world, &mut app);
}

/// The agents, the notices and the end of the app work also if the user does not see the window.
#[test]
fn a_minimized_window_continues() {
    let (world, screen, mut app) = office(&[form("Ada", Harness::Claude, None)]);
    let manager = Command::new("openbox")
        .args(["--sm-disable"])
        .env("DISPLAY", &screen.display)
        // The test must not take it for a child of the app.
        .env("HOME", "/nonexistent")
        .stderr(Stdio::null())
        .spawn();
    let _manager = Running(manager.unwrap());
    let is_visible = || {
        let found = screen.run("xdotool", &["search", "--onlyvisible", "--name", TITLE]);
        found.is_some_and(|found| !found.is_empty())
    };
    let minimize = || {
        until("the window is minimized", || {
            screen.xdo(&["windowminimize", &screen.window]);
            sleep(MOMENT);
            (!is_visible()).then_some(())
        });
    };
    sleep(QUIET);
    minimize();
    // The window manager needs a moment to show it, and a part can be outside of the screen. It can also
    // have one more request to minimize the window.
    until("the window is back", || {
        screen.xdo(&["windowmap", &screen.window]);
        screen.xdo(&["windowmove", &screen.window, "20", "40"]);
        let picture = ["-window", &screen.window, "-depth", "8", "rgb:-"];
        let picture = screen.run("import", &picture)?;
        (picture.len() == 3 * WIDTH * HEIGHT).then_some(())
    });
    screen.wait_room();
    minimize();
    end(&world, &mut app);
}
