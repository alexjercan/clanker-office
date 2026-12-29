//! Markdown with attachments: an image shows in the text, and another file is a button that opens it.
//! The same files also show as a row of chips.

use std::path::Path;

use super::canvas::{self, Draw, Picture, Rect, Shade};
use super::controls::{LIST_BAR_SPACE, Scroll};
use super::history::Ink;
use super::markdown::{self, Block, BlockKind, Embed, Rows};
use super::refs::{Find, Kind, Library};
use super::scroll::Drag;
use super::selection::{Marked, Sheet, TextId};
use super::{GAP, Ui, columns};
use crate::assets;
use crate::preview::{Content, FileKind, Pixels, Preview, size_text};

/// A higher image gets smaller.
const IMAGE_ROWS: i32 = 9;
/// Around the text of a code block.
const CODE_PAD: i32 = 6;
const HOVER_LIGHT: f32 = 0.12;
/// More chips scroll.
pub const CHIP_ROWS: usize = 2;
const LOADING: &str = "Loading...";
const NO_SIZE: &str = "...";
pub const NOT_READABLE: &str = "not readable";
const REMOVE_MARK: &str = "x";
/// The controls.
pub const OPEN_FILE: &str = "Open file";
pub const IMAGE: &str = "Image";
pub const CHIP: &str = "Attachment";
pub const REMOVE: &str = "Remove";
pub const ATTACH: &str = "Attach...";

/// An attachment.
#[derive(Clone, Copy, Debug)]
pub struct File<'a> {
    pub name: &'a str,
    /// `None` for an image of the clipboard. It has no file yet.
    pub path: Option<&'a Path>,
    /// `None` while the file loads.
    pub preview: Option<&'a Preview>,
}

impl File<'_> {
    fn image(&self) -> Option<&std::sync::Arc<Pixels>> {
        match &self.preview?.content {
            Content::Image(pixels) => Some(pixels),
            Content::Text(_) | Content::Sound(_) | Content::Video(_) | Content::Note(_) => None,
        }
    }

    /// The text for the size, and false if the file is not there.
    fn size(&self) -> (String, bool) {
        match self.preview.map(|preview| preview.size) {
            None => (NO_SIZE.to_owned(), true),
            Some(Some(size)) => (size_text(size), true),
            Some(None) => (NOT_READABLE.to_owned(), false),
        }
    }
}

pub fn is_image(name: &str) -> bool {
    FileKind::of(Path::new(name)) == FileKind::Image
}

/// What the rows were made from.
#[derive(Debug, Default, PartialEq)]
struct Source {
    text: String,
    columns: usize,
    embeds: Vec<(String, Embed)>,
}

/// Draws something above the text, which scrolls with it. It has a height.
pub type Head<'a> = (i32, &'a mut dyn FnMut(&mut Ui, Rect));

/// What a document shows.
pub struct Paper<'a> {
    pub name: &'a str,
    pub id: TextId,
    pub text: &'a str,
    pub files: &'a [File<'a>],
    pub head: Option<Head<'a>>,
    /// `None` for a text without chips for its references.
    pub library: Option<Library<'a>>,
}

impl<'a> Paper<'a> {
    pub fn new(name: &'a str, id: TextId, text: &'a str, files: &'a [File<'a>]) -> Self {
        Self {
            name,
            id,
            text,
            files,
            head: None,
            library: None,
        }
    }
}

/// A text in a scroll area.
#[derive(Debug, Default)]
pub struct Document {
    source: Source,
    rows: Rows,
    /// Above the first row.
    top: i32,
    scroll: Scroll,
}

/// The size of an image in the text.
fn image_size(ui: &Ui, pixels: &Pixels, width: f32) -> (f32, f32) {
    let (wide, high) = (pixels.width as f32, pixels.height as f32);
    let b = 2.0 * ui.border as f32;
    let height = (IMAGE_ROWS * ui.line) as f32 - b;
    let scale = ui.scale.min((width - b) / wide).min(height / high);
    (
        (wide * scale).max(1.0).trunc(),
        (high * scale).max(1.0).trunc(),
    )
}

fn embed(ui: &Ui, file: &File, width: f32) -> Embed {
    if !is_image(file.name) {
        return Embed::File;
    }
    match file.image() {
        Some(pixels) => {
            let height = image_size(ui, pixels, width).1 as i32 + 2 * ui.border;
            Embed::Image {
                rows: (height as usize).div_ceil(ui.line as usize).max(1),
            }
        }
        None if file.preview.is_none() => Embed::Image { rows: 1 },
        None => Embed::File,
    }
}

impl Document {
    /// Break the text into rows. Returns the height.
    pub fn layout(
        &mut self,
        ui: &Ui,
        width: i32,
        text: &str,
        files: &[File],
        library: Option<Library>,
    ) -> i32 {
        let embeds = files.iter();
        let embeds = embeds.map(|file| (file.name.to_owned(), embed(ui, file, width as f32)));
        let source = Source {
            text: text.to_owned(),
            columns: (width / ui.cell).max(1) as usize,
            embeds: embeds.collect(),
        };
        let entry =
            library.map(|library| move |kind: Kind, number: u32| library.find(kind, number));
        let entry = entry.as_ref().map(|entry| entry as Find);
        let is_current = entry.is_none_or(|entry| self.rows.is_current(entry));
        if self.source != source || !is_current {
            let find = |name: &str| {
                let mut embeds = source.embeds.iter();
                let found = embeds.find(|(known, _)| known == name);
                found.map_or(Embed::Missing, |(_, embed)| *embed)
            };
            self.rows = markdown::document(text, source.columns, &find, entry);
            self.source = source;
        }
        let rows = &self.rows;
        // The box of a code block at an edge needs space.
        let is_code = |block: &&Block| block.kind == BlockKind::Code;
        let mut boxes = rows.blocks.iter().filter(is_code);
        let top = i32::from(boxes.clone().any(|block| block.row == 0)) * CODE_PAD;
        let bottom = i32::from(boxes.any(|block| block.row + block.rows == rows.count)) * CODE_PAD;
        self.top = top;
        rows.count as i32 * ui.line + top + bottom
    }

    /// Returns the index of the file that the user clicks.
    pub fn draw(&mut self, ui: &mut Ui, area: Rect, paper: Paper) -> Option<usize> {
        let Paper {
            name,
            id,
            text,
            files,
            head,
            library,
        } = paper;
        let above = head.as_ref().map_or(0, |(height, _)| *height);
        let content = above + self.layout(ui, ui.scroll_width(area), text, files, library);
        let view = ui.scroll_area(name, area, content, false, &mut self.scroll);
        let start = view.y as i32 - self.scroll.offset;
        if let Some((height, draw)) = head {
            let (y, height) = (start as f32, height as f32);
            draw(ui, Rect { y, height, ..view });
        }
        let clicked = self.draw_rows(ui, id, view, start + above, files, library);
        ui.end_scroll();
        clicked
    }

    /// Draw the rows of the last layout from `y` on. Only the part in `view` is visible.
    pub fn draw_rows(
        &self,
        ui: &mut Ui,
        id: TextId,
        view: Rect,
        y: i32,
        files: &[File],
        library: Option<Library>,
    ) -> Option<usize> {
        let rows = &self.rows;
        let origin = (view.x as i32, y + self.top);
        let sheet = Sheet {
            id,
            view,
            at: origin,
            right: view.right() as i32,
        };
        let marked = ui.select(rows, &sheet);
        let mut clicked = None;
        for block in &rows.blocks {
            let place = Rect::at(
                origin.0 + block.column as i32 * ui.cell,
                origin.1 + block.row as i32 * ui.line,
                block.columns as i32 * ui.cell,
                block.rows as i32 * ui.line,
            );
            let place = Rect {
                width: place.width.min(view.right() - place.x),
                ..place
            };
            if place.bottom() + CODE_PAD as f32 <= view.y
                || place.y - CODE_PAD as f32 >= view.bottom()
            {
                continue;
            }
            clicked = clicked.or(draw_block(ui, block, place, files, library, marked));
        }
        let theme = &ui.theme;
        let ink = Ink {
            text: theme.text,
            muted: theme.muted,
            strong: theme.heading,
            link: theme.border_active,
            code: theme.panel,
            rule: theme.border,
        };
        ui.draw_rows(rows, &ink, &sheet, marked);
        clicked
    }
}

/// Returns the index of its file after a click.
fn draw_block(
    ui: &mut Ui,
    block: &Block,
    place: Rect,
    files: &[File],
    library: Option<Library>,
    marked: Marked,
) -> Option<usize> {
    let index = files.iter().position(|file| file.name == block.name);
    let file = index.map(|index| &files[index]);
    match block.kind {
        BlockKind::Code => {
            let pad = CODE_PAD as f32;
            let area = Rect {
                y: place.y - pad,
                height: place.height + 2.0 * pad,
                ..place
            };
            let color = ui.theme.border;
            ui.outline(area, (ui.border / 2).max(1), color);
            None
        }
        BlockKind::Reference(reference) => {
            if let Some(library) = library {
                let is_selected = marked.has(block.row, block.column, block.columns);
                ui.reference(library.floor, reference, &block.name, place, is_selected);
            }
            None
        }
        BlockKind::File { is_start } => {
            let file = file?;
            let theme = &ui.theme;
            let (border, mut fill) = (theme.button_border, theme.button);
            if ui.hovers(place) {
                fill = fill.brightness(HOVER_LIGHT);
            }
            ui.bordered(place, border, fill);
            if is_start {
                let icon = ui.icon_area(place.x + ui.cell as f32 / 2.0, place);
                let kind = FileKind::of(Path::new(file.name)) as usize;
                ui.image(assets::Sheet::FileIcons, kind, icon);
            }
            index.filter(|_| ui.is_tapped(OPEN_FILE, file.name, place))
        }
        BlockKind::Image => {
            let file = file?;
            let Some(pixels) = file.image().cloned() else {
                let color = ui.theme.muted;
                ui.label(LOADING, place, color);
                return None;
            };
            let b = ui.border as f32;
            let (width, height) = image_size(ui, &pixels, place.width);
            let area = Rect::new(place.x, place.y, width + 2.0 * b, height + 2.0 * b);
            let color = ui.theme.border;
            ui.fill(area, color);
            ui.canvas.commands.push(Draw::Image {
                source: Rect::new(0.0, 0.0, pixels.width as f32, pixels.height as f32),
                picture: Picture::Pixels(pixels),
                target: area.shrink(b),
                tint: canvas::WHITE,
            });
            index.filter(|_| ui.is_tapped(IMAGE, file.name, area))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipAction {
    Select(usize),
    Remove(usize),
    Attach,
}

/// What the user can change at the chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipChange {
    Nothing,
    /// Each file has an `x`.
    Remove,
    /// The same, and a button adds one more file.
    RemoveAndAttach,
}

/// The scroll position of the chips, in rows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Chips {
    /// The rows that show at one time, or 0 for the usual number.
    pub rows: usize,
    first: i32,
    drag: Drag,
}

/// The place of a chip: its row, its left end and its width.
struct Slot {
    row: usize,
    x: f32,
    width: f32,
}

fn chip_columns(file: &File, change: ChipChange) -> i32 {
    let mark = if change != ChipChange::Nothing {
        1 + columns(REMOVE_MARK)
    } else {
        0
    };
    // The icon has two columns.
    5 + columns(file.name) + 1 + columns(&file.size().0) + mark
}

/// Put the parts next to each other, and begin a new row at the right end.
fn flow(widths: &[f32], width: f32) -> Vec<Slot> {
    let gap = GAP as f32;
    let (mut row, mut x) = (0, 0.0);
    let mut slots = Vec::new();
    for part in widths {
        let part = part.min(width);
        if x > 0.0 && x + part > width {
            row += 1;
            x = 0.0;
        }
        slots.push(Slot {
            row,
            x,
            width: part,
        });
        x += part + gap;
    }
    slots
}

/// The widths of all chips and of the button.
fn chip_widths(ui: &Ui, files: &[File], change: ChipChange) -> Vec<f32> {
    let mut widths: Vec<f32> = files
        .iter()
        .map(|file| (chip_columns(file, change) * ui.cell) as f32)
        .collect();
    if change == ChipChange::RemoveAndAttach {
        widths.push(ui.button_width(ATTACH) as f32);
    }
    widths
}

impl Chips {
    /// All rows are visible.
    pub fn all() -> Self {
        Self {
            rows: usize::MAX,
            ..Self::default()
        }
    }

    /// The height of all rows, with the space above them. 0 without a file and a button.
    pub fn height(ui: &Ui, width: f32, files: &[File], change: ChipChange) -> i32 {
        let slots = flow(&chip_widths(ui, files, change), width);
        let rows = slots.last().map_or(0, |slot| slot.row as i32 + 1);
        rows * (ui.button_height() + GAP)
    }

    /// Draw the files at the bottom of a space, and take their rows from it.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        space: &mut Rect,
        files: &[File],
        change: ChipChange,
    ) -> Option<ChipAction> {
        let limit = if self.rows == 0 { CHIP_ROWS } else { self.rows };
        // The button must not scroll away.
        let is_first = change == ChipChange::RemoveAndAttach && limit < CHIP_ROWS;
        let mut widths = chip_widths(ui, files, change);
        if is_first {
            widths.rotate_right(1);
        }
        let mut slots = flow(&widths, space.width);
        let mut count = slots.last()?.row + 1;
        if count > limit {
            slots = flow(&widths, space.width - LIST_BAR_SPACE as f32);
            count = slots.last()?.row + 1;
        }
        let (button, gap) = (ui.button_height(), GAP);
        let step = button + gap;
        let shown = count.min(limit) as i32;
        let height = (shown * step - gap) as f32;
        let area = Rect {
            y: space.bottom() - height,
            height,
            ..*space
        };
        space.height -= height + gap as f32;
        ui.wheel_rows(
            Rect {
                height: (shown * step) as f32,
                ..area
            },
            step,
            count,
            &mut self.first,
        );
        ui.thin_scroll(
            area,
            LIST_BAR_SPACE,
            (shown, count as i32),
            &mut self.drag,
            &mut self.first,
        );
        let mut action = None;
        for (i, slot) in slots.iter().enumerate() {
            let row = slot.row as i32 - self.first;
            if !(0..shown).contains(&row) {
                continue;
            }
            let place = Rect::new(
                area.x + slot.x,
                area.y + (row * step) as f32,
                slot.width,
                button as f32,
            );
            let index = if is_first { i.checked_sub(1) } else { Some(i) };
            let file = index.and_then(|index| Some((index, files.get(index)?)));
            let next = match file {
                Some((i, file)) => {
                    draw_chip(ui, file, place, change != ChipChange::Nothing).map(|removes| {
                        if removes {
                            ChipAction::Remove(i)
                        } else {
                            ChipAction::Select(i)
                        }
                    })
                }
                None => ui
                    .button(ATTACH, "", place, true, super::controls::ButtonKind::Plain)
                    .then_some(ChipAction::Attach),
            };
            action = action.or(next);
        }
        action
    }
}

/// Returns true for a click on its `x`, and false for a click on another part.
fn draw_chip(ui: &mut Ui, file: &File, area: Rect, can_change: bool) -> Option<bool> {
    let theme = &ui.theme;
    let (border, mut fill) = (theme.button_border, theme.button);
    let (text, muted, heading) = (theme.text, theme.muted, theme.heading);
    let danger = theme.danger_text;
    let cell = ui.cell as f32;
    let mut place = area;
    let remove = Rect {
        x: area.right() - 3.0 * cell,
        width: 3.0 * cell,
        ..area
    };
    if can_change {
        place.width -= 2.0 * cell;
    }
    if ui.hovers(area) {
        fill = fill.brightness(HOVER_LIGHT);
    }
    ui.bordered(area, border, fill);
    let icon = ui.icon_area(area.x + cell, area);
    let kind = FileKind::of(Path::new(file.name)) as usize;
    ui.image(assets::Sheet::FileIcons, kind, icon);
    let (size, is_there) = file.size();
    let size_width = columns(&size) as f32 * cell;
    let size_place = Rect {
        x: place.right() - cell - size_width,
        width: size_width,
        ..area
    };
    let name = Rect {
        x: area.x + 4.0 * cell,
        width: size_place.x - area.x - 5.0 * cell,
        ..area
    };
    ui.label(file.name, name, text);
    ui.label(&size, size_place, if is_there { muted } else { danger });
    if can_change {
        let mark = Rect {
            x: remove.x + cell,
            width: cell,
            ..area
        };
        ui.label(REMOVE_MARK, mark, heading);
        if ui.is_clicked(REMOVE, file.name, remove) {
            return Some(true);
        }
        place.width -= cell;
    }
    ui.is_clicked(CHIP, file.name, place).then_some(false)
}
