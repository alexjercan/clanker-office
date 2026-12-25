//! The window and its frames.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use office_core::resources::Resources;
use office_sim::map::{HEIGHT, View, WIDTH};
use raylib::prelude::KeyboardKey;
use raylib::prelude::{
    Color as RaylibColor, MouseButton, RaylibDraw, RaylibHandle, RaylibThread, TraceLogLevel,
    set_trace_log,
};

use crate::app::App;
use crate::desktop::Desktop;
use crate::input::{Key, Modifiers, Poll};
use crate::render::{RenderError, Renderer};
use crate::sound::Sounds;
use crate::ui::canvas::{Canvas, Point};
use crate::ui::clock::Clock;
use crate::ui::{Screen, text_size};

const TITLE: &str = "Office";
const MIN_WIDTH: i32 = 640;
const MIN_HEIGHT: i32 = 360;
const FRAME: Duration = Duration::from_micros(16_667);
/// The pace if nothing moves. The simulation cuts a longer step.
const IDLE_FRAME: Duration = Duration::from_millis(80);
/// Raylib keeps only 16 keys between two polls.
const POLL: Duration = Duration::from_millis(5);
/// Draw the same picture again, because Raylib does not tell when the window lost it.
const REFRESH: Duration = Duration::from_secs(1);
const ERROR_TEXT_SIZE: i32 = 20;
const ERROR_COLOR: RaylibColor = RaylibColor::new(0xff, 0xdd, 0x33, 0xff);
const BACKGROUND: RaylibColor = RaylibColor::new(0x18, 0x18, 0x18, 0xff);

pub fn open() -> (RaylibHandle, RaylibThread) {
    let (mut window, thread) = raylib::init()
        .size(WIDTH, HEIGHT)
        .title(TITLE)
        .resizable()
        // The warnings tell why there is no window.
        .log_level(TraceLogLevel::LOG_WARNING)
        .build();
    // The app shows its own errors. The font gives a warning for each large glyph.
    set_trace_log(TraceLogLevel::LOG_ERROR);
    window.set_window_min_size(MIN_WIDTH, MIN_HEIGHT);
    window.set_exit_key(None);
    // The loop below sleeps by itself.
    window.set_target_fps(0);
    (window, thread)
}

/// Read what the window got at its last poll.
pub fn poll(window: &mut RaylibHandle) -> Poll {
    let down = |keys: [KeyboardKey; 2]| keys.into_iter().any(|key| window.is_key_down(key));
    let modifiers = Modifiers {
        shift: down([Key::KEY_LEFT_SHIFT, Key::KEY_RIGHT_SHIFT]),
        control: down([Key::KEY_LEFT_CONTROL, Key::KEY_RIGHT_CONTROL]),
        alt: down([Key::KEY_LEFT_ALT, Key::KEY_RIGHT_ALT]),
        logo: down([Key::KEY_LEFT_SUPER, Key::KEY_RIGHT_SUPER]),
    };
    let mouse = window.get_mouse_position();
    let mut poll = Poll {
        click: window.is_mouse_button_pressed(MouseButton::MOUSE_BUTTON_LEFT),
        button_down: window.is_mouse_button_down(MouseButton::MOUSE_BUTTON_LEFT),
        mouse: Point::new(mouse.x, mouse.y),
        wheel: window.get_mouse_wheel_move(),
        modifiers,
        ..Poll::default()
    };
    while let Some(key) = window.get_key_pressed() {
        poll.keys.push(key);
    }
    while let Some(c) = window.get_char_pressed() {
        poll.text.push(c);
    }
    for key in REPEATS {
        if window.is_key_pressed_repeat(key) {
            poll.repeats.push(key);
        }
    }
    poll
}

/// The keys that do something again while the user holds them. Letters repeat as text.
const REPEATS: [Key; 10] = [
    Key::KEY_UP,
    Key::KEY_DOWN,
    Key::KEY_LEFT,
    Key::KEY_RIGHT,
    Key::KEY_HOME,
    Key::KEY_END,
    Key::KEY_PAGE_UP,
    Key::KEY_PAGE_DOWN,
    Key::KEY_BACKSPACE,
    Key::KEY_DELETE,
];

/// Wait for the time of the next frame. News from the user ends the wait.
fn wait(window: &mut RaylibHandle, app: &mut App, since: Instant, idle: bool) {
    let mut pace = FRAME;
    loop {
        if idle && !app.ui.input.has_news() {
            pace = IDLE_FRAME;
        }
        let passed = since.elapsed();
        let left = if app.ui.input.has_news() { FRAME } else { pace }.saturating_sub(passed);
        if left.is_zero() || window.window_should_close() {
            return;
        }
        std::thread::sleep(left.min(POLL));
        window.poll_input_events();
        let news = poll(window);
        app.ui.input.add(news);
    }
}

/// Run until the user closes the window or `stops` is true.
pub fn run(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    resources: &Resources,
    app: &mut App,
    stops: impl Fn() -> bool,
) -> Result<(), RenderError> {
    let mut renderer = Renderer::load(window, thread, resources)?;
    let mut sounds = Sounds::new(resources);
    let desktop = Desktop::default();
    let start = Instant::now();
    let mut last = start;
    let mut title = String::new();
    let mut shown = (Canvas::default(), 0, 0);
    let mut shown_at: Option<Instant> = None;
    while !window.window_should_close() && !stops() {
        let now = Instant::now();
        let (width, height) = (window.get_screen_width(), window.get_screen_height());
        let scale = View::fit(width, height).scale;
        let cell = renderer.use_font(window, thread, text_size(scale))?;
        let screen = Screen {
            width,
            height,
            scale,
            cell,
        };
        let clock = Clock {
            elapsed: (now - start).as_secs_f64(),
            delta: (now - last).as_secs_f32(),
            now: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_secs() as i64),
            zone: TimeZone::system(),
            ..Clock::default()
        };
        last = now;
        app.ui.input.begin_frame();
        app.ui.clipboard = None;
        if app.ui.input.wants_paste() {
            match window.get_clipboard_text() {
                Ok(text) => app.ui.clipboard = Some(text),
                Err(error) => app.notice(format!("Could not paste: {error}")),
            }
        }
        let cues = app.frame(&screen, clock);
        if let Some(problem) = sounds.play(window, &cues) {
            app.notice(problem);
        }
        if let Some(text) = app.ui.copied.take()
            && let Err(error) = window.set_clipboard_text(&text)
        {
            app.notice(format!("Could not copy: {error}"));
        }
        if let Some(path) = app.ui.opened.take() {
            desktop.open(&path);
        }
        for problem in desktop.problems() {
            app.notice(problem);
        }
        let new_title = app.title();
        if new_title != title {
            window.set_window_title(thread, &new_title);
            title = new_title;
        }
        let (new_files, errors) = renderer.take_files(window, thread);
        for error in errors {
            app.notice(error);
        }
        let is_same = shown.0 == app.ui.canvas
            && (shown.1, shown.2) == (width, height)
            && !new_files
            && shown_at.is_some_and(|at| at.elapsed() < REFRESH);
        if !is_same {
            renderer.prepare(window, thread, &app.ui.canvas);
            let mut target = window.begin_drawing(thread);
            target.clear_background(BACKGROUND);
            renderer.draw(&mut target, &app.ui.canvas);
            drop(target);
            window.swap_screen_buffer();
            shown = (app.ui.canvas.clone(), width, height);
            shown_at = Some(now);
        }
        window.poll_input_events();
        let news = poll(window);
        app.ui.input.add(news);
        let idle = !app.is_moving();
        wait(window, app, now, idle);
    }
    Ok(())
}

/// Show an error that makes the room impossible, until the user closes the window.
pub fn show_error(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    text: &str,
    stops: impl Fn() -> bool,
) {
    while !window.window_should_close() && !stops() {
        let mut target = window.begin_drawing(thread);
        target.clear_background(BACKGROUND);
        target.draw_text(
            text,
            ERROR_TEXT_SIZE,
            ERROR_TEXT_SIZE,
            ERROR_TEXT_SIZE,
            ERROR_COLOR,
        );
        drop(target);
        window.swap_screen_buffer();
        window.poll_input_events();
        std::thread::sleep(IDLE_FRAME);
    }
}
