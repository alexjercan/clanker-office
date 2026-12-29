//! The whiteboard: the to-dos of all agents, one of them with its text, and the form that changes it.
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::Command;
use office_core::ids::{AgentId, TodoId};
use office_core::ticket::AttachmentView;
use office_core::todo::{
    Todo, TodoChange, TodoFields, TodoForm, TodoPriority, TodoStatus, TodoTarget, TodoTree,
};

use super::canvas::{Color, Rect};
use super::composer::{Answer, Composer, Labels, Task};
use super::computer::Place;
use super::controls::{ButtonKind, FIELD_PAD, LIST_BAR_SPACE, ListState, Pill, Scroll};
use super::document::{ChipAction, ChipChange, Chips, Document, File, Paper};
use super::menu::Menu;
use super::microphone::{Field, Voice};
use super::prop::{Frame, Go, Message, agent_name, agents_by_desk};
use super::refs::Library;
use super::selection::TextId;
use super::tags::{self, TagField};
use super::tickets::ticket_of;
use super::timeline;
use super::work::{self, SHOW_WORK};
use super::{GAP, Ui, columns};
use crate::input::Key;
use crate::preview::Gallery;

const LIST_PERCENT: f32 = 60.0;
/// The status labels need this space in the form. The list gives it up in a small window.
const FORM_COLUMNS: i32 = 54;
const MARK_COLUMNS: i32 = 4;
const INDENT_COLUMNS: i32 = 2;
const NAME_COLUMNS: i32 = 10;
/// In rows without tags, so that more of the title fits.
const SHORT_NAME_COLUMNS: i32 = 6;
/// The longest priority in its box, and a space.
const PRIORITY_COLUMNS: i32 = 9;
const TAGS_COLUMNS: i32 = 27;
/// A row has no tags if its mark and its title have less than this.
const TITLE_COLUMNS: i32 = 30;
/// The box of the filter has space for some tags.
const FILTER_COLUMNS: i32 = 33;
/// The part of a row of the form. The other part is for the agent.
const PRIORITY_PERCENT: f32 = 61.0;
/// The form scrolls if the description has no space for these rows.
const LEAST_ROWS: i32 = 3;
/// The rows of the description in a form that scrolls.
const DESCRIPTION_ROWS: i32 = 4;
/// The files below the text of the form.
const CHIP_ROWS: usize = 1;
/// If the text of a to-do has less rows, the title and the facts scroll with it.
const TEXT_ROWS: i32 = 6;
/// The status, the priority and the agent.
const FACT_ROWS: i32 = 3;
/// Above the pages. The details begin with the complete title if it needs more.
const TITLE_ROWS: usize = 2;
/// The space between two choices.
const CHOICE_SPACE: f32 = 2.0;
const NOBODY: &str = "Nobody";
const EMPTY: &str = "The board is empty.";
const ALL_HIDDEN: &str = "All to-dos are completed or cancelled.";
const NO_MATCH: &str = "No to-do has these tags.";
pub const UNSAVED: &str = "Save or cancel your changes first.";
const DELETED: &str = "Someone deleted this to-do.";
const NOT_SAVED: &str = "The to-do is not saved, because the office stopped the work.";
const STILL_SAVING: &str = "Wait until the to-do is saved.";
const NOT_SELECTED: &str = "Select a to-do, or add a new one.";
const ALL_TAGS: &str = "All tags";
/// The name of the box for a click.
const FILTER: &str = "Filter";
const HIDE_COMPLETED: &str = "Hide completed";
const SHOW_COMPLETED: &str = "Show completed";
const NEW: &str = "New to-do";
const ADD: &str = "Add";
const SAVE: &str = "Save";
const EDIT: &str = "Edit";
const ADD_SUBTASK: &str = "Add subtask";
pub const DELETE: &str = "Delete...";
const YES_DELETE: &str = "Yes, delete";
pub const KEEP: &str = "Keep";
const SHOW_TICKET: &str = "Show ticket";
const STATUS: &str = "Status";
const PRIORITY: &str = "Priority";
const ASSIGNED_TO: &str = "Assigned to";
const TAGS: &str = "Tags";
/// The text of the open to-do.
const TEXT: &str = "To-do text";
const DETAILS: &str = "Details";
const HISTORY: &str = "History";
const TITLE_HINT: &str = "What to do";
/// The box of a row. A click finishes the to-do, or opens it again.
const MARK: &str = "Mark";
const ROW: &str = "To-do";

/// The fields of the form without the title, the text and the files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fields {
    status: TodoStatus,
    priority: TodoPriority,
    tags: Vec<String>,
    assignee: Option<AgentId>,
}

/// The question before something goes away, in the row of the buttons. The result is the answer of a click, and
/// false is `keep`.
pub fn ask_delete(ui: &mut Ui, row: Rect, question: &str, keep: &str) -> Option<bool> {
    let mut right = row.right();
    let place = ui.from_right(&mut right, row.y, YES_DELETE);
    let deletes = ui.button(YES_DELETE, "", place, true, ButtonKind::Danger);
    let place = ui.from_right(&mut right, row.y, keep);
    let keeps = ui.button(keep, "", place, true, ButtonKind::Plain);
    let color = ui.theme.danger_text;
    let width = right - row.x;
    ui.label(question, Rect { width, ..row }, color);
    (deletes || keeps).then_some(deletes)
}

impl Fields {
    fn of(todo: &Todo) -> Self {
        let record = &todo.record;
        Self {
            status: record.status,
            priority: record.priority,
            tags: record.tags.clone(),
            assignee: record.assigned_to,
        }
    }
}

/// The form of a to-do.
#[derive(Debug)]
struct Edit {
    target: TodoTarget,
    /// What the form started from.
    saved: Fields,
    fields: Fields,
    composer: Composer,
    tags: TagField,
    scroll: Scroll,
    saving: Option<Receiver<Result<TodoId, String>>>,
}

/// What the form needs of the whiteboard.
struct Around<'a> {
    /// The tags of all to-dos.
    known: &'a BTreeSet<&'a str>,
    menu: &'a mut Option<(Selector, Menu)>,
    has_ticket: bool,
}

/// The attachments of a to-do that the printer still has.
fn attachments(place: &Place, todo: &Todo) -> Vec<AttachmentView> {
    let files = todo.record.files.iter();
    files
        .filter_map(|file| file.view(&place.view.printer))
        .collect()
}

impl Edit {
    fn new(place: &Place, parent: Option<TodoId>) -> Self {
        Self::with(
            TodoTarget::New { parent },
            Fields::default(),
            Composer::new(&place.view.path),
        )
    }

    fn of(place: &Place, todo: &Todo) -> Self {
        let record = &todo.record;
        let composer = Composer::edit(
            &place.view.path,
            &record.title,
            &record.description,
            &attachments(place, todo),
        );
        Self::with(TodoTarget::Todo(todo.id()), Fields::of(todo), composer)
    }

    fn with(target: TodoTarget, fields: Fields, composer: Composer) -> Self {
        Self {
            target,
            saved: fields.clone(),
            fields,
            composer,
            tags: TagField::default(),
            scroll: Scroll::default(),
            saving: None,
        }
    }

    fn todo(&self) -> Option<TodoId> {
        match self.target {
            TodoTarget::Todo(id) => Some(id),
            TodoTarget::New { .. } => None,
        }
    }

    fn has_changes(&self) -> bool {
        self.saved != self.fields || self.tags.has_text() || self.composer.has_changes()
    }

    /// Take the changes of other people into the fields that the user did not change.
    fn refresh(&mut self, place: &Place, todo: &Todo) {
        fn take<T: PartialEq + Clone>(saved: &T, field: &mut T, new: &T) {
            if field == saved && field != new {
                field.clone_from(new);
            }
        }
        let new = Fields::of(todo);
        let (saved, fields) = (&self.saved, &mut self.fields);
        take(&saved.status, &mut fields.status, &new.status);
        take(&saved.priority, &mut fields.priority, &new.priority);
        take(&saved.tags, &mut fields.tags, &new.tags);
        take(&saved.assignee, &mut fields.assignee, &new.assignee);
        self.saved = new;
        let record = &todo.record;
        let files = attachments(place, todo);
        self.composer
            .refresh(&record.title, &record.description, &files);
    }

    /// Only the parts that the user changed.
    fn form(&self) -> TodoForm {
        let (saved, fields) = (&self.saved, &self.fields);
        let form = self.composer.todo_form();
        TodoForm {
            fields: TodoFields {
                status: (saved.status != fields.status).then_some(fields.status),
                assigned_to: (saved.assignee != fields.assignee).then_some(fields.assignee),
                priority: (saved.priority != fields.priority).then_some(fields.priority),
                tags: (saved.tags != fields.tags).then(|| fields.tags.clone()),
                ..form.fields
            },
            ..form
        }
    }

    /// Draw the form without its buttons. Returns the box of the agent, and true for a click on the link to
    /// the ticket.
    fn draw(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame,
        mut space: Rect,
        task: Task,
        around: Around,
    ) -> (Rect, bool) {
        let Around {
            known,
            menu,
            has_ticket,
        } = around;
        let place = frame.place;
        let label = match self.target {
            TodoTarget::Todo(id) => format!("To-do #{id}"),
            TodoTarget::New { parent: Some(id) } => format!("New subtask of #{id}"),
            TodoTarget::New { parent: None } => NEW.to_owned(),
        };
        let fields = &mut self.fields;
        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let field = (ui.line + 2 * FIELD_PAD) as f32;
        // The label of the tags is at the left of their field.
        let indent = ((columns(TAGS) + 1) * ui.cell) as f32;
        let tags_height =
            |ui: &Ui, tags: &TagField, width: f32| tags.height(ui, &fields.tags, width - indent);
        // The labels, and all controls except for the text itself.
        let composer = &self.composer;
        let rest = |ui: &Ui, tags: f32, width: f32| {
            let files = composer.chips_height(ui, width);
            3.0 * ui.line as f32 + field + 3.0 * button + tags + 5.0 * gap + files
        };
        let text = |rows: i32| (rows * ui.line + 2 * FIELD_PAD) as f32;
        let (least, high) = (text(LEAST_ROWS), text(DESCRIPTION_ROWS));
        let mut tags_space = tags_height(ui, &self.tags, space.width);
        let scrolls = rest(ui, tags_space, space.width) + least > space.height;
        if scrolls {
            let width = space.width - LIST_BAR_SPACE as f32;
            tags_space = tags_height(ui, &self.tags, width);
            let content = rest(ui, tags_space, width) + high;
            self.scroll.yields = self.composer.takes_wheel() || self.tags.takes_wheel;
            let view = ui.pane(space, content as i32, &mut self.scroll);
            ui.begin_clip(view);
            space = Rect {
                y: view.y - self.scroll.offset as f32,
                height: content,
                ..view
            };
        }
        let top = space.y;
        let row = Rect {
            height: ui.line as f32,
            ..space
        };
        draw_label(ui, &label, &mut space);
        let shows_ticket = has_ticket && draw_link(ui, SHOW_TICKET, row);
        let row = take_row(&mut space, field, gap);
        self.composer
            .draw_title(ui, task.labels.title, row, TITLE_HINT);
        draw_label(ui, STATUS, &mut space);
        let row = take_row(&mut space, button, gap);
        let statuses = TodoStatus::ALL.map(|status| (status, status.label()));
        if let Some(status) = draw_choices(ui, STATUS, &statuses, fields.status, row) {
            fields.status = status;
        }
        let width = (space.width * PRIORITY_PERCENT / 100.0).trunc();
        let x = space.x + width + gap;
        let mut right = Rect {
            x,
            width: space.right() - x,
            ..space
        };
        draw_label(ui, ASSIGNED_TO, &mut right);
        draw_label(ui, PRIORITY, &mut space);
        let row = take_row(&mut space, button, gap);
        let priorities = TodoPriority::ALL.map(|priority| (priority, priority.label()));
        let left = Rect {
            width: width + CHOICE_SPACE,
            ..row
        };
        if let Some(priority) = draw_choices(ui, PRIORITY, &priorities, fields.priority, left) {
            fields.priority = priority;
        }
        let assignee_box = Rect {
            height: button,
            ..right
        };
        let name = fields.assignee.and_then(|agent| agent_name(place, agent));
        let name = name.unwrap_or(NOBODY);
        let is_open = matches!(menu, Some((Selector::Assignee, _)));
        if ui.select_box(ASSIGNED_TO, name, assignee_box, is_open, true) {
            *menu = Some((Selector::Assignee, Menu::default()));
        }
        let tags_top = (space.y - top) as i32;
        let mut row = take_row(&mut space, tags_space, gap);
        let label = Rect {
            height: field,
            ..row
        };
        let color = ui.theme.muted;
        ui.label(TAGS, label, color);
        row.x += indent;
        row.width -= indent;
        match self.tags.update(ui, TAGS, known, &mut fields.tags, row) {
            Ok(false) => {}
            Ok(true) => frame.message.clear(),
            Err(error) => frame.message.error(error.to_string()),
        }
        self.composer
            .draw_text(ui, space, task, CHIP_ROWS, &mut |problem| {
                frame.message.error(problem);
            });
        if ui.accept && ui.input.pressed(Key::KEY_TAB) {
            self.focus_next(ui.clock.elapsed, tags_top);
        }
        if scrolls {
            ui.end_clip();
        }
        (assignee_box, shows_ticket)
    }

    /// Tab goes to the next field, and the form scrolls to it.
    fn focus_next(&mut self, elapsed: f64, tags_top: i32) {
        let (title, text) = self.composer.editors();
        let mut fields = vec![(title, 0), (&mut self.tags.editor, tags_top)];
        fields.extend(text.map(|text| (text, i32::MAX)));
        let focused = fields.iter().position(|(field, _)| field.focused);
        let next = focused.map_or(0, |at| (at + 1) % fields.len());
        for (field, _) in &mut fields {
            field.focused = false;
        }
        fields[next].0.focus(elapsed);
        self.scroll.offset = fields[next].1;
    }
}

/// The to-dos of the list.
#[derive(Clone, Debug, Default)]
struct Filter {
    hides_completed: bool,
    /// One of these is enough. Empty: all to-dos.
    tags: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selector {
    Filter,
    Assignee,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Details,
    History,
}

/// What the whiteboard shows. It comes back when the user goes back to the window.
#[derive(Debug, Default)]
pub struct View {
    todo: Option<TodoId>,
    list: ListState,
    filter: Filter,
    /// It stays for the next to-do of the list.
    page: Page,
    chips: Chips,
    document: Document,
    history: Scroll,
    gallery: Gallery,
}

impl View {
    pub fn todo(&self) -> Option<TodoId> {
        self.todo
    }

    fn select(&mut self, todo: Option<TodoId>) {
        if self.todo != todo {
            self.todo = todo;
            self.chips = Chips::default();
            self.document = Document::default();
            self.history = Scroll::default();
        }
    }
}

/// The state of the whiteboard. It stays when the window closes, so that no text gets lost.
#[derive(Debug, Default)]
pub struct Board {
    view: View,
    /// It covers the to-do.
    edit: Option<Edit>,
    confirms_delete: bool,
    menu: Option<(Selector, Menu)>,
}

pub const fn mark(status: TodoStatus) -> &'static str {
    match status {
        TodoStatus::Pending => "[ ]",
        TodoStatus::InProgress => "[~]",
        TodoStatus::Completed => "[x]",
        TodoStatus::Blocked => "[!]",
        TodoStatus::Cancelled => "[-]",
    }
}

pub const fn is_finished(status: TodoStatus) -> bool {
    matches!(status, TodoStatus::Completed | TodoStatus::Cancelled)
}

pub fn status_color(ui: &Ui, status: TodoStatus) -> Color {
    let theme = &ui.theme;
    match status {
        TodoStatus::Pending => theme.text,
        TodoStatus::InProgress => theme.heading,
        TodoStatus::Completed => theme.led,
        TodoStatus::Blocked => theme.danger_border,
        TodoStatus::Cancelled => theme.muted,
    }
}

/// The tags of all to-dos. A tag can come several times.
fn known_tags(tree: &TodoTree) -> impl Iterator<Item = &str> {
    let tags = tree.iter().flat_map(|todo| &todo.record.tags);
    tags.map(String::as_str)
}

fn tasks_below(tree: &TodoTree, root: &Todo) -> usize {
    let rest = tree.walk().skip_while(|todo| todo.id() != root.id());
    rest.skip(1)
        .take_while(|todo| todo.depth > root.depth)
        .count()
}

fn delete_question(tree: &TodoTree, todo: &Todo) -> String {
    let id = todo.id();
    match tasks_below(tree, todo) {
        0 => format!("Delete #{id}?"),
        1 => format!("Delete #{id} and 1 subtask?"),
        below => format!("Delete #{id} and {below} subtasks?"),
    }
}

/// The question if work that is not approved goes away too.
fn work_question(tree: &TodoTree, todo: &Todo) -> Option<String> {
    let open = tree.subtree(todo.id());
    let open = open.filter(|todo| todo.open_work().is_some());
    let names: Vec<_> = open.map(|todo| format!("#{}", todo.id())).collect();
    if names.is_empty() {
        return None;
    }
    let question = delete_question(tree, todo);
    let names = names.join(", ");
    Some(format!("{question} The work of {names} is not approved."))
}

/// Take a row from the top of a space.
pub fn take_row(space: &mut Rect, height: f32, gap: f32) -> Rect {
    let row = Rect { height, ..*space };
    space.y += height + gap;
    space.height -= height + gap;
    row
}

pub fn draw_label(ui: &mut Ui, text: &str, space: &mut Rect) {
    let row = take_row(space, ui.line as f32, 0.0);
    let color = ui.theme.muted;
    ui.label(text, row, color);
}

/// A text at the right end of a row that works like a button. Returns true for a click.
fn draw_link(ui: &mut Ui, text: &str, row: Rect) -> bool {
    let width = (columns(text) * ui.cell) as f32;
    let area = Rect {
        x: row.right() - width,
        width,
        ..row
    };
    let color = if ui.hovers(area) {
        ui.theme.text
    } else {
        ui.theme.heading
    };
    ui.label(text, area, color);
    ui.is_clicked(text, "", area)
}

impl Board {
    /// Escape answers an open question about a deletion with No, or closes a list first. Returns false if there
    /// is none.
    pub fn keep(&mut self) -> bool {
        let asked = std::mem::take(&mut self.confirms_delete);
        let had_menu = self.menu.take().is_some();
        let edit = self.edit.as_mut();
        let had_list = edit.is_some_and(|edit| edit.tags.close_list() || edit.composer.escape());
        asked || had_menu || had_list
    }

    /// Show a to-do. Returns false if the form has changes that are not saved.
    pub fn open(&mut self, todo: TodoId) -> bool {
        let is_free = self.can_show(todo);
        if is_free {
            self.show(Some(todo));
            self.view.page = Page::Details;
            // The filter can hide it.
            self.view.filter = Filter::default();
        }
        is_free
    }

    /// The form of the same to-do stays open.
    fn show(&mut self, todo: Option<TodoId>) {
        self.edit
            .take_if(|edit| todo.is_none() || edit.todo() != todo);
        self.view.select(todo);
        self.confirms_delete = false;
    }

    /// The to-do of the form or of the view. `None` for a new to-do.
    pub fn todo(&self) -> Option<TodoId> {
        self.edit.as_ref().map_or(self.view.todo, Edit::todo)
    }

    fn has_changes(&self) -> bool {
        self.edit.as_ref().is_some_and(Edit::has_changes)
    }

    /// Changes that are not saved keep the form at its to-do.
    pub fn can_show(&self, todo: TodoId) -> bool {
        self.todo() == Some(todo) || !self.has_changes()
    }

    /// Another thread still reads a file for the window.
    pub fn is_loading(&self) -> bool {
        match &self.edit {
            Some(edit) => edit.composer.is_loading(),
            None => self.view.todo.is_some() && self.view.gallery.is_loading(),
        }
    }

    /// Another window opens. An open question is then answered with no. The form stays here.
    pub fn leave(&mut self) -> View {
        self.keep();
        let next = View {
            todo: self.view.todo,
            list: self.view.list,
            filter: self.view.filter.clone(),
            ..View::default()
        };
        std::mem::replace(&mut self.view, next)
    }

    /// The user goes back. A to-do that is gone is not an error here. Returns false if the form has newer
    /// changes of another to-do. They must not get lost.
    pub fn restore(&mut self, old: View, todos: &TodoTree) -> bool {
        let is_free = !self.has_changes() || self.todo() == old.todo;
        let todo = if is_free { old.todo } else { self.view.todo };
        self.view = old;
        self.view.select(todo);
        if is_free {
            self.show(todo.filter(|todo| todos.get(*todo).is_some()));
        }
        is_free
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            sim,
            header,
            body,
            message,
            go,
        } = frame;
        self.finish_save(message);
        // A save can be newer than the view of this frame.
        let floor = place.floor.view();
        let place = &Place {
            view: &floor,
            ..*place
        };
        let tree = &floor.todos;
        self.drop_missing(tree, message);
        self.take_drop(ui, place, message);
        let gap = GAP as f32;
        let add = Rect {
            width: ui.button_width(NEW) as f32,
            ..header
        };
        if ui.button(NEW, "", add, true, ButtonKind::Primary) {
            if self.has_changes() {
                message.error(UNSAVED);
            } else {
                self.edit = Some(Edit::new(place, None));
                self.confirms_delete = false;
                message.clear();
            }
        }
        let accept = ui.accept;
        let menu_was_open = self.menu.is_some();
        ui.accept &= !menu_was_open;
        let filter = if self.view.filter.hides_completed {
            SHOW_COMPLETED
        } else {
            HIDE_COMPLETED
        };
        let known: BTreeSet<&str> = known_tags(tree).collect();
        let held = self.edit.as_mut().map(|edit| {
            let tags = edit.tags.hold(ui, &known, &edit.fields.tags);
            (tags, edit.composer.hold(ui))
        });
        let toggle = Rect {
            x: add.right() + gap,
            width: ui.button_width(filter) as f32,
            ..header
        };
        if ui.button(filter, "", toggle, true, ButtonKind::Plain) {
            let mut filter = self.view.filter.clone();
            filter.hides_completed = !filter.hides_completed;
            self.set_filter(tree, filter, message);
        }
        let x = toggle.right() + gap;
        let width = ((FILTER_COLUMNS + 3) * ui.cell) as f32;
        let filter_box = Rect {
            x,
            width: width.min(header.right() - gap - x),
            ..header
        };
        self.draw_filter(ui, filter_box);

        let most = body.width - 2.0 * gap - (FORM_COLUMNS * ui.cell) as f32;
        let list = Rect {
            width: (body.width * LIST_PERCENT / 100.0).min(most).trunc(),
            ..body
        };
        let x = list.right() + 2.0 * gap;
        let pane = Rect::new(x, body.y, body.right() - x, body.height);
        let mut frame = Frame {
            place,
            sim,
            header,
            body: list,
            message,
            go,
        };
        self.draw_list(ui, tree, &mut frame);
        // A click in the list can change the to-dos.
        let floor = place.floor.view();
        let place = &Place {
            view: &floor,
            ..*place
        };
        frame.place = place;
        frame.body = pane;
        let mut answer = None;
        let mut assignee_box = None;
        if self.edit.is_some() {
            (assignee_box, answer) = self.draw_edit(ui, &known, &mut frame);
        } else {
            self.draw_view(ui, &mut frame);
        }
        if let Some((tags, text)) = held
            && let Some(edit) = &mut self.edit
        {
            if edit
                .tags
                .release(ui, &known, &mut edit.fields.tags, pane, tags)
            {
                frame.message.clear();
            }
            edit.composer.release(ui, pane, text);
        }
        match answer {
            None => {}
            Some(Answer::Submit) => self.save(&mut frame),
            Some(Answer::Cancel) => {
                self.edit = None;
                frame.message.clear();
            }
        }
        if menu_was_open {
            ui.accept = accept;
            let screen = Rect {
                y: header.y,
                height: body.bottom() - header.y,
                ..body
            };
            match (self.menu.map(|(selector, _)| selector), assignee_box) {
                (Some(Selector::Filter), _) => {
                    self.update_filter(ui, tree, filter_box, screen, frame.message);
                }
                (Some(Selector::Assignee), Some(area)) => {
                    self.update_assignee(ui, place, area, screen);
                }
                // The form went away.
                _ => self.menu = None,
            }
        }
    }

    fn finish_save(&mut self, message: &mut Message) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        let Some(saving) = &edit.saving else {
            return;
        };
        let result = match saving.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(NOT_SAVED.to_owned()),
        };
        edit.saving = None;
        match result {
            Ok(todo) => {
                self.edit = None;
                self.show(Some(todo));
                message.clear();
            }
            Err(error) => message.error(error),
        }
    }

    /// Someone can delete the to-do that is open.
    fn drop_missing(&mut self, tree: &TodoTree, message: &mut Message) {
        let is_gone = |todo: &TodoId| tree.get(*todo).is_none();
        if self.todo().as_ref().is_some_and(is_gone) {
            self.show(None);
            message.error(DELETED);
        } else if self.view.todo.as_ref().is_some_and(is_gone) {
            self.view.select(None);
        }
    }

    /// Files that the user drops go to the open form, to the open to-do, or to a new one.
    fn take_drop(&mut self, ui: &mut Ui, place: &Place, message: &mut Message) {
        if !ui.accept {
            return;
        }
        let files: Vec<PathBuf> = ui.input.take_files();
        if files.is_empty() {
            return;
        }
        self.confirms_delete = false;
        let todo = self.view.todo.and_then(|todo| place.view.todos.get(todo));
        let edit = self.edit.get_or_insert_with(|| match todo {
            Some(todo) => Edit::of(place, todo),
            None => Edit::new(place, None),
        });
        if edit.saving.is_some() {
            message.error(STILL_SAVING);
        } else {
            // The text gets the links and the focus.
            edit.tags.editor.focused = false;
            edit.composer.drop_files(files, ui.clock.elapsed);
        }
    }

    /// Changes that are not saved must not get lost behind the filter.
    fn set_filter(&mut self, tree: &TodoTree, filter: Filter, message: &mut Message) {
        let rows = rows(tree, &filter);
        let is_hidden = |todo: &TodoId| rows.iter().all(|row| row.todo.id() != *todo);
        if self.todo().as_ref().is_some_and(is_hidden) {
            if self.has_changes() {
                message.error(UNSAVED);
                return;
            }
            self.show(None);
        } else if self.view.todo.as_ref().is_some_and(is_hidden) {
            // The form of a new to-do covers it.
            self.view.select(None);
        }
        self.view.filter = filter;
        self.view.list.scroll = 0;
        message.clear();
    }

    fn draw_filter(&mut self, ui: &mut Ui, area: Rect) {
        let tags: Vec<&str> = self.view.filter.tags.iter().map(String::as_str).collect();
        let value = if tags.is_empty() {
            ALL_TAGS.to_owned()
        } else {
            tags.join(", ")
        };
        let is_open = matches!(self.menu, Some((Selector::Filter, _)));
        if ui.select_box(FILTER, &value, area, is_open, true) {
            self.menu = Some((Selector::Filter, Menu::default()));
        }
    }

    fn update_filter(
        &mut self,
        ui: &mut Ui,
        tree: &TodoTree,
        area: Rect,
        screen: Rect,
        message: &mut Message,
    ) {
        let Some((_, menu)) = &mut self.menu else {
            return;
        };
        // A chosen tag can be gone from all to-dos.
        let chosen = self.view.filter.tags.iter().map(String::as_str);
        let tags: BTreeSet<&str> = known_tags(tree).chain(chosen).collect();
        let names: Vec<_> = tags
            .iter()
            .map(|&tag| (tag, self.view.filter.tags.contains(tag)))
            .collect();
        let answer = menu.update_many(ui, ALL_TAGS, &names, area, screen);
        if let Some(picked) = answer.picked {
            let mut filter = self.view.filter.clone();
            match picked.checked_sub(1).map(|index| names[index].0) {
                None => filter.tags.clear(),
                Some(tag) if filter.tags.remove(tag) => {}
                Some(tag) => {
                    filter.tags.insert(tag.to_owned());
                }
            }
            self.set_filter(tree, filter, message);
        }
        if answer.closes {
            self.menu = None;
        }
    }

    fn update_assignee(&mut self, ui: &mut Ui, place: &Place, area: Rect, screen: Rect) {
        let Some((_, menu)) = &mut self.menu else {
            return;
        };
        let agents = agents_by_desk(place);
        let names = agents.iter().map(|agent| agent.name.as_str());
        let names: Vec<_> = std::iter::once(NOBODY).chain(names).collect();
        let answer = menu.update(ui, &names, area, screen);
        if let Some(picked) = answer.picked {
            let agent = picked.checked_sub(1).map(|index| agents[index].id);
            if let Some(edit) = &mut self.edit {
                edit.fields.assignee = agent;
            }
        }
        if answer.closes {
            self.menu = None;
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, tree: &TodoTree, frame: &mut Frame) {
        let cell = ui.cell as f32;
        let rows = rows(tree, &self.view.filter);
        let selected = self.todo();
        let selected = rows.iter().position(|row| Some(row.todo.id()) == selected);
        self.view.list.selected = selected;
        let keys = self.edit.is_none();
        let list = ui.list(frame.body, rows.len(), false, keys, &mut self.view.list);
        if rows.is_empty() {
            let text = if tree.is_empty() {
                EMPTY
            } else if self.view.filter.tags.is_empty() {
                ALL_HIDDEN
            } else {
                NO_MATCH
            };
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(text, row, color);
        }
        let mut next = self.view.list.selected;
        let mut toggled = None;
        for (i, shown) in rows.iter().enumerate().take(list.end).skip(list.first) {
            let Row { todo, fits } = *shown;
            let row = list.row(i);
            let record = &todo.record;
            let is_selected = Some(i) == selected;
            ui.list_row(row, is_selected);
            let indent = 1 + INDENT_COLUMNS * todo.depth as i32;
            let box_area = Rect {
                x: row.x + cell * indent as f32,
                width: cell * MARK_COLUMNS as f32,
                ..row
            };
            let color = status_color(ui, record.status);
            ui.label(mark(record.status), box_area, color);
            let x = box_area.right();
            // The columns have their places from the right end.
            let mut right = row.right();
            let mut column = |columns: i32| {
                right -= cell * (columns + 1) as f32;
                Rect {
                    x: right,
                    width: cell * columns as f32,
                    ..row
                }
            };
            let rest = row.width as i32 / ui.cell - (NAME_COLUMNS + 1) - (PRIORITY_COLUMNS + 1);
            let has_tags = rest - (TAGS_COLUMNS + 1) >= TITLE_COLUMNS;
            let name = column(if has_tags {
                NAME_COLUMNS
            } else {
                SHORT_NAME_COLUMNS
            });
            let tags = has_tags.then(|| column(TAGS_COLUMNS));
            let priority = column(PRIORITY_COLUMNS - 1);
            let title = Rect {
                x,
                width: priority.x - cell - x,
                ..row
            };
            draw_priority(ui, record.priority, priority, fits);
            if let Some(area) = tags {
                tags::draw_tags(ui, &record.tags, &self.view.filter.tags, area, fits);
            }
            if let Some(agent) = record.assigned_to {
                let color = ui.theme.muted;
                ui.label(
                    agent_name(frame.place, agent).unwrap_or(NOBODY),
                    name,
                    color,
                );
            }
            let theme = &ui.theme;
            let color = if is_selected {
                theme.accent_text
            } else if is_finished(record.status) || !fits {
                theme.muted
            } else {
                theme.text
            };
            ui.label(&format!("#{} {}", todo.id(), record.title), title, color);
            let rest = Rect {
                width: row.right() - title.x,
                ..title
            };
            if ui.is_clicked(MARK, &record.title, box_area) {
                toggled = Some(todo);
            } else if ui.is_clicked(ROW, &record.title, rest) {
                next = Some(i);
            }
        }
        if let Some(todo) = next
            .filter(|_| next != selected)
            .map(|next| rows[next].todo)
        {
            if self.has_changes() {
                frame.message.error(UNSAVED);
            } else {
                self.show(Some(todo.id()));
                frame.message.clear();
            }
        }
        if let Some(todo) = toggled {
            let status = if is_finished(todo.record.status) {
                TodoStatus::Pending
            } else {
                TodoStatus::Completed
            };
            let fields = TodoFields {
                status: Some(status),
                ..TodoFields::default()
            };
            let id = todo.id();
            let change = TodoChange::Update { id, fields };
            frame.message.execute(frame.place, Command::Todo(change));
        }
    }

    /// Returns the box of the agent and the answer of the form.
    fn draw_edit(
        &mut self,
        ui: &mut Ui,
        known: &BTreeSet<&str>,
        frame: &mut Frame,
    ) -> (Option<Rect>, Option<Answer>) {
        let Some(edit) = &mut self.edit else {
            return (None, None);
        };
        let place = frame.place;
        let tree = &place.view.todos;
        let todo = edit.todo().and_then(|todo| tree.get(todo));
        let is_busy = edit.saving.is_some();
        if let Some(todo) = todo.filter(|_| !is_busy) {
            edit.refresh(place, todo);
        }
        // The agent of a new to-do can be gone.
        let assignee = &mut edit.fields.assignee;
        *assignee = assignee.filter(|agent| place.view.agent(*agent).is_some());

        let voice = Voice::new(place.settings, Field::Todo(edit.target));
        edit.composer
            .listen(ui, voice, &mut |problem| frame.message.error(problem));
        let mut space = frame.body;
        if edit.composer.pick(ui, space, &place.view.printer) {
            return (None, None);
        }
        let is_new = todo.is_none();
        let accept = ui.accept;
        ui.accept &= !is_busy;
        let button = ui.button_height() as f32;
        let buttons = Rect {
            y: space.bottom() - button,
            height: button,
            ..space
        };
        space.height -= button + GAP as f32;
        let task = Task {
            labels: &Labels::TODO,
            submit: if is_new { ADD } else { SAVE },
            can_submit: true,
            is_busy,
            printer: &place.view.printer,
            voice,
        };
        let ticket = todo.and_then(|todo| ticket_of(&place.view.tickets, tree, todo));
        let around = Around {
            known,
            menu: &mut self.menu,
            has_ticket: ticket.is_some(),
        };
        let (assignee_box, shows_ticket) = edit.draw(ui, frame, space, task, around);
        if shows_ticket {
            // The form keeps its changes.
            *frame.go = ticket.map(Go::Ticket);
        }
        let task = Task {
            can_submit: edit.has_changes() || voice.is_recording(ui),
            ..task
        };
        let answer = edit.composer.draw_buttons(ui, buttons, task);
        ui.accept = accept;
        (Some(assignee_box), answer)
    }

    fn save(&mut self, frame: &mut Frame) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        // A tag that the user did not finish.
        if let Err(error) = edit.tags.finish(&mut edit.fields.tags) {
            frame.message.error(error.to_string());
            return;
        }
        frame.message.clear();
        edit.saving = Some(frame.place.floor.save_todo(edit.target, edit.form()));
    }

    /// The open to-do with its text.
    fn draw_view(&mut self, ui: &mut Ui, frame: &mut Frame) {
        let place = frame.place;
        let tree = &place.view.todos;
        let mut space = frame.body;
        let Some(todo) = self.view.todo.and_then(|todo| tree.get(todo)) else {
            draw_label(ui, NOT_SELECTED, &mut space);
            return;
        };
        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let buttons = Rect {
            y: space.bottom() - button,
            height: button,
            ..space
        };
        space.height -= button + gap;
        if self.confirms_delete
            && let Some(question) = work_question(tree, todo)
        {
            let width = space.width as i32;
            let height = ui.text_height(&question, width, None);
            space.height -= height as f32 + gap;
            let at = (space.x as i32, (space.bottom() + gap) as i32);
            let color = ui.theme.danger_text;
            ui.paragraph(&question, at, width, None, color);
        }
        let row = Rect {
            height: ui.line as f32,
            ..space
        };
        draw_label(ui, &format!("To-do #{}", todo.id()), &mut space);
        if let Some(ticket) = ticket_of(&place.view.tickets, tree, todo)
            && draw_link(ui, SHOW_TICKET, row)
        {
            *frame.go = Some(Go::Ticket(ticket));
        }
        let title = &todo.record.title;
        let width = space.width as i32;
        let height = ui.text_height(title, width, Some(TITLE_ROWS));
        let row = take_row(&mut space, height as f32, gap);
        let color = ui.theme.heading;
        ui.paragraph(
            title,
            (row.x as i32, row.y as i32),
            width,
            Some(TITLE_ROWS),
            color,
        );
        let row = take_row(&mut space, button, gap);
        self.draw_pages(ui, row);
        if self.view.page == Page::History {
            let history = &todo.record.history;
            timeline::draw(ui, place.view, history, space, &mut self.view.history);
        } else {
            self.draw_details(ui, todo, space, frame);
        }
        self.draw_buttons(ui, tree, todo, buttons, frame);
    }

    fn draw_pages(&mut self, ui: &mut Ui, row: Rect) {
        let gap = GAP as f32;
        let width = ((row.width - gap) / 2.0).trunc();
        let pages = [(Page::Details, DETAILS), (Page::History, HISTORY)];
        let mut x = row.x;
        for (page, label) in pages {
            let kind = if self.view.page == page {
                ButtonKind::Primary
            } else {
                ButtonKind::Plain
            };
            if ui.button(label, "", Rect { x, width, ..row }, true, kind) {
                self.view.page = page;
            }
            x += width + gap;
        }
    }

    /// The files, the facts and the text.
    fn draw_details(&mut self, ui: &mut Ui, todo: &Todo, mut space: Rect, frame: &mut Frame) {
        let place = frame.place;
        let attachments = attachments(place, todo);
        let paths = attachments.iter().map(|file| file.path.as_path());
        self.view.gallery.show(paths, ui.clock.elapsed);
        let files: Vec<File> = attachments
            .iter()
            .map(|file| File {
                name: &file.name,
                path: Some(&file.path),
                preview: self.view.gallery.get(&file.path),
            })
            .collect();
        let chip = match self
            .view
            .chips
            .update(ui, &mut space, &files, ChipChange::Nothing)
        {
            Some(ChipAction::Select(index)) => Some(index),
            Some(ChipAction::Remove(_) | ChipAction::Attach) | None => None,
        };
        let mut head = |ui: &mut Ui, space: Rect| draw_head(ui, place, todo, space);
        let head_height = head_height(ui, todo, space.width as i32);
        let is_low = space.height < (head_height + TEXT_ROWS * ui.line) as f32;
        let mut paper = Paper {
            name: TEXT,
            id: TextId::Todo(todo.id()),
            text: &todo.record.description,
            files: &files,
            head: None,
            library: Some(Library {
                floor: place.view,
                agent: todo.record.created_by,
            }),
        };
        if is_low {
            let height = self::head_height(ui, todo, ui.scroll_width(space));
            paper.head = Some((height, &mut head));
        } else {
            let area = take_row(&mut space, head_height as f32, 0.0);
            head(ui, area);
        }
        let clicked = self.view.document.draw(ui, space, paper);
        if let Some(index) = chip.or(clicked) {
            *frame.go = Some(Go::File(attachments[index].file));
        }
    }

    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        tree: &TodoTree,
        todo: &Todo,
        row: Rect,
        frame: &mut Frame,
    ) {
        let place = frame.place;
        let id = todo.id();
        if self.confirms_delete {
            // The question is above the buttons if it names the work.
            let question = match work_question(tree, todo) {
                Some(_) => String::new(),
                None => delete_question(tree, todo),
            };
            let answer = ask_delete(ui, row, &question, KEEP);
            if answer == Some(false) {
                self.confirms_delete = false;
            }
            let change = TodoChange::Delete {
                id,
                recursive: true,
            };
            if answer == Some(true)
                && frame
                    .message
                    .execute(place, Command::Todo(change))
                    .is_some()
            {
                self.show(None);
            }
            return;
        }
        let mut right = row.right();
        let mut button = |ui: &mut Ui, label: &str, is_free: bool| {
            let area = ui.from_right(&mut right, row.y, label);
            ui.button(label, "", area, is_free, ButtonKind::Plain)
        };
        if button(ui, EDIT, true) {
            self.edit = Some(Edit::of(place, todo));
            frame.message.clear();
        }
        if button(ui, ADD_SUBTASK, true) {
            self.edit = Some(Edit::new(place, Some(id)));
            frame.message.clear();
        }
        let agent = work::worker(place.view, todo);
        if button(ui, SHOW_WORK, agent.is_some())
            && let Some(agent) = agent
        {
            *frame.go = Some(Go::Work(agent, id));
        }
        let place = Rect {
            width: ui.button_width(DELETE) as f32,
            ..row
        };
        if ui.button(DELETE, "", place, true, ButtonKind::Danger) {
            self.confirms_delete = true;
        }
    }
}

/// The space for the labels of the facts.
fn fact_indent(ui: &Ui) -> i32 {
    (columns(ASSIGNED_TO) + 1) * ui.cell
}

/// The complete title, if the rows above the pages cut it.
fn long_title<'a>(ui: &Ui, todo: &'a Todo, width: i32) -> Option<&'a str> {
    let title = todo.record.title.as_str();
    (ui.row_count(title, width) > TITLE_ROWS as i32).then_some(title)
}

/// The height of a long title, the facts and the tags of a to-do, with the space below them.
fn head_height(ui: &Ui, todo: &Todo, width: i32) -> i32 {
    let record = &todo.record;
    let title = long_title(ui, todo, width);
    let title = title.map_or(0, |title| ui.text_height(title, width, None) + GAP);
    let tags = tags::all_height(ui, &record.tags, width - fact_indent(ui));
    title + FACT_ROWS * ui.line + tags + GAP
}

fn draw_head(ui: &mut Ui, place: &Place, todo: &Todo, mut space: Rect) {
    let record = &todo.record;
    let width = space.width as i32;
    if let Some(title) = long_title(ui, todo, width) {
        let height = ui.text_height(title, width, None) as f32;
        let row = take_row(&mut space, height, GAP as f32);
        let color = ui.theme.heading;
        ui.paragraph(title, (row.x as i32, row.y as i32), width, None, color);
    }

    let indent = fact_indent(ui) as f32;
    let mut fact = |ui: &mut Ui, label: &str| {
        let mut row = take_row(&mut space, ui.line as f32, 0.0);
        let color = ui.theme.muted;
        ui.label(label, row, color);
        row.x += indent;
        row.width -= indent;
        row
    };
    let row = fact(ui, STATUS);
    let color = status_color(ui, record.status);
    let status = format!("{} {}", mark(record.status), record.status.label());
    ui.label(&status, row, color);
    let row = fact(ui, PRIORITY);
    draw_priority(ui, record.priority, row, true);
    let row = fact(ui, ASSIGNED_TO);
    let agent = record
        .assigned_to
        .and_then(|agent| agent_name(place, agent));
    let color = ui.theme.text;
    ui.label(agent.unwrap_or(NOBODY), row, color);
    if !record.tags.is_empty() {
        let row = fact(ui, TAGS);
        tags::draw_all(ui, &record.tags, row);
    }
}

/// Choices in one row. Longer labels get wider boxes. Returns the choice of a click.
fn draw_choices<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    choices: &[(T, &str)],
    chosen: T,
    row: Rect,
) -> Option<T> {
    let text = |label: &str| (columns(label) * ui.cell) as f32;
    let widths: Vec<f32> = choices.iter().map(|(_, label)| text(label)).collect();
    let spare = (row.width - widths.iter().sum::<f32>()) / widths.len() as f32;
    let mut x = row.x;
    let mut picked = None;
    for ((choice, label), width) in choices.iter().zip(widths) {
        let width = width + spare;
        let area = Rect::new(x.trunc(), row.y, width.trunc() - CHOICE_SPACE, row.height);
        x += width;
        if ui.choice(name, label, area, *choice == chosen) {
            picked = Some(*choice);
        }
    }
    picked
}

fn draw_priority(ui: &mut Ui, priority: TodoPriority, row: Rect, fits: bool) {
    let theme = &ui.theme;
    let look = match priority {
        TodoPriority::Urgent if fits => Pill {
            border: theme.err_border,
            fill: theme.err,
            text: theme.err_text,
        },
        TodoPriority::High if fits => Pill {
            border: theme.run_border,
            fill: theme.run,
            text: theme.run_text,
        },
        TodoPriority::Normal if fits => {
            let color = theme.text;
            return ui.label(priority.id(), row, color);
        }
        _ => {
            let color = theme.muted;
            return ui.label(priority.id(), row, color);
        }
    };
    ui.pill(priority.id(), row.x, row, columns(priority.id()) + 2, look);
}

/// A row of the list.
struct Row<'a> {
    todo: &'a Todo,
    /// It has a chosen tag. If not, it is only here for a subtask that has one.
    fits: bool,
}

/// The rows in tree order. The to-dos with the same parent are in the order of their priority.
fn rows<'a>(tree: &'a TodoTree, filter: &Filter) -> Vec<Row<'a>> {
    fn add<'a>(
        rows: &mut Vec<Row<'a>>,
        tree: &'a TodoTree,
        mut siblings: Vec<&'a Todo>,
        filter: &Filter,
    ) {
        siblings.retain(|todo| !filter.hides_completed || !is_finished(todo.record.status));
        siblings.sort_by_key(|todo| (todo.record.priority, todo.id()));
        for todo in siblings {
            let tags = &todo.record.tags;
            let fits = filter.tags.is_empty() || tags.iter().any(|tag| filter.tags.contains(tag));
            let at = rows.len();
            rows.push(Row { todo, fits });
            add(rows, tree, tree.children(todo).collect(), filter);
            if !fits && rows.len() == at + 1 {
                rows.pop();
            }
        }
    }
    let mut rows = Vec::new();
    add(&mut rows, tree, tree.roots().collect(), filter);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(tree: &mut TodoTree, parent: Option<u32>, priority: TodoPriority, tags: &[&str]) {
        let fields = TodoFields {
            title: Some("Task".into()),
            priority: Some(priority),
            tags: Some(tags.iter().map(|tag| (*tag).to_owned()).collect()),
            ..TodoFields::default()
        };
        let parent = parent.and_then(TodoId::new);
        let change = TodoChange::Create {
            fields,
            parent,
            created_by: None,
        };
        tree.apply(change).unwrap();
    }

    fn shown(tree: &TodoTree, tags: &[&str], hides_completed: bool) -> Vec<(u32, bool)> {
        let filter = Filter {
            hides_completed,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        };
        let rows = rows(tree, &filter);
        rows.iter()
            .map(|row| (row.todo.id().get(), row.fits))
            .collect()
    }

    #[test]
    fn the_rows_follow_the_priority_and_the_tags() {
        use TodoPriority::{High, Low, Normal, Urgent};
        let mut tree = TodoTree::default();
        todo(&mut tree, None, Normal, &["ui"]);
        todo(&mut tree, Some(1), Low, &["bug"]);
        todo(&mut tree, Some(1), Urgent, &[]);
        todo(&mut tree, None, High, &["docs"]);
        todo(&mut tree, None, Normal, &["bug", "ui"]);
        todo(&mut tree, Some(2), Normal, &["docs"]);
        let all = [4, 1, 3, 2, 6, 5].map(|id| (id, true));
        assert_eq!(shown(&tree, &[], false), all);
        // A parent without the tag stays for its subtask.
        let docs = [(4, true), (1, false), (2, false), (6, true)];
        assert_eq!(shown(&tree, &["docs"], false), docs);
        // One of the tags is enough.
        let some = [(1, false), (2, true), (5, true)];
        assert_eq!(shown(&tree, &["bug"], false), some);
        let some = [(1, true), (2, true), (5, true)];
        assert_eq!(shown(&tree, &["bug", "ui"], false), some);
        assert_eq!(shown(&tree, &["other"], false), []);

        // The subtasks of a completed to-do are hidden too.
        let fields = TodoFields {
            status: Some(TodoStatus::Completed),
            ..TodoFields::default()
        };
        let id = TodoId::new(2).unwrap();
        tree.apply(TodoChange::Update { id, fields }).unwrap();
        assert_eq!(shown(&tree, &["docs"], true), [(4, true)]);
    }

    #[test]
    fn completed_and_cancelled_todos_are_hidden_with_their_subtasks() {
        use TodoStatus::{Blocked, Cancelled, Completed, InProgress, Pending};
        let mut tree = TodoTree::default();
        for parent in [None, Some(1), None, Some(3), None, None, None] {
            todo(&mut tree, parent, TodoPriority::Normal, &[]);
        }
        let states = [
            (1, Completed),
            (3, Cancelled),
            (5, Blocked),
            (6, InProgress),
        ];
        for (id, status) in states {
            let fields = TodoFields {
                status: Some(status),
                ..TodoFields::default()
            };
            let id = TodoId::new(id).unwrap();
            tree.apply(TodoChange::Update { id, fields }).unwrap();
        }
        // The subtasks are open, and only their parents are finished.
        for id in [2, 4] {
            let todo = tree.get(TodoId::new(id).unwrap()).unwrap();
            assert_eq!(todo.record.status, Pending);
        }
        let all = [1, 2, 3, 4, 5, 6, 7].map(|id| (id, true));
        assert_eq!(shown(&tree, &[], false), all);
        assert_eq!(shown(&tree, &[], true), [5, 6, 7].map(|id| (id, true)));
    }
}
