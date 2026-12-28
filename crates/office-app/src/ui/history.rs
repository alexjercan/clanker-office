//! The conversation of an agent as boxes that scroll.

use std::collections::HashSet;
use std::num::NonZero;
use std::sync::Arc;
use std::thread;

use jiff::civil::Date;
use office_core::ids::AgentId;
use office_core::transcript::{Record, RecordBody, RecordId, ToolState};

use super::canvas::{Color, Rect};
use super::cards::{self, CARD_GAP, CARET_COLUMNS, News, Painter, People};
use super::chat::{SIDE_COMMAND, Style};
use super::markdown::{self, Glyph, RowStart, Rows, Style as TextStyle};
use super::refs::{Kind as Entity, Library};
use super::scroll::Drag;
use super::selection::TextId;
use super::{GAP, Ui};
use crate::input::Key;
use crate::tool::{self, Body, Icon, Item, Line, Mark, Tool};

const MESSAGE_WIDTH_PART: f32 = 0.9;
pub const WHEEL_ROWS: i32 = 3;
/// More new entries than this get their rows in several threads.
const MANY_ENTRIES: usize = 100;
/// A longer run of calls is one row until the user opens it.
const GROUP_MIN: usize = 4;
/// The bytes of one card. The Copy button takes all of the text.
const DETAIL_LIMIT: usize = 32768;
const DETAIL_CUT: &str = "\n(The rest of the output is not shown.)";
/// The text columns of the smallest card of an agent. Two cards fit next to each other in a wide window.
const ROSTER_COLUMNS: i32 = 40;
const COPIED_SECONDS: f64 = 1.2;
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

/// How an entry looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Message {
        user: bool,
        queued: bool,
    },
    /// Between two agents.
    Memo {
        outgoing: bool,
    },
    /// The rest are cards that open with a click.
    Call,
    Side,
    Files,
}

impl Kind {
    pub const fn is_card(self) -> bool {
        matches!(self, Self::Call | Self::Side | Self::Files)
    }
}

/// A row that opens and closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// The group that starts with this record.
    Group(RecordId),
    Card(RecordId),
}

/// One record.
#[derive(Debug)]
pub struct Entry {
    pub record: Arc<Record>,
    pub kind: Kind,
    pub state: ToolState,
    /// The row of a card.
    pub tool: Tool,
    /// The facts of an open card. The text is in `rows`.
    pub body: Body,
    pub rows: Rows,
    /// The columns of a message box.
    pub columns: i32,
    /// The cards of agents next to each other.
    pub roster: usize,
    /// The width of the layout, or zero.
    width: i32,
    /// The layout has the text.
    pub shown: bool,
    /// The number of calls in the group that starts here, or zero.
    pub group: usize,
    pub in_group: bool,
    /// In a closed group.
    pub hidden: bool,
}

fn printer_title(count: usize) -> String {
    if count == 1 {
        "PRINTED FILE".into()
    } else {
        "PRINTED FILES".into()
    }
}

/// Literal text, broken at the last column. The first bytes are a command.
fn plain(text: &str, columns: usize, is_patch: bool, command: usize) -> Rows {
    let text = text.trim_end_matches(['\n', '\r']);
    let mut rows = Rows::default();
    if text.is_empty() {
        return rows;
    }
    let (mut row, mut at) = (0, 0);
    for line in text.split('\n') {
        let line_style = match tool::line_kind(line) {
            Line::Added => TextStyle::ADDED,
            Line::Removed => TextStyle::REMOVED,
            Line::Header => TextStyle::HUNK,
            Line::Context => TextStyle::default(),
        };
        let mut column = 0;
        for (i, c) in line.char_indices().filter(|(_, c)| *c != '\r') {
            if column == columns {
                row += 1;
                column = 0;
                rows.set_start(row, RowStart::Wrapped { spaces: 0 });
            }
            let style = match () {
                () if at + i < command => TextStyle::PROMPT,
                () if is_patch => line_style,
                () => TextStyle::default(),
            };
            rows.glyphs.push(Glyph {
                c: if c < ' ' { ' ' } else { c },
                row,
                column,
                style,
            });
            column += 1;
        }
        row += 1;
        at += line.len() + 1;
    }
    rows.count = row;
    rows
}

/// Give the status of a to-do its color. In the text it is a run of code.
fn color_statuses(glyphs: &mut [Glyph]) {
    let is_code = |glyph: &Glyph| glyph.style.has(TextStyle::CODE);
    for run in glyphs.chunk_by_mut(|a, b| is_code(a) && is_code(b) && a.row == b.row) {
        if !is_code(&run[0]) {
            continue;
        }
        let code: String = run.iter().map(|glyph| glyph.c).collect();
        let style = match tool::status_mark(&code) {
            Some(Mark::Ok) => TextStyle::OK,
            Some(Mark::Run) => TextStyle::RUN,
            Some(Mark::Error) => TextStyle::ERROR,
            Some(Mark::Plain) | None => continue,
        };
        run.iter_mut().for_each(|glyph| glyph.style = style);
    }
}

fn cut_details(text: &mut String) {
    if text.len() > DETAIL_LIMIT {
        text.truncate(text.floor_char_boundary(DETAIL_LIMIT));
        text.push_str(DETAIL_CUT);
    }
}

impl Entry {
    /// `None` if there is nothing to show. A bubble has no cards.
    fn new(record: &Arc<Record>, work: bool) -> Option<Self> {
        let message = |text: &str, user, queued| {
            (!text.trim().is_empty()).then_some(Kind::Message { user, queued })
        };
        let mut row = Tool::default();
        let mut body = Body::default();
        let mut state = ToolState::Done;
        let kind = match &record.body {
            RecordBody::User { text } => message(text, true, false)?,
            RecordBody::Queued { text } => message(text, true, true)?,
            RecordBody::Assistant { text } => message(text, false, false)?,
            RecordBody::PeerIn(memo) | RecordBody::PeerOut(memo) => {
                state = memo.state;
                let outgoing = matches!(record.body, RecordBody::PeerOut(_));
                Kind::Memo { outgoing }
            }
            _ if !work => return None,
            RecordBody::Tool(call) => {
                row = Tool::of_call(call);
                if tool::is_noise(&row, call.state) {
                    return None;
                }
                state = call.state;
                body.display = tool::timing(call.report.as_deref());
                Kind::Call
            }
            RecordBody::Background {
                job,
                title,
                state: end,
                ..
            } => {
                row = Tool::of_job(*job, title);
                state = *end;
                Kind::Call
            }
            RecordBody::Btw {
                question,
                state: end,
                ..
            } => {
                row = Tool::of_side_question(SIDE_COMMAND, question);
                state = *end;
                Kind::Side
            }
            RecordBody::Attach { paths, .. } | RecordBody::Preview { paths, .. } => {
                row = Tool::of_files(paths);
                Kind::Files
            }
        };
        Some(Self {
            record: record.clone(),
            kind,
            state,
            tool: row,
            body,
            rows: Rows::default(),
            columns: 1,
            roster: 1,
            width: 0,
            shown: false,
            group: 0,
            in_group: false,
            hidden: false,
        })
    }

    /// A closed card.
    pub fn is_empty(&self) -> bool {
        !self.shown || (self.rows.count == 0 && self.body.items.is_empty())
    }

    /// The text of a message or a memo.
    fn text(&self) -> &str {
        match &self.record.body {
            RecordBody::User { text }
            | RecordBody::Queued { text }
            | RecordBody::Assistant { text } => text.trim(),
            RecordBody::PeerIn(memo) | RecordBody::PeerOut(memo) => &memo.text,
            _ => "",
        }
    }

    /// The sender and the recipient of a memo.
    pub fn names(&self) -> (&str, &str) {
        match &self.record.body {
            RecordBody::PeerIn(memo) | RecordBody::PeerOut(memo) => (&memo.sender, &memo.recipient),
            _ => ("", ""),
        }
    }

    /// The agent whose jobs the text means.
    fn author(&self, people: &People) -> Option<AgentId> {
        match &self.record.body {
            RecordBody::PeerIn(memo) => people.only(&memo.sender),
            _ => Some(people.own),
        }
    }

    /// The complete content of a card.
    fn read(&self, people: &People) -> Body {
        match &self.record.body {
            RecordBody::Tool(call) => {
                let name = |id| people.name(id).map(str::to_owned);
                tool::body(call, &self.tool, &name)
            }
            RecordBody::Background {
                job,
                title,
                detail,
                state,
            } => Body::of_job(*job, title, detail, *state),
            RecordBody::Btw {
                question, answer, ..
            } => {
                let answer = answer.as_ref();
                let answer = answer.map_or_else(String::new, |text| format!("\n\n---\n\n{text}"));
                Body {
                    title: "SIDE QUESTION".into(),
                    markdown: true,
                    text: format!("{question}{answer}"),
                    ..Body::default()
                }
            }
            RecordBody::Attach { paths, files } | RecordBody::Preview { paths, files } => Body {
                title: printer_title(paths.len()),
                fact: self.tool.name.clone(),
                items: paths
                    .iter()
                    .enumerate()
                    .map(|(i, path)| tool::file_item(path, files.get(i).copied()))
                    .collect(),
                ..Body::default()
            },
            _ => Body::default(),
        }
    }

    /// The text for the clipboard.
    pub fn copy_text(&self, people: &People) -> String {
        if !self.kind.is_card() {
            return self.text().to_owned();
        }
        let body = self.read(people);
        let mut text = String::new();
        for item in &body.items {
            let (id, title, detail, pill) = match item {
                Item::File { path, .. } => {
                    text.push_str(&format!("{path}\n"));
                    continue;
                }
                Item::Agent {
                    id,
                    name,
                    detail,
                    pill,
                    ..
                } => {
                    let id = id.map_or(0, |id| i64::from(id.get()));
                    (id, name, format!(", {detail}"), pill)
                }
                Item::Job { id, command, pill } => (*id, command, String::new(), pill),
            };
            text.push_str(&format!("#{id} {title}{detail} [{}]\n", pill.text));
        }
        text + &body.text
    }

    fn place(&mut self, ui: &Ui, work: bool, people: &People, width: i32, shown: bool) {
        let library = Library {
            floor: people.floor,
            agent: self.author(people),
        };
        let find = |kind: Entity, number: u32| library.find(kind, number);
        if self.width == width && self.shown == shown && self.rows.is_current(&find) {
            return;
        }
        (self.width, self.shown) = (width, shown);
        self.rows = Rows::default();
        self.body.items.clear();
        if !shown {
            return;
        }
        let pad = ui.text_pad();
        let part = width as f32 * MESSAGE_WIDTH_PART;
        let message = ((part - (2 * pad) as f32) as i32 / ui.cell).max(1);
        let details = ((width - 2 * pad) / ui.cell - CARET_COLUMNS - 1).max(1);
        match self.kind {
            Kind::Memo { .. } => {
                self.rows = markdown::message(self.text(), details as usize, &find);
            }
            Kind::Message { user, queued } => {
                self.rows = markdown::message(self.text(), message as usize, &find);
                let head = cards::head_columns(ui, self, (user, queued), work, people);
                self.columns = head.min(message);
                for glyph in &self.rows.glyphs {
                    let wide = TextStyle::CODE_ROW.with(TextStyle::RULE);
                    let used = if glyph.style.has(wide) {
                        message
                    } else {
                        glyph.column as i32 + 1
                    };
                    self.columns = self.columns.max(used);
                }
                for chip in &self.rows.blocks {
                    self.columns = self.columns.max((chip.column + chip.columns) as i32);
                }
            }
            Kind::Call | Kind::Side | Kind::Files => {
                self.body = self.read(people);
                let mut text = std::mem::take(&mut self.body.text);
                cut_details(&mut text);
                let two = 2 * (ROSTER_COLUMNS + ui.portrait_columns());
                let is_roster = matches!(self.body.items.first(), Some(Item::Agent { .. }));
                self.roster = if is_roster && details >= two { 2 } else { 1 };
                if self.body.markdown {
                    self.rows = markdown::layout(&text, details as usize);
                    color_statuses(&mut self.rows.glyphs);
                } else {
                    let is_patch = self.body.display.diff.is_patch;
                    self.rows = plain(&text, details as usize, is_patch, self.body.command);
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct History {
    agent: Option<AgentId>,
    entries: Vec<Entry>,
    /// The rows that the user opened. A card of files starts open, so there it means closed.
    toggled: HashSet<RowKey>,
    /// Keep the row of the last click in place.
    keeps_row: bool,
    /// The record of the last Copy button, and the end of its mark.
    copied: Option<(RecordId, f64)>,
    /// The times of an earlier day have a date.
    day: Option<Date>,
    /// Pixels from the end.
    pub scroll: i32,
    limit: i32,
    content: i32,
    drag: Drag,
}

/// Find the call that printed these files. A harness can report the call before or after the files, but in
/// the same turn.
fn printer_call(entries: &[Entry], files: usize) -> Option<usize> {
    let is_turn = |i: &usize| !matches!(entries[*i].kind, Kind::Message { user: true, .. });
    let is_call = |i: &usize| {
        let entry = &entries[*i];
        entry.kind == Kind::Call
            && !entry.hidden
            && entry.tool.icon == Icon::Printer
            && entry.state != ToolState::Failed
            && entry.tool.target == entries[files].tool.target
    };
    let before = (0..files).rev().take_while(is_turn).find(is_call);
    before.or_else(|| {
        let mut after = (files + 1..entries.len()).take_while(is_turn);
        after.find(is_call)
    })
}

/// The history without the space of its scrollbar.
fn text_view(ui: &Ui, area: Rect) -> Rect {
    Rect {
        width: area.width - (4 * ui.border) as f32,
        ..area
    }
}

impl History {
    /// Take the records. An entry that did not change keeps its layout.
    pub fn update(&mut self, agent: AgentId, records: &[Arc<Record>], work: bool) {
        // A new history can have a scroll position already.
        if self.agent.replace(agent).is_some_and(|old| old != agent) {
            *self = Self {
                agent: Some(agent),
                ..Self::default()
            };
        }
        let mut old = std::mem::take(&mut self.entries).into_iter().peekable();
        for record in records {
            while old.next_if(|entry| entry.record.id < record.id).is_some() {}
            let same =
                old.next_if(|entry| Arc::ptr_eq(&entry.record, record) || entry.record == *record);
            self.entries
                .extend(same.or_else(|| Entry::new(record, work)));
        }
        self.remove_printer_calls();
        self.arrange_groups();
    }

    /// The card of the files says more than the card of the call, so remove the call.
    fn remove_printer_calls(&mut self) {
        self.entries
            .iter_mut()
            .for_each(|entry| entry.hidden = false);
        for i in 0..self.entries.len() {
            if self.entries[i].kind == Kind::Files
                && let Some(call) = printer_call(&self.entries, i)
            {
                self.entries[call].hidden = true;
            }
        }
        self.entries.retain(|entry| !entry.hidden);
    }

    /// Join long runs of calls into groups, and hide the calls of a closed group.
    fn arrange_groups(&mut self) {
        let same_run = |a: &Entry, b: &Entry| a.kind == Kind::Call && b.kind == Kind::Call;
        for run in self.entries.chunk_by_mut(same_run) {
            let count = run.len();
            let is_group = count >= GROUP_MIN;
            let is_open = self.toggled.contains(&RowKey::Group(run[0].record.id));
            for entry in &mut *run {
                entry.group = 0;
                entry.in_group = is_group;
                entry.hidden = is_group && !is_open;
            }
            if is_group {
                run[0].group = count;
            }
        }
    }

    fn toggle(&mut self, row: RowKey) {
        if !self.toggled.remove(&row) {
            self.toggled.insert(row);
        }
        self.keeps_row = true;
        self.arrange_groups();
    }

    /// The space above an entry. The cards of calls stay close to each other.
    fn gap_above(&self, index: usize) -> i32 {
        let entry = &self.entries[index];
        if index == 0 || (entry.hidden && entry.group == 0) {
            0
        } else if entry.kind.is_card() && self.entries[index - 1].kind.is_card() {
            CARD_GAP
        } else {
            GAP
        }
    }

    /// Place all entries in a width. Returns the height of all of them.
    pub fn height(&mut self, ui: &Ui, work: bool, people: &People, width: i32) -> i32 {
        let day = ui.clock.date();
        if self.day != day {
            self.day = day;
            self.entries.iter_mut().for_each(|entry| entry.width = 0);
        }
        let toggled_cards = &self.toggled;
        let place = |entry: &mut Entry| {
            let toggled = toggled_cards.contains(&RowKey::Card(entry.record.id));
            let is_open = toggled != (entry.kind == Kind::Files);
            let shown = !entry.kind.is_card() || (!entry.hidden && is_open);
            entry.place(ui, work, people, width, shown);
        };
        // The first look at a long conversation, or a new width. One thread is too slow for one frame.
        let new = self.entries.iter().filter(|entry| entry.width != width);
        if new.count() < MANY_ENTRIES {
            self.entries.iter_mut().for_each(place);
        } else {
            let threads = thread::available_parallelism().map_or(1, NonZero::get);
            let part = self.entries.len().div_ceil(threads);
            thread::scope(|scope| {
                for entries in self.entries.chunks_mut(part) {
                    scope.spawn(|| entries.iter_mut().for_each(place));
                }
            });
        }
        let entries = self.entries.iter().enumerate();
        let content: i32 = entries
            .map(|(i, entry)| ui.block_height(entry, work) + self.gap_above(i))
            .sum();
        // Keep the same text in view while the agent writes below it, and the row that the user opened.
        let keeps_row = std::mem::take(&mut self.keeps_row);
        let is_open = self.content > 0;
        if is_open && (self.scroll > 0 || keeps_row) {
            self.scroll = (self.scroll + content - self.content).max(0);
        }
        self.content = content;
        content
    }

    /// Returns a text for the user.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        style: &Style,
        people: People,
        area: Rect,
        enabled: bool,
    ) -> Option<&'static str> {
        let bar = 2 * ui.border;
        let height = area.height as i32;
        self.limit = (self.content - height).max(0);
        if enabled {
            if area.contains(ui.input.mouse()) {
                self.scroll += (ui.input.wheel() * (WHEEL_ROWS * ui.line) as f32) as i32;
            }
            self.scroll -= ui.take_drag_scroll(text_view(ui, area));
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
            return None;
        }
        let elapsed = ui.clock.elapsed;
        let own = people.own;
        ui.selection
            .keep(|id| matches!(id, TextId::Record(agent, _) if agent == own));
        ui.begin_clip(area);
        let view = text_view(ui, area);
        let mut painter = Painter {
            ui,
            style,
            people,
            view,
            enabled,
            copied: self
                .copied
                .filter(|(_, end)| elapsed < *end)
                .map(|(record, _)| record),
            news: News::default(),
        };
        let mut y = y - self.limit + self.scroll;
        for (i, entry) in self.entries.iter().enumerate() {
            let height = painter.ui.block_height(entry, style.work);
            if y as f32 >= area.bottom() {
                break;
            }
            y += self.gap_above(i);
            if height > 0 && (y + height) as f32 > area.y {
                painter.entry(&self.entries[i..], y);
            }
            y += height;
        }
        let news = painter.news;
        ui.end_clip();
        if let Some(record) = news.copied {
            self.copied = Some((record, elapsed + COPIED_SECONDS));
        }
        if let Some(row) = news.toggled {
            self.toggle(row);
        }
        news.notice
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The largest scroll position.
    pub fn limit(&self) -> i32 {
        self.limit
    }
}
