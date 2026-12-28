//! The part of a text that the user selected with the pointer, in the texts that nobody can edit. There is
//! one selection for the whole office. A text that a frame does not show loses it.

use office_core::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use office_core::transcript::RecordId;

use super::Ui;
use super::canvas::{Point, Rect};
use super::editor::class;
use super::markdown::{BlockKind, RowStart, Rows, Style};
use crate::input::{Input, Key};
use crate::meetings::MeetingKind;

/// The longest time between two clicks of a double click, in seconds.
pub const DOUBLE_CLICK: f64 = 0.4;
/// A shorter way of the pointer is still a click. At 1x.
const DRAG_DISTANCE: f32 = 4.0;
/// Rows in a second, while the pointer is above or below the visible part.
const SCROLL_SPEED: f32 = 30.0;

/// A text that the user can select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextId {
    /// A message or a card in the conversation of an agent.
    Record(AgentId, RecordId),
    /// A message of a meeting, from the first one.
    Meeting(MeetingKind, usize),
    /// A message of a mail, from the first one.
    Mail(MailId, usize),
    Ticket(TicketId),
    Todo(TodoId),
    /// Why a ticket is declined or has no result.
    Reason(TicketId),
    File(FileId),
    /// What the user writes now.
    Draft,
    /// A call of a machine.
    Call,
}

/// Between two characters. The column counts from the left end of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub row: usize,
    pub column: usize,
}

/// What a drag selects at one time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Character,
    Word,
    /// A line of the text. It can have several rows.
    Line,
}

/// The press of the button that can become a drag.
#[derive(Clone, Copy, Debug)]
struct Press {
    from: Point,
    number: u32,
    has_moved: bool,
}

#[derive(Debug)]
struct Selected {
    id: TextId,
    unit: Unit,
    anchor: Place,
    head: Place,
    /// Empty before the pointer moved.
    text: String,
}

/// The last clicks at one place.
#[derive(Clone, Copy, Debug)]
struct Clicks {
    at: Point,
    time: f64,
    count: u32,
}

#[derive(Debug, Default)]
pub struct Selection {
    selected: Option<Selected>,
    press: Option<Press>,
    clicks: Option<Clicks>,
    /// The control under the press. It takes the click when the button goes up.
    pressed: Option<(String, String)>,
    /// The visible part of the text, and the pixels that it must move.
    scroll: Option<(Rect, i32)>,
    /// The frame showed the text.
    seen: bool,
}

/// The place of a text on the screen.
#[derive(Clone, Copy, Debug)]
pub struct Sheet {
    pub id: TextId,
    /// The visible part.
    pub view: Rect,
    /// The first row.
    pub at: (i32, i32),
    pub right: i32,
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).abs().max((a.y - b.y).abs())
}

/// The button is up again, or goes up in this frame.
fn is_up(input: &Input) -> bool {
    input.released() || !input.button_down()
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.text().is_empty()
    }

    pub fn text(&self) -> &str {
        self.selected.as_ref().map_or("", |selected| &selected.text)
    }

    pub fn clear(&mut self) {
        self.selected = None;
    }

    /// The window of this text is open, but the text can be outside of the visible part.
    pub fn keep(&mut self, is_mine: impl Fn(TextId) -> bool) {
        self.seen |= self.selected.as_ref().is_some_and(|own| is_mine(own.id));
    }

    /// Call it at the start of each frame. Returns the text for the clipboard.
    pub fn begin(&mut self, input: &mut Input, elapsed: f64, scale: f32) -> Option<String> {
        self.seen = false;
        if input.clicked() {
            let at = input.mouse();
            let near = |last: &Clicks| {
                elapsed - last.time <= DOUBLE_CLICK && distance(last.at, at) < DRAG_DISTANCE * scale
            };
            let count = self.clicks.filter(near).map_or(1, |last| last.count + 1);
            *self = Self {
                clicks: Some(Clicks {
                    at,
                    time: elapsed,
                    count,
                }),
                press: Some(Press {
                    from: at,
                    number: input.presses(),
                    has_moved: false,
                }),
                ..Self::default()
            };
        }
        if let Some(press) = &mut self.press {
            press.has_moved |= distance(press.from, input.mouse()) >= DRAG_DISTANCE * scale;
        }
        if self.is_empty() {
            return None;
        }
        // The next Escape is for the window.
        if input.pressed(Key::KEY_ESCAPE) {
            input.take_key(Key::KEY_ESCAPE);
            self.clear();
            return None;
        }
        let copies = input.control() && input.pressed(Key::KEY_C);
        copies.then(|| self.text().to_owned())
    }

    /// Call it at the end of each frame.
    pub fn end(&mut self, input: &Input) {
        if !self.seen {
            self.clear();
        }
        if is_up(input) {
            self.press = None;
            self.pressed = None;
        }
    }

    /// The selected part of a text.
    fn range(&self, id: TextId, rows: &Rows) -> Option<(Place, Place)> {
        let own = self.selected.as_ref().filter(|own| own.id == id)?;
        let (start, end) = (own.anchor.min(own.head), own.anchor.max(own.head));
        Some(match own.unit {
            Unit::Character if start == end => return None,
            Unit::Character => (start, end),
            Unit::Word => (rows.word(start).0, rows.word(end).1),
            Unit::Line => (rows.line(start.row).0, rows.line(end.row).1),
        })
    }
}

impl Rows {
    /// The parts of a row, from left to right: the first column, the end, and the text. A chip is one part.
    fn parts(&self, row: usize) -> Vec<(usize, usize, &str, char)> {
        let start = self.glyphs.partition_point(|glyph| glyph.row < row);
        let glyphs = self.glyphs[start..].iter();
        let glyphs = glyphs
            .take_while(|glyph| glyph.row == row)
            .filter(|glyph| !glyph.style.has(Style::NO_TEXT))
            .map(|glyph| (glyph.column, glyph.column + 1, "", glyph.c));
        let chips = self
            .blocks
            .iter()
            .filter(|block| block.row == row && matches!(block.kind, BlockKind::Reference(_)));
        let chips = chips.map(|chip| {
            let end = chip.column + chip.columns;
            (chip.column, end, chip.name.as_str(), '\0')
        });
        let mut parts: Vec<_> = glyphs.chain(chips).collect();
        parts.sort_by_key(|part| part.0);
        parts
    }

    /// The end of the text of a row.
    pub fn end_of(&self, row: usize) -> usize {
        self.parts(row).last().map_or(0, |part| part.1)
    }

    fn start_of(&self, row: usize) -> RowStart {
        self.starts.get(row).copied().unwrap_or_default()
    }

    /// The word, the chip, or the run of other characters at a place.
    fn word(&self, at: Place) -> (Place, Place) {
        let parts = self.parts(at.row);
        let place = |column| Place { column, ..at };
        // The place after the last character belongs to it.
        let hit = parts.iter().position(|part| at.column < part.1);
        let Some(hit) = hit.or(parts.len().checked_sub(1)) else {
            return (at, at);
        };
        let is_same = |a: usize, b: usize| {
            let (a, b) = (parts[a], parts[b]);
            a.2.is_empty() && b.2.is_empty() && a.1 == b.0 && class(a.3) == class(b.3)
        };
        let (mut start, mut end) = (hit, hit);
        while start > 0 && is_same(start - 1, start) {
            start -= 1;
        }
        while end + 1 < parts.len() && is_same(end, end + 1) {
            end += 1;
        }
        (place(parts[start].0), place(parts[end].1))
    }

    /// The rows of the line that has this row.
    fn line(&self, row: usize) -> (Place, Place) {
        let is_next = |row: usize| matches!(self.start_of(row), RowStart::Wrapped { .. });
        let mut start = row;
        while start > 0 && is_next(start) {
            start -= 1;
        }
        let mut end = row;
        while end + 1 < self.count && is_next(end + 1) {
            end += 1;
        }
        let place = |row, column| Place { row, column };
        (place(start, 0), place(end, self.end_of(end)))
    }

    /// The text between two places, with the line ends of the text and not those of the rows.
    pub fn text_between(&self, (start, end): (Place, Place)) -> String {
        let mut text = String::new();
        for row in start.row..=end.row.min(self.count.saturating_sub(1)) {
            let from = if row == start.row { start.column } else { 0 };
            let to = if row == end.row {
                end.column
            } else {
                usize::MAX
            };
            let mut indent = 0;
            match self.start_of(row) {
                RowStart::New { indent: spaces } => {
                    if row > start.row {
                        text.push('\n');
                    }
                    indent = spaces;
                }
                RowStart::Wrapped { spaces } if row > start.row => {
                    text.extend(std::iter::repeat_n(' ', spaces));
                }
                RowStart::Wrapped { .. } => {}
            }
            let mut last = None;
            for (left, right, chip, c) in self.parts(row) {
                if right <= from || left >= to {
                    continue;
                }
                match last {
                    None if from == 0 => text.extend(std::iter::repeat_n(' ', indent)),
                    // The icon of a button, or the end of a cell of a table.
                    Some(last) if last < left && !text.ends_with(' ') => text.push(' '),
                    _ => {}
                }
                last = Some(right);
                if chip.is_empty() {
                    text.push(c);
                } else {
                    text.push_str(chip);
                }
            }
        }
        text
    }
}

/// The selected part of a text in this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Marked(Option<(Place, Place)>);

impl Marked {
    pub fn has(self, row: usize, column: usize, columns: usize) -> bool {
        self.0.is_some_and(|(start, end)| {
            let place = |column| Place { row, column };
            place(column) < end && place(column + columns) > start
        })
    }

    /// The rows whose line end is selected.
    pub fn line_ends(self, rows: &Rows) -> impl Iterator<Item = usize> + '_ {
        let (start, end) = self.0.map_or((0, 0), |(start, end)| (start.row, end.row));
        (start..end).filter(|row| matches!(rows.start_of(row + 1), RowStart::New { .. }))
    }
}

impl Ui {
    /// The place at the pointer. Outside of the visible part, it is the place at its edge. For a word or a
    /// line, it is the start of the character under the pointer.
    fn place_at(&self, rows: &Rows, sheet: &Sheet, unit: Unit) -> Place {
        let mouse = self.input.mouse();
        let last = Place {
            row: rows.count.saturating_sub(1),
            column: rows.end_of(rows.count.saturating_sub(1)),
        };
        let y = mouse.y.clamp(sheet.view.y, sheet.view.bottom() - 1.0) - sheet.at.1 as f32;
        if y < 0.0 {
            return Place::default();
        }
        let row = (y / self.line as f32) as usize;
        if row > last.row {
            return last;
        }
        let nearest = if unit == Unit::Character { 0.5 } else { 0.0 };
        let column = (mouse.x - sheet.at.0 as f32) / self.cell as f32 + nearest;
        Place {
            row,
            column: (column.max(0.0) as usize).min(rows.end_of(row)),
        }
    }

    /// Take the pointer for a text, and return its selected part. Call it before the text is drawn.
    pub fn select(&mut self, rows: &Rows, sheet: &Sheet) -> Marked {
        let (left, top) = sheet.at;
        let height = rows.count as i32 * self.line;
        let area = Rect::at(left, top, sheet.right - left, height).common(&sheet.view);
        if self.input.clicked() && self.hovers(area) {
            let count = self.selection.clicks.map_or(1, |clicks| clicks.count);
            let unit = match (count - 1) % 3 {
                0 => Unit::Character,
                1 => Unit::Word,
                _ => Unit::Line,
            };
            let place = self.place_at(rows, sheet, unit);
            self.selection.selected = Some(Selected {
                id: sheet.id,
                unit,
                anchor: place,
                head: place,
                text: String::new(),
            });
        }
        let own = self.selection.selected.as_ref();
        let Some(unit) = own.filter(|own| own.id == sheet.id).map(|own| own.unit) else {
            return Marked::default();
        };
        self.selection.seen = true;
        let press = self.selection.press;
        let press = press.filter(|press| press.number == self.input.presses());
        let place = self.place_at(rows, sheet, unit);
        let mut is_drag = false;
        if let (Some(press), Some(own)) = (press, &mut self.selection.selected) {
            if press.has_moved {
                own.head = place;
            }
            is_drag = press.has_moved || unit != Unit::Character;
        }
        let range = self.selection.range(sheet.id, rows);
        let text = range.map_or_else(String::new, |range| rows.text_between(range));
        if is_drag {
            self.scroll_to_pointer(sheet, height);
            if let Some(own) = &mut self.selection.selected {
                own.text = text;
            }
        } else if self.selection.text() != text {
            // Another text is at this place now, for example in another width.
            self.selection.clear();
            return Marked::default();
        }
        Marked(range)
    }

    /// The text moves while the pointer is above or below its visible part.
    fn scroll_to_pointer(&mut self, sheet: &Sheet, height: i32) {
        let (view, top) = (sheet.view, sheet.at.1 as f32);
        let y = self.input.mouse().y;
        let step = (SCROLL_SPEED * self.line as f32 * self.clock.delta).max(1.0) as i32;
        let step = if y < view.y && top < view.y {
            -step
        } else if y >= view.bottom() && top + height as f32 > view.bottom() {
            step
        } else {
            return;
        };
        self.selection.scroll = Some((view, step));
    }

    /// The pixels that the content of this view must move for a drag.
    pub fn take_drag_scroll(&mut self, view: Rect) -> i32 {
        let scroll = self.selection.scroll.take_if(|(own, _)| *own == view);
        scroll.map_or(0, |(_, step)| step)
    }

    /// Like `is_clicked`, for a control in a text that the user can select. The click comes when the button
    /// goes up, because a drag from here selects the text.
    pub fn is_tapped(&mut self, name: &str, item: &str, area: Rect) -> bool {
        let is_own = |(own, part): &(String, String)| own == name && part == item;
        if self.is_clicked(name, item, area) {
            self.selection.pressed = Some((name.into(), item.into()));
        }
        let has_moved = self.selection.press.is_none_or(|press| press.has_moved);
        let is_tap = self.hovers(area)
            && is_up(&self.input)
            && !has_moved
            && self.selection.is_empty()
            && self.selection.pressed.as_ref().is_some_and(is_own);
        if is_tap {
            self.selection.pressed = None;
        }
        is_tap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::markdown::layout;

    const ALL: (Place, Place) = (
        Place { row: 0, column: 0 },
        Place {
            row: usize::MAX,
            column: usize::MAX,
        },
    );

    fn place(row: usize, column: usize) -> Place {
        Place { row, column }
    }

    fn all(text: &str, columns: usize) -> String {
        layout(text, columns).text_between(ALL)
    }

    #[test]
    fn a_copy_has_the_lines_of_the_text() {
        assert_eq!(all("one two three", 8), "one two three");
        assert_eq!(all("abcdefghij", 4), "abcdefghij");
        assert_eq!(all("one  \ntwo\n\nthree", 80), "one\ntwo\n\nthree");
        assert_eq!(all("# Head\n\nText", 80), "Head\n\nText");
        assert_eq!(all("- a\n- b c d\n  1. x", 6), "- a\n- b c d\n   1. x");
    }

    #[test]
    fn a_copy_has_no_decoration() {
        let code = "```\nfn main() {\n    let long = 1;\n}\n```";
        assert_eq!(all(code, 80), "fn main() {\n    let long = 1;\n}");
        assert_eq!(all(code, 10), "fn main() {\n    let long = 1;\n}");
        assert_eq!(all("> one two three", 9), "one two three");
        assert!(!all("a\n\n---\n\nb", 80).contains(['-', '\0']));
    }

    #[test]
    fn words_and_lines_have_their_ends() {
        let rows = layout("one two three-four", 9);
        let text = |range| rows.text_between(range);
        assert_eq!(text(rows.word(place(0, 1))), "one");
        assert_eq!(text(rows.word(place(0, 3))), " ");
        assert_eq!(text(rows.line(0)), "one two three-four");
        assert_eq!(text(rows.line(rows.count - 1)), "one two three-four");
        let two = layout("one\n\ntwo", 9);
        assert_eq!(two.text_between(two.line(2)), "two");
    }
}
