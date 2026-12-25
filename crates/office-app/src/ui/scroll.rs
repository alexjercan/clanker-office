//! The vertical scrollbar. The content and the visible part have the same unit.

use super::Ui;
use super::canvas::Rect;

/// A drag of a scrollbar.
#[derive(Clone, Copy, Debug, Default)]
pub struct Drag {
    /// From the top of the thumb to the pointer, and the click that started the drag.
    active: Option<(f32, u32)>,
}

impl Drag {
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }
}

/// What a scrollbar shows.
#[derive(Clone, Copy, Debug)]
pub struct Bar {
    pub track: Rect,
    pub visible: i32,
    pub content: i32,
    /// The smallest height of the thumb.
    pub minimum: i32,
}

impl Bar {
    /// The largest offset. The bar shows only if it is more than zero.
    pub fn limit(&self) -> i32 {
        (self.content - self.visible).max(0)
    }

    pub fn thumb(&self, offset: i32) -> Rect {
        let track = self.track;
        // Leave room to drag, even when the view is very short.
        let minimum = (self.minimum as f32).min(track.height / 2.0);
        let height = (track.height * self.visible as f32 / self.content as f32).max(minimum);
        let y = track.y + (track.height - height) * offset as f32 / self.limit().max(1) as f32;
        Rect { y, height, ..track }
    }
}

impl Ui {
    /// Move the offset with the left button. A press on the thumb keeps the pointer at the same place of
    /// the thumb. A press on another part of the track moves the thumb there first. The drag lasts until
    /// the button is up. `hover` is true if a press here is for the scrollbar. Returns the thumb.
    pub fn scroll_bar(
        &mut self,
        bar: &Bar,
        hover: bool,
        drag: &mut Drag,
        offset: &mut i32,
    ) -> Rect {
        let y = self.input.mouse().y;
        let thumb = bar.thumb(*offset);
        let clicked = self.input.clicked();
        // The bar can be away when the button goes up. A later press must not continue the drag.
        let same_press = |(_, press): &(f32, u32)| *press == self.input.presses();
        if !self.input.button_down() && !clicked || !drag.active.iter().all(same_press) {
            drag.active = None;
        }
        if clicked {
            let on_thumb = y >= thumb.y && y < thumb.bottom();
            let grab = if on_thumb {
                y - thumb.y
            } else {
                thumb.height / 2.0
            };
            drag.active = hover.then_some((grab, self.input.presses()));
        }
        let Some((grab, _)) = drag.active else {
            return thumb;
        };
        let fraction = (y - bar.track.y - grab) / (bar.track.height - thumb.height);
        *offset = (fraction.clamp(0.0, 1.0) * bar.limit() as f32 + 0.5) as i32;
        bar.thumb(*offset)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, ui};
    use super::*;
    use crate::input::Poll;
    use crate::ui::canvas::Point;

    #[test]
    fn a_drag_keeps_the_grip_and_ends_with_the_button() {
        let mut ui = ui();
        let bar = Bar {
            track: Rect::at(0, 0, 10, 100),
            visible: 50,
            content: 100,
            minimum: 10,
        };
        let (mut drag, mut offset) = (Drag::default(), 0);
        let mut step = |ui: &mut Ui, y: f32, click: bool, down: bool| {
            ui.input.add(Poll {
                click,
                button_down: down,
                mouse: Point::new(5.0, y),
                ..Poll::default()
            });
            frame(ui);
            ui.scroll_bar(&bar, true, &mut drag, &mut offset);
            offset
        };
        assert_eq!(step(&mut ui, 10.0, true, true), 0);
        assert_eq!(step(&mut ui, 35.0, false, true), 25);
        assert_eq!(step(&mut ui, 500.0, false, true), 50);
        assert_eq!(step(&mut ui, 0.0, false, false), 50);
        // A press on the track moves the thumb to the pointer.
        assert_eq!(step(&mut ui, 25.0, true, true), 0);
        assert_eq!(step(&mut ui, 50.0, false, true), 25);
    }
}
