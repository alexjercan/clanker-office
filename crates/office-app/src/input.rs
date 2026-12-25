//! The input of the user, in its order. All events share one queue. A frame gets a run of text, or one
//! command key, or one click. So a burst during a slow frame is spread over the next frames, and
//! Ctrl+A, x or a click on Send after some text have the same result as in fast frames.

use std::collections::VecDeque;

pub use raylib::consts::KeyboardKey as Key;

use crate::ui::canvas::Point;

/// The longest queue. A full queue drops all new events until it is empty again. So the user gets the
/// start of the input, and never text without the shortcut before it.
const QUEUE_LIMIT: usize = 512;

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

    /// AltGr can arrive as Ctrl+Alt, and it types text.
    fn is_shortcut(self) -> bool {
        self.control != self.alt || self.logo
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Key { key: Key, modifiers: Modifiers },
    Text(char),
    Click { at: Point, modifiers: Modifiers },
}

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
    pub click: bool,
    pub button_down: bool,
    pub mouse: Point,
    pub wheel: f32,
    /// The modifiers that are down after the poll.
    pub modifiers: Modifiers,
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
    wheel: f32,
}

#[derive(Debug, Default)]
pub struct Input {
    queue: VecDeque<Event>,
    overflow: bool,
    repeats: Vec<Key>,
    wheel: f32,
    mouse: Point,
    button_down: bool,
    held: Modifiers,
    /// What this frame gets.
    frame: Frame,
    presses: u32,
    /// No text field is open, so each key is a command.
    pub keys_are_commands: bool,
}

#[derive(Debug, Default)]
struct Frame {
    keys: Vec<Key>,
    text: VecDeque<char>,
    repeats: Vec<Key>,
    click: Option<Point>,
    /// `None` without a press or text.
    modifiers: Option<Modifiers>,
    wheel: f32,
}

impl Input {
    pub fn push(&mut self, event: Event) {
        self.overflow =
            self.queue.len() == QUEUE_LIMIT || (self.overflow && !self.queue.is_empty());
        if !self.overflow {
            self.queue.push_back(event);
        }
    }

    /// Add the events of one poll. Each key that types text takes the next character. A character
    /// without a key is from a held key.
    pub fn add(&mut self, poll: Poll) {
        let mut modifiers = self.held;
        let mut events = Vec::new();
        for key in poll.keys {
            if !modifiers.add(key) {
                events.push((key, modifiers));
            }
        }
        // Raylib does not tell when a modifier went up. Only a key after that gives a character.
        if !poll.modifiers.is_shortcut() {
            let after = events
                .iter_mut()
                .rev()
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
        for _ in typing..text.len() {
            text.next()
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
        self.held = poll.modifiers;
        self.mouse = poll.mouse;
        self.button_down = poll.button_down;
        self.wheel += poll.wheel;
        for key in poll.repeats {
            if !self.repeats.contains(&key) {
                self.repeats.push(key);
            }
        }
    }

    /// Take the events of the next frame.
    pub fn begin_frame(&mut self) {
        let mut frame = Frame {
            wheel: std::mem::take(&mut self.wheel),
            ..Frame::default()
        };
        while let Some(event) = self.queue.front().copied() {
            let first = frame.modifiers.is_none();
            let alone = match event {
                Event::Text(c) => {
                    frame.text.push_back(c);
                    frame.modifiers.get_or_insert_default();
                    false
                }
                Event::Key { key, modifiers } => {
                    let typing = !self.keys_are_commands && types_text(key, modifiers);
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
                    frame.modifiers = Some(modifiers);
                    self.presses += 1;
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
        }
        self.frame = frame;
    }

    /// Events wait for a later frame.
    pub fn is_waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Something for the next frame arrived.
    pub fn has_news(&self) -> bool {
        self.is_waiting() || self.wheel != 0.0 || !self.repeats.is_empty()
    }

    pub fn pressed(&self, key: Key) -> bool {
        self.frame.keys.contains(&key)
    }

    /// Pressed, or repeated while the user holds it.
    pub fn step(&self, key: Key) -> bool {
        self.pressed(key) || self.frame.repeats.contains(&key)
    }

    /// Return and Keypad Enter do the same thing everywhere.
    pub fn enter(&self) -> bool {
        self.pressed(Key::KEY_ENTER) || self.pressed(Key::KEY_KP_ENTER)
    }

    /// The modifiers belong to the input of this frame. Their keys can have changed when a slow frame
    /// reads it.
    fn modifiers(&self) -> Modifiers {
        self.frame.modifiers.unwrap_or(self.held)
    }

    pub fn shift(&self) -> bool {
        self.modifiers().shift
    }

    /// Ctrl for a shortcut. Ctrl+Alt can be AltGr, which types text.
    pub fn control(&self) -> bool {
        self.modifiers().control && !self.modifiers().alt
    }

    pub fn has_modifier(&self) -> bool {
        let modifiers = self.modifiers();
        modifiers.control || modifiers.alt || modifiers.logo
    }

    /// The next character of this frame.
    pub fn take_character(&mut self) -> Option<char> {
        self.frame.text.pop_front()
    }

    /// The left button went down in this frame.
    pub fn clicked(&self) -> bool {
        self.frame.click.is_some()
    }

    /// The position of the click of this frame, or the pointer.
    pub fn mouse(&self) -> Point {
        self.frame.click.unwrap_or(self.mouse)
    }

    pub fn pointer(&self) -> Point {
        self.mouse
    }

    /// The pointer is over something in front, so the windows behind it do not see it.
    pub fn take_pointer(&mut self) -> HiddenPointer {
        HiddenPointer {
            mouse: std::mem::replace(&mut self.mouse, NOWHERE),
            click: self.frame.click.take(),
            wheel: std::mem::take(&mut self.frame.wheel),
        }
    }

    pub fn give_pointer(&mut self, pointer: HiddenPointer) {
        self.mouse = pointer.mouse;
        self.frame.click = pointer.click;
        self.frame.wheel = pointer.wheel;
    }

    pub fn button_down(&self) -> bool {
        self.button_down
    }

    /// The number of clicks until this frame. A drag ends when it changes.
    pub fn presses(&self) -> u32 {
        self.presses
    }

    pub fn wheel(&self) -> f32 {
        self.frame.wheel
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
    fn a_full_queue_drops_the_end() {
        let mut input = Input::default();
        for _ in 0..QUEUE_LIMIT + 10 {
            input.push(Event::Text('a'));
        }
        input.begin_frame();
        assert_eq!(text(&mut input).len(), QUEUE_LIMIT);
        input.push(Event::Text('b'));
        input.begin_frame();
        assert_eq!(text(&mut input), "b");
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
