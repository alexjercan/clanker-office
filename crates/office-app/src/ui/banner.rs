//! The offer to restart agents after a change of the machine tools. It does not block the room.

use office_core::api::{Command, FloorApi, FloorView};

use super::canvas::Rect;
use super::controls::ButtonKind;
use super::{MARGIN, PAD, Ui};

const LABEL: &str = "NEW TOOLS";
const COLUMNS: i32 = 60;
const RESTART: &str = "Restart";
const LATER: &str = "Not now";

/// The place of the banner in the last frame. It is empty without an offer.
#[derive(Clone, Debug, Default)]
pub struct Banner {
    pub area: Rect,
}

fn names(view: &FloorView) -> Vec<&str> {
    let agents = view.restart_offer.iter();
    agents
        .filter_map(|id| Some(view.agent(*id)?.summary.name.as_str()))
        .collect()
}

fn offer(names: &[&str]) -> Option<String> {
    let (last, first) = names.split_last()?;
    let who = if first.is_empty() {
        (*last).to_owned()
    } else {
        format!("{} and {last}", first.join(", "))
    };
    let verb = if first.is_empty() { "does" } else { "do" };
    Some(format!(
        "The tools of the machines changed. {who} {verb} not see the new tools before a restart."
    ))
}

impl Banner {
    pub fn hide(&mut self) {
        self.area = Rect::default();
    }

    /// `below` is the place of a notice at the bottom of the window. Returns an error for the user.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        floor: &dyn FloorApi,
        view: &FloorView,
        below: Rect,
    ) -> Option<String> {
        self.hide();
        let text = offer(&names(view))?;
        let (rim, chin) = ui.case_frame();
        let button = ui.button_height();
        let width = (COLUMNS * ui.cell).min(ui.width - 2 * MARGIN - rim);
        let inner = width - 2 * PAD;
        let body = ui.text_height(&text, inner, None);
        let height = body + button + 3 * PAD + chin;
        let bottom = if below.height > 0.0 {
            below.y as i32
        } else {
            ui.height
        };
        let area = Rect::at(
            (ui.width - width - rim) / 2,
            bottom - MARGIN - height,
            width + rim,
            height,
        );
        let case = ui.case_at(LABEL, area);
        let inside = case.screen.shrink(PAD as f32);
        let color = ui.theme.text;
        ui.paragraph(
            &text,
            (inside.x as i32, inside.y as i32),
            inner,
            None,
            color,
        );
        let y = inside.bottom() - button as f32;
        let mut right = inside.right();
        let place = ui.from_right(&mut right, y, RESTART);
        let restart = ui.button(RESTART, "", place, true, ButtonKind::Primary);
        let place = ui.from_right(&mut right, y, LATER);
        let later = ui.button(LATER, "", place, true, ButtonKind::Plain);
        ui.scanlines(case.screen);
        self.area = area;
        let command = match (restart, later) {
            (true, _) => Command::RestartAgents,
            (_, true) => Command::DismissRestart,
            _ => return None,
        };
        floor.execute(command).err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offer_names_the_agents() {
        assert_eq!(offer(&[]), None);
        assert!(offer(&["Ada"]).unwrap().contains(" Ada does not"));
        let text = offer(&["Ada", "Bob", "Cleo"]).unwrap();
        assert!(text.contains(" Ada, Bob and Cleo do not"), "{text}");
    }
}
