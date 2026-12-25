//! The conversation of an agent as boxes that scroll.

use std::sync::Arc;

use office_core::ids::AgentId;
use office_core::transcript::{Record, RecordBody, RecordId, ToolState};

use super::canvas::{Color, Rect};
use super::chat::Style;
use super::markdown::{self, Glyph, Rows, Style as TextStyle};
use super::scroll::{Bar, Drag};
use super::{GAP, Ui, columns};
use crate::input::Key;

/// Inside the border of a message.
const TEXT_PAD: i32 = 4;
const MESSAGE_WIDTH_PART: f32 = 0.9;
pub const WHEEL_ROWS: i32 = 3;
const CARET_COLUMNS: i32 = 2;
const STATE_COLUMNS: i32 = 5;
const QUEUED: &str = "Queued";
const EMPTY: &str = "No messages yet";

/// The colors of a text.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub text: Color,
    pub muted: Color,
    pub strong: Color,
    pub link: Color,
    pub code: Color,
    pub rule: Color,
}

/// The colors of a message between two agents.
#[derive(Clone, Copy, Debug)]
pub struct MemoColors {
    pub fill: Color,
    pub border: Color,
    pub head: Color,
    pub text: Color,
}

/// A label in a small box.
struct Tag {
    label: &'static str,
    fill: Color,
    border: Color,
    text: Color,
}

/// What the bubble shows of a record. It has no tool calls.
enum Kind<'a> {
    Message {
        text: &'a str,
        user: bool,
        queued: bool,
    },
    Memo {
        text: &'a str,
        names: String,
        state: ToolState,
        outgoing: bool,
    },
}

fn kind(record: &Record) -> Option<Kind<'_>> {
    let message =
        |text: &'_ String, user, queued| (!text.trim().is_empty()).then_some((user, queued));
    let (text, (user, queued)) = match &record.body {
        RecordBody::User { text } => (text, message(text, true, false)?),
        RecordBody::Queued { text } => (text, message(text, true, true)?),
        RecordBody::Assistant { text } => (text, message(text, false, false)?),
        RecordBody::PeerIn(memo) | RecordBody::PeerOut(memo) => {
            return Some(Kind::Memo {
                text: &memo.text,
                names: format!("{} -> {}", memo.sender, memo.recipient),
                state: memo.state,
                outgoing: matches!(record.body, RecordBody::PeerOut(_)),
            });
        }
        RecordBody::Btw { .. }
        | RecordBody::Tool(_)
        | RecordBody::Background { .. }
        | RecordBody::Attach { .. }
        | RecordBody::Preview { .. } => return None,
    };
    let text = text.trim();
    Some(Kind::Message { text, user, queued })
}

#[derive(Debug)]
struct Entry {
    record: Arc<Record>,
    rows: Rows,
    /// The columns of a message box.
    columns: i32,
    /// The width of the layout, or zero.
    width: i32,
}

#[derive(Debug, Default)]
pub struct History {
    agent: Option<AgentId>,
    entries: Vec<Entry>,
    /// Pixels from the end.
    pub scroll: i32,
    limit: i32,
    content: i32,
    drag: Drag,
}

fn text_pad(ui: &Ui) -> i32 {
    TEXT_PAD + ui.border
}

fn memo_head(ui: &Ui) -> i32 {
    ui.line + 2 * ui.border
}

impl Entry {
    fn head(&self, ui: &Ui) -> i32 {
        let queued = matches!(self.record.body, RecordBody::Queued { .. });
        if queued { ui.line } else { 0 }
    }

    fn height(&self, ui: &Ui) -> i32 {
        let head = match self.record.body {
            RecordBody::PeerIn(_) | RecordBody::PeerOut(_) => memo_head(ui),
            _ => self.head(ui),
        };
        self.rows.count as i32 * ui.line + head + 2 * text_pad(ui)
    }

    fn place(&mut self, ui: &Ui, width: i32) {
        if self.width == width {
            return;
        }
        self.width = width;
        let inner = |width: i32| (width - 2 * text_pad(ui)) / ui.cell;
        let message = inner((width as f32 * MESSAGE_WIDTH_PART) as i32).max(1);
        let details = (inner(width) - CARET_COLUMNS - 1).max(1);
        match kind(&self.record) {
            Some(Kind::Memo { text, .. }) => {
                self.rows = markdown::layout(text, details as usize);
            }
            Some(Kind::Message { text, queued, .. }) => {
                self.rows = markdown::layout(text, message as usize);
                self.columns = if queued { columns(QUEUED) } else { 1 };
                for glyph in &self.rows.glyphs {
                    let wide = TextStyle::CODE_ROW.with(TextStyle::RULE);
                    let used = if glyph.style.has(wide) {
                        message
                    } else {
                        glyph.column as i32 + 1
                    };
                    self.columns = self.columns.max(used);
                }
            }
            None => {}
        }
    }
}

impl History {
    /// Take the records. An entry that did not change keeps its layout.
    pub fn update(&mut self, agent: AgentId, records: &[Arc<Record>]) {
        if self.agent != Some(agent) {
            *self = Self {
                agent: Some(agent),
                ..Self::default()
            };
        }
        let mut old = std::mem::take(&mut self.entries).into_iter().peekable();
        for record in records.iter().filter(|record| kind(record).is_some()) {
            let before = |id: RecordId| move |entry: &Entry| entry.record.id < id;
            while old.next_if(before(record.id)).is_some() {}
            let same = old.next_if(|entry| entry.record == *record);
            self.entries.push(same.unwrap_or_else(|| Entry {
                record: record.clone(),
                rows: Rows::default(),
                columns: 1,
                width: 0,
            }));
        }
    }

    /// Place all entries in a width. Returns the height of all of them.
    pub fn height(&mut self, ui: &Ui, width: i32) -> i32 {
        let mut content = GAP * (self.entries.len() as i32 - 1).max(0);
        for entry in &mut self.entries {
            entry.place(ui, width);
            content += entry.height(ui);
        }
        // Keep the same text in view while the agent writes below it.
        if self.scroll > 0 {
            self.scroll = (self.scroll + content - self.content).max(0);
        }
        self.content = content;
        content
    }

    pub fn draw(&mut self, ui: &mut Ui, style: &Style, area: Rect, enabled: bool) {
        let bar = 2 * ui.border;
        let height = area.height as i32;
        self.limit = (self.content - height).max(0);
        if enabled {
            if area.contains(ui.input.mouse()) {
                self.scroll += (ui.input.wheel() * (WHEEL_ROWS * ui.line) as f32) as i32;
            }
            if ui.input.step(Key::KEY_PAGE_UP) {
                self.scroll += height - ui.line;
            }
            if ui.input.step(Key::KEY_PAGE_DOWN) {
                self.scroll -= height - ui.line;
            }
        }
        self.scroll = self.scroll.clamp(0, self.limit);
        if self.limit > 0 {
            // The scroll counts from the end, but the bar counts from the start.
            let mut offset = self.limit - self.scroll;
            let track = Rect {
                x: area.right() - (2 * bar) as f32,
                width: (2 * bar) as f32,
                ..area
            };
            ui.chat_bar(
                style,
                track,
                bar,
                self.content,
                enabled,
                &mut self.drag,
                &mut offset,
            );
            self.scroll = self.limit - offset;
        }
        let (x, y) = (area.x as i32, area.y as i32);
        if self.entries.is_empty() {
            let columns = area.width as i32 / ui.cell;
            ui.text(EMPTY, x, y, columns, style.ink.muted);
            return;
        }
        ui.canvas.begin_clip(area);
        let view = Rect {
            width: area.width - (2 * bar) as f32,
            ..area
        };
        let mut y = y - self.limit + self.scroll;
        for entry in &self.entries {
            let height = entry.height(ui);
            if y as f32 >= area.bottom() {
                break;
            }
            if (y + height) as f32 > area.y {
                entry.draw(ui, style, view, y);
            }
            y += height + GAP;
        }
        ui.canvas.end_clip();
    }
}

impl Entry {
    fn draw(&self, ui: &mut Ui, style: &Style, view: Rect, y: i32) {
        match kind(&self.record) {
            Some(Kind::Message { user, queued, .. }) => {
                self.draw_message(ui, style, view, y, user, queued);
            }
            Some(Kind::Memo {
                names,
                state,
                outgoing,
                ..
            }) => self.draw_memo(ui, style, view, y, (&names, state, outgoing)),
            None => {}
        }
    }

    fn draw_message(
        &self,
        ui: &mut Ui,
        style: &Style,
        view: Rect,
        y: i32,
        user: bool,
        queued: bool,
    ) {
        let pad = text_pad(ui);
        let width = self.columns * ui.cell + 2 * pad;
        let x = if user {
            view.right() as i32 - width
        } else {
            view.x as i32
        };
        let (border, fill, ink) = if user {
            (style.user_border, style.user_fill, &style.user_ink)
        } else {
            (style.agent_border, style.agent_fill, &style.ink)
        };
        ui.bordered(Rect::at(x, y, width, self.height(ui)), border, fill);
        let y = y + pad;
        if queued {
            ui.text(QUEUED, x + pad, y, self.columns, ink.text);
        }
        let y = y + self.head(ui);
        ui.rows(&self.rows, ink, view, (x + pad, y), x + width - pad);
    }

    /// A message between two agents. It is always open.
    fn draw_memo(
        &self,
        ui: &mut Ui,
        style: &Style,
        view: Rect,
        y: i32,
        (names, state, outgoing): (&str, ToolState, bool),
    ) {
        let colors = if outgoing {
            &style.memo_out
        } else {
            &style.memo_in
        };
        let (cell, line, b) = (ui.cell, ui.line, ui.border);
        let (pad, head) = (text_pad(ui), memo_head(ui));
        let (left, width) = (view.x as i32, view.width as i32);
        ui.bordered(
            Rect::at(left, y, width, self.height(ui)),
            colors.border,
            colors.fill,
        );
        ui.fill(
            Rect::at(left + b, y + b, width - 2 * b, head - 2 * b),
            colors.head,
        );
        ui.fill(
            Rect::at(left + b, y + head - b, width - 2 * b, (b / 2).max(1)),
            colors.border,
        );
        let (mut x, mut right) = (left + pad, left + width - pad);
        let middle = y + head / 2;
        let tag = Tag {
            label: if outgoing { "SENT" } else { "MEMO" },
            fill: colors.fill,
            border: colors.border,
            text: colors.text,
        };
        let used = columns(tag.label) + 2;
        ui.tag(&tag, x, middle, used);
        x += (used + 1) * cell;
        // A delivered message needs no more words.
        if state != ToolState::Done {
            right -= STATE_COLUMNS * cell;
            let tag = ui.state_tag(state);
            ui.tag(&tag, right, middle, STATE_COLUMNS);
            right -= cell;
        }
        if right > x {
            ui.text(names, x, middle - line / 2, (right - x) / cell, colors.text);
        }
        let ink = Ink {
            text: style.ink.text,
            muted: style.ink.muted,
            strong: colors.text,
            link: colors.text,
            code: colors.head,
            rule: colors.border,
        };
        let at = (left + pad, y + head + TEXT_PAD);
        ui.rows(&self.rows, &ink, view, at, left + width - pad);
    }
}

impl Ui {
    fn state_tag(&self, state: ToolState) -> Tag {
        let theme = &self.theme;
        let (label, fill, border, text) = match state {
            ToolState::Running => ("RUN", theme.run, theme.run_border, theme.run_text),
            ToolState::Done => ("OK", theme.ok, theme.ok_border, theme.ok_text),
            ToolState::Failed => ("ERR", theme.err, theme.err_border, theme.err_text),
            ToolState::Unfinished => ("OFF", theme.tool, theme.tool_border, theme.muted),
        };
        Tag {
            label,
            fill,
            border,
            text,
        }
    }

    /// Text in the center of a small box. `middle` is the center of its height.
    fn tag(&mut self, tag: &Tag, x: i32, middle: i32, columns: i32) {
        let used = self::columns(tag.label);
        let area = Rect::at(x, middle - self.line / 2, columns * self.cell, self.line);
        self.fill(area, tag.border);
        self.fill(area.shrink((self.border / 2).max(1) as f32), tag.fill);
        let x = x + (columns - used) * self.cell / 2;
        self.text(tag.label, x, area.y as i32, used, tag.text);
    }

    /// A scrollbar in pixels. All of the track takes the pointer, but the bar has the given width at its
    /// right end.
    #[expect(clippy::too_many_arguments, reason = "the bar has no state of its own")]
    pub fn chat_bar(
        &mut self,
        style: &Style,
        track: Rect,
        width: i32,
        content: i32,
        enabled: bool,
        drag: &mut Drag,
        offset: &mut i32,
    ) {
        let bar = Bar {
            track,
            visible: track.height as i32,
            content,
            minimum: self.line,
        };
        let hover = enabled && track.contains(self.input.mouse());
        let thumb = self.scroll_bar(&bar, hover, drag, offset);
        let bar = Rect {
            x: thumb.right() - width as f32,
            width: width as f32,
            ..thumb
        };
        self.fill(bar, style.thumb);
    }

    /// Draw the rows that are in the view. `right` is the end of the lines over the full width.
    pub fn rows(&mut self, rows: &Rows, ink: &Ink, view: Rect, (x, y): (i32, i32), right: i32) {
        let line = self.line;
        // The rows are sorted, so skip those above the visible area.
        let first = rows
            .glyphs
            .partition_point(|glyph| (y + (glyph.row as i32 + 1) * line) as f32 <= view.y);
        for glyph in &rows.glyphs[first..] {
            let y = y + glyph.row as i32 * line;
            if y as f32 >= view.bottom() {
                break;
            }
            let x = x + glyph.column as i32 * self.cell;
            self.styled(glyph, ink, (x, y), right);
        }
    }

    fn styled(&mut self, glyph: &Glyph, ink: &Ink, (x, y): (i32, i32), right: i32) {
        let (cell, line, size, style) = (self.cell, self.line, self.size, glyph.style);
        if style.has(TextStyle::CODE_ROW) {
            self.fill(Rect::at(x, y, right - x, line), ink.code);
            return;
        }
        if style.has(TextStyle::RULE) {
            self.fill(Rect::at(x, y + line / 2, right - x, 1), ink.rule);
            return;
        }
        let color = if style.has(TextStyle::LINK) {
            ink.link
        } else if style.has(TextStyle::DIM) {
            ink.muted
        } else if style.has(TextStyle::HEADING.with(TextStyle::EM)) {
            ink.strong
        } else {
            ink.text
        };
        if style.has(TextStyle::CODE) {
            self.fill(Rect::at(x, y, cell, line), ink.code);
        }
        let y = y + (line - size) / 2;
        self.glyph(glyph.c, x, y, color);
        if style.has(TextStyle::STRONG) {
            self.glyph(glyph.c, x + 1, y, color);
        }
        if style.has(TextStyle::LINK) {
            self.fill(Rect::at(x, y + size, cell, 1), color);
        }
        if style.has(TextStyle::STRIKE) {
            self.fill(Rect::at(x, y + size / 2, cell, 1), color);
        }
    }
}
