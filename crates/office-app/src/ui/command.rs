//! The form for a saved command of the server rack.

use std::sync::mpsc::Receiver;

use office_core::ids::CommandId;
use office_core::job::{MAX_TIMEOUT_SECONDS, duration_text};
use office_core::rack::{CommandForm, JobLoad, JobProfile, SavedCommand, command_line};
use office_core::todo::TodoPriority;

use super::canvas::Rect;
use super::computer::Place;
use super::controls::ButtonKind;
use super::editor::Editor;
use super::load::poll;
use super::menu;
use super::prop::Message;
use super::{GAP, Ui};
use crate::input::Key;

pub const NEW: &str = "New command";
const EDIT: &str = "Edit command";
const NAME: &str = "Name";
const DESCRIPTION: &str = "Description";
const COMMAND: &str = "Command";
const FOLDER: &str = "Folder";
const LOAD: &str = "Load";
const GPU: &str = "GPU";
const PRIORITY: &str = "Priority";
const TIMEOUT: &str = "Timeout";
const SAVE: &str = "Save";
const CANCEL: &str = "Cancel";
const ASK_DELETE: &str = "Delete...";
const NO_TIMEOUT: &str = "No timeout";
/// The folder of the project.
const HERE: &str = ".";

const LOADS: [JobLoad; 4] = [
    JobLoad::Light,
    JobLoad::Medium,
    JobLoad::Heavy,
    JobLoad::Exclusive,
];
/// From the lowest to the highest.
const PRIORITIES: [TodoPriority; 4] = [
    TodoPriority::Low,
    TodoPriority::Normal,
    TodoPriority::High,
    TodoPriority::Urgent,
];
const TIMEOUTS: [Option<u32>; 5] = [
    Some(600),
    Some(1800),
    Some(3600),
    Some(MAX_TIMEOUT_SECONDS),
    None,
];
/// The widths of the first three boxes of the last row.
const WIDE: [i32; 3] = [84, 45, 76];
const NARROW: [i32; 3] = [76, 33, 60];
/// With less width, the choices are close together in a high window too.
const TIGHT: i32 = 320;

pub const fn load_label(load: JobLoad) -> &'static str {
    match load {
        JobLoad::Light => "Light",
        JobLoad::Medium => "Medium",
        JobLoad::Heavy => "Heavy",
        JobLoad::Exclusive => "Exclusive",
    }
}

pub fn timeout_label(seconds: Option<u32>) -> String {
    let Some(seconds) = seconds else {
        return NO_TIMEOUT.to_owned();
    };
    match (seconds / 60, seconds % 60) {
        (minutes, 0) if minutes >= 60 && minutes % 60 == 0 => format!("{}h", minutes / 60),
        (minutes, 0) if minutes > 0 => format!("{minutes}m"),
        _ => duration_text(u64::from(seconds) * 1000),
    }
}

/// A window with less height than this has a tight layout.
pub fn is_low(ui: &Ui, area: Rect) -> bool {
    const ROWS: i32 = 14;
    area.height < (ROWS * ui.line) as f32
}

/// A window with less width than this shows one thing at a time.
pub fn is_narrow(ui: &Ui, area: Rect, columns: i32) -> bool {
    area.width < (columns * ui.cell) as f32
}

/// A length of the design, at the size of the text.
pub fn scaled(ui: &Ui, length: i32) -> f32 {
    (length as f32 * ui.scale).round()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Load,
    Priority,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Cancel,
    AskDelete,
    Saved(CommandId),
}

#[derive(Debug)]
pub struct Form {
    /// `None` adds a command.
    pub command: Option<CommandId>,
    values: CommandForm,
    /// The values at the start.
    start: CommandForm,
    name: Editor,
    description: Editor,
    line: Editor,
    folder: Editor,
    menu: Option<Menu>,
    menu_list: menu::Menu,
    waits: Option<Receiver<Result<CommandId, String>>>,
    /// The first frame can still have the click that opened the form.
    is_new: bool,
}

impl Form {
    pub fn add() -> Self {
        let values = CommandForm {
            name: String::new(),
            description: String::new(),
            line: String::new(),
            cwd: HERE.to_owned(),
            profile: JobProfile::default(),
            timeout_seconds: TIMEOUTS[1],
            singleton: true,
        };
        Self::new(None, values)
    }

    pub fn edit(command: &SavedCommand) -> Self {
        let values = CommandForm {
            name: command.name.clone(),
            description: command.description.clone(),
            line: command_line(&command.command),
            cwd: command.cwd.clone().unwrap_or_else(|| HERE.to_owned()),
            profile: command.profile(),
            timeout_seconds: command.timeout(),
            singleton: command.singleton,
        };
        Self::new(Some(command.id), values)
    }

    fn new(command: Option<CommandId>, values: CommandForm) -> Self {
        Self {
            command,
            start: values.clone(),
            values,
            name: Editor::default(),
            description: Editor::default(),
            line: Editor::default(),
            folder: Editor::default(),
            menu: None,
            menu_list: menu::Menu::default(),
            waits: None,
            is_new: true,
        }
    }

    pub fn is_changed(&self) -> bool {
        self.values != self.start
    }

    /// An open list takes Escape.
    pub fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    fn can_save(&self) -> bool {
        let values = &self.values;
        let texts = [&values.name, &values.description, &values.line];
        self.waits.is_none() && !texts.iter().any(|text| text.trim().is_empty())
    }

    fn focus_next(&mut self, elapsed: f64) {
        let mut fields = [
            &mut self.name,
            &mut self.description,
            &mut self.line,
            &mut self.folder,
        ];
        let focused = fields.iter().position(|field| field.focused);
        for field in &mut fields {
            field.focused = false;
        }
        let next = focused.map_or(0, |at| (at + 1) % fields.len());
        fields[next].focus(elapsed);
    }

    /// `header` is the row above the area, at the same place from left to right. In a narrow window it has
    /// the buttons, and two boxes are in one row.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        (header, area): (Rect, Rect),
        narrow: bool,
        is_active: bool,
        message: &mut Message,
    ) -> Option<Act> {
        match poll(&mut self.waits) {
            Some(Ok(command)) => {
                message.clear();
                return Some(Act::Saved(command));
            }
            Some(Err(problem)) => message.error(problem),
            None => {}
        }
        let accept = ui.accept;
        // An open list gets the input alone.
        ui.accept = accept && self.menu.is_none();
        let low = is_low(ui, area);
        let line = ui.line as f32;
        let title = if self.command.is_some() { EDIT } else { NEW };
        let button = ui.button_height() as f32;
        let act = self.draw_buttons(ui, place, (title, header, area), narrow, is_active);

        let bottom = area.bottom() - if narrow { 0.0 } else { button };
        let step = ui.border as f32 / 2.0;
        let (label, one, gap) = if low {
            (line - 5.0 * step, line + 2.0 * step, 2.0 * step)
        } else {
            (line, line + 8.0 * step, 4.0 * step)
        };
        let about = if low { one } else { 2.0 * line + 6.0 * step };
        let top = match (narrow, low) {
            // The buttons are above the first label.
            (true, true) => area.y - 4.0 * step,
            (false, true) => area.y - 10.0 * step,
            (_, false) => area.y,
        };
        let end = match (narrow, low) {
            (true, _) => bottom,
            (false, true) => bottom - 5.0 * step,
            (false, false) => bottom - 7.0 * step,
        };
        let singles = if narrow { 1.0 } else { 2.0 };
        let others = singles * (label + one + gap) + (label + about + gap) + (label + gap);
        let rest = end - top - others - (label + button);
        let mut y = top;
        let mut row = |ui: &mut Ui, name: &str, height: f32| {
            let muted = ui.theme.muted;
            ui.label(name, Rect::new(area.x, y, area.width, label), muted);
            let field = Rect::new(area.x, y + label, area.width, height);
            y += label + height + gap;
            field
        };
        let values = &mut self.values;
        let mut field = row(ui, NAME, one);
        let folder = narrow.then(|| {
            let half = ((field.width - GAP as f32) / 2.0).trunc();
            let x = field.right() - half;
            field.width = half;
            let muted = ui.theme.muted;
            let title = Rect::new(x, field.y - label, half, label);
            ui.label(FOLDER, title, muted);
            Rect { x, ..field }
        });
        ui.line_field(NAME, &mut self.name, &mut values.name, field, "");
        let field = row(ui, DESCRIPTION, about);
        if low {
            let text = &mut values.description;
            ui.line_field(DESCRIPTION, &mut self.description, text, field, "");
        } else {
            let text = &mut values.description;
            ui.wrapped_field(DESCRIPTION, &mut self.description, text, field);
        }
        let field = row(ui, COMMAND, rest);
        ui.wrapped_field(COMMAND, &mut self.line, &mut values.line, field);
        let field = folder.unwrap_or_else(|| row(ui, FOLDER, one));
        ui.line_field(FOLDER, &mut self.folder, &mut values.cwd, field, "");
        if ui.accept && ui.input.pressed(Key::KEY_TAB) {
            self.focus_next(ui.clock.elapsed);
        }
        let open = self.draw_choices(ui, Rect::new(area.x, y, area.width, button), label, low);

        ui.accept = accept;
        if std::mem::take(&mut self.is_new) && self.command.is_none() {
            // That click took the focus away.
            self.name.focus(ui.clock.elapsed);
        }
        if let Some((menu, place)) = open {
            self.draw_menu(ui, menu, place, area);
        }
        act
    }

    /// The title and the buttons.
    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        (title, header, area): (&str, Rect, Rect),
        narrow: bool,
        is_active: bool,
    ) -> Option<Act> {
        let mut act = None;
        let row = if narrow {
            header
        } else {
            let height = ui.button_height() as f32;
            let y = area.bottom() - height;
            Rect { y, height, ..area }
        };
        let mut right = row.right();
        let save = ui.from_right(&mut right, row.y, SAVE);
        let cancel = ui.from_right(&mut right, row.y, CANCEL);
        if ui.button(SAVE, "", save, self.can_save(), ButtonKind::Primary) {
            let form = self.values.clone();
            self.waits = Some(place.floor.save_command(self.command, form));
        }
        if ui.button(CANCEL, "", cancel, true, ButtonKind::Plain) {
            act = Some(Act::Cancel);
        }
        if self.command.is_some() {
            let delete = if narrow {
                ui.from_right(&mut right, row.y, ASK_DELETE)
            } else {
                let width = ui.button_width(ASK_DELETE) as f32;
                Rect { width, ..row }
            };
            let enabled = !is_active && self.waits.is_none();
            if ui.button(ASK_DELETE, "", delete, enabled, ButtonKind::Danger) {
                act = Some(Act::AskDelete);
            }
        }
        let width = if narrow {
            right - header.x
        } else {
            header.width
        };
        let heading = ui.theme.heading;
        ui.label(title, Rect { width, ..header }, heading);
        act
    }

    /// Returns the open list and its box.
    fn draw_choices(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        label: f32,
        low: bool,
    ) -> Option<(Menu, Rect)> {
        // The timeout has the rest of the row.
        let low = low || area.width < scaled(ui, TIGHT);
        let widths = if low { NARROW } else { WIDE };
        let gap = scaled(ui, if low { GAP } else { GAP + 2 });
        let muted = ui.theme.muted;
        let mut x = area.x;
        let mut open = None;
        let profile = self.values.profile;
        let timeout = timeout_label(self.values.timeout_seconds);
        let choices = [
            (LOAD, load_label(profile.load), Some(Menu::Load)),
            (GPU, "", None),
            (PRIORITY, profile.priority.label(), Some(Menu::Priority)),
            (TIMEOUT, &timeout, Some(Menu::Timeout)),
        ];
        for (index, (name, value, menu)) in choices.into_iter().enumerate() {
            let width = widths.get(index).map(|width| scaled(ui, *width));
            let width = width.unwrap_or(area.right() - x);
            ui.label(name, Rect::new(x, area.y, width, label), muted);
            let place = Rect::new(x, area.y + label, width, area.height);
            x += width + gap;
            let Some(menu) = menu else {
                self.draw_gpu(ui, place);
                continue;
            };
            let is_open = self.menu == Some(menu);
            if ui.select_box(name, value, place, is_open, true) {
                self.menu = Some(menu);
                self.menu_list = menu::Menu::default();
            }
            if is_open {
                open = Some((menu, place));
            }
        }
        open
    }

    fn draw_gpu(&mut self, ui: &mut Ui, area: Rect) {
        const COLUMNS: i32 = 3;
        let active = ui.hovers(area);
        ui.sunken(area, active);
        let width = (COLUMNS * ui.cell) as f32;
        let x = (area.x + (area.width - width) / 2.0).trunc();
        let color = ui.theme.text;
        let gpu = &mut self.values.profile.gpu;
        let mark = if *gpu { "[x]" } else { "[ ]" };
        ui.label(mark, Rect { x, width, ..area }, color);
        if ui.is_clicked(GPU, "", area) {
            *gpu = !*gpu;
        }
    }

    fn draw_menu(&mut self, ui: &mut Ui, menu: Menu, place: Rect, screen: Rect) {
        let values = &mut self.values;
        let profile = &mut values.profile;
        // A command that locks the computer must end.
        let has_end = values.timeout_seconds.is_some();
        let timeouts = TIMEOUTS.map(timeout_label);
        let value = timeout_label(values.timeout_seconds);
        let (names, value): (Vec<(&str, bool)>, &str) = match menu {
            Menu::Load => {
                let name = |load| (load_label(load), load != JobLoad::Exclusive || has_end);
                (LOADS.map(name).to_vec(), load_label(profile.load))
            }
            Menu::Priority => {
                let names = PRIORITIES.map(|priority| (priority.label(), true));
                (names.to_vec(), profile.priority.label())
            }
            Menu::Timeout => {
                let is_free = profile.load != JobLoad::Exclusive;
                let names = timeouts.iter().zip(TIMEOUTS);
                let names = names.map(|(name, time)| (name.as_str(), time.is_some() || is_free));
                (names.collect(), &value)
            }
        };
        let answer = self.menu_list.update_some(ui, &names, value, place, screen);
        if let Some(picked) = answer.picked {
            match menu {
                Menu::Load => profile.load = LOADS[picked],
                Menu::Priority => profile.priority = PRIORITIES[picked],
                Menu::Timeout => values.timeout_seconds = TIMEOUTS[picked],
            }
        }
        if answer.closes {
            self.menu = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timeout_has_a_short_name() {
        let names = [Some(45), Some(90), Some(5400), Some(7200)].map(timeout_label);
        assert_eq!(names, ["45.0s", "1m 30s", "90m", "2h"]);
        let names = TIMEOUTS.map(timeout_label);
        assert_eq!(names, ["10m", "30m", "1h", "6h", NO_TIMEOUT]);
    }
}
