//! The popups that show the last answer of an agent above its employee.

use office_core::ids::AgentId;
use office_sim::map::View;
use office_sim::sim::Sim;

use super::canvas::{Point, Rect, Shade};
use super::paper::{INK, anchor};
use super::{PAD, Ui, columns};

const COLUMNS: i32 = 32;
const ROWS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    agent: AgentId,
    area: Rect,
}

/// The popups of the last frame, in the order of the desks. A higher desk is in front.
#[derive(Clone, Debug, Default)]
pub struct Toasts {
    shown: Vec<Shown>,
}

impl Toasts {
    pub fn at(&self, point: Point) -> Option<AgentId> {
        let mut front = self.shown.iter().rev();
        front
            .find(|toast| toast.area.contains(point))
            .map(|toast| toast.agent)
    }

    pub fn areas(&self) -> impl Iterator<Item = (AgentId, Rect)> {
        self.shown.iter().map(|toast| (toast.agent, toast.area))
    }

    pub fn draw(&mut self, ui: &mut Ui, view: View, sim: &Sim) {
        let last = std::mem::take(&mut self.shown);
        let block = ui.paper_block();
        let (side, pad) = (PAD + block, PAD / 2 + block);
        for worker in sim.workers() {
            let alpha = worker.toast_alpha();
            if alpha <= 0.0 {
                continue;
            }
            let (agent, text) = (worker.info.id, &worker.toast.text);
            let width = columns(text).min(COLUMNS) * ui.cell;
            let height = ui.text_height(text, width, Some(ROWS));
            let mut anchor = anchor(view, worker);
            let mut area = ui.paper_place(anchor, width + 2 * side, height + 2 * pad);
            // The employee can walk away, but the popup must not leave the pointer of the user.
            let old = last.iter().find(|toast| toast.agent == agent);
            if let Some(old) = old.map(|toast| toast.area)
                && worker.toast.held
                && (old.width, old.height) == (area.width, area.height)
                && old != area
            {
                area = old;
                anchor = old; // Without a tail, because nobody stands there.
            }
            ui.paper(area, anchor, alpha);
            let at = (area.x as i32 + side, area.y as i32 + pad);
            ui.paragraph(text, at, width, Some(ROWS), INK.fade(alpha));
            self.shown.push(Shown { agent, area });
        }
    }
}
