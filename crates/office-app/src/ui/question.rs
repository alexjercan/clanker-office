//! A short question in front of a page of a window.

use super::canvas::{BLACK, Rect, Shade};
use super::controls::ButtonKind;
use super::{GAP, PAD, Ui, columns};
use crate::input::Key;

const CANCEL: &str = "Cancel";
const SHADE: f32 = 0.53;
/// Of the page above the box.
const TOP_PERCENT: f32 = 38.0;
const LEAST_COLUMNS: i32 = 34;
/// Of the name of a value.
const NAME_COLUMNS: i32 = 8;
const SIDE_COLUMNS: i32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Question<'a> {
    pub text: &'a str,
    /// The names and the values below the question. A long value has more rows, because the user must see
    /// all of it.
    pub values: &'a [(&'a str, &'a str)],
    pub yes: &'a str,
    pub kind: ButtonKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Yes,
    No,
}

/// Rows with a number of characters. An address has no spaces.
fn pieces(text: &str, columns: i32) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    let rows = characters.chunks(columns.max(1) as usize);
    rows.map(|row| row.iter().collect()).collect()
}

impl Ui {
    /// Draw the question over an area. Escape and a click outside of the box mean no. The controls of the
    /// page must not take the input.
    pub fn question(&mut self, question: &Question, page: Rect) -> Option<Decision> {
        let (cell, line) = (self.cell, self.line);
        let side = SIDE_COLUMNS * cell;
        let widest = question.values.iter().map(|(_, value)| columns(value));
        let widest = NAME_COLUMNS + widest.max().unwrap_or(0);
        let wanted = columns(question.text).max(widest).max(LEAST_COLUMNS) + 2 * SIDE_COLUMNS;
        let width = (wanted * cell).min(page.width as i32 - 2 * PAD);
        let inner = width - 2 * side;
        let space = inner / cell - NAME_COLUMNS;
        let values: Vec<_> = question
            .values
            .iter()
            .map(|(name, value)| (*name, pieces(value, space)))
            .collect();
        let rows: usize = values.iter().map(|(_, rows)| rows.len().max(1)).sum();
        let title = self.text_height(question.text, inner, None);
        let button = self.button_height();
        let height = title + rows as i32 * line + button + 4 * PAD;
        let top = (page.height * TOP_PERCENT / 100.0) as i32;
        let top = top.min(page.height as i32 - height - PAD).max(PAD);
        let area = Rect::at(
            page.x as i32 + (page.width as i32 - width) / 2,
            page.y as i32 + top,
            width,
            height,
        );
        self.fill(page, BLACK.fade(SHADE));
        let theme = &self.theme;
        let (border, fill) = (theme.border_active, theme.panel);
        let (heading, muted, text) = (theme.heading, theme.muted, theme.text);
        self.bordered(area, border, fill);
        let (x, mut y) = (area.x as i32 + side, area.y as i32 + PAD + self.border);
        let color = if values.is_empty() { text } else { heading };
        self.paragraph(question.text, (x, y), inner, None, color);
        y += title;
        for (name, rows) in values {
            self.text(name, x, y, NAME_COLUMNS, muted);
            for row in &rows {
                self.text(row, x + NAME_COLUMNS * cell, y, space, text);
                y += line;
            }
            if rows.is_empty() {
                y += line;
            }
        }
        let mut right = area.right() - side as f32;
        let y = area.bottom() - (button + PAD + self.border) as f32;
        let yes = self.from_right(&mut right, y, question.yes);
        let no = self.from_right(&mut right, y, CANCEL);
        let accepts = self.button(question.yes, "", yes, true, question.kind);
        let mut leaves = self.button(CANCEL, "", no, true, ButtonKind::Plain);
        if self.accept {
            let outside = self.input.clicked() && !area.contains(self.input.mouse());
            leaves |= outside || self.input.pressed(Key::KEY_ESCAPE);
        }
        accepts
            .then_some(Decision::Yes)
            .or(leaves.then_some(Decision::No))
    }

    /// A heading and a line in the middle of an empty page.
    pub fn empty_page(&mut self, heading: &str, text: &str, page: Rect) {
        let (line, cell) = (self.line, self.cell);
        let colors = (self.theme.heading, self.theme.text);
        let width = page.width as i32 - 2 * PAD;
        let height = line + GAP + self.text_height(text, width, None);
        let y = page.y as i32 + (page.height as i32 - height) / 2;
        let middle = |columns: i32| page.x as i32 + (page.width as i32 - columns * cell) / 2;
        let title = columns(heading);
        self.text(heading, middle(title), y, title, colors.0);
        let shown = columns(text).min(width / cell);
        let at = (middle(shown), y + line + GAP);
        self.paragraph(text, at, width, None, colors.1);
    }
}
