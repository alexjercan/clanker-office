//! The sound of a file: its wave, a button and the time. A click on the wave goes to this place.

use std::path::Path;

use super::canvas::{Rect, Shade};
use super::controls::ButtonKind;
use super::{GAP, Ui};
use crate::sound::{Start, Track};
use crate::wave::Wave;

pub const PLAY: &str = "Play";
pub const PAUSE: &str = "Pause";
pub const WAVE: &str = "Wave";
/// A shorter sound shows parts of a second.
const SHORT_SECONDS: f32 = 10.0;
/// The part of a sound that did not play yet.
pub const REST_ALPHA: f32 = 0.5;
/// In halves of a border.
const BAR: f32 = 3.0;
const BAR_STEP: f32 = 4.0;
/// Free space above the loudest bar, in borders.
const BAR_MARGIN: f32 = 3.0;

/// What the user hears. A new player is silent and at the start.
#[derive(Debug, Default)]
pub struct Player {
    /// Seconds from the start.
    at: f32,
    plays: bool,
    /// `None` until the sound plays for the first time.
    start: Option<Start>,
    /// The press of the button that moves the place.
    drag: Option<u32>,
}

impl Player {
    /// The next click on Play goes on at the same place.
    pub fn pause(&mut self) {
        self.plays = false;
        self.start = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, path: &Path, wave: &Wave, area: Rect) {
        self.hear(ui);
        // A file without its end tells the player a longer time.
        self.at = self.at.min(wave.seconds);
        ui.sunken(area, false);
        let inside = area.shrink((ui.border + GAP) as f32);
        let height = ui.button_height() as f32;
        let row = Rect {
            y: inside.bottom() - height,
            height,
            ..inside
        };
        let bars = Rect {
            height: (row.y - (2 * GAP) as f32 - inside.y).max(0.0),
            ..inside
        };
        if !bars.is_empty() {
            self.seek(ui, wave, bars);
        }
        let width = ui.button_width(PLAY).max(ui.button_width(PAUSE)) as f32;
        let button = Rect { width, ..row };
        let label = if self.plays { PAUSE } else { PLAY };
        if ui.button(label, "", button, true, ButtonKind::Plain) {
            self.plays = !self.plays;
            self.start.get_or_insert_with(|| Start::new(self.at));
        }
        if !bars.is_empty() {
            self.draw_bars(ui, wave, bars);
        }
        let all = wave.seconds;
        let time = format!("{} / {}", time_text(self.at, all), time_text(all, all));
        let x = button.right() + ui.cell as f32 + GAP as f32;
        let rest = Rect {
            x,
            width: (row.right() - x).max(0.0),
            ..row
        };
        let color = ui.theme.text;
        ui.label(&time, rest, color);
        ui.listens = self.start.map(|start| Track {
            path: path.to_owned(),
            start,
            plays: self.plays,
        });
    }

    /// Take the place from the thread that plays.
    fn hear(&mut self, ui: &Ui) {
        let number = self.start.map(|start| start.number);
        let Some(heard) = ui.heard.filter(|heard| Some(heard.number) == number) else {
            return;
        };
        match heard.at {
            Some(at) if self.drag.is_none() => self.at = at,
            Some(_) => {}
            None => {
                self.plays = false;
                self.start = None;
                if self.drag.is_none() {
                    self.at = 0.0;
                }
            }
        }
    }

    /// The place follows the pointer. The sound goes there when the button is up.
    fn seek(&mut self, ui: &mut Ui, wave: &Wave, bars: Rect) {
        if ui.is_clicked(WAVE, "", bars) {
            self.drag = Some(ui.input.presses());
        } else if let Some(press) = self.drag
            && (!ui.input.button_down() || press != ui.input.presses())
        {
            self.drag = None;
            self.start = self.start.map(|_| Start::new(self.at));
        }
        if self.drag.is_some() {
            let part = (ui.input.mouse().x - bars.x) / bars.width;
            self.at = part.clamp(0.0, 1.0) * wave.seconds;
        }
    }

    fn draw_bars(&self, ui: &mut Ui, wave: &Wave, area: Rect) {
        let border = ui.border as f32;
        let unit = border / 2.0;
        let played = ui.theme.border_active;
        let rest = ui.theme.muted.fade(REST_ALPHA);
        let head = ui.theme.text;
        let part = (self.at / wave.seconds).clamp(0.0, 1.0);
        let x = area.x + (part * (area.width - border)).round();
        let half = (area.height / 2.0).trunc();
        let count = ((area.width / (BAR_STEP * unit)) as usize).max(1);
        for i in 0..count {
            let high = wave.bar(i, count) * (half - BAR_MARGIN * border);
            let high = high.round().max(unit);
            let left = area.x + i as f32 * BAR_STEP * unit;
            let right = left + BAR * unit;
            let split = x.clamp(left, right);
            for (from, to, color) in [(left, split, played), (split, right, rest)] {
                if to > from {
                    let bar = Rect::new(from, area.y + half - high, to - from, 2.0 * high);
                    ui.fill(bar, color);
                }
            }
        }
        ui.fill(Rect::new(x, area.y, border, 2.0 * half), head);
    }
}

/// A time in a sound or a video with this length.
pub fn time_text(seconds: f32, all: f32) -> String {
    if all < SHORT_SECONDS {
        return format!("{seconds:.2}");
    }
    let seconds = seconds as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Such as "0.17 s" or "0:18".
pub fn length_text(seconds: f32) -> String {
    let unit = if seconds < SHORT_SECONDS { " s" } else { "" };
    format!("{}{unit}", time_text(seconds, seconds))
}

/// The length, the samples and the channels, such as "0.17 s, 44.1 kHz, mono".
pub fn facts(wave: &Wave) -> String {
    let length = length_text(wave.seconds);
    let channels = match wave.channels {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        count => format!("{count} channels"),
    };
    format!(
        "{length}, {} kHz, {channels}",
        f64::from(wave.rate) / 1000.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_sound_shows_parts_of_a_second() {
        assert_eq!(time_text(0.0, 0.17), "0.00");
        assert_eq!(time_text(0.17, 0.17), "0.17");
        assert_eq!(time_text(4.9, 18.0), "0:04");
        assert_eq!(time_text(3725.0, 3725.0), "62:05");
    }
}
