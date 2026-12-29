//! The frame of a window in the room, the tabs of a small office, and the signs of a recording.

use super::canvas::{BLACK, Point, Rect, Shade};
use super::controls::ButtonKind;
use super::{Case, GAP, MARGIN, PAD, Ui, columns};

pub const CLOSE: &str = "X";
/// The controls of the sign that shows in each window. The names are only for tests.
pub const SHOW_RECORDING: &str = "REC";
pub const STOP_RECORDING: &str = "Stop recording";
pub const SHOW: &str = "Show";
pub const STOP: &str = "Stop";
const ROOM: &str = "Room";
/// The shadow of a window, in borders.
const SHADOW: i32 = 2;
const SHADOW_ALPHA: f32 = 0.35;
/// The space at each side of a title, in cells.
const TITLE_PAD: i32 = 1;

/// One open window. The number tells the order of opening.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WindowId(pub u32);

/// The window of a recording and its time.
#[derive(Clone, Copy, Debug)]
pub struct Recording<'a> {
    pub title: &'a str,
    pub seconds: f64,
}

impl Recording<'_> {
    fn time(&self) -> String {
        let seconds = self.seconds as i64;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// A click on the sign of the recording, or in the question about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingClick {
    Show,
    Stop,
}

/// One tab of a small office.
#[derive(Clone, Copy, Debug)]
pub struct Tab<'a> {
    pub title: &'a str,
    pub is_open: bool,
    pub records: bool,
}

/// A click on the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabClick {
    Room,
    Window(usize),
    Close,
}

impl Ui {
    /// The height of a title, and of the tabs.
    pub fn title_height(&self) -> i32 {
        self.line + 3 * self.border
    }

    /// The width and the height that a window adds to its screen.
    pub fn window_frame(&self) -> (i32, i32) {
        let side = 2 * self.border;
        (2 * side, self.title_height() + side)
    }

    /// Draw the frame of a window. Returns true for a click on its X.
    pub fn window_case(
        &mut self,
        title: &str,
        outer: Rect,
        has_focus: bool,
        recording: Option<Recording>,
    ) -> (Case, bool) {
        let theme = self.theme.clone();
        let (b, bar) = (self.border, self.title_height());
        let away = (SHADOW * b) as f32;
        let shadow = Rect {
            x: outer.x + away,
            y: outer.y + away,
            ..outer
        };
        self.fill(shadow, BLACK.fade(SHADOW_ALPHA));
        let (edge, casing) = if has_focus {
            (theme.border_active, theme.casing)
        } else {
            (theme.casing_shadow, theme.casing_dark)
        };
        self.fill(outer, edge);
        self.fill(outer.shrink(b as f32), casing);
        let side = 2 * b;
        let screen = Rect::new(
            outer.x + side as f32,
            outer.y + bar as f32,
            outer.width - (2 * side) as f32,
            outer.height - (bar + side) as f32,
        );
        self.fill(screen.shrink(-b as f32), theme.bezel);
        self.fill(screen, theme.screen);

        let row = Rect::at(
            outer.x as i32 + b,
            outer.y as i32 + b,
            outer.width as i32 - side,
            self.line,
        );
        let mut right = row.right() - b as f32;
        let closes = self.close_button(&mut right, row);
        if let Some(recording) = recording {
            let text = format!("REC {}", recording.time());
            let width = ((columns(&text) + 3) * self.cell) as f32;
            let sign = Rect {
                x: right - width,
                width,
                ..row
            };
            self.fill(sign, theme.danger_solid);
            self.recording_label(&text, sign);
            right = sign.x - GAP as f32;
        }
        let x = row.x + (TITLE_PAD * self.cell) as f32;
        let place = Rect {
            x,
            width: right - x,
            ..row
        };
        self.label(title, place, theme.casing_shadow);
        (Case { outer, screen }, closes)
    }

    /// A window of a small office. Its title is a tab.
    pub fn small_window_case(&mut self, outer: Rect) -> Case {
        let b = self.border as f32;
        let bezel = self.theme.bezel;
        self.fill(outer, bezel);
        let screen = outer.shrink(b);
        let color = self.theme.screen;
        self.fill(screen, color);
        Case { outer, screen }
    }

    fn close_button(&mut self, right: &mut f32, row: Rect) -> bool {
        let width = self.button_width(CLOSE) as f32;
        let area = Rect {
            x: *right - width,
            width,
            ..row
        };
        *right = area.x - GAP as f32;
        self.button(CLOSE, "", area, true, ButtonKind::Plain)
    }

    /// The place of a new window: the middle of the office, or of the part below the tabs.
    pub fn middle(&self, (width, height): (i32, i32)) -> Point {
        let x = (self.width - width) / 2;
        let y = self.top + (self.height - self.top - height) / 2;
        Point::new(x as f32, y as f32)
    }

    /// The part of a title that moves the window.
    pub fn window_grip(&self, outer: Rect) -> Rect {
        let close = (self.button_width(CLOSE) + 2 * self.border) as f32;
        Rect {
            width: outer.width - close,
            height: self.title_height() as f32,
            ..outer
        }
    }

    fn lamp(&mut self, x: f32, row: Rect) {
        let size = (self.cell + self.border) as f32;
        let y = row.y + ((row.height - size) / 2.0).trunc();
        let lamp = Rect::new(x, y, size, size);
        let theme = &self.theme;
        let (border, fill) = (theme.primary_text, theme.danger_border);
        self.bordered(lamp, border, fill);
    }

    /// A lamp and a text on the red of a recording.
    fn recording_label(&mut self, text: &str, area: Rect) {
        let half = (self.cell / 2) as f32;
        self.lamp(area.x + half, area);
        let x = area.x + (2 * self.cell) as f32 + half;
        let place = Rect {
            x,
            width: area.right() - x,
            ..area
        };
        let color = self.theme.primary_text;
        self.label(text, place, color);
    }

    /// The width of the sign of a recording.
    pub fn recording_sign_width(&self, recording: &Recording) -> i32 {
        let text = 5 + columns(recording.title) + 1 + columns(&recording.time());
        (text + 4) * self.cell + self.title_height()
    }

    /// The sign that shows while a window records. A click on the name shows the window.
    pub fn recording_sign(&mut self, recording: &Recording, area: Rect) -> Option<RecordingClick> {
        let theme = &self.theme;
        let (border, fill) = (theme.danger_border, theme.danger_solid);
        self.bordered(area, border, fill);
        let stop = Rect {
            x: area.right() - area.height,
            width: area.height,
            ..area
        };
        let name = Rect {
            width: area.width - area.height,
            ..area
        };
        let color = self.theme.primary_text;
        self.recording_label(
            &format!("REC: {} {}", recording.title, recording.time()),
            name,
        );
        let square = self.cell as f32;
        let center = stop.center();
        let at = Point::new(
            (center.x - square / 2.0).trunc(),
            (center.y - square / 2.0).trunc(),
        );
        self.fill(Rect::new(at.x, at.y, square, square), color);
        if self.is_clicked(STOP_RECORDING, "", stop) {
            return Some(RecordingClick::Stop);
        }
        self.is_clicked(SHOW_RECORDING, recording.title, name)
            .then_some(RecordingClick::Show)
    }

    /// The place of the question about the open recording: above a button, or at the bottom right.
    pub fn recording_box(&self, recording: &Recording, near: Option<Rect>) -> Rect {
        let text = columns("Recording in ") + columns(recording.title);
        let buttons = self.button_width(SHOW) + self.button_width(STOP) + 2 * GAP;
        let width = (text + 4) * self.cell + buttons + PAD;
        let height = self.button_height() + PAD;
        let (right, bottom) = near.map_or((self.width - MARGIN, self.height - MARGIN), |near| {
            (near.right() as i32, near.y as i32 - GAP)
        });
        let x = (right - width).min(self.width - MARGIN - width);
        let y = (bottom - height).min(self.height - MARGIN - height);
        Rect::at(x.max(MARGIN), y.max(MARGIN), width, height)
    }

    /// Another window wants the microphone.
    pub fn recording_question(&mut self, title: &str, area: Rect) -> Option<RecordingClick> {
        let border = self.theme.danger_border;
        self.panel(area, border);
        let inside = area.shrink((PAD / 2) as f32);
        self.lamp(inside.x + (self.cell / 2) as f32, inside);
        let mut right = inside.right();
        let stop = self.from_right(&mut right, inside.y, STOP);
        let show = self.from_right(&mut right, inside.y, SHOW);
        let x = inside.x + (5 * self.cell / 2) as f32;
        let place = Rect {
            x,
            width: right - x,
            ..inside
        };
        let color = self.theme.text;
        self.label(&format!("Recording in {title}"), place, color);
        if self.button(SHOW, "", show, true, ButtonKind::Plain) {
            return Some(RecordingClick::Show);
        }
        self.button(STOP, "", stop, true, ButtonKind::Danger)
            .then_some(RecordingClick::Stop)
    }

    /// The tabs at the top of a small office. `end` is the space for the sign of a recording.
    pub fn window_tabs(&mut self, tabs: &[Tab], end: f32) -> Option<TabClick> {
        let theme = self.theme.clone();
        let (b, height) = (self.border, self.title_height());
        let strip = Rect::at(0, 0, self.width, height);
        self.fill(strip, theme.casing_dark);
        let row = Rect::at(0, b, self.width, self.line);
        let mut click = None;
        let mut right = row.right() - b as f32;
        let is_room = !tabs.iter().any(|tab| tab.is_open);
        if !is_room && self.close_button(&mut right, row) {
            click = Some(TabClick::Close);
        }
        right -= end;
        let gap = b;
        let width = |ui: &Self, tab: &Tab| {
            let lamp = if tab.records { 2 } else { 0 };
            (columns(tab.title) + 2 + lamp) * ui.cell
        };
        let room = (columns(ROOM) + 2) * self.cell;
        let space = right as i32 - room - gap * (tabs.len() as i32 + 1);
        let wanted: i32 = tabs.iter().map(|tab| width(self, tab)).sum();
        // Many windows share the space.
        let share = |wide: i32| {
            if wanted <= space {
                wide
            } else {
                wide.min((space / tabs.len().max(1) as i32).max(0))
            }
        };
        let mut x = 0;
        let mut draw = |ui: &mut Self, title: &str, wide: i32, is_open: bool, records: bool| {
            let area = Rect::at(x, 0, wide, height);
            x += wide + gap;
            let (fill, text) = if is_open {
                (theme.casing, theme.casing_shadow)
            } else {
                (theme.casing_shadow, theme.casing)
            };
            let fill = if ui.hovers(area) && !is_open {
                theme.casing_dark
            } else {
                fill
            };
            ui.fill(area, fill);
            let mut left = area.x + ui.cell as f32;
            if records {
                ui.lamp(left - (ui.cell / 2) as f32, area);
                left += (2 * ui.cell) as f32;
            }
            let place = Rect {
                x: left,
                width: area.right() - (ui.cell / 2) as f32 - left,
                ..area
            };
            ui.label(title, place, text);
            ui.is_clicked("Tab", title, area)
        };
        if draw(self, ROOM, room, is_room, false) {
            click = Some(TabClick::Room);
        }
        for (i, tab) in tabs.iter().enumerate() {
            let wide = share(width(self, tab));
            if draw(self, tab.title, wide, tab.is_open, tab.records) {
                click = Some(TabClick::Window(i));
            }
        }
        click
    }

    /// The names of the open windows, while the user goes from one to the next with the keys.
    pub fn window_list(&mut self, tabs: &[Tab]) {
        let widest = tabs.iter().map(|tab| columns(tab.title)).max();
        let width = (widest.unwrap_or_default() + 5) * self.cell + 2 * PAD;
        let height = tabs.len() as i32 * self.line + 2 * PAD;
        let area = Rect::at(
            (self.width - width) / 2,
            (self.height - height) / 2,
            width,
            height,
        );
        let theme = self.theme.clone();
        self.panel(area, theme.border_active);
        for (i, tab) in tabs.iter().enumerate() {
            let row = Rect::at(
                area.x as i32 + PAD,
                area.y as i32 + PAD + i as i32 * self.line,
                width - 2 * PAD,
                self.line,
            );
            if tab.is_open {
                self.fill(row, theme.accent);
            }
            let color = if tab.is_open {
                theme.accent_text
            } else {
                theme.text
            };
            let cell = self.cell as f32;
            let place = Rect {
                x: row.x + cell,
                width: row.width - cell,
                ..row
            };
            self.label(tab.title, place, color);
            if tab.records {
                self.lamp(row.right() - 2.0 * cell, row);
            }
        }
    }
}
