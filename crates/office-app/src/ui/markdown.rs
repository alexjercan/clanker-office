//! Markdown as rows of characters with the same width.

use std::collections::VecDeque;
use std::ops::Range;

use office_core::ticket::ATTACHMENT_LINK;
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd, TextMergeStream};

use super::refs::{Find, Kind, Reference, mentions};

const LIST_INDENT: usize = 3;
const QUOTE_INDENT: usize = 2;
const TABLE_CELL_MIN: usize = 6;
const TABLE_GUTTER: usize = 3;
const TAB_COLUMNS: usize = 4;
const REPLACEMENT: char = '\u{fffd}';
/// A space that does not end a row.
const HARD_SPACE: char = '\u{a0}';
/// The columns for the icon of a file button.
const ICON_COLUMNS: usize = 2;
/// Between the text of a code block and its box.
const CODE_INSET: usize = 1;
const MISSING_ATTACHMENT: &str = "Missing attachment:";
/// A reference can have its word in another part of the row.
const WORDS_BEFORE: usize = 24;
const LINK_STARTS: [&str; 4] = ["http://", "https://", "ftp://", "www."];

/// How a character looks. One character can have several styles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style(u32);

impl Style {
    pub const STRONG: Self = Self(1);
    pub const EM: Self = Self(1 << 1);
    pub const LINK: Self = Self(1 << 2);
    pub const STRIKE: Self = Self(1 << 3);
    pub const CODE: Self = Self(1 << 4);
    pub const HEADING: Self = Self(1 << 5);
    pub const DIM: Self = Self(1 << 6);
    /// Not a character: a line over the full width.
    pub const RULE: Self = Self(1 << 7);
    /// Not a character: the background of a row of code.
    pub const CODE_ROW: Self = Self(1 << 8);
    /// A line of a patch.
    pub const ADDED: Self = Self(1 << 9);
    pub const REMOVED: Self = Self(1 << 10);
    pub const HUNK: Self = Self(1 << 11);
    /// The command of a terminal.
    pub const PROMPT: Self = Self(1 << 12);
    /// The status of a to-do.
    pub const OK: Self = Self(1 << 13);
    pub const RUN: Self = Self(1 << 14);
    pub const ERROR: Self = Self(1 << 15);
    /// A character of a file button.
    pub const FILE: Self = Self(1 << 16);
    /// Not a character: the bar at the left of a quote in a document.
    pub const BAR: Self = Self(1 << 17);
    /// A character of a chip.
    pub const REFERENCE: Self = Self(1 << 18);
    /// The mark at the left of a quote in a chat.
    pub const QUOTE: Self = Self(1 << 19);
    /// Not a part of the text: a copy does not have it.
    pub const NO_TEXT: Self = Self::RULE
        .with(Self::CODE_ROW)
        .with(Self::BAR)
        .with(Self::QUOTE);

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub c: char,
    pub row: usize,
    pub column: usize,
    pub style: Style,
}

/// How a document shows one of its attachments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Embed {
    /// An image with a number of rows.
    Image {
        rows: usize,
    },
    /// A button with the name.
    File,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Image,
    /// A part of a file button. A long name can have more than one part, and only the first one has the icon.
    File {
        is_start: bool,
    },
    /// The box of a code block.
    Code,
    /// A chip, or a part of it in a narrow place.
    Reference(Reference),
}

/// A part of a text that is not only characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// The name of the attachment, or the text of the chip.
    pub name: String,
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
}

/// How a row continues the text of the row above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStart {
    /// A new line, with this space for a list.
    New { indent: usize },
    /// The same line. The end of the row above does not show these spaces.
    Wrapped { spaces: usize },
}

impl Default for RowStart {
    fn default() -> Self {
        Self::New { indent: 0 }
    }
}

/// The rows of a text in a width.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    /// Sorted by row.
    pub glyphs: Vec<Glyph>,
    pub count: usize,
    /// Rows without a value begin a new line.
    pub starts: Vec<RowStart>,
    pub blocks: Vec<Block>,
    /// The numbers that the text has, and their entries.
    asked: Vec<(Kind, u32, Option<Reference>)>,
}

impl Rows {
    pub fn set_start(&mut self, row: usize, start: RowStart) {
        put_start(&mut self.starts, row, start);
    }

    /// The text has no reference to an entry that is new or gone.
    pub fn is_current(&self, find: Find) -> bool {
        let mut asked = self.asked.iter();
        asked.all(|(kind, number, found)| find(*kind, *number) == *found)
    }
}

fn put_start(starts: &mut Vec<RowStart>, row: usize, start: RowStart) {
    if starts.len() <= row {
        starts.resize(row + 1, RowStart::default());
    }
    starts[row] = start;
}

type Cell = (char, Style);

struct TableCell {
    text: Range<usize>,
    align: Alignment,
}

struct Layout<'a> {
    /// Finds the attachments of a document. `None` for the text of a chat.
    embed: Option<&'a dyn Fn(&str) -> Embed>,
    /// Finds the entries of the references. `None` for a text without chips.
    find: Option<Find<'a>>,
    asked: Vec<(Kind, u32, Option<Reference>)>,
    /// The references of the chips in `text`.
    references: VecDeque<Reference>,
    blocks: Vec<Block>,
    /// The files of the buttons in `text`.
    files: VecDeque<String>,
    /// The depth of the tags whose text is not visible.
    hidden: usize,
    /// The first row of the open code block.
    code_row: Option<usize>,
    out: Vec<Glyph>,
    starts: Vec<RowStart>,
    text: Vec<Cell>,
    /// The number of the next item of an ordered list.
    lists: Vec<Option<u64>>,
    spans: Vec<Style>,
    table: Vec<TableCell>,
    alignments: Vec<Alignment>,
    columns: usize,
    row: usize,
    quote: usize,
    /// The column of a list marker.
    prefix: Option<usize>,
    style: Style,
    gap: bool,
    code: bool,
    heading: bool,
    table_header: bool,
    in_cell: bool,
}

/// Break a text into rows. The columns must be at least 1.
pub fn layout(text: &str, columns: usize) -> Rows {
    rows(text, columns, None, None)
}

/// The same with chips for the references.
pub fn message(text: &str, columns: usize, find: Find) -> Rows {
    rows(text, columns, None, Some(find))
}

/// The same for a text with attachments. It has boxes for its code, and bars for its quotes.
pub fn document(
    text: &str,
    columns: usize,
    embed: &dyn Fn(&str) -> Embed,
    find: Option<Find>,
) -> Rows {
    rows(text, columns, Some(embed), find)
}

fn rows(
    text: &str,
    columns: usize,
    embed: Option<&dyn Fn(&str) -> Embed>,
    find: Option<Find>,
) -> Rows {
    let mut layout = Layout {
        embed,
        find,
        asked: Vec::new(),
        references: VecDeque::new(),
        blocks: Vec::new(),
        files: VecDeque::new(),
        hidden: 0,
        code_row: None,
        out: Vec::new(),
        starts: Vec::new(),
        text: Vec::new(),
        lists: Vec::new(),
        spans: Vec::new(),
        table: Vec::new(),
        alignments: Vec::new(),
        columns: columns.max(1),
        row: 0,
        quote: 0,
        prefix: None,
        style: Style::default(),
        gap: false,
        code: false,
        heading: false,
        table_header: false,
        in_cell: false,
    };
    for event in TextMergeStream::new(Parser::new_ext(text, options())) {
        layout.event(event);
    }
    layout.flush(false);
    let empty = text.is_empty();
    Rows {
        glyphs: layout.out,
        count: if empty { 0 } else { layout.row.max(1) },
        starts: layout.starts,
        blocks: layout.blocks,
        asked: layout.asked,
    }
}

const fn options() -> Options {
    Options::ENABLE_TABLES
        .union(Options::ENABLE_STRIKETHROUGH)
        .union(Options::ENABLE_TASKLISTS)
}

/// The text of the first line, without marks.
pub fn first_line(text: &str) -> String {
    let mut line = String::new();
    for event in Parser::new_ext(text, options()) {
        if let Event::Text(part) | Event::Code(part) = &event {
            line.push_str(part);
        } else if ends_line(&event) && !line.trim().is_empty() {
            break;
        }
    }
    line.trim().lines().next().unwrap_or_default().to_owned()
}

const fn ends_line(event: &Event) -> bool {
    match event {
        Event::SoftBreak | Event::HardBreak => true,
        Event::End(tag) => !matches!(
            tag,
            TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image
        ),
        _ => false,
    }
}

/// Find a word boundary when possible. Code always wraps at the column limit. Returns the end of the
/// row and the start of the next one.
fn wrap(cells: &[Cell], start: usize, end: usize, width: usize, code: bool) -> (usize, usize) {
    let is_space = |at: usize| cells[at].0 == ' ';
    let mut stop = end.min(start + width);
    if code || stop == end {
        return (stop, stop);
    }
    if !is_space(stop)
        && let Some(space) = (start + 1..stop).rev().find(|at| is_space(*at))
    {
        stop = space + 1;
    }
    let mut next = stop;
    while next < end && is_space(next) {
        next += 1;
    }
    while stop > start && is_space(stop - 1) {
        stop -= 1;
    }
    (stop, next)
}

/// The name in a link to an attachment.
fn attachment(link: &str) -> Option<&str> {
    link.strip_prefix(ATTACHMENT_LINK)
}

impl Layout<'_> {
    fn is_document(&self) -> bool {
        self.embed.is_some()
    }

    fn glyph(&mut self, column: usize, row: usize, c: char, style: Style) {
        self.out.push(Glyph {
            c,
            row,
            column,
            style,
        });
    }

    fn cell(&mut self, c: char) {
        let mut style = self.style;
        // The box shows the code of a document.
        if self.code && !self.is_document() {
            style = style.with(Style::CODE);
        }
        if self.quote > 0 && self.is_document() {
            style = style.with(Style::DIM);
        }
        if self.heading {
            style = style.with(Style::HEADING).with(Style::STRONG);
        }
        if self.table_header {
            style = style.with(Style::STRONG);
        }
        self.text.push((c, style));
    }

    fn before_row(&mut self) {
        if self.gap && self.row > 0 {
            self.row += 1;
        }
        self.gap = false;
    }

    fn indent(&self, depth: usize) -> usize {
        (self.quote * QUOTE_INDENT + depth * LIST_INDENT).min(self.columns / 2)
    }

    fn decoration(&mut self, row: usize, code: bool, left: usize) {
        for column in (0..self.quote).map(|quote| quote * QUOTE_INDENT) {
            if column < left {
                if self.is_document() {
                    self.glyph(column, row, '\0', Style::BAR);
                } else {
                    self.glyph(column, row, '|', Style::DIM.with(Style::QUOTE));
                }
            }
        }
        if code && !self.is_document() {
            self.glyph(left, row, '\0', Style::CODE_ROW);
        }
    }

    fn draw_cells(&mut self, cells: &[Cell], column: usize, row: usize) {
        let mut is_button = false;
        let mut is_chip = false;
        for (column, (c, style)) in (column..).zip(cells) {
            if style.has(Style::REFERENCE) {
                is_button = false;
                self.chip_cell(*c, column, row, is_chip);
                is_chip = true;
                continue;
            }
            is_chip = false;
            if !style.has(Style::FILE) {
                is_button = false;
                self.glyph(column, row, *c, *style);
                continue;
            }
            let is_start = *c == '\0';
            if is_start || !is_button {
                let name = if is_start {
                    self.files.pop_front()
                } else {
                    // The name continues from the row above.
                    self.blocks.last().map(|block| block.name.clone())
                };
                self.blocks.push(Block {
                    kind: BlockKind::File { is_start },
                    name: name.unwrap_or_default(),
                    row,
                    column,
                    rows: 1,
                    columns: 0,
                });
            }
            is_button = true;
            if let Some(block) = self.blocks.last_mut() {
                block.columns += 1;
            }
            if !matches!(*c, '\0' | HARD_SPACE) {
                self.glyph(column, row, *c, *style);
            }
        }
    }

    /// Add a column to the chip of a reference, or begin one. A new row begins with the rest of the chip.
    fn chip_cell(&mut self, c: char, column: usize, row: usize, is_open: bool) {
        let is_start = c == '\0';
        if is_start || !is_open {
            let kind = if is_start {
                self.references.pop_front().map(BlockKind::Reference)
            } else {
                self.blocks.last().map(|block| block.kind)
            };
            let Some(kind) = kind else {
                return;
            };
            self.blocks.push(Block {
                kind,
                name: String::new(),
                row,
                column,
                rows: 1,
                columns: 0,
            });
        }
        if let Some(block) = self.blocks.last_mut() {
            block.columns += 1;
            match c {
                '\0' => {}
                HARD_SPACE => block.name.push(' '),
                c => block.name.push(c),
            }
        }
    }

    /// Write the collected text. With `empty`, it also writes an empty row.
    fn flush(&mut self, empty: bool) {
        if self.text.is_empty() && !empty {
            return;
        }
        self.before_row();
        let cells = std::mem::take(&mut self.text);
        let inset = if self.code && self.is_document() {
            self.code_row.get_or_insert(self.row);
            CODE_INSET
        } else {
            0
        };
        let left = self.indent(self.lists.len()) + inset;
        let mut column = self.prefix.take().unwrap_or(left);
        let margin = (self.quote * QUOTE_INDENT).min(self.columns / 2) + inset;
        let indent = column.saturating_sub(margin);
        put_start(&mut self.starts, self.row, RowStart::New { indent });
        let mut at = 0;
        loop {
            self.decoration(self.row, self.code, left);
            let width = self.columns.saturating_sub(column + inset).max(1);
            let (end, next) = wrap(&cells, at, cells.len(), width, self.code);
            self.draw_cells(&cells[at..end], column, self.row);
            self.row += 1;
            if next >= cells.len() {
                return;
            }
            let spaces = next - end;
            put_start(&mut self.starts, self.row, RowStart::Wrapped { spaces });
            at = next;
            column = left;
        }
    }

    fn table_row(&mut self) {
        self.before_row();
        let start = self.out.len();
        let cells = std::mem::take(&mut self.text);
        let table = std::mem::take(&mut self.table);
        let left = self.indent(self.lists.len());
        let available = self.columns - left;
        let columns = self.alignments.len().max(1);
        let slots =
            ((available + TABLE_GUTTER) / (TABLE_CELL_MIN + TABLE_GUTTER)).clamp(1, columns);
        let width = ((available + TABLE_GUTTER) / slots)
            .saturating_sub(TABLE_GUTTER)
            .max(1);
        for line in table.chunks(slots) {
            let mut bottom = self.row + 1;
            for (slot, cell) in line.iter().enumerate() {
                let column = left + slot * (width + TABLE_GUTTER);
                let (mut row, mut at) = (self.row, cell.text.start);
                loop {
                    let (end, next) = wrap(&cells, at, cell.text.end, width, false);
                    let spare = width - (end - at);
                    let pad = match cell.align {
                        Alignment::Right => spare,
                        Alignment::Center => spare / 2,
                        Alignment::None | Alignment::Left => 0,
                    };
                    self.draw_cells(&cells[at..end], column + pad, row);
                    row += 1;
                    if next == cell.text.end {
                        break;
                    }
                    at = next;
                }
                bottom = bottom.max(row);
            }
            for row in self.row..bottom {
                self.decoration(row, false, left);
                for slot in 1..slots {
                    self.glyph(
                        left + slot * (width + TABLE_GUTTER) - 2,
                        row,
                        '|',
                        Style::DIM,
                    );
                }
            }
            self.row = bottom;
        }
        self.out[start..].sort_by_key(|glyph| (glyph.row, glyph.column));
        if self.table_header || (slots == 1 && columns > 1) {
            self.rule(left);
        }
    }

    /// A line over the full width. It is not a line of the text.
    fn rule(&mut self, left: usize) {
        self.glyph(left, self.row, '\0', Style::RULE);
        put_start(&mut self.starts, self.row, RowStart::Wrapped { spaces: 0 });
        self.row += 1;
    }

    fn mark(&mut self, mark: &str) {
        let style = self.style;
        self.style = style.with(Style::DIM);
        mark.chars().for_each(|c| self.cell(c));
        self.style = style;
    }

    /// An attachment in the text. `is_image` is true for `![...](...)`.
    fn attach(&mut self, name: &str, is_image: bool) {
        let embed = self.embed.map_or(Embed::Missing, |embed| embed(name));
        match embed {
            Embed::Image { rows } if is_image && !self.in_cell => {
                self.flush(false);
                self.gap = true;
                self.before_row();
                let column = self.indent(self.lists.len());
                self.blocks.push(Block {
                    kind: BlockKind::Image,
                    name: name.to_owned(),
                    row: self.row,
                    column,
                    rows,
                    columns: self.columns - column,
                });
                // An image has no text, so it is one empty line.
                for row in self.row + 1..self.row + rows {
                    put_start(&mut self.starts, row, RowStart::Wrapped { spaces: 0 });
                }
                self.row += rows;
                self.gap = true;
                self.hidden = 1;
            }
            Embed::Missing => {
                let style = self.style;
                self.style = style.with(Style::ERROR);
                self.characters(&format!("{MISSING_ATTACHMENT} {name}"));
                self.style = style;
                self.hidden = 1;
            }
            Embed::Image { .. } | Embed::File => {
                self.span(Style::FILE);
                self.files.push_back(name.to_owned());
                self.cell('\0');
                (0..=ICON_COLUMNS).for_each(|_| self.cell(HARD_SPACE));
                // The text of an image is its name, but the user can write a text for a link.
                if is_image {
                    self.end_button(name);
                    self.hidden = 1;
                }
            }
        }
    }

    /// Close a file button. It needs a text.
    fn end_button(&mut self, name: &str) {
        if self.text.last().is_some_and(|(c, _)| *c == HARD_SPACE) {
            self.characters(name);
        }
        self.cell(HARD_SPACE);
        self.style = self.spans.pop().unwrap_or_default();
    }

    /// Follow the tags of a hidden text. Returns true if the event is a part of it.
    fn hides(&mut self, event: &Event) -> bool {
        if self.hidden == 0 {
            return false;
        }
        match event {
            Event::Start(_) => self.hidden += 1,
            Event::End(_) => self.hidden -= 1,
            _ => {}
        }
        true
    }

    fn event(&mut self, event: Event) {
        if self.hides(&event) {
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) if self.code => self.lines(&text),
            Event::Text(text) => self.plain(&text),
            Event::Code(text) => {
                let style = self.style;
                self.style = style.with(Style::CODE);
                self.characters(&text);
                self.style = style;
            }
            // The Office shows HTML as text.
            Event::Html(text) | Event::InlineHtml(text) => self.lines(&text),
            // An image ended the row already.
            Event::SoftBreak if self.text.is_empty() && self.is_document() => {}
            // The user sees the rows as in the text, not as one paragraph.
            Event::SoftBreak if self.is_document() && !self.in_cell => self.flush(true),
            Event::SoftBreak => self.cell(' '),
            Event::HardBreak if self.in_cell => self.cell(' '),
            Event::HardBreak => self.flush(true),
            Event::Rule => {
                self.before_row();
                let left = self.indent(self.lists.len());
                self.rule(left);
                self.gap = true;
            }
            Event::TaskListMarker(done) => {
                self.text.clear();
                self.mark(if done { "[x] " } else { "[ ] " });
            }
            Event::InlineMath(text) | Event::DisplayMath(text) | Event::FootnoteReference(text) => {
                self.characters(&text);
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::BlockQuote(_) => {
                self.flush(false);
                self.gap = true;
                self.quote += 1;
            }
            Tag::List(first) => {
                self.flush(false);
                self.gap |= self.lists.is_empty();
                self.lists.push(first);
            }
            Tag::Item => {
                self.flush(false);
                let mark = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}. ", *number - 1)
                    }
                    _ => "- ".to_owned(),
                };
                self.prefix = Some(self.indent(self.lists.len() - 1));
                self.mark(&mark);
            }
            // Do not mix the list marker with a code block or a table row.
            Tag::Heading { .. } => {
                self.flush(false);
                self.gap = true;
                self.heading = true;
            }
            Tag::CodeBlock(_) => {
                self.flush(false);
                self.gap = true;
                self.code = true;
            }
            Tag::Table(alignments) => {
                self.flush(false);
                self.gap = true;
                self.alignments = alignments;
            }
            Tag::TableHead => self.table_header = true,
            Tag::TableCell => {
                self.in_cell = true;
                let align = self.alignments.get(self.table.len()).copied();
                self.table.push(TableCell {
                    text: self.text.len()..self.text.len(),
                    align: align.unwrap_or(Alignment::None),
                });
            }
            Tag::Emphasis => self.span(Style::EM),
            Tag::Strong => self.span(Style::STRONG),
            Tag::Strikethrough => self.span(Style::STRIKE),
            Tag::Link { dest_url, .. } => match attachment(&dest_url) {
                Some(name) if self.is_document() => self.attach(name, false),
                _ => self.span(Style::LINK),
            },
            Tag::Image { dest_url, .. } => match attachment(&dest_url) {
                Some(name) if self.is_document() => self.attach(name, true),
                _ => self.span(Style::DIM),
            },
            _ => {}
        }
    }

    fn span(&mut self, style: Style) {
        self.spans.push(self.style);
        self.style = self.style.with(style);
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Item => self.flush(false),
            TagEnd::Paragraph
            | TagEnd::BlockQuote(_)
            | TagEnd::Heading(_)
            | TagEnd::CodeBlock
            | TagEnd::HtmlBlock => {
                self.flush(false);
                if matches!(tag, TagEnd::BlockQuote(_)) {
                    self.quote -= 1;
                }
                if let Some(row) = self.code_row.take() {
                    let column = self.indent(self.lists.len());
                    self.blocks.push(Block {
                        kind: BlockKind::Code,
                        name: String::new(),
                        row,
                        column,
                        rows: self.row - row,
                        columns: self.columns - column,
                    });
                }
                self.heading = false;
                self.code = false;
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.gap |= self.lists.is_empty();
            }
            TagEnd::TableCell => {
                let end = self.text.len();
                if let Some(cell) = self.table.last_mut() {
                    cell.text.end = end;
                }
                self.in_cell = false;
            }
            TagEnd::TableHead => {
                self.table_row();
                self.table_header = false;
            }
            TagEnd::TableRow => self.table_row(),
            TagEnd::Table => self.gap = true,
            TagEnd::Link if self.style.has(Style::FILE) => {
                let name = self.files.back().cloned().unwrap_or_default();
                self.end_button(&name);
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => self.style = self.spans.pop().unwrap_or_default(),
            _ => {}
        }
    }

    /// Text without line ends. An entity can still give a control character.
    fn characters(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' | '\r' | '\t' => self.cell(' '),
                ' ' if self.style.has(Style::FILE) => self.cell(HARD_SPACE),
                c if c.is_control() => self.cell(REPLACEMENT),
                c => self.cell(c),
            }
        }
    }

    /// Text with marks for the links that have no Markdown syntax.
    fn plain(&mut self, text: &str) {
        let mut at = 0;
        for link in links(text) {
            self.words(&text[at..link.start]);
            let style = self.style;
            self.style = style.with(Style::LINK);
            self.characters(&text[link.clone()]);
            self.style = style;
            at = link.end;
        }
        self.words(&text[at..]);
    }

    /// Remove the word of a chip, which has another style than the number. A link, code and a button stay.
    fn remove_word(&mut self, count: usize) -> bool {
        let start = self.text.len() - count;
        let kept = Style::LINK.with(Style::FILE).with(Style::CODE);
        let is_plain = !self.text[start..].iter().any(|(_, style)| style.has(kept));
        if is_plain {
            self.text.truncate(start);
        }
        is_plain
    }

    /// Text without addresses. A reference to a known entry is a chip.
    fn words(&mut self, text: &str) {
        let is_other = self.heading || self.style.has(Style::LINK.with(Style::FILE));
        let Some(find) = self.find.filter(|_| !is_other && text.contains('#')) else {
            self.characters(text);
            return;
        };
        let start = self.text.len().saturating_sub(WORDS_BEFORE);
        let before: String = self.text[start..].iter().map(|(c, _)| *c).collect();
        let mut at = 0;
        for mention in mentions(&before, text) {
            let found = find(mention.kind, mention.number);
            self.asked.push((mention.kind, mention.number, found));
            let Some(reference) = found else {
                continue;
            };
            let word = before[before.len() - mention.word..].chars().count();
            // Only spaces are between the word and the number.
            if word == 0 || !self.remove_word(word) {
                self.characters(&text[at..mention.range.start]);
            }
            at = mention.range.end;
            self.references.push_back(reference);
            // Half a column on each side.
            self.text.push(('\0', Style::REFERENCE));
            for c in reference.label().chars() {
                let c = if c == ' ' { HARD_SPACE } else { c };
                self.text.push((c, Style::REFERENCE));
            }
        }
        self.characters(&text[at..]);
    }

    /// Text with line ends, such as code.
    fn lines(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' if self.in_cell => self.cell(' '),
                '\n' => self.flush(true),
                '\t' => {
                    let pad = if self.code {
                        TAB_COLUMNS - self.text.len() % TAB_COLUMNS
                    } else {
                        1
                    };
                    (0..pad).for_each(|_| self.cell(' '));
                }
                c if c.is_control() => {}
                c => self.cell(c),
            }
        }
    }
}

/// The addresses in a text.
fn links(text: &str) -> Vec<Range<usize>> {
    let mut links = Vec::new();
    let mut start = 0;
    for word in text.split_inclusive(|c: char| c.is_whitespace() || c == '<') {
        let inner = word.trim_start_matches(['(', '*', '_', '~', '"', '\'']);
        let from = start + word.len() - inner.len();
        start += word.len();
        let mut link = inner.trim_end_matches(|c: char| c.is_whitespace() || c == '<');
        loop {
            let shorter =
                link.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '"', '\'']);
            let open = shorter.matches('(').count();
            link = match shorter.strip_suffix(')') {
                Some(inner) if shorter.matches(')').count() > open => inner,
                _ => {
                    link = shorter;
                    break;
                }
            };
        }
        if is_address(link) {
            links.push(from..from + link.len());
        }
    }
    links
}

fn is_address(link: &str) -> bool {
    let is_host = |host: &str| {
        host.split('.').count() > 1
            && host.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            })
    };
    if let Some(start) = LINK_STARTS.iter().find(|start| link.starts_with(**start)) {
        let rest = &link[start.len()..];
        let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
        return is_host(host) || (*start == "www." && !host.is_empty() && is_host(link));
    }
    link.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
            && is_host(host)
    })
}

#[cfg(test)]
mod tests {
    use office_core::ids::{FileId, TodoId};

    use super::*;

    fn rows(text: &str, columns: usize) -> Vec<String> {
        let rows = layout(text, columns);
        let mut lines = vec![String::new(); rows.count];
        for glyph in &rows.glyphs {
            let line = &mut lines[glyph.row];
            if glyph.style.has(Style::CODE_ROW) {
                continue;
            }
            if glyph.style.has(Style::RULE) {
                line.push_str("---");
                continue;
            }
            while line.chars().count() < glyph.column {
                line.push(' ');
            }
            line.push(glyph.c);
        }
        lines
    }

    fn style_of(text: &str, c: char) -> Style {
        let rows = layout(text, 80);
        rows.glyphs.iter().find(|glyph| glyph.c == c).unwrap().style
    }

    #[test]
    fn paragraphs_wrap_at_words() {
        assert_eq!(rows("one two three", 8), ["one two", "three"]);
        assert_eq!(rows("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(rows("one\ntwo\n\nthree", 80), ["one two", "", "three"]);
        assert_eq!(rows("one  \ntwo", 80), ["one", "two"]);
        assert_eq!(layout("", 80), Rows::default());
        assert_eq!(layout("[a]: b", 80).count, 1);
    }

    #[test]
    fn lists_have_markers_and_indents() {
        assert_eq!(
            rows("Text\n- a\n- b c d\n  1. x\n  2. y\n\nEnd", 8),
            [
                "Text", "", "- a", "- b c d", "   1. x", "   2. y", "", "End"
            ]
        );
        assert_eq!(rows("- one two three", 8), ["- one", "   two", "   three"]);
        assert_eq!(rows("- [x] a\n- [ ] b", 20), ["[x] a", "[ ] b"]);
        assert_eq!(rows("3. a\n4. b", 20), ["3. a", "4. b"]);
        assert!(style_of("- a", '-').has(Style::DIM));
    }

    #[test]
    fn code_keeps_its_lines() {
        let text = "Text\n```rust\nfn a() {\n\tb();\n\n}\n```\nend";
        assert_eq!(
            rows(text, 20),
            ["Text", "", "fn a() {", "    b();", "", "}", "", "end"]
        );
        let code = layout("```\na b\n```", 2);
        assert_eq!(code.count, 2);
        assert!(code.glyphs[0].style.has(Style::CODE_ROW));
        assert!(style_of("a `b` c", 'b').has(Style::CODE));
        assert!(!style_of("a `b` c", 'c').has(Style::CODE));
    }

    #[test]
    fn quotes_and_rules_have_decorations() {
        assert_eq!(rows("> a\n> > b", 20), ["| a", "", "| | b"]);
        assert_eq!(rows("a\n\n---\n\nb", 20), ["a", "", "---", "", "b"]);
    }

    #[test]
    fn tables_have_slots() {
        let table = "| Name | N |\n|:--|--:|\n| one | 1 |\n| a long name | 22 |";
        assert_eq!(
            rows(table, 21),
            [
                "Name      |         N",
                "---",
                "one       |         1",
                "a long    |        22",
                "name      |",
            ]
        );
        // A narrow table has one cell in each row.
        assert_eq!(
            rows("|a|b|\n|-|-|\n|1|2|", 8),
            ["a", "b", "---", "1", "2", "---"]
        );
    }

    #[test]
    fn styles_come_from_the_text() {
        assert!(style_of("**a**", 'a').has(Style::STRONG));
        assert!(style_of("*a*", 'a').has(Style::EM));
        assert!(style_of("~~a~~", 'a').has(Style::STRIKE));
        assert!(style_of("# a", 'a').has(Style::HEADING));
        assert!(style_of("[a](b)", 'a').has(Style::LINK));
        assert_eq!(rows("a <b>x</b> &amp; &lt;", 40), ["a <b>x</b> & <"]);
    }

    #[test]
    fn plain_addresses_are_links() {
        let found = |text: &str| -> Vec<String> {
            links(text)
                .into_iter()
                .map(|link| text[link].to_owned())
                .collect()
        };
        assert_eq!(
            found("See (https://a.example/x_(y)), www.b.example. or c@d.example!"),
            ["https://a.example/x_(y)", "www.b.example", "c@d.example"]
        );
        assert!(found("http://localhost a.b e.g. @x http://").is_empty());
        assert!(style_of("go to https://z.example now", 'z').has(Style::LINK));
    }

    /// The labels of the references, in a layout of this width.
    fn references(text: &str, columns: usize) -> Vec<String> {
        // All entries exist, but not #99.
        let find = |kind: Kind, number: u32| match kind {
            _ if number == 99 => None,
            Kind::Todo => TodoId::new(number).map(Reference::Todo),
            Kind::File => FileId::new(number).map(Reference::File),
            Kind::Ticket | Kind::Mail | Kind::Job => None,
        };
        let shown = document(text, columns, &|_| Embed::Missing, Some(&find));
        let blocks = shown.blocks.iter();
        let labels = blocks.filter_map(|block| match &block.kind {
            BlockKind::Reference(reference) => Some(reference.label()),
            _ => None,
        });
        labels.collect()
    }

    #[test]
    fn known_references_are_chips() {
        assert_eq!(
            references("See **to-do #1**, #2 and files #3-#4.", 60),
            ["Todo #1", "Todo #2", "File #3", "File #4"]
        );
        assert_eq!(references("- [x] #5\n\n> #6", 60), ["Todo #5", "Todo #6"]);
        for text in ["a to-do **#5** b", "a **to-do** #5 b", "a **to-do #5** b"] {
            let shown = message(text, 60, &|_, number| {
                TodoId::new(number).map(Reference::Todo)
            });
            let left: String = shown.glyphs.iter().map(|glyph| glyph.c).collect();
            assert_eq!(
                (left.replace(' ', ""), shown.blocks.len()),
                ("ab".into(), 1),
                "{text}"
            );
        }
        for text in [
            "to-do #99",
            "ticket #1",
            "`#1`",
            "```\n#1\n```",
            "# Report of #1",
            "https://a.example/#1",
            "[#1](https://a.example)",
            "color #11aa33",
        ] {
            assert!(references(text, 60).is_empty(), "{text}");
        }
        assert!(!references("to-do #123", 6).is_empty());
    }

    #[test]
    fn a_document_has_places_for_its_files() {
        let embed = |name: &str| match name {
            "a.png" => Embed::Image { rows: 3 },
            "b.md" => Embed::File,
            _ => Embed::Missing,
        };
        let text = "One\ntwo ![x](attachment:a.png) [the notes](attachment:b.md)\n\n\
                    > quote\n\n```\ncode\n```\n\n[c](attachment:c.txt)";
        let shown = document(text, 40, &embed, None);
        let kinds: Vec<(&BlockKind, &str)> = shown
            .blocks
            .iter()
            .map(|block| (&block.kind, block.name.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (&BlockKind::Image, "a.png"),
                (&BlockKind::File { is_start: true }, "b.md"),
                (&BlockKind::Code, ""),
            ]
        );
        let row_of = |c: char| {
            let glyph = shown.glyphs.iter().find(|glyph| glyph.c == c);
            glyph.unwrap().row
        };
        // A line of the text is a row, and an image has its own rows.
        assert_eq!((row_of('O'), row_of('w')), (0, 1));
        let image = &shown.blocks[0];
        assert_eq!((image.row, image.rows), (3, 3));
        assert!(row_of('h') >= image.row + image.rows);
        assert_eq!(shown.blocks[2].row, row_of('d'));
        let text: String = shown.glyphs.iter().map(|glyph| glyph.c).collect();
        assert!(
            text.replace(HARD_SPACE, " ")
                .contains("Missing attachment: c.txt")
        );
        // The chat shows the same text without blocks.
        assert!(layout("[the notes](attachment:b.md)", 40).blocks.is_empty());
    }

    #[test]
    fn the_first_line_has_no_marks() {
        for (text, line) in [
            ("", ""),
            ("One line", "One line"),
            (
                "\n\n# The **big** [link](https://example.com)\n\nMore",
                "The big link",
            ),
            (
                "- `docs/style.md`, section 2\n- Two",
                "docs/style.md, section 2",
            ),
            ("Soft\nbreak", "Soft"),
            ("```rust\nfn main() {}\nmore\n```", "fn main() {}"),
            ("---\n\n> Quote", "Quote"),
            ("| A | B |\n|---|---|\n| 1 | 2 |", "A"),
            ("![shot.png](attachment:shot.png)\n\nSee it", "shot.png"),
        ] {
            assert_eq!(first_line(text), line, "{text:?}");
        }
    }
}
