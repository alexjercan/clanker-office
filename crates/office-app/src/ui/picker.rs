//! A browser for the file that the user attaches: a file of a folder or of the printer.

use std::path::{MAIN_SEPARATOR, Path, PathBuf, is_separator};
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::ids::FileId;
use office_core::printer::PrinterView;

use super::canvas::Rect;
use super::controls::{ButtonKind, ListState};
use super::editor::Editor;
use super::files::draw_files;
use super::todos::take_row;
use super::{GAP, Ui};
use crate::assets::Sheet;
use crate::input::Key;
use crate::listing::{Entry, HIDDEN_MARK, Listing, list};
use crate::preview::FileKind;

const UP: &str = "Up";
const PRINTER: &str = "Printer";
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
    /// A file of the printer.
    Stored(FileId),
}

#[derive(Debug)]
pub struct Picker {
    /// The list has the entries of this folder.
    folder: PathBuf,
    /// The path as text in its field. The part after the last separator selects entries.
    text: String,
    editor: Editor,
    reading: Option<Receiver<Listing>>,
    listing: Option<Listing>,
    /// The entries of the listing that fit the text.
    shown: Vec<usize>,
    list: ListState,
    shows_printer: bool,
    stored: ListState,
}

/// The folder of a path, and the start of a name in it.
fn split(text: &str) -> (&str, &str) {
    let end = text.rfind(is_separator).map_or(0, |at| at + 1);
    text.split_at(end)
}

/// The entries with a part of a name. A hidden one needs its mark.
fn fitting(entries: &[Entry], part: &str) -> Vec<usize> {
    let wanted = part.to_lowercase();
    let fits = |entry: &Entry| {
        entry.name.to_lowercase().contains(&wanted)
            && (!entry.is_hidden() || part.starts_with(HIDDEN_MARK))
    };
    let entries = entries.iter().enumerate();
    let entries = entries.filter(|(_, entry)| fits(entry));
    entries.map(|(index, _)| index).collect()
}

impl Picker {
    pub fn open(folder: &Path) -> Self {
        let mut picker = Self {
            folder: PathBuf::new(),
            text: String::new(),
            editor: Editor::default(),
            reading: None,
            listing: None,
            shown: Vec::new(),
            list: ListState::default(),
            shows_printer: false,
            stored: ListState::default(),
        };
        picker.go_to(folder.to_owned());
        picker
    }

    pub fn is_loading(&self) -> bool {
        self.reading.is_some()
    }

    fn read(&mut self) {
        self.listing = None;
        self.reading = Some(list(&self.folder));
        self.select();
    }

    fn go_to(&mut self, folder: PathBuf) {
        self.text = folder.to_string_lossy().into_owned();
        if !self.text.ends_with(is_separator) {
            self.text.push(MAIN_SEPARATOR);
        }
        self.editor = Editor::at_end(&self.text, false, 0.0);
        self.folder = folder;
        self.read();
    }

    /// The user changed the text. Only another folder needs the disk.
    fn follow_text(&mut self) {
        let folder = Path::new(split(&self.text).0);
        if self.folder == folder {
            self.select();
        } else {
            self.folder = folder.to_owned();
            self.read();
        }
    }

    /// Find the entries for the text. Enter takes the one with this name, or the only one.
    fn select(&mut self) {
        let part = split(&self.text).1;
        let entries = self.listing.as_ref().map_or(&[][..], Listing::entries);
        self.shown = fitting(entries, part);
        let mut shown = self.shown.iter();
        let exact = shown.position(|index| entries[*index].name == part);
        let only = (self.shown.len() == 1 && !part.is_empty()).then_some(0);
        self.list = ListState::default();
        self.list.selected = exact.or(only);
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
        self.select();
    }

    pub fn update(&mut self, ui: &mut Ui, mut area: Rect, printer: &PrinterView) -> Option<Answer> {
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
        let is_folder = !self.shows_printer;
        let parent = self.folder.parent().map(Path::to_owned);
        let parent = parent.filter(|_| is_folder);
        let mut goes_up = ui.button(UP, "", up, parent.is_some(), ButtonKind::Plain);
        let stored = Rect {
            x: up.right() + gap,
            width: ui.button_width(PRINTER) as f32,
            ..row
        };
        let kind = if is_folder {
            ButtonKind::Plain
        } else {
            ButtonKind::Primary
        };
        let turns = ui.button(PRINTER, "", stored, true, kind);
        let answer = if is_folder {
            let x = stored.right() + gap;
            let field = Rect {
                x,
                width: row.right() - x,
                ..row
            };
            let before = self.text.clone();
            ui.line_field(PATH, &mut self.editor, &mut self.text, field, PATH_HINT);
            if self.text != before {
                self.follow_text();
            }
            let typing = self.editor.focused;
            goes_up |= ui.accept && !typing && ui.input.step(Key::KEY_BACKSPACE);
            self.pick_entry(ui, area, !typing)
        } else {
            self.pick_stored(ui, area, printer)
        };
        if ui.button(CANCEL, "", cancel, true, ButtonKind::Plain) {
            return Some(Answer::Cancel);
        }
        if turns {
            self.shows_printer = is_folder;
            self.stored = ListState::default();
            self.editor.focused = false;
            return None;
        }
        if let Some(parent) = parent.filter(|_| goes_up) {
            self.go_to(parent);
            return None;
        }
        answer
    }

    fn pick_stored(&mut self, ui: &mut Ui, area: Rect, printer: &PrinterView) -> Option<Answer> {
        let files = printer.newest();
        let list = &mut self.stored;
        // A file can go away while the list is open.
        list.selected = list.selected.filter(|index| *index < files.len());
        let clicked = draw_files(ui, &files, area, true, list);
        let entered = (ui.accept && ui.input.enter()).then_some(list.selected);
        let index = clicked.or(entered.flatten())?;
        Some(Answer::Stored(files[index].file.id))
    }

    fn pick_entry(&mut self, ui: &mut Ui, area: Rect, keys: bool) -> Option<Answer> {
        let clicked = self.draw_entries(ui, area, keys);
        let entered = (ui.accept && ui.input.enter()).then_some(self.list.selected);
        let index = *self.shown.get(clicked.or(entered.flatten())?)?;
        let entry = self.listing.as_ref()?.entries().get(index)?.clone();
        if entry.is_folder {
            self.go_to(entry.path);
            None
        } else {
            Some(Answer::File(entry.path))
        }
    }

    /// Returns the row of a click.
    fn draw_entries(&mut self, ui: &mut Ui, area: Rect, keys: bool) -> Option<usize> {
        let entries = self.listing.as_ref().map_or(&[][..], Listing::entries);
        let shown = &self.shown;
        let list = ui.list(area, shown.len(), false, keys, &mut self.list);
        let note = match &self.listing {
            None => Some(LOADING),
            Some(Listing::Missing) => Some(MISSING),
            Some(Listing::Failed(error)) => Some(error.as_str()),
            Some(Listing::Folder(_)) if !shown.is_empty() => None,
            Some(Listing::Folder(_)) if split(&self.text).1.is_empty() => Some(EMPTY),
            Some(Listing::Folder(_)) => Some(MISSING),
        };
        if let Some(note) = note {
            let mut row = list.row(0);
            row.x += ui.cell as f32;
            row.width -= ui.cell as f32;
            let color = ui.theme.muted;
            ui.label(note, row, color);
        }
        let mut clicked = None;
        for (i, index) in shown.iter().enumerate().take(list.end).skip(list.first) {
            let entry = &entries[*index];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_part_of_the_text_selects_entries() {
        assert_eq!(split("/home/me/no"), ("/home/me/", "no"));
        assert_eq!(split("/home/me/"), ("/home/me/", ""));
        assert_eq!(split("name"), ("", "name"));
        let entries = ["docs", ".env", "Notes.md", "old-notes.txt"].map(|name| Entry {
            path: name.into(),
            name: name.into(),
            is_folder: false,
        });
        assert_eq!(fitting(&entries, ""), [0, 2, 3]);
        assert_eq!(fitting(&entries, "note"), [2, 3]);
        assert_eq!(fitting(&entries, ".e"), [1]);
        assert_eq!(fitting(&entries, "xyz"), [0_usize; 0]);
    }
}
