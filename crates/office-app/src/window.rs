//! The window and its frames.

use std::fmt::Display;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use office_core::resources::Resources;
use office_sim::map::{HEIGHT, View, WIDTH};
use raylib::prelude::KeyboardKey;
use raylib::prelude::{
    Color as RaylibColor, MouseButton, RaylibDraw, RaylibHandle, RaylibRenderTexture2D,
    RaylibTexture2D, RaylibTextureModeExt, RaylibThread, TraceLogLevel, set_trace_log,
};

use crate::app::App;
use crate::desktop::Desktop;
use crate::input::{Input, Key, Modifiers, Poll};
use crate::preview::Pasted;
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
/// The time between two looks at the input.
const POLL: Duration = Duration::from_millis(5);
/// Draw the same picture again, because Raylib does not tell when the window lost it.
const REFRESH: Duration = Duration::from_secs(1);
const NO_TEXT: &str = "The clipboard has no text.";
const NO_CONTENT: &str = "The clipboard has no text and no image.";
const THREAD_STOPPED: &str = "the thread stopped";
const ERROR_TEXT_SIZE: i32 = 20;
const ERROR_COLOR: RaylibColor = RaylibColor::new(0xff, 0xdd, 0x33, 0xff);
const BACKGROUND: RaylibColor = RaylibColor::new(0x18, 0x18, 0x18, 0xff);

pub fn open() -> (RaylibHandle, RaylibThread) {
    let (mut window, thread) = raylib::init()
        .size(WIDTH, HEIGHT)
        .title(TITLE)
        .resizable()
        // Raylib waits for the user while the window is minimized. Then nothing else works.
        .always_run()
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
        release: window.is_mouse_button_released(MouseButton::MOUSE_BUTTON_LEFT),
        button_down: window.is_mouse_button_down(MouseButton::MOUSE_BUTTON_LEFT),
        back: BACK
            .into_iter()
            .any(|button| window.is_mouse_button_pressed(button)),
        mouse: Point::new(mouse.x, mouse.y),
        wheel: window.get_mouse_wheel_move(),
        modifiers,
        control_gives_space: cfg!(windows),
        ..Poll::default()
    };
    if window.is_file_dropped() {
        let files = window.load_dropped_files();
        poll.files = files.paths().iter().map(PathBuf::from).collect();
    }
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

/// The system decides which of them is the back button of the mouse.
const BACK: [MouseButton; 2] = [
    MouseButton::MOUSE_BUTTON_SIDE,
    MouseButton::MOUSE_BUTTON_BACK,
];

const BUTTONS: [MouseButton; 7] = [
    MouseButton::MOUSE_BUTTON_LEFT,
    MouseButton::MOUSE_BUTTON_RIGHT,
    MouseButton::MOUSE_BUTTON_MIDDLE,
    MouseButton::MOUSE_BUTTON_SIDE,
    MouseButton::MOUSE_BUTTON_EXTRA,
    MouseButton::MOUSE_BUTTON_FORWARD,
    MouseButton::MOUSE_BUTTON_BACK,
];

/// Read all events that the window has. Returns true if the user closes the window.
fn read_input(window: &mut RaylibHandle, input: &mut Input) -> bool {
    loop {
        window.poll_input_events();
        let news = poll(window);
        // Our Raylib shows one change of a button or one key in each poll. The rest waits.
        let changed = |button| {
            window.is_mouse_button_pressed(button) || window.is_mouse_button_released(button)
        };
        let has_more = !news.keys.is_empty()
            || !news.text.is_empty()
            || !news.repeats.is_empty()
            || BUTTONS.into_iter().any(changed);
        input.add(news);
        // The next poll forgets this.
        if window.window_should_close() {
            return true;
        }
        if !has_more {
            return false;
        }
    }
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

/// Read the input until the time of the next frame. A click, a key or the wheel ends the wait at once.
/// Returns true if the user closes the window.
fn wait(window: &mut RaylibHandle, input: &mut Input, since: Instant, is_idle: bool) -> bool {
    loop {
        if read_input(window, input) {
            return true;
        }
        if input.has_news() {
            return false;
        }
        // A fast mouse moves more often than the pictures change.
        let pace = if is_idle && !input.has_moved() {
            IDLE_FRAME
        } else {
            FRAME
        };
        let left = pace.saturating_sub(since.elapsed());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(POLL));
    }
}

/// The connection of the app to the sound, the clipboard and the other programs.
struct Outside {
    sounds: Sounds,
    desktop: Desktop,
    /// Another thread reads an image from the clipboard.
    pasting: Option<Receiver<Result<Pasted, String>>>,
    /// Another thread makes the file of a picture of the window.
    shooting: Option<Receiver<Result<Pasted, String>>>,
}

fn paste_error(error: impl Display) -> String {
    format!("Could not paste: {error}")
}

/// Raylib waits for the owner of the clipboard in the thread of the window. An image can be large, and the
/// owner can be slow, so this is the work of another thread.
fn read_image() -> Receiver<Result<Pasted, String>> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let image = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_image());
        let image = match image {
            Ok(image) => {
                let (width, height) = (image.width as u32, image.height as u32);
                Pasted::new(width, height, image.bytes.into_owned()).map_err(paste_error)
            }
            Err(arboard::Error::ContentNotAvailable) => Err(NO_CONTENT.to_owned()),
            Err(error) => Err(paste_error(error)),
        };
        // The window can be closed already.
        let _ = sender.send(image);
    });
    receiver
}

/// What the window shows.
#[derive(Default)]
pub struct Shown {
    pub canvas: Canvas,
    pub width: i32,
    pub height: i32,
}

fn shot_error(error: impl Display) -> String {
    format!("Could not make the screenshot: {error}")
}

/// The pixels of a picture. The rows of a render texture start at the bottom.
fn pixels(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    renderer: &Renderer,
    shown: &Shown,
) -> Result<Vec<RaylibColor>, String> {
    let (width, height) = (shown.width as u32, shown.height as u32);
    let mut texture = window
        .load_render_texture(thread, width, height)
        .map_err(shot_error)?;
    let mut target = window.begin_texture_mode(thread, &mut texture);
    target.clear_background(BACKGROUND);
    renderer.draw(&mut target, &shown.canvas);
    drop(target);
    let image = texture.texture().load_image().map_err(shot_error)?;
    Ok(image.get_image_data().to_vec())
}

/// Draw the last picture of the window again, because its pixels on the screen can be lost or covered. The
/// renderer must have all parts of it. Another thread makes the file.
pub fn shoot(
    window: &mut RaylibHandle,
    thread: &RaylibThread,
    renderer: &Renderer,
    shown: &Shown,
) -> Receiver<Result<Pasted, String>> {
    let (sender, receiver) = channel();
    let (width, height) = (shown.width as u32, shown.height as u32);
    let pixels = pixels(window, thread, renderer, shown);
    std::thread::spawn(move || {
        let shot = pixels.and_then(|pixels| {
            let rows = pixels.chunks_exact(width as usize).rev().flatten();
            // The window is not transparent, but the texture keeps the alpha of its last commands.
            let rgba = rows.flat_map(|pixel| [pixel.r, pixel.g, pixel.b, u8::MAX]);
            Pasted::new(width, height, rgba.collect()).map_err(shot_error)
        });
        // The window can be closed already.
        let _ = sender.send(shot);
    });
    receiver
}

impl Outside {
    fn take_shot(&mut self) -> Option<Result<Pasted, String>> {
        let shot = match self.shooting.as_ref()?.try_recv() {
            Ok(shot) => shot,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(shot_error(THREAD_STOPPED)),
        };
        self.shooting = None;
        Some(shot)
    }

    fn take_image(&mut self, app: &mut App) -> Option<Pasted> {
        let image = match self.pasting.as_ref()?.try_recv() {
            Ok(image) => image,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(paste_error(THREAD_STOPPED)),
        };
        self.pasting = None;
        image.map_err(|error| app.notice(error)).ok()
    }

    /// Give the next events to the app, and do what it wants.
    fn frame(&mut self, window: &mut RaylibHandle, app: &mut App, screen: &Screen, clock: Clock) {
        app.ui.input.begin_frame();
        app.ui.clipboard = None;
        if app.ui.input.wants_paste() && !app.ui.input.keys_are_commands {
            match window.get_clipboard_text() {
                Ok(text) if !text.is_empty() => app.ui.clipboard = Some(text),
                Ok(_) | Err(_) if app.ui.takes_images => {
                    self.pasting.get_or_insert_with(read_image);
                }
                Ok(_) => app.notice(NO_TEXT.to_owned()),
                Err(error) => app.notice(paste_error(error)),
            }
        }
        app.ui.pasted = self.take_image(app);
        app.ui.shot = self.take_shot();
        app.ui.heard = self.sounds.heard();
        let cues = app.frame(screen, clock);
        let track = app.ui.listens.as_ref();
        if let Some(problem) = self.sounds.play(window, &cues, track) {
            app.notice(problem);
        }
        if let Some(text) = app.ui.copied.take()
            && let Err(error) = window.set_clipboard_text(&text)
        {
            app.notice(format!("Could not copy: {error}"));
        }
        if let Some(path) = app.ui.opened.take() {
            self.desktop.open(&path);
        }
        if let Some(address) = app.ui.browsed.take() {
            self.desktop.browse(&address);
        }
        for problem in self.desktop.problems() {
            app.notice(problem);
        }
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
    let mut outside = Outside {
        sounds: Sounds::new(resources),
        desktop: Desktop::default(),
        pasting: None,
        shooting: None,
    };
    let start = Instant::now();
    let mut last = start;
    let mut title = String::new();
    let mut shown = Shown::default();
    let mut shown_at: Option<Instant> = None;
    let mut closes = window.window_should_close();
    while !closes && !stops() {
        let since = Instant::now();
        let (width, height) = (window.get_screen_width(), window.get_screen_height());
        let scale = View::fit(width, height).scale;
        let cell = renderer.use_font(window, thread, text_size(scale))?;
        let screen = Screen {
            width,
            height,
            scale,
            cell,
        };
        // Each event has its own frame, but the user needs only the last picture.
        loop {
            let now = Instant::now();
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
            outside.frame(window, app, &screen, clock);
            if app.ui.wants_shot {
                outside.shooting = Some(shoot(window, thread, &renderer, &shown));
            }
            if !app.ui.input.is_waiting() || since.elapsed() >= FRAME {
                break;
            }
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
        let is_same = shown.canvas == app.ui.canvas
            && (shown.width, shown.height) == (width, height)
            && !new_files
            && shown_at.is_some_and(|at| at.elapsed() < REFRESH);
        if window.is_window_minimized() {
            // Draw at once when the user can see the window again.
            shown_at = None;
        } else if !is_same {
            renderer.prepare(window, thread, &app.ui.canvas);
            let mut target = window.begin_drawing(thread);
            target.clear_background(BACKGROUND);
            renderer.draw(&mut target, &app.ui.canvas);
            drop(target);
            window.swap_screen_buffer();
            shown = Shown {
                canvas: app.ui.canvas.clone(),
                width,
                height,
            };
            shown_at = Some(since);
        }
        let is_idle = !app.is_moving();
        closes = wait(window, &mut app.ui.input, since, is_idle);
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
