//! The printer: all files that got into the office, with a preview of one of them.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{Command, FileChange};
use office_core::ids::{FileId, MailId, TicketId, TodoId};
use office_core::mail::{MailAuthor, MailView};
use office_core::printer::{FileData, FileView, NewFile, PrinterView};

use super::canvas::Rect;
use super::clock::TimeFormat;
use super::command::is_narrow;
use super::composer::PASTED_NAME;
use super::computer::Place;
use super::controls::{ButtonKind, LIST_BAR_SPACE, ListState};
use super::document::{Document, NOT_READABLE, Paper};
use super::editor::Editor;
use super::image_viewer::{self, ImageViewer};
use super::player::{self, Player};
use super::prop::{Frame, Go, Message, draw_back};
use super::refs::Reference;
use super::scroll::Drag;
use super::selection::TextId;
use super::tickets::draw_facts;
use super::todos::{self, take_row};
use super::video_viewer::{self, VideoViewer};
use super::{GAP, Ui, columns};
use crate::assets::Sheet;
use crate::preview::{Content, FileKind, Preview, Previewer, is_markdown, size_text};

/// Of the lists of the server rack and of a machine.
pub const LIST_PERCENT: f32 = 52.0;
pub const OWNER_COLUMNS: i32 = 8;
/// The columns of a short time.
pub const TIME_COLUMNS: i32 = 6;
const FILES_PERCENT: f32 = 48.0;
/// With less columns, the window shows the list or the file.
const WIDE_COLUMNS: i32 = 76;
const TO_FILES: &str = "Files";
/// The number of a ticket.
const TICKET_COLUMNS: i32 = 5;
const LEADING: i32 = 7;
/// The most columns for the name of a source in a list, also as a part of the row.
const NAME_COLUMNS: i32 = 12;
const NAME_PART: i32 = 5;
const NAME_ROWS: usize = 2;
/// More tickets and mails scroll.
const USE_ROWS: usize = 3;
const OPEN: &str = "Open";
/// The button has a picture in place of these names.
const VIEW_IMAGE: &str = "View image";
const VIEW_VIDEO: &str = "View video";
const VIEW_COLUMNS: i32 = 4;
const COPY_PATH: &str = "Copy path";
const COPIED: &str = "Copied the path.";
const KEEP: &str = "Keep";
/// `Keep` would have two meanings in the question.
const CANCEL: &str = "Cancel";
pub const EMPTY: &str = "The printer is empty.";
const GONE: &str = "This file is not in the printer any more.";
const NOT_ADDED: &str = "The files are not saved, because the office stopped the work.";
const LOADING: &str = "Loading...";
const PREVIEW: &str = "Preview";
const FROM: &str = "From";
const SIZE: &str = "Size";
const UNTIL: &str = "Until";
const USED_IN: &str = "Used in";
const NEXT_USE: &str = ", ";
const MAIL: &str = "Mail";
/// A row of the list.
pub const FILE: &str = "File";

type Adding = Receiver<Result<Vec<FileId>, String>>;

/// What the window shows. It comes back when the user goes back to the window.
#[derive(Debug, Default)]
pub struct View {
    /// `None` is the first file of the list.
    selected: Option<FileId>,
    /// In a narrow window, the file has the complete page.
    is_open: bool,
    list: ListState,
    uses: Uses,
    viewer: Editor,
    document: Document,
    player: Player,
    previewer: Previewer,
    /// The selected image or video covers the window.
    large: Option<Large>,
}

#[derive(Debug)]
enum Large {
    Image(Box<ImageViewer>),
    Video(Box<VideoViewer>),
}

impl View {
    pub fn file(&self) -> Option<FileId> {
        self.selected
    }
}

/// The state of the printer window.
#[derive(Debug, Default)]
pub struct Files {
    view: View,
    confirms_delete: bool,
    /// New files of the user. The engine copies them.
    adding: Vec<Adding>,
}

/// The scroll position of the tickets and the mails of a file, in rows.
#[derive(Debug, Default)]
struct Uses {
    first: i32,
    drag: Drag,
}

/// A ticket or a mail with the selected file.
struct Use {
    go: Go,
    link: String,
    title: String,
    row: usize,
    x: f32,
    width: f32,
}

impl Files {
    /// The window opens. It shows the newest file.
    pub fn open(&mut self) {
        self.view.player = Player::default();
        self.view.large = None;
        self.view.is_open = false;
        self.select(None);
    }

    pub fn show(&mut self, file: FileId) {
        self.view.player = Player::default();
        self.view.large = None;
        self.select(Some(file));
        self.view.is_open = true;
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// Another window opens. An open question is then answered with no.
    pub fn leave(&mut self) -> View {
        self.confirms_delete = false;
        self.view.player = Player::default();
        self.view.large = None;
        let next = View {
            selected: self.view.selected,
            list: self.view.list,
            ..View::default()
        };
        std::mem::replace(&mut self.view, next)
    }

    /// The user goes back. A file that is gone is not an error here.
    pub fn restore(&mut self, view: View, printer: &PrinterView) {
        self.view = view;
        let file = self.view.selected;
        if file.is_some_and(|file| printer.get(file).is_none()) {
            self.select(None);
        }
    }

    fn select(&mut self, file: Option<FileId>) {
        if self.view.selected != file {
            self.view.selected = file;
            self.view.uses = Uses::default();
            self.view.viewer = Editor::default();
            self.view.document = Document::default();
            self.view.player = Player::default();
            self.view.large = None;
        }
        self.confirms_delete = false;
    }

    /// Escape answers an open question first, or closes the large image or video, or goes back to the list of a
    /// narrow window. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        std::mem::take(&mut self.confirms_delete)
            || self.close_viewer()
            || std::mem::take(&mut self.view.is_open)
    }

    /// The user does not see the window any more.
    pub fn pause(&mut self) {
        self.view.player.pause();
        if let Some(Large::Video(video)) = &mut self.view.large {
            video.pause();
        }
    }

    pub fn close_viewer(&mut self) -> bool {
        self.view.large.take().is_some()
    }

    /// An image or a video covers the window. It closes if its file is gone.
    pub fn shows_viewer(&mut self, printer: &PrinterView) -> bool {
        let is_there = self
            .view
            .selected
            .is_some_and(|id| printer.get(id).is_some());
        let preview = self.view.previewer.preview();
        let is_readable = preview.is_some_and(|preview| {
            matches!(
                (&self.view.large, &preview.content),
                (Some(Large::Image(_)), Content::Image(_))
                    | (Some(Large::Video(_)), Content::Video(_))
            )
        });
        if !is_there || !is_readable {
            self.view.large = None;
        }
        self.view.large.is_some()
    }

    /// The pictures of a video change.
    pub fn is_moving(&self) -> bool {
        matches!(&self.view.large, Some(Large::Video(video)) if video.is_moving())
    }

    pub fn is_loading(&self) -> bool {
        let is_large_loading = match &self.view.large {
            Some(Large::Image(image)) => image.is_loading(),
            Some(Large::Video(video)) => video.is_loading(),
            None => false,
        };
        self.view.previewer.is_loading() || is_large_loading || !self.adding.is_empty()
    }

    /// The first visible row of the preview.
    pub fn scroll(&self) -> usize {
        self.view.viewer.top
    }

    /// The page has no row of buttons. Its first row can be beside the button that closes the window.
    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            go,
            ..
        } = frame;
        self.finish(message);
        // A new file can be newer than the view of this frame.
        let floor = place.floor.view();
        let place = &Place {
            view: &floor,
            ..*place
        };
        self.take_new(ui, place, message);
        if let Some(large) = &mut self.view.large {
            let selected = self.view.selected.and_then(|id| floor.printer.get(id));
            if let Some(view) = selected
                && let Some(preview) = self.view.previewer.show(&view.path, ui.clock.elapsed)
            {
                let areas = (header, body);
                let (name, path) = (&view.file.name, &view.path);
                match large {
                    Large::Image(image) => image.update(ui, name, path, preview, areas),
                    Large::Video(video) => video.update(ui, name, path, preview, areas, message),
                }
            }
            return;
        }
        let files = floor.printer.newest();
        if is_narrow(ui, body, WIDE_COLUMNS) {
            let reply = &mut Reply { message, go };
            self.draw_narrow(ui, place, &files, (header, body), reply);
            return;
        }
        self.view.is_open = false;
        let left = Rect {
            width: (body.width * FILES_PERCENT / 100.0).trunc(),
            ..body
        };
        let index = self.draw_list(ui, &files, left, message);
        let Some(index) = index else { return };
        let x = left.right() + (2 * GAP) as f32;
        let area = Rect::new(x, body.y, body.right() - x, body.height);
        let title = Rect {
            width: if header.y < body.y {
                area.width
            } else {
                header.right() - x
            },
            height: header.height,
            ..area
        };
        let reply = &mut Reply { message, go };
        self.draw_file(ui, place, &files, index, (Some(title), area), reply);
    }

    /// The list, or the open file with a button to the list.
    fn draw_narrow(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        files: &[&FileView],
        (mut header, body): (Rect, Rect),
        reply: &mut Reply,
    ) {
        // The button that closes the window is at the right end of the header.
        let top = body.y.max(header.bottom() + GAP as f32);
        let page = Rect::new(body.x, top, body.width, body.bottom() - top);
        let selected = self.view.selected;
        let open = files.iter().position(|view| Some(view.file.id) == selected);
        let Some(index) = open.filter(|_| self.view.is_open) else {
            self.view.is_open = false;
            // The list has the keys, not the hidden text.
            self.view.viewer.focused = false;
            // Nothing shows the preview, so nothing would take its answer.
            self.view.previewer = Previewer::default();
            self.draw_list(ui, files, page, reply.message);
            return;
        };
        if draw_back(ui, TO_FILES, &mut header) {
            self.view.is_open = false;
            self.confirms_delete = false;
        }
        let color = ui.theme.heading;
        ui.label(&files[index].file.name, header, color);
        self.draw_file(ui, place, files, index, (None, page), reply);
    }

    fn finish(&mut self, message: &mut Message) {
        let mut added = None;
        self.adding.retain(|adding| match adding.try_recv() {
            Ok(Ok(files)) => {
                added = files.last().copied().or(added);
                message.clear();
                false
            }
            Ok(Err(error)) => {
                message.error(error);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                message.error(NOT_ADDED);
                false
            }
        });
        if added.is_some() {
            self.select(added);
        }
    }

    /// The files of a drop, and an image of the clipboard.
    fn take_new(&mut self, ui: &mut Ui, place: &Place, message: &mut Message) {
        if !ui.accept {
            return;
        }
        ui.takes_images = true;
        let files: Vec<PathBuf> = ui.input.take_files();
        let image = ui.pasted.take().map(|image| NewFile {
            name: PASTED_NAME.to_owned(),
            data: FileData::Bytes(image.png),
        });
        let files = files.into_iter().map(NewFile::from_path);
        let new: Vec<NewFile> = files.chain(image).collect();
        if !new.is_empty() {
            message.clear();
            self.adding.push(place.floor.add_files(new));
        }
    }

    /// Returns the index of the selected file.
    fn draw_list(
        &mut self,
        ui: &mut Ui,
        files: &[&FileView],
        area: Rect,
        message: &mut Message,
    ) -> Option<usize> {
        let position = |id: FileId| files.iter().position(|view| view.file.id == id);
        let selected = self.view.selected.and_then(position);
        if self.view.selected.is_some() && selected.is_none() {
            message.error(GONE);
        }
        self.view.list.selected = selected.or((!files.is_empty()).then_some(0));
        let keys = !self.view.viewer.focused;
        let mut next = draw_files(ui, files, area, keys, &mut self.view.list);
        let clicked = next.is_some();
        next = next.or(self.view.list.selected);
        let id = next.map(|index| files[index].file.id);
        if id != self.view.selected {
            // The reason must stay visible.
            if selected.is_some() {
                message.clear();
            }
            self.select(id);
        }
        // A wide window forgets it in the next frame.
        self.view.is_open = clicked;
        next
    }

    /// Without a place for the title, the caller drew it.
    fn draw_file(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        files: &[&FileView],
        index: usize,
        (title, area): (Option<Rect>, Rect),
        reply: &mut Reply,
    ) {
        let view = files[index];
        let file = &view.file;
        let gap = GAP as f32;
        let preview = self.view.previewer.show(&view.path, ui.clock.elapsed);

        let mut space = area;
        if let Some(title) = title {
            let color = ui.theme.heading;
            let width = title.width as i32;
            let height = ui.text_height(&file.name, width, Some(NAME_ROWS)) as f32;
            let row = take_row(&mut space, height.max(title.height), gap);
            let y = row.y + ((title.height - height) / 2.0).max(0.0).trunc();
            let at = (row.x as i32, y as i32);
            ui.paragraph(&file.name, at, width, Some(NAME_ROWS), color);
        }

        let added = ui.clock.text(file.at, TimeFormat::Day);
        let mut facts = vec![
            (
                FROM,
                format!("{}, {added}", file.owner.label()),
                String::new(),
            ),
            (SIZE, size_fact(file.size, preview), String::new()),
        ];
        if view.is_used() {
            facts.push((USED_IN, String::new(), String::new()));
        } else if let Some(end) = file.expires_at() {
            facts.push((UNTIL, ui.clock.text(end, TimeFormat::Day), String::new()));
        }
        let indent = draw_facts(ui, &mut space, &facts);
        if view.is_used() {
            let line = ui.line as f32;
            let row = Rect {
                x: space.x + indent,
                y: space.y - gap - line,
                width: space.width - indent,
                height: line,
            };
            let (used, go) = self.view.uses.update(ui, place, view, row);
            space.y += used - line;
            space.height -= used - line;
            *reply.go = go.or(*reply.go);
        }

        let button = ui.button_height() as f32;
        let buttons = Rect {
            y: area.bottom() - button,
            height: button,
            ..area
        };
        space.height = (space.height - button - gap).max(0.0);
        let mut opens_viewer = draw_preview(
            ui,
            view,
            preview,
            Viewers {
                text: &mut self.view.viewer,
                document: &mut self.view.document,
                player: &mut self.view.player,
            },
            space,
        );
        let is_there = preview.is_some_and(|preview| preview.size.is_some());
        let viewer = match preview.map(|preview| &preview.content) {
            Some(Content::Image(_)) => Some(VIEW_IMAGE),
            Some(Content::Video(_)) => Some(VIEW_VIDEO),
            Some(_) => None,
            None => match FileKind::of(Path::new(&file.name)) {
                FileKind::Image => Some(VIEW_IMAGE),
                FileKind::Video => Some(VIEW_VIDEO),
                _ => None,
            },
        };
        let video = preview.and_then(|preview| match &preview.content {
            Content::Video(video) => Some(video.clone()),
            _ => None,
        });
        let open = Opens { is_there, viewer };
        opens_viewer |= self.draw_buttons(ui, place, files, index, buttons, open, reply.message);
        if opens_viewer {
            reply.message.clear();
            self.confirms_delete = false;
            self.view.large = Some(match video {
                Some(video) => Large::Video(Box::new(VideoViewer::new(&view.path, &video))),
                None => Large::Image(Box::default()),
            });
        }
    }

    /// Returns true if the image or the video must cover the window.
    #[expect(clippy::too_many_arguments, reason = "the parts of one row")]
    fn draw_buttons(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        files: &[&FileView],
        index: usize,
        row: Rect,
        open: Opens,
        message: &mut Message,
    ) -> bool {
        let view = files[index];
        let (id, name) = (view.file.id, &view.file.name);
        let is_free = !view.is_used();
        // A ticket or a mail can use the file since the question.
        self.confirms_delete &= is_free;
        let mut right = row.right();
        if self.confirms_delete {
            let answer = todos::ask_delete(ui, row, &format!("Delete {name}?"), CANCEL);
            if answer == Some(false) {
                self.confirms_delete = false;
            }
            let confirmed = answer == Some(true);

            let change = Command::File(FileChange::Delete { file: id });
            if confirmed && message.execute(place, change).is_some() {
                let next = files.get(index + 1).or(files[..index].last());
                self.select(next.map(|view| view.file.id));
                self.view.is_open = false;
            }
            return false;
        }
        let mut left = row.x;
        if is_free {
            let width = ui.button_width(todos::DELETE) as f32;
            let area = Rect { width, ..row };
            if ui.button(todos::DELETE, "", area, true, ButtonKind::Danger) {
                self.confirms_delete = true;
            }
            left = area.right() + GAP as f32;
        }
        let area = Rect {
            x: left,
            width: ui.button_width(COPY_PATH) as f32,
            ..row
        };
        if ui.button(COPY_PATH, "", area, true, ButtonKind::Plain) {
            ui.copied = Some(view.path.to_string_lossy().into_owned());
            message.done(COPIED);
        }
        let copy_end = area.right();
        let mut opens_viewer = false;
        if let Some(name) = open.viewer {
            let width = (VIEW_COLUMNS * ui.cell) as f32;
            let area = Rect::new(right - width, row.y, width, row.height);
            right = area.x - GAP as f32;
            opens_viewer = ui.expand_button(name, area, open.is_there, ButtonKind::Primary);
        }
        // Another program can also play the sound of a video. The large video has this button, too, so a short
        // row leaves it out.
        let keep = if is_free {
            ui.button_width(KEEP) + GAP
        } else {
            0
        };
        let others = (ui.button_width(OPEN) + GAP + keep) as f32;
        let opens_outside = match open.viewer {
            None => true,
            Some(name) => name == VIEW_VIDEO && right - others >= copy_end,
        };
        if opens_outside {
            let kind = match open.viewer {
                Some(_) => ButtonKind::Plain,
                None => ButtonKind::Primary,
            };
            let area = ui.from_right(&mut right, row.y, OPEN);
            if ui.button(OPEN, "", area, open.is_there, kind) {
                // An error comes later as a notice.
                ui.opened = Some(view.path.clone());
                message.clear();
            }
        }
        if is_free {
            let kept = view.file.kept;
            let kind = if kept {
                ButtonKind::Primary
            } else {
                ButtonKind::Plain
            };
            let area = ui.from_right(&mut right, row.y, KEEP);
            if ui.button(KEEP, "", area, true, kind) {
                let change = FileChange::Keep {
                    file: id,
                    kept: !kept,
                };
                message.execute(place, Command::File(change));
            }
        }
        opens_viewer
    }
}

/// What the last button does.
struct Opens {
    is_there: bool,
    /// The button for a file that the window shows itself. The desktop opens the other files.
    viewer: Option<&'static str>,
}

/// The user knows a mail by its sender, or by the agent that got it.
fn mail_label(view: Option<&MailView>) -> String {
    let Some(mail) = view.map(|view| &view.mail) else {
        return MAIL.to_owned();
    };
    if let Some(recipient) = &mail.recipient {
        return match &mail.messages[0].author {
            MailAuthor::External(name) => format!("{MAIL} from {name}"),
            _ => format!("{MAIL} to {}", recipient.name),
        };
    }
    let agent = mail.agent();
    agent.map_or_else(
        || MAIL.to_owned(),
        |(_, name)| format!("{MAIL} from {name}"),
    )
}

/// What the page changes outside of the file.
struct Reply<'a> {
    message: &'a mut Message,
    go: &'a mut Option<Go>,
}

/// The pixels of an image or a video, the length of a video, the bytes, and the facts of a sound.
fn size_fact(size: u64, preview: Option<&Preview>) -> String {
    let size = size_text(size);
    let Some(preview) = preview else {
        return size;
    };
    if preview.size.is_none() {
        return NOT_READABLE.to_owned();
    }
    if let Content::Sound(wave) = &preview.content {
        return format!("{size}, {}", player::facts(wave));
    }
    if let Content::Video(video) = &preview.content {
        let length = video
            .duration_secs
            .map(|all| player::length_text(all as f32));
        let length = length.map_or(String::new(), |length| format!("{length}, "));
        return format!("{} x {}, {length}{size}", video.width, video.height);
    }
    match preview.dimensions {
        Some((width, height)) => format!("{width} x {height}, {size}"),
        None if preview.truncated => format!("{size}, only the start is visible"),
        None => size,
    }
}

impl Uses {
    /// Draw the tickets, the to-dos and the mails, and begin a new row if the next one does not fit. `row` is the first
    /// row. Returns the used height, and the window of a click.
    fn update(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &FileView,
        row: Rect,
    ) -> (f32, Option<Go>) {
        let cell = ui.cell as f32;
        let ticket = |id: &TicketId| {
            let known = place.view.tickets.get(*id);
            let title = known.map_or("", |view| view.ticket.title.as_str());
            (Go::Ticket(*id), format!("#{id}"), title.to_owned())
        };
        let todo = |id: &TodoId| {
            let known = place.view.todos.get(*id);
            let title = known.map_or("", |todo| todo.record.title.as_str());
            let label = Reference::Todo(*id).label();
            (Go::Whiteboard(*id), label, title.to_owned())
        };
        let mail = |id: &MailId| {
            let known = place.view.mails.get(*id);
            (Go::Mail(*id), mail_label(known), String::new())
        };
        let tickets = view.tickets.iter().map(ticket);
        let todos = view.todos.iter().map(todo);
        let mails = view.mails.iter().map(mail);
        let parts: Vec<(Go, String, String)> = tickets.chain(todos).chain(mails).collect();
        let flow = |width: f32| {
            let (mut line, mut x) = (0, 0.0);
            let uses = parts.iter().enumerate().map(|(i, (go, link, title))| {
                let sign = if i + 1 < parts.len() {
                    columns(NEXT_USE)
                } else {
                    0
                };
                let space = i32::from(!title.is_empty());
                let all = (columns(link) + space + columns(title)) as f32 * cell;
                let sign = sign as f32 * cell;
                if x > 0.0 && x + all + sign > width {
                    line += 1;
                    x = 0.0;
                }
                let part = Use {
                    go: *go,
                    link: link.clone(),
                    title: title.clone(),
                    row: line,
                    x,
                    width: all.min(width - x - sign),
                };
                x += part.width + sign;
                part
            });
            uses.collect::<Vec<Use>>()
        };
        let rows = |uses: &[Use]| uses.last().map_or(1, |part| part.row + 1);
        let mut uses = flow(row.width);
        if rows(&uses) > USE_ROWS {
            uses = flow(row.width - LIST_BAR_SPACE as f32);
        }
        let count = rows(&uses);
        let shown = count.min(USE_ROWS) as i32;
        let area = Rect {
            height: (shown * ui.line) as f32,
            ..row
        };
        ui.wheel_rows(area, ui.line, count, &mut self.first);
        let size = (shown, count as i32);
        ui.thin_scroll(area, LIST_BAR_SPACE, size, &mut self.drag, &mut self.first);
        let mut clicked = None;
        for (i, part) in uses.iter().enumerate() {
            let line = part.row as i32 - self.first;
            if !(0..shown).contains(&line) {
                continue;
            }
            let at = Rect {
                x: row.x + part.x,
                y: row.y + (line * ui.line) as f32,
                width: part.width,
                ..row
            };
            let link = Rect {
                width: (columns(&part.link) as f32 * cell).min(at.width),
                ..at
            };
            let (text, hover) = (ui.theme.text, ui.hovers(at));
            ui.draw_link(&part.link, link, hover);
            let title = Rect {
                x: link.right() + cell,
                width: at.right() - link.right() - cell,
                ..at
            };
            ui.label(&part.title, title, text);
            if i + 1 < uses.len() {
                let sign = Rect {
                    x: at.right(),
                    width: columns(NEXT_USE) as f32 * cell,
                    ..at
                };
                ui.label(NEXT_USE, sign, text);
            }
            if ui.is_clicked(USED_IN, &part.link, at) {
                clicked = Some(part.go);
            }
        }
        (area.height, clicked)
    }
}

/// The states of the previews.
struct Viewers<'a> {
    text: &'a mut Editor,
    document: &'a mut Document,
    player: &'a mut Player,
}

/// Returns true for a click on an image or a video.
fn draw_preview(
    ui: &mut Ui,
    view: &FileView,
    preview: Option<&Preview>,
    viewers: Viewers,
    area: Rect,
) -> bool {
    let inside = area.shrink((ui.border + GAP) as f32);
    let note = match preview.map(|preview| &preview.content) {
        None => LOADING,
        Some(Content::Note(note)) => note,
        Some(Content::Text(text)) if is_markdown(Path::new(&view.file.name)) => {
            let paper = Paper::new(PREVIEW, TextId::File(view.file.id), text, &[]);
            viewers.document.draw(ui, area, paper);
            return false;
        }
        Some(Content::Text(text)) => {
            ui.viewer(PREVIEW, viewers.text, text, area, None);
            return false;
        }
        Some(Content::Sound(wave)) => {
            viewers.player.draw(ui, &view.path, wave, area);
            return false;
        }
        Some(
            Content::Image(pixels)
            | Content::Video(crate::video::VideoPreview { poster: pixels, .. }),
        ) => {
            ui.sunken(area, false);
            let (width, height) = (pixels.width as f32, pixels.height as f32);
            let scale = ui
                .scale
                .min(inside.width / width)
                .min(inside.height / height)
                .max(0.0);
            let (wide, high) = (width * scale, height * scale);
            let target = Rect::new(
                inside.x + (((inside.width - wide) as i32) / 2) as f32,
                inside.y + (((inside.height - high) as i32) / 2) as f32,
                wide,
                high,
            );
            image_viewer::draw_pixels(ui, pixels, target);
            let is_video = matches!(preview.map(|it| &it.content), Some(Content::Video(_)));
            let name = if is_video {
                video_viewer::draw_sign(ui, target);
                video_viewer::VIDEO
            } else {
                image_viewer::IMAGE
            };
            return ui.is_clicked(name, "", target);
        }
    };
    ui.sunken(area, false);
    let color = ui.theme.muted;
    let rows = (inside.height as i32 / ui.line).max(0) as usize;
    if rows > 0 {
        ui.paragraph(
            note,
            (inside.x as i32, inside.y as i32),
            inside.width as i32,
            Some(rows),
            color,
        );
    }
    false
}

/// A list of files. Returns the row of a click.
pub fn draw_files(
    ui: &mut Ui,
    files: &[&FileView],
    area: Rect,
    keys: bool,
    state: &mut ListState,
) -> Option<usize> {
    let height = ui.line + LEADING;
    let list = ui.high_list(area, files.len(), height, keys, state);
    if files.is_empty() {
        let mut row = list.row(0);
        row.x += ui.cell as f32;
        let color = ui.theme.muted;
        ui.label(EMPTY, row, color);
    }
    let names = files.iter().map(|view| view.file.owner.label());
    let owner = name_columns(ui, area, names, OWNER_COLUMNS);
    let mut clicked = None;
    for (i, view) in files.iter().enumerate().take(list.end).skip(list.first) {
        let row = list.row(i);
        draw_row(ui, view, row, owner, state.selected == Some(i));
        if ui.is_clicked(FILE, &view.file.name, row) {
            clicked = Some(i);
        }
    }
    clicked
}

/// The columns for the longest name of a list. A narrow list keeps `least`.
pub fn name_columns<'a>(
    ui: &Ui,
    list: Rect,
    names: impl Iterator<Item = &'a str>,
    least: i32,
) -> i32 {
    let most = NAME_COLUMNS.min(list.width as i32 / ui.cell / NAME_PART);
    names.map(columns).max().unwrap_or(0).min(most).max(least)
}

fn draw_row(ui: &mut Ui, view: &FileView, row: Rect, owner_columns: i32, is_selected: bool) {
    let cell = ui.cell as f32;
    ui.list_row(row, is_selected);
    let icon = ui.icon_area(row.x + cell, row);
    let kind = FileKind::of(Path::new(&view.file.name)) as usize;
    ui.image(Sheet::FileIcons, kind, icon);
    let left = icon.right() + cell;
    let mut rest = Rect {
        x: left,
        width: row.right() - cell - left,
        ..row
    };
    let mut cut = |columns: i32| {
        let width = columns as f32 * cell;
        rest.width -= width + cell;
        Rect {
            x: rest.right() + cell,
            width,
            ..rest
        }
    };
    let time = ui.clock.text(view.file.at, TimeFormat::Short);
    let mut at = cut(TIME_COLUMNS);
    let owner = cut(owner_columns);
    let number = cut(TICKET_COLUMNS);
    let shift = (TIME_COLUMNS - columns(&time)).max(0) as f32 * cell;
    at.x += shift;
    at.width -= shift;
    let theme = &ui.theme;
    let strong = theme.accent_text;
    let (color, second) = if is_selected {
        (strong, strong)
    } else {
        (theme.text, theme.muted)
    };
    ui.label(&view.file.name, rest, color);
    if let Some(ticket) = view.tickets.last() {
        ui.label(&format!("#{ticket}"), number, strong);
    }
    ui.label(view.file.owner.label(), owner, second);
    ui.label(&time, at, second);
}
