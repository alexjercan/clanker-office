//! The ticket machine in the room: new tickets come out of it one after the other. It only shows what the
//! engine did already, so nothing waits for it.

use std::collections::VecDeque;

use office_core::api::FloorView;
use office_core::ids::TicketId;
use office_core::machine::Bay;
use office_core::ticket::TicketStatus;
use office_sim::map::{PropKind, RoomMap, View};

use crate::ui::canvas::{Color, Rect, Shade, rgb};
use crate::ui::paper::INK;
use crate::ui::{MARGIN, PAD, Ui, columns};

/// The times of one ticket, in seconds from its start.
const PRINT_END: f64 = 0.8;
const FALL_START: f64 = 0.95;
const FALL_END: f64 = 1.25;
/// The lamp blinks until this time.
const BLINK_END: f64 = 1.5;
const BUBBLE_END: f64 = 4.0;
/// The next ticket does not wait for the whole time of the bubble.
const NEXT_START: f64 = 1.8;
const BUBBLE_FADE: f64 = 0.4;
const BUBBLE_RISE_SECONDS: f64 = 1.0 / 3.0;
/// In room pixels.
const BUBBLE_RISE: f64 = 8.0;
/// The left side of the bubble, from the machine, in room pixels.
const BUBBLE_LEFT: i32 = 12;
const BUBBLE_COLUMNS: i32 = 44;
const BLINK_RATE: f64 = 6.0;
const NUMBER_COLOR: Color = rgb(184, 50, 50);

/// Where the ticket is that comes out now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paper {
    /// The part that is out of the slot, from 0 to 1.
    Printed(f32),
    /// The part of the way into the tray, from 0 to 1.
    Falling(f32),
}

/// What the machine shows in one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// The tickets that nobody took yet.
    pub waiting: usize,
    /// The tickets in the tray.
    pub tray: usize,
    pub is_lit: bool,
    pub paper: Option<Paper>,
}

#[derive(Clone, Debug, PartialEq)]
struct Print {
    ticket: TicketId,
    title: String,
    start: f64,
}

#[derive(Debug, Default)]
pub struct TicketPrinter {
    queue: VecDeque<TicketId>,
    current: Option<Print>,
}

impl TicketPrinter {
    pub fn add(&mut self, ticket: TicketId) {
        self.queue.push_back(ticket);
    }

    /// Nobody looks at this floor.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_moving(&self) -> bool {
        self.current.is_some() || !self.queue.is_empty()
    }

    /// Returns true if a new ticket starts now.
    pub fn update(&mut self, floor: &FloorView, elapsed: f64) -> bool {
        let end = if self.queue.is_empty() {
            BUBBLE_END
        } else {
            NEXT_START
        };
        if let Some(print) = &self.current {
            if elapsed - print.start < end {
                return false;
            }
            self.current = None;
        }
        while let Some(ticket) = self.queue.pop_front() {
            // The user can have deleted it already.
            if let Some(view) = floor.tickets.get(ticket) {
                self.current = Some(Print {
                    ticket,
                    title: view.ticket.title.clone(),
                    start: elapsed,
                });
                return true;
            }
        }
        false
    }

    pub fn look(&self, floor: &FloorView, elapsed: f64) -> Look {
        let tickets = floor.tickets.tickets.iter();
        let waiting = tickets
            .filter(|view| view.status == TicketStatus::New)
            .count();
        let age = self.current.as_ref().map(|print| elapsed - print.start);
        let paper = match age {
            Some(age) if age < FALL_START => {
                Some(Paper::Printed((age / PRINT_END).min(1.0) as f32))
            }
            Some(age) if age < FALL_END => {
                let part = (age - FALL_START) / (FALL_END - FALL_START);
                Some(Paper::Falling(part as f32))
            }
            _ => None,
        };
        let is_lit = match age {
            Some(age) if age < BLINK_END => ((age * BLINK_RATE) as u32).is_multiple_of(2),
            _ => waiting > 0,
        };
        Look {
            waiting,
            tray: waiting.saturating_sub(self.queue.len() + usize::from(paper.is_some())),
            is_lit,
            paper,
        }
    }

    /// Show the number and the title of the new ticket above the machine.
    pub fn draw(&self, ui: &mut Ui, view: View, map: &RoomMap) {
        let Some(print) = &self.current else { return };
        let mut props = map.props().iter();
        let is_machine =
            |kind: &PropKind| matches!(kind, PropKind::Machine(_, bay) if *bay == Bay::TICKETS);
        let Some(machine) = props.find(|prop| is_machine(&prop.kind)) else {
            return;
        };
        let age = ui.clock.elapsed - print.start;
        let rise = (age / BUBBLE_RISE_SECONDS).clamp(0.0, 1.0) * BUBBLE_RISE;
        let alpha = ((BUBBLE_END - age) / BUBBLE_FADE).clamp(0.0, 1.0) as f32;
        let mut area = machine.sprite.pixels();
        area.y -= rise as i32;
        let anchor = Rect::from(view.screen(area));
        let number = format!("+ #{}", print.ticket);
        let block = ui.paper_block();
        let (side, pad) = (PAD + block, PAD / 2 + block);
        let limit = (ui.width - 2 * (MARGIN + side)) / ui.cell;
        let title = columns(&print.title).min(BUBBLE_COLUMNS.min(limit) - columns(&number) - 1);
        let text = columns(&number) + 1 + title;
        let (width, height) = (text * ui.cell + 2 * side, ui.line + 2 * pad);
        let mut place = ui.paper_place(anchor, width, height);
        let left = anchor.x as i32 + BUBBLE_LEFT * view.scale;
        place.x = left.min(ui.width - MARGIN - width).max(MARGIN) as f32;
        ui.paper(place, anchor, alpha);
        let (x, y) = (place.x as i32 + side, place.y as i32 + pad);
        ui.text(&number, x, y, columns(&number), NUMBER_COLOR.fade(alpha));
        let x = x + (columns(&number) + 1) * ui.cell;
        ui.text(&print.title, x, y, title, INK.fade(alpha));
    }
}
