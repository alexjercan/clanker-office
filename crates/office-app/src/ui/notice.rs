//! A small computer at the bottom of the window for errors that belong to no other window.

use super::canvas::Rect;
use super::controls::{ButtonKind, Scroll};
use super::{GAP, MARGIN, PAD, Ui};

const LABEL: &str = "OFFICE NOTICE";
const BODY: &str = "Notice";
const COLUMNS: i32 = 78;
/// A longer text scrolls.
const ROWS: i32 = 6;
const COPY: &str = "Copy";
const DISMISS: &str = "Dismiss";

/// The notices that the user did not dismiss yet.
#[derive(Clone, Debug, Default)]
pub struct Notices {
    texts: Vec<String>,
    scroll: Scroll,
    /// The place of the last frame.
    pub area: Rect,
}

impl Notices {
    pub fn push(&mut self, text: String) {
        if !self.texts.contains(&text) {
            self.texts.push(text);
        }
    }

    pub fn update(&mut self, ui: &mut Ui) {
        self.area = Rect::default();
        let Some(text) = self.texts.first() else {
            return;
        };
        let (b, button) = (ui.border, ui.button_height());
        let (rim, chin) = ui.case_frame();
        let width = (COLUMNS * ui.cell).min(ui.width - 2 * MARGIN - rim);
        let frame = 2 * (b + GAP);
        let inner = ui.scroll_width(Rect::at(0, 0, width - 2 * PAD, 0));
        let content = ui.text_height(text, inner, None);
        let body = content.min(ROWS * ui.line) + frame;
        let height = body + button + 3 * PAD + chin;
        let area = Rect::at(
            (ui.width - width - rim) / 2,
            ui.height - MARGIN - height,
            width + rim,
            height,
        );
        let label = match self.texts.len() {
            1 => LABEL.to_owned(),
            count => format!("{LABEL} 1/{count}"),
        };
        let case = ui.case_at(&label, area);
        let inside = case.screen.shrink(PAD as f32);
        let frame = Rect {
            height: body as f32,
            ..inside
        };
        let view = ui.scroll_area(BODY, frame, content, false, &mut self.scroll);
        let color = ui.theme.err_text;
        let at = (view.x as i32, view.y as i32 - self.scroll.offset);
        ui.paragraph(text, at, inner, None, color);
        ui.end_scroll();
        ui.cues.error(text);

        let y = inside.bottom() - button as f32;
        let mut right = inside.right();
        let place = ui.from_right(&mut right, y, DISMISS);
        let dismissed = ui.button(DISMISS, "", place, true, ButtonKind::Primary);
        let place = ui.from_right(&mut right, y, COPY);
        if ui.button(COPY, "", place, true, ButtonKind::Plain) {
            ui.copied = Some(text.clone());
        }
        ui.scanlines(case.screen);
        self.area = area;
        if dismissed {
            self.texts.remove(0);
            if self.texts.is_empty() {
                // The banner takes this place in the next frame.
                self.area = Rect::default();
            }
            self.scroll = Scroll::default();
        }
    }
}
