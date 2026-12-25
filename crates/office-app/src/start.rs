//! Provisional: open a project and switch floors. The Building Directory replaces it.

use std::path::{Path, PathBuf};

use office_core::api::{FloorEntry, OpenAnswer, OpenState};
use office_core::ids::FloorId;

use crate::ui::canvas::Rect;
use crate::ui::controls::{ButtonKind, ListState};
use crate::ui::{GAP, PAD, Ui};

const COLUMNS: i32 = 78;
const ROWS: i32 = 16;
const LABEL: &str = "ELEVATOR";
const OPEN: &str = "Open";
const VISIT: &str = "Visit";
const CLOSE_FLOOR: &str = "Close";
const CLOSE_WORKING: &str = "Stop its agents and close";
const CANCEL: &str = "Cancel";
const LIST: &str = "Floors";

/// What the user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Open(PathBuf),
    Visit(FloorId),
    /// The user agreed to stop the work of the floor if `force` is true.
    CloseFloor {
        floor: FloorId,
        force: bool,
    },
    Cancel,
}

#[derive(Debug, Default)]
pub struct Floors {
    list: ListState,
    /// This floor has work, so the user must confirm.
    pub working: Option<FloorId>,
}

fn answers(state: &OpenState) -> &'static [(&'static str, OpenAnswer)] {
    match state {
        OpenState::Opening | OpenState::Ready(_) | OpenState::Failed(_) => &[],
        OpenState::OffersImport => &[
            ("Import", OpenAnswer::Import),
            ("Start empty", OpenAnswer::StartEmpty),
        ],
        OpenState::Damaged { .. } => &[("Repair", OpenAnswer::Repair)],
        OpenState::TooManyFloors => &[("Try again", OpenAnswer::Retry)],
    }
}

fn describe(state: &OpenState) -> String {
    match state {
        OpenState::Opening | OpenState::Ready(_) => "Opening...".into(),
        OpenState::OffersImport => {
            "The first version of Clanker Office has agents, to-dos and settings of this project. \
             Import a copy of them, or start with an empty office? The old files do not change."
                .into()
        }
        OpenState::Damaged { error, repair } => {
            let mut text = format!(
                "The saved state is damaged.\n{error}\n\nA repair keeps a copy of the files, and then:"
            );
            for line in repair {
                text.push_str("\n- ");
                text.push_str(line);
            }
            text
        }
        OpenState::TooManyFloors => {
            "Too many floors are open, and all of them have work. Close a floor, then try again."
                .into()
        }
        OpenState::Failed(error) => format!("Could not open the project.\n{error}"),
    }
}

fn screen(ui: &mut Ui) -> Rect {
    let (width, height) = (COLUMNS * ui.cell + 2 * PAD, ROWS * ui.line + 2 * PAD);
    ui.case(LABEL, width, height).screen.shrink(PAD as f32)
}

fn cut(ui: &mut Ui, text: &str, x: f32, y: f32, width: f32) {
    let columns = (width as i32 / ui.cell).max(0);
    ui.text(text, x as i32, y as i32, columns, ui.theme.text);
}

/// Show why a project is not open yet. The outer `Option` is a click, the inner one is an answer or Cancel.
pub fn opening(ui: &mut Ui, path: &Path, state: &OpenState) -> Option<Option<OpenAnswer>> {
    let area = screen(ui);
    let theme = ui.theme.clone();
    cut(ui, &path.display().to_string(), area.x, area.y, area.width);
    let button_height = ui.button_height() as f32;
    let top = area.y + (2 * ui.line) as f32;
    let y = area.bottom() - button_height;
    let text = describe(state);
    let color = if matches!(state, OpenState::Failed(_) | OpenState::Damaged { .. }) {
        ui.cues.error(&text);
        theme.err_text
    } else {
        theme.text
    };
    ui.canvas.begin_clip(Rect {
        y: top,
        height: y - top - GAP as f32,
        ..area
    });
    let at = (area.x as i32, top as i32);
    ui.paragraph(&text, at, area.width as i32, None, color);
    ui.canvas.end_clip();
    let mut right = area.right();
    let mut choice = None;
    let place = ui.from_right(&mut right, y, CANCEL);
    if ui.button(CANCEL, "", place, true, ButtonKind::Plain) {
        choice = Some(None);
    }
    for (label, answer) in answers(state).iter().rev() {
        let place = ui.from_right(&mut right, y, label);
        if ui.button(label, "", place, true, ButtonKind::Primary) {
            choice = Some(Some(*answer));
        }
    }
    choice
}

impl Floors {
    /// Show the projects. `folder` is the folder that the user can open now.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        folder: &Path,
        floors: &[FloorEntry],
        active: Option<FloorId>,
    ) -> Option<Choice> {
        let area = screen(ui);
        let mut choice = None;
        let height = ui.button_height() as f32;
        let mut right = area.right();
        let is_known = floors
            .iter()
            .any(|entry| entry.path == folder && entry.live.is_some());
        let place = ui.from_right(&mut right, area.y, OPEN);
        if ui.button(OPEN, "", place, !is_known, ButtonKind::Primary) {
            choice = Some(Choice::Open(folder.to_owned()));
        }
        let text_y = area.y + (height - ui.line as f32) / 2.0;
        let path = folder.display().to_string();
        cut(ui, &path, area.x, text_y, right - area.x);

        let mut frame = area;
        frame.y += height + GAP as f32;
        frame.height -= 2.0 * (height + GAP as f32);
        let list = ui.list(frame, floors.len(), true, false, &mut self.list);
        for (i, entry) in floors.iter().enumerate().take(list.end).skip(list.first) {
            let mut row = list.row(i);
            let item = entry.floor.to_string();
            ui.list_row(row, active == Some(entry.floor));
            if entry.live.is_some() {
                let confirms = self.working == Some(entry.floor);
                let (label, kind) = if confirms {
                    (CLOSE_WORKING, ButtonKind::Danger)
                } else {
                    (CLOSE_FLOOR, ButtonKind::Plain)
                };
                let place = ui.cut_button(&mut row, label);
                if ui.button(label, &item, place, true, kind) {
                    choice = Some(Choice::CloseFloor {
                        floor: entry.floor,
                        force: confirms,
                    });
                }
            }
            let label = if entry.live.is_some() { VISIT } else { OPEN };
            let place = ui.cut_button(&mut row, label);
            if ui.button(label, &item, place, true, ButtonKind::Primary) {
                choice = Some(if entry.live.is_some() {
                    Choice::Visit(entry.floor)
                } else {
                    Choice::Open(entry.path.clone())
                });
            }
            let mut text = format!("F{}  {}", entry.floor, entry.path.display());
            if entry.live.is_some_and(|work| work.is_working()) {
                text.insert(0, '*');
            }
            let y = row.y + (row.height - ui.line as f32) / 2.0;
            cut(ui, &text, row.x + GAP as f32, y, row.width - GAP as f32);
        }
        if floors.is_empty() {
            let theme_color = ui.theme.muted;
            let (x, y) = (frame.x as i32 + PAD, frame.y as i32 + PAD);
            let empty = format!("{LIST}: none yet");
            ui.text(&empty, x, y, COLUMNS, theme_color);
        }
        if active.is_some() {
            let mut right = area.right();
            let place = ui.from_right(&mut right, area.bottom() - height, CANCEL);
            if ui.button(CANCEL, "", place, true, ButtonKind::Plain) {
                choice = Some(Choice::Cancel);
            }
        }
        choice
    }
}
