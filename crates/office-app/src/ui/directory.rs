//! The Building Directory: the known projects, and a browser for another folder. It is the first screen,
//! and the window behind the elevator.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{FloorEntry, FloorWork, FolderContents, OfficeApi};
use office_core::ids::FloorId;

use super::canvas::{Rect, Shade};
use super::controls::{BadgeKind, ButtonKind, LIST_BAR_SPACE, ListState};
use super::editor::Editor;
use super::scroll::{Bar, Drag};
use super::selection::DOUBLE_CLICK;
use super::{PAD, Ui, columns};
use crate::input::Key;

/// The largest size in text cells.
const SCREEN_COLUMNS: i32 = 134;
const SCREEN_ROWS: i32 = 22;
const CARD_PAD: i32 = 5;
const TAG_COLUMNS: i32 = 5;
/// Between the two answers.
const CONFIRM_COLUMNS: i32 = 5;
/// The bar on the chosen card, in borders.
const MARK_WIDTH: i32 = 3;
/// The lamp of a floor that works, in borders.
const LAMP: (i32, i32) = (5, 3);
const LAMP_GLOW: f32 = 0.35;

const CASE_LABEL: &str = "OFFICE BUILDING DIRECTORY";
const TITLE_START: &str = "Building Directory";
const TITLE_SWITCH: &str = "Building Directory - Switch Office";
const RECENT_TITLE: &str = "RECENT OFFICES";
const FOLDER_TITLE: &str = "OPEN ANOTHER FOLDER";
const UP: &str = "Up";
const ENTER: &str = "Enter Office \u{2192}";
const EVICT: &str = "Evict...";
const KEEP: &str = "Keep";
const YES_EVICT: &str = "Yes, evict";
const RECENT: &str = "Recent";
const FOLDER: &str = "Folder";
const PATH: &str = "Path";
const PATH_HINT: &str = "/path/to/project";
const NO_RECENT: &str = "No recent offices yet.";
const NO_FOLDERS: &str = "No subfolders";
const NOT_ABSOLUTE: &str = "The path must start at the root folder.";
const MISSING: &str = "This folder does not exist.";
const NO_ANSWER: &str = "Could not read this folder.";
const QUESTION: &str = "?";

/// What the user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Enter(PathBuf),
    /// Close the floor if it is live, and take it off the list. The window told the user about its work
    /// if `force` is true.
    Evict {
        floor: FloorId,
        force: bool,
    },
    Close,
}

/// The two lists of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Recent,
    Folders,
}

#[derive(Debug)]
pub struct Directory {
    /// The choice. The folder can be gone from the disk: the user can still evict it.
    path: PathBuf,
    /// The path as text in its field.
    text: String,
    editor: Editor,
    /// Another thread reads the folder.
    reading: Option<Receiver<FolderContents>>,
    contents: Option<FolderContents>,
    folders: ListState,
    /// The list that has the keys.
    side: Side,
    recent_scroll: i32,
    reveal_recent: bool,
    recent_drag: Drag,
    /// The project and the time of the last click in the list.
    last_click: Option<(FloorId, f64)>,
    confirms: bool,
    /// The question told the user about work.
    warned: bool,
    notice: Option<&'static str>,
}

/// A root folder has no name.
pub fn folder_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn count(number: u32, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The first part of the question for a floor that works.
fn work_text(work: &FloorWork) -> String {
    let mut parts = Vec::new();
    if work.working_agents > 0 {
        parts.push(count(work.working_agents, "agent works", "agents work"));
    }
    if work.background_jobs > 0 {
        parts.push(count(work.background_jobs, "job runs", "jobs run"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}. ", parts.join(" and "))
    }
}

impl Directory {
    /// At the start, the newest project is the choice.
    pub fn start(office: &dyn OfficeApi, folder: &Path) -> Self {
        let floors = office.floors();
        let path = floors.first().map_or(folder, |entry| &entry.path);
        Self::new(office, path, !floors.is_empty())
    }

    /// The window behind the elevator. The open project is the choice.
    pub fn switch(office: &dyn OfficeApi, active: &Path) -> Self {
        Self::new(office, active, !office.floors().is_empty())
    }

    fn new(office: &dyn OfficeApi, path: &Path, has_recent: bool) -> Self {
        let mut directory = Self {
            path: PathBuf::new(),
            text: String::new(),
            editor: Editor::default(),
            reading: None,
            contents: None,
            folders: ListState::default(),
            side: if has_recent {
                Side::Recent
            } else {
                Side::Folders
            },
            recent_scroll: 0,
            reveal_recent: true,
            recent_drag: Drag::default(),
            last_click: None,
            confirms: false,
            warned: false,
            notice: None,
        };
        directory.go_to(office, path.to_owned());
        directory
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_folder(&mut self, office: &dyn OfficeApi) {
        self.contents = None;
        self.folders = ListState::default();
        self.confirms = false;
        self.notice = None;
        self.reading = self
            .path
            .is_absolute()
            .then(|| office.list_folder(&self.path));
    }

    fn go_to(&mut self, office: &dyn OfficeApi, path: PathBuf) {
        self.text = path.to_string_lossy().into_owned();
        self.editor = Editor::at_end(&self.text, false, 0.0);
        self.path = path;
        self.read_folder(office);
    }

    /// Show the question for a project that has work now.
    pub fn ask_again(&mut self, office: &dyn OfficeApi, path: &Path) {
        self.go_to(office, path.to_owned());
        self.confirms = true;
        self.warned = false;
    }

    fn take_contents(&mut self) {
        let Some(reading) = &self.reading else {
            return;
        };
        self.contents = match reading.try_recv() {
            Ok(contents) => Some(contents),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Some(FolderContents::Failed(NO_ANSWER.into())),
        };
        self.reading = None;
    }

    /// Draw the window. `active` is the open floor. Without it, the window cannot close.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        office: &dyn OfficeApi,
        active: Option<FloorId>,
    ) -> Option<Choice> {
        self.take_contents();
        let mut recent = office.floors();
        recent.sort_unstable_by_key(|entry| entry.floor);
        let theme = ui.theme.clone();
        let accept = ui.accept;
        let (cell, line, b) = (ui.cell, ui.line as f32, ui.border as f32);
        let (button, pad) = (ui.button_height() as f32, PAD as f32);
        let case = ui.case(CASE_LABEL, SCREEN_COLUMNS * cell, SCREEN_ROWS * ui.line);
        let content = case.screen.shrink(pad);
        let title = if active.is_some() {
            TITLE_SWITCH
        } else {
            TITLE_START
        };
        let mut closes = ui.title_row(title, content, active.is_some());

        // The path field takes the keys while it has the focus.
        if accept && ui.input.pressed(Key::KEY_TAB) {
            self.side = match self.side {
                Side::Folders if !recent.is_empty() => Side::Recent,
                _ => Side::Folders,
            };
            self.editor.focused = false;
        }
        let typing = self.editor.focused;
        let has_keys = |side| accept && !typing && self.side == side;
        let (recent_keys, folder_keys) = (has_keys(Side::Recent), has_keys(Side::Folders));
        let is_side = |side| !typing && self.side == side;
        let heading = |side| {
            if is_side(side) {
                theme.heading
            } else {
                theme.muted
            }
        };
        let mut y = content.y + button + b + 2.0 * pad;
        let footer = Rect::new(content.x, content.bottom() - button, content.width, button);
        let bottom = footer.y - 2.0 * pad - b;
        let width = ((content.width as i32 - 2 * PAD) / 2) as f32;
        let pane = content.right() - width;
        let (left_color, right_color) = (heading(Side::Recent), heading(Side::Folders));
        ui.label(
            RECENT_TITLE,
            Rect::new(content.x, y, width, line),
            left_color,
        );
        ui.label(FOLDER_TITLE, Rect::new(pane, y, width, line), right_color);
        y += line + pad / 2.0;

        let area = Rect::new(content.x, y, width, bottom - y);
        let next_recent = self.draw_recent(ui, &recent, area, recent_keys);
        let is_double = self.is_double_click(ui, &recent, next_recent);
        let up_width = ui.button_width(UP) as f32;
        let parent = self.path.parent().map(Path::to_owned);
        let place = Rect::new(pane, y, up_width, button);
        let mut goes_up = ui.button(UP, "", place, parent.is_some(), ButtonKind::Plain);
        let x = pane + up_width + pad;
        let place = Rect::new(x, y, pane + width - x, button);
        let before = self.text.clone();
        ui.line_field(PATH, &mut self.editor, &mut self.text, place, PATH_HINT);
        if self.text != before {
            self.path = PathBuf::from(&self.text);
            self.read_folder(office);
            self.take_contents();
        }
        y += button + pad;
        let area = Rect::new(pane, y, width, bottom - y);
        let next_folder = self.draw_folders(ui, area, folder_keys);
        let color = if self.confirms {
            theme.danger_border
        } else {
            theme.border
        };
        ui.rule(content, bottom + pad, color);

        // During the question, Enter does nothing and Escape keeps the office.
        let asked = self.confirms;
        let escape = accept && ui.input.pressed(Key::KEY_ESCAPE);
        let mut choice = None;
        let mut enters = false;
        let chosen = recent.iter().find(|entry| entry.path == self.path);
        if asked {
            choice = chosen.and_then(|entry| self.draw_question(ui, footer, entry));
        } else {
            enters = self.draw_footer(ui, footer, chosen.is_some());
            enters |= accept && ui.input.enter() && !self.text.is_empty();
        }
        ui.scanlines(case.screen);
        if asked && escape {
            self.confirms = false;
        }
        if let Some(Choice::Evict { floor, .. }) = choice {
            match office
                .floors()
                .into_iter()
                .find(|entry| entry.floor != floor)
            {
                Some(next) => {
                    self.go_to(office, next.path);
                    self.reveal_recent = true;
                }
                None => self.side = Side::Folders,
            }
            return choice;
        }

        let outside = accept && ui.input.clicked() && !case.outer.contains(ui.input.mouse());
        closes |= outside || (escape && !asked);
        if closes && active.is_some() {
            return Some(Choice::Close);
        }
        // The number of a floor enters it at once.
        let number = ui.input.number().filter(|_| accept && !typing && !asked);
        let direct = number
            .and_then(|number| {
                let mut entries = recent.iter();
                entries.position(|entry| entry.floor.get() == u32::from(number))
            })
            .or(next_recent.filter(|_| is_double));
        if let Some(entry) = direct.map(|index| &recent[index]) {
            self.side = Side::Recent;
            if entry.path != self.path {
                self.go_to(office, entry.path.clone());
                self.take_contents();
            }
            return self.enter();
        }
        goes_up |= accept && !typing && ui.input.step(Key::KEY_BACKSPACE);
        if let Some(parent) = parent.filter(|_| goes_up) {
            self.side = Side::Folders;
            self.go_to(office, parent);
        } else if let Some(name) = next_folder {
            self.side = Side::Folders;
            self.go_to(office, self.path.join(name));
        } else if let Some(index) = next_recent {
            self.side = Side::Recent;
            self.go_to(office, recent[index].path.clone());
        } else if enters {
            return self.enter();
        }
        None
    }

    /// The choice opens, or the footer says why not.
    fn enter(&mut self) -> Option<Choice> {
        if !self.path.is_absolute() {
            self.notice = Some(NOT_ABSOLUTE);
        } else if self.contents == Some(FolderContents::Missing) {
            self.notice = Some(MISSING);
        } else {
            return Some(Choice::Enter(self.path.clone()));
        }
        None
    }

    /// The second fast click on the same project.
    fn is_double_click(&mut self, ui: &Ui, recent: &[FloorEntry], clicked: Option<usize>) -> bool {
        if !ui.input.clicked() {
            return false;
        }
        let elapsed = ui.clock.elapsed;
        let click = clicked.map(|index| (recent[index].floor, elapsed));
        let last = std::mem::replace(&mut self.last_click, click);
        last.zip(click)
            .is_some_and(|(last, click)| last.0 == click.0 && click.1 - last.1 <= DOUBLE_CLICK)
    }

    fn draw_card(ui: &mut Ui, card: Rect, entry: &FloorEntry, chosen: bool) {
        let theme = ui.theme.clone();
        let (b, cell, line) = (ui.border, ui.cell, ui.line);
        let pad = CARD_PAD + b;
        let hover = ui.hovers(card);
        let border = if chosen || hover {
            theme.accent_border
        } else {
            theme.border
        };
        let fill = if chosen { theme.accent } else { theme.panel };
        ui.bordered(card, border, fill);
        let (x, y) = (card.x as i32, card.y as i32);
        if chosen {
            let height = card.height as i32 - 2 * b;
            let mark = Rect::at(x + b, y + b, MARK_WIDTH * b, height);
            ui.fill(mark, theme.accent_border);
        }

        let floor = format!("F{}", entry.floor);
        let (width, height) = (columns(&floor) * cell, line + 2 * CARD_PAD);
        let tag = Rect::at(
            x + pad + MARK_WIDTH * b,
            y + (card.height as i32 - height) / 2,
            TAG_COLUMNS * cell,
            height,
        );
        let border = if chosen {
            theme.accent_border
        } else {
            theme.border
        };
        ui.bordered(tag, border, theme.input);
        let place = Rect {
            x: tag.x + ((tag.width as i32 - width) / 2) as f32,
            width: width as f32,
            ..tag
        };
        ui.label(&floor, place, theme.heading);

        let mut right = card.right() - pad as f32;
        if let Some(work) = &entry.live {
            right = draw_work(ui, work, card, right);
        }
        let left = tag.right() + PAD as f32;
        let name = Rect::new(left, card.y + pad as f32, right - left, line as f32);
        let path = Rect {
            y: name.y + line as f32,
            ..name
        };
        let (name_color, path_color) = if chosen {
            (theme.accent_text, theme.accent_text)
        } else {
            (theme.heading, theme.muted)
        };
        ui.label(&folder_name(&entry.path), name, name_color);
        ui.label(&entry.path.to_string_lossy(), path, path_color);
    }

    /// Returns the project of a click or a key.
    fn draw_recent(
        &mut self,
        ui: &mut Ui,
        recent: &[FloorEntry],
        mut area: Rect,
        keys: bool,
    ) -> Option<usize> {
        if recent.is_empty() {
            let (color, height) = (ui.theme.muted, ui.line as f32);
            ui.label(NO_RECENT, Rect { height, ..area }, color);
            return None;
        }
        let chosen = recent.iter().position(|entry| entry.path == self.path);
        let mut result = None;
        let height = 2 * (ui.line + CARD_PAD + ui.border);
        let step = height + PAD;
        let count = recent.len() as i32;
        let visible = ((area.height as i32 + PAD) / step).clamp(1, count);
        if std::mem::take(&mut self.reveal_recent)
            && let Some(chosen) = chosen
        {
            let chosen = chosen as i32;
            self.recent_scroll = self.recent_scroll.clamp(chosen - visible + 1, chosen);
        }
        let movement =
            i32::from(ui.input.step(Key::KEY_DOWN)) - i32::from(ui.input.step(Key::KEY_UP));
        if keys && movement != 0 {
            let next = chosen.map_or(0, |chosen| (chosen as i32 + movement).clamp(0, count - 1));
            self.recent_scroll = self.recent_scroll.clamp(next - visible + 1, next);
            if chosen != Some(next as usize) {
                result = Some(next as usize);
            }
        }
        if ui.hovers(area) {
            self.recent_scroll -= ui.input.wheel_steps();
        }
        self.recent_scroll = self.recent_scroll.clamp(0, count - visible);
        if count > visible {
            area.width -= LIST_BAR_SPACE as f32;
            let bar = Bar {
                track: Rect {
                    x: area.right(),
                    width: LIST_BAR_SPACE as f32,
                    ..area
                },
                visible,
                content: count,
                minimum: ui.line,
            };
            let hover = ui.hovers(bar.track);
            let (drag, scroll) = (&mut self.recent_drag, &mut self.recent_scroll);
            let thumb = ui.scroll_bar(&bar, hover, drag, scroll);
            ui.thin_bar(thumb);
        }
        let first = self.recent_scroll as usize;
        let shown = recent.iter().enumerate().skip(first);
        for (index, entry) in shown.take(visible as usize) {
            let y = area.y as i32 + (index - first) as i32 * step;
            let card = Rect::at(area.x as i32, y, area.width as i32, height);
            Self::draw_card(ui, card, entry, chosen == Some(index));
            if ui.is_clicked(RECENT, &folder_name(&entry.path), card) {
                result = Some(index);
            }
        }
        result
    }

    /// Returns the subfolder to go into.
    fn draw_folders(&mut self, ui: &mut Ui, area: Rect, keys: bool) -> Option<OsString> {
        let names = match &self.contents {
            Some(FolderContents::Folders(names)) => names.as_slice(),
            _ => &[],
        };
        let list = ui.list(area, names.len(), false, keys, &mut self.folders);
        let inner = |row: Rect| Rect {
            x: row.x + PAD as f32,
            width: row.width - 2.0 * PAD as f32,
            ..row
        };
        let (muted, danger) = (ui.theme.muted, ui.theme.danger_text);
        if let Some(FolderContents::Failed(error)) = &self.contents {
            ui.cues.error(error);
            let at = inner(list.row(0));
            let place = (at.x as i32, at.y as i32);
            ui.begin_clip(area);
            ui.paragraph(error, place, at.width as i32, None, danger);
            ui.end_clip();
        } else if names.is_empty() && self.reading.is_none() {
            ui.label(NO_FOLDERS, inner(list.row(0)), muted);
        }
        let selected = self.folders.selected;
        let mut result = None;
        for (i, name) in names.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            let is_selected = selected == Some(i);
            ui.list_row(row, is_selected);
            let color = if is_selected {
                ui.theme.accent_text
            } else {
                ui.theme.text
            };
            let label = name.to_string_lossy();
            ui.label(&label, inner(row), color);
            let enters = keys && is_selected && ui.input.pressed(Key::KEY_RIGHT);
            if ui.is_clicked(FOLDER, &label, row) || enters {
                result = Some(name.clone());
            }
        }
        result
    }

    /// The question takes the place of the other buttons, so one click cannot evict.
    fn draw_question(&mut self, ui: &mut Ui, footer: Rect, entry: &FloorEntry) -> Option<Choice> {
        let mut right = footer.right();
        let yes = ui.from_right(&mut right, footer.y, YES_EVICT);
        right -= (CONFIRM_COLUMNS * ui.cell) as f32;
        let keep = ui.from_right(&mut right, footer.y, KEEP);
        let work = entry.live.unwrap_or_default();
        let question = format!("{}Evict {}?", work_text(&work), folder_name(&entry.path));
        let place = Rect {
            width: right - footer.x,
            ..footer
        };
        let color = ui.theme.danger_text;
        ui.label(&question, place, color);
        if ui.button(KEEP, "", keep, true, ButtonKind::Plain) {
            self.confirms = false;
        }
        // Work that starts in the frame of the click was not in the question yet.
        let force = std::mem::replace(&mut self.warned, work.is_working());
        ui.button(YES_EVICT, "", yes, true, ButtonKind::DangerSolid)
            .then(|| {
                self.confirms = false;
                Choice::Evict {
                    floor: entry.floor,
                    force,
                }
            })
    }

    /// Returns true to enter the office.
    fn draw_footer(&mut self, ui: &mut Ui, footer: Rect, can_evict: bool) -> bool {
        let mut right = footer.right();
        let enter = ui.from_right(&mut right, footer.y, ENTER);
        let evict = Rect {
            width: ui.button_width(EVICT) as f32,
            ..footer
        };
        if let Some(notice) = self.notice {
            ui.cues.error(notice);
            let x = evict.right() + PAD as f32;
            let place = Rect {
                x,
                width: right - x,
                ..footer
            };
            let color = ui.theme.danger_text;
            ui.label(notice, place, color);
        }
        if ui.button(EVICT, "", evict, can_evict, ButtonKind::Danger) {
            self.confirms = true;
            self.warned = false;
        }
        let has_path = !self.text.is_empty();
        ui.button(ENTER, "", enter, has_path, ButtonKind::Primary)
    }
}

/// A lamp for work or a job, and a badge for an open question. Returns the free right end.
fn draw_work(ui: &mut Ui, work: &FloorWork, card: Rect, mut right: f32) -> f32 {
    if work.is_working() {
        let b = ui.border;
        let (width, height) = (LAMP.0 * b, LAMP.1 * b);
        let y = card.y as i32 + (card.height as i32 - height) / 2;
        let lamp = Rect::at(right as i32 - width - b, y, width, height);
        let (led, edge) = (ui.theme.led, ui.theme.bezel_inner);
        ui.fill(lamp.shrink(-b as f32), led.fade(LAMP_GLOW));
        ui.fill(lamp, edge);
        ui.fill(lamp.shrink(b as f32 / 2.0), led);
        right = lamp.x - (b + PAD) as f32;
    }
    if work.questions > 0 {
        let y = card.y + ((card.height as i32 - ui.button_height()) / 2) as f32;
        right = ui.badge(QUESTION, right, y, BadgeKind::Run) - PAD as f32;
    }
    right
}
