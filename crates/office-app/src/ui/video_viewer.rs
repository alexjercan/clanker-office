//! A video in the complete window, with a bar for its time.
use std::path::Path;

use super::canvas::{Rect, Shade};
use super::controls::ButtonKind;
use super::image_viewer::draw_pixels;
use super::player::{PAUSE, PLAY, REST_ALPHA, time_text};
use super::prop::Message;
use super::{GAP, Ui, columns};
use crate::preview::{Content, Preview};
use crate::video::{VideoPlayer, VideoPreview};

const OPEN: &str = "Open";
const LOOP: &str = "Loop";
pub const VIDEO: &str = "Video";
pub const TIME_BAR: &str = "Time bar";
/// The height of the bar, in borders.
const BAR: f32 = 3.0;
/// The box of the sign for play has this many times the height of a button.
const SIGN: f32 = 1.5;
const SIGN_ALPHA: f32 = 0.8;

/// The user moves the time.
#[derive(Clone, Copy, Debug)]
struct Drag {
    press: u32,
    /// The part of the bar at the pointer, from 0 to 1.
    part: f32,
    /// The video plays again after the drag.
    plays: bool,
}

#[derive(Debug)]
pub struct VideoViewer {
    player: VideoPlayer,
    drag: Option<Drag>,
    is_moving: bool,
}

impl VideoViewer {
    /// The video plays at once.
    pub fn new(path: &Path, video: &VideoPreview) -> Self {
        let mut player = VideoPlayer::new(path, video);
        player.play();
        Self {
            player,
            drag: None,
            is_moving: true,
        }
    }

    /// The user does not see the video any more.
    pub fn pause(&mut self) {
        self.player.pause();
        self.drag = None;
        self.is_moving = false;
    }

    pub fn is_moving(&self) -> bool {
        self.is_moving
    }

    pub fn is_loading(&self) -> bool {
        self.player.is_loading()
    }

    /// The button for the other program is at the right end of the header.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        name: &str,
        path: &Path,
        preview: &Preview,
        (header, area): (Rect, Rect),
        message: &mut Message,
    ) {
        let Content::Video(video) = &preview.content else {
            return;
        };
        draw_header(ui, name, path, header);
        let height = ui.button_height() as f32;
        let row = Rect {
            y: area.bottom() - height,
            height,
            ..area
        };
        self.draw_controls(ui, row, message);
        self.is_moving = self.player.tick(ui.clock.elapsed);
        if let Some(error) = self.player.error() {
            message.error(error);
        }

        let area = Rect {
            height: (row.y - GAP as f32 - area.y).max(0.0),
            ..area
        };
        ui.sunken(area, false);
        let view = area.shrink(ui.border as f32);
        if view.is_empty() {
            return;
        }
        // Not larger than its pixels, as an image.
        let (width, height) = (video.width as f32, video.height as f32);
        let scale = (view.width / width).min(view.height / height).min(1.0);
        let (wide, high) = (width * scale, height * scale);
        let middle = view.center();
        let target = Rect::new(
            (middle.x - wide / 2.0).round(),
            (middle.y - high / 2.0).round(),
            wide,
            high,
        );
        draw_pixels(ui, self.player.frame(), target);
    }

    fn draw_controls(&mut self, ui: &mut Ui, row: Rect, message: &mut Message) {
        if ui.accept {
            // The character of a key does not depend on the layout of the keyboard.
            while let Some(c) = ui.input.take_character() {
                if c == ' ' {
                    self.toggle(message);
                }
            }
        }
        let width = ui.button_width(PLAY).max(ui.button_width(PAUSE)) as f32;
        let button = Rect { width, ..row };
        let label = if self.plays() { PAUSE } else { PLAY };
        if ui.button(label, "", button, true, ButtonKind::Plain) {
            self.toggle(message);
        }

        let mut right = row.right();
        let is_looping = self.player.looping();
        let kind = if is_looping {
            ButtonKind::Primary
        } else {
            ButtonKind::Plain
        };
        let area = ui.from_right(&mut right, row.y, LOOP);
        if ui.button(LOOP, "", area, true, kind) {
            self.player.set_looping(!is_looping);
        }

        let length = self.player.duration_secs().map(|all| all as f32);
        // The last picture starts before the end.
        let at = match length {
            Some(all) if self.player.ended() => all,
            _ => self.player.position_secs() as f32,
        };
        let x = button.right() + GAP as f32;
        let Some(all) = length else {
            // Without a length there is no place to go to.
            let color = ui.theme.text;
            let time = Rect {
                x,
                width: (right - x).max(0.0),
                ..row
            };
            ui.label(&time_text(at, f32::INFINITY), time, color);
            return;
        };
        let end = time_text(all, all);
        // The bar must not move while the time gets longer.
        let width = ((2 * columns(&end) + columns(" / ")) * ui.cell) as f32;
        right -= width;
        let bar = Rect {
            x,
            width: (right - GAP as f32 - x).max(0.0),
            ..row
        };
        if !bar.is_empty() {
            self.seek(ui, bar, all, message);
        }
        let at = self.drag.map_or(at, |drag| drag.part * all).min(all);
        if !bar.is_empty() {
            draw_bar(ui, bar, at / all);
        }
        let time = format!("{} / {end}", time_text(at, all));
        let used = (columns(&time) * ui.cell) as f32;
        let area = Rect {
            x: right + width - used,
            width: used,
            ..row
        };
        let color = ui.theme.text;
        ui.label(&time, area, color);
    }

    /// The video stops only for the time of a drag.
    fn plays(&self) -> bool {
        self.drag.map_or(self.player.playing(), |drag| drag.plays)
    }

    fn toggle(&mut self, message: &mut Message) {
        message.clear();
        match &mut self.drag {
            Some(drag) => drag.plays = !drag.plays,
            None => self.player.toggle(),
        }
    }

    /// The picture follows the pointer.
    fn seek(&mut self, ui: &mut Ui, bar: Rect, all: f32, message: &mut Message) {
        let mut last = None;
        if ui.is_clicked(TIME_BAR, "", bar) {
            message.clear();
            self.drag = Some(Drag {
                press: ui.input.presses(),
                part: 0.0,
                plays: self.plays(),
            });
            self.player.pause();
        } else if let Some(drag) = self.drag {
            if !ui.input.button_down() || drag.press != ui.input.presses() {
                self.drag = None;
                if drag.plays {
                    self.player.play();
                }
                return;
            }
            last = Some(drag.part);
        }
        if let Some(drag) = &mut self.drag {
            drag.part = ((ui.input.mouse().x - bar.x) / bar.width).clamp(0.0, 1.0);
            // A pointer that rests needs no new picture.
            if last != Some(drag.part) {
                self.player.seek(f64::from(drag.part * all));
            }
        }
    }
}

fn draw_header(ui: &mut Ui, name: &str, path: &Path, header: Rect) {
    let mut right = header.right();
    let area = ui.from_right(&mut right, header.y, OPEN);
    if ui.button(OPEN, "", area, true, ButtonKind::Plain) {
        // An error comes later as a notice.
        ui.opened = Some(path.to_owned());
    }
    let title = Rect {
        width: right - header.x,
        ..header
    };
    let color = ui.theme.heading;
    ui.label(name, title, color);
}

fn draw_bar(ui: &mut Ui, area: Rect, part: f32) {
    let border = ui.border as f32;
    let high = BAR * border;
    let x = area.x + (part.clamp(0.0, 1.0) * (area.width - border)).round();
    let y = area.y + ((area.height - high) / 2.0).trunc();
    let (played, head) = (ui.theme.border_active, ui.theme.text);
    let rest = ui.theme.muted.fade(REST_ALPHA);
    ui.fill(Rect::new(area.x, y, x - area.x, high), played);
    ui.fill(Rect::new(x, y, area.right() - x, high), rest);
    ui.fill(Rect::new(x, area.y, border, area.height), head);
}

/// The sign for play over the first picture of a video.
pub fn draw_sign(ui: &mut Ui, picture: Rect) {
    let size = (ui.button_height() as f32 * SIGN).trunc();
    if picture.width < size || picture.height < size {
        return;
    }
    let middle = picture.center();
    let area = Rect::new(
        (middle.x - size / 2.0).trunc(),
        (middle.y - size / 2.0).trunc(),
        size,
        size,
    );
    let (fill, color) = (ui.theme.panel.fade(SIGN_ALPHA), ui.theme.text);
    ui.fill(area, fill);
    ui.triangle(area, ui.border, color);
}
