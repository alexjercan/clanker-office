//! What a frame shows, as a list of draw commands. Only the renderer needs Raylib, so a test can read
//! the list, and a frame that shows the same as the last one is not drawn again.

use std::path::PathBuf;
use std::sync::Arc;

pub use office_core::theme::Rgba as Color;
use office_sim::map::Area;

use crate::assets::Sheet;
use crate::preview::Pixels;

pub const WHITE: Color = rgb(255, 255, 255);
pub const BLACK: Color = rgb(0, 0, 0);

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

/// Color changes with the same rounding as Raylib.
pub trait Shade {
    /// Set the alpha, from 0 to 1.
    fn fade(self, alpha: f32) -> Self;
    /// Lighter with a positive factor, darker with a negative one.
    fn brightness(self, factor: f32) -> Self;
    fn mix(self, other: Self, factor: f32) -> Self;
}

impl Shade for Color {
    fn fade(self, alpha: f32) -> Self {
        Self {
            a: (255.0 * alpha.clamp(0.0, 1.0)) as u8,
            ..self
        }
    }

    fn brightness(self, factor: f32) -> Self {
        let factor = factor.clamp(-1.0, 1.0);
        let change = |value: u8| {
            let value = f32::from(value);
            if factor < 0.0 {
                (value * (1.0 + factor)) as u8
            } else {
                ((255.0 - value) * factor + value) as u8
            }
        };
        Self {
            r: change(self.r),
            g: change(self.g),
            b: change(self.b),
            a: self.a,
        }
    }

    fn mix(self, other: Self, factor: f32) -> Self {
        let factor = factor.clamp(0.0, 1.0);
        let mix =
            |from: u8, to: u8| ((1.0 - factor) * f32::from(from) + factor * f32::from(to)) as u8;
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// An area of the window, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn at(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::new(x as f32, y as f32, width as f32, height as f32)
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    /// The common part. It is empty if there is none.
    pub fn common(&self, other: &Self) -> Self {
        if !self.overlaps(other) {
            return Self::default();
        }
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self::new(
            x,
            y,
            self.right().min(other.right()) - x,
            self.bottom().min(other.bottom()) - y,
        )
    }

    /// A smaller area with the same center. A negative number makes it larger.
    pub fn shrink(&self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.width - 2.0 * by,
            self.height - 2.0 * by,
        )
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

impl From<Area> for Rect {
    fn from(area: Area) -> Self {
        Self::at(area.x, area.y, area.width, area.height)
    }
}

/// The pixels of a picture that a command shows. A file always shows all of its pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Sheet(Sheet),
    /// A picture of a project. The renderer loads it in the background.
    File(PathBuf),
    Pixels(Arc<Pixels>),
}

/// One light on the light layer, in room pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Lamp {
    Glow {
        sheet: Sheet,
        x: i32,
        y: i32,
        strength: Color,
    },
    Box {
        area: Area,
        strength: Color,
    },
    Disc {
        x: i32,
        y: i32,
        radius: i32,
        strength: Color,
    },
}

/// The light of the whole room. The renderer multiplies the room by it.
#[derive(Clone, Debug, PartialEq)]
pub struct LightLayer {
    pub tint: Color,
    pub lamps: Vec<Lamp>,
    pub target: Rect,
}

/// A turned box with a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub text: &'static str,
    /// The size of the text, and the space between two letters.
    pub size: i32,
    pub spacing: i32,
    pub center: Point,
    pub width: f32,
    pub height: f32,
    pub border: f32,
    /// The size of the whole stamp. At rest it is 1.
    pub scale: f32,
    /// In degrees, clockwise.
    pub angle: f32,
    pub fill: Color,
    pub edge: Color,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Fill {
        area: Rect,
        color: Color,
    },
    Outline {
        area: Rect,
        width: f32,
        color: Color,
    },
    Line {
        from: Point,
        to: Point,
        width: f32,
        color: Color,
    },
    Glyph {
        glyph: char,
        at: Point,
        color: Color,
    },
    Image {
        picture: Picture,
        source: Rect,
        target: Rect,
        tint: Color,
    },
    /// All commands after this one show only inside of the area. `None` ends it.
    Clip(Option<Rect>),
    Light(LightLayer),
    Stamp(Stamp),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Canvas {
    pub commands: Vec<Draw>,
    pub text_size: i32,
    clips: Vec<Rect>,
}

impl Canvas {
    pub fn clear(&mut self) {
        debug_assert!(self.clips.is_empty(), "each clip has an end");
        self.commands.clear();
        self.clips.clear();
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        if !area.is_empty() {
            self.commands.push(Draw::Fill { area, color });
        }
    }

    pub fn stamp(&mut self, stamp: Stamp) {
        self.commands.push(Draw::Stamp(stamp));
    }

    /// Show the next commands only in this part of the current clip.
    pub fn begin_clip(&mut self, area: Rect) {
        let area = self.clips.last().map_or(area, |outer| outer.common(&area));
        self.clips.push(area);
        self.commands.push(Draw::Clip(Some(area)));
    }

    pub fn end_clip(&mut self) {
        self.clips.pop();
        self.commands.push(Draw::Clip(self.clips.last().copied()));
    }

    /// The texts of the frame, for tests: one line for each run of glyphs on a row.
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut last: Option<Point> = None;
        for command in &self.commands {
            let (glyph, at) = match command {
                Draw::Glyph { glyph, at, .. } => (glyph, at),
                Draw::Stamp(stamp) => {
                    text.push('\n');
                    text.push_str(stamp.text);
                    last = None;
                    continue;
                }
                _ => continue,
            };
            if last.is_some_and(|last| last.y != at.y || at.x < last.x) {
                text.push('\n');
            }
            text.push(*glyph);
            last = Some(*at);
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_round_as_in_raylib() {
        let color = rgb(100, 200, 0);
        assert_eq!(color.fade(0.5).a, 127);
        assert_eq!(color.fade(2.0).a, 255);
        assert_eq!(color.brightness(0.12), rgb(118, 206, 30));
        assert_eq!(color.brightness(-0.35), rgb(65, 130, 0));
        assert_eq!(color.mix(rgb(200, 0, 0), 0.25), rgb(125, 150, 0));
    }

    #[test]
    fn an_inner_clip_stays_in_the_outer_one() {
        let mut canvas = Canvas::default();
        canvas.begin_clip(Rect::at(0, 0, 10, 10));
        canvas.begin_clip(Rect::at(5, 5, 10, 10));
        canvas.end_clip();
        canvas.end_clip();
        assert_eq!(
            canvas.commands,
            [
                Draw::Clip(Some(Rect::at(0, 0, 10, 10))),
                Draw::Clip(Some(Rect::at(5, 5, 5, 5))),
                Draw::Clip(Some(Rect::at(0, 0, 10, 10))),
                Draw::Clip(None),
            ]
        );
    }

    #[test]
    fn areas_have_a_common_part() {
        let area = Rect::at(0, 0, 10, 10);
        assert!(area.common(&Rect::at(10, 0, 5, 5)).is_empty());
        assert_eq!(area.common(&Rect::at(8, -2, 5, 5)), Rect::at(8, 0, 2, 3));
        assert!(area.contains(Point::new(0.0, 9.5)));
        assert!(!area.contains(Point::new(10.0, 0.0)));
    }
}
