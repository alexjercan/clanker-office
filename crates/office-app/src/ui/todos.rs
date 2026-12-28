//! The whiteboard: the to-dos of all agents, and a form for one of them.
use std::collections::BTreeSet;

use office_core::api::{Command, Outcome};
use office_core::ids::{AgentId, TodoId};
use office_core::todo::{Todo, TodoChange, TodoFields, TodoPriority, TodoStatus, TodoTree};

use super::canvas::{Color, Rect};
use super::computer::Place;
use super::controls::{ButtonKind, FIELD_PAD, LIST_BAR_SPACE, ListState, Pill, Scroll};
use super::editor::Editor;
use super::menu::Menu;
use super::microphone::{Field, MIC, Voice};
use super::prop::{Frame, Go, Message, agent_name, agents_by_desk};
use super::tags::{self, TagField};
use super::tickets::ticket_of;
use super::work::{self, SHOW_WORK};
use super::{GAP, Ui, columns};
use crate::input::Key;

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
const DESCRIPTION_ROWS: i32 = 4;
/// The space between two choices.
const CHOICE_SPACE: f32 = 2.0;
const NOBODY: &str = "Nobody";
const EMPTY: &str = "The board is empty.";
const ALL_HIDDEN: &str = "All to-dos are completed or cancelled.";
const NO_MATCH: &str = "No to-do has these tags.";
pub const UNSAVED: &str = "Save or discard your changes first.";
const DELETED: &str = "Someone deleted this to-do.";
const NOT_SELECTED: &str = "Select a to-do, or add a new one.";
const ALL_TAGS: &str = "All tags";
/// The name of the box for a click.
const FILTER: &str = "Filter";
const HIDE_COMPLETED: &str = "Hide completed";
const SHOW_COMPLETED: &str = "Show completed";
const NEW: &str = "New to-do";
const ADD: &str = "Add";
const SAVE: &str = "Save";
const DISCARD: &str = "Discard";
const ADD_SUBTASK: &str = "Add subtask";
pub const DELETE: &str = "Delete...";
const YES_DELETE: &str = "Yes, delete";
pub const KEEP: &str = "Keep";
const SHOW_TICKET: &str = "Show ticket";
const TITLE: &str = "Title";
const STATUS: &str = "Status";
const PRIORITY: &str = "Priority";
const ASSIGNED_TO: &str = "Assigned to";
const TAGS: &str = "Tags";
const DESCRIPTION: &str = "Description";
/// The box of a row. A click finishes the to-do, or opens it again.
const MARK: &str = "Mark";
const ROW: &str = "To-do";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fields {
    title: String,
    description: String,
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
            title: record.title.clone(),
            description: record.description.clone(),
            status: record.status,
            priority: record.priority,
            tags: record.tags.clone(),
            assignee: record.assigned_to,
        }
    }
}

/// What the form shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subject {
    #[default]
    Nothing,
    Todo(TodoId),
    New {
        parent: Option<TodoId>,
    },
}

/// The form of one subject.
#[derive(Clone, Debug, Default)]
struct Form {
    subject: Subject,
    confirms_delete: bool,
    /// The next frame without a click gives the focus to the title.
    focuses_title: bool,
    /// What the form started from.
    saved: Fields,
    fields: Fields,
    title: Editor,
    tags: TagField,
    description: Editor,
    scroll: Scroll,
}

impl Form {
    fn show(subject: Subject) -> Self {
        Self {
            subject,
            focuses_title: matches!(subject, Subject::New { .. }),
            ..Self::default()
        }
    }

    fn has_changes(&self) -> bool {
        self.saved != self.fields || self.tags.has_text()
    }

    fn is_typing(&self) -> bool {
        self.title.focused || self.tags.editor.focused || self.description.focused
    }

    fn selected(&self) -> Option<TodoId> {
        match self.subject {
            Subject::Todo(id) => Some(id),
            Subject::Nothing | Subject::New { .. } => None,
        }
    }

    /// Take the changes of other people into the fields that the user did not change.
    fn refresh(&mut self, todo: &Todo) {
        fn take<T: PartialEq + Clone>(saved: &T, field: &mut T, new: &T) {
            if field == saved && field != new {
                field.clone_from(new);
            }
        }
        let new = Fields::of(todo);
        let (saved, fields) = (&self.saved, &mut self.fields);
        take(&saved.title, &mut fields.title, &new.title);
        take(
            &saved.description,
            &mut fields.description,
            &new.description,
        );
        take(&saved.status, &mut fields.status, &new.status);
        take(&saved.priority, &mut fields.priority, &new.priority);
        take(&saved.tags, &mut fields.tags, &new.tags);
        take(&saved.assignee, &mut fields.assignee, &new.assignee);
        self.saved = new;
    }

    /// Only the fields that the user changed.
    fn changes(&self) -> TodoFields {
        let (saved, fields) = (&self.saved, &self.fields);
        let is_new = matches!(self.subject, Subject::New { .. });
        TodoFields {
            files: None,
            title: (is_new || saved.title != fields.title).then(|| fields.title.clone()),
            description: (saved.description != fields.description)
                .then(|| fields.description.clone()),
            status: (saved.status != fields.status).then_some(fields.status),
            assigned_to: (saved.assignee != fields.assignee).then_some(fields.assignee),
            priority: (saved.priority != fields.priority).then_some(fields.priority),
            tags: (saved.tags != fields.tags).then(|| fields.tags.clone()),
        }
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

/// The state of the whiteboard. It stays when the window closes, so that no text gets lost.
#[derive(Clone, Debug, Default)]
pub struct Board {
    form: Form,
    list: ListState,
    filter: Filter,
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
    /// Answer an open question about a deletion with No, or close a list. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        let asked = std::mem::take(&mut self.form.confirms_delete);
        let had_list = self.form.tags.close_list();
        self.menu.take().is_some() || asked || had_list
    }

    /// Show a to-do. Returns false if the form has changes that are not saved.
    pub fn open(&mut self, todo: TodoId) -> bool {
        let is_free = self.can_show(todo);
        if is_free {
            self.show(Subject::Todo(todo));
            // The filter can hide it.
            self.filter = Filter::default();
        }
        is_free
    }

    fn show(&mut self, subject: Subject) {
        self.form = Form::show(subject);
    }

    pub fn todo(&self) -> Option<TodoId> {
        self.form.selected()
    }

    /// Changes that are not saved keep the form at its to-do.
    pub fn can_show(&self, todo: TodoId) -> bool {
        self.todo() == Some(todo) || !self.form.has_changes()
    }

    /// Another window opens. An open question is then answered with no. Changes that are not saved stay here.
    pub fn leave(&mut self) -> Self {
        self.form.confirms_delete = false;
        self.form.tags.close_list();
        self.menu = None;
        self.clone()
    }

    /// The user goes back. A to-do that is gone is not an error here. Returns false if the form has newer
    /// changes of another subject. They must not get lost.
    pub fn restore(&mut self, old: Self, todos: &TodoTree) -> bool {
        let has_changes = self.form.has_changes();
        let is_free = !has_changes || self.form.subject == old.form.subject;
        // The user can save or discard old changes in the meantime.
        let form = if has_changes || old.form.has_changes() {
            std::mem::take(&mut self.form)
        } else {
            old.form
        };
        *self = Self { form, ..old };
        if self.todo().is_some_and(|todo| todos.get(todo).is_none()) {
            self.show(Subject::Nothing);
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
        let tree = place.view.todos.clone();
        let gap = GAP as f32;
        let add = Rect {
            width: ui.button_width(NEW) as f32,
            ..header
        };
        if ui.button(NEW, "", add, true, ButtonKind::Primary) {
            if self.form.has_changes() {
                message.error(UNSAVED);
            } else {
                self.show(Subject::New { parent: None });
            }
        }
        let accept = ui.accept;
        let menu_was_open = self.menu.is_some();
        ui.accept &= !menu_was_open;
        let filter = if self.filter.hides_completed {
            SHOW_COMPLETED
        } else {
            HIDE_COMPLETED
        };
        let known: BTreeSet<&str> = known_tags(&tree).collect();
        let form = &mut self.form;
        let held = form.tags.hold(ui, &known, &form.fields.tags);
        let toggle = Rect {
            x: add.right() + gap,
            width: ui.button_width(filter) as f32,
            ..header
        };
        if ui.button(filter, "", toggle, true, ButtonKind::Plain) {
            let mut filter = self.filter.clone();
            filter.hides_completed = !filter.hides_completed;
            self.set_filter(&tree, filter, message);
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
        let form = Rect::new(x, body.y, body.right() - x, body.height);
        let mut frame = Frame {
            place,
            sim,
            header,
            body: list,
            message,
            go,
        };
        self.draw_list(ui, &tree, &mut frame);
        // A click in the list can change the to-dos.
        frame.body = form;
        let view = place.floor.view();
        let assignee_box = self.draw_form(ui, &view.todos, &known, &mut frame);
        let Form { tags, fields, .. } = &mut self.form;
        if tags.release(ui, &known, &mut fields.tags, form, held) {
            frame.message.clear();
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
                    self.update_filter(ui, &tree, filter_box, screen, frame.message);
                }
                (Some(Selector::Assignee), Some(area)) => {
                    self.update_assignee(ui, place, area, screen);
                }
                // The form went away.
                _ => self.menu = None,
            }
        }
    }

    /// Changes that are not saved must not get lost behind the filter.
    fn set_filter(&mut self, tree: &TodoTree, filter: Filter, message: &mut Message) {
        let is_listed = |id| rows(tree, &filter).iter().any(|row| row.todo.id() == id);
        if self.form.selected().is_some_and(|id| !is_listed(id)) {
            if self.form.has_changes() {
                message.error(UNSAVED);
                return;
            }
            self.show(Subject::Nothing);
        }
        self.filter = filter;
        self.list.scroll = 0;
        message.clear();
    }

    fn draw_filter(&mut self, ui: &mut Ui, area: Rect) {
        let tags: Vec<&str> = self.filter.tags.iter().map(String::as_str).collect();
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
        let chosen = self.filter.tags.iter().map(String::as_str);
        let tags: BTreeSet<&str> = known_tags(tree).chain(chosen).collect();
        let names: Vec<_> = tags
            .iter()
            .map(|&tag| (tag, self.filter.tags.contains(tag)))
            .collect();
        let answer = menu.update_many(ui, ALL_TAGS, &names, area, screen);
        if let Some(picked) = answer.picked {
            let mut filter = self.filter.clone();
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
            self.form.fields.assignee = agent;
        }
        if answer.closes {
            self.menu = None;
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, tree: &TodoTree, frame: &mut Frame) {
        let cell = ui.cell as f32;
        let rows = rows(tree, &self.filter);
        let selected = self.form.selected();
        let selected = rows.iter().position(|row| Some(row.todo.id()) == selected);
        self.list.selected = selected;
        let keys = !self.form.is_typing();
        let list = ui.list(frame.body, rows.len(), false, keys, &mut self.list);
        if rows.is_empty() {
            let text = if tree.is_empty() {
                EMPTY
            } else if self.filter.tags.is_empty() {
                ALL_HIDDEN
            } else {
                NO_MATCH
            };
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(text, row, color);
        }
        let mut next = self.list.selected;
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
                tags::draw_tags(ui, &record.tags, &self.filter.tags, area, fits);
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
            if self.form.has_changes() {
                frame.message.error(UNSAVED);
            } else {
                self.show(Subject::Todo(todo.id()));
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

    /// Returns the box of the agent if there is a form.
    fn draw_form(
        &mut self,
        ui: &mut Ui,
        tree: &TodoTree,
        known: &BTreeSet<&str>,
        frame: &mut Frame,
    ) -> Option<Rect> {
        let area = frame.body;
        let todo = self.form.selected().and_then(|id| tree.get(id));
        if todo.is_none() && self.form.selected().is_some() {
            self.show(Subject::Nothing);
            frame.message.error(DELETED);
        }
        let label = match self.form.subject {
            Subject::Nothing => {
                let row = Rect {
                    height: ui.line as f32,
                    ..area
                };
                let color = ui.theme.muted;
                ui.label(NOT_SELECTED, row, color);
                return None;
            }
            Subject::Todo(id) => format!("To-do #{id}"),
            Subject::New { parent: Some(id) } => format!("New subtask of #{id}"),
            Subject::New { parent: None } => NEW.to_owned(),
        };
        if let Some(todo) = todo {
            self.form.refresh(todo);
        }
        let voice = Voice::new(frame.place.settings, Field::Todo(self.form.subject));
        let form = &mut self.form;
        let description = &mut form.fields.description;
        if let Some(problem) = voice.poll(ui, &mut form.description, description) {
            frame.message.error(problem);
        }
        let fields = &mut self.form.fields;
        // The agent of a new to-do can be gone.
        let place = frame.place;
        fields.assignee = fields
            .assignee
            .filter(|agent| place.view.agent(*agent).is_some());

        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let field = (ui.line + 2 * FIELD_PAD) as f32;
        let buttons = Rect {
            y: area.bottom() - button,
            height: button,
            ..area
        };
        let mut space = Rect {
            height: area.height - button - gap,
            ..area
        };
        let asks = todo.filter(|_| self.form.confirms_delete);
        if let Some(question) = asks.and_then(|todo| work_question(tree, todo)) {
            let width = space.width as i32;
            let height = ui.text_height(&question, width, None);
            space.height -= height as f32 + gap;
            let at = (space.x as i32, (space.bottom() + gap) as i32);
            let color = ui.theme.danger_text;
            ui.paragraph(&question, at, width, None, color);
        }
        // The labels, and all controls above the description.
        let above = |tags| 4.0 * ui.line as f32 + field + 3.0 * button + tags + 4.0 * gap;
        let least = (DESCRIPTION_ROWS * ui.line + 2 * FIELD_PAD) as f32;
        let mut tags_height = self.form.tags.height(ui, &fields.tags, space.width);
        let scrolls = above(tags_height) + least > space.height;
        if scrolls {
            let width = space.width - LIST_BAR_SPACE as f32;
            tags_height = self.form.tags.height(ui, &fields.tags, width);
            self.form.scroll.yields =
                self.form.description.takes_wheel || self.form.tags.takes_wheel;
            let content = above(tags_height) + least;
            let view = ui.pane(space, content as i32, &mut self.form.scroll);
            ui.begin_clip(view);
            space = Rect {
                y: view.y - self.form.scroll.offset as f32,
                height: content,
                ..view
            };
        }
        let row = Rect {
            height: ui.line as f32,
            ..space
        };
        let top = space.y;
        draw_label(ui, &label, &mut space);
        if let Some(todo) = todo
            && let Some(ticket) = ticket_of(&place.view.tickets, tree, todo)
            && draw_link(ui, SHOW_TICKET, row)
        {
            // The form keeps its changes.
            *frame.go = Some(Go::Ticket(ticket));
        }
        let row = take_row(&mut space, field, gap);
        // Before the field takes the input, so that no typed character is lost. The click that opened the
        // form can still be in this frame, and it removes the focus.
        if !ui.input.clicked() && std::mem::take(&mut self.form.focuses_title) {
            self.form.title = Editor::at_end("", true, ui.clock.elapsed);
        }
        let title = &mut self.form.title;
        ui.line_field(TITLE, title, &mut fields.title, row, "What to do");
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
        let is_open = matches!(self.menu, Some((Selector::Assignee, _)));
        if ui.select_box(
            ASSIGNED_TO,
            name.unwrap_or(NOBODY),
            assignee_box,
            is_open,
            true,
        ) {
            self.menu = Some((Selector::Assignee, Menu::default()));
        }
        let tags_top = (space.y - top) as i32;
        draw_label(ui, TAGS, &mut space);
        let row = take_row(&mut space, tags_height, gap);
        let tags = &mut self.form.tags;
        match tags.update(ui, TAGS, known, &mut fields.tags, row) {
            Ok(false) => {}
            Ok(true) => frame.message.clear(),
            Err(error) => frame.message.error(error.to_string()),
        }
        let row = take_row(&mut space, button, 0.0);
        let color = ui.theme.muted;
        ui.label(DESCRIPTION, row, color);
        let place = ui.from_right(&mut row.right(), row.y, MIC);
        if let Some(message) = voice.button(ui, place) {
            frame.message.error(message);
        }
        ui.text_field(
            DESCRIPTION,
            &mut self.form.description,
            &mut fields.description,
            space,
            "Details for the agent",
        );
        let elapsed = ui.clock.elapsed;
        if ui.accept && ui.input.pressed(Key::KEY_TAB) {
            let form = &mut self.form;
            let mut fields = [
                (&mut form.title, 0),
                (&mut form.tags.editor, tags_top),
                (&mut form.description, i32::MAX),
            ];
            let focused = fields.iter().position(|(field, _)| field.focused);
            let next = focused.map_or(0, |at| (at + 1) % fields.len());
            for (field, _) in &mut fields {
                field.focused = false;
            }
            fields[next].0.focus(elapsed);
            form.scroll.offset = fields[next].1;
        }
        if scrolls {
            ui.end_clip();
        }
        self.draw_buttons(ui, tree, todo, buttons, frame, voice);
        Some(assignee_box)
    }

    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        tree: &TodoTree,
        todo: Option<&Todo>,
        row: Rect,
        frame: &mut Frame,
        voice: Voice,
    ) {
        let mut right = row.right();
        if let Some(todo) = todo.filter(|_| self.form.confirms_delete) {
            let id = todo.id();
            // The question is above the buttons if it names the work.
            let question = match work_question(tree, todo) {
                Some(_) => String::new(),
                None => delete_question(tree, todo),
            };
            let answer = ask_delete(ui, row, &question, KEEP);
            if answer == Some(false) {
                self.form.confirms_delete = false;
            }
            let confirmed = answer == Some(true);
            let change = TodoChange::Delete {
                id,
                recursive: true,
            };
            if confirmed
                && frame
                    .message
                    .execute(frame.place, Command::Todo(change))
                    .is_some()
            {
                self.show(Subject::Nothing);
            }
            return;
        }
        let new_parent = match self.form.subject {
            Subject::New { parent } => Some(parent),
            Subject::Nothing | Subject::Todo(_) => None,
        };
        let (submit, ready) = match new_parent {
            Some(_) => (ADD, !self.form.fields.title.trim().is_empty()),
            None => (SAVE, self.form.has_changes()),
        };
        // A recording cannot give a new to-do its title.
        let can_submit = (ready || new_parent.is_none()) && voice.can_submit(ui, ready);
        let place = ui.from_right(&mut right, row.y, submit);
        let clicked = ui.button(submit, "", place, can_submit, ButtonKind::Primary);
        let enter = ui.accept && can_submit && self.form.title.focused && ui.input.enter();
        let submits = voice.submit(ui, clicked || enter) && ready;
        if new_parent.is_some() || self.form.has_changes() {
            let place = ui.from_right(&mut right, row.y, DISCARD);
            if ui.button(DISCARD, "", place, true, ButtonKind::Plain) {
                // The form can stay at the same to-do.
                voice.cancel(ui);
                self.show(match new_parent {
                    Some(Some(parent)) => Subject::Todo(parent),
                    Some(None) => Subject::Nothing,
                    None => self.form.subject,
                });
                frame.message.clear();
                return;
            }
        } else if let Some(todo) = todo {
            let place = ui.from_right(&mut right, row.y, ADD_SUBTASK);
            if ui.button(ADD_SUBTASK, "", place, true, ButtonKind::Plain) {
                let parent = Some(todo.id());
                self.show(Subject::New { parent });
                return;
            }
            let agent = work::worker(frame.place.view, todo);
            let place = ui.from_right(&mut right, row.y, SHOW_WORK);
            if ui.button(SHOW_WORK, "", place, agent.is_some(), ButtonKind::Plain)
                && let Some(agent) = agent
            {
                *frame.go = Some(Go::Work(agent, todo.id()));
                return;
            }
            let place = Rect {
                width: ui.button_width(DELETE) as f32,
                ..row
            };
            if ui.button(DELETE, "", place, true, ButtonKind::Danger) {
                self.form.confirms_delete = true;
            }
        }
        if submits {
            self.save(frame);
        }
    }

    fn save(&mut self, frame: &mut Frame) {
        // A tag that the user did not finish.
        if let Err(error) = self.form.tags.finish(&mut self.form.fields.tags) {
            frame.message.error(error.to_string());
            return;
        }
        let fields = self.form.changes();
        let change = match self.form.subject {
            Subject::Nothing => return,
            Subject::Todo(id) => TodoChange::Update { id, fields },
            Subject::New { parent } => TodoChange::Create {
                fields,
                parent,
                created_by: None,
            },
        };
        match frame.message.execute(frame.place, Command::Todo(change)) {
            Some(Outcome::Todo(Some(id))) => self.show(Subject::Todo(id)),
            Some(_) => self.show(self.form.subject),
            None => {}
        }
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
