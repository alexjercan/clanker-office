//! The text, the boxes and the controls that all windows share. They write draw commands and read the
//! input of the frame.

pub mod approval;
pub mod banner;
pub mod bubble;
pub mod canvas;
pub mod cards;
pub mod chain;
pub mod chat;
pub mod clock;
pub mod command;
pub mod composer;
pub mod computer;
pub mod controls;
pub mod dialog;
pub mod directory;
pub mod document;
pub mod editor;
pub mod feedback;
pub mod files;
pub mod form;
pub mod frame;
pub mod git;
pub mod graph;
pub mod history;
pub mod image_viewer;
pub mod inspector;
pub mod jobs;
pub mod load;
pub mod lounge;
pub mod mails;
pub mod markdown;
pub mod menu;
pub mod microphone;
pub mod notice;
pub mod paper;
pub mod picker;
pub mod player;
pub mod prop;
pub mod question;
pub mod refs;
pub mod scroll;
pub mod selection;
pub mod settings;
pub mod tags;
pub mod tickets;
pub mod timeline;
pub mod toast;
pub mod todos;
pub mod tooltip;
pub mod utilization;
pub mod video_viewer;
pub mod work;

use std::path::PathBuf;

use office_core::theme::ThemeColors;
use office_sim::cues::WindowCues;
use office_sim::map::Area;

use crate::assets::{ICON_SIZE, Sheet};
use crate::input::Input;
use crate::preview::Pasted;
use crate::sound::{Heard, Track};
use canvas::{BLACK, Canvas, Color, Draw, Picture, Point, Rect, Shade};
use clock::Clock;
use controls::Control;
use frame::WindowId;
use markdown::{Glyph, RowStart, Rows, Style as TextStyle};
use microphone::Microphone;
use refs::Reference;
use selection::Selection;
use tooltip::Tooltip;

pub const PAD: i32 = 8;
/// The smallest distance to the edge of the window.
pub const MARGIN: i32 = 8;
/// The space between two controls.
pub const GAP: i32 = 6;
/// The border width at 1x.
pub const BORDER: i32 = 2;

const TEXT_SIZE: i32 = 16;
/// More for each step of the room scale.
const TEXT_SIZE_STEP: i32 = 4;
const TEXT_SIZE_MAX: i32 = 28;
const TEXT_LEADING: i32 = 5;
const FADE_RATE: f32 = 8.0;
const ELLIPSIS: &str = "...";
/// The case around a screen, in borders.
const CASE_RIM: i32 = 6;
const CASE_DIM: f32 = 0.6;
const VENT_COUNT: i32 = 3;
const LED_GLOW: f32 = 0.35;
const SCANLINE_STEP: i32 = 3;

/// The colors of a text field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldColors {
    pub text: Color,
    pub muted: Color,
    pub disabled: Color,
    pub caret: Color,
    /// The selection fades between these two.
    pub selection: Color,
    pub selection_strong: Color,
    /// The text on the strong color.
    pub selected_text: Color,
}

impl FieldColors {
    pub fn of(theme: &ThemeColors) -> Self {
        Self {
            text: theme.text,
            muted: theme.muted,
            disabled: theme.border,
            caret: theme.border_active,
            selection: theme.accent,
            selection_strong: theme.primary,
            selected_text: theme.primary_text,
        }
    }
}

/// The size of the text at a scale of the room.
pub fn text_size(room_scale: i32) -> i32 {
    (TEXT_SIZE + (room_scale - 1) * TEXT_SIZE_STEP).min(TEXT_SIZE_MAX)
}

/// The window in this frame.
#[derive(Clone, Debug)]
pub struct Screen {
    pub width: i32,
    pub height: i32,
    /// The whole scale of the room.
    pub scale: i32,
    /// The width of one character. All have the same width.
    pub cell: i32,
}

/// A CRT computer: the case and its screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Case {
    pub outer: Rect,
    pub screen: Rect,
}

#[derive(Debug, Default)]
pub struct Ui {
    pub canvas: Canvas,
    pub input: Input,
    pub clock: Clock,
    pub theme: ThemeColors,
    pub field: FieldColors,
    pub chips: refs::ChipColors,
    pub cues: WindowCues,
    pub width: i32,
    pub height: i32,
    /// Compared with the text at 1x.
    pub scale: f32,
    pub size: i32,
    pub line: i32,
    pub cell: i32,
    pub border: i32,
    /// The step of a fade in this frame.
    pub fade_step: f32,
    /// The height of the tabs above the room.
    pub top: i32,
    /// The window that draws now. The room and the windows over all others have none.
    pub window: Option<WindowId>,
    /// The window that draws now has the keyboard.
    pub has_keys: bool,
    /// The controls take the input of this frame.
    pub accept: bool,
    /// The visible part of the controls that follow. The last one is the smallest.
    clips: Vec<Rect>,
    /// The visible controls that accept a click, for tests.
    pub controls: Vec<Control>,
    /// The text of the clipboard, if `Input::wants_paste` is true.
    pub clipboard: Option<String>,
    /// The text that the frame copied to the clipboard.
    pub copied: Option<String>,
    /// The file that the desktop must open in its default application.
    pub opened: Option<PathBuf>,
    /// The web page that the desktop must open in the browser.
    pub browsed: Option<String>,
    /// The sound of a file that plays, or waits at its place. Without it, the player stops.
    pub listens: Option<Track>,
    /// The place of this sound. The window sets it before the frame.
    pub heard: Option<Heard>,
    pub microphone: Microphone,
    pub selection: Selection,
    /// The card of the reference at the pointer. It is in front of all windows.
    pub card: Tooltip,
    /// The reference that the user clicked. Its window opens.
    pub follows: Option<Reference>,
    /// A visible editor can use an image of the clipboard. The window reads it for the next frame.
    pub takes_images: bool,
    /// An image that another thread took from the clipboard.
    pub pasted: Option<Pasted>,
    /// The window must make a picture of what it showed before this frame.
    pub wants_shot: bool,
    /// This picture, or its error. Another thread makes the file, so it comes some frames later.
    pub shot: Option<Result<Pasted, String>>,
}

impl Ui {
    /// Call at the start of each frame, after `Input::begin_frame`.
    pub fn begin(&mut self, screen: &Screen, clock: Clock, theme: &ThemeColors) {
        self.canvas.clear();
        self.controls.clear();
        self.opened = None;
        self.browsed = None;
        self.listens = None;
        self.card = Tooltip::default();
        self.follows = None;
        self.takes_images = false;
        self.wants_shot = false;
        self.top = 0;
        self.window = None;
        self.has_keys = true;
        self.accept = true;
        self.clips.clear();
        self.width = screen.width;
        self.height = screen.height;
        self.size = text_size(screen.scale);
        self.canvas.text_size = self.size;
        self.scale = self.size as f32 / TEXT_SIZE as f32;
        self.line = self.size + TEXT_LEADING;
        self.cell = screen.cell.max(1);
        self.border = BORDER * screen.scale;
        self.fade_step = clock.delta * FADE_RATE;
        let input = &mut self.input;
        self.copied = self.selection.begin(input, clock.elapsed, self.scale);
        self.clock = clock;
        if self.theme != *theme {
            self.theme = theme.clone();
        }
        self.field = FieldColors::of(theme);
        self.chips = refs::ChipColors::of(theme);
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        self.canvas.fill(area, color);
    }

    pub fn outline(&mut self, area: Rect, width: i32, color: Color) {
        self.canvas.commands.push(Draw::Outline {
            area,
            width: width as f32,
            color,
        });
    }

    pub fn glyph(&mut self, glyph: char, x: i32, y: i32, color: Color) {
        let at = Point::new(x as f32, y as f32);
        self.canvas.commands.push(Draw::Glyph { glyph, at, color });
    }

    /// Draw one frame of a sheet in an area.
    pub fn image(&mut self, sheet: Sheet, frame: usize, target: Rect) {
        let info = sheet.info();
        self.canvas.commands.push(Draw::Image {
            picture: Picture::Sheet(sheet),
            source: Rect::at(frame as i32 * info.width, 0, info.width, info.height),
            target,
            tint: canvas::WHITE,
        });
    }

    /// A box without its corner pixels, in the style of the room.
    pub fn bordered(&mut self, area: Rect, border: Color, fill: Color) {
        let b = self.border as f32;
        let Rect {
            x,
            y,
            width,
            height,
        } = area;
        self.fill(Rect::new(x + b, y, width - 2.0 * b, height), border);
        self.fill(Rect::new(x, y + b, width, height - 2.0 * b), border);
        self.fill(area.shrink(b), fill);
    }

    /// A box with the screen color of the theme.
    pub fn panel(&mut self, area: Rect, border: Color) {
        self.bordered(area, border, self.theme.screen);
    }

    /// A box with a light edge at the top left and a dark edge at the bottom right.
    fn bevel(&mut self, area: Rect, fill: Color, light: Color, dark: Color) {
        let b = self.border as f32;
        self.fill(area, dark);
        self.fill(
            Rect::new(area.x, area.y, area.width - b, area.height - b),
            light,
        );
        self.fill(area.shrink(b), fill);
    }

    /// Dim the room and draw a CRT computer in the center. The screen has the given size, or less in a
    /// small window. The label is on the case below the screen.
    pub fn case(&mut self, label: &str, width: i32, height: i32) -> Case {
        let (b, line) = (self.border, self.line);
        let rim = CASE_RIM * b;
        let chin = line + 2 * b;
        let width = width.min(self.width - 2 * MARGIN - 2 * rim);
        let height = height.min(self.height - 2 * MARGIN - 2 * rim - chin);
        let outer = Rect::at(
            (self.width - width) / 2 - rim,
            (self.height - height - chin) / 2 - rim,
            width + 2 * rim,
            height + 2 * rim + chin,
        );
        self.fill(
            Rect::at(0, 0, self.width, self.height),
            BLACK.fade(CASE_DIM),
        );
        self.case_at(label, outer)
    }

    /// The width and the height that a case adds to its screen.
    pub fn case_frame(&self) -> (i32, i32) {
        let rim = 2 * CASE_RIM * self.border;
        (rim, rim + self.line + 2 * self.border)
    }

    /// A CRT computer that covers an area.
    pub fn case_at(&mut self, label: &str, outer: Rect) -> Case {
        let theme = self.theme.clone();
        let (b, line) = (self.border, self.line);
        let rim = CASE_RIM * b;
        let chin = line + 2 * b;
        let width = outer.width as i32 - 2 * rim;
        let screen = Rect::new(
            outer.x + rim as f32,
            outer.y + rim as f32,
            width as f32,
            outer.height - (2 * rim + chin) as f32,
        );
        self.panel(outer, theme.casing_shadow);
        self.bevel(
            outer.shrink(b as f32),
            theme.casing,
            theme.casing_light,
            theme.casing_dark,
        );
        self.panel(screen.shrink(-3.0 * b as f32), theme.bezel_inner);
        self.fill(screen.shrink(-2.0 * b as f32), theme.bezel);
        self.fill(screen.shrink(-b as f32), theme.border);
        self.fill(screen, theme.screen);

        // The chin has the label, the vents, and the lamp.
        let middle = screen.bottom() as i32 + 3 * b + (chin + 2 * b) / 2;
        let right = screen.x as i32 + width;
        self.text(
            label,
            screen.x as i32,
            middle - line / 2,
            width / self.cell / 2,
            theme.casing_shadow,
        );
        let led = Rect::at(right - 5 * b, middle - b, 5 * b, 3 * b);
        self.fill(led.shrink(-b as f32), theme.led.fade(LED_GLOW));
        self.fill(led, theme.bezel_inner);
        self.fill(led.shrink(b as f32 / 2.0), theme.led);
        for i in 0..VENT_COUNT {
            let x = led.x as i32 - 4 * b - (i + 1) * 9 * b;
            self.fill(Rect::at(x, middle - b, 7 * b, 2 * b), theme.casing_dark);
            self.fill(Rect::at(x, middle + b, 7 * b, b / 2), theme.casing_light);
        }
        Case { outer, screen }
    }

    /// Draw last, over the content of a screen.
    pub fn scanlines(&mut self, screen: Rect) {
        let thickness = self.border / BORDER;
        let mut y = screen.y as i32;
        while (y as f32) < screen.bottom() {
            let line = Rect::at(screen.x as i32, y, screen.width as i32, thickness);
            self.fill(line, self.theme.scanline);
            y += SCANLINE_STEP * thickness;
        }
    }

    fn row(&mut self, text: &str, x: i32, y: i32, columns: i32, color: Color) {
        let y = y + (self.line - self.size) / 2;
        for (i, c) in text.chars().take(columns.max(0) as usize).enumerate() {
            let c = if c < ' ' { ' ' } else { c };
            self.glyph(c, x + i as i32 * self.cell, y, color);
        }
    }

    /// Draw one line and cut it with "..." after a number of columns.
    pub fn text(&mut self, text: &str, x: i32, y: i32, columns: i32, color: Color) {
        if self::columns(text) <= columns {
            self.row(text, x, y, columns, color);
            return;
        }
        let kept = columns - ELLIPSIS.len() as i32;
        if kept >= 0 {
            self.row(text, x, y, kept, color);
            self.row(
                ELLIPSIS,
                x + kept * self.cell,
                y,
                ELLIPSIS.len() as i32,
                color,
            );
        }
    }

    /// Break lines at spaces. The last row of a limit has the rest of the text, cut to the width.
    fn wrap<'a>(&self, text: &'a str, width: i32, limit: Option<usize>) -> Vec<&'a str> {
        let columns = (width / self.cell).max(1) as usize;
        let mut rows = Vec::new();
        let mut rest = text;
        loop {
            if limit == Some(rows.len() + 1) {
                rows.push(rest);
                return rows;
            }
            let mut space = None;
            let mut end = rest.len();
            for (column, (at, c)) in rest.char_indices().enumerate() {
                if c == '\n' || column == columns {
                    end = at;
                    break;
                }
                if c == ' ' {
                    space = Some(at);
                }
            }
            let next = rest[end..].chars().next();
            if next.is_some_and(|c| c != '\n' && c != ' ')
                && let Some(space) = space.filter(|space| *space > 0)
            {
                end = space;
            }
            rows.push(&rest[..end]);
            rest = &rest[end..];
            rest = rest.strip_prefix([' ', '\n']).unwrap_or(rest);
            if rest.is_empty() {
                return rows;
            }
        }
    }

    /// The height of text in rows of a width in pixels. A limit of rows cuts a longer text.
    pub fn text_height(&self, text: &str, width: i32, limit: Option<usize>) -> i32 {
        self.wrap(text, width, limit).len() as i32 * self.line
    }

    /// The number of rows of a text in a width in pixels.
    pub fn row_count(&self, text: &str, width: i32) -> i32 {
        self.wrap(text, width, None).len() as i32
    }

    /// Draw text in rows of another height.
    pub fn rows_at(&mut self, text: &str, at: Point, width: i32, height: i32, color: Color) {
        let columns = (width / self.cell).max(1);
        let y = at.y as i32 + (height - self.line) / 2;
        for (i, row) in self.wrap(text, width, None).into_iter().enumerate() {
            self.text(row, at.x as i32, y + i as i32 * height, columns, color);
        }
    }

    /// Draw text in rows. With a limit of rows, "..." replaces the end of a longer text.
    pub fn paragraph(
        &mut self,
        text: &str,
        (x, y): (i32, i32),
        width: i32,
        limit: Option<usize>,
        color: Color,
    ) {
        let columns = (width / self.cell).max(1);
        for (i, row) in self.wrap(text, width, limit).into_iter().enumerate() {
            self.text(row, x, y + i as i32 * self.line, columns, color);
        }
    }

    /// A text without marks in rows, broken at spaces, so that the user can select it.
    pub fn text_rows(&self, text: &str, width: i32) -> Rows {
        let mut rows = Rows::default();
        let mut last = 0;
        for (row, part) in self.wrap(text, width, None).into_iter().enumerate() {
            let start = part.as_ptr() as usize - text.as_ptr() as usize;
            let between = &text[last..start];
            if row > 0 && between != "\n" {
                let spaces = between.len();
                rows.set_start(row, RowStart::Wrapped { spaces });
            }
            last = start + part.len();
            let glyphs = part.chars().enumerate().map(|(column, c)| Glyph {
                c: if c < ' ' { ' ' } else { c },
                row,
                column,
                style: TextStyle::default(),
            });
            rows.glyphs.extend(glyphs);
            rows.count += 1;
        }
        rows
    }

    pub fn button_width(&self, label: &str) -> i32 {
        (columns(label) + 2) * self.cell
    }

    pub fn button_height(&self) -> i32 {
        self.line + 2 * self.border
    }

    /// The place of an icon in the middle of the height of a row.
    pub fn icon_area(&self, x: f32, row: Rect) -> Rect {
        let size = self.icon_size();
        let top = row.y + ((row.height as i32 - size) / 2) as f32;
        Rect::new(x.trunc(), top, size as f32, size as f32)
    }

    /// The size of a 16-pixel icon next to text. Pixel art keeps whole pixels.
    pub fn icon_size(&self) -> i32 {
        ICON_SIZE * (self.line / ICON_SIZE).max(1)
    }

    /// The pointer is on something that takes a click. It gives the hover sound.
    pub fn point(&mut self, area: Rect) {
        self.cues.point(Area {
            x: area.x as i32,
            y: area.y as i32,
            width: area.width as i32,
            height: area.height as i32,
        });
    }
}

/// The number of characters of a line.
pub fn columns(text: &str) -> i32 {
    text.chars().count() as i32
}

/// Move a value to a target, but not more than a step.
pub fn approach(value: f32, target: f32, step: f32) -> f32 {
    if (target - value).abs() <= step {
        target
    } else {
        value + step.copysign(target - value)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A window of 960 x 512 at 1x.
    pub fn ui() -> Ui {
        let mut ui = Ui::default();
        frame(&mut ui);
        ui
    }

    pub fn frame(ui: &mut Ui) {
        let screen = Screen {
            width: 960,
            height: 512,
            scale: 1,
            cell: 8,
        };
        ui.input.begin_frame();
        let theme = ui.theme.clone();
        ui.begin(&screen, ui.clock.clone(), &theme);
    }

    #[test]
    fn long_text_ends_with_dots() {
        let mut ui = ui();
        ui.text("Hello world", 0, 0, 8, BLACK);
        assert_eq!(ui.canvas.text(), "Hello...");
        ui.canvas.clear();
        ui.text("Hello world", 0, 0, 2, BLACK);
        assert_eq!(ui.canvas.text(), "");
        ui.text("Hello", 0, 0, 5, BLACK);
        assert_eq!(ui.canvas.text(), "Hello");
    }

    #[test]
    fn rows_break_at_spaces() {
        let ui = ui();
        let wrap = |text, columns, limit| ui.wrap(text, columns * 8, limit);
        assert_eq!(wrap("one two three", 7, None), ["one two", "three"]);
        assert_eq!(wrap("one two three", 8, None), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh", 3, None), ["abc", "def", "gh"]);
        assert_eq!(wrap("a\n\nb", 9, None), ["a", "", "b"]);
        assert_eq!(wrap("a\n", 9, None), ["a"]);
        assert_eq!(wrap("", 9, None), [""]);
        assert_eq!(wrap("one two three", 7, Some(1)), ["one two three"]);
        assert_eq!(wrap("one", 7, Some(2)), ["one"]);
    }

    #[test]
    fn the_text_grows_with_the_room() {
        assert_eq!([1, 2, 4, 9].map(text_size), [16, 20, 28, 28]);
    }

    #[test]
    fn a_case_fits_in_a_small_window() {
        let mut ui = ui();
        let case = ui.case("DESK 1", 5000, 5000);
        assert_eq!(case.outer.x, MARGIN as f32);
        assert!(case.outer.bottom() <= (512 - MARGIN) as f32 + 1.0);
        let small = ui.case("DESK 1", 300, 200);
        assert_eq!((small.screen.width, small.screen.height), (300.0, 200.0));
    }

    #[test]
    fn a_fade_stops_at_its_target() {
        assert_eq!(approach(0.0, 1.0, 0.25), 0.25);
        assert_eq!(approach(0.9, 1.0, 0.25), 1.0);
        assert_eq!(approach(1.0, 0.45, 0.25), 0.75);
    }
}
