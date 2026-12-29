//! The input of the user, in its order. All events share one queue. A frame gets a run of text, or one
//! command key, or one change of the left button. So a burst is spread over the next frames, and
//! Ctrl+A, x or a click on Send after some text have the same result as in fast frames.

use std::collections::VecDeque;
use std::path::PathBuf;

pub use raylib::consts::KeyboardKey as Key;

use crate::ui::canvas::Point;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Modifiers {
    /// True if the key is a modifier.
    fn add(&mut self, key: Key) -> bool {
        match key {
            Key::KEY_LEFT_SHIFT | Key::KEY_RIGHT_SHIFT => self.shift = true,
            Key::KEY_LEFT_CONTROL | Key::KEY_RIGHT_CONTROL => self.control = true,
            Key::KEY_LEFT_ALT | Key::KEY_RIGHT_ALT => self.alt = true,
            Key::KEY_LEFT_SUPER | Key::KEY_RIGHT_SUPER => self.logo = true,
            _ => return false,
        }
        true
    }

    /// Ctrl for a shortcut. Ctrl+Alt can be AltGr, which types text.
    fn is_control(self) -> bool {
        self.control && !self.alt
    }

    /// AltGr can arrive as Ctrl+Alt, and it types text.
    fn is_shortcut(self) -> bool {
        self.control != self.alt || self.logo
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    Text(char),
    Click {
        at: Point,
        modifiers: Modifiers,
    },
    Release {
        at: Point,
    },
    /// The back button of the mouse.
    Back,
}

/// The keys of the numbers from 1, in the top row and on the keypad.
const NUMBER_KEYS: [[Key; 2]; 9] = [
    [Key::KEY_ONE, Key::KEY_KP_1],
    [Key::KEY_TWO, Key::KEY_KP_2],
    [Key::KEY_THREE, Key::KEY_KP_3],
    [Key::KEY_FOUR, Key::KEY_KP_4],
    [Key::KEY_FIVE, Key::KEY_KP_5],
    [Key::KEY_SIX, Key::KEY_KP_6],
    [Key::KEY_SEVEN, Key::KEY_KP_7],
    [Key::KEY_EIGHT, Key::KEY_KP_8],
    [Key::KEY_NINE, Key::KEY_KP_9],
];

const CONTROL_KEYS: [Key; 2] = [Key::KEY_LEFT_CONTROL, Key::KEY_RIGHT_CONTROL];

/// Keys that type text can share a frame. Any other key, such as Backspace or Ctrl+A, is a command.
fn types_text(key: Key, modifiers: Modifiers) -> bool {
    let code = key as u32;
    let keypad = (Key::KEY_KP_0 as u32..=Key::KEY_KP_EQUAL as u32).contains(&code)
        && key != Key::KEY_KP_ENTER;
    !modifiers.is_shortcut() && (code < Key::KEY_ESCAPE as u32 || keypad)
}

/// What the window reports after one poll. Raylib keeps the keys and the characters in two queues.
#[derive(Clone, Debug, Default)]
pub struct Poll {
    pub keys: Vec<Key>,
    pub text: Vec<char>,
    pub repeats: Vec<Key>,
    /// The left button went down at `mouse`.
    pub click: bool,
    /// The left button went up at `mouse`.
    pub release: bool,
    pub button_down: bool,
    /// The back button of the mouse went down.
    pub back: bool,
    pub mouse: Point,
    pub wheel: f32,
    /// Files that the user dropped on the window.
    pub files: Vec<PathBuf>,
    /// The modifiers that are down after the poll.
    pub modifiers: Modifiers,
    /// Ctrl+Space gives a space in `text`, as Windows does.
    pub control_gives_space: bool,
}

/// Take the character of a Ctrl+Space, and those of its repeats, from the text of its poll.
fn take_control_space(text: &mut Vec<char>, before: &[(Key, Modifiers)]) {
    let typed = |(key, modifiers): &&(Key, Modifiers)| types_text(*key, *modifiers);
    let from = before.iter().filter(typed).count();
    let found = text.iter().skip(from).position(|c| *c == ' ');
    if let Some(start) = found.map(|at| from + at) {
        let count = text[start..].iter().take_while(|c| **c == ' ').count();
        text.drain(start..start + count);
    }
}

/// No area contains it.
const NOWHERE: Point = Point {
    x: f32::NEG_INFINITY,
    y: f32::NEG_INFINITY,
};

/// See `Input::take_pointer`.
#[derive(Debug)]
pub struct HiddenPointer {
    mouse: Point,
    click: Option<Point>,
    release: Option<Point>,
    wheel: Wheel,
}

/// See `Input::hide_keys`.
#[derive(Debug)]
pub struct HiddenKeys {
    keys: Vec<Key>,
    text: VecDeque<char>,
    repeats: Vec<Key>,
    back: bool,
    files: Vec<PathBuf>,
}

/// See `Input::hide`.
#[derive(Debug)]
pub struct Hidden {
    mouse: Point,
    frame: Frame,
}

/// The movement of the wheel in one frame.
#[derive(Clone, Copy, Debug, Default)]
struct Wheel {
    distance: f32,
    steps: i32,
}

#[derive(Debug, Default)]
pub struct Input {
    queue: VecDeque<Event>,
    repeats: Vec<Key>,
    files: Vec<PathBuf>,
    wheel: f32,
    /// A touchpad can give parts of a step. This part waits until the step is complete.
    wheel_rest: f32,
    mouse: Point,
    has_moved: bool,
    /// The window got a place of the mouse. Before that, the place is not real.
    has_mouse: bool,
    /// The button after the last poll.
    button_down: bool,
    held: Modifiers,
    /// The user holds Ctrl, and used it with no key but Space.
    control_is_fresh: bool,
    /// What this frame gets.
    frame: Frame,
    presses: u32,
    /// No text field is open, so each key is a command.
    pub keys_are_commands: bool,
    /// The next key can complete a shortcut, so each key and each character has its own frame.
    pub keys_come_alone: bool,
}

#[derive(Debug, Default)]
struct Frame {
    keys: Vec<Key>,
    text: VecDeque<char>,
    repeats: Vec<Key>,
    click: Option<Point>,
    release: Option<Point>,
    back: bool,
    /// The button after the events of this frame. The button of a later event must not change a drag.
    button_down: bool,
    /// `None` without a press or text.
    modifiers: Option<Modifiers>,
    wheel: Wheel,
    files: Vec<PathBuf>,
    has_moved: bool,
}

impl Input {
    pub fn push(&mut self, event: Event) {
        self.queue.push_back(event);
    }

    /// Add the events of one poll. Each key that types text takes the next character. A character
    /// without a key is from a held key.
    pub fn add(&mut self, mut poll: Poll) {
        let mut modifiers = self.held;
        let mut events = Vec::new();
        // Ctrl can be up already, but it belongs to the Space of these events.
        let mut shortcuts = Vec::new();
        for key in poll.keys {
            if modifiers.add(key) {
                self.control_is_fresh |= CONTROL_KEYS.contains(&key);
                continue;
            }
            let is_down = self.control_is_fresh || poll.modifiers.control;
            if poll.control_gives_space
                && key == Key::KEY_SPACE
                && modifiers.is_control()
                && is_down
            {
                shortcuts.push(events.len());
            }
            self.control_is_fresh &= key == Key::KEY_SPACE;
            events.push((key, modifiers));
        }
        self.control_is_fresh &= poll.modifiers.control && !poll.click;
        for index in &shortcuts {
            take_control_space(&mut poll.text, &events[..*index]);
        }
        // Raylib does not tell when a modifier went up. Only a key after that gives a character.
        if !poll.modifiers.is_shortcut() {
            let after = events
                .iter_mut()
                .enumerate()
                .rev()
                .filter(|(index, _)| !shortcuts.contains(index))
                .map(|(_, event)| event)
                .filter(|(key, _)| types_text(*key, Modifiers::default()))
                .take(poll.text.len())
                .filter(|(_, modifiers)| modifiers.is_shortcut());
            after.for_each(|(_, modifiers)| *modifiers = poll.modifiers);
        }
        let typing = events
            .iter()
            .filter(|(key, modifiers)| types_text(*key, *modifiers))
            .count();
        let mut text = poll.text.into_iter();
        // The user holds Ctrl+Space.
        let repeats_shortcut = poll.control_gives_space && poll.modifiers.is_control();
        for _ in typing..text.len() {
            text.next()
                .filter(|c| !(repeats_shortcut && *c == ' '))
                .into_iter()
                .for_each(|c| self.push(Event::Text(c)));
        }
        for (key, modifiers) in events {
            self.push(Event::Key { key, modifiers });
            if types_text(key, modifiers)
                && let Some(c) = text.next()
            {
                self.push(Event::Text(c));
            }
        }
        if poll.click {
            self.push(Event::Click {
                at: poll.mouse,
                modifiers: poll.modifiers,
            });
        }
        if poll.release {
            self.push(Event::Release { at: poll.mouse });
        }
        if poll.back {
            self.push(Event::Back);
        }

        self.held = poll.modifiers;
        self.has_moved |= self.mouse != poll.mouse;
        self.has_mouse |= self.has_moved;
        self.mouse = poll.mouse;
        self.button_down = poll.button_down;
        self.wheel += poll.wheel;
        self.files.extend(poll.files);
        for key in poll.repeats {
            if !self.repeats.contains(&key) {
                self.repeats.push(key);
            }
        }
    }

    /// Take the events of the next frame.
    pub fn begin_frame(&mut self) {
        let has_moved = std::mem::take(&mut self.has_moved);
        let distance = std::mem::take(&mut self.wheel);
        // The other direction starts a new step.
        if distance * self.wheel_rest < 0.0 {
            self.wheel_rest = 0.0;
        }
        self.wheel_rest += distance;
        let steps = self.wheel_rest.trunc();
        self.wheel_rest -= steps;
        let mut frame = Frame {
            wheel: Wheel {
                distance,
                steps: steps as i32,
            },
            button_down: self.frame.button_down && self.frame.release.is_none(),
            files: std::mem::take(&mut self.files),
            has_moved,
            ..Frame::default()
        };
        while let Some(event) = self.queue.front().copied() {
            let first = frame.modifiers.is_none();
            let alone = match event {
                Event::Text(c) => {
                    if self.keys_come_alone && !first {
                        break;
                    }
                    frame.text.push_back(c);
                    frame.modifiers.get_or_insert_default();
                    self.keys_come_alone
                }
                Event::Key { key, modifiers } => {
                    let is_command = self.keys_are_commands || self.keys_come_alone;
                    let typing = !is_command && types_text(key, modifiers);
                    if if typing {
                        frame.keys.contains(&key)
                    } else {
                        !first
                    } {
                        break;
                    }
                    frame.keys.push(key);
                    frame.modifiers = Some(modifiers);
                    // The character of the key belongs to the same frame.
                    let types = types_text(key, modifiers);
                    let next = self.queue.get(1).copied();
                    if let (true, true, Some(Event::Text(c))) = (!typing, types, next) {
                        self.queue.pop_front();
                        frame.text.push_back(c);
                    }
                    !typing
                }
                Event::Click { at, modifiers } => {
                    if !first {
                        break;
                    }
                    frame.click = Some(at);
                    frame.button_down = true;
                    frame.modifiers = Some(modifiers);
                    self.presses += 1;
                    true
                }
                Event::Release { at } => {
                    if !first {
                        break;
                    }
                    frame.release = Some(at);
                    true
                }
                Event::Back => {
                    if !first {
                        break;
                    }
                    frame.back = true;
                    true
                }
            };
            self.queue.pop_front();
            if alone {
                break;
            }
        }
        // A repeat must not overtake the events that wait.
        let repeats = std::mem::take(&mut self.repeats);
        if self.queue.is_empty() {
            frame.repeats = repeats;
            frame.button_down = self.button_down;
        }
        // A drag goes to the place where the button went up. It ends in the next frame.
        frame.button_down |= frame.release.is_some();
        self.frame = frame;
    }

    /// Something waits for a later frame.
    pub fn is_waiting(&self) -> bool {
        !self.queue.is_empty() || self.frame.release.is_some()
    }

    /// Something for the next frame arrived, and the user expects an answer at once.
    pub fn has_news(&self) -> bool {
        self.is_waiting() || self.wheel != 0.0 || !self.repeats.is_empty() || !self.files.is_empty()
    }

    /// The pointer moved after the last frame.
    pub fn has_moved(&self) -> bool {
        self.has_moved
    }

    /// The pointer moved for this frame. This is about the real pointer, also if something in front hides it.
    pub fn is_move(&self) -> bool {
        self.frame.has_moved
    }

    pub const fn has_mouse(&self) -> bool {
        self.has_mouse
    }

    pub fn pressed(&self, key: Key) -> bool {
        self.frame.keys.contains(&key)
    }

    /// Pressed, or repeated while the user holds it.
    pub fn step(&self, key: Key) -> bool {
        self.pressed(key) || self.frame.repeats.contains(&key)
    }

    /// Like `step`, but the controls that come later do not see the key any more.
    pub fn take_key(&mut self, key: Key) -> bool {
        let is_pressed = self.step(key);
        self.frame.keys.retain(|other| *other != key);
        self.frame.repeats.retain(|other| *other != key);
        is_pressed
    }

    /// Like `take_key`, but for all keys and characters of this frame.
    pub fn take_keys(&mut self) {
        self.frame.keys.clear();
        self.frame.text.clear();
        self.frame.repeats.clear();
    }

    /// The frame has only the character of a held Space. If `keys_come_alone` is true, a new key has a
    /// frame of its own.
    pub fn is_held_space(&self) -> bool {
        self.frame.keys.is_empty() && self.frame.text.front() == Some(&' ')
    }

    /// The S key, or the letter on another keyboard layout. Ctrl+S gives no character.
    pub fn is_s(&self) -> bool {
        match self.frame.text.front() {
            Some(c) => c.eq_ignore_ascii_case(&'s'),
            None => self.pressed(Key::KEY_S),
        }
    }

    /// The user pressed a key or a button of the mouse in this frame, or typed text.
    pub fn has_press(&self) -> bool {
        self.frame.modifiers.is_some() || self.frame.back
    }

    /// The files of a drop. Only one window gets them.
    pub fn take_files(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.frame.files)
    }

    /// Return and Keypad Enter do the same thing everywhere.
    pub fn enter(&self) -> bool {
        self.pressed(Key::KEY_ENTER) || self.pressed(Key::KEY_KP_ENTER)
    }

    /// The number key from 1 to 9 of this frame, without a modifier.
    pub fn number(&self) -> Option<u8> {
        let pressed = |keys: &[Key; 2]| keys.iter().any(|key| self.pressed(*key));
        let index = NUMBER_KEYS.iter().position(pressed)?;
        (!self.has_modifier()).then_some(index as u8 + 1)
    }

    /// The modifiers belong to the input of this frame. Their keys can have changed when a slow frame
    /// reads it.
    fn modifiers(&self) -> Modifiers {
        self.frame.modifiers.unwrap_or(self.held)
    }

    pub fn shift(&self) -> bool {
        self.modifiers().shift
    }

    pub fn control(&self) -> bool {
        self.modifiers().is_control()
    }

    /// Alt for a shortcut. Ctrl+Alt can be AltGr.
    pub fn alt(&self) -> bool {
        let modifiers = self.modifiers();
        modifiers.alt && !modifiers.control
    }

    pub fn has_modifier(&self) -> bool {
        let modifiers = self.modifiers();
        modifiers.control || modifiers.alt || modifiers.logo
    }

    /// The next character of this frame.
    pub fn take_character(&mut self) -> Option<char> {
        self.frame.text.pop_front()
    }

    /// The back button of the mouse went down in this frame.
    pub fn back(&self) -> bool {
        self.frame.back
    }

    /// The left button went down in this frame.
    pub fn clicked(&self) -> bool {
        self.frame.click.is_some()
    }

    /// The left button went up in this frame.
    pub fn released(&self) -> bool {
        self.frame.release.is_some()
    }

    /// The position of the click or of the release of this frame, or the pointer.
    pub fn mouse(&self) -> Point {
        let changed = self.frame.click.or(self.frame.release);
        changed.unwrap_or(self.mouse)
    }

    pub fn pointer(&self) -> Point {
        self.mouse
    }

    /// The pointer is over something in front, so the windows behind it do not see it.
    pub fn take_pointer(&mut self) -> HiddenPointer {
        HiddenPointer {
            mouse: std::mem::replace(&mut self.mouse, NOWHERE),
            click: self.frame.click.take(),
            release: self.frame.release.take(),
            wheel: std::mem::take(&mut self.frame.wheel),
        }
    }

    pub fn give_pointer(&mut self, pointer: HiddenPointer) {
        self.mouse = pointer.mouse;
        self.frame.click = pointer.click;
        self.frame.release = pointer.release;
        self.frame.wheel = pointer.wheel;
    }

    /// Another window has the keyboard, the back button of the mouse, and the files of a drop.
    pub fn hide_keys(&mut self) -> HiddenKeys {
        let frame = &mut self.frame;
        HiddenKeys {
            keys: std::mem::take(&mut frame.keys),
            text: std::mem::take(&mut frame.text),
            repeats: std::mem::take(&mut frame.repeats),
            back: std::mem::take(&mut frame.back),
            files: std::mem::take(&mut frame.files),
        }
    }

    pub fn show_keys(&mut self, hidden: HiddenKeys) {
        let frame = &mut self.frame;
        frame.keys = hidden.keys;
        frame.text = hidden.text;
        frame.repeats = hidden.repeats;
        frame.back = hidden.back;
        frame.files = hidden.files;
    }

    /// A window in front gets all input of this frame. The windows behind it see none.
    pub fn hide(&mut self) -> Hidden {
        Hidden {
            mouse: std::mem::replace(&mut self.mouse, NOWHERE),
            frame: std::mem::take(&mut self.frame),
        }
    }

    pub fn show(&mut self, hidden: Hidden) {
        self.mouse = hidden.mouse;
        self.frame = hidden.frame;
    }

    pub fn button_down(&self) -> bool {
        self.frame.button_down
    }

    /// The number of clicks until this frame. A drag ends when it changes.
    pub fn presses(&self) -> u32 {
        self.presses
    }

    /// The movement of the wheel. A touchpad can give parts of a step.
    pub fn wheel(&self) -> f32 {
        self.frame.wheel.distance
    }

    /// The complete steps of the wheel, for a list that shows only complete rows.
    pub fn wheel_steps(&self) -> i32 {
        self.frame.wheel.steps
    }

    /// Ctrl+V: the window must give the text of the clipboard for this frame.
    pub fn wants_paste(&self) -> bool {
        self.control() && self.pressed(Key::KEY_V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROL: Modifiers = Modifiers {
        shift: false,
        control: true,
        alt: false,
        logo: false,
    };

    fn text(input: &mut Input) -> String {
        std::iter::from_fn(|| input.take_character()).collect()
    }

    #[test]
    fn text_before_enter_comes_first() {
        let mut input = Input::default();
        input.add(Poll {
            keys: vec![Key::KEY_A, Key::KEY_B, Key::KEY_ENTER, Key::KEY_C],
            text: vec!['a', 'b', 'c'],
            ..Poll::default()
        });
        input.begin_frame();
        assert_eq!(text(&mut input), "ab");
        assert!(!input.enter());
        assert!(input.is_waiting());
        input.begin_frame();
        assert!(input.enter());
        assert_eq!(text(&mut input), "");
        input.begin_frame();
        assert_eq!(text(&mut input), "c");
        assert!(!input.is_waiting());
    }

    #[test]
    fn a_shortcut_types_no_text_and_keeps_its_modifiers() {
        let mut input = Input::default();
        input.add(Poll {
            keys: vec![Key::KEY_LEFT_CONTROL, Key::KEY_A],
            modifiers: CONTROL,
            ..Poll::default()
        });
        input.add(Poll {
            keys: vec![Key::KEY_X],
            text: vec!['x'],
            ..Poll::default()
        });
        input.begin_frame();
        assert!(input.control() && input.pressed(Key::KEY_A));
        input.begin_frame();
        assert!(!input.control());
        assert_eq!(text(&mut input), "x");
    }

    #[test]
    fn a_held_key_gives_its_characters_first() {
        let mut input = Input::default();
        input.add(Poll {
            keys: vec![Key::KEY_B],
            text: vec!['a', 'a', 'b'],
            repeats: vec![Key::KEY_A],
            ..Poll::default()
        });
        input.begin_frame();
        assert_eq!(text(&mut input), "aab");
        assert!(input.step(Key::KEY_A));
        input.begin_frame();
        assert!(!input.step(Key::KEY_A));
    }

    #[test]
    fn a_click_keeps_its_position_and_waits_for_the_text() {
        let mut input = Input::default();
        input.push(Event::Text('a'));
        input.add(Poll {
            click: true,
            mouse: Point::new(5.0, 6.0),
            ..Poll::default()
        });
        input.add(Poll {
            mouse: Point::new(50.0, 60.0),
            ..Poll::default()
        });
        input.begin_frame();
        assert!(!input.clicked());
        input.begin_frame();
        assert!(input.clicked());
        assert_eq!(input.mouse(), Point::new(5.0, 6.0));
        assert_eq!(input.pointer(), Point::new(50.0, 60.0));
        assert_eq!(input.presses(), 1);
        input.begin_frame();
        assert!(!input.clicked());
    }

    #[test]
    fn a_fast_drag_ends_where_the_button_went_up() {
        let mut input = Input::default();
        let [from, to, later] = [1.0, 2.0, 3.0].map(|at| Point::new(at, at));
        let polls = [
            (from, true, false),
            (to, false, true),
            (later, false, false),
        ];
        for (mouse, click, release) in polls {
            input.add(Poll {
                click,
                release,
                button_down: click,
                mouse,
                ..Poll::default()
            });
        }
        input.begin_frame();
        assert!(input.clicked() && input.button_down() && input.mouse() == from);
        input.begin_frame();
        assert!(!input.clicked() && input.button_down() && input.mouse() == to);
        // The end of the drag needs a frame of its own.
        assert!(input.is_waiting());
        // Later events do not make it longer.
        input.push(Event::Text('a'));
        input.push(Event::Click {
            at: from,
            modifiers: Modifiers::default(),
        });
        input.begin_frame();
        assert!(!input.button_down() && input.mouse() == later);
        assert_eq!(text(&mut input), "a");
    }

    #[test]
    fn the_back_button_waits_for_the_text() {
        let mut input = Input::default();
        input.push(Event::Text('a'));
        input.add(Poll {
            back: true,
            ..Poll::default()
        });
        input.begin_frame();
        assert!(!input.back() && input.is_waiting());
        input.begin_frame();
        assert!(input.back() && !input.clicked());
        input.begin_frame();
        assert!(!input.back());
    }

    /// The queue can drop the release. The drag must not stay open.
    #[test]
    fn a_lost_release_ends_the_drag() {
        let mut input = Input::default();
        input.add(Poll {
            click: true,
            button_down: true,
            ..Poll::default()
        });
        input.begin_frame();
        assert!(input.button_down());
        input.add(Poll::default());
        input.begin_frame();
        assert!(!input.button_down());
    }

    #[test]
    fn a_move_is_news_until_the_next_frame() {
        let mut input = Input::default();
        let poll = Poll {
            mouse: Point::new(5.0, 6.0),
            ..Poll::default()
        };
        input.add(poll.clone());
        assert!(input.has_moved() && !input.has_news());
        input.begin_frame();
        input.add(poll);
        assert!(!input.has_moved() && input.is_move());
        input.begin_frame();
        assert!(!input.is_move());
    }

    #[test]
    fn parts_of_a_wheel_step_add_up() {
        let mut input = Input::default();
        let steps = [0.5, 0.75, 2.0, 0.5, -0.5, -0.5].map(|wheel| {
            input.add(Poll {
                wheel,
                ..Poll::default()
            });
            input.begin_frame();
            input.wheel_steps()
        });
        assert_eq!(steps, [0, 1, 2, 0, 0, -1]);
    }

    #[test]
    fn a_long_burst_is_complete() {
        const LENGTH: usize = 10_000;
        let mut input = Input::default();
        for _ in 0..LENGTH {
            input.push(Event::Text('a'));
        }
        input.begin_frame();
        assert_eq!(text(&mut input).len(), LENGTH);
        assert!(!input.is_waiting());
    }

    #[test]
    fn a_repeat_waits_for_no_one() {
        let mut input = Input::default();
        input.push(Event::Key {
            key: Key::KEY_ENTER,
            modifiers: Modifiers::default(),
        });
        input.push(Event::Text('a'));
        input.add(Poll {
            repeats: vec![Key::KEY_BACKSPACE],
            ..Poll::default()
        });
        input.begin_frame();
        assert!(!input.step(Key::KEY_BACKSPACE));
    }

    /// Windows gives a character for Ctrl+Space, also while the user holds it.
    #[test]
    fn control_and_space_type_no_text() {
        let mut input = Input::default();
        for keys in [vec![Key::KEY_LEFT_CONTROL, Key::KEY_SPACE], vec![]] {
            input.add(Poll {
                keys,
                text: vec![' '],
                modifiers: CONTROL,
                control_gives_space: true,
                ..Poll::default()
            });
        }
        input.begin_frame();
        assert!(input.control() && input.pressed(Key::KEY_SPACE));
        assert_eq!(text(&mut input), "");
        assert!(!input.is_waiting());
    }

    /// Raylib does not tell when Ctrl went up. On Windows, the space can be from the shortcut or not.
    #[test]
    fn a_released_control_keeps_its_space() {
        let control = Key::KEY_LEFT_CONTROL;
        let (a, s, v, space) = (Key::KEY_A, Key::KEY_S, Key::KEY_V, Key::KEY_SPACE);
        // The keys, the characters, the text that stays, and the number of shortcuts.
        let cases = [
            (vec![control, space, s], " s", "s", 1),
            (vec![control, space, s], " ", "", 1),
            (vec![control, space], " ", "", 1),
            (vec![a, control, space, s], "a s", "as", 1),
            // The Space repeats, or the user presses it again.
            (vec![control, space, s], "   s", "s", 1),
            (vec![control, space, space, s], "  s", "s", 2),
            // Ctrl belongs to the V.
            (vec![control, v, space, a], " a", " a", 0),
        ];
        for (keys, given, expected, count) in cases {
            let mut input = Input::default();
            input.add(Poll {
                keys: keys.clone(),
                text: given.chars().collect(),
                control_gives_space: true,
                ..Poll::default()
            });
            let (mut typed, mut shortcuts) = (String::new(), 0);
            while input.is_waiting() {
                input.begin_frame();
                shortcuts += i32::from(input.control() && input.pressed(space));
                typed += &text(&mut input);
            }
            assert_eq!(
                (typed.as_str(), shortcuts),
                (expected, count),
                "{keys:?} {given:?}"
            );
        }
    }

    #[test]
    fn keys_can_come_alone() {
        let mut input = Input {
            keys_come_alone: true,
            ..Input::default()
        };
        input.add(Poll {
            keys: vec![Key::KEY_A, Key::KEY_S],
            text: vec!['a', 's'],
            ..Poll::default()
        });
        input.push(Event::Text('b'));
        input.push(Event::Text('c'));
        for expected in ["a", "s", "b", "c"] {
            input.begin_frame();
            assert_eq!(input.is_s(), expected == "s");
            assert_eq!(text(&mut input), expected);
        }
        assert!(!input.is_waiting());
    }

    /// Raylib does not tell when a modifier went up. A shortcut gives no character, but text does.
    #[test]
    fn text_after_a_released_modifier_is_no_shortcut() {
        let mut input = Input::default();
        input.add(Poll {
            keys: vec![Key::KEY_LEFT_CONTROL],
            modifiers: CONTROL,
            ..Poll::default()
        });
        input.add(Poll {
            keys: vec![Key::KEY_V, Key::KEY_SPACE, Key::KEY_A],
            text: vec![' ', 'a'],
            ..Poll::default()
        });
        input.begin_frame();
        assert!(input.wants_paste());
        assert_eq!(input.take_character(), None);
        input.begin_frame();
        assert!(!input.control());
        assert_eq!(input.take_character(), Some(' '));
        assert_eq!(input.take_character(), Some('a'));
        input.begin_frame();
        assert!(!input.is_waiting() && !input.pressed(Key::KEY_A));
    }
}
