//! The whiteboard: the to-dos of all agents, and a form for one of them.
use office_core::api::{Command, Outcome};
use office_core::ids::{AgentId, TodoId};
use office_core::todo::{Todo, TodoChange, TodoFields, TodoStatus, TodoTree};

use super::canvas::{Color, Rect};
use super::controls::{ButtonKind, FIELD_PAD, ListState, Scroll};
use super::editor::Editor;
use super::prop::{Frame, Go, Message, agent_name, agents_by_desk};
use super::tickets::ticket_of;
use super::work::{self, SHOW_WORK};
use super::{GAP, Ui, columns};
use crate::input::Key;

const LIST_PERCENT: f32 = 48.0;
const MARK_COLUMNS: i32 = 4;
const INDENT_COLUMNS: i32 = 2;
const NAME_COLUMNS: i32 = 12;
/// The choices of the form in one row.
const NAMES_IN_ROW: usize = 3;
/// The form scrolls if the description has no space for these rows.
const DESCRIPTION_ROWS: i32 = 4;
/// The space between two choices.
const CHOICE_SPACE: f32 = 2.0;
const NOBODY: &str = "Nobody";
const EMPTY: &str = "The board is empty.";
const ALL_HIDDEN: &str = "All to-dos are completed.";
pub const UNSAVED: &str = "Save or discard your changes first.";
const DELETED: &str = "Someone deleted this to-do.";
const NOT_SELECTED: &str = "Select a to-do, or add a new one.";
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
const ASSIGNEE: &str = "Assignee";
const DESCRIPTION: &str = "Description";
/// The box of a row. A click finishes the to-do, or opens it again.
const MARK: &str = "Mark";
const ROW: &str = "To-do";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fields {
    title: String,
    description: String,
    status: TodoStatus,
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
            assignee: record.assigned_to,
        }
    }
}

/// What the form shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Subject {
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
        self.saved != self.fields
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
        take(&saved.assignee, &mut fields.assignee, &new.assignee);
        self.saved = new;
    }

    /// Only the fields that the user changed.
    fn changes(&self) -> TodoFields {
        let (saved, fields) = (&self.saved, &self.fields);
        let is_new = matches!(self.subject, Subject::New { .. });
        TodoFields {
            title: (is_new || saved.title != fields.title).then(|| fields.title.clone()),
            description: (saved.description != fields.description)
                .then(|| fields.description.clone()),
            status: (saved.status != fields.status).then_some(fields.status),
            assigned_to: (saved.assignee != fields.assignee).then_some(fields.assignee),
            ..TodoFields::default()
        }
    }
}

/// The state of the whiteboard. It stays when the window closes, so that no text gets lost.
#[derive(Clone, Debug, Default)]
pub struct Board {
    form: Form,
    list: ListState,
    hides_completed: bool,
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
    /// Answer an open question about a deletion with No. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        std::mem::take(&mut self.form.confirms_delete)
    }

    /// Show a to-do. Returns false if the form has changes that are not saved.
    pub fn open(&mut self, todo: TodoId) -> bool {
        let is_free = self.can_show(todo);
        if is_free {
            self.show(Subject::Todo(todo));
            // A completed to-do can be hidden.
            self.hides_completed = false;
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
        let filter = if self.hides_completed {
            SHOW_COMPLETED
        } else {
            HIDE_COMPLETED
        };
        let toggle = Rect {
            x: add.right() + gap,
            width: ui.button_width(filter) as f32,
            ..header
        };
        if ui.button(filter, "", toggle, true, ButtonKind::Plain) {
            self.toggle_filter(&tree, message);
        }
        let x = toggle.right() + 2.0 * gap;
        let progress = tree.progress();
        let done = format!("{} of {} done", progress.completed, progress.total);
        let area = Rect::new(x, header.y, header.right() - x, header.height);
        let color = ui.theme.heading;
        ui.label(&done, area, color);

        let list = Rect {
            width: (body.width * LIST_PERCENT / 100.0).trunc(),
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
        self.draw_form(ui, &view.todos, &mut frame);
    }

    fn toggle_filter(&mut self, tree: &TodoTree, message: &mut Message) {
        let hides = !self.hides_completed;
        let is_listed = |id| tree.walk_shown(hides).any(|todo| todo.id() == id);
        let loses_selection = self.form.selected().is_some_and(|id| !is_listed(id));
        if hides && loses_selection {
            if self.form.has_changes() {
                message.error(UNSAVED);
                return;
            }
            self.show(Subject::Nothing);
        }
        self.hides_completed = hides;
        self.list.scroll = 0;
        message.clear();
    }

    fn draw_list(&mut self, ui: &mut Ui, tree: &TodoTree, frame: &mut Frame) {
        let cell = ui.cell as f32;
        let todos: Vec<&Todo> = tree.walk_shown(self.hides_completed).collect();
        let selected = self.form.selected();
        let selected = todos.iter().position(|todo| Some(todo.id()) == selected);
        self.list.selected = selected;
        let keys = !self.form.title.focused && !self.form.description.focused;
        let list = ui.list(frame.body, todos.len(), false, keys, &mut self.list);
        if todos.is_empty() {
            let text = if tree.is_empty() { EMPTY } else { ALL_HIDDEN };
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(text, row, color);
        }
        let mut next = self.list.selected;
        let mut toggled = None;
        for (i, todo) in todos.iter().enumerate().take(list.end).skip(list.first) {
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
            let mut title = Rect {
                x,
                width: row.right() - x - cell,
                ..row
            };
            if let Some(agent) = record.assigned_to {
                title.width -= cell * (NAME_COLUMNS + 1) as f32;
                let name = Rect {
                    x: title.right() + cell,
                    width: cell * NAME_COLUMNS as f32,
                    ..row
                };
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
            } else if is_finished(record.status) {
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
                toggled = Some(*todo);
            } else if ui.is_clicked(ROW, &record.title, rest) {
                next = Some(i);
            }
        }
        if let Some(todo) = next.filter(|_| next != selected).map(|next| todos[next]) {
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

    fn draw_form(&mut self, ui: &mut Ui, tree: &TodoTree, frame: &mut Frame) {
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
                return;
            }
            Subject::Todo(id) => format!("To-do #{id}"),
            Subject::New { parent: Some(id) } => format!("New subtask of #{id}"),
            Subject::New { parent: None } => NEW.to_owned(),
        };
        if let Some(todo) = todo {
            self.form.refresh(todo);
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
        let names = agents_by_desk(place);
        let names = std::iter::once((None, NOBODY)).chain(
            names
                .iter()
                .map(|agent| (Some(agent.id), agent.name.as_str())),
        );
        let names: Vec<_> = names.collect();
        // The labels, and all controls above the description.
        let choices = names.len().div_ceil(NAMES_IN_ROW) as f32 * button;
        let above = 4.0 * ui.line as f32 + field + button + choices + 3.0 * gap;
        let least = (DESCRIPTION_ROWS * ui.line + 2 * FIELD_PAD) as f32;
        let scrolls = above + least > space.height;
        if scrolls {
            self.form.scroll.yields = self.form.description.takes_wheel;
            let content = above + least;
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
        draw_statuses(ui, &mut fields.status, row);
        draw_label(ui, "Assigned to", &mut space);
        draw_assignees(ui, &mut fields.assignee, &names, &mut space);
        draw_label(ui, DESCRIPTION, &mut space);
        ui.text_field(
            DESCRIPTION,
            &mut self.form.description,
            &mut fields.description,
            space,
            "Details for the agent",
        );
        let elapsed = ui.clock.elapsed;
        if ui.accept && ui.input.pressed(Key::KEY_TAB) {
            let Form {
                title, description, ..
            } = &mut self.form;
            let (from, to) = if title.focused {
                (title, description)
            } else {
                (description, title)
            };
            from.focused = false;
            to.focus(elapsed);
            let to_end = self.form.description.focused;
            self.form.scroll.offset = if to_end { i32::MAX } else { 0 };
        }
        if scrolls {
            ui.end_clip();
        }
        self.draw_buttons(ui, tree, todo, buttons, frame);
    }

    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        tree: &TodoTree,
        todo: Option<&Todo>,
        row: Rect,
        frame: &mut Frame,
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
        let place = ui.from_right(&mut right, row.y, submit);
        let submitted = ui.button(submit, "", place, ready, ButtonKind::Primary);
        let enter = ui.accept && ready && self.form.title.focused && ui.input.enter();
        if new_parent.is_some() || self.form.has_changes() {
            let place = ui.from_right(&mut right, row.y, DISCARD);
            if ui.button(DISCARD, "", place, true, ButtonKind::Plain) {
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
        if submitted || enter {
            self.save(frame);
        }
    }

    fn save(&mut self, frame: &mut Frame) {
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

fn draw_statuses(ui: &mut Ui, chosen: &mut TodoStatus, row: Rect) {
    // Longer labels get wider boxes.
    let text = |status: TodoStatus| (columns(status.label()) * ui.cell) as f32;
    let widths = TodoStatus::ALL.map(text);
    let spare = (row.width - widths.iter().sum::<f32>()) / widths.len() as f32;
    let mut x = row.x;
    for (status, width) in TodoStatus::ALL.into_iter().zip(widths) {
        let width = width + spare;
        let area = Rect::new(x.trunc(), row.y, width.trunc() - CHOICE_SPACE, row.height);
        x += width;
        if ui.choice(STATUS, status.label(), area, *chosen == status) {
            *chosen = status;
        }
    }
}

/// Take the rows from the top of the space.
fn draw_assignees(
    ui: &mut Ui,
    chosen: &mut Option<AgentId>,
    names: &[(Option<AgentId>, &str)],
    space: &mut Rect,
) {
    let height = ui.button_height() as f32;
    let rows = names.len().div_ceil(NAMES_IN_ROW);
    let area = take_row(space, rows as f32 * height, GAP as f32);
    let width = area.width / NAMES_IN_ROW as f32;
    for (i, (agent, name)) in names.iter().enumerate() {
        let (column, row) = (i % NAMES_IN_ROW, i / NAMES_IN_ROW);
        let place = Rect::new(
            area.x + (column as f32 * width).trunc(),
            area.y + row as f32 * height,
            width.trunc() - CHOICE_SPACE,
            height - CHOICE_SPACE,
        );
        if ui.choice(ASSIGNEE, name, place, chosen == agent) {
            *chosen = *agent;
        }
    }
}
