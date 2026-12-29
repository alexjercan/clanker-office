//! The window of a machine: its state, the last calls, its tools and its secret variables.

use office_core::api::{Command, MachineChange};
use office_core::ids::MachineId;
use office_core::machine::{MachineCall, MachineStatus, MachineTool, MachineView, SecretValue};

use super::approval::needs_answer;
use super::canvas::{Color, Rect};
use super::clock::TimeFormat;
use super::command::is_narrow;
use super::computer::Place;
use super::controls::{ButtonKind, ListState, Scroll};
use super::editor::Editor;
use super::files::{LIST_PERCENT, OWNER_COLUMNS, TIME_COLUMNS};
use super::history::Ink;
use super::markdown::{self, Rows};
use super::prop::{Frame, Message, agent_name, draw_back};
use super::selection::{Sheet, TextId};
use super::{GAP, Ui, columns};

const DOT: i32 = 6;
/// With less columns, the window shows the list or the details.
const WIDE_COLUMNS: i32 = 76;
/// The most rows for the arguments of a test.
const ARGUMENT_ROWS: i32 = 8;
/// Of a tool, before the arguments get smaller.
const ABOUT_ROWS: i32 = 2;
const FAILURE_ROWS: usize = 3;
const TAB: &str = "Tab";
const REFRESH: &str = "Refresh";
const START_AGAIN: &str = "Start again";
const REVOKE: &str = "Revoke approval";
const TEST: &str = "Run test";
const SAVE: &str = "Save";
const REMOVE: &str = "Remove";
const CALL: &str = "Call";
const TOOL: &str = "Tool";
const SECRET: &str = "Secret";
const DETAILS: &str = "Details";
const ARGUMENTS: &str = "Arguments (a JSON object)";
const ARGUMENTS_HINT: &str = "{}";
const VALUE: &str = "New value";
const YOU: &str = "You";
const GONE: &str = "Employee left";
const NO_CALLS: &str = "No calls yet.";
const NO_TOOLS: &str = "No tools.";
const NO_SECRETS: &str = "This machine has no secret variables.";
const STARTS: &str = "The machine starts.";
const TEST_RUNS: &str = "The test runs. Its call will show here.";
const VALUE_SAVED: &str = "Saved. The machine starts again.";
const VALUE_REMOVED: &str = "Removed. The machine starts again.";
const SECRETS_ABOUT: &str = "Office keeps the value in your state folder, not in the project. Only the \
                             program of this machine gets it. No window shows it again.";
const IS_SET: &str = "is set";
const NOT_SET: &str = "is not set";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Calls,
    Tools,
    Secrets,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Calls, Self::Tools, Self::Secrets];

    const fn label(self) -> &'static str {
        match self {
            Self::Calls => "Calls",
            Self::Tools => "Tools",
            Self::Secrets => "Secrets",
        }
    }
}

/// The rows of the open call for a width.
#[derive(Debug)]
struct Shown {
    call: MachineCall,
    columns: usize,
    rows: Rows,
}

/// The state of the open window.
#[derive(Debug)]
pub struct Inspector {
    machine: MachineId,
    tab: Tab,
    /// In a narrow window, the details have the complete page.
    is_open: bool,
    /// `None` is the newest call.
    call: Option<MachineCall>,
    call_list: ListState,
    shown: Option<Shown>,
    scroll: Scroll,
    /// The last call at the start of a test. The user waits for the next one.
    test_after: Option<Option<MachineCall>>,
    tool_list: ListState,
    arguments: String,
    arguments_field: Editor,
    secret_list: ListState,
    value: SecretValue,
    value_field: Editor,
}

/// The parts of the window for a tab.
struct Window<'a, 'b> {
    place: &'a Place<'b>,
    machine: &'a MachineView,
    message: &'a mut Message,
    left: Rect,
    right: Rect,
    /// A narrow window has only one of them.
    shows_list: bool,
    shows_details: bool,
}

impl Window<'_, '_> {
    fn change(&mut self, change: MachineChange) -> bool {
        let machine = self.machine.id.clone();
        let command = Command::Machine { machine, change };
        self.message.execute(self.place, command).is_some()
    }
}

/// The name of a tool without the name of the machine.
fn short_name<'a>(machine: &MachineView, tool: &'a str) -> &'a str {
    let rest = tool.strip_prefix(machine.id.as_str());
    rest.map_or(tool, |rest| rest.trim_start_matches('_'))
}

/// The machines write JSON with one value in each row. A long text has lost its end.
fn is_json(text: &str) -> bool {
    text == "{}" || text == "[]" || text.starts_with("{\n") || text.starts_with("[\n")
}

/// The text as a block of code. The text can have such a block too.
fn code(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

fn call_text(call: &MachineCall) -> String {
    let title = if call.failed { "Error" } else { "Result" };
    let result = if is_json(&call.result) || call.failed {
        code(&call.result)
    } else {
        call.result.clone()
    };
    let arguments = code(&call.arguments);
    format!("**Arguments**\n\n{arguments}\n\n**{title}**\n\n{result}")
}

fn status_color(ui: &Ui, status: &MachineStatus) -> Color {
    let theme = &ui.theme;
    match status {
        MachineStatus::Ready => theme.led,
        MachineStatus::Starting | MachineStatus::NeedsApproval => theme.heading,
        MachineStatus::Refused | MachineStatus::Failed(_) => theme.danger_border,
    }
}

/// The colors of a row in a list, and of its second text.
fn row_colors(ui: &Ui, is_selected: bool) -> (Color, Color) {
    let theme = &ui.theme;
    if is_selected {
        (theme.accent_text, theme.accent_text)
    } else {
        (theme.text, theme.muted)
    }
}

fn dot(ui: &mut Ui, row: Rect, color: Color) {
    let y = (row.y + (row.height - DOT as f32) / 2.0) as i32;
    ui.fill(Rect::at(row.x as i32 + ui.cell / 2, y, DOT, DOT), color);
}

fn empty(ui: &mut Ui, mut row: Rect, text: &str) {
    row.x += ui.cell as f32;
    let color = ui.theme.muted;
    ui.label(text, row, color);
}

impl Inspector {
    pub fn open(machine: MachineId) -> Self {
        Self {
            machine,
            tab: Tab::default(),
            is_open: false,
            call: None,
            call_list: ListState::default(),
            shown: None,
            scroll: Scroll::default(),
            test_after: None,
            tool_list: ListState::default(),
            arguments: String::new(),
            arguments_field: Editor::default(),
            secret_list: ListState::default(),
            value: SecretValue(String::new()),
            value_field: Editor::secret(),
        }
    }

    /// Escape goes back to the list of a narrow window. Returns false if the window must close.
    pub fn keep(&mut self) -> bool {
        self.is_open && self.go_back()
    }

    /// Show the list again. A value that the user did not save goes away.
    fn go_back(&mut self) -> bool {
        self.clear_value();
        std::mem::take(&mut self.is_open)
    }

    pub fn machine(&self) -> &MachineId {
        &self.machine
    }

    /// Draw the window. Returns false if it must close: the machine is gone, or it needs an approval.
    pub fn update(&mut self, ui: &mut Ui, frame: Frame) -> bool {
        let Frame {
            place,
            header,
            mut body,
            message,
            ..
        } = frame;
        let mut machines = place.view.machines.machines.iter();
        let machine = machines.find(|machine| machine.id == self.machine);
        let Some(machine) = machine.filter(|machine| !needs_answer(machine)) else {
            return false;
        };
        let narrow = is_narrow(ui, body, WIDE_COLUMNS);
        self.is_open &= narrow && self.has_rows(machine);
        if self.is_open {
            self.draw_open(ui, (header, body), place, machine, message);
            return true;
        }
        if narrow {
            // The list has the keys, not the hidden details.
            self.arguments_field.focused = false;
            self.value_field.focused = false;
        }
        let mut right = header.right();
        // A narrow window has a second row for the tabs.
        let tabs = if narrow {
            let row = Rect {
                y: body.y,
                width: body.width,
                ..header
            };
            let used = row.height + GAP as f32;
            body.y += used;
            body.height -= used;
            row
        } else {
            header
        };
        let mut tabs_right = tabs.right();
        let revoke = ui.from_right(&mut tabs_right, tabs.y, REVOKE);
        if !narrow {
            right = tabs_right;
        }
        let has_failed = matches!(machine.status, MachineStatus::Failed(_));
        let start = if has_failed { START_AGAIN } else { REFRESH };
        let refresh = ui.from_right(&mut right, header.y, start);
        let title = if narrow {
            self.draw_tabs(ui, tabs, tabs.x);
            right
        } else {
            let x = right - tabs_width(ui) as f32;
            self.draw_tabs(ui, tabs, x);
            x
        };
        draw_title(
            ui,
            machine,
            Rect {
                width: title - header.x,
                ..header
            },
        );
        if let MachineStatus::Failed(error) = &machine.status {
            let at = (body.x as i32, body.y as i32);
            let width = body.width as i32;
            let color = ui.theme.danger_text;
            ui.paragraph(error, at, width, Some(FAILURE_ROWS), color);
            let used = ui.text_height(error, width, Some(FAILURE_ROWS)) + GAP;
            body.y += used as f32;
            body.height -= used as f32;
        }
        let percent = if narrow { 100.0 } else { LIST_PERCENT };
        let left = Rect {
            width: (body.width * percent / 100.0).trunc(),
            ..body
        };
        let x = left.right() + (2 * GAP) as f32;
        let mut window = Window {
            place,
            machine,
            message,
            left,
            right: Rect::new(x, body.y, body.right() - x, body.height),
            shows_list: true,
            shows_details: !narrow,
        };
        let is_idle = machine.status != MachineStatus::Starting;
        if ui.button(start, "", refresh, is_idle, ButtonKind::Plain)
            && window.change(MachineChange::Refresh)
        {
            window.message.done(STARTS);
        }
        let has_approval = machine.approval.is_some();
        if ui.button(REVOKE, "", revoke, has_approval, ButtonKind::Danger)
            && window.change(MachineChange::Revoke)
        {
            return false;
        }
        self.draw_tab(ui, &mut window);
        true
    }

    /// The tab has something to open.
    fn has_rows(&self, machine: &MachineView) -> bool {
        match self.tab {
            Tab::Calls => !machine.calls.is_empty(),
            Tab::Tools => !machine.tools.is_empty(),
            Tab::Secrets => !machine.secrets.is_empty(),
        }
    }

    /// The details in a narrow window, with a button to the list.
    fn draw_open(
        &mut self,
        ui: &mut Ui,
        (mut header, body): (Rect, Rect),
        place: &Place,
        machine: &MachineView,
        message: &mut Message,
    ) {
        let goes_back = draw_back(ui, self.tab.label(), &mut header);
        draw_title(ui, machine, header);
        let mut window = Window {
            place,
            machine,
            message,
            left: body,
            right: body,
            shows_list: false,
            shows_details: true,
        };
        self.draw_tab(ui, &mut window);
        if goes_back {
            self.go_back();
        }
    }

    fn draw_tab(&mut self, ui: &mut Ui, window: &mut Window) {
        match self.tab {
            Tab::Calls => self.draw_calls(ui, window),
            Tab::Tools => self.draw_tools(ui, window),
            Tab::Secrets => self.draw_secrets(ui, window),
        }
    }

    fn draw_tabs(&mut self, ui: &mut Ui, header: Rect, mut x: f32) {
        for tab in Tab::ALL {
            let width = ui.button_width(tab.label()) as f32;
            let area = Rect { x, width, ..header };
            if ui.choice(TAB, tab.label(), area, tab == self.tab) {
                self.tab = tab;
                // A value that the user did not save goes away.
                self.clear_value();
            }
            x += width + GAP as f32;
        }
    }

    fn clear_value(&mut self) {
        self.value.0.clear();
        self.value_field = Editor::secret();
    }

    fn draw_calls(&mut self, ui: &mut Ui, window: &mut Window) {
        let calls: Vec<&MachineCall> = window.machine.calls.iter().rev().collect();
        if let Some(last) = &self.test_after
            && last.as_ref() != calls.first().copied()
        {
            self.test_after = None;
            window.message.clear();
        }
        let place = |call: &MachineCall| calls.iter().position(|other| *other == call);
        let known = self.call.as_ref().and_then(place);
        if known.is_none() {
            // An old call can leave the list.
            self.call = None;
        }
        self.call_list.selected = known.or((!calls.is_empty()).then_some(0));
        if !window.shows_list {
            self.draw_call(ui, window, calls[known.unwrap_or(0)]);
            return;
        }
        let list = ui.list(window.left, calls.len(), false, true, &mut self.call_list);
        if calls.is_empty() {
            empty(ui, list.row(0), NO_CALLS);
            return;
        }
        let mut selected = self.call_list.selected.unwrap_or(0);
        for (i, call) in calls.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            let is_selected = i == selected;
            ui.list_row(row, is_selected);
            draw_call_row(ui, window, call, row, is_selected);
            if ui.is_clicked(CALL, short_name(window.machine, &call.tool), row) {
                selected = i;
                self.is_open = true;
            }
        }
        if selected != known.unwrap_or(0) {
            self.call = Some(calls[selected].clone());
            self.scroll = Scroll::default();
        }
        if window.shows_details {
            self.draw_call(ui, window, calls[selected]);
        }
    }

    fn draw_call(&mut self, ui: &mut Ui, window: &Window, call: &MachineCall) {
        let area = window.right;
        let (line, gap) = (ui.line as f32, GAP as f32);
        let name = short_name(window.machine, &call.tool);
        let caller = caller(window.place, call);
        let state = if call.failed { "failed" } else { "done" };
        let (heading, muted) = (ui.theme.heading, ui.theme.muted);
        let first = Rect {
            height: line,
            ..area
        };
        ui.label(&format!("{name}, by {caller}"), first, heading);
        let at = ui.clock.text(call.started_at, TimeFormat::Full);
        let facts = format!("{at}, {state} after {} ms", call.duration_ms);
        let second = Rect {
            y: area.y + line,
            ..first
        };
        ui.label(&facts, second, muted);
        let top = second.bottom() + gap;
        let area = Rect::new(area.x, top, area.width, area.bottom() - top);
        let columns = (ui.scroll_width(area) / ui.cell).max(1) as usize;
        let is_same = |shown: &Shown| shown.call == *call && shown.columns == columns;
        if !self.shown.as_ref().is_some_and(is_same) {
            self.shown = Some(Shown {
                call: call.clone(),
                columns,
                rows: markdown::layout(&call_text(call), columns),
            });
        }
        let Some(shown) = &self.shown else { return };
        let theme = &ui.theme;
        let ink = Ink {
            text: theme.text,
            muted: theme.muted,
            strong: theme.heading,
            link: theme.border_active,
            code: theme.screen,
            rule: theme.border,
        };
        let content = shown.rows.count as i32 * ui.line;
        let view = ui.scroll_area(DETAILS, area, content, false, &mut self.scroll);
        let at = (view.x as i32, view.y as i32 - self.scroll.offset);
        let sheet = Sheet {
            id: TextId::Call,
            view,
            at,
            right: view.right() as i32,
        };
        ui.rows(&shown.rows, &ink, &sheet);
        ui.end_scroll();
    }

    fn draw_tools(&mut self, ui: &mut Ui, window: &mut Window) {
        let tools = &window.machine.tools;
        let last = tools.len().checked_sub(1);
        let selected = self.tool_list.selected.unwrap_or(0);
        self.tool_list.selected = last.map(|last| selected.min(last));
        if !window.shows_list {
            self.draw_tool(ui, window, &tools[selected.min(tools.len() - 1)]);
            return;
        }
        let keys = !self.arguments_field.focused;
        let before = self.tool_list.selected;
        let list = ui.list(window.left, tools.len(), false, keys, &mut self.tool_list);
        let Some(mut selected) = self.tool_list.selected else {
            empty(ui, list.row(0), NO_TOOLS);
            return;
        };
        for (i, tool) in tools.iter().enumerate().take(list.end).skip(list.first) {
            let mut row = list.row(i);
            let is_selected = i == selected;
            ui.list_row(row, is_selected);
            let (color, _) = row_colors(ui, is_selected);
            let name = short_name(window.machine, &tool.name);
            let clicked = ui.is_clicked(TOOL, name, row);
            row.x += ui.cell as f32;
            row.width -= 2.0 * ui.cell as f32;
            ui.label(name, row, color);
            if clicked {
                selected = i;
                self.is_open = true;
            }
        }
        self.tool_list.selected = Some(selected);
        if before != Some(selected) {
            // The arguments belong to the other tool.
            self.arguments.clear();
            self.arguments_field = Editor::default();
            window.message.clear();
        }
        if window.shows_details {
            self.draw_tool(ui, window, &tools[selected]);
        }
    }

    fn draw_tool(&mut self, ui: &mut Ui, window: &mut Window, tool: &MachineTool) {
        let area = window.right;
        let (line, gap) = (ui.line as f32, GAP as f32);
        let theme = &ui.theme;
        let (heading, muted, text) = (theme.heading, theme.muted, theme.text);
        let row = Rect {
            height: line,
            ..area
        };
        ui.label(&tool.name, row, heading);
        let button = ui.button_height() as f32;
        let bottom = Rect::new(area.x, area.bottom() - button, area.width, button);
        // The names of the tool and of the field, and the start of the description, stay visible.
        let others = (2 + ABOUT_ROWS) as f32 * line + 3.0 * gap;
        let space = bottom.y - area.y - others;
        let field = ((ARGUMENT_ROWS * ui.line) as f32).min(space).max(line);
        let field = Rect::new(area.x, bottom.y - gap - field, area.width, field);
        let title = Rect {
            y: field.y - line,
            ..row
        };
        let about = Rect::new(
            area.x,
            row.bottom() + gap,
            area.width,
            title.y - gap - row.bottom() - gap,
        );
        let (at, width) = ((about.x as i32, about.y as i32), about.width as i32);
        let content = ui.text_height(&tool.description, ui.scroll_width(about), None);
        if content > about.height as i32 {
            let width = ui.scroll_width(about);
            let view = ui.scroll_area(DETAILS, about, content, false, &mut self.scroll);
            let at = (view.x as i32, view.y as i32 - self.scroll.offset);
            ui.paragraph(&tool.description, at, width, None, text);
            ui.end_scroll();
        } else {
            ui.paragraph(&tool.description, at, width, None, text);
        }
        ui.label(ARGUMENTS, title, muted);
        ui.text_field(
            ARGUMENTS,
            &mut self.arguments_field,
            &mut self.arguments,
            field,
            ARGUMENTS_HINT,
        );
        let mut right = bottom.right();
        let test = ui.from_right(&mut right, bottom.y, TEST);
        let is_ready = window.machine.status == MachineStatus::Ready;
        if ui.button(TEST, "", test, is_ready, ButtonKind::Primary)
            && window.change(MachineChange::Test {
                tool: tool.name.clone(),
                arguments: self.arguments.clone(),
            })
        {
            window.message.done(TEST_RUNS);
            self.test_after = Some(window.machine.calls.last().cloned());
            self.call = None;
            self.scroll = Scroll::default();
            self.tab = Tab::Calls;
            self.is_open = false;
        }
    }

    fn draw_secrets(&mut self, ui: &mut Ui, window: &mut Window) {
        let secrets = &window.machine.secrets;
        let last = secrets.len().checked_sub(1);
        let selected = self.secret_list.selected.unwrap_or(0);
        self.secret_list.selected = last.map(|last| selected.min(last));
        if !window.shows_list {
            self.draw_secret(ui, window, selected.min(secrets.len() - 1));
            return;
        }
        let keys = !self.value_field.focused;
        let before = self.secret_list.selected;
        let state = &mut self.secret_list;
        let list = ui.list(window.left, secrets.len(), false, keys, state);
        let Some(mut selected) = self.secret_list.selected else {
            empty(ui, list.row(0), NO_SECRETS);
            return;
        };
        for (i, secret) in secrets.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            let is_selected = i == selected;
            ui.list_row(row, is_selected);
            let (color, second) = row_colors(ui, is_selected);
            let theme = &ui.theme;
            let mark = if secret.is_set {
                theme.led
            } else {
                theme.danger_border
            };
            dot(ui, row, mark);
            let cell = ui.cell as f32;
            let state = secret_state(secret.is_set);
            let width = columns(state) as f32 * cell;
            let at = Rect {
                x: row.right() - width - cell,
                width,
                ..row
            };
            ui.label(state, at, second);
            let name = Rect {
                x: row.x + 2.0 * cell,
                width: at.x - row.x - 3.0 * cell,
                ..row
            };
            ui.label(&secret.name, name, color);
            if ui.is_clicked(SECRET, &secret.name, row) {
                selected = i;
                self.is_open = true;
            }
        }
        self.secret_list.selected = Some(selected);
        if before != Some(selected) {
            self.clear_value();
            window.message.clear();
        }
        if window.shows_details {
            self.draw_secret(ui, window, selected);
        }
    }

    fn draw_secret(&mut self, ui: &mut Ui, window: &mut Window, index: usize) {
        let secret = &window.machine.secrets[index];
        let area = window.right;
        let (line, gap) = (ui.line as f32, GAP as f32);
        let (heading, muted) = (ui.theme.heading, ui.theme.muted);
        let mut row = Rect {
            height: line,
            ..area
        };
        let title = format!("{} {}", secret.name, secret_state(secret.is_set));
        ui.label(&title, row, heading);
        row.y += line + gap;
        let (at, width) = ((area.x as i32, row.y as i32), area.width as i32);
        ui.paragraph(SECRETS_ABOUT, at, width, None, muted);
        row.y += ui.text_height(SECRETS_ABOUT, width, None) as f32 + gap;
        ui.label(VALUE, row, muted);
        row.y += line;
        row.height = ui.button_height() as f32;
        ui.line_field(VALUE, &mut self.value_field, &mut self.value.0, row, "");
        row.y += row.height + gap;
        let mut right = row.right();
        let save = ui.from_right(&mut right, row.y, SAVE);
        let remove = ui.from_right(&mut right, row.y, REMOVE);
        let has_value = !self.value.0.is_empty();
        let name = &secret.name;
        let enters = ui.accept && self.value_field.focused && has_value && ui.input.enter();
        if ui.button(SAVE, "", save, has_value, ButtonKind::Primary) || enters {
            let change = MachineChange::SetSecret {
                name: name.clone(),
                value: Some(self.value.clone()),
            };
            if window.change(change) {
                self.clear_value();
                window.message.done(VALUE_SAVED);
            }
        }
        if ui.button(REMOVE, "", remove, secret.is_set, ButtonKind::Danger) {
            let change = MachineChange::SetSecret {
                name: name.clone(),
                value: None,
            };
            if window.change(change) {
                window.message.done(VALUE_REMOVED);
            }
        }
    }
}

fn secret_state(is_set: bool) -> &'static str {
    if is_set { IS_SET } else { NOT_SET }
}

fn tabs_width(ui: &Ui) -> i32 {
    let widths = Tab::ALL.iter().map(|tab| ui.button_width(tab.label()));
    widths.map(|width| width + GAP).sum()
}

/// The name of the machine and its state.
fn draw_title(ui: &mut Ui, machine: &MachineView, area: Rect) {
    dot(ui, area, status_color(ui, &machine.status));
    let start = 2.0 * ui.cell as f32;
    let title = Rect {
        x: area.x + start,
        width: area.width - start,
        ..area
    };
    let color = ui.theme.heading;
    let text = format!("{}: {}", machine.name, machine.status.label());
    ui.label(&text, title, color);
}

fn caller<'a>(place: &Place<'a>, call: &MachineCall) -> &'a str {
    match call.agent {
        None => YOU,
        Some(agent) => agent_name(place, agent).unwrap_or(GONE),
    }
}

fn draw_call_row(ui: &mut Ui, window: &Window, call: &MachineCall, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let theme = &ui.theme;
    let mark = if call.failed {
        theme.danger_border
    } else {
        theme.led
    };
    dot(ui, row, mark);
    let (color, second) = row_colors(ui, is_selected);
    let at = Rect {
        x: row.right() - (TIME_COLUMNS + 1) as f32 * cell,
        width: TIME_COLUMNS as f32 * cell,
        ..row
    };
    let owner = Rect {
        x: at.x - (OWNER_COLUMNS + 1) as f32 * cell,
        width: OWNER_COLUMNS as f32 * cell,
        ..row
    };
    let x = row.x + 2.0 * cell;
    let name = Rect {
        x,
        width: owner.x - x - cell,
        ..row
    };
    ui.label(short_name(window.machine, &call.tool), name, color);
    ui.label(caller(window.place, call), owner, second);
    let time = ui.clock.text(call.started_at, TimeFormat::Short);
    ui.label(&time, at, second);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_has_a_longer_fence_than_its_text() {
        assert_eq!(code("a"), "```\na\n```");
        assert_eq!(code("a ```` b"), "`````\na ```` b\n`````");
    }

    #[test]
    fn json_is_code_and_other_text_is_markdown() {
        let call = |result: &str, failed| MachineCall {
            agent: None,
            tool: "tests__echo".into(),
            arguments: "{}".into(),
            result: result.into(),
            failed,
            started_at: 1,
            duration_ms: 2,
        };
        assert!(call_text(&call("# Hi", false)).ends_with("**Result**\n\n# Hi"));
        assert!(call_text(&call("[\n  1\n]", false)).ends_with("```\n[\n  1\n]\n```"));
        assert!(call_text(&call("# No", true)).ends_with("**Error**\n\n```\n# No\n```"));
    }
}
