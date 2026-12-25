//! The printer: the files that the agents presented, with a preview of one of them.

use std::path::{Path, PathBuf};

use office_core::api::{Command, FloorApi};
use office_core::ids::AgentId;

use super::canvas::{self, Draw, Picture, Rect};
use super::clock::TimeFormat;
use super::computer::Place;
use super::controls::{ButtonKind, ListState};
use super::editor::Editor;
use super::prop::{Frame, Message, agents_by_desk};
use super::{GAP, Ui};
use crate::assets::Sheet;
use crate::preview::{Content, FileKind, Preview, Previewer};

pub const LIST_PERCENT: f32 = 52.0;
pub const OWNER_COLUMNS: i32 = 8;
/// The columns of a short time.
pub const TIME_COLUMNS: i32 = 6;
/// The path of the open file.
const PATH_ROWS: usize = 2;
const DETACH: &str = "\u{d7} Detach";
const OPEN: &str = "Open";
const COPY_PATH: &str = "Copy path";
const COPIED: &str = "Copied the path.";
const EMPTY: &str = "No agent has presented a file.";
const LOADING: &str = "Loading...";
const PREVIEW: &str = "Preview";
const FILE: &str = "File";

/// One entry of the list.
#[derive(Clone, Copy)]
struct Row<'a> {
    agent: AgentId,
    owner: &'a str,
    path: &'a Path,
    /// Unix time in seconds.
    at: i64,
}

impl Row<'_> {
    fn name(&self) -> String {
        file_name(self.path)
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Newest first across all agents, and each file once for each agent.
fn rows<'a>(place: &Place<'a>) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    for agent in agents_by_desk(place) {
        let Some(view) = place.view.agent(agent.id) else {
            continue;
        };
        let start = rows.len();
        for file in view.files.iter().rev() {
            if !rows[start..].iter().any(|row| row.path == file.path) {
                rows.push(Row {
                    agent: agent.id,
                    owner: &agent.name,
                    path: &file.path,
                    at: file.at,
                });
            }
        }
    }
    // Files of the same second keep their order.
    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
    rows
}

/// The state of the open printer.
#[derive(Debug, Default)]
pub struct Files {
    /// `None` is the first file of the list.
    selected: Option<(AgentId, PathBuf)>,
    list: ListState,
    viewer: Editor,
    previewer: Previewer,
}

impl Files {
    pub fn is_loading(&self) -> bool {
        self.previewer.is_loading()
    }

    /// The first visible row of the preview.
    pub fn scroll(&self) -> usize {
        self.viewer.top
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            ..
        } = frame;
        let rows = rows(place);
        let color = ui.theme.heading;
        let title = format!("Files from the agents: {}", rows.len());
        ui.label(&title, header, color);
        let cell = ui.cell as f32;
        let left = Rect {
            width: (body.width * LIST_PERCENT / 100.0).trunc(),
            ..body
        };
        let position = |(agent, path): &(AgentId, PathBuf)| {
            let mut rows = rows.iter();
            rows.position(|row| row.agent == *agent && row.path == path)
        };
        let selected = self.selected.as_ref().and_then(position);
        let before = selected;
        self.list.selected = selected.or((!rows.is_empty()).then_some(0));
        let keys = !self.viewer.focused;
        let list = ui.list(left, rows.len(), true, keys, &mut self.list);
        if rows.is_empty() {
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(EMPTY, row, color);
            return;
        }
        let mut selected = self.list.selected.unwrap_or(0);
        let mut detached = None;
        for (i, file) in rows.iter().enumerate().take(list.end).skip(list.first) {
            let mut row = list.row(i);
            let button = ui.cut_button(&mut row, DETACH);
            let is_selected = i == selected;
            ui.list_row(row, is_selected);
            let name = file.name();
            draw_row(ui, file, &name, row, is_selected);
            if ui.button(DETACH, &name, button, true, ButtonKind::Danger) {
                detached = Some(i);
            }
            if ui.is_clicked(FILE, &name, row) {
                selected = i;
            }
        }
        if let Some(index) = detached {
            let row = rows[index];
            let (agent, path) = (row.agent, row.path.to_owned());
            message.execute(place, Command::DetachFile { agent, path });
            if index == selected && rows.len() > 1 {
                selected = if index + 1 < rows.len() {
                    index + 1
                } else {
                    index - 1
                };
            }
        }
        let row = rows[selected];
        if Some(selected) != before {
            self.selected = Some((row.agent, row.path.to_owned()));
            self.viewer = Editor::default();
        }
        let x = left.right() + (2 * GAP) as f32;
        let area = Rect::new(x, body.y, body.right() - x, body.height);
        self.draw_file(ui, place.floor, &row, message, area);
    }

    fn draw_file(
        &mut self,
        ui: &mut Ui,
        floor: &dyn FloorApi,
        file: &Row,
        message: &mut Message,
        area: Rect,
    ) {
        let preview = self
            .previewer
            .show(&floor.file_location(file.path), ui.clock.elapsed);
        let size = preview.and_then(|preview| preview.size);
        let (button, line, gap) = (ui.button_height() as f32, ui.line as f32, GAP as f32);
        let muted = ui.theme.muted;
        let mut right = area.right();
        let copy = ui.from_right(&mut right, area.y, COPY_PATH);
        let open = ui.from_right(&mut right, area.y, OPEN);
        if ui.button(OPEN, "", open, size.is_some(), ButtonKind::Primary) {
            // An error comes later as a notice.
            ui.opened = Some(file.path.to_owned());
            message.clear();
        }
        if ui.button(COPY_PATH, "", copy, true, ButtonKind::Plain) {
            ui.copied = Some(file.path.to_string_lossy().into_owned());
            message.done(COPIED);
        }
        if let Some((preview, size)) = preview.zip(size) {
            let text = match preview.dimensions {
                Some((width, height)) => format!("{width} x {height}, {size} bytes"),
                None if preview.truncated => {
                    format!("{size} bytes, only the start is visible")
                }
                None => format!("{size} bytes"),
            };
            let place = Rect::new(area.x, area.y, right - area.x, button);
            ui.label(&text, place, muted);
        }
        let mut y = area.y + button + gap;
        let mut facts = FileKind::of(file.path).label().to_owned();
        let at = ui.clock.text(file.at, TimeFormat::Full);
        if !at.is_empty() {
            facts = format!("{facts}, presented {at}");
        }
        ui.label(&facts, Rect::new(area.x, y, area.width, line), muted);
        y += line + gap;
        let path = file.path.to_string_lossy();
        let width = area.width as i32;
        let height = ui.text_height(&path, width, None);
        let height = height.min(PATH_ROWS as i32 * ui.line);
        let color = ui.theme.text;
        ui.canvas
            .begin_clip(Rect::at(area.x as i32, y as i32, width, height));
        ui.paragraph(&path, (area.x as i32, y as i32), width, None, color);
        ui.canvas.end_clip();
        y += height as f32 + gap;
        let place = Rect::new(area.x, y, area.width, area.bottom() - y);
        draw_preview(ui, preview, &mut self.viewer, place);
    }
}

fn draw_row(ui: &mut Ui, file: &Row, name: &str, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let icon = ui.icon_size();
    let top = row.y + ((row.height as i32 - icon) / 2) as f32;
    let target = Rect::new(row.x + cell, top, icon as f32, icon as f32);
    ui.image(Sheet::FileIcons, FileKind::of(file.path) as usize, target);
    let left = row.x + 2.0 * cell + icon as f32;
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
    let theme = &ui.theme;
    let (color, second) = if is_selected {
        (theme.accent_text, theme.accent_text)
    } else {
        (theme.text, theme.muted)
    };
    let title = Rect {
        x: left,
        width: owner.x - left - cell,
        ..row
    };
    ui.label(name, title, color);
    ui.label(file.owner, owner, second);
    let time = ui.clock.text(file.at, TimeFormat::Short);
    ui.label(&time, at, second);
}

fn draw_preview(ui: &mut Ui, preview: Option<&Preview>, viewer: &mut Editor, area: Rect) {
    let note = match preview.map(|preview| &preview.content) {
        None => LOADING,
        Some(Content::Note(note)) => note,
        Some(Content::Text(text)) => {
            ui.viewer(PREVIEW, viewer, text, area, None);
            return;
        }
        Some(Content::Image(pixels)) => {
            let (width, height) = (pixels.width as f32, pixels.height as f32);
            let scale = ui.scale.min(area.width / width).min(area.height / height);
            let (wide, high) = (width * scale, height * scale);
            let target = Rect::new(
                area.x + (((area.width - wide) as i32) / 2) as f32,
                area.y + (((area.height - high) as i32) / 2) as f32,
                wide,
                high,
            );
            ui.canvas.commands.push(Draw::Image {
                picture: Picture::Pixels(pixels.clone()),
                source: Rect::new(0.0, 0.0, width, height),
                target,
                tint: canvas::WHITE,
            });
            return;
        }
    };
    let row = Rect {
        height: ui.line as f32,
        ..area
    };
    let color = ui.theme.muted;
    ui.label(note, row, color);
}
