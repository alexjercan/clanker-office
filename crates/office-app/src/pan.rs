//! A window that is smaller than the room shows a part of it. The room slides while the mouse is near
//! an edge of the window that hides something.

use office_sim::map::View;

use crate::ui::Ui;

/// The distance from the edge of the window.
const EDGE: f32 = 48.0;
/// Pixels in a second.
const SPEED: f32 = 480.0;

#[derive(Debug, Default)]
pub struct Pan {
    /// The distance from the center.
    x: f32,
    y: f32,
    pub is_moving: bool,
}

/// The direction in which the room slides: the left edge brings the left side of the room.
fn direction(mouse: f32, size: f32) -> f32 {
    if mouse < EDGE {
        1.0
    } else if mouse >= size - EDGE {
        -1.0
    } else {
        0.0
    }
}

impl Pan {
    /// `is_free`: no window or bubble uses the mouse.
    pub fn update(&mut self, ui: &Ui, is_free: bool) -> View {
        let (width, height) = (ui.width, ui.height);
        let center = View::fit(width, height);
        let old = center.moved(width, height, self.x as i32, self.y as i32);
        let mouse = ui.input.mouse();
        let (right, bottom) = (width as f32, height as f32);
        let is_inside = (0.0..right).contains(&mouse.x) && (0.0..bottom).contains(&mouse.y);
        if is_free && is_inside && ui.input.has_mouse() {
            let step = SPEED * ui.clock.delta;
            self.x += direction(mouse.x, right) * step;
            self.y += direction(mouse.y, bottom) * step;
        }
        let view = center.moved(width, height, self.x as i32, self.y as i32);
        // Behind the edge of the room, the distance must not grow.
        if view.x != center.x + self.x as i32 {
            self.x = (view.x - center.x) as f32;
        }
        if view.y != center.y + self.y as i32 {
            self.y = (view.y - center.y) as f32;
        }
        self.is_moving = view != old;
        view
    }
}
