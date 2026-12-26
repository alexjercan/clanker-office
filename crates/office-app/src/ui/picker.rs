//! A browser for the file that the user attaches.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::canvas::Rect;
use super::controls::{ButtonKind, ListState};
use super::editor::Editor;
use super::todos::take_row;
use super::{GAP, Ui};
use crate::assets::Sheet;
use crate::input::Key;
use crate::listing::{Entry, Listing, list};
use crate::preview::FileKind;

const UP: &str = "Up";
const CANCEL: &str = "Cancel";
const PATH: &str = "Path";
const PATH_HINT: &str = "/path/to/file";
const FILE: &str = "File to attach";
const FOLDER: &str = "Folder";
/// The frame after the last kind of a file.
const FOLDER_ICON: usize = FileKind::Archive as usize + 1;
const EMPTY: &str = "This folder is empty.";
const MISSING: &str = "There is no such file or folder.";
const NOT_READ: &str = "Could not read this folder.";
const LOADING: &str = "Loading...";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    File(PathBuf),
}

#[derive(Debug)]
pub struct Picker {
    path: PathBuf,
    /// The path as text in its field.
    text: String,
    editor: Editor,
    reading: Option<Receiver<Listing>>,
    listing: Option<Listing>,
    list: ListState,
}

impl Picker {
    pub fn open(folder: &Path) -> Self {
        let mut picker = Self {
            path: PathBuf::new(),
            text: String::new(),
            editor: Editor::default(),
            reading: None,
            listing: None,
            list: ListState::default(),
        };
        picker.go_to(folder.to_owned());
        picker
    }

    pub fn is_loading(&self) -> bool {
        self.reading.is_some()
    }

    fn read(&mut self) {
        self.listing = None;
        self.list = ListState::default();
        self.reading = Some(list(&self.path));
    }

    fn go_to(&mut self, path: PathBuf) {
        self.text = path.to_string_lossy().into_owned();
        self.editor = Editor::at_end(&self.text, false, 0.0);
        self.path = path;
        self.read();
    }

    fn take_listing(&mut self) {
        let Some(reading) = &self.reading else {
            return;
        };
        self.listing = match reading.try_recv() {
            Ok(listing) => Some(listing),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Some(Listing::Failed(NOT_READ.into())),
        };
        self.reading = None;
    }

    pub fn update(&mut self, ui: &mut Ui, mut area: Rect) -> Option<Answer> {
        self.take_listing();
        let (gap, button) = (GAP as f32, ui.button_height() as f32);
        let cancel = Rect {
            y: area.bottom() - button,
            width: ui.button_width(CANCEL) as f32,
            height: button,
            ..area
        };
        area.height -= button + gap;
        let row = take_row(&mut area, button, gap);
        let up = Rect {
            width: ui.button_width(UP) as f32,
            ..row
        };
        let parent = self.path.parent().map(Path::to_owned);
        let mut goes_up = ui.button(UP, "", up, parent.is_some(), ButtonKind::Plain);
        let x = up.right() + gap;
        let field = Rect {
            x,
            width: row.right() - x,
            ..row
        };
        let before = self.text.clone();
        ui.line_field(PATH, &mut self.editor, &mut self.text, field, PATH_HINT);
        if self.text != before {
            self.path = PathBuf::from(&self.text);
            self.read();
        }
        let typing = self.editor.focused;
        goes_up |= ui.accept && !typing && ui.input.step(Key::KEY_BACKSPACE);
        let clicked = self.draw_entries(ui, area, !typing);
        if ui.button(CANCEL, "", cancel, true, ButtonKind::Plain) {
            return Some(Answer::Cancel);
        }
        if let Some(parent) = parent.filter(|_| goes_up) {
            self.go_to(parent);
            return None;
        }
        let entries = self.listing.as_ref().map_or(&[][..], Listing::entries);
        let entered = (ui.accept && ui.input.enter()).then(|| match &self.listing {
            Some(Listing::File(_)) => Some(0),
            _ => self.list.selected.filter(|_| !typing),
        });
        let chosen = clicked.or(entered.flatten());
        let entry = chosen.and_then(|index| entries.get(index))?.clone();
        if entry.is_folder {
            self.go_to(entry.path);
            None
        } else {
            Some(Answer::File(entry.path))
        }
    }

    /// Returns the entry of a click.
    fn draw_entries(&mut self, ui: &mut Ui, area: Rect, keys: bool) -> Option<usize> {
        let entries = self.listing.as_ref().map_or(&[][..], Listing::entries);
        let list = ui.list(area, entries.len(), false, keys, &mut self.list);
        let note = match &self.listing {
            None => Some(LOADING),
            Some(Listing::Missing) => Some(MISSING),
            Some(Listing::Failed(error)) => Some(error.as_str()),
            Some(Listing::Folder(entries)) if entries.is_empty() => Some(EMPTY),
            Some(_) => None,
        };
        if let Some(note) = note {
            let mut row = list.row(0);
            row.x += ui.cell as f32;
            row.width -= ui.cell as f32;
            let color = ui.theme.muted;
            ui.label(note, row, color);
        }
        let mut clicked = None;
        for (i, entry) in entries.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            let is_selected = self.list.selected == Some(i);
            ui.list_row(row, is_selected);
            draw_entry(ui, entry, row, is_selected);
            let name = if entry.is_folder { FOLDER } else { FILE };
            if ui.is_clicked(name, &entry.name, row) {
                clicked = Some(i);
            }
        }
        clicked
    }
}

fn draw_entry(ui: &mut Ui, entry: &Entry, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let icon = ui.icon_area(row.x + cell, row);
    let kind = if entry.is_folder {
        FOLDER_ICON
    } else {
        FileKind::of(&entry.path) as usize
    };
    ui.image(Sheet::FileIcons, kind, icon);
    let x = icon.right() + cell;
    let theme = &ui.theme;
    let color = if is_selected {
        theme.accent_text
    } else {
        theme.text
    };
    let name = Rect {
        x,
        width: row.right() - x,
        ..row
    };
    ui.label(&entry.name, name, color);
}
