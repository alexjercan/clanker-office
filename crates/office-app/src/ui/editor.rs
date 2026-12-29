//! A text field: caret, selection, clipboard, scrolling and soft wraps. All characters have the same width.

use std::ops::Range;

use super::canvas::{Point, Rect, Shade};
use super::scroll::{Bar, Drag};
use super::{Ui, approach};
use crate::input::Key;

pub const FIELD_HEIGHT: i32 = 43;
pub const FIELD_PADDING: i32 = 4;
/// The visible rows of a prompt. A longer prompt scrolls.
pub const PROMPT_ROWS: usize = 5;
const CARET_PERIOD: f64 = 1.0;
const CARET_WIDTH: i32 = 2;
const HOVER_LIGHT: f32 = 0.45;

/// The height of a field, and how it handles lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// One line that scrolls to the side.
    Line { height: i32 },
    /// It grows with the text up to a number of rows. `y` is its lower edge.
    Grow { rows: usize },
    /// Several lines in an area of a fixed height.
    Area { height: i32 },
    /// The same with less space above the first line.
    Compact { height: i32 },
}

/// The rows of a text in a width.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub rect: Rect,
    source: String,
    rows: Vec<Range<usize>>,
    columns: usize,
    visible: usize,
    /// The part of the height for the first row.
    first_height: i32,
    is_line: bool,
    /// Parts of the text with the color of a heading.
    pub marks: Vec<Range<usize>>,
}

impl Layout {
    /// Place the field. It breaks the text again only if the text or the width changed.
    pub fn place(&mut self, ui: &Ui, text: &str, (x, y): (f32, i32), width: i32, shape: Shape) {
        let columns = ((width - 2 * FIELD_PADDING - 2) / ui.cell).max(1) as usize;
        let is_line = matches!(shape, Shape::Line { .. });
        if self.rows.is_empty()
            || self.columns != columns
            || self.is_line != is_line
            || self.source != text
        {
            text.clone_into(&mut self.source);
            self.rows = break_rows(text, if is_line { usize::MAX } else { columns });
        }
        self.columns = columns;
        self.is_line = is_line;
        let limit = match shape {
            Shape::Line { .. } => 1,
            Shape::Grow { rows } => rows,
            Shape::Area { height } => 1 + ((height - FIELD_HEIGHT).max(0) / ui.line) as usize,
            Shape::Compact { height } => {
                1 + ((height - ui.button_height()).max(0) / ui.line) as usize
            }
        };
        self.visible = self.rows.len().clamp(1, limit);
        let more = (self.visible as i32 - 1) * ui.line;
        let height = match shape {
            Shape::Line { height } | Shape::Area { height } | Shape::Compact { height } => height,
            Shape::Grow { .. } => FIELD_HEIGHT + more,
        };
        self.first_height = match shape {
            Shape::Area { height } => height.clamp(1, FIELD_HEIGHT),
            Shape::Compact { height } => height.clamp(1, ui.button_height()),
            Shape::Line { .. } | Shape::Grow { .. } => height - more,
        };
        let y = if matches!(shape, Shape::Grow { .. }) {
            y - height
        } else {
            y
        };
        self.rect = Rect::new(x, y as f32, width as f32, height as f32);
    }

    /// The height of the field with one row. The buttons beside a field have this height.
    pub fn row_height(&self) -> i32 {
        self.first_height
    }

    /// The first visible row at the end of the text.
    pub fn last_top(&self) -> usize {
        self.rows.len() - self.visible
    }

    fn bar(&self, ui: &Ui) -> Bar {
        let track = Rect {
            y: self.rect.y + 2.0,
            height: self.rect.height - 4.0,
            ..self.rect
        };
        Bar {
            track,
            visible: self.visible as i32,
            content: self.rows.len() as i32,
            minimum: ui.cell,
        }
    }
}

fn break_rows(text: &str, columns: usize) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut column) = (0, 0);
    for (at, c) in text.char_indices() {
        if c == '\n' {
            rows.push(start..at);
            start = at + 1;
            column = 0;
            continue;
        }
        if column == columns {
            rows.push(start..at);
            start = at;
            column = 0;
        }
        column += 1;
    }
    rows.push(start..text.len());
    rows
}

fn next(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(0, char::len_utf8)
}

fn previous(text: &str, at: usize) -> usize {
    at - text[..at].chars().next_back().map_or(0, char::len_utf8)
}

#[derive(PartialEq, Eq)]
pub enum Class {
    Space,
    Word,
    Punctuation,
}

pub fn class(c: char) -> Class {
    match c {
        ' ' | '\n' | '\t' | '\u{a0}' | '\u{2000}'..='\u{200a}' => Class::Space,
        'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '\u{80}'.. => Class::Word,
        _ => Class::Punctuation,
    }
}

fn word_left(text: &str, at: usize) -> usize {
    let before = text[..at].trim_end_matches(|c| class(c) == Class::Space);
    let Some(kind) = before.chars().next_back().map(class) else {
        return 0;
    };
    before.trim_end_matches(|c| class(c) == kind).len()
}

fn word_right(text: &str, at: usize) -> usize {
    let after = &text[at..];
    let Some(kind) = after.chars().next().map(class) else {
        return at;
    };
    let after = after.trim_start_matches(|c| class(c) == kind);
    let after = after.trim_start_matches(|c| class(c) == Class::Space);
    text.len() - after.len()
}

/// The text of a field.
pub enum Text<'a> {
    Edit(&'a mut String),
    Read(&'a str),
}

impl Text<'_> {
    pub fn get(&self) -> &str {
        match self {
            Self::Edit(text) => text,
            Self::Read(text) => text,
        }
    }
}

const SECRET_MARK: char = '*';

/// How a field takes keys and the pointer in this frame.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    pub enabled: bool,
    /// Enter adds a line. If not, only Shift+Enter does.
    pub enter_adds_line: bool,
}

/// The state of one field.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub caret: usize,
    pub anchor: usize,
    /// The first visible row.
    pub top: usize,
    /// The first visible column of one line.
    left: usize,
    columns: usize,
    pub focused: bool,
    /// Show a mark for each character, and never copy the text.
    is_secret: bool,
    dragging: bool,
    /// The caret is at the end of a soft wrap, not at the start of the next row.
    row_end: bool,
    highlight: f32,
    blink_start: f64,
    scroll: Drag,
    /// The pointer is over the field, and the wheel moves its text.
    pub takes_wheel: bool,
}

impl Editor {
    /// A field with the focus and the caret at the end of the text.
    pub fn at_end(text: &str, focused: bool, elapsed: f64) -> Self {
        Self {
            caret: text.len(),
            anchor: text.len(),
            focused,
            blink_start: elapsed,
            ..Self::default()
        }
    }

    /// A field for a value that nobody must see.
    pub fn secret() -> Self {
        Self {
            is_secret: true,
            ..Self::default()
        }
    }

    pub fn focus(&mut self, elapsed: f64) {
        self.focused = true;
        self.blink_start = elapsed;
    }

    fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// The text can change while a part of it is selected.
    pub fn keep_caret(&mut self, text: &str) {
        if !text.is_char_boundary(self.caret) || !text.is_char_boundary(self.anchor) {
            self.caret = text.len();
            self.anchor = text.len();
        }
    }

    pub fn replace(&mut self, text: &mut String, insert: &str) {
        let selection = self.selection();
        self.caret = selection.start + insert.len();
        self.anchor = self.caret;
        self.row_end = false;
        text.replace_range(selection, insert);
    }

    fn move_to(&mut self, caret: usize, select: bool) {
        self.caret = caret;
        self.row_end = false;
        if !select {
            self.anchor = caret;
        }
    }

    /// A soft wrap shares one position between the end of one row and the start of the next.
    fn row(&self, layout: &Layout) -> usize {
        let after = layout.rows.partition_point(|row| row.start <= self.caret);
        let row = after.saturating_sub(1);
        if self.row_end && row > 0 && layout.rows[row - 1].end == self.caret {
            row - 1
        } else {
            row
        }
    }

    fn point(&mut self, text: &str, row: &Range<usize>, column: usize) {
        let mut at = row.start;
        for _ in 0..column {
            if at >= row.end {
                break;
            }
            at = next(text, at);
        }
        self.caret = at;
        self.row_end = at == row.end;
    }

    /// Handle the keys of the frame. Returns true if the caret or the text changed.
    fn keys(&mut self, ui: &mut Ui, field: &mut Text, layout: &Layout, mode: Mode) -> bool {
        let (control, shift) = (ui.input.control(), ui.input.shift());
        let selection = self.selection();
        let row = self.row(layout);
        let length = field.get().len();
        let editable = matches!(field, Text::Edit(_));
        let pressed = |key| ui.input.pressed(key);
        let step = |key| ui.input.step(key);
        let mut changed = true;
        if control && pressed(Key::KEY_A) {
            self.move_to(length, true);
            self.anchor = 0;
        } else if control && (pressed(Key::KEY_C) || (editable && pressed(Key::KEY_X))) {
            changed = false;
            if !selection.is_empty() && !self.is_secret {
                let cut = pressed(Key::KEY_X);
                ui.copied = Some(field.get()[selection].to_owned());
                if cut && let Text::Edit(text) = field {
                    self.replace(text, "");
                    changed = true;
                }
            }
        } else if control && pressed(Key::KEY_V) {
            let pasted = ui.clipboard.as_deref().unwrap_or_default();
            let pasted = clean_paste(pasted, !layout.is_line);
            if let Text::Edit(text) = field
                && !pasted.is_empty()
            {
                self.replace(text, &pasted);
            }
        } else if step(Key::KEY_LEFT) || step(Key::KEY_RIGHT) {
            let left = step(Key::KEY_LEFT);
            let text = field.get();
            let caret = match (left, control) {
                (true, _) if !shift && !selection.is_empty() => selection.start,
                (false, _) if !shift && !selection.is_empty() => selection.end,
                (true, true) => word_left(text, self.caret),
                (true, false) => previous(text, self.caret),
                (false, true) => word_right(text, self.caret),
                (false, false) => next(text, self.caret),
            };
            self.move_to(caret, shift);
        } else if step(Key::KEY_HOME) {
            let start = if control { 0 } else { layout.rows[row].start };
            self.move_to(start, shift);
        } else if step(Key::KEY_END) {
            let end = if control {
                length
            } else {
                layout.rows[row].end
            };
            self.move_to(end, shift);
            self.row_end = true;
        } else if !layout.is_line && (step(Key::KEY_UP) || step(Key::KEY_DOWN)) {
            let up = step(Key::KEY_UP);
            let target = if up {
                row.checked_sub(1)
            } else {
                Some(row + 1)
            };
            if let Some(target) = target.and_then(|row| layout.rows.get(row)) {
                let column = field.get()[layout.rows[row].start..self.caret]
                    .chars()
                    .count();
                self.point(field.get(), target, column);
            }
            if !shift {
                self.anchor = self.caret;
            }
        } else if editable && (step(Key::KEY_BACKSPACE) || step(Key::KEY_DELETE)) {
            if selection.is_empty() {
                let text = field.get();
                self.anchor = match (step(Key::KEY_BACKSPACE), control) {
                    (true, true) => word_left(text, self.caret),
                    (true, false) => previous(text, self.caret),
                    (false, true) => word_right(text, self.caret),
                    (false, false) => next(text, self.caret),
                };
            }
            if let Text::Edit(text) = field {
                self.replace(text, "");
            }
        } else if editable
            && !layout.is_line
            && (shift || mode.enter_adds_line)
            && (step(Key::KEY_ENTER) || step(Key::KEY_KP_ENTER))
        {
            if let Text::Edit(text) = field {
                self.replace(text, "\n");
            }
        } else {
            changed = false;
        }
        while let Some(c) = ui.input.take_character() {
            if let Text::Edit(text) = field
                && !control
                && c >= ' '
                && c != '\u{7f}'
            {
                self.replace(text, c.encode_utf8(&mut [0; 4]));
                changed = true;
            }
        }
        changed
    }

    /// Handle the input of the frame. `layout` must have the place of the field, and has it again after
    /// a change of the text.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        field: &mut Text,
        layout: &mut Layout,
        shape: Shape,
        mode: Mode,
    ) {
        self.keep_caret(field.get());
        // Only one text has a selected part.
        if !ui.selection.is_empty() {
            self.anchor = self.caret;
        }
        let rect = layout.rect;
        // A field that grows keeps its lower edge.
        let y = if matches!(shape, Shape::Grow { .. }) {
            rect.bottom()
        } else {
            rect.y
        };
        let place = ((rect.x, y as i32), rect.width as i32);
        let mouse = ui.input.mouse();
        let enabled = mode.enabled;
        let hover = enabled && rect.contains(mouse) && ui.is_visible(mouse);
        let pressed = ui.input.clicked();
        let scrolls = enabled && layout.last_top() > 0;
        // The bar is thin, so the last cell of each row takes the press.
        let over_bar = scrolls && hover && mouse.x >= rect.right() - ui.cell as f32;
        if pressed {
            self.focused = hover;
            self.dragging = hover && !over_bar;
        }
        // The button of a fast click can be up already. The press still sets the caret.
        if !enabled || (!pressed && !ui.input.button_down()) {
            self.dragging = false;
        }
        let old_row = self.row(layout);
        self.takes_wheel = hover && layout.last_top() > 0;
        let wheel = if hover && !layout.is_line {
            ui.input.wheel_steps()
        } else {
            0
        };
        self.top = self.top.saturating_add_signed(-wheel as isize);
        self.top = self.top.min(layout.last_top());
        if scrolls {
            let mut top = self.top as i32;
            ui.scroll_bar(&layout.bar(ui), over_bar, &mut self.scroll, &mut top);
            self.top = top as usize;
        } else {
            self.scroll = Drag::default();
        }
        if self.dragging && !pressed {
            if mouse.y < rect.y {
                self.top = self.top.saturating_sub(1);
            }
            if mouse.y >= rect.bottom() {
                self.top += 1;
            }
        }
        self.top = self.top.min(layout.last_top());
        let mut reveal = self.columns != layout.columns;
        self.columns = layout.columns;
        if self.dragging {
            reveal |= self.drag(ui, field.get(), layout, mouse, pressed);
        }
        if enabled && self.focused && self.keys(ui, field, layout, mode) {
            let ((x, y), width) = place;
            layout.place(ui, field.get(), (x, y), width, shape);
            reveal = true;
            ui.selection.clear();
        }
        self.reveal(ui, field.get(), layout, old_row, reveal);
        let target = if enabled && self.focused {
            1.0
        } else if hover {
            HOVER_LIGHT
        } else {
            0.0
        };
        self.highlight = approach(self.highlight, target, ui.fade_step);
    }

    /// Move the caret to the pointer. Returns true if the caret must be visible.
    fn drag(&mut self, ui: &Ui, text: &str, layout: &Layout, mouse: Point, pressed: bool) -> bool {
        self.blink_start = ui.clock.elapsed;
        let rect = layout.rect;
        let cell = ui.cell as f32;
        let x = mouse.x - rect.x - FIELD_PADDING as f32;
        let y = mouse.y - rect.y - ((layout.first_height - ui.line) / 2) as f32;
        let row = (y / ui.line as f32).max(0.0) as usize;
        let row = self.top + row.min(layout.visible - 1);
        if layout.is_line && !pressed {
            if x < 0.0 {
                self.left = self.left.saturating_sub(1);
            }
            if x >= layout.columns as f32 * cell {
                self.left += 1;
            }
        }
        let column = ((x / cell + 0.5).max(0.0) as usize).min(layout.columns);
        let before = self.caret;
        self.point(text, &layout.rows[row], self.left + column);
        if pressed && !ui.input.shift() {
            self.anchor = self.caret;
        }
        pressed || before != self.caret
    }

    /// Keep the caret in the visible part.
    fn reveal(&mut self, ui: &Ui, text: &str, layout: &Layout, old_row: usize, reveal: bool) {
        let row = self.row(layout);
        if reveal || row != old_row {
            self.top = self
                .top
                .clamp((row + 1).saturating_sub(layout.visible), row);
            self.blink_start = ui.clock.elapsed;
        }
        self.top = self.top.min(layout.last_top());
        if !layout.is_line {
            self.left = 0;
            return;
        }
        let column = text[..self.caret].chars().count();
        // Text that fits does not scroll.
        let hidden = text.chars().count().saturating_sub(layout.columns);
        self.left = self
            .left
            .clamp(column.saturating_sub(layout.columns), column)
            .min(hidden);
    }

    /// The left end and the top of the first visible row of text.
    fn origin(ui: &Ui, layout: &Layout) -> (i32, i32) {
        let x = layout.rect.x as i32 + FIELD_PADDING;
        let y = layout.rect.y as i32 + (layout.first_height - ui.size) / 2;
        (x, y)
    }

    /// The row and the column of a position of the text on the screen. `None` if the row is not visible.
    pub fn place_of(&self, ui: &Ui, layout: &Layout, text: &str, at: usize) -> Option<Rect> {
        let after = layout.rows.partition_point(|row| row.start <= at);
        let row = after.saturating_sub(1);
        let visible = row.checked_sub(self.top)?;
        if visible >= layout.visible {
            return None;
        }
        let column = text[layout.rows[row].start..at].chars().count();
        let (x, y) = Self::origin(ui, layout);
        let (x, y) = (x + column as i32 * ui.cell, y + visible as i32 * ui.line);
        Some(Rect::at(x, y, ui.cell, ui.line))
    }

    /// Draw the text, the selection and the caret, without the box.
    pub fn draw(&self, ui: &mut Ui, layout: &Layout, text: &str, placeholder: &str, enabled: bool) {
        let rect = layout.rect;
        let colors = ui.field;
        let (cell, line) = (ui.cell, ui.line);
        let (x, y) = Self::origin(ui, layout);
        let padding = FIELD_PADDING as f32;
        ui.canvas.begin_clip(Rect::new(
            x as f32,
            rect.y,
            rect.width - 2.0 * padding,
            rect.height,
        ));
        if text.is_empty() {
            let color = if enabled {
                colors.muted
            } else {
                colors.disabled
            };
            for (i, c) in placeholder.chars().enumerate() {
                ui.glyph(c, x + i as i32 * cell, y, color);
            }
        }
        let selection = self.selection();
        let selected = colors
            .selection
            .mix(colors.selection_strong, self.highlight);
        let color = if enabled { colors.text } else { colors.muted };
        let selected_text = color.mix(colors.selected_text, self.highlight);
        let mark_color = ui.theme.heading;
        let caret_row = self.row(layout);
        let blink = ui.clock.elapsed + ui.clock.phases.caret - self.blink_start;
        let blink = blink.rem_euclid(CARET_PERIOD);
        let show_caret = enabled && self.focused && ui.has_keys && blink < CARET_PERIOD / 2.0;
        let first = self.top.min(layout.last_top());
        let visible = layout.rows.iter().enumerate().skip(first);
        for (i, (index, row)) in visible.take(layout.visible).enumerate() {
            let y = y + i as i32 * line;
            let left = x - self.left as i32 * cell;
            let mark = |column: i32| Rect::at(left + column * cell, y - 1, cell, line);
            let mut column = 0;
            for (at, c) in text[row.clone()].char_indices() {
                let is_selected = selection.contains(&(row.start + at));
                if is_selected {
                    ui.fill(mark(column), selected);
                }
                let c = if self.is_secret { SECRET_MARK } else { c };
                let is_marked = |mark: &Range<usize>| mark.contains(&(row.start + at));
                let color = if is_selected {
                    selected_text
                } else if layout.marks.iter().any(is_marked) {
                    mark_color
                } else {
                    color
                };
                ui.glyph(c, left + column * cell, y, color);
                column += 1;
            }
            if text[row.end..].starts_with('\n') && selection.contains(&row.end) {
                ui.fill(mark(column), selected);
            }
            if show_caret && index == caret_row {
                let column = text[row.start..self.caret].chars().count() as i32;
                let caret = Rect::at(
                    left + column * cell,
                    y - 1,
                    pixels(ui.scale, CARET_WIDTH),
                    ui.size + 2,
                );
                ui.fill(caret, colors.caret);
            }
        }
        ui.canvas.end_clip();
        if layout.last_top() > 0 {
            let thumb = layout.bar(ui).thumb(first as i32);
            let bar = Rect {
                x: rect.right() - pixels(ui.scale, 4) as f32,
                width: pixels(ui.scale, 2) as f32,
                ..thumb
            };
            ui.fill(bar, colors.caret);
        }
    }

    /// Add spoken text at the end of a field, after a space. A caret at the end moves with it.
    pub fn append_dictation(&mut self, text: &mut String, spoken: &str) {
        let end = text.len();
        append_dictation(text, spoken);
        if self.caret == end && self.anchor == end {
            self.move_to(text.len(), false);
            self.columns = 0; // Show the new end on the next frame.
        }
    }
}

/// The same for a field that is not visible.
pub fn append_dictation(text: &mut String, spoken: &str) {
    let spoken = spoken.trim_matches([' ', '\n', '\r', '\t']);
    if spoken.is_empty() {
        return;
    }
    if !text.is_empty() && !text.ends_with([' ', '\n', '\t']) {
        text.push(' ');
    }
    text.extend(
        spoken
            .chars()
            .map(|c| if c.is_ascii_control() { ' ' } else { c }),
    );
}

fn pixels(scale: f32, count: i32) -> i32 {
    (count as f32 * scale + 0.5) as i32
}

/// Line ends become newlines, or spaces in a field with one line. Tabs become spaces.
fn clean_paste(text: &str, multiline: bool) -> String {
    let line_end = if multiline { "\n" } else { " " };
    let text = text.replace("\r\n", "\n").replace(['\r', '\n'], line_end);
    text.replace('\t', " ")
        .chars()
        .filter(|c| *c == '\n' || !c.is_ascii_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, ui};
    use super::*;
    use crate::input::{Event, Modifiers, Poll};

    /// A field that is 20 characters wide.
    struct Field {
        ui: Ui,
        editor: Editor,
        layout: Layout,
        text: String,
        shape: Shape,
    }

    const WIDTH: i32 = 20 * 8 + 2 * FIELD_PADDING + 2;
    const GROW: Shape = Shape::Grow { rows: 3 };
    const LINE: Shape = Shape::Line { height: 30 };

    impl Field {
        fn new(shape: Shape, text: &str) -> Self {
            Self {
                ui: ui(),
                editor: Editor::at_end(text, true, 0.0),
                layout: Layout::default(),
                text: text.into(),
                shape,
            }
        }

        fn frame(&mut self) {
            frame(&mut self.ui);
            let mode = Mode {
                enabled: true,
                enter_adds_line: false,
            };
            self.layout
                .place(&self.ui, &self.text, (0.0, 200), WIDTH, self.shape);
            let mut text = Text::Edit(&mut self.text);
            self.editor
                .update(&mut self.ui, &mut text, &mut self.layout, self.shape, mode);
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) -> &mut Self {
            self.ui.input.push(Event::Key { key, modifiers });
            self.frame();
            self
        }

        fn typed(&mut self, text: &str) -> &mut Self {
            text.chars()
                .for_each(|c| self.ui.input.push(Event::Text(c)));
            self.frame();
            self
        }

        fn click(&mut self, x: f32, y: f32, down: bool) -> &mut Self {
            self.ui.input.add(Poll {
                click: down,
                button_down: true,
                mouse: Point::new(x, y),
                ..Poll::default()
            });
            self.frame();
            self
        }
    }

    const PLAIN: Modifiers = Modifiers {
        shift: false,
        control: false,
        alt: false,
        logo: false,
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..PLAIN
    };
    const CONTROL: Modifiers = Modifiers {
        control: true,
        ..PLAIN
    };

    #[test]
    fn text_is_typed_and_deleted() {
        let mut field = Field::new(GROW, "");
        field.typed("h\u{e9}llo w").key(Key::KEY_BACKSPACE, PLAIN);
        assert_eq!(field.text, "h\u{e9}llo ");
        field.key(Key::KEY_HOME, PLAIN).key(Key::KEY_DELETE, PLAIN);
        assert_eq!(field.text, "\u{e9}llo ");
        field.key(Key::KEY_RIGHT, PLAIN).typed("-");
        assert_eq!(field.text, "\u{e9}-llo ");
        field.key(Key::KEY_ENTER, SHIFT).key(Key::KEY_ENTER, PLAIN);
        assert_eq!(field.text, "\u{e9}-\nllo ");
    }

    #[test]
    fn words_have_their_own_steps() {
        let text = "one, two_2  \u{e9}t\u{e9}";
        assert_eq!(word_left(text, text.len()), 12);
        assert_eq!(word_left(text, 12), 5);
        assert_eq!(word_left(text, 5), 3);
        assert_eq!(word_right(text, 0), 3);
        assert_eq!(word_right(text, 3), 5);
        assert_eq!(word_right(text, 5), 12);
        assert_eq!(word_right(text, text.len()), text.len());
        let mut field = Field::new(GROW, "one two");
        field.key(Key::KEY_BACKSPACE, CONTROL);
        assert_eq!(field.text, "one ");
    }

    #[test]
    fn the_clipboard_works_with_the_selection() {
        let mut field = Field::new(GROW, "one two");
        field.key(
            Key::KEY_LEFT,
            Modifiers {
                shift: true,
                ..CONTROL
            },
        );
        field.key(Key::KEY_C, CONTROL);
        assert_eq!(field.ui.copied.as_deref(), Some("two"));
        field.key(Key::KEY_A, CONTROL).key(Key::KEY_X, CONTROL);
        assert_eq!(field.ui.copied.as_deref(), Some("one two"));
        assert_eq!(field.text, "");
        field.ui.clipboard = Some("a\tb\r\nc\u{1}".into());
        field.key(Key::KEY_V, CONTROL);
        assert_eq!(field.text, "a b\nc");
        let mut line = Field::new(LINE, "");
        line.ui.clipboard = Some("a\nb".into());
        line.key(Key::KEY_V, CONTROL);
        assert_eq!(line.text, "a b");
    }

    #[test]
    fn a_long_line_wraps_and_the_field_grows() {
        let mut field = Field::new(GROW, &"a".repeat(45));
        field.frame();
        assert_eq!(field.layout.rows.len(), 3);
        assert_eq!(field.layout.rect.height, (FIELD_HEIGHT + 2 * 21) as f32);
        assert_eq!(field.layout.rect.bottom(), 200.0);
        field.typed("\u{e9}\u{e9}").key(Key::KEY_ENTER, SHIFT);
        assert_eq!((field.layout.rows.len(), field.editor.top), (4, 1));
        assert_eq!(field.layout.rect.bottom(), 200.0);
        // Up keeps the column. A wrapped row has two positions for its end.
        field.key(Key::KEY_UP, PLAIN).key(Key::KEY_END, PLAIN);
        field.key(Key::KEY_UP, PLAIN).key(Key::KEY_END, PLAIN);
        assert_eq!(field.editor.caret, 40);
        assert_eq!(field.editor.row(&field.layout), 1);
        field.key(Key::KEY_UP, PLAIN);
        assert_eq!(field.editor.caret, 20);
    }

    #[test]
    fn the_pointer_selects_text() {
        let mut field = Field::new(GROW, "hello world");
        field.frame();
        let y = field.layout.rect.y + 20.0;
        let x = |column: f32| FIELD_PADDING as f32 + column * 8.0;
        field.click(x(2.0), y, true).click(x(5.0), y, false);
        assert_eq!(field.editor.selection(), 2..5);
        field.typed("y");
        assert_eq!(field.text, "hey world");
        field.click(x(0.0), 500.0, true);
        assert!(!field.editor.focused);
        field.typed("z");
        assert_eq!(field.text, "hey world");
    }

    #[test]
    fn one_line_scrolls_to_its_caret() {
        let mut field = Field::new(LINE, "");
        field.typed(&"abcdefghij".repeat(3));
        assert_eq!(field.editor.left, 10);
        field.key(Key::KEY_HOME, PLAIN);
        assert_eq!(field.editor.left, 0);
        assert_eq!(field.layout.rows.len(), 1);
    }

    #[test]
    fn a_read_only_field_only_copies() {
        let mut field = Field::new(GROW, "text");
        let read = |field: &mut Field, key| {
            field.ui.input.push(Event::Key {
                key,
                modifiers: CONTROL,
            });
            field.ui.input.push(Event::Text('x'));
            frame(&mut field.ui);
            let text = field.text.clone();
            field
                .layout
                .place(&field.ui, &text, (0.0, 200), WIDTH, GROW);
            let mode = Mode {
                enabled: true,
                enter_adds_line: true,
            };
            field.editor.update(
                &mut field.ui,
                &mut Text::Read(&text),
                &mut field.layout,
                GROW,
                mode,
            );
        };
        read(&mut field, Key::KEY_A);
        read(&mut field, Key::KEY_X);
        read(&mut field, Key::KEY_C);
        // The text events are between the keys.
        for _ in 0..4 {
            read(&mut field, Key::KEY_C);
        }
        assert_eq!(field.ui.copied.as_deref(), Some("text"));
    }

    #[test]
    fn dictation_goes_to_the_end() {
        let mut text = String::from("Hello");
        let mut editor = Editor::at_end(&text, true, 0.0);
        editor.append_dictation(&mut text, " big\nworld ");
        assert_eq!(text, "Hello big world");
        assert_eq!(editor.caret, text.len());
        editor.caret = 0;
        editor.append_dictation(&mut text, "!");
        assert_eq!((text.as_str(), editor.caret), ("Hello big world !", 0));
    }

    #[test]
    fn a_shorter_text_moves_the_caret() {
        let mut editor = Editor::at_end("hello", true, 0.0);
        editor.keep_caret("\u{e9}");
        assert_eq!(editor.caret, 2);
    }
}
