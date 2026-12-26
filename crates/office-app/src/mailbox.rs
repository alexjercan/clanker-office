//! The mailbox in the room: an employee brings a letter, and the flag goes up. It only shows what the engine
//! did already, so nothing waits for it.

use std::collections::{BTreeSet, VecDeque};

use office_core::api::FloorView;
use office_core::ids::MailId;
use office_core::machine::Bay;
use office_sim::map::{RoomMap, View};

use crate::machine_sign::{self, Sign};
use crate::ui::Ui;
use crate::ui::canvas::{Color, rgb};

/// Seconds until the letter is in the slot.
const FALL_END: f64 = 0.7;
/// The next letter does not wait for the whole time of the bubble.
const NEXT_START: f64 = 1.8;
const LABEL: &str = "Mail";
const LABEL_COLOR: Color = rgb(48, 84, 152);

/// What the mailbox shows in one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MailLook {
    /// The unread mails in the box.
    pub unread: usize,
    /// The way of a letter into the slot, from 0 to 1.
    pub letter: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
struct Letter {
    subject: String,
    start: f64,
}

#[derive(Debug, Default)]
pub struct Mailbox {
    /// The unread mails in the box. A mail on its way is not here.
    inside: BTreeSet<MailId>,
    queue: VecDeque<MailId>,
    current: Option<Letter>,
}

impl Mailbox {
    /// An employee puts a letter into the slot.
    pub fn add(&mut self, mail: MailId) {
        self.queue.push_back(mail);
    }

    /// Nobody looks at this floor.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_moving(&self) -> bool {
        self.current.is_some() || !self.queue.is_empty()
    }

    /// `carried` are the mails that employees bring now. Returns true if a letter falls into the slot now.
    pub fn update(
        &mut self,
        floor: &FloorView,
        carried: impl Iterator<Item = MailId>,
        elapsed: f64,
    ) -> bool {
        let mut waiting: BTreeSet<MailId> = carried.chain(self.queue.iter().copied()).collect();
        // Another message for a mail in the box changes nothing.
        waiting.retain(|mail| !self.inside.contains(mail));
        let unread = floor.mails.mails.iter().filter(|view| view.mail.unread);
        let starts = self.start(floor, elapsed);
        if let Some(mail) = starts {
            waiting.remove(&mail);
        }
        self.inside = unread
            .map(|view| view.mail.id)
            .filter(|mail| !waiting.contains(mail))
            .collect();
        starts.is_some()
    }

    fn start(&mut self, floor: &FloorView, elapsed: f64) -> Option<MailId> {
        let end = if self.queue.is_empty() {
            machine_sign::END
        } else {
            NEXT_START
        };
        if let Some(letter) = &self.current {
            if elapsed - letter.start < end {
                return None;
            }
            self.current = None;
        }
        let mail = self.queue.pop_front()?;
        let subject = floor.mails.get(mail)?.mail.subject.clone();
        self.current = Some(Letter {
            subject,
            start: elapsed,
        });
        Some(mail)
    }

    pub fn look(&self, elapsed: f64) -> MailLook {
        let age = self.current.as_ref().map(|letter| elapsed - letter.start);
        MailLook {
            unread: self.inside.len(),
            letter: age
                .filter(|age| *age < FALL_END)
                .map(|age| (age / FALL_END) as f32),
        }
    }

    /// Show the subject of the new mail above the mailbox.
    pub fn draw(&self, ui: &mut Ui, view: View, map: &RoomMap) {
        let Some(letter) = &self.current else { return };
        let sign = Sign {
            bay: Bay::MAIL,
            label: LABEL,
            color: LABEL_COLOR,
            text: &letter.subject,
            age: ui.clock.elapsed - letter.start,
        };
        sign.draw(ui, view, map);
    }
}
