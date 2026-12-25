//! A window with a question, or with a state that needs an answer. Nothing is cut: long text scrolls.

use super::canvas::{Color, Rect};
use super::controls::{ButtonKind, Scroll};
use super::{GAP, PAD, Ui};
use crate::input::Key;

/// The largest size of the text in cells.
const COLUMNS: i32 = 92;
const CLOSE: &str = "X";
const BODY: &str = "Text";
/// The space before a heading, in rows.
const HEADING_SPACE: f32 = 0.5;
/// Before a value under a heading.
const INDENT_COLUMNS: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    Error,
    /// Exact text. It breaks only where a row is full, so that no space gets lost.
    Exact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub tone: Tone,
    pub text: String,
}

impl Block {
    pub fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Dialog<'a> {
    /// On the case.
    pub label: &'a str,
    pub title: &'a str,
    pub blocks: &'a [Block],
    /// Next to the buttons.
    pub notice: Option<&'a str>,
    /// The button at the left end. Escape does the same thing.
    pub leave: &'a str,
    pub can_close: bool,
    /// From left to right, at the right end.
    pub buttons: &'a [(&'a str, ButtonKind)],
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Leave,
    Button(usize),
}

/// Rows with a number of characters, without any change.
fn exact_rows(text: &str, columns: i32) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    let rows = characters.chunks(columns.max(1) as usize);
    rows.map(|row| row.iter().collect()).collect()
}

impl Ui {
    /// A row with an icon and the title. Returns the space that is free at its right end.
    pub fn title_row(&mut self, title: &str, content: Rect, can_close: bool) -> bool {
        let button = self.button_height();
        let mut right = content.right();
        let mut closes = false;
        if can_close {
            let place = self.from_right(&mut right, content.y, CLOSE);
            closes = self.button(CLOSE, "", place, true, ButtonKind::Plain);
        }
        let (x, y) = (content.x as i32, content.y as i32);
        let door = Rect::at(x, y, button * 2 / 3, button);
        let (heading, fill, b) = (self.theme.heading, self.theme.button, self.border);
        self.bordered(door, heading, fill);
        let knob = (door.right() as i32 - 3 * b, y + button / 2);
        self.fill(Rect::at(knob.0, knob.1, b, b), heading);
        let left = door.right() + PAD as f32;
        let place = Rect::new(left, content.y, right - left, button as f32);
        self.label(title, place, heading);
        let line = content.y + (button + PAD) as f32;
        let border = self.theme.border;
        self.rule(content, line, border);
        closes
    }

    /// A line over the width of an area.
    pub fn rule(&mut self, area: Rect, y: f32, color: Color) {
        let height = self.border as f32;
        self.fill(Rect { y, height, ..area }, color);
    }

    fn dialog_block_height(&self, block: &Block, width: i32) -> f32 {
        let line = self.line as f32;
        match block.tone {
            Tone::Heading => line * (1.0 + HEADING_SPACE),
            Tone::Text | Tone::Error => self.text_height(&block.text, width, None) as f32,
            Tone::Exact => {
                let columns = width / self.cell - INDENT_COLUMNS;
                exact_rows(&block.text, columns).len().max(1) as f32 * line
            }
        }
    }

    fn draw_dialog_block(&mut self, block: &Block, x: i32, y: f32, width: i32) {
        let theme = &self.theme;
        match block.tone {
            Tone::Heading => {
                let color = theme.heading;
                let y = y + HEADING_SPACE * self.line as f32;
                self.text(&block.text, x, y as i32, width / self.cell, color);
            }
            Tone::Text | Tone::Error => {
                let color = match block.tone {
                    Tone::Error => theme.err_text,
                    _ => theme.text,
                };
                self.paragraph(&block.text, (x, y as i32), width, None, color);
            }
            Tone::Exact => {
                let (color, columns) = (theme.accent_text, width / self.cell - INDENT_COLUMNS);
                let x = x + INDENT_COLUMNS * self.cell;
                for (i, row) in exact_rows(&block.text, columns).iter().enumerate() {
                    self.text(row, x, y as i32 + i as i32 * self.line, columns, color);
                }
            }
        }
    }

    /// Draw a dialog over the window.
    pub fn dialog(&mut self, dialog: &Dialog, scroll: &mut Scroll) -> Option<Reply> {
        let (b, button, pad) = (self.border as f32, self.button_height() as f32, PAD as f32);
        let accept = self.accept;
        let columns = COLUMNS * self.cell;
        // The frame of the text and its bar need some space too.
        let frame = 2.0 * (b + GAP as f32);
        let width = columns.min(self.width - 2 * super::MARGIN - self.case_frame().0) - 2 * PAD;
        let inner = self.scroll_width(Rect::at(0, 0, width, 0));
        let height = |ui: &Self| -> f32 {
            let blocks = dialog.blocks.iter();
            blocks
                .map(|block| ui.dialog_block_height(block, inner))
                .sum()
        };
        let content_height = height(self);
        let around = 2.0 * (button + b) + 6.0 * pad;
        let total = content_height + frame + around;
        let case = self.case(dialog.label, columns, total as i32);
        let content = case.screen.shrink(pad);
        let mut leaves = accept && self.input.pressed(Key::KEY_ESCAPE);
        leaves |= self.title_row(dialog.title, content, dialog.can_close);

        let top = content.y + button + b + 2.0 * pad;
        let footer = content.bottom() - button;
        let area = Rect::new(content.x, top, content.width, footer - 2.0 * pad - b - top);
        if accept {
            self.scroll_with_keys(area, scroll);
        }
        let view = self.scroll_area(BODY, area, content_height as i32, false, scroll);
        let mut y = view.y - scroll.offset as f32;
        for block in dialog.blocks {
            let height = self.dialog_block_height(block, inner);
            if y < view.bottom() && y + height > view.y {
                self.draw_dialog_block(block, view.x as i32, y, inner);
            }
            y += height;
        }
        self.end_scroll();

        let border = self.theme.border;
        self.rule(content, footer - pad - b, border);
        let mut reply = None;
        let mut right = content.right();
        for (i, (label, kind)) in dialog.buttons.iter().enumerate().rev() {
            let place = self.from_right(&mut right, footer, label);
            if self.button(label, "", place, dialog.enabled, *kind) {
                reply = Some(Reply::Button(i));
            }
        }
        let width = self.button_width(dialog.leave) as f32;
        let place = Rect::new(content.x, footer, width, button);
        leaves |= self.button(dialog.leave, "", place, true, ButtonKind::Plain);
        if let Some(notice) = dialog.notice {
            self.cues.error(notice);
            let x = place.right() + pad;
            let color = self.theme.danger_text;
            self.label(notice, Rect::new(x, footer, right - x, button), color);
        }
        self.scanlines(case.screen);
        leaves.then_some(Reply::Leave).or(reply)
    }

    /// The arrows move one row. `scroll_area` keeps the result in its limits.
    fn scroll_with_keys(&self, area: Rect, scroll: &mut Scroll) {
        let page = area.height as i32 - 2 * self.line;
        for (key, step) in [
            (Key::KEY_UP, -self.line),
            (Key::KEY_DOWN, self.line),
            (Key::KEY_PAGE_UP, -page),
            (Key::KEY_PAGE_DOWN, page),
        ] {
            if self.input.step(key) {
                scroll.offset += step;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, ui};
    use super::*;
    use crate::input::{Event, Modifiers};

    #[test]
    fn exact_text_keeps_each_space() {
        assert_eq!(exact_rows("ab  cd e", 3), ["ab ", " cd", " e"]);
        assert!(exact_rows("", 3).is_empty());
    }

    #[test]
    fn long_text_scrolls_with_the_keys() {
        let mut ui = ui();
        let blocks: Vec<Block> = (0..100)
            .map(|i| Block::new(Tone::Exact, format!("row {i}")))
            .collect();
        let dialog = Dialog {
            label: "TEST",
            title: "Test",
            blocks: &blocks,
            notice: None,
            leave: "Back",
            can_close: true,
            buttons: &[("Do it", ButtonKind::Primary)],
            enabled: true,
        };
        let mut scroll = Scroll::default();
        assert_eq!(ui.dialog(&dialog, &mut scroll), None);
        assert!(ui.canvas.text().contains("row 0") && !ui.canvas.text().contains("row 99"));
        for _ in 0..12 {
            ui.input.push(Event::Key {
                key: Key::KEY_PAGE_DOWN,
                modifiers: Modifiers::default(),
            });
            frame(&mut ui);
            ui.dialog(&dialog, &mut scroll);
        }
        assert!(ui.canvas.text().contains("row 99"));
        ui.input.push(Event::Key {
            key: Key::KEY_ESCAPE,
            modifiers: Modifiers::default(),
        });
        frame(&mut ui);
        assert_eq!(ui.dialog(&dialog, &mut scroll), Some(Reply::Leave));
    }
}
