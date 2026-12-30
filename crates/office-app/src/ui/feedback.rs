//! The bug report: a picture of the window as it was, and a text. It becomes a ticket of the
//! floor that the user chooses.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{OfficeApi, SettingsApi};
use office_core::ids::{FloorId, TicketId};
use office_core::printer::FileData;
use office_core::ticket::{ATTACHMENT_LINK, AttachmentData, NewAttachment, TicketForm, title_of};

use super::canvas::Rect;
use super::controls::ButtonKind;
use super::directory::folder_name;
use super::editor::Editor;
use super::image_viewer::draw_pixels;
use super::menu::Menu;
use super::microphone::{Field, MIC, Voice};
use super::todos::take_row;
use super::{GAP, PAD, Ui, columns};
use crate::input::Key;
use crate::preview::{Content, Pasted};

/// The size of the screen in cells and rows.
const SCREEN: (i32, i32) = (100, 19);
const PICTURE_PERCENT: f32 = 45.0;
/// The rows of an error. The end of a longer one is cut.
const PROBLEM_ROWS: usize = 3;
const LABEL: &str = "BUG REPORT";
const TITLE: &str = "Bug report";
const SCREENSHOT: &str = "Screenshot";
const DESCRIPTION: &str = "Description";
const FLOOR: &str = "Floor";
const CANCEL: &str = "Cancel";
const SEND: &str = "Send";
const FILE: &str = "screenshot.png";
const NOT_SAVED: &str = "The ticket is not saved, because the office stopped the work.";

/// The picture of the window. Another thread makes the file.
#[derive(Debug, Default)]
enum Shot {
    #[default]
    Waits,
    Ready(Box<Pasted>),
    /// The user sees the error, and can send the text alone.
    Failed,
}

#[derive(Debug, Default)]
pub struct Feedback {
    shot: Shot,
    text: String,
    editor: Editor,
    problem: Option<String>,
    saving: Option<Receiver<Result<TicketId, String>>>,
    /// The project that gets the ticket.
    project: PathBuf,
    /// The open list of the floors.
    menu: Option<Menu>,
}

/// An open floor with a name that no other one has.
#[derive(Debug, PartialEq, Eq)]
struct Target {
    floor: FloorId,
    path: PathBuf,
    name: String,
}

fn targets(office: &dyn OfficeApi) -> Vec<Target> {
    let floors = office.floors().into_iter();
    let open: Vec<_> = floors.filter(|entry| entry.live.is_some()).collect();
    let paths: Vec<&Path> = open.iter().map(|entry| entry.path.as_path()).collect();
    let names = names(&paths);
    let targets = open.iter().zip(names).map(|(entry, name)| Target {
        floor: entry.floor,
        path: entry.path.clone(),
        name,
    });
    targets.collect()
}

/// The names of the folders. Folders with the same name show the folder around them, or the complete path.
fn names(paths: &[&Path]) -> Vec<String> {
    let short = |path: &Path| folder_name(path);
    let longer = |path: &Path| match path.parent() {
        Some(parent) => Path::new(&folder_name(parent))
            .join(folder_name(path))
            .display()
            .to_string(),
        None => folder_name(path),
    };
    let is_unique = |name: &dyn Fn(&Path) -> String, path: &Path| {
        paths
            .iter()
            .filter(|other| name(other) == name(path))
            .count()
            == 1
    };
    let name = |path: &&Path| {
        if is_unique(&short, path) {
            short(path)
        } else if is_unique(&longer, path) {
            longer(path)
        } else {
            path.display().to_string()
        }
    };
    paths.iter().map(name).collect()
}

fn closed(name: &str) -> String {
    format!("The floor {name} is not open. Choose another floor.")
}

fn form(text: &str, shot: &Shot) -> TicketForm {
    let mut body = text.trim().to_owned();
    let mut attach = Vec::new();
    if let Shot::Ready(image) = shot {
        body.push_str(&format!("\n\n![{FILE}]({ATTACHMENT_LINK}{FILE})"));
        attach.push(NewAttachment {
            name: FILE.to_owned(),
            data: AttachmentData::New(FileData::Bytes(image.png.clone())),
        });
    }
    TicketForm {
        title: title_of(text),
        body,
        attach,
        detach: Vec::new(),
    }
}

impl Feedback {
    /// The window gives the picture of its last frame. The ticket goes to the floor that the user chose last, or to
    /// the one of `here` if that floor is not open.
    pub fn open(
        ui: &mut Ui,
        office: &dyn OfficeApi,
        settings: &dyn SettingsApi,
        here: &Path,
    ) -> Self {
        ui.wants_shot = true;
        // An older report can have asked for this one.
        ui.shot = None;
        let chosen = settings.look().report_floor;
        let chosen = chosen.filter(|path| targets(office).iter().any(|floor| floor.path == *path));
        let mut feedback = Self {
            project: chosen.unwrap_or_else(|| here.to_owned()),
            ..Self::default()
        };
        feedback.editor.focus(ui.clock.elapsed);
        feedback
    }

    /// The picture is not there yet.
    pub fn is_loading(&self) -> bool {
        matches!(self.shot, Shot::Waits)
    }

    fn take_shot(&mut self, ui: &mut Ui) {
        match ui.shot.take() {
            None => {}
            Some(Ok(shot)) => self.shot = Shot::Ready(Box::new(shot)),
            Some(Err(error)) => {
                self.shot = Shot::Failed;
                self.problem = Some(error);
            }
        }
    }

    /// Returns true if the ticket is there.
    fn finish_save(&mut self) -> bool {
        let Some(saving) = &self.saving else {
            return false;
        };
        let error = match saving.try_recv() {
            Ok(Ok(_)) => return true,
            Ok(Err(error)) => error,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => NOT_SAVED.to_owned(),
        };
        self.saving = None;
        self.problem = Some(error);
        false
    }

    /// Draw the window. Returns false if it must close.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        office: &dyn OfficeApi,
        settings: &dyn SettingsApi,
    ) -> bool {
        self.take_shot(ui);
        if self.finish_save() {
            return false;
        }
        let voice = Voice::new(settings, Field::Feedback);
        if let Some(problem) = voice.poll(ui, &mut self.editor, &mut self.text) {
            self.problem = Some(problem);
        }
        // The picture stays, but no control works.
        let accept = ui.accept;
        ui.accept &= self.saving.is_none();
        let accepts_menu = ui.accept;
        let menu_was_open = self.menu.is_some();
        ui.accept &= !menu_was_open;

        let case = ui.case(LABEL, SCREEN.0 * ui.cell, SCREEN.1 * ui.line);
        let content = case.screen.shrink(PAD as f32);
        let (pad, button) = (PAD as f32, ui.button_height() as f32);
        ui.title_row(TITLE, content, false);
        let mut space = content;
        take_row(&mut space, button, 2.0 * pad);
        let footer = Rect {
            y: space.bottom() - button,
            height: button,
            ..space
        };
        space.height -= button + pad;
        self.draw_problem(ui, &mut space);

        let left = Rect {
            width: (space.width * PICTURE_PERCENT / 100.0).trunc(),
            ..space
        };
        let right = Rect {
            x: left.right() + pad,
            width: space.width - left.width - pad,
            ..space
        };
        self.draw_shot(ui, left);
        self.draw_text(ui, right, voice);
        let targets = targets(office);
        let (leaves, place) = self.draw_buttons(ui, footer, office, &targets, voice);
        ui.accept = accepts_menu;
        // The click that opens the list must not close it.
        if menu_was_open {
            self.draw_menu(ui, settings, &targets, place, case.screen);
        }
        ui.scanlines(case.screen);
        ui.accept = accept;
        !leaves
    }

    fn draw_problem(&self, ui: &mut Ui, space: &mut Rect) {
        let Some(problem) = &self.problem else {
            return;
        };
        let width = space.width as i32;
        let height = ui.text_height(problem, width, Some(PROBLEM_ROWS)) as f32;
        let at = (space.x as i32, (space.bottom() - height) as i32);
        let color = ui.theme.err_text;
        ui.paragraph(problem, at, width, Some(PROBLEM_ROWS), color);
        ui.cues.error(problem);
        space.height -= height + GAP as f32;
    }

    fn draw_shot(&self, ui: &mut Ui, mut space: Rect) {
        let row = take_row(&mut space, ui.button_height() as f32, GAP as f32);
        let muted = ui.theme.muted;
        ui.label(SCREENSHOT, row, muted);
        ui.sunken(space, false);
        let inside = space.shrink((ui.border + GAP) as f32);
        let Shot::Ready(shot) = &self.shot else {
            return;
        };
        let pixels = match &shot.preview.content {
            Content::Image(pixels) => pixels,
            // The window is larger than a preview can be. The file is complete.
            Content::Note(note) => {
                ui.paragraph(
                    note,
                    (inside.x as i32, inside.y as i32),
                    inside.width as i32,
                    None,
                    muted,
                );
                return;
            }
            Content::Text(_) | Content::Sound(_) | Content::Video(_) => return,
        };
        let (width, height) = (pixels.width as f32, pixels.height as f32);
        let scale = (inside.width / width).min(inside.height / height).max(0.0);
        let (wide, high) = ((width * scale).trunc(), (height * scale).trunc());
        let target = Rect::new(
            inside.x + ((inside.width - wide) / 2.0).trunc(),
            inside.y + ((inside.height - high) / 2.0).trunc(),
            wide,
            high,
        );
        draw_pixels(ui, pixels, target);
    }

    fn draw_text(&mut self, ui: &mut Ui, mut space: Rect, voice: Voice) {
        let row = take_row(&mut space, ui.button_height() as f32, GAP as f32);
        let muted = ui.theme.muted;
        let mut end = row.right();
        let place = ui.from_right(&mut end, row.y, MIC);
        if let Some(message) = voice.button(ui, place) {
            self.problem = Some(message).filter(|message| !message.is_empty());
            // The user can write on after the click.
            self.editor.focus(ui.clock.elapsed);
        }
        let width = end - row.x;
        ui.label(DESCRIPTION, Rect { width, ..row }, muted);
        ui.text_field(DESCRIPTION, &mut self.editor, &mut self.text, space, "");
    }

    /// Returns true if the user cancels, and the place of the box with the floor.
    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        row: Rect,
        office: &dyn OfficeApi,
        targets: &[Target],
        voice: Voice,
    ) -> (bool, Rect) {
        let is_free = self.saving.is_none();
        let place = Rect {
            width: ui.button_width(CANCEL) as f32,
            ..row
        };
        let cancels = ui.button(CANCEL, "", place, is_free, ButtonKind::Plain);
        let left = place.right() + PAD as f32;
        let mut right = row.right();
        let place = ui.from_right(&mut right, row.y, SEND);
        let is_ready = is_free && !self.is_loading();
        let has_text = !self.text.trim().is_empty();
        let can_send = is_ready && voice.can_submit(ui, has_text);
        let clicked = ui.button(SEND, "", place, can_send, ButtonKind::Primary);
        if voice.submit(ui, clicked) && is_ready && has_text {
            // The floor can be closed since the report opened. No other floor gets the ticket.
            let target = targets.iter().find(|target| target.path == self.project);
            if let Some(floor) = target.and_then(|target| office.floor(target.floor)) {
                self.problem = None;
                self.saving = Some(floor.save_ticket(None, form(&self.text, &self.shot)));
            } else {
                self.problem = Some(closed(&folder_name(&self.project)));
            }
        }
        let space = Rect {
            x: left,
            width: (right - left).max(0.0),
            ..row
        };
        let place = self.draw_floor(ui, space, targets, is_free);
        let leaves = cancels || ui.accept && ui.input.pressed(Key::KEY_ESCAPE);
        (leaves, place)
    }

    /// The box is at the right end, next to Send. Returns its place.
    fn draw_floor(&mut self, ui: &mut Ui, row: Rect, targets: &[Target], is_free: bool) -> Rect {
        let target = targets.iter().find(|target| target.path == self.project);
        let name = target.map_or_else(|| folder_name(&self.project), |target| target.name.clone());
        let label = ((columns(FLOOR) + 1) * ui.cell) as f32;
        // The list has the same width as the box.
        let names = targets.iter().map(|target| target.name.as_str());
        let widths = names
            .chain([name.as_str()])
            .map(|name| ui.select_width(name));
        // One more column keeps the longest name away from the arrow.
        let width = (widths.max().unwrap_or(0) + ui.cell) as f32;
        let width = width.min(row.width - label).max(0.0);
        let place = Rect {
            x: row.right() - width,
            width,
            ..row
        };
        let title = Rect {
            x: place.x - label,
            width: label,
            ..row
        };
        let color = ui.theme.muted;
        ui.label(FLOOR, title, color);
        if ui.select_box(FLOOR, &name, place, self.menu.is_some(), is_free) {
            self.menu = Some(Menu::default());
        }
        place
    }

    fn draw_menu(
        &mut self,
        ui: &mut Ui,
        settings: &dyn SettingsApi,
        targets: &[Target],
        place: Rect,
        screen: Rect,
    ) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        let value = targets.iter().find(|target| target.path == self.project);
        let value = value.map_or("", |target| &target.name);
        let names: Vec<_> = targets
            .iter()
            .map(|target| (target.name.as_str(), true))
            .collect();
        let answer = menu.update_some(ui, &names, value, place, screen);
        if let Some(picked) = answer.picked {
            self.project = targets[picked].path.clone();
            self.problem = None;
            settings.save_report_floor(&self.project);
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
    fn floors_with_the_same_folder_have_different_names() {
        let paths = ["/a/office", "/a/game", "/b/game", "/x/c/web", "/y/c/web"].map(Path::new);
        let around = |folder: &str| Path::new(folder).join("game").display().to_string();
        assert_eq!(
            names(&paths),
            ["office", &around("a"), &around("b"), "/x/c/web", "/y/c/web"]
        );
    }

    #[test]
    fn the_first_line_is_the_title() {
        let shot = Pasted::new(2, 1, vec![0x80; 8]).unwrap();
        let png = shot.png.clone();
        let ready = form(
            "\n The lamp is dark \nSince noon.\n",
            &Shot::Ready(Box::new(shot)),
        );
        assert_eq!(ready.title, "The lamp is dark");
        assert_eq!(
            ready.body,
            "The lamp is dark \nSince noon.\n\n![screenshot.png](attachment:screenshot.png)"
        );
        assert_eq!(ready.attach.len(), 1);
        assert_eq!(
            ready.attach[0].data,
            AttachmentData::New(FileData::Bytes(png))
        );
        let alone = form("Text", &Shot::Failed);
        assert_eq!((alone.body.as_str(), alone.attach.len()), ("Text", 0));
    }
}
