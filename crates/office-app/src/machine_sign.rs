//! The bubble above a machine that tells about a new ticket or a new mail.

use office_core::machine::Bay;
use office_sim::map::{RoomMap, View};

use crate::ui::canvas::{Color, Rect, Shade};
use crate::ui::paper::INK;
use crate::ui::{MARGIN, PAD, Ui, columns};

/// In seconds.
pub const END: f64 = 4.0;
const FADE: f64 = 0.4;
const RISE_SECONDS: f64 = 1.0 / 3.0;
/// In room pixels.
const RISE: f64 = 8.0;
/// The left side of the bubble, from the machine, in room pixels.
const LEFT: i32 = 12;
const COLUMNS: i32 = 44;

pub struct Sign<'a> {
    pub bay: Bay,
    /// The first word, with its own color.
    pub label: &'a str,
    pub color: Color,
    pub text: &'a str,
    /// Seconds since it came.
    pub age: f64,
}

impl Sign<'_> {
    pub fn draw(&self, ui: &mut Ui, view: View, map: &RoomMap) {
        let Some(machine) = map.machine_in(self.bay) else {
            return;
        };
        let rise = (self.age / RISE_SECONDS).clamp(0.0, 1.0) * RISE;
        let alpha = ((END - self.age) / FADE).clamp(0.0, 1.0) as f32;
        let mut area = machine.sprite.pixels();
        area.y -= rise as i32;
        let anchor = Rect::from(view.screen(area));
        let block = ui.paper_block();
        let (side, pad) = (PAD + block, PAD / 2 + block);
        let limit = (ui.width - 2 * (MARGIN + side)) / ui.cell;
        let label = columns(self.label);
        let rest = columns(self.text).min(COLUMNS.min(limit) - label - 1);
        let (width, height) = ((label + 1 + rest) * ui.cell + 2 * side, ui.line + 2 * pad);
        let mut place = ui.paper_place(anchor, width, height);
        let left = anchor.x as i32 + LEFT * view.scale;
        place.x = left.min(ui.width - MARGIN - width).max(MARGIN) as f32;
        ui.paper(place, anchor, alpha);
        let (x, y) = (place.x as i32 + side, place.y as i32 + pad);
        ui.text(self.label, x, y, label, self.color.fade(alpha));
        let x = x + (label + 1) * ui.cell;
        ui.text(self.text, x, y, rest, INK.fade(alpha));
    }
}
