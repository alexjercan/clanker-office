//! The work of an agent on its computer: the to-dos, the changed files, and one file with the comments.
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{FloorView, WorkChange};
use office_core::ids::{AgentId, CommentId, TodoId};
use office_core::mail::MailAuthor;
use office_core::todo::{Todo, TodoStatus};
use office_core::work::{
    ChangeEntry, ChangeKind, ChangePart, Changes, FileChange, FileLines, FileMode, LineKind,
    LinePlace, LineSide, WorkComment, WorkRecord, WorkSource, WorkState, path_text,
};

use super::canvas::{Color, Point, Rect, Shade, Stamp};
use super::cards::MUTED_FADE;
use super::clock::TimeFormat;
use super::computer::Place;
use super::controls::{ButtonKind, FIELD_PAD, LIST_BAR_SPACE, Scroll};
use super::editor::{Editor, FIELD_HEIGHT};
use super::microphone::{Field, MIC, Voice};
use super::todos::{self, take_row};
use super::{GAP, Ui, columns};
use crate::input::Key;

pub const SHOW_WORK: &str = "Show work";
const LIST_PERCENT: f32 = 34.0;
/// Ask for the changes again so many seconds after the last answer.
const REFRESH: f64 = 2.0;
const ROW_PAD: i32 = 6;
const TAB: usize = 4;
const LEAST_DIGITS: usize = 3;
/// Of the space for a wrapped line, in a very small window.
const LEAST_COLUMNS: i32 = 8;
/// A comment starts after so many columns. An answer has one step more.
const NOTE_COLUMNS: i32 = 9;
const REPLY_COLUMNS: i32 = 2;
const NOTE_PAD: i32 = 5;
const NOTE_MARGIN: i32 = 3;
const FIELD_ROWS: std::ops::RangeInclusive<i32> = 2..=8;
const PROBLEM_ROWS: usize = 6;
const HOVER_LIGHT: f32 = 0.12;
/// The line numbers, compared with the text.
const NUMBER_FADE: f32 = 0.35;
/// Above and below the text of a small button.
const SMALL_PAD: i32 = 3;
/// A line of code is lower than another line.
const CODE_LESS: i32 = 2;

const TODOS: &str = "To-dos";
const CHANGES: &str = "Changes";
const FILE: &str = "File";
const CHANGED_FILE: &str = "Changed file";
const LINE: &str = "Line";
const COMMENT: &str = "Comment";
const NO_CHANGES: &str = "No changes.";
const BINARY: &str = "Binary file";
const EDIT: &str = "Edit";
const DELETE: &str = "Delete";
const CANCEL: &str = "Cancel";
const ADD_COMMENT: &str = "Add comment";
const SAVE: &str = "Save";
const ASK_BACK: &str = "Send back...";
const SEND_BACK: &str = "Send back";
const APPROVE: &str = "Approve";
const QUESTION: &str = "Approve without the new comments?";
const APPROVED: &str = "APPROVED";
const NO_ANSWER: &str = "The office stopped the work.";
const RENAMED: &str = " -> ";

const STAMP_ANGLE: f32 = -8.0;
/// The size of the stamp, compared with the text.
const STAMP_SCALE: f32 = 1.5;
const STAMP_SPACING: i32 = 3;
const STAMP_MARGIN: i32 = 26;
const STAMP_PAD: (i32, i32) = (12, 9);
/// The seconds until the stamp hits the page, and until it rests.
const STAMP_FALL: f64 = 0.2;
const STAMP_SETTLE: f64 = 0.12;
/// At the start of the fall.
const STAMP_START_SCALE: f32 = 2.0;
const STAMP_START_ALPHA: f32 = 0.35;
/// The hit makes the stamp smaller for a moment.
const STAMP_PRESS: f32 = 0.08;

/// The agent whose computer shows the work of a to-do.
pub fn worker(view: &FloorView, todo: &Todo) -> Option<AgentId> {
    todo.record.work.as_ref()?;
    let agent = todo.record.assigned_to?;
    view.agent(agent).map(|agent| agent.summary.id)
}

/// The state of the work, or of a to-do without work.
pub fn state_label(todo: &Todo) -> &'static str {
    let work = todo.record.work.as_ref();
    work.map_or(todo.record.status.label(), |work| work.state.label())
}

fn rank(todo: &Todo) -> u32 {
    match todo.record.work.as_ref().map(|work| work.state) {
        Some(WorkState::ReadyForReview) => 3,
        Some(WorkState::InProgress) => 2,
        _ if todo.record.status == TodoStatus::InProgress => 1,
        _ => 0,
    }
}

/// The to-dos of an agent that are not finished.
fn open_todos(view: &FloorView, agent: AgentId) -> impl Iterator<Item = &Todo> {
    view.todos.walk().filter(move |todo| {
        todo.record.assigned_to == Some(agent) && !todos::is_finished(todo.record.status)
    })
}

/// What the agent does now, or its last approved work.
pub fn current(view: &FloorView, agent: AgentId) -> Option<&Todo> {
    // The first one wins if two are equal.
    let open = open_todos(view, agent).filter(|todo| rank(todo) > 0);
    let open = open.min_by_key(|todo| std::cmp::Reverse(rank(todo)));
    let approved = || {
        let todos = view.todos.walk();
        let todos = todos.filter(|todo| todo.record.assigned_to == Some(agent));
        let approval = |todo: &Todo| Some(todo.record.work.as_ref()?.approval.as_ref()?.at);
        let todos = todos.filter_map(|todo| Some((approval(todo)?, todo)));
        todos.max_by_key(|(at, _)| *at).map(|(_, todo)| todo)
    };
    open.or_else(approved)
}

/// A value that another thread reads.
#[derive(Debug)]
struct Load<T> {
    value: Option<Result<T, String>>,
    waits: Option<Receiver<Result<T, String>>>,
    /// The time of the last answer.
    at: f64,
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self {
            value: None,
            waits: None,
            at: 0.0,
        }
    }
}

impl<T: PartialEq> Load<T> {
    fn request(&mut self, waits: Receiver<Result<T, String>>) {
        self.waits = Some(waits);
    }

    /// Returns true for an answer.
    fn poll(&mut self, elapsed: f64) -> bool {
        let Some(value) = poll(&mut self.waits) else {
            return false;
        };
        self.at = elapsed;
        self.value = Some(value);
        true
    }

    fn get(&self) -> Option<&T> {
        self.value.as_ref()?.as_ref().ok()
    }

    fn problem(&self) -> Option<&str> {
        Some(self.value.as_ref()?.as_ref().err()?.as_str())
    }
}

/// The answer of another thread, if it is there.
fn poll<T>(waits: &mut Option<Receiver<Result<T, String>>>) -> Option<Result<T, String>> {
    let answer = match waits.as_ref()?.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(NO_ANSWER.to_owned()),
    };
    *waits = None;
    Some(answer)
}

/// The open box for a comment.
#[derive(Clone, Debug)]
struct Note {
    /// `None` adds a new comment.
    comment: Option<CommentId>,
    place: LinePlace,
    text: String,
    editor: Editor,
}

/// The open box for a text to the agent.
#[derive(Clone, Debug, Default)]
struct Letter {
    text: String,
    editor: Editor,
}

/// The texts of the user that are not saved. They stay when the window closes.
#[derive(Clone, Debug, Default)]
struct Draft {
    note: Option<Note>,
    letter: Option<Letter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    Note,
    Letter,
    /// A deletion or an approval has no text.
    Other,
}

/// A change on its way.
#[derive(Debug)]
struct Sending {
    todo: TodoId,
    sent: Sent,
    waits: Option<Receiver<Result<(), String>>>,
}

/// A part of a line of the file that fits in the pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    line: usize,
    start: usize,
    end: usize,
}

/// The lines of the file, ready to draw.
#[derive(Debug, Default)]
struct Sheet {
    /// With spaces in place of tabs. `None` if the text stays the same.
    texts: Vec<Option<String>>,
    spans: Vec<Span>,
    digits: usize,
    columns: i32,
    /// The comments of this file, with the line.
    places: Vec<(LinePlace, Option<usize>)>,
}

/// A selected file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    part: ChangePart,
    file: FileChange,
}

/// The approval that falls on the page while the user looks at it.
#[derive(Debug, Default)]
struct Drop {
    /// The work of the last frame, and if it was approved.
    seen: Option<(TodoId, bool)>,
    start: Option<f64>,
}

impl Drop {
    /// Only a change from open to approved starts the fall. Work that was approved before is at rest.
    fn update(&mut self, now: Option<(TodoId, bool)>, elapsed: f64) {
        if self.seen == now {
            return;
        }
        let falls = match (self.seen, now) {
            (Some((old, false)), Some((new, true))) => old == new,
            _ => false,
        };
        self.start = falls.then_some(elapsed);
        self.seen = now;
    }

    /// The scale and the alpha of the stamp. `None` if it is at rest.
    fn pose(&self, elapsed: f64) -> Option<(f32, f32)> {
        let time = elapsed - self.start?;
        if time < STAMP_FALL {
            // It gets faster until the hit.
            let part = (time / STAMP_FALL) as f32;
            let fallen = part * part;
            let scale = STAMP_START_SCALE + (1.0 - STAMP_START_SCALE) * fallen;
            let alpha = STAMP_START_ALPHA + (1.0 - STAMP_START_ALPHA) * fallen;
            return Some((scale, alpha));
        }
        let part = (time - STAMP_FALL) / STAMP_SETTLE;
        (part < 1.0).then(|| {
            let press = (part * std::f64::consts::PI).sin() as f32;
            (1.0 - STAMP_PRESS * press, 1.0)
        })
    }
}

/// The state of the page. It stays when the computer closes, so that no text gets lost.
#[derive(Debug, Default)]
pub struct Work {
    agent: Option<AgentId>,
    todo: Option<TodoId>,
    source: Option<WorkSource>,
    /// The state of the work at the last request.
    known: Option<(WorkState, Option<String>)>,
    changes: Load<Changes>,
    choice: Option<Choice>,
    mode: FileMode,
    file: Load<FileLines>,
    sheet: Sheet,
    list: Scroll,
    pane: Scroll,
    drafts: BTreeMap<TodoId, Draft>,
    /// The question before an approval is open.
    confirms: bool,
    sending: Option<Sending>,
    problem: Option<String>,
    /// Scroll to the open box for a comment.
    reveals: bool,
    drop: Drop,
}

/// A row of the list at the left.
enum Row<'a> {
    Heading(String),
    Todo(&'a Todo),
    Rule,
    File(&'a ChangeEntry, &'a FileChange),
    Empty,
}

/// What a click in a comment does.
enum Act {
    Edit(CommentId),
    Delete(CommentId),
    Cancel,
    Save,
    /// Show this in place of the last problem.
    Say(String),
}

/// One box below a line.
struct Card<'a> {
    author: &'a MailAuthor,
    at: i64,
    text: &'a str,
    is_reply: bool,
    /// The user can change this comment.
    own: Option<CommentId>,
    /// The line is not there any more, so the box has its old text.
    old_line: Option<&'a LinePlace>,
}

enum Item<'a> {
    Card(Card<'a>),
    Editor,
}

/// The boxes below one line.
struct Block<'a> {
    /// The number of spans above it.
    after: usize,
    items: Vec<(Item<'a>, i32)>,
}

impl Block<'_> {
    fn height(&self) -> i32 {
        self.items.iter().map(|(_, height)| height).sum()
    }
}

/// The parts of a line for the pane. A carriage return at the end has no picture.
fn clean(text: &str) -> Option<String> {
    let shown = text.strip_suffix('\r').unwrap_or(text);
    if !shown.contains('\t') {
        return (shown.len() != text.len()).then(|| shown.to_owned());
    }
    let mut out = String::with_capacity(shown.len());
    let mut column = 0;
    for c in shown.chars() {
        if c == '\t' {
            let spaces = TAB - column % TAB;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(c);
            column += 1;
        }
    }
    Some(out)
}

impl Sheet {
    fn read(file: &FileLines) -> Self {
        let lines = file.lines();
        let texts = lines.iter().map(|line| clean(&line.text)).collect();
        let last = lines.iter().filter_map(|line| line.old.max(line.new)).max();
        let digits = last.unwrap_or_default().to_string().len();
        Self {
            texts,
            digits: digits.max(LEAST_DIGITS),
            ..Self::default()
        }
    }

    fn text<'a>(&'a self, file: &'a FileLines, line: usize) -> &'a str {
        self.texts[line]
            .as_deref()
            .unwrap_or(&file.lines()[line].text)
    }

    /// Break the lines at a width. It does nothing if the width is the same.
    fn wrap(&mut self, file: &FileLines, columns: i32) {
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        let width = columns as usize;
        let mut spans = Vec::with_capacity(self.texts.len());
        for line in 0..self.texts.len() {
            let text = self.text(file, line);
            let mut start = 0;
            loop {
                let rest = &text[start..];
                let end = if rest.len() <= width {
                    text.len()
                } else if rest.as_bytes()[..width].is_ascii() {
                    start + width
                } else {
                    let next = rest.char_indices().nth(width);
                    next.map_or(text.len(), |(at, _)| start + at)
                };
                spans.push(Span { line, start, end });
                start = end;
                if start == text.len() {
                    break;
                }
            }
        }
        self.spans = spans;
    }

    /// The number of spans up to the end of a line.
    fn spans_to(&self, line: usize) -> usize {
        self.spans.partition_point(|span| span.line <= line)
    }

    /// The line of each comment. A search in the file runs only after a change.
    fn find(&mut self, file: &FileLines, places: &[&LinePlace]) {
        let same = self.places.iter().map(|(place, _)| place);
        if !same.eq(places.iter().copied()) {
            let find = |place: &&LinePlace| ((*place).clone(), file.find(place));
            self.places = places.iter().map(find).collect();
        }
    }
}

fn kind_color(ui: &Ui, kind: ChangeKind) -> Color {
    let theme = &ui.theme;
    match kind {
        ChangeKind::Added => theme.ok_text,
        ChangeKind::Deleted => theme.err_text,
        ChangeKind::Modified | ChangeKind::Renamed => theme.heading,
    }
}

fn state_color(ui: &Ui, todo: &Todo) -> Color {
    match todo.record.work.as_ref().map(|work| work.state) {
        Some(WorkState::InProgress | WorkState::ReadyForReview) => ui.theme.run_text,
        Some(WorkState::Approved) => ui.theme.ok_text,
        None => ui.theme.muted,
    }
}

/// Draw `+6 -2` at the right end of a row, and take its space from the row.
fn draw_counts(ui: &mut Ui, added: u32, removed: u32, row: &mut Rect) {
    let theme = &ui.theme;
    let parts = [
        (format!("-{removed}"), theme.err_text),
        (format!("+{added}"), theme.ok_text),
    ];
    let cell = ui.cell as f32;
    for (text, color) in parts {
        let width = columns(&text) as f32 * cell;
        let area = Rect {
            x: row.right() - width,
            width,
            ..*row
        };
        ui.label(&text, area, color);
        row.width -= width + cell;
    }
}

/// A button that is lower than the others.
fn small_button(ui: &mut Ui, label: &str, right: &mut f32, y: f32, kind: ButtonKind) -> bool {
    let area = Rect {
        height: small_height(ui) as f32,
        ..ui.from_right(right, y, label)
    };
    ui.button(label, "", area, true, kind)
}

fn small_height(ui: &Ui) -> i32 {
    ui.size + 2 * ui.border + SMALL_PAD
}

/// The height of a line of code.
fn code_height(ui: &Ui) -> i32 {
    ui.line - CODE_LESS
}

/// The place of a new comment at a line of the file.
fn place_of(choice: &Choice, file: &FileLines, line: usize) -> Option<LinePlace> {
    let line = file.lines().get(line)?;
    let (side, number) = line.place()?;
    let old = choice.file.old_path.as_ref();
    let old = old.filter(|_| side == LineSide::Old);
    Some(LinePlace {
        file: path_text(old.unwrap_or(&choice.file.path)),
        side,
        line: number,
        line_text: line.text.clone(),
        commit: choice.part.commit().map(str::to_owned),
    })
}

impl Work {
    /// The computer of an agent opens. `todo` shows its work.
    pub fn open(&mut self, agent: AgentId, todo: Option<TodoId>) {
        self.confirms = false;
        self.problem = None;
        // The first answer of this visit must be new.
        self.known = None;
        self.drop = Drop::default();
        self.changes.at = f64::NEG_INFINITY;
        if self.agent != Some(agent) || todo.is_some() {
            self.agent = Some(agent);
            self.todo = todo;
        }
    }

    pub fn todo(&self) -> Option<TodoId> {
        self.todo
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Another thread still reads something for the page.
    pub fn is_loading(&self) -> bool {
        let has_file = self.choice.is_none() || self.file.value.is_some();
        self.changes.value.is_none() || !has_file || self.sending.is_some()
    }

    /// Escape answers an open question or closes an empty box first. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        if std::mem::take(&mut self.confirms) {
            return true;
        }
        let draft = self.todo.and_then(|todo| self.drafts.get_mut(&todo));
        let Some(draft) = draft else { return false };
        let letter = draft
            .letter
            .take_if(|letter| letter.text.trim().is_empty())
            .is_some();
        letter
            || draft
                .note
                .take_if(|note| note.text.trim().is_empty())
                .is_some()
    }

    /// Draw the page. Returns a to-do that the user wants to see on the whiteboard.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        agent: AgentId,
        area: Rect,
    ) -> Option<TodoId> {
        self.finish();
        // The change of the last frame can be newer than the view of this one.
        let view = place.floor.view();
        let todo = self.find_todo(&view, agent);
        let work = todo.and_then(|todo| todo.record.work.as_ref());
        self.read(ui, place, todo, work);
        let approval = todo.zip(work);
        let approval = approval.map(|(todo, work)| (todo.id(), work.is_approved()));
        self.drop.update(approval, ui.clock.elapsed);

        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let mut space = area;
        let row = take_row(&mut space, button, gap);
        let goes = self.draw_head(ui, todo, work, row);
        let is_ready = work.is_some_and(|work| work.state == WorkState::ReadyForReview);
        let buttons = is_ready.then(|| {
            space.height -= button + gap;
            Rect {
                y: space.bottom() + gap,
                height: button,
                ..space
            }
        });
        if let Some(problem) = &self.problem {
            let width = space.width as i32;
            let height = ui.text_height(problem, width, Some(PROBLEM_ROWS));
            space.height -= height as f32 + gap;
            let at = (space.x as i32, (space.bottom() + gap) as i32);
            let color = ui.theme.danger_text;
            ui.paragraph(problem, at, width, Some(PROBLEM_ROWS), color);
            ui.cues.error(problem);
        }
        let left = Rect {
            width: (space.width * LIST_PERCENT / 100.0).trunc(),
            ..space
        };
        let x = left.right() + gap;
        let right = Rect::new(x, space.y, space.right() - x, space.height);
        self.draw_list(ui, &view, agent, left);
        let writes = is_ready && self.letter().is_some();
        if writes {
            self.draw_letter(ui, place, right);
        } else {
            self.draw_file(ui, place, todo, work, right);
        }
        if let (Some(row), Some(todo), Some(work)) = (buttons, todo, work) {
            self.draw_buttons(ui, place, todo.id(), work, row, right.x);
        }
        if goes { self.todo } else { None }
    }

    fn letter(&mut self) -> Option<&mut Letter> {
        self.drafts.get_mut(&self.todo?)?.letter.as_mut()
    }

    fn note(&mut self) -> Option<&mut Note> {
        self.drafts.get_mut(&self.todo?)?.note.as_mut()
    }

    /// The keys belong to a text.
    fn is_writing(&self) -> bool {
        let draft = self.todo.and_then(|todo| self.drafts.get(&todo));
        draft.is_some_and(|draft| {
            let note = draft.note.as_ref();
            draft.letter.is_some() || note.is_some_and(|note| note.editor.focused)
        })
    }

    /// Take the result of the change that was on its way.
    fn finish(&mut self) {
        let Some(sending) = &mut self.sending else {
            return;
        };
        let Some(result) = poll(&mut sending.waits) else {
            return;
        };
        let (todo, sent) = (sending.todo, sending.sent);
        self.sending = None;
        self.changes.at = f64::NEG_INFINITY;
        if let Err(error) = result {
            self.problem = Some(error);
            return;
        }
        self.problem = None;
        if let Some(draft) = self.drafts.get_mut(&todo) {
            match sent {
                Sent::Note => draft.note = None,
                Sent::Letter => draft.letter = None,
                Sent::Other => {}
            }
        }
    }

    fn send(&mut self, place: &Place, todo: TodoId, sent: Sent, change: WorkChange) {
        self.problem = None;
        self.sending = Some(Sending {
            todo,
            sent,
            waits: Some(place.floor.change_work(todo, change)),
        });
    }

    fn select(&mut self, todo: Option<TodoId>) {
        if self.todo != todo {
            self.todo = todo;
            self.confirms = false;
            self.problem = None;
        }
    }

    /// The selected to-do, or the first one that the agent works on.
    fn find_todo<'a>(&mut self, view: &'a FloorView, agent: AgentId) -> Option<&'a Todo> {
        self.drafts
            .retain(|todo, _| view.todos.get(*todo).is_some());
        let selected = self.todo.and_then(|todo| view.todos.get(todo));
        let is_shown = |todo: &&Todo| {
            let record = &todo.record;
            let is_open = !todos::is_finished(record.status);
            record.assigned_to == Some(agent) && (is_open || record.work.is_some())
        };
        let best = || {
            let todos = open_todos(view, agent);
            todos.min_by_key(|todo| std::cmp::Reverse(rank(todo)))
        };
        let found = selected.filter(is_shown).or_else(best);
        self.select(found.map(Todo::id));
        found
    }

    /// Ask for the changes and the file, and take the answers.
    fn read(&mut self, ui: &Ui, place: &Place, todo: Option<&Todo>, work: Option<&WorkRecord>) {
        let elapsed = ui.clock.elapsed;
        let source = match (todo, work) {
            (Some(todo), Some(_)) => WorkSource::Todo(todo.id()),
            _ => WorkSource::Project,
        };
        if self.source != Some(source) {
            self.source = Some(source);
            self.changes = Load::default();
            self.choose(None);
            self.list = Scroll::default();
            self.known = None;
        }
        let known = work.map(|work| (work.state, work.head.clone()));
        let is_new = self.changes.value.is_none() || self.known != known;
        let is_old = elapsed - self.changes.at >= REFRESH;
        if is_new && self.known != known || self.changes.waits.is_none() && (is_new || is_old) {
            self.known = known;
            self.changes.request(place.floor.work_changes(source));
        }
        let mut asks_file = false;
        if self.changes.poll(elapsed) {
            let next = self
                .changes
                .get()
                .and_then(|changes| self.find_choice(changes));
            // The number of lines can change, and the file stays.
            let same = |a: &Choice, b: &Choice| a.part == b.part && a.file.path == b.file.path;
            let stays = match (&self.choice, &next) {
                (Some(old), Some(new)) => same(old, new),
                (None, None) => true,
                _ => false,
            };
            if stays {
                self.choice = next;
                // The text of a finished part cannot change.
                let part = self.choice.as_ref().map(|choice| &choice.part);
                asks_file = part == Some(&ChangePart::Open);
            } else {
                self.choose(next);
            }
        }
        if let Some(choice) = &self.choice {
            let is_missing = self.file.value.is_none() && self.file.waits.is_none();
            if asks_file || is_missing {
                let (part, file) = (choice.part.clone(), choice.file.clone());
                let waits = place.floor.work_file(source, part, file, self.mode);
                self.file.request(waits);
            }
        }
        let old = self.file.value.take();
        if self.file.poll(elapsed) {
            if self.file.value != old {
                let sheet = self.file.get().map(Sheet::read);
                self.sheet = sheet.unwrap_or_default();
            }
        } else {
            self.file.value = old;
        }
    }

    fn choose(&mut self, choice: Option<Choice>) {
        self.choice = choice;
        self.reload();
    }

    fn reload(&mut self) {
        self.file = Load::default();
        self.sheet = Sheet::default();
        self.pane = Scroll::default();
    }

    /// The same file in the new changes, or the first file.
    fn find_choice(&self, changes: &Changes) -> Option<Choice> {
        let all = || {
            let entries = changes.entries.iter();
            entries.flat_map(|entry| entry.files.iter().map(move |file| (entry, file)))
        };
        let same = self.choice.as_ref().and_then(|old| {
            let same = |(_, file): &(_, &FileChange)| file.path == old.file.path;
            let own = all().find(|it| it.0.part == old.part && same(it));
            own.or_else(|| all().find(same))
        });
        let (entry, file) = same.or_else(|| all().next())?;
        Some(Choice {
            part: entry.part.clone(),
            file: file.clone(),
        })
    }

    /// Returns true for a click on the to-do.
    fn draw_head(
        &mut self,
        ui: &mut Ui,
        todo: Option<&Todo>,
        work: Option<&WorkRecord>,
        mut row: Rect,
    ) -> bool {
        let lines = self.changes.get().map(Changes::lines);
        if let Some(lines) = lines.filter(|lines| lines.added + lines.removed > 0) {
            draw_counts(ui, lines.added, lines.removed, &mut row);
        }
        let Some(todo) = todo else { return false };
        let cell = ui.cell as f32;
        let title = format!("#{} {}", todo.id(), todo.record.title);
        let link = Rect {
            width: (columns(&title) as f32 * cell).min(row.width),
            height: ui.line as f32,
            y: row.y + ui.border as f32,
            ..row
        };
        let hover = ui.hovers(link);
        ui.draw_link(&title, link, hover);
        if let Some(work) = work {
            let x = link.right() + 2.0 * cell;
            let area = Rect::new(x, link.y, row.right() - x, link.height);
            let color = ui.theme.muted;
            ui.label(&work.branch, area, color);
        }
        ui.is_clicked(&title, "", link)
    }

    /// The to-dos and the files.
    fn draw_list(&mut self, ui: &mut Ui, view: &FloorView, agent: AgentId, area: Rect) {
        let mut rows = Vec::new();
        let list: Vec<_> = open_todos(view, agent).collect();
        if !list.is_empty() {
            rows.push(Row::Heading(TODOS.to_owned()));
            rows.extend(list.into_iter().map(Row::Todo));
            rows.push(Row::Rule);
        }
        let first_file = rows.len();
        if let Some(Ok(changes)) = &self.changes.value {
            for entry in &changes.entries {
                let title = match entry.part {
                    ChangePart::Open => ui.clock.text(entry.at, TimeFormat::Letter),
                    ChangePart::Commit(_) => entry.title.clone(),
                };
                rows.push(Row::Heading(title));
                rows.extend(entry.files.iter().map(|file| Row::File(entry, file)));
            }
            if changes.entries.is_empty() {
                rows.push(Row::Empty);
            }
        }
        let (line, border) = (ui.line, ui.border);
        let height = |row: &Row| match row {
            Row::Heading(_) | Row::Empty => line + ROW_PAD,
            Row::Todo(_) | Row::File(..) => line,
            Row::Rule => ROW_PAD + border,
        };
        let is_chosen = |choice: &Option<Choice>, entry: &ChangeEntry, file: &FileChange| {
            let choice = choice.as_ref();
            choice.is_some_and(|it| it.part == entry.part && it.file.path == file.path)
        };

        // The keys go to the next file.
        let writes = self.is_writing();
        let step = |key| i32::from(ui.accept && !writes && ui.input.step(key));
        let step = step(Key::KEY_DOWN) - step(Key::KEY_UP);
        let files: Vec<usize> = (first_file..rows.len())
            .filter(|index| matches!(rows[*index], Row::File(..)))
            .collect();
        let chosen = files.iter().position(|index| match rows[*index] {
            Row::File(entry, file) => is_chosen(&self.choice, entry, file),
            _ => false,
        });
        let mut next = None;
        if let (Some(chosen), true) = (chosen, step != 0) {
            let index = (chosen as i32 + step).clamp(0, files.len() as i32 - 1) as usize;
            next = (index != chosen).then_some(files[index]);
        }

        ui.sunken(area, false);
        let inside = area.shrink(border as f32);
        let total = rows.iter().map(height).sum::<i32>() + ROW_PAD;
        if let Some(next) = next {
            let top = rows[..next].iter().map(height).sum::<i32>();
            let bottom = top + line - inside.height as i32;
            self.list.offset = self.list.offset.clamp(bottom.min(top), top);
        }
        let inside = ui.pane(inside, total, &mut self.list);
        ui.begin_clip(inside);
        let mut y = inside.y - self.list.offset as f32;
        let (pad, cell) = (ROW_PAD as f32, ui.cell as f32);
        let mut select = None;
        for (index, item) in rows.iter().enumerate() {
            let row = Rect {
                y,
                height: height(item) as f32,
                ..inside
            };
            y = row.bottom();
            if !row.overlaps(&inside) {
                continue;
            }
            let mut text = Rect {
                x: row.x + pad,
                width: row.width - 2.0 * pad,
                ..row
            };
            let muted = ui.theme.muted;
            match item {
                Row::Heading(_) | Row::Empty => {
                    text.y += pad;
                    text.height -= pad;
                    let title = match item {
                        Row::Heading(title) => title,
                        _ => NO_CHANGES,
                    };
                    ui.label(title, text, muted);
                }
                Row::Rule => {
                    let rule = Rect {
                        y: row.bottom() - border as f32,
                        height: border as f32,
                        ..row
                    };
                    let color = ui.theme.border;
                    ui.fill(rule, color);
                }
                Row::Todo(todo) => {
                    let is_selected = self.todo == Some(todo.id());
                    ui.list_row(row, is_selected);
                    let state = state_label(todo);
                    let width = columns(state) as f32 * cell;
                    let right = Rect {
                        x: text.right() - width,
                        width,
                        ..text
                    };
                    let color = state_color(ui, todo);
                    ui.label(state, right, color);
                    text.width -= width + cell;
                    let color = ui.theme.text;
                    let title = &todo.record.title;
                    ui.label(&format!("#{} {title}", todo.id()), text, color);
                    if ui.is_clicked(TODOS, title, row) {
                        select = Some(todo.id());
                    }
                }
                Row::File(entry, file) => {
                    ui.list_row(row, is_chosen(&self.choice, entry, file));
                    draw_file_name(ui, file, text);
                    if ui.is_clicked(CHANGED_FILE, &path_text(&file.path), row) {
                        next = Some(index);
                    }
                }
            }
        }
        ui.end_clip();
        let next = next.map(|next| match rows[next] {
            Row::File(entry, file) => Choice {
                part: entry.part.clone(),
                file: file.clone(),
            },
            _ => unreachable!("only a file is a choice"),
        });
        if select.is_some() {
            self.select(select);
        } else if next.is_some() && next != self.choice {
            self.choose(next);
        }
    }

    /// The box for the text to the agent.
    fn draw_letter(&mut self, ui: &mut Ui, place: &Place, area: Rect) {
        let is_busy = self.sending.is_some();
        let bar = draw_frame(ui, area);
        let color = ui.theme.term_strong;
        let label = Rect {
            x: bar.x + ROW_PAD as f32,
            ..bar
        };
        ui.label(SEND_BACK, label, color);
        let field = Rect {
            y: bar.bottom(),
            height: area.bottom() - bar.bottom(),
            ..area
        };
        let elapsed = ui.clock.elapsed;
        let accept = ui.accept;
        ui.accept &= !is_busy;
        let mut problem = None;
        let todo = self.todo;
        if let (Some(todo), Some(Letter { text, editor })) = (todo, self.letter()) {
            problem = Voice::new(place.settings, Field::SendBack(todo)).poll(ui, editor, text);
            // The only field of the page.
            if !editor.focused && !ui.input.clicked() {
                editor.focus(elapsed);
            }
            ui.text_field(SEND_BACK, editor, text, field, "");
        }
        ui.accept = accept;
        if problem.is_some() {
            self.problem = problem;
        }
    }

    fn draw_file(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        todo: Option<&Todo>,
        work: Option<&WorkRecord>,
        area: Rect,
    ) {
        let mut bar = draw_frame(ui, area);
        let inside = area.shrink(ui.border as f32);
        let view = Rect {
            y: bar.bottom(),
            height: inside.bottom() - bar.bottom(),
            ..inside
        };
        if let Some(choice) = &self.choice {
            let y = bar.y + ((bar.height as i32 - small_height(ui)) / 2) as f32;
            let mut right = bar.right() - FIELD_PAD as f32;
            let mut mode = self.mode;
            for (next, label) in [(FileMode::File, FILE), (FileMode::Changes, CHANGES)] {
                let kind = if mode == next {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Plain
                };
                if small_button(ui, label, &mut right, y, kind) {
                    mode = next;
                }
            }
            bar.x += ROW_PAD as f32;
            bar.width = right - bar.x;
            let path = path_text(&choice.file.path);
            let name = match &choice.file.old_path {
                Some(old) => format!("{}{RENAMED}{path}", path_text(old)),
                None => path,
            };
            let color = ui.theme.term_strong;
            ui.label(&name, bar, color);
            if mode != self.mode {
                self.mode = mode;
                self.reload();
                return;
            }
        }
        let problem = self.changes.problem().or(self.file.problem());
        let is_binary = self.file.get() == Some(&FileLines::Binary);
        if let Some(text) = problem.or(is_binary.then_some(BINARY)) {
            let pad = ROW_PAD as f32;
            let at = ((view.x + pad) as i32, (view.y + pad) as i32);
            let width = view.width as i32 - 2 * ROW_PAD;
            let color = ui.theme.term_text.fade(MUTED_FADE);
            ui.begin_clip(view);
            ui.paragraph(text, at, width, None, color);
            ui.end_clip();
        } else {
            self.draw_lines(ui, place, todo, work, view);
        }
        if work.is_some_and(WorkRecord::is_approved) {
            if let Some((scale, alpha)) = self.drop.pose(ui.clock.elapsed) {
                // It is above the page, so the edge of the page does not cut it.
                draw_stamp(ui, view, scale, alpha);
            } else {
                ui.begin_clip(view);
                draw_stamp(ui, view, 1.0, 1.0);
                ui.end_clip();
            }
        }
    }

    /// The lines with their comments. Only the visible ones are drawn.
    fn draw_lines(
        &mut self,
        ui: &mut Ui,
        floor: &Place,
        todo: Option<&Todo>,
        work: Option<&WorkRecord>,
        area: Rect,
    ) {
        let is_ready = work.is_some_and(|work| work.state == WorkState::ReadyForReview);
        let can_change = work.is_some_and(|work| !work.is_approved());
        let is_busy = self.sending.is_some();
        // The box is only for work that waits for the review. An old comment can change also later.
        let note = self
            .note()
            .filter(|note| is_ready || can_change && note.comment.is_some());
        let mut note = note.cloned();
        let (Some(choice), Some(Ok(file)), Some(Ok(changes))) =
            (&self.choice, &self.file.value, &self.changes.value)
        else {
            return;
        };
        let is_here = |place: &LinePlace| {
            changes.place(place).is_some_and(|(entry, index)| {
                let entry = &changes.entries[entry];
                entry.part == choice.part && entry.files[index].path == choice.file.path
            })
        };
        note = note.filter(|note| is_here(&note.place));
        let id = todo.map(Todo::id);
        let voice = id.map(|id| Voice::new(floor.settings, Field::Comment(id)));
        if let (Some(voice), Some(note)) = (voice, &mut note)
            && let Some(problem) = voice.poll(ui, &mut note.editor, &mut note.text)
        {
            self.problem = Some(problem);
        }

        let sheet = &mut self.sheet;
        let numbers = match self.mode {
            FileMode::Changes => 2 * sheet.digits + 1,
            FileMode::File => sheet.digits,
        };
        let gutter = numbers as i32 + 2;
        let free = (area.width as i32 - LIST_BAR_SPACE - 2 * FIELD_PAD) / ui.cell;
        let width = (free - gutter).max(LEAST_COLUMNS);
        sheet.wrap(file, width);

        // The comments of this file, by their place.
        let comments = work.map_or(&[][..], |work| &work.comments);
        let comments: Vec<&WorkComment> = comments.iter().filter(|it| is_here(&it.place)).collect();
        let new = note.as_ref().filter(|note| note.comment.is_none());
        let places: Vec<&LinePlace> = comments
            .iter()
            .map(|comment| &comment.place)
            .chain(new.map(|note| &note.place))
            .collect();
        sheet.find(file, &places);
        let note_width = (area.width as i32 - LIST_BAR_SPACE - NOTE_COLUMNS * ui.cell - GAP).max(0);
        let mut blocks: BTreeMap<usize, Block> = BTreeMap::new();
        for (index, (_, line)) in sheet.places.iter().enumerate() {
            let after = line.map_or(0, |line| sheet.spans_to(line));
            let items = &mut blocks
                .entry(after)
                .or_insert_with(|| Block {
                    after,
                    items: Vec::new(),
                })
                .items;
            let comment = comments.get(index);
            let is_edited = note
                .as_ref()
                .is_some_and(|note| note.comment == comment.map(|comment| comment.id));
            if is_edited {
                let text = note.as_ref().map_or("", |note| note.text.as_str());
                items.push((Item::Editor, editor_height(ui, text, note_width)));
                continue;
            }
            let Some(comment) = comment else { continue };
            let cards = cards(comment, line.is_none(), can_change && !is_busy);
            items.extend(cards.map(|card| {
                let height = card_height(ui, &card, note_width);
                (Item::Card(card), height)
            }));
        }

        let row = code_height(ui);
        let total =
            sheet.spans.len() as i32 * row + blocks.values().map(Block::height).sum::<i32>();
        if std::mem::take(&mut self.reveals) {
            let mut y = 0;
            let mut above = 0;
            for block in blocks.values() {
                y += (block.after - above) as i32 * row;
                above = block.after;
                for (item, height) in &block.items {
                    if matches!(item, Item::Editor) {
                        // The line above the box stays visible too.
                        let lowest = y + height - area.height as i32;
                        let offset = self.pane.offset;
                        self.pane.offset = offset.max(lowest).min((y - row).max(0));
                    }
                    y += height;
                }
            }
        }
        if ui.accept && note.as_ref().is_none_or(|note| !note.editor.focused) {
            let step = |key| i32::from(ui.input.step(key));
            let pages = step(Key::KEY_PAGE_DOWN) - step(Key::KEY_PAGE_UP);
            self.pane.offset += pages * (area.height as i32 - row);
        }
        self.pane.yields = note.as_ref().is_some_and(|note| note.editor.takes_wheel);
        let view = ui.pane(area, total, &mut self.pane);
        ui.begin_clip(view);
        let mut y = view.y as i32 - self.pane.offset;
        let mut above = 0;
        let (mut clicked, mut act) = (None, None);
        let ends = blocks.values().map(Some).chain([None]);
        for block in ends {
            let end = block.map_or(sheet.spans.len(), |block| block.after);
            // Only the visible lines.
            let count = (end - above) as i32;
            let first = ((view.y as i32 - y) / row).clamp(0, count);
            let last = ((view.bottom() as i32 - y).max(0) / row + 1).clamp(first, count);
            for index in first..last {
                let span = sheet.spans[above + index as usize];
                let place = Rect::new(view.x, (y + index * row) as f32, view.width, row as f32);
                let can_comment = is_ready && !is_busy;
                if draw_line(ui, file, sheet, span, gutter, place, can_comment) {
                    clicked = Some(span.line);
                }
            }
            y += count * row;
            above = end;
            for (item, height) in block.iter().flat_map(|block| &block.items) {
                let x = view.x + (NOTE_COLUMNS * ui.cell) as f32;
                let place = Rect::new(x, y as f32, note_width as f32, *height as f32);
                y += height;
                if !place.overlaps(&view) {
                    continue;
                }
                let new = match item {
                    Item::Card(card) => draw_card(ui, card, place),
                    Item::Editor => note
                        .as_mut()
                        .zip(voice)
                        .and_then(|(note, voice)| draw_editor(ui, note, place, is_busy, voice)),
                };
                act = new.or(act);
            }
        }
        ui.end_clip();
        let clicked = clicked.and_then(|line| place_of(choice, file, line));
        drop(blocks);

        let (Some(todo), Some(voice)) = (id, voice) else {
            return;
        };
        // The box can be out of view when the last text arrives.
        let saves = voice.submit(ui, matches!(act, Some(Act::Save)));
        let has_text = note
            .as_ref()
            .is_some_and(|note| !note.text.trim().is_empty());
        if saves && has_text {
            act = Some(Act::Save);
        } else if matches!(act, Some(Act::Save)) {
            act = None;
        }
        // Another line must not take the box while it records.
        let is_free = !voice.is_active(ui);
        let elapsed = ui.clock.elapsed;
        let draft = self.drafts.entry(todo).or_default();
        if note.is_some() {
            let text = |note: &Option<Note>| note.as_ref().map(|note| note.text.clone());
            // The box can grow, or it is out of view.
            self.reveals = text(&draft.note) != text(&note);
            draft.note.clone_from(&note);
        }
        match act {
            Some(Act::Edit(id)) => {
                let comment = work.and_then(|work| work.comment(id));
                if let (Some(comment), true) = (comment, is_free && can_open(draft)) {
                    draft.note = Some(Note {
                        comment: Some(id),
                        place: comment.place.clone(),
                        text: comment.text.clone(),
                        editor: Editor::at_end(&comment.text, true, elapsed),
                    });
                    self.reveals = true;
                }
            }
            Some(Act::Delete(comment)) => {
                let change = WorkChange::EditComment {
                    comment,
                    text: None,
                };
                self.send(floor, todo, Sent::Other, change);
            }
            Some(Act::Cancel) => {
                draft.note = None;
                self.problem = None;
            }
            Some(Act::Say(text)) => self.problem = Some(text).filter(|text| !text.is_empty()),
            Some(Act::Save) => {
                if let Some(Note {
                    comment,
                    place,
                    text,
                    ..
                }) = note
                {
                    let change = match comment {
                        Some(comment) => WorkChange::EditComment {
                            comment,
                            text: Some(text),
                        },
                        None => WorkChange::Comment { place, text },
                    };
                    self.send(floor, todo, Sent::Note, change);
                }
            }
            None => {
                if let (Some(place), true) = (clicked, is_free && can_open(draft)) {
                    draft.note = Some(Note {
                        comment: None,
                        place,
                        text: String::new(),
                        editor: Editor::at_end("", true, elapsed),
                    });
                    self.reveals = true;
                }
            }
        }
    }

    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        todo: TodoId,
        work: &WorkRecord,
        row: Rect,
        middle: f32,
    ) {
        let is_free = self.sending.is_none();
        let mut right = row.right();
        let cancel = |ui: &mut Ui| {
            let area = Rect {
                x: middle,
                width: ui.button_width(CANCEL) as f32,
                ..row
            };
            ui.button(CANCEL, "", area, is_free, ButtonKind::Plain)
        };
        if let Some(letter) = self.letter() {
            let text = letter.text.clone();
            let voice = Voice::new(place.settings, Field::SendBack(todo));
            let is_ready = !text.trim().is_empty() || work.unsent(true).next().is_some();
            let can_send = is_free && voice.can_submit(ui, is_ready);
            let area = ui.from_right(&mut right, row.y, SEND_BACK);
            let clicked = ui.button(SEND_BACK, "", area, can_send, ButtonKind::Primary);
            let area = ui.from_right(&mut right, row.y, MIC);
            let accept = ui.accept;
            ui.accept &= is_free;
            if let Some(text) = voice.button(ui, area) {
                self.problem = Some(text).filter(|text| !text.is_empty());
            }
            ui.accept = accept;
            let sends = voice.submit(ui, clicked) && is_ready;
            if cancel(ui) {
                self.problem = None;
                if let Some(draft) = self.drafts.get_mut(&todo) {
                    draft.letter = None;
                }
            } else if sends {
                self.send(place, todo, Sent::Letter, WorkChange::SendBack { text });
            }
            return;
        }
        let area = ui.from_right(&mut right, row.y, APPROVE);
        let approves = ui.button(APPROVE, "", area, is_free, ButtonKind::Primary);
        if self.confirms {
            if cancel(ui) {
                self.confirms = false;
            }
            let x = middle + (ui.button_width(CANCEL) + 2 * GAP) as f32;
            let color = ui.theme.heading;
            ui.label(QUESTION, Rect::new(x, row.y, right - x, row.height), color);
        } else {
            let area = ui.from_right(&mut right, row.y, ASK_BACK);
            if ui.button(ASK_BACK, "", area, is_free, ButtonKind::Plain) {
                let letter = Letter {
                    text: String::new(),
                    editor: Editor::at_end("", true, ui.clock.elapsed),
                };
                self.drafts.entry(todo).or_default().letter = Some(letter);
                self.problem = None;
                return;
            }
        }
        if approves {
            // Also a text that is still in the open box.
            let has_note = self.note().is_some_and(|note| !note.text.trim().is_empty());
            let voice = Voice::new(place.settings, Field::Comment(todo));
            let has_note = has_note || voice.is_active(ui);
            let is_new = has_note || work.unsent(true).next().is_some();
            if is_new && !self.confirms {
                self.confirms = true;
            } else {
                self.confirms = false;
                self.send(place, todo, Sent::Other, WorkChange::Approve);
            }
        }
    }
}

/// A box with text of the user must not close by itself.
fn can_open(draft: &Draft) -> bool {
    draft
        .note
        .as_ref()
        .is_none_or(|note| note.text.trim().is_empty())
}

/// Draw the frame of the right side, a terminal in each theme. Returns the area of its bar.
fn draw_frame(ui: &mut Ui, area: Rect) -> Rect {
    ui.sunken(area, false);
    let inside = area.shrink(ui.border as f32);
    let bar = Rect {
        height: ui.button_height() as f32,
        ..inside
    };
    let (color, bar_color) = (ui.theme.term, ui.theme.term_bar);
    ui.fill(inside, color);
    ui.fill(bar, bar_color);
    bar
}

fn draw_file_name(ui: &mut Ui, file: &FileChange, mut row: Rect) {
    let cell = ui.cell as f32;
    let letter = Rect { width: cell, ..row };
    let color = kind_color(ui, file.kind);
    ui.label(file.kind.letter(), letter, color);
    if let Some(lines) = file.lines {
        draw_counts(ui, lines.added, lines.removed, &mut row);
    }
    row.x += 3.0 * cell;
    row.width -= 3.0 * cell;
    let path = path_text(&file.path);
    let (folder, name) = path.split_at(path.rfind('/').map_or(0, |at| at + 1));
    let (text, muted) = (ui.theme.text, ui.theme.muted);
    ui.label(name, row, text);
    let used = (columns(name) + 2) as f32 * cell;
    row.x += used;
    row.width -= used;
    ui.label(folder, row, muted);
}

/// Draw a part of a line. Returns true for a click.
fn draw_line(
    ui: &mut Ui,
    file: &FileLines,
    sheet: &Sheet,
    span: Span,
    gutter: i32,
    area: Rect,
    can_comment: bool,
) -> bool {
    let line = &file.lines()[span.line];
    let can_comment = can_comment && line.place().is_some();
    let hover = can_comment && ui.hovers(area);
    let theme = &ui.theme;
    let (fill, color, sign) = match line.kind {
        LineKind::Added => (Some(theme.diff_added), theme.diff_added_text, "+"),
        LineKind::Removed => (Some(theme.diff_removed), theme.diff_removed_text, "-"),
        LineKind::Note => (None, theme.diff_hunk, ""),
        LineKind::Same => (None, theme.term_text, ""),
    };
    let fill = match (fill, hover) {
        (Some(fill), true) => Some(fill.brightness(HOVER_LIGHT)),
        (None, true) => Some(theme.term_bar),
        (fill, false) => fill,
    };
    let number_color = theme.term_text.fade(NUMBER_FADE);
    if let Some(fill) = fill {
        ui.fill(area, fill);
    }
    let cell = ui.cell as f32;
    let row = Rect {
        x: area.x + FIELD_PAD as f32,
        width: area.width - FIELD_PAD as f32,
        ..area
    };
    let at = |column: i32| Rect {
        x: row.x + column as f32 * cell,
        width: row.width - column as f32 * cell,
        ..row
    };
    let text = &sheet.text(file, span.line)[span.start..span.end];
    if line.kind == LineKind::Note {
        // A long note uses the space of the numbers only in its first row.
        let column = if span.start == 0 { 0 } else { gutter };
        ui.label(text, at(column), color);
        return false;
    }
    if span.start == 0 {
        let digits = sheet.digits;
        let mut column = 0;
        let has_old = gutter > digits as i32 + 2;
        for number in [has_old.then_some(line.old), Some(line.new)]
            .into_iter()
            .flatten()
        {
            if let Some(number) = number {
                ui.label(&format!("{number:>digits$}"), at(column), number_color);
            }
            column += digits as i32 + 1;
        }
        ui.label(sign, at(column), color);
    }
    ui.label(text, at(gutter), color);
    let name = line
        .place()
        .map(|(side, number)| format!("{} {number}", side.id()));
    can_comment && ui.is_clicked(LINE, &name.unwrap_or_default(), area)
}

fn cards(comment: &WorkComment, is_lost: bool, can_change: bool) -> impl Iterator<Item = Card<'_>> {
    let first = Card {
        author: &comment.author,
        at: comment.at,
        text: &comment.text,
        is_reply: false,
        own: (can_change && comment.is_draft()).then_some(comment.id),
        old_line: is_lost.then_some(&comment.place),
    };
    let replies = comment.replies.iter().map(|reply| Card {
        author: &reply.author,
        at: reply.at,
        text: &reply.text,
        is_reply: true,
        own: None,
        old_line: None,
    });
    std::iter::once(first).chain(replies)
}

fn indent(ui: &Ui, is_reply: bool) -> i32 {
    if is_reply { REPLY_COLUMNS * ui.cell } else { 0 }
}

/// The space for the text in a box of a comment.
fn card_width(ui: &Ui, is_reply: bool, width: i32) -> i32 {
    width - indent(ui, is_reply) - 2 * (ui.border + NOTE_PAD)
}

fn card_height(ui: &Ui, card: &Card, width: i32) -> i32 {
    let width = card_width(ui, card.is_reply, width);
    let rows = 1 + i32::from(card.old_line.is_some()) + ui.row_count(card.text, width);
    rows * code_height(ui) + 2 * (ui.border + NOTE_PAD + NOTE_MARGIN)
}

fn draw_card(ui: &mut Ui, card: &Card, area: Rect) -> Option<Act> {
    let indent = indent(ui, card.is_reply) as f32;
    let margin = NOTE_MARGIN as f32;
    let area = Rect::new(
        area.x + indent,
        area.y + margin,
        area.width - indent,
        area.height - 2.0 * margin,
    );
    let theme = &ui.theme;
    let border = if card.is_reply {
        theme.ok_border
    } else {
        theme.border_active
    };
    let (fill, heading, muted, text) = (theme.panel, theme.heading, theme.muted, theme.text);
    ui.bordered(area, border, fill);
    let inside = area.shrink((ui.border + NOTE_PAD) as f32);
    let height = code_height(ui);
    let mut head = Rect {
        height: height as f32,
        ..inside
    };
    let mut act = None;
    if let Some(id) = card.own {
        for (label, new) in [(DELETE, Act::Delete(id)), (EDIT, Act::Edit(id))] {
            let width = (columns(label) * ui.cell) as f32;
            let link = Rect {
                x: head.right() - width,
                width,
                ..head
            };
            let hover = ui.hovers(link);
            ui.draw_link(label, link, hover);
            if ui.is_clicked(label, card.text, link) {
                act = Some(new);
            }
            head.width -= width + (2 * ui.cell) as f32;
        }
    }
    let name = card.author.label();
    ui.label(name, head, heading);
    let used = ((columns(name) + 2) * ui.cell) as f32;
    let time = Rect {
        x: head.x + used,
        width: head.width - used,
        ..head
    };
    let at = ui.clock.text(card.at, TimeFormat::Message);
    ui.label(&at, time, muted);
    let mut y = head.bottom() as i32;
    if let Some(place) = card.old_line {
        let row = Rect {
            y: y as f32,
            ..inside
        };
        let row = Rect {
            height: height as f32,
            ..row
        };
        let line = clean(&place.line_text);
        let line = line.as_deref().unwrap_or(&place.line_text);
        ui.label(
            &format!("{}: {}", place.line, line.trim_start()),
            row,
            muted,
        );
        y += height;
    }
    let at = Point::new(inside.x, y as f32);
    ui.rows_at(card.text, at, inside.width as i32, height, text);
    act
}

fn field_height(ui: &Ui, text: &str, width: i32) -> i32 {
    let inside = card_width(ui, false, width) - 2 * (ui.border + FIELD_PAD);
    // The caret can be on a new line.
    let rows = ui.row_count(text, inside) + i32::from(text.ends_with('\n'));
    let rows = rows.clamp(*FIELD_ROWS.start(), *FIELD_ROWS.end());
    // The editor shows its first row in this height.
    FIELD_HEIGHT + (rows - 1) * ui.line
}

fn editor_height(ui: &Ui, text: &str, width: i32) -> i32 {
    let frame = 2 * (ui.border + NOTE_PAD + NOTE_MARGIN);
    field_height(ui, text, width) + FIELD_PAD + small_height(ui) + frame
}

fn draw_editor(
    ui: &mut Ui,
    note: &mut Note,
    area: Rect,
    is_busy: bool,
    voice: Voice,
) -> Option<Act> {
    let margin = NOTE_MARGIN as f32;
    let height = field_height(ui, &note.text, area.width as i32) as f32;
    let area = Rect {
        y: area.y + margin,
        height: area.height - 2.0 * margin,
        ..area
    };
    let (border, fill) = (ui.theme.border_active, ui.theme.panel);
    ui.bordered(area, border, fill);
    let inside = area.shrink((ui.border + NOTE_PAD) as f32);
    let field = Rect { height, ..inside };
    let accept = ui.accept;
    ui.accept &= !is_busy;
    ui.text_field(COMMENT, &mut note.editor, &mut note.text, field, "");
    let mut right = inside.right();
    let y = field.bottom() + FIELD_PAD as f32;
    let label = if note.comment.is_some() {
        SAVE
    } else {
        ADD_COMMENT
    };
    let place = Rect {
        height: small_height(ui) as f32,
        ..ui.from_right(&mut right, y, label)
    };
    let has_text = !note.text.trim().is_empty();
    let can_save = voice.can_submit(ui, has_text);
    let saves = ui.button(label, "", place, can_save, ButtonKind::Primary);
    let cancels = small_button(ui, CANCEL, &mut right, y, ButtonKind::Plain);
    let place = Rect {
        height: small_height(ui) as f32,
        ..ui.from_right(&mut right, y, MIC)
    };
    let said = voice.button(ui, place);
    ui.accept = accept;
    if saves {
        Some(Act::Save)
    } else {
        cancels.then_some(Act::Cancel).or(said.map(Act::Say))
    }
}

fn draw_stamp(ui: &mut Ui, area: Rect, scale: f32, alpha: f32) {
    let border = 2 * ui.border;
    let size = (ui.size as f32 * STAMP_SCALE) as i32;
    let step = (ui.cell as f32 * STAMP_SCALE) as i32 + STAMP_SPACING;
    let width = columns(APPROVED) * step + 2 * (STAMP_PAD.0 + border);
    let height = size + 2 * (STAMP_PAD.1 + border);
    let margin = STAMP_MARGIN as f32;
    let (width, height) = (width as f32, height as f32);
    let center = Point::new(
        area.right() - margin - width / 2.0,
        area.bottom() - margin - height / 2.0,
    );
    let theme = &ui.theme;
    let stamp = Stamp {
        text: APPROVED,
        size,
        spacing: STAMP_SPACING,
        center,
        width,
        height,
        border: border as f32,
        scale,
        angle: STAMP_ANGLE,
        fill: theme.ok.fade(alpha),
        edge: theme.ok_border.fade(alpha),
        color: theme.ok_text.fade(alpha),
    };
    ui.canvas.stamp(stamp);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(text: &str, columns: i32) -> (FileLines, Sheet) {
        let file = FileLines::from_file(text.as_bytes());
        let mut sheet = Sheet::read(&file);
        sheet.wrap(&file, columns);
        (file, sheet)
    }

    fn rows(text: &str, columns: i32) -> Vec<String> {
        let (file, sheet) = sheet(text, columns);
        let spans = sheet.spans.iter();
        spans
            .map(|span| sheet.text(&file, span.line)[span.start..span.end].to_owned())
            .collect()
    }

    #[test]
    fn long_lines_go_on_in_the_next_row() {
        assert_eq!(rows("abcdefg\n\nab", 3), ["abc", "def", "g", "", "ab"]);
        assert_eq!(rows("abcdef", 3), ["abc", "def"]);
        assert_eq!(rows("\u{e4}b\u{e4}d", 2), ["\u{e4}b", "\u{e4}d"]);
        assert_eq!(rows("a\tb\r\n\tc\r\n", 9), ["a   b", "    c"]);
        assert!(rows("", 9).is_empty());
        let (_, sheet) = sheet("abcdefg\nab\n", 3);
        assert_eq!([0, 1].map(|line| sheet.spans_to(line)), [3, 4]);
    }

    #[test]
    fn a_new_approval_falls_and_then_rests() {
        let todo = |id| TodoId::new(id).unwrap();
        let mut drop = Drop::default();
        drop.update(Some((todo(1), false)), 1.0);
        assert_eq!(drop.pose(1.0), None);
        drop.update(Some((todo(1), true)), 2.0);
        assert_eq!(drop.pose(2.0), Some((STAMP_START_SCALE, STAMP_START_ALPHA)));
        drop.update(Some((todo(1), true)), 2.1);
        let (scale, alpha) = drop.pose(2.1).unwrap();
        assert!(1.0 < scale && scale < STAMP_START_SCALE);
        assert!(STAMP_START_ALPHA < alpha && alpha < 1.0);
        let (scale, alpha) = drop.pose(2.0 + STAMP_FALL + STAMP_SETTLE / 2.0).unwrap();
        assert!(scale < 1.0 && alpha == 1.0);
        assert_eq!(drop.pose(2.0 + STAMP_FALL + STAMP_SETTLE + 0.01), None);

        // Another to-do, and work that was approved before.
        drop.update(Some((todo(2), false)), 3.0);
        drop.update(Some((todo(1), true)), 4.0);
        assert_eq!(drop.pose(4.0), None);
        let mut drop = Drop::default();
        drop.update(Some((todo(1), true)), 5.0);
        assert_eq!(drop.pose(5.0), None);
    }

    #[test]
    fn a_very_long_file_is_fast() {
        let text = format!("{}\n", "x".repeat(4_000_000)) + &"line\n".repeat(400_000);
        let start = std::time::Instant::now();
        let (_, sheet) = sheet(&text, 50);
        assert_eq!(sheet.spans.len(), 80_000 + 400_000);
        assert!(start.elapsed().as_secs() < 2);
    }
}
