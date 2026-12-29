//! The messages of a mail, the newest first. The mail window and the tickets show the same mail.

use office_core::api::FloorView;
use office_core::ids::{AgentId, FileId, MailId};
use office_core::mail::{Mail, MailAuthor, MailMessage, MailView};

use super::canvas::Rect;
use super::clock::TimeFormat;
use super::controls::Scroll;
use super::document::{ChipAction, ChipChange, Chips, Document, File};
use super::refs::Library;
use super::selection::TextId;
use super::{GAP, Ui, columns};
use crate::preview::Gallery;

/// Of the box with the face, compared with its width.
const FACE_HEIGHT: f32 = 0.9;
/// Of a name without a face.
const SHORT_NAME: usize = 3;
/// The control.
pub const MESSAGES: &str = "Messages";

/// The editor of a reply, above the messages. It scrolls with them.
pub struct Top<'a> {
    pub height: i32,
    /// The wheel is for its text field now.
    pub takes_wheel: bool,
    pub draw: &'a mut dyn FnMut(&mut Ui, Rect),
}

#[derive(Debug, Default)]
pub struct Chain {
    mail: Option<MailId>,
    scroll: Scroll,
    /// In the order of the messages of the mail.
    documents: Vec<Document>,
    gallery: Gallery,
}

/// The size of the box with a face, in two rows of text.
pub fn face_size(ui: &Ui) -> (f32, f32) {
    let width = (2 * ui.line) as f32;
    (width, (width * FACE_HEIGHT).trunc())
}

impl Ui {
    /// The face of an agent, or the start of a name if the office does not have the person.
    pub fn sender(&mut self, floor: &FloorView, agent: Option<AgentId>, name: &str, area: Rect) {
        let theme = &self.theme;
        let (border, fill, text) = (theme.border, theme.input, theme.heading);
        let b = (self.border / 2).max(1) as f32;
        self.fill(area, if agent.is_some() { border } else { text });
        self.fill(area.shrink(b), fill);
        let known = agent.and_then(|agent| floor.agent(agent));
        if let Some(agent) = known {
            self.face(agent.summary.avatar, area.shrink(b));
            return;
        }
        let short: String = name.chars().take(SHORT_NAME).collect();
        let width = (columns(&short) * self.cell) as f32;
        let place = Rect {
            x: area.x + ((area.width - width) / 2.0).trunc(),
            width,
            ..area
        };
        self.label(&short, place, text);
    }
}

/// The person that gets a message.
fn receiver(mail: &Mail, message: usize) -> &str {
    let author = |message: &MailMessage| message.author.is_inbound();
    let is_inbound = author(&mail.messages[message]);
    if is_inbound && let Some(recipient) = &mail.recipient {
        return &recipient.name;
    }
    // An agent answers the user or the tool that wrote before it.
    let mut before = mail.messages[..message].iter().rev();
    let sender = before.find(|message| author(message) != is_inbound);
    let nobody = if is_inbound {
        ""
    } else {
        MailAuthor::User.label()
    };
    sender.map_or(nobody, |message| message.author.label())
}

/// The jobs in a message are those of its author.
fn library<'a>(floor: &'a FloorView, message: &MailMessage) -> Library<'a> {
    let agent = message.author.agent();
    Library { floor, agent }
}

impl Chain {
    /// Another thread still reads a file of the last frame.
    pub fn is_loading(&self) -> bool {
        self.gallery.is_loading()
    }

    /// Show the first line again.
    pub fn go_up(&mut self) {
        self.scroll.offset = 0;
    }

    /// Returns the file of a click.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        floor: &FloorView,
        view: &MailView,
        area: Rect,
        top: Option<Top>,
    ) -> Option<FileId> {
        let mail = &view.mail;
        if self.mail != Some(mail.id) {
            *self = Self {
                mail: Some(mail.id),
                ..Self::default()
            };
        }
        let paths = view.files.iter().flatten().map(|file| file.path.as_path());
        self.gallery.show(paths, ui.clock.elapsed);
        let gallery = &self.gallery;
        let files: Vec<Vec<File>> = view
            .files
            .iter()
            .map(|files| {
                let file = files.iter().map(|file| File {
                    name: &file.name,
                    path: Some(&file.path),
                    preview: gallery.get(&file.path),
                });
                file.collect()
            })
            .collect();
        self.documents
            .resize_with(mail.messages.len(), Document::default);

        let width = ui.scroll_width(area);
        let head = face_size(ui).1 as i32 + GAP;
        let line = (ui.border / 2).max(1);
        // Of each message: the text, and all of it.
        let mut heights = Vec::with_capacity(mail.messages.len());
        for (i, message) in mail.messages.iter().enumerate() {
            let library = Some(library(floor, message));
            let text = self.documents[i].layout(ui, width, &message.body, &files[i], library);
            let chips = Chips::height(ui, width as f32, &files[i], ChipChange::Nothing);
            heights.push((text, head + text + chips + GAP + line));
        }
        let above = top.as_ref().map_or(0, |top| top.height);
        let between = GAP * (heights.len() as i32 - 1);
        let content = above + between + heights.iter().map(|(_, all)| all).sum::<i32>();
        self.scroll.yields = top.as_ref().is_some_and(|top| top.takes_wheel);
        let shown = ui.scroll_area(MESSAGES, area, content, false, &mut self.scroll);
        ui.selection
            .keep(|id| matches!(id, TextId::Mail(own, _) if own == mail.id));
        let mut y = shown.y as i32 - self.scroll.offset;
        if let Some(top) = top {
            let (y, height) = (y as f32, top.height as f32);
            (top.draw)(ui, Rect { y, height, ..shown });
        }
        y += above;
        let mut clicked = None;
        for i in (0..mail.messages.len()).rev() {
            let (text, height) = heights[i];
            let place = Rect::at(shown.x as i32, y, shown.width as i32, height);
            y += height + GAP;
            if place.bottom() <= shown.y || place.y >= shown.bottom() {
                continue;
            }
            draw_head(ui, floor, mail, i, place);
            let start = place.y as i32 + head;
            let library = Some(library(floor, &mail.messages[i]));
            let in_text = self.documents[i].draw_rows(
                ui,
                TextId::Mail(mail.id, i),
                shown,
                start,
                &files[i],
                library,
            );
            let mut space = Rect {
                height: (height - line - GAP) as f32,
                ..place
            };
            debug_assert!(space.height >= (head + text) as f32, "the text fits");
            let chip = match Chips::all().update(ui, &mut space, &files[i], ChipChange::Nothing) {
                Some(ChipAction::Select(index)) => Some(index),
                Some(ChipAction::Remove(_) | ChipAction::Attach) | None => None,
            };
            if let Some(index) = in_text.or(chip) {
                clicked = Some(view.files[i][index].file);
            }
            let color = ui.theme.border;
            let height = line as f32;
            let edge = Rect {
                y: place.bottom() - height,
                height,
                ..place
            };
            ui.fill(edge, color);
        }
        ui.end_scroll();
        clicked
    }
}

fn draw_head(ui: &mut Ui, floor: &FloorView, mail: &Mail, index: usize, area: Rect) {
    let message = &mail.messages[index];
    let author = &message.author;
    let (width, height) = face_size(ui);
    let face = Rect {
        width,
        height,
        ..area
    };
    ui.sender(floor, author.agent(), author.label(), face);
    let (heading, muted, cell) = (ui.theme.heading, ui.theme.muted, ui.cell as f32);
    let time = ui.clock.text(message.at, TimeFormat::Letter);
    let time_width = columns(&time) as f32 * cell;
    let line = Rect {
        height: ui.line as f32,
        ..area
    };
    let time_area = Rect {
        x: line.right() - time_width - cell,
        width: time_width,
        ..line
    };
    ui.label(&time, time_area, muted);
    let x = face.right() + cell;
    let name = Rect {
        x,
        width: time_area.x - cell - x,
        ..line
    };
    ui.label(author.label(), name, heading);
    let to = Rect {
        y: line.bottom(),
        width: area.right() - x,
        ..name
    };
    ui.label(&format!("to {}", receiver(mail, index)), to, muted);
}
