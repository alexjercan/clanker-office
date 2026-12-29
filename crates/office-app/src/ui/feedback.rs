//! The bug report: a picture of the window as it was, and a text. It becomes a ticket of the open floor.

use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{FloorApi, SettingsApi};
use office_core::ids::TicketId;
use office_core::printer::FileData;
use office_core::ticket::{ATTACHMENT_LINK, AttachmentData, NewAttachment, TicketForm, title_of};

use super::canvas::Rect;
use super::controls::ButtonKind;
use super::editor::Editor;
use super::image_viewer::draw_pixels;
use super::microphone::{Field, MIC, Voice};
use super::todos::take_row;
use super::{GAP, PAD, Ui};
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
    /// The window gives the picture of its last frame.
    pub fn open(ui: &mut Ui) -> Self {
        ui.wants_shot = true;
        // An older report can have asked for this one.
        ui.shot = None;
        let mut feedback = Self::default();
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
        floor: &dyn FloorApi,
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
        let leaves = self.draw_buttons(ui, footer, floor, voice);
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

    /// Returns true if the user cancels.
    fn draw_buttons(&mut self, ui: &mut Ui, row: Rect, floor: &dyn FloorApi, voice: Voice) -> bool {
        let is_free = self.saving.is_none();
        let place = Rect {
            width: ui.button_width(CANCEL) as f32,
            ..row
        };
        let cancels = ui.button(CANCEL, "", place, is_free, ButtonKind::Plain);
        let mut right = row.right();
        let place = ui.from_right(&mut right, row.y, SEND);
        let is_ready = is_free && !self.is_loading();
        let has_text = !self.text.trim().is_empty();
        let can_send = is_ready && voice.can_submit(ui, has_text);
        let clicked = ui.button(SEND, "", place, can_send, ButtonKind::Primary);
        if voice.submit(ui, clicked) && is_ready && has_text {
            self.problem = None;
            self.saving = Some(floor.save_ticket(None, form(&self.text, &self.shot)));
        }
        cancels || ui.accept && ui.input.pressed(Key::KEY_ESCAPE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
