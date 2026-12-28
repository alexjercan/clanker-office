//! The drawing of the conversation: messages, memos, and the cards of the tool calls.

use office_core::agent::Avatar;
use office_core::api::{AgentView, FloorView};
use office_core::ids::{AgentId, FileId};
use office_core::transcript::{RecordId, ToolState};

use super::canvas::{Color, Rect, Shade};
use super::chat::Style;
use super::clock::TimeFormat;
use super::history::{Entry, Ink, Kind, RowKey};
use super::markdown::{BlockKind, Glyph, Rows, Style as TextStyle};
use super::scroll::{Bar, Drag};
use super::selection::{Marked, Sheet, TextId};
use super::{BORDER, GAP, Ui, columns};
use crate::assets;
use crate::tool::{Display, Icon, Item, Pill, Tool};

/// Inside the border of a message.
pub const TEXT_PAD: i32 = 4;
/// Between two cards, and inside the edges of a card.
pub const CARD_GAP: i32 = 3;
pub const CARET_COLUMNS: i32 = 2;
const CARET_ROWS: i32 = 4;
const STATE_COLUMNS: i32 = 5;
const PORTRAIT: i32 = 32;
const PILL_COLUMNS: i32 = 10;
/// A text at the right end shows only if there is this many times more space.
const FACT_SPACE: i32 = 3;
pub const MUTED_FADE: f32 = 0.6;

const QUEUED: &str = "Queued";
const USER: &str = "You";
const UNKNOWN_AGENT: &str = "Unknown agent";
const COPY: &str = "Copy";
const COPIED: &str = "Copied!";
const COPIED_ALL: &str = "Copied.";
const OPEN: &str = "Open";
const GROUP: &str = "Group";
const DETAILS: &str = "Details";
const SELF_MARK: &str = "YOU";
const LEFT: &str = "Left the office";

/// The agents that the cards can name.
#[derive(Clone, Copy)]
pub struct People<'a> {
    pub floor: &'a FloorView,
    /// The agent of this conversation.
    pub own: AgentId,
}

impl<'a> People<'a> {
    fn agent(&self, id: AgentId) -> Option<&'a AgentView> {
        self.floor.agent(id)
    }

    /// `None` also if several agents have the name.
    pub fn only(&self, name: &str) -> Option<AgentId> {
        let agents = self.floor.agents.iter();
        let mut named = agents.filter(|agent| agent.summary.name == name);
        let agent = named.next()?;
        named.next().is_none().then_some(agent.summary.id)
    }

    pub fn name(&self, id: AgentId) -> Option<&'a str> {
        Some(&self.agent(id)?.summary.name)
    }

    fn face(&self, name: &str) -> Option<Avatar> {
        let mut agents = self.floor.agents.iter();
        let agent = agents.find(|agent| agent.summary.name == name)?;
        Some(agent.summary.avatar)
    }
}

/// A label in a small box.
struct Tag<'a> {
    label: &'a str,
    fill: Color,
    border: Color,
    text: Color,
}

/// One line of a card.
struct Row<'a> {
    /// The name of the control.
    name: &'a str,
    icon: Icon,
    label: &'a str,
    target: &'a str,
    note: &'a str,
    fact: &'a str,
    state: ToolState,
    open: bool,
    indent: i32,
}

/// What the user did with the conversation.
#[derive(Debug, Default)]
pub struct News {
    pub toggled: Option<RowKey>,
    /// The Copy button of this record.
    pub copied: Option<RecordId>,
    pub notice: Option<&'static str>,
}

/// Draws the entries in the visible part of the history.
pub struct Painter<'a> {
    pub ui: &'a mut Ui,
    pub style: &'a Style,
    pub people: People<'a>,
    pub view: Rect,
    pub enabled: bool,
    /// This record shows that it is copied.
    pub copied: Option<RecordId>,
    pub news: News,
}

/// A small button keeps the width of its longest label.
fn action_columns(label: &str) -> i32 {
    2 + columns(if label == COPY { COPIED } else { label })
}

impl Ui {
    pub fn text_pad(&self) -> i32 {
        TEXT_PAD + self.border
    }

    fn portrait_size(&self) -> i32 {
        PORTRAIT * (self.border / BORDER).max(1)
    }

    pub fn portrait_columns(&self) -> i32 {
        self.portrait_size() / self.cell
    }

    pub fn row_height(&self) -> i32 {
        self.line.max(self.icon_size()) + 2 * self.border + 2 * CARD_GAP
    }

    fn details_bar(&self) -> i32 {
        self.line + CARD_GAP
    }

    /// On the computer a memo has the face of the sender.
    fn memo_head(&self, work: bool) -> i32 {
        let face = if work { self.portrait_size() } else { 0 };
        face.max(self.line) + 2 * self.border
    }

    /// The line above a message. On the computer it has the name and the Copy button.
    fn message_head(&self, work: bool, queued: bool) -> i32 {
        match (work, queued) {
            (true, _) => self.line + CARD_GAP,
            (false, true) => self.line,
            (false, false) => 0,
        }
    }

    fn item_height(&self, item: &Item) -> i32 {
        let text = match item {
            Item::Agent { .. } => self.portrait_size().max(3 * self.line),
            Item::File { .. } => 2 * self.line,
            Item::Job { .. } => self.line,
        };
        text + 2 * (self.border + CARD_GAP)
    }

    fn items_height(&self, entry: &Entry) -> i32 {
        let items = &entry.body.items;
        let Some(first) = items.first() else {
            return 0;
        };
        let rows = items.len().div_ceil(entry.roster) as i32;
        rows * (self.item_height(first) + CARD_GAP) - CARD_GAP
    }

    /// The terminal below an open card: the bar, the items, and the text.
    fn details_height(&self, entry: &Entry) -> i32 {
        let items = self.items_height(entry);
        let gap = if items > 0 && entry.rows.count > 0 {
            GAP
        } else {
            0
        };
        let text = entry.rows.count as i32 * self.line;
        self.details_bar() + items + gap + text + 2 * TEXT_PAD + self.border
    }

    /// The height without the row of a group.
    pub fn entry_height(&self, entry: &Entry, work: bool) -> i32 {
        let text = entry.rows.count as i32 * self.line;
        match entry.kind {
            Kind::Message { queued, .. } => {
                text + self.message_head(work, queued) + 2 * self.text_pad()
            }
            Kind::Memo { .. } => text + self.memo_head(work) + 2 * self.text_pad(),
            _ if entry.hidden => 0,
            _ if entry.is_empty() => self.row_height(),
            _ => self.row_height() + self.details_height(entry),
        }
    }

    pub fn block_height(&self, entry: &Entry, work: bool) -> i32 {
        let height = self.entry_height(entry, work);
        match (entry.group, entry.hidden) {
            (0, _) => height,
            (_, true) => height + self.row_height(),
            (_, false) => height + self.row_height() + CARD_GAP,
        }
    }

    fn state_tag(&self, state: ToolState) -> Tag<'static> {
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

    fn pill_tag<'a>(&self, pill: &'a Pill) -> Tag<'a> {
        Tag {
            label: &pill.text,
            ..self.state_tag(pill.state)
        }
    }

    /// A small box with a thin border.
    pub fn small_box(&mut self, area: Rect, border: Color, fill: Color) {
        self.fill(area, border);
        self.fill(area.shrink((self.border / 2).max(1) as f32), fill);
    }

    /// Text in the center of a small box. `middle` is the center of its height.
    fn tag(&mut self, tag: &Tag, x: i32, middle: i32, columns: i32) {
        let used = self::columns(tag.label);
        let area = Rect::at(x, middle - self.line / 2, columns * self.cell, self.line);
        self.small_box(area, tag.border, tag.fill);
        let x = x + (columns - used) * self.cell / 2;
        self.text(tag.label, x, area.y as i32, used, tag.text);
    }

    pub fn icon(&mut self, icon: Icon, area: Rect) {
        self.image(assets::Sheet::ToolIcons, icon as usize, area);
    }

    /// A small triangle of pixels. It points right, or down when the row is open.
    fn caret(&mut self, x: i32, middle: i32, open: bool) {
        let (pixel, color) = ((self.border / 2).max(1), self.theme.tool_accent);
        for i in 0..CARET_ROWS {
            let length = 2 * (CARET_ROWS - i) - 1;
            let area = if open {
                let y = middle + (i - CARET_ROWS / 2) * pixel;
                Rect::at(x + i * pixel, y, length * pixel, pixel)
            } else {
                let y = middle - (CARET_ROWS - 1 - i) * pixel;
                Rect::at(x + (i + 1) * pixel, y, pixel, length * pixel)
            };
            self.fill(area, color);
        }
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

    /// Draw the rows that are in the view. `sheet.right` is the end of the lines over the full width. The user
    /// can select the text. Returns the selected part.
    pub fn rows(&mut self, rows: &Rows, ink: &Ink, sheet: &Sheet) -> Marked {
        let marked = self.select(rows, sheet);
        self.draw_rows(rows, ink, sheet, marked);
        marked
    }

    /// The same for a text that has its selected part already.
    pub fn draw_rows(&mut self, rows: &Rows, ink: &Ink, sheet: &Sheet, marked: Marked) {
        let ((x, y), view, right) = (sheet.at, sheet.view, sheet.right);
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
            let is_selected = marked.has(glyph.row, glyph.column, 1);
            self.styled(glyph, ink, (x, y), right, is_selected);
        }
        let color = self.field.selection_strong;
        for row in marked.line_ends(rows) {
            let y = y + row as i32 * line;
            if (y + line) as f32 > view.y && (y as f32) < view.bottom() {
                let x = x + rows.end_of(row) as i32 * self.cell;
                self.fill(Rect::at(x, y, self.cell, line), color);
            }
        }
    }

    fn styled(
        &mut self,
        glyph: &Glyph,
        ink: &Ink,
        (x, y): (i32, i32),
        right: i32,
        is_selected: bool,
    ) {
        let (cell, line, size, style) = (self.cell, self.line, self.size, glyph.style);
        if style.has(TextStyle::CODE_ROW) {
            self.fill(Rect::at(x, y, right - x, line), ink.code);
            return;
        }
        if style.has(TextStyle::RULE) {
            self.fill(Rect::at(x, y + line / 2, right - x, 1), ink.rule);
            return;
        }
        if style.has(TextStyle::BAR) {
            let bar = Rect::at(x, y, self.border + self.border / 2, line);
            self.fill(bar, self.theme.border_active);
            return;
        }
        let theme = &self.theme;
        // The styles of the tool cards have the colors of the theme.
        let marks = [
            (
                TextStyle::ADDED,
                theme.diff_added_text,
                Some(theme.diff_added),
            ),
            (
                TextStyle::REMOVED,
                theme.diff_removed_text,
                Some(theme.diff_removed),
            ),
            (TextStyle::HUNK, theme.diff_hunk, None),
            (TextStyle::PROMPT, theme.term_strong, None),
            (TextStyle::OK, theme.ok_text, Some(theme.ok)),
            (TextStyle::RUN, theme.run_text, Some(theme.run)),
            (TextStyle::ERROR, theme.err_text, Some(theme.err)),
        ];
        let mark = marks.into_iter().find(|(mark, ..)| style.has(*mark));
        let color = if let Some((_, color, _)) = mark {
            color
        } else if style.has(TextStyle::LINK) {
            ink.link
        } else if style.has(TextStyle::DIM) {
            ink.muted
        } else if style.has(TextStyle::HEADING.with(TextStyle::EM)) {
            ink.strong
        } else {
            ink.text
        };
        if style.has(TextStyle::ADDED.with(TextStyle::REMOVED)) {
            // A changed line has its color up to the edge.
            if let Some((_, _, Some(fill))) = mark.filter(|_| glyph.column == 0) {
                self.fill(Rect::at(x, y, right - x, line), fill);
            }
        } else if let Some((_, _, Some(fill))) = mark {
            self.fill(Rect::at(x, y, cell, line), fill);
        } else if style.has(TextStyle::CODE) {
            self.fill(Rect::at(x, y, cell, line), ink.code);
        }
        // The same look as in a text field.
        let color = if is_selected && !style.has(TextStyle::NO_TEXT) {
            self.fill(Rect::at(x, y, cell, line), self.field.selection_strong);
            self.field.selected_text
        } else {
            color
        };
        let y = y + (line - size) / 2;
        self.glyph(glyph.c, x, y, color);
        if style.has(TextStyle::STRONG.with(TextStyle::PROMPT)) {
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

/// The name above a message.
fn message_name<'a>(user: bool, queued: bool, work: bool, people: &People<'a>) -> &'a str {
    match (queued, user) {
        (true, _) if work => "You \u{b7} Queued",
        (true, _) => QUEUED,
        (false, true) => USER,
        (false, false) => people.name(people.own).unwrap_or(UNKNOWN_AGENT),
    }
}

/// The time of a message on the computer. Empty in a bubble.
fn message_time(ui: &Ui, entry: &Entry, work: bool) -> String {
    let at = entry.record.at.filter(|_| work);
    at.map_or_else(String::new, |at| ui.clock.text(at, TimeFormat::Message))
}

/// The columns that the line above a message needs.
pub fn head_columns(
    ui: &Ui,
    entry: &Entry,
    (user, queued): (bool, bool),
    work: bool,
    people: &People,
) -> i32 {
    if !work {
        return if queued { columns(QUEUED) } else { 1 };
    }
    let name = columns(message_name(user, queued, work, people));
    let time = match columns(&message_time(ui, entry, work)) {
        0 => 0,
        time => time + 1,
    };
    name + 1 + time + action_columns(COPY)
}

fn display_fact(display: &Display) -> String {
    if let Some(counts) = display.diff.counts() {
        return counts;
    }
    if !display.meta.is_empty() {
        return display.meta.clone();
    }
    let seconds = display.seconds;
    seconds.map_or_else(String::new, |seconds| format!("{seconds:.1}s"))
}

impl Painter<'_> {
    /// Returns whether the pointer is on the visible part, and whether the user clicked it.
    fn press(&mut self, name: &str, item: &str, area: Rect) -> (bool, bool) {
        let visible = area.common(&self.view);
        if !self.enabled || visible.is_empty() {
            return (false, false);
        }
        let clicked = self.ui.is_clicked(name, item, area);
        (self.ui.hovers(visible), clicked)
    }

    /// A small button that ends at `right`. Returns the result of `press`.
    fn action(&mut self, label: &str, shown: &str, item: &str, right: i32, y: i32) -> (bool, bool) {
        let (cell, line) = (self.ui.cell, self.ui.line);
        let (all, used) = (action_columns(label), columns(shown));
        let area = Rect::at(right - all * cell, y, all * cell, line);
        let (hover, clicked) = self.press(label, item, area);
        let theme = &self.ui.theme;
        let border = if hover {
            theme.tool_accent
        } else {
            theme.button_border
        };
        let (fill, text) = (theme.button, theme.text);
        self.ui.small_box(area, border, fill);
        let x = area.x as i32 + (all - used) * cell / 2;
        self.ui.text(shown, x, y, used, text);
        (hover, clicked)
    }

    fn copy_button(&mut self, entry: &Entry, right: i32, y: i32) {
        let id = entry.record.id;
        let shown = if self.copied == Some(id) {
            COPIED
        } else {
            COPY
        };
        if self.action(COPY, shown, &id.to_string(), right, y).1 {
            self.ui.copied = Some(entry.copy_text(&self.people));
            self.news.copied = Some(id);
        }
    }

    /// Draw an entry, and the row of the group that starts with it. `calls` starts with the entry.
    pub fn entry(&mut self, calls: &[Entry], mut y: i32) {
        let entry = &calls[0];
        match entry.kind {
            Kind::Message { user, queued } => return self.message(entry, y, user, queued),
            Kind::Memo { outgoing } => return self.memo(entry, y, outgoing),
            Kind::Call | Kind::Side | Kind::Files => {}
        }
        if entry.group > 0 {
            self.group(&calls[..entry.group], y);
            y += self.ui.row_height() + CARD_GAP;
        }
        if entry.hidden {
            return;
        }
        let Tool {
            icon,
            label,
            name,
            target,
            note,
            ..
        } = &entry.tool;
        let row = Row {
            name,
            icon: *icon,
            label,
            target,
            note,
            fact: &display_fact(&entry.body.display),
            state: entry.state,
            open: entry.shown,
            indent: if entry.in_group { CARET_COLUMNS } else { 0 },
        };
        if self.row(&row, y) {
            self.news.toggled = Some(RowKey::Card(entry.record.id));
        }
        if !entry.is_empty() {
            self.details(entry, y + self.ui.row_height());
        }
    }

    fn message(&mut self, entry: &Entry, y: i32, user: bool, queued: bool) {
        let (style, work, pad) = (self.style, self.style.work, self.ui.text_pad());
        let width = entry.columns * self.ui.cell + 2 * pad;
        let x = if user {
            self.view.right() as i32 - width
        } else {
            self.view.x as i32
        };
        let (border, fill, ink, head_color) = if user {
            let ink = &style.user_ink;
            (style.user_border, style.user_fill, ink, ink.text)
        } else {
            let ink = &style.ink;
            (style.agent_border, style.agent_fill, ink, ink.muted)
        };
        let height = self.ui.entry_height(entry, work);
        self.ui
            .bordered(Rect::at(x, y, width, height), border, fill);
        let (y, right) = (y + pad, x + width - pad);
        let head = self.ui.message_head(work, queued);
        if head > 0 {
            let time = message_time(self.ui, entry, work);
            let used = columns(&time);
            let button = if work { action_columns(COPY) + 1 } else { 0 };
            let time_space = if used > 0 { used + 1 } else { 0 };
            let name = message_name(user, queued, work, &self.people);
            let space = columns(name).min(entry.columns - button - time_space);
            if space > 0 {
                self.ui.text(name, x + pad, y, space, head_color);
                let x = x + pad + (space + 1) * self.ui.cell;
                self.ui.text(&time, x, y, used, head_color);
            }
        }
        if work {
            self.copy_button(entry, right, y);
        }
        self.text(entry, ink, (x + pad, y + head), right);
    }

    /// A message between two agents. It is always open.
    fn memo(&mut self, entry: &Entry, y: i32, outgoing: bool) {
        let (style, work) = (self.style, self.style.work);
        let colors = if outgoing {
            &style.memo_out
        } else {
            &style.memo_in
        };
        let (sender, recipient) = entry.names();
        let (cell, line, b) = (self.ui.cell, self.ui.line, self.ui.border);
        let (pad, head) = (self.ui.text_pad(), self.ui.memo_head(work));
        let (left, width) = (self.view.x as i32, self.view.width as i32);
        let area = Rect::at(left, y, width, self.ui.entry_height(entry, work));
        self.ui.bordered(area, colors.border, colors.fill);
        let bar = Rect::at(left + b, y + b, width - 2 * b, head - 2 * b);
        self.ui.fill(bar, colors.head);
        let edge = Rect::at(left + b, y + head - b, width - 2 * b, (b / 2).max(1));
        self.ui.fill(edge, colors.border);
        let (mut x, mut right) = (left + pad, left + width - pad);
        let middle = y + head / 2;
        if work {
            let (size, icon) = (self.ui.portrait_size(), self.ui.icon_size());
            if let Some(avatar) = self.people.face(sender) {
                self.ui.portrait(avatar, Rect::at(x, y + b, size, size));
            } else {
                let place = Rect::at(x + (size - icon) / 2, middle - icon / 2, icon, icon);
                self.ui.icon(Icon::Memo, place);
            }
            x += size + cell;
        }
        let tag = Tag {
            label: if outgoing { "SENT" } else { "MEMO" },
            fill: colors.fill,
            border: colors.border,
            text: colors.text,
        };
        let used = columns(tag.label) + 2;
        self.ui.tag(&tag, x, middle, used);
        x += (used + 1) * cell;
        let top = middle - line / 2;
        if work {
            self.copy_button(entry, right, top);
            right -= (action_columns(COPY) + 1) * cell;
        }
        // A delivered message needs no more words.
        if entry.state != ToolState::Done {
            right -= STATE_COLUMNS * cell;
            let tag = self.ui.state_tag(entry.state);
            self.ui.tag(&tag, right, middle, STATE_COLUMNS);
            right -= cell;
        }
        let time = message_time(self.ui, entry, work);
        self.fact(&time, x, &mut right, top, colors.text);
        if right > x {
            let names = format!("{sender} -> {recipient}");
            self.ui
                .text(&names, x, top, (right - x) / cell, colors.text);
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
        self.text(entry, &ink, at, left + width - pad);
    }

    /// A text with the chips of its references.
    fn text(&mut self, entry: &Entry, ink: &Ink, (x, y): (i32, i32), right: i32) {
        let rows = &entry.rows;
        let accept = self.ui.accept;
        self.ui.accept &= self.enabled;
        let marked = self.ui.rows(rows, ink, &self.sheet(entry, (x, y), right));
        let (cell, line) = (self.ui.cell, self.ui.line);
        for block in &rows.blocks {
            let place = Rect::at(
                x + block.column as i32 * cell,
                y + block.row as i32 * line,
                block.columns as i32 * cell,
                line,
            );
            if let BlockKind::Reference(reference) = block.kind
                && !place.common(&self.view).is_empty()
            {
                let floor = self.people.floor;
                let is_selected = marked.has(block.row, block.column, block.columns);
                self.ui
                    .reference(floor, reference, &block.name, place, is_selected);
            }
        }
        self.ui.accept = accept;
    }

    fn sheet(&self, entry: &Entry, at: (i32, i32), right: i32) -> Sheet {
        Sheet {
            id: TextId::Record(self.people.own, entry.record.id),
            view: self.view,
            at,
            right,
        }
    }

    /// A short text that ends at `right`, if there is much space. It moves `right`.
    fn fact(&mut self, text: &str, x: i32, right: &mut i32, y: i32, color: Color) {
        let (used, cell) = (columns(text), self.ui.cell);
        if used > 0 && *right - x > FACT_SPACE * used * cell {
            *right -= used * cell;
            self.ui.text(text, *right, y, used, color);
            *right -= cell;
        }
    }

    /// A card with one line: caret, icon, label, target, facts, and state. Returns true for a click.
    fn row(&mut self, row: &Row, y: i32) -> bool {
        let (cell, line, b) = (self.ui.cell, self.ui.line, self.ui.border);
        let (height, icon) = (self.ui.row_height(), self.ui.icon_size());
        let (indent, middle) = (row.indent * cell, y + height / 2);
        let (left, width) = (self.view.x as i32 + indent, self.view.width as i32 - indent);
        let area = Rect::at(left, y, width, height);
        let (hover, clicked) = self.press(row.name, row.target, area);
        let theme = &self.ui.theme;
        let (accent, text, muted) = (theme.tool_accent, theme.text, theme.muted);
        let (border, fill) = if hover || row.open {
            (accent, theme.tool_hover)
        } else {
            (theme.tool_border, theme.tool)
        };
        self.ui.bordered(area, border, fill);
        let tag = self.ui.state_tag(row.state);
        let edge = Rect::at(left + b, y + b, b, height - 2 * b);
        self.ui.fill(edge, tag.border);
        let (mut x, mut right) = (left + 2 * b + cell / 2, left + width - b - CARD_GAP);
        self.ui.caret(x, middle, row.open);
        x += CARET_COLUMNS * cell;
        self.ui
            .icon(row.icon, Rect::at(x, middle - icon / 2, icon, icon));
        x += icon + cell;
        right -= STATE_COLUMNS * cell;
        self.ui.tag(&tag, right, middle, STATE_COLUMNS);
        right -= cell;
        let y = middle - line / 2;
        let used = columns(row.fact);
        if used > 0 && right - x > FACT_SPACE * used * cell {
            right -= (used + 1) * cell;
            self.ui.text(row.fact, right, y, used, muted);
        }
        let mut space = (right - x) / cell - 1;
        for (part, color) in [(row.label, accent), (row.target, text)] {
            let used = columns(part).min(space);
            if used <= 0 {
                return clicked;
            }
            self.ui.text(part, x, y, used, color);
            x += (used + 1) * cell;
            space -= used + 1;
        }
        if space > 0 {
            self.ui.text(row.note, x, y, space, muted);
        }
        clicked
    }

    /// A closed group shows its running call, or how many calls it has.
    fn group(&mut self, calls: &[Entry], y: i32) {
        let failed = calls
            .iter()
            .filter(|call| call.state == ToolState::Failed)
            .count();
        let mut last = calls.iter().rev();
        let running = last.find(|call| call.state == ToolState::Running);
        let fact = if failed > 0 {
            format!("{failed} failed")
        } else {
            String::new()
        };
        let row = Row {
            name: GROUP,
            icon: running.map_or(Icon::Gear, |call| call.tool.icon),
            label: &format!("{} TOOL CALLS", calls.len()),
            target: running.map_or("", |call| &call.tool.target),
            note: "",
            fact: &fact,
            state: running.map_or(calls[calls.len() - 1].state, |call| call.state),
            open: !calls[0].hidden,
            indent: 0,
        };
        if self.row(&row, y) {
            self.news.toggled = Some(RowKey::Group(calls[0].record.id));
        }
    }

    /// The terminal below an open card, with a bar that names its content. A click copies the text.
    fn details(&mut self, entry: &Entry, y: i32) {
        let theme = self.ui.theme.clone();
        let ink = Ink {
            text: theme.term_text,
            muted: theme.term_text.fade(MUTED_FADE),
            strong: theme.term_strong,
            link: theme.diff_hunk,
            code: theme.term_bar,
            rule: theme.tool_border,
        };
        let (cell, line, b) = (self.ui.cell, self.ui.line, self.ui.border);
        let indent = if entry.in_group {
            CARET_COLUMNS * cell
        } else {
            0
        };
        let bar = self.ui.details_bar();
        let (left, width) = (self.view.x as i32 + indent, self.view.width as i32 - indent);
        let height = self.ui.details_height(entry);
        let area = Rect::at(left, y, width, height);
        let visible = area.common(&self.view);
        let hover = self.enabled && self.ui.hovers(visible);
        let border = if hover {
            theme.tool_accent
        } else {
            theme.tool_border
        };
        self.ui.fill(area, border);
        let inner = Rect::at(left + b, y, width - 2 * b, height - b);
        self.ui.fill(inner, theme.term);
        let top = Rect::at(left + b, y, width - 2 * b, bar);
        self.ui.fill(top, theme.term_bar);
        let pad = self.ui.text_pad();
        let (x, right, top) = (left + pad, left + width - pad, y + (bar - line) / 2);
        let (title, fact) = (&entry.body.title, &entry.body.fact);
        let used = columns(fact);
        self.ui
            .text(fact, right - used * cell, top, used, theme.term_strong);
        let space = (right - x) / cell - used - 1;
        if space > 0 {
            self.ui.text(title, x, top, space, theme.term_text);
        }
        let items = self.ui.items_height(entry);
        let top = y + bar + TEXT_PAD;
        let over = self.items(entry, Rect::at(x, top, right - x, items));
        let top = if items > 0 { top + items + GAP } else { top };
        let accept = self.ui.accept;
        self.ui.accept &= self.enabled;
        let sheet = self.sheet(entry, (x, top), right);
        self.ui.rows(&entry.rows, &ink, &sheet);
        let clicked = hover && !over && self.ui.is_tapped(DETAILS, title, area);
        self.ui.accept = accept;
        if clicked {
            self.ui.copied = Some(entry.copy_text(&self.people));
            self.news.notice = Some(COPIED_ALL);
        }
    }

    /// Returns true if the pointer is on a button.
    fn items(&mut self, entry: &Entry, area: Rect) -> bool {
        let roster = entry.roster as i32;
        let width = (area.width as i32 - (roster - 1) * CARD_GAP) / roster;
        let mut over = false;
        for (i, item) in (0..).zip(&entry.body.items) {
            let height = self.ui.item_height(item);
            let card = Rect::at(
                area.x as i32 + i % roster * (width + CARD_GAP),
                area.y as i32 + i / roster * (height + CARD_GAP),
                width,
                height,
            );
            if !card.overlaps(&self.view) {
                continue;
            }
            match item {
                Item::Agent { .. } => self.agent(item, card),
                Item::Job { id, command, pill } => self.job(*id, command, pill, card),
                Item::File { name, path, stored } => over |= self.file(name, path, *stored, card),
            }
        }
        over
    }

    /// The face, the name, the state, the place in the team, and the model of an agent.
    fn agent(&mut self, item: &Item, area: Rect) {
        let Item::Agent {
            id,
            parent,
            is_self,
            name,
            detail,
            pill,
        } = item
        else {
            return;
        };
        let theme = self.ui.theme.clone();
        let (cell, line) = (self.ui.cell, self.ui.line);
        let (pad, size) = (self.ui.border + CARD_GAP, self.ui.portrait_size());
        let border = if *is_self {
            theme.border_active
        } else {
            theme.tool_border
        };
        self.ui.bordered(area, border, theme.tool);
        let (mut x, y) = (area.x as i32 + pad, area.y as i32 + pad);
        let middle = area.center().y as i32;
        if let Some(avatar) = self.people.face(name) {
            let place = Rect::at(x, middle - size / 2, size, size);
            self.ui.portrait(avatar, place);
        } else {
            let icon = self.ui.icon_size();
            let place = Rect::at(x + (size - icon) / 2, middle - icon / 2, icon, icon);
            self.ui.icon(Icon::Directory, place);
        }
        x += size + cell;
        let space = (area.right() as i32 - pad - x) / cell;
        let state = columns(&pill.text) + 2;
        let mark = if *is_self { columns(SELF_MARK) + 2 } else { 0 };
        let used = columns(name).min(space - state - mark - 2).max(0);
        self.ui.text(name, x, y, used, theme.heading);
        let mut at = x + (used + 1) * cell;
        if *is_self {
            let tag = Tag {
                label: SELF_MARK,
                fill: theme.accent,
                border: theme.accent_border,
                text: theme.accent_text,
            };
            self.ui.tag(&tag, at, y + line / 2, mark);
            at += (mark + 1) * cell;
        }
        let tag = self.ui.pill_tag(pill);
        self.ui.tag(&tag, at, y + line / 2, state);
        let desk = id.and_then(|id| self.people.agent(id));
        let desk = desk.map_or_else(
            || LEFT.to_owned(),
            |agent| format!("Desk {}", agent.summary.desk),
        );
        let manager = parent.map_or_else(
            || "Boss".to_owned(),
            |parent| {
                let name = self.people.name(parent).unwrap_or(UNKNOWN_AGENT);
                format!("Reports to {name}")
            },
        );
        let place = format!("{desk} \u{b7} {manager}");
        self.ui.text(&place, x, y + line, space, theme.text);
        self.ui.text(detail, x, y + 2 * line, space, theme.muted);
    }

    /// The state, the number, the command, and the owner of a job.
    fn job(&mut self, id: i64, command: &str, pill: &Pill, area: Rect) {
        let theme = self.ui.theme.clone();
        let (cell, line, pad) = (self.ui.cell, self.ui.line, self.ui.border + CARD_GAP);
        self.ui.bordered(area, theme.tool_border, theme.tool);
        let (mut x, y) = (area.x as i32 + pad, area.y as i32 + pad);
        let mut right = area.right() as i32 - pad;
        let tag = self.ui.pill_tag(pill);
        self.ui.tag(&tag, x, y + line / 2, PILL_COLUMNS);
        x += (PILL_COLUMNS + 1) * cell;
        // An agent sees only its own jobs.
        let owner = self.people.name(self.people.own).unwrap_or_default();
        self.fact(owner, x, &mut right, y, theme.muted);
        let number = format!("#{id}");
        let used = columns(&number);
        self.ui.text(&number, x, y, used, theme.tool_accent);
        x += (used + 1) * cell;
        if right > x {
            self.ui.text(command, x, y, (right - x) / cell, theme.text);
        }
    }

    /// The name and the path of a file. Returns true if the pointer is on its button.
    fn file(&mut self, name: &str, path: &str, stored: Option<FileId>, area: Rect) -> bool {
        let theme = self.ui.theme.clone();
        let (cell, line, pad) = (self.ui.cell, self.ui.line, self.ui.border + CARD_GAP);
        self.ui.bordered(area, theme.tool_border, theme.tool);
        let (x, y) = (area.x as i32 + pad, area.y as i32 + pad);
        let right = area.right() as i32 - pad;
        let (hover, clicked) = self.action(OPEN, OPEN, path, right, y + line / 2);
        if clicked {
            // The agent can have changed or deleted its file. The copy is as it was.
            let copy = stored.and_then(|file| self.people.floor.printer.get(file));
            self.ui.opened = Some(copy.map_or_else(|| path.into(), |view| view.path.clone()));
        }
        let space = (right - x) / cell - action_columns(OPEN) - 1;
        if space > 0 {
            self.ui.text(name, x, y, space, theme.heading);
            self.ui.text(path, x, y + line, space, theme.muted);
        }
        hover
    }
}
