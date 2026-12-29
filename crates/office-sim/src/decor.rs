//! The things of the room that only play: a click moves them for a moment, or switches a lamp.
//!
//! A thing is known by its place, so it keeps its state when the machines of the room change. Nothing of
//! this is saved.

use std::f32::consts::TAU;

use crate::cues::Cue;
use crate::map::{Area, Prop, PropKind};

/// The frame of a sheet until a time in seconds. After the last step, the thing rests in frame 0.
type Steps = &'static [(f32, u8)];

/// The frame of the fridge with the open door.
pub const FRIDGE_OPEN: u8 = 2;
const FRIDGE: Steps = &[(0.08, 1), (0.9, FRIDGE_OPEN), (1.0, 1)];
/// The button blinks, and the can falls into the tray.
const SNACK: Steps = &[(0.12, 1), (0.2, 0), (0.32, 1), (0.42, 2), (1.6, 3)];
const BOOK: Steps = &[(0.1, 1), (0.55, 2), (0.7, 1)];

const STEAM_SECONDS: f32 = 2.0;
const STEAM_RATE: f32 = 5.0;
pub const STEAM_FRAMES: u8 = 4;

/// The way of a picture at its lower edge, in room pixels.
const HOVER_SWAY: f32 = 1.4;
const CLICK_SWAY: f32 = 3.0;
const SWAY_SECONDS: f32 = 1.6;
const SWAYS_PER_SECOND: f32 = 1.5;
const SWAY_DECAY: f32 = 2.5;

const FLIGHT_SECONDS: f32 = 0.22;
/// The next dart after these takes them off the board.
const DARTS: usize = 3;
/// Where the tips of the darts hit, from the corner of the board.
const HITS: [(i32, i32); 7] = [
    (15, 16),
    (10, 11),
    (18, 21),
    (21, 14),
    (12, 20),
    (16, 9),
    (17, 15),
];
/// The start of a dart, from the place where it hits.
const THROW: (f32, f32) = (30.0, 26.0);
/// A dart flies in a low arc.
const THROW_RISE: f32 = 8.0;

/// From this strength, the user sees a lamp as on.
const LAMP_ON: u8 = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Steps(Steps),
    Steam,
    Sway(f32),
}

impl Motion {
    fn seconds(self) -> f32 {
        match self {
            Self::Steps(steps) => steps.last().map_or(0.0, |step| step.0),
            Self::Steam => STEAM_SECONDS,
            Self::Sway(_) => SWAY_SECONDS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Moving {
    place: Area,
    motion: Motion,
    age: f32,
}

/// The tip of a dart, from the corner of the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dart {
    pub x: i32,
    pub y: i32,
    pub flies: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Decor {
    moving: Vec<Moving>,
    /// What the user did with a lamp. The others follow the time of the day.
    lamps: Vec<(Area, bool)>,
    /// The picture below the pointer.
    hovered: Option<Area>,
    /// All throws until now, and the darts of the last ones that are still there.
    throws: usize,
    darts: usize,
    /// The age of the last throw, until it hits.
    flight: Option<f32>,
}

impl Decor {
    /// The user clicks a thing. `lamps` is the light of the lamps at this time of the day.
    pub fn click(&mut self, prop: &Prop, lamps: u8) -> Option<Cue> {
        let (motion, cue) = match prop.kind {
            PropKind::Fridge => (Motion::Steps(FRIDGE), Cue::FridgeDoor),
            PropKind::Kitchenette(_) => (Motion::Steam, Cue::CoffeePour),
            PropKind::SnackMachine => (Motion::Steps(SNACK), Cue::SnackDrop),
            PropKind::Bookshelf => (Motion::Steps(BOOK), Cue::BookSlide),
            PropKind::Picture(_) => {
                self.sway(prop.sprite, CLICK_SWAY);
                return Some(Cue::PictureTap);
            }
            PropKind::Lamp => {
                let on = self.lamp(prop, lamps) < LAMP_ON;
                self.lamps.retain(|(place, _)| *place != prop.sprite);
                self.lamps.push((prop.sprite, on));
                return Some(Cue::LampSwitch);
            }
            PropKind::Dartboard => {
                self.throw();
                return None;
            }
            _ => return None,
        };
        // A thing that moves finishes first.
        if self.find(prop).is_some() {
            return None;
        }
        self.start(prop.sprite, motion);
        Some(cue)
    }

    /// The thing below the pointer. A picture moves a little when the pointer comes.
    pub fn hover(&mut self, prop: Option<&Prop>) {
        let picture = prop.filter(|prop| matches!(prop.kind, PropKind::Picture(_)));
        let place = picture.map(|prop| prop.sprite);
        if let Some(prop) = picture
            && place != self.hovered
            && self.find(prop).is_none()
        {
            self.sway(prop.sprite, HOVER_SWAY);
        }
        self.hovered = place;
    }

    pub fn update(&mut self, seconds: f32) {
        self.moving.retain_mut(|moving| {
            moving.age += seconds;
            moving.age < moving.motion.seconds()
        });
        self.flight = self
            .flight
            .map(|age| age + seconds)
            .filter(|age| *age < FLIGHT_SECONDS);
    }

    /// The day goes on. A lamp follows it again as soon as it wants the same as the user.
    pub fn follow_day(&mut self, lamps: u8) {
        let day = match lamps {
            0 => false,
            u8::MAX => true,
            _ => return,
        };
        self.lamps.retain(|(_, on)| *on != day);
    }

    pub fn is_moving(&self) -> bool {
        !self.moving.is_empty() || self.flight.is_some()
    }

    /// The light of a lamp, from 0 to 255.
    pub fn lamp(&self, prop: &Prop, lamps: u8) -> u8 {
        let mut own = self.lamps.iter();
        let own = own.find(|(place, _)| *place == prop.sprite);
        own.map_or(lamps, |(_, on)| if *on { u8::MAX } else { 0 })
    }

    /// The frame of the sheet of a fridge, a snack machine or a bookshelf.
    pub fn frame(&self, prop: &Prop) -> u8 {
        let Some((Motion::Steps(steps), age)) = self.find(prop) else {
            return 0;
        };
        let step = steps.iter().find(|(end, _)| age < *end);
        step.map_or(0, |(_, frame)| *frame)
    }

    /// The steam of the coffee machine.
    pub fn steam(&self, prop: &Prop) -> Option<u8> {
        let (Motion::Steam, age) = self.find(prop)? else {
            return None;
        };
        Some((age * STEAM_RATE) as u8 % STEAM_FRAMES)
    }

    /// How far the lower edge of a picture is from its rest, in room pixels.
    pub fn tilt(&self, prop: &Prop) -> f32 {
        match self.find(prop) {
            Some((Motion::Sway(size), age)) => {
                size * (-SWAY_DECAY * age).exp() * (TAU * SWAYS_PER_SECOND * age).sin()
            }
            _ => 0.0,
        }
    }

    /// The darts at the board, the oldest first.
    pub fn darts(&self) -> impl Iterator<Item = Dart> {
        (1..=self.darts).rev().map(|back| {
            let (x, y) = HITS[(self.throws - back) % HITS.len()];
            match self.flight.filter(|_| back == 1) {
                None => Dart { x, y, flies: false },
                Some(age) => {
                    let left = 1.0 - age / FLIGHT_SECONDS;
                    let rise = THROW_RISE * 4.0 * left * (1.0 - left);
                    Dart {
                        x: x + (THROW.0 * left).round() as i32,
                        y: y + (THROW.1 * left - rise).round() as i32,
                        flies: true,
                    }
                }
            }
        })
    }

    /// All darts that hit the board until now.
    pub fn hits(&self) -> usize {
        self.throws - usize::from(self.flight.is_some())
    }

    fn throw(&mut self) {
        if self.flight.is_some() {
            return;
        }
        self.throws += 1;
        self.darts = self.darts % DARTS + 1;
        self.flight = Some(0.0);
    }

    fn sway(&mut self, place: Area, size: f32) {
        self.moving.retain(|moving| moving.place != place);
        self.start(place, Motion::Sway(size));
    }

    fn start(&mut self, place: Area, motion: Motion) {
        self.moving.push(Moving {
            place,
            motion,
            age: 0.0,
        });
    }

    fn find(&self, prop: &Prop) -> Option<(Motion, f32)> {
        let mut moving = self.moving.iter();
        let found = moving.find(|moving| moving.place == prop.sprite);
        found.map(|moving| (moving.motion, moving.age))
    }
}
