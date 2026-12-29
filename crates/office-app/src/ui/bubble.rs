//! The speech bubble of an employee: a short view of the conversation on paper.

use office_core::api::{AgentView, FloorApi, SettingsApi};
use office_core::ids::AgentId;
use office_sim::map::View;
use office_sim::sim::Sim;

use super::canvas::{Color, Point, Rect, Shade, WHITE, rgb};
use super::chat::{Chat, Context, Role, Style};
use super::history::{Ink, MemoColors};
use super::paper::{INK, PAPER, PAPER_SHADE, anchor};
use super::refs::{BoxColors, ChipColors};
use super::tooltip::state_text;
use super::{FieldColors, GAP, MARGIN, PAD, Ui, columns};
use crate::input::Key;

const PANEL_COLUMNS: i32 = 66;
/// Of the window. A long question can need more.
const PANEL_HEIGHT_PART: f32 = 0.6;
const HISTORY_ROWS_MIN: i32 = 3;
const CLOSE: &str = "x";
const HOVER_LIGHT: f32 = 0.4;
const EDGE_SHADE: f32 = -0.15;

const FOLD: Color = rgb(0xc7, 0xbe, 0xae);
const SOFT_INK: Color = rgb(0x44, 0x40, 0x3c);
const FADED_INK: Color = rgb(0x78, 0x71, 0x6c);
const EMPHASIS: Color = rgb(0x9a, 0x34, 0x12);
const LINK_INK: Color = rgb(0x1d, 0x4e, 0xd8);
const FAILURE: Color = rgb(0xb9, 0x1c, 0x1c);
const AGENT_FILL: Color = rgb(0xf5, 0xf0, 0xe4);
const USER_FILL: Color = rgb(0xdb, 0xea, 0xfe);
const USER_INK: Color = rgb(0x1e, 0x3a, 0x8a);
const USER_SHADE: Color = rgb(0xbf, 0xdb, 0xfe);
const CONTROL: Color = rgb(0xef, 0xe9, 0xdc);
const GOLD: Color = rgb(0xfb, 0xbf, 0x24);

const STYLE: Style = Style {
    ink: Ink {
        text: INK,
        muted: FADED_INK,
        strong: EMPHASIS,
        link: LINK_INK,
        code: PAPER_SHADE,
        rule: FADED_INK,
    },
    user_ink: Ink {
        text: USER_INK,
        muted: FADED_INK,
        strong: USER_INK,
        link: LINK_INK,
        code: USER_SHADE,
        rule: FADED_INK,
    },
    thumb: SOFT_INK,
    agent_fill: AGENT_FILL,
    agent_border: SOFT_INK,
    user_fill: USER_FILL,
    user_border: USER_INK,
    field: WHITE,
    field_border: FADED_INK,
    field_active: INK,
    card: rgb(0xfe, 0xf3, 0xc7),
    card_border: INK,
    card_text: INK,
    card_hover: rgb(0xfd, 0xe6, 0x8a),
    card_chosen: rgb(0xfc, 0xd3, 0x4d),
    memo_in: MemoColors {
        fill: rgb(0xec, 0xfd, 0xf5),
        border: rgb(0x04, 0x78, 0x57),
        head: rgb(0xd1, 0xfa, 0xe5),
        text: rgb(0x06, 0x5f, 0x46),
    },
    memo_out: MemoColors {
        fill: rgb(0xf5, 0xf3, 0xff),
        border: rgb(0x6d, 0x28, 0xd9),
        head: rgb(0xed, 0xe9, 0xfe),
        text: rgb(0x5b, 0x21, 0xb6),
    },
    button: chat_button,
    work: false,
};

const FIELD: FieldColors = FieldColors {
    text: INK,
    muted: FADED_INK,
    disabled: FOLD,
    caret: INK,
    selection: USER_FILL,
    selection_strong: USER_SHADE,
    selected_text: INK,
};

const fn chip(border: Color, fill: Color, text: Color) -> BoxColors {
    BoxColors { border, fill, text }
}

const CHIPS: ChipColors = ChipColors {
    hovered: chip(LINK_INK, USER_FILL, USER_INK),
    plain: chip(FADED_INK, CONTROL, INK),
    active: chip(
        rgb(0xf5, 0x9e, 0x0b),
        rgb(0xfe, 0xf3, 0xc7),
        rgb(0x92, 0x40, 0x0e),
    ),
    good: chip(
        rgb(0x4a, 0xde, 0x80),
        rgb(0xdc, 0xfc, 0xe7),
        rgb(0x16, 0x65, 0x34),
    ),
    bad: chip(
        rgb(0xf8, 0x71, 0x71),
        rgb(0xfe, 0xe2, 0xe2),
        rgb(0x99, 0x1b, 0x1b),
    ),
};

fn button(ui: &mut Ui, label: &str, area: Rect, enabled: bool, fill: Color, text: Color) -> bool {
    let hover = enabled && area.contains(ui.input.mouse());
    let (b, used) = (ui.border, columns(label));
    let fill = match (enabled, hover) {
        (false, _) => CONTROL,
        (true, true) => fill.brightness(HOVER_LIGHT),
        (true, false) => fill,
    };
    let (border, text) = if enabled {
        (INK, text)
    } else {
        (FADED_INK, FADED_INK)
    };
    ui.bordered(area, border, fill);
    let (x, bottom, width) = (area.x as i32, area.bottom() as i32, area.width as i32);
    ui.fill(
        Rect::at(x + b, bottom - 2 * b, width - 2 * b, b),
        fill.brightness(EDGE_SHADE),
    );
    let at = (
        (area.x + (area.width - (used * ui.cell) as f32) / 2.0) as i32,
        (area.y + (area.height - ui.line as f32) / 2.0) as i32,
    );
    ui.text(label, at.0, at.1, used, text);
    enabled && ui.is_clicked(label, "", area)
}

fn chat_button(ui: &mut Ui, label: &str, area: Rect, enabled: bool, role: Role) -> bool {
    let (fill, text) = match role {
        Role::Plain => (CONTROL, INK),
        Role::Primary => (GOLD, INK),
        Role::Danger => (FAILURE, PAPER),
    };
    button(ui, label, area, enabled, fill, text)
}

/// The open bubble.
#[derive(Debug)]
pub struct Bubble {
    pub chat: Chat,
    pub area: Rect,
}

/// What the bubble needs of its floor.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub floor: &'a dyn FloorApi,
    pub settings: &'a dyn SettingsApi,
    pub sim: &'a Sim,
    pub view: View,
}

impl Bubble {
    pub fn open(floor: &dyn FloorApi, agent: AgentId, elapsed: f64) -> Self {
        Self {
            chat: Chat::open(floor, agent, elapsed),
            area: Rect::default(),
        }
    }

    pub fn agent(&self) -> AgentId {
        self.chat.agent
    }

    /// The row with the name moves the bubble.
    pub fn grip(&self, ui: &Ui) -> Rect {
        let pad = (PAD + ui.border + ui.paper_block()) as f32;
        Rect {
            width: self.area.width - pad - ui.button_width(CLOSE) as f32,
            height: pad + ui.button_height() as f32,
            ..self.area
        }
    }

    /// Draw the bubble at its employee, or where the user moved it. Returns false if it must close.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        agent: Option<&AgentView>,
        moved: Option<Point>,
    ) -> bool {
        let worker = place.sim.worker(self.agent());
        let (Some(worker), Some(agent)) = (worker, agent) else {
            return false;
        };
        let enabled = ui.accept;
        let escapes = enabled && ui.input.pressed(Key::KEY_ESCAPE);
        if escapes && !ui.escape_stops_recording(place.settings, false) {
            return false;
        }
        let theme = std::mem::replace(&mut ui.field, FIELD);
        let chips = std::mem::replace(&mut ui.chips, CHIPS);
        let view = place.floor.view();
        let context = Context {
            floor: place.floor,
            settings: place.settings,
            agent,
            view: &view,
        };
        self.chat.begin(ui, &context, &STYLE);

        let block = ui.paper_block();
        let (line, pad) = (ui.line, PAD + ui.border + block);
        let width = (PANEL_COLUMNS * ui.cell).min(ui.width - 2 * MARGIN);
        let inner = width - 2 * pad;
        let button_height = ui.button_height();
        let header = button_height + 2 * GAP + ui.border;
        let space = ui.height - ui.top - 2 * (MARGIN + pad) - header - GAP;
        let footer = self.chat.input_height(ui, inner, space);
        let notice_text = self.chat.notice.clone();
        let notice = notice_text
            .as_ref()
            .map_or(0, |text| ui.text_height(text, inner, None) + GAP);
        let content = self
            .chat
            .history
            .height(ui, false, &context.people(), inner);

        // The history takes the space that is left at the employee. A long question can cover the
        // employee.
        let anchor = anchor(place.view, worker);
        let fixed = 2 * pad + header + GAP + notice + footer;
        let tail = ui.paper_tail();
        let above = anchor.y as i32 - tail - MARGIN - ui.top;
        let below = ui.height - MARGIN - anchor.bottom() as i32 - tail;
        let part = (ui.height as f32 * PANEL_HEIGHT_PART) as i32;
        let space = above.max(below).min(part) - fixed;
        let minimum =
            (HISTORY_ROWS_MIN * line).min((ui.height - ui.top - 2 * MARGIN - fixed).max(0));
        let history = content.max(line).min(space).max(minimum);
        self.area = ui.paper_place(anchor, width, fixed + history);
        // Without its employee, the paper has no tail.
        let anchor = match moved {
            Some(at) => {
                (self.area.x, self.area.y) = (at.x, at.y);
                self.area
            }
            None => anchor,
        };
        ui.paper(self.area, anchor, 1.0);

        let (x, mut y) = (self.area.x as i32 + pad, self.area.y as i32 + pad);
        let close_width = ui.button_width(CLOSE);
        let right = x + inner - close_width;
        let close = Rect::at(right, y, close_width, button_height);
        let closes = button(ui, CLOSE, close, enabled, CONTROL, INK);
        let summary = &agent.summary;
        let title = format!("{} - {}", summary.name, state_text(summary));
        let title_columns = (right - GAP - x) / ui.cell;
        ui.text(&title, x, y + ui.border, title_columns, SOFT_INK);
        for dash in (x..x + inner).step_by(2 * block as usize) {
            let width = block.min(x + inner - dash);
            let at = Rect::at(dash, y + button_height + GAP, width, ui.border);
            ui.fill(at, FOLD);
        }
        y += header;
        if let Some(text) = &notice_text {
            ui.paragraph(text, (x, y + history + GAP), inner, None, FAILURE);
        }
        let areas = (
            Rect::at(x, y, inner, history),
            Rect::at(x, y + history + GAP + notice, inner, footer),
        );
        self.chat.update(ui, &context, &STYLE, areas, enabled);
        ui.field = theme;
        ui.chips = chips;
        !closes
    }
}
