//! The paper of the speech bubbles: ink on paper, with a tail that points at an employee. It belongs to
//! the room, so the themes of the computers do not change it.

use office_sim::map::View;
use office_sim::sim::Worker;

use super::canvas::{BLACK, Color, Rect, Shade, rgb};
use super::{MARGIN, Ui};

pub const PAPER: Color = rgb(0xff, 0xfd, 0xf7);
pub const PAPER_SHADE: Color = rgb(0xe7, 0xe0, 0xd0);
pub const INK: Color = rgb(0x1c, 0x19, 0x17);

/// One pixel of the paper art, in borders.
const BLOCK: i32 = 2;
/// Space for a badge above an employee, in room pixels.
const HEAD_ROOM: i32 = 10;
const TAIL_BLOCKS: i32 = 4;
const SHADOW_ALPHA: f32 = 0.22;
/// The blocks that are missing at each side of the outer rows.
const OUTLINE: [i32; 4] = [4, 2, 1, 1];
const INSIDE: [i32; 3] = [3, 1, 1];

/// The employee and the space above it.
pub fn anchor(view: View, worker: &Worker) -> Rect {
    let mut area = worker.area();
    area.y -= HEAD_ROOM;
    area.height += HEAD_ROOM;
    view.screen(area).into()
}

impl Ui {
    /// The size of one pixel of the paper art.
    pub fn paper_block(&self) -> i32 {
        BLOCK * self.border
    }

    /// The space for the tail.
    pub fn paper_tail(&self) -> i32 {
        TAIL_BLOCKS * self.paper_block()
    }

    /// An area above the anchor, or below it if there is more space. It stays inside the window.
    pub fn paper_place(&self, anchor: Rect, width: i32, height: i32) -> Rect {
        let tail = self.paper_tail();
        let bottom = self.height - MARGIN;
        let foot = anchor.bottom() as i32;
        let top = self.top + MARGIN;
        let above = anchor.y as i32 - tail - top;
        let below = bottom - foot - tail;
        let y = if above >= height || above >= below {
            anchor.y as i32 - tail - height
        } else {
            foot + tail
        };
        let x = (anchor.x + anchor.width / 2.0) as i32 - width / 2;
        Rect::at(
            x.min(self.width - MARGIN - width).max(MARGIN),
            y.min(bottom - height).max(top),
            width,
            height,
        )
    }

    /// A box with stepped corners.
    fn paper_steps(&mut self, area: Rect, insets: &[i32], color: Color) {
        let size = self.paper_block();
        let (x, y, width) = (area.x as i32, area.y as i32, area.width as i32);
        let bottom = y + area.height as i32;
        for (i, inset) in (0..).zip(insets) {
            let inset = inset * size;
            let width = width - 2 * inset;
            self.fill(Rect::at(x + inset, y + i * size, width, size), color);
            self.fill(
                Rect::at(x + inset, bottom - (i + 1) * size, width, size),
                color,
            );
        }
        let edge = insets.len() as i32 * size;
        self.fill(Rect::at(x, y + edge, width, bottom - y - 2 * edge), color);
    }

    /// One side of the tail is straight. The other side has steps toward the middle of the paper.
    fn paper_tail_at(&mut self, area: Rect, anchor: Rect, alpha: f32) {
        let (paper, ink) = (PAPER.fade(alpha), INK.fade(alpha));
        let size = self.paper_block();
        let corner = (TAIL_BLOCKS + 2) * size;
        let left = area.x as i32;
        let right = left + area.width as i32;
        let tip = ((anchor.x + anchor.width / 2.0) as i32)
            .min(right - corner)
            .max(left + corner);
        let rightward = tip < (left + right) / 2;
        let above = area.y < anchor.y;
        let edge = if above {
            area.bottom() as i32 - size
        } else {
            area.y as i32
        };
        for i in 0..=TAIL_BLOCKS {
            let width = (TAIL_BLOCKS - i) * size;
            let x = if rightward { tip } else { tip - width };
            let y = if above {
                edge + i * size
            } else {
                edge - i * size
            };
            if i > 0 {
                self.fill(Rect::at(x - size, y, width + 2 * size, size), ink);
            }
            self.fill(Rect::at(x, y, width, size), paper);
            if i == 0 && above {
                // Open the dark edge too.
                self.fill(Rect::at(x, y - size, width, size), paper);
            }
        }
    }

    /// Paper with an outline of one block, a dark edge at the bottom right, and a shadow on the floor.
    /// The tail is missing if the paper covers the anchor.
    pub fn paper(&mut self, area: Rect, anchor: Rect, alpha: f32) {
        self.paper_card(area, INK, alpha);
        if !area.overlaps(&anchor) {
            self.paper_tail_at(area, anchor, alpha);
        }
    }

    /// The same without a tail, and with another color of its edge.
    pub fn paper_card(&mut self, area: Rect, edge: Color, alpha: f32) {
        let size = self.paper_block() as f32;
        let mut inner = area.shrink(size);
        let shadow = Rect {
            y: area.y + size + self.border as f32,
            ..area
        };
        self.paper_steps(shadow, &OUTLINE, BLACK.fade(SHADOW_ALPHA * alpha));
        self.paper_steps(area, &OUTLINE, edge.fade(alpha));
        self.paper_steps(inner, &INSIDE, PAPER_SHADE.fade(alpha));
        inner.width -= size;
        inner.height -= size;
        self.paper_steps(inner, &INSIDE, PAPER.fade(alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::ui;
    use super::*;

    #[test]
    fn paper_is_above_its_anchor_if_it_fits() {
        let ui = ui();
        let place = |anchor| ui.paper_place(anchor, 200, 100);
        assert_eq!(
            place(Rect::at(400, 300, 32, 42)),
            Rect::at(316, 184, 200, 100)
        );
        // Below, because there is more space.
        assert_eq!(
            place(Rect::at(400, 60, 32, 42)),
            Rect::at(316, 118, 200, 100)
        );
        // At the edges it stays in the window.
        assert_eq!(place(Rect::at(0, 300, 32, 42)).x, 8.0);
        assert_eq!(place(Rect::at(940, 300, 32, 42)).x, 752.0);
    }
}
