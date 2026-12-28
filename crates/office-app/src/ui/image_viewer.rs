//! An image in the complete window, with zoom.
use std::path::Path;
use std::sync::Arc;

use super::canvas::{self, Draw, Picture, Point, Rect};
use super::controls::ButtonKind;
use super::{GAP, Ui, columns};
use crate::preview::{Content, Pixels, Preview, Previewer};

const ZOOM_IN: &str = "+";
const ZOOM_OUT: &str = "-";
/// The complete image, but not larger than its pixels.
const FIT: &str = "Fit";
/// One pixel of the image is one pixel of the window.
const REAL: &str = "1:1";
pub const IMAGE: &str = "Image";
/// One click, or one step of the wheel.
const STEP: f32 = 1.25;
const LEAST: f32 = 0.25;
const MOST: f32 = 8.0;
/// "800%"
const PERCENT_COLUMNS: i32 = 4;

/// What the user sees of an image.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    /// `None` fits the image into the window, also after a resize.
    zoom: Option<f32>,
    /// The pixel of the image in the middle of the view. `None` is the middle of the image.
    center: Option<Point>,
}

/// The size of the image and the view of it.
#[derive(Clone, Copy, Debug)]
struct Space {
    image: (f32, f32),
    view: Rect,
}

impl Space {
    fn fit(&self) -> f32 {
        let (width, height) = self.image;
        let fit = (self.view.width / width).min(self.view.height / height);
        fit.clamp(f32::MIN_POSITIVE, 1.0)
    }
}

impl Look {
    fn scale(&self, space: &Space) -> f32 {
        self.zoom.unwrap_or_else(|| space.fit())
    }

    /// The image always covers the view, or it is in the middle of it.
    fn center(&self, space: &Space) -> Point {
        let scale = self.scale(space);
        let middle = Point::new(space.image.0 / 2.0, space.image.1 / 2.0);
        let center = self.center.unwrap_or(middle);
        let limit = |at: f32, size: f32, view: f32| {
            let half = view / scale / 2.0;
            if size <= 2.0 * half {
                size / 2.0
            } else {
                at.clamp(half, size - half)
            }
        };
        Point::new(
            limit(center.x, space.image.0, space.view.width),
            limit(center.y, space.image.1, space.view.height),
        )
    }

    fn target(&self, space: &Space) -> Rect {
        let (scale, center, middle) = (self.scale(space), self.center(space), space.view.center());
        Rect::new(
            (middle.x - center.x * scale).round(),
            (middle.y - center.y * scale).round(),
            space.image.0 * scale,
            space.image.1 * scale,
        )
    }

    /// The part of the image at `at` stays there.
    fn zoom_by(&mut self, factor: f32, at: Point, space: &Space) {
        let (old, center, fit) = (self.scale(space), self.center(space), space.fit());
        let mut new = (old * factor).clamp(LEAST.min(fit), MOST);
        // A step does not jump over the two useful sizes.
        let is_between = |stop: &f32| *stop > old.min(new) && *stop < old.max(new);
        let distance = |stop: &f32| (stop - old).abs();
        let stops = [fit, 1.0].into_iter().filter(is_between);
        new = stops
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .unwrap_or(new);
        let middle = space.view.center();
        let keep =
            |center: f32, at: f32, middle: f32| center + (at - middle) / old - (at - middle) / new;
        self.center = Some(Point::new(
            keep(center.x, at.x, middle.x),
            keep(center.y, at.y, middle.y),
        ));
        self.zoom = (new != fit).then_some(new);
        self.center = Some(self.center(space));
    }

    fn move_by(&mut self, x: f32, y: f32, space: &Space) {
        let (scale, center) = (self.scale(space), self.center(space));
        self.center = Some(Point::new(center.x - x / scale, center.y - y / scale));
        self.center = Some(self.center(space));
    }
}

#[derive(Debug)]
pub struct ImageViewer {
    look: Look,
    /// The last place of the pointer in a drag, and its click.
    drag: Option<(Point, u32)>,
    /// The preview of a large image has fewer pixels than the file.
    full: Previewer,
}

impl Default for ImageViewer {
    fn default() -> Self {
        Self {
            look: Look::default(),
            drag: None,
            full: Previewer::full(),
        }
    }
}

impl ImageViewer {
    pub fn is_loading(&self) -> bool {
        self.full.is_loading()
    }

    /// The buttons are at the right end of the header.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        name: &str,
        path: &Path,
        preview: &Preview,
        (header, area): (Rect, Rect),
    ) {
        let (Content::Image(small), Some((width, height))) = (&preview.content, preview.dimensions)
        else {
            return;
        };
        let view = area.shrink(ui.border as f32);
        if view.is_empty() {
            return;
        }
        let space = &Space {
            image: (width as f32, height as f32),
            view,
        };
        self.draw_header(ui, name, header, space);
        self.take_input(ui, space);

        ui.sunken(area, false);
        let target = self.look.target(space);
        let is_reduced = (small.width, small.height) != (width, height);
        let mut pixels = small;
        if is_reduced {
            let full = self.full.show(path, ui.clock.elapsed);
            // A large picture in a small place looks better with the pixels of the preview.
            if let Some(Content::Image(full)) = full.map(|full| &full.content)
                && target.width > small.width as f32
            {
                pixels = full;
            }
        }
        ui.begin_clip(view);
        draw_pixels(ui, pixels, target);
        ui.end_clip();
    }

    fn draw_header(&mut self, ui: &mut Ui, name: &str, header: Rect, space: &Space) {
        let (mut right, y) = (header.right(), header.y);
        let middle = space.view.center();
        let fit = space.fit();
        let is_fit = self.look.zoom.is_none();
        // At 100% both are the same.
        let label = if is_fit && fit < 1.0 { REAL } else { FIT };
        let area = ui.from_right(&mut right, y, label);
        if ui.button(label, "", area, !is_fit || fit < 1.0, ButtonKind::Plain) {
            self.look = Look {
                zoom: is_fit.then_some(1.0),
                center: None,
            };
        }
        let scale = self.look.scale(space);
        let area = ui.from_right(&mut right, y, ZOOM_IN);
        if ui.button(ZOOM_IN, "", area, scale < MOST, ButtonKind::Plain) {
            self.look.zoom_by(STEP, middle, space);
        }
        let percent = format!("{:.0}%", self.look.scale(space) * 100.0);
        let width = (PERCENT_COLUMNS * ui.cell) as f32;
        let used = (columns(&percent) * ui.cell) as f32;
        right -= width;
        let area = Rect {
            x: right + ((width - used) / 2.0).trunc(),
            width: used,
            ..area
        };
        let color = ui.theme.text;
        ui.label(&percent, area, color);
        right -= GAP as f32;
        let area = ui.from_right(&mut right, y, ZOOM_OUT);
        if ui.button(
            ZOOM_OUT,
            "",
            area,
            scale > LEAST.min(fit),
            ButtonKind::Plain,
        ) {
            self.look.zoom_by(1.0 / STEP, middle, space);
        }
        let title = Rect {
            width: right - header.x,
            ..header
        };
        let color = ui.theme.heading;
        ui.label(name, title, color);
    }

    fn take_input(&mut self, ui: &mut Ui, space: &Space) {
        if !ui.accept {
            self.drag = None;
            return;
        }
        // The character of a key does not depend on the layout of the keyboard.
        while let Some(c) = ui.input.take_character() {
            match c {
                '+' | '=' => self.look.zoom_by(STEP, space.view.center(), space),
                '-' => self.look.zoom_by(1.0 / STEP, space.view.center(), space),
                '0' => self.look = Look::default(),
                _ => {}
            }
        }
        let (mouse, presses) = (ui.input.mouse(), ui.input.presses());
        let wheel = ui.input.wheel();
        if wheel != 0.0 && ui.hovers(space.view) {
            self.look.zoom_by(STEP.powf(wheel), mouse, space);
        }
        if let Some((last, press)) = self.drag {
            if ui.input.button_down() && press == presses {
                self.look.move_by(mouse.x - last.x, mouse.y - last.y, space);
                self.drag = Some((mouse, press));
            } else {
                self.drag = None;
            }
        }
        if ui.input.clicked() && ui.hovers(space.view) {
            self.drag = Some((mouse, presses));
        }
    }
}

pub fn draw_pixels(ui: &mut Ui, pixels: &Arc<Pixels>, target: Rect) {
    ui.canvas.commands.push(Draw::Image {
        picture: Picture::Pixels(pixels.clone()),
        source: Rect::at(0, 0, pixels.width as i32, pixels.height as i32),
        target,
        tint: canvas::WHITE,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: Space = Space {
        image: (1000.0, 500.0),
        view: Rect::new(100.0, 50.0, 500.0, 400.0),
    };

    /// The pixel of the image at a place of the window.
    fn pixel(look: &Look, at: Point) -> Point {
        let (target, scale) = (look.target(&SPACE), look.scale(&SPACE));
        Point::new((at.x - target.x) / scale, (at.y - target.y) / scale)
    }

    #[test]
    fn the_image_fits_and_is_never_larger_than_its_pixels() {
        let look = Look::default();
        assert_eq!(look.target(&SPACE), Rect::new(100.0, 125.0, 500.0, 250.0));
        let small = Space {
            image: (100.0, 100.0),
            ..SPACE
        };
        assert_eq!(look.target(&small), Rect::new(300.0, 200.0, 100.0, 100.0));
    }

    #[test]
    fn a_zoom_keeps_the_place_at_the_pointer() {
        let mut look = Look {
            zoom: Some(2.0),
            center: None,
        };
        let at = Point::new(180.0, 300.0);
        let before = pixel(&look, at);
        look.zoom_by(STEP, at, &SPACE);
        let after = pixel(&look, at);
        assert_eq!(look.zoom, Some(2.5));
        assert!((before.x - after.x).abs() < 1.0 && (before.y - after.y).abs() < 1.0);
    }

    #[test]
    fn a_zoom_has_limits_and_stops_at_the_useful_sizes() {
        let mut look = Look::default();
        let at = SPACE.view.center();
        let mut seen = Vec::new();
        for _ in 0..20 {
            look.zoom_by(STEP, at, &SPACE);
            seen.push(look.scale(&SPACE));
        }
        assert!(seen.contains(&1.0), "{seen:?}");
        assert_eq!(look.zoom, Some(MOST));
        for _ in 0..40 {
            look.zoom_by(1.0 / STEP, at, &SPACE);
            seen.push(look.scale(&SPACE));
        }
        assert!(seen.contains(&SPACE.fit()), "{seen:?}");
        assert_eq!(look.zoom, Some(LEAST));
    }

    #[test]
    fn a_drag_stops_at_the_edge_of_the_image() {
        let mut look = Look {
            zoom: Some(1.0),
            center: None,
        };
        look.move_by(10.0, 10.0, &SPACE);
        // The height is larger than the view, too.
        assert_eq!(look.target(&SPACE), Rect::new(-140.0, 10.0, 1000.0, 500.0));
        look.move_by(5000.0, -5000.0, &SPACE);
        assert_eq!(look.target(&SPACE), Rect::new(100.0, -50.0, 1000.0, 500.0));
        // An image that fits stays in the middle.
        look.zoom = None;
        look.move_by(50.0, 50.0, &SPACE);
        assert_eq!(look.target(&SPACE), Rect::new(100.0, 125.0, 500.0, 250.0));
    }
}
