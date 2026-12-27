//! The computer of a desk: the conversation, the settings of the agent, and the form for a new agent.
use office_core::agent::{AgentSummary, Desk, ProcessState};
use office_core::api::{AgentView, Command, FloorApi, FloorView, SettingsApi};
use office_core::ids::{AgentId, TodoId};
use office_core::theme::ThemeColors;

use super::canvas::{Color, Rect};
use super::chat::{Chat, Context, Role, Style};
use super::controls::{ButtonKind, FIELD_PAD};
use super::form::{Form, Source};
use super::history::{Ink, MemoColors};
use super::microphone::{Field, Voice};
use super::prop::{Go, draw_back};
use super::tooltip::{return_text, state_text};
use super::work::Work;
use super::{GAP, Ui, columns};
use crate::input::Key;

/// The largest size in text cells.
const SCREEN_COLUMNS: i32 = 116;
const SCREEN_ROWS: i32 = 27;
/// One block of the context bar.
const CONTEXT_BLOCK: i32 = 8;
const CONTEXT_LABEL_COLUMNS: i32 = 8;
const CONTEXT_HIGH: f64 = 90.0;
const CONTEXT_WARNING: f64 = 70.0;
/// Between Keep and the last button. A wrong click removes an agent.
const FIRE_GAP_COLUMNS: i32 = 12;

const CLOSE: &str = "X";
const ACTIVITY: &str = "Activity";
const WORK: &str = "Work";
const SETTINGS: &str = "Settings";
const RETURN: &str = "Return";
const HIRE: &str = "Hire";
const SAVE: &str = "Save";
const FIRE: &str = "Fire...";
const KEEP: &str = "Keep";
const YES_FIRE: &str = "Yes, fire";
const SAVED: &str = "Saved.";
const HIRE_TITLE: &str = "Hire an agent";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Activity,
    Work,
    Settings,
}

impl Page {
    const fn label(self) -> &'static str {
        match self {
            Self::Activity => ACTIVITY,
            Self::Work => WORK,
            Self::Settings => SETTINGS,
        }
    }
}

#[derive(Clone, Debug)]
struct Notice {
    text: String,
    good: bool,
}

/// What the computer needs of its floor.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub floor: &'a dyn FloorApi,
    pub settings: &'a dyn SettingsApi,
    pub view: &'a FloorView,
}

impl<'a> Place<'a> {
    fn source(&self) -> Source<'a> {
        Source {
            floor: self.view,
            settings: self.settings,
        }
    }

    fn agent_at(&self, desk: Desk) -> Option<&'a AgentView> {
        let mut agents = self.view.agents.iter();
        agents.find(|agent| agent.summary.desk == desk)
    }
}

/// The conversation looks like the rest of the computer.
fn chat_style(theme: &ThemeColors) -> Style {
    Style {
        ink: Ink {
            text: theme.text,
            muted: theme.muted,
            strong: theme.heading,
            link: theme.border_active,
            code: theme.screen,
            rule: theme.border,
        },
        user_ink: Ink {
            text: theme.accent_text,
            muted: theme.muted,
            strong: theme.accent_text,
            link: theme.border_active,
            code: theme.screen,
            rule: theme.border,
        },
        thumb: theme.border,
        agent_fill: theme.panel,
        agent_border: theme.border,
        user_fill: theme.accent,
        user_border: theme.accent_border,
        field: theme.input,
        field_border: theme.border,
        field_active: theme.border_active,
        card: theme.panel,
        card_border: theme.accent_border,
        card_text: theme.text,
        card_hover: theme.button,
        card_chosen: theme.accent,
        memo_in: MemoColors {
            fill: theme.memo_in,
            border: theme.memo_in_border,
            head: theme.memo_in_head,
            text: theme.memo_in_text,
        },
        memo_out: MemoColors {
            fill: theme.memo_out,
            border: theme.memo_out_border,
            head: theme.memo_out_head,
            text: theme.memo_out_text,
        },
        button: chat_button,
        work: true,
    }
}

fn chat_button(ui: &mut Ui, label: &str, area: Rect, enabled: bool, role: Role) -> bool {
    let kind = match role {
        Role::Plain => ButtonKind::Plain,
        Role::Primary => ButtonKind::Primary,
        Role::Danger => ButtonKind::DangerSolid,
    };
    ui.button(label, "", area, enabled, kind)
}

/// What happens after a frame of the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Stay,
    /// Close it. The window that opened it is there again.
    Back,
    /// Close it, and also the windows behind it.
    Close,
    /// Show another window in place of the computer. The seat is the way back.
    Go(Seat, Go),
}

/// A place at the computer of an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    /// `scroll` is in pixels from the end.
    Chat {
        agent: AgentId,
        scroll: i32,
    },
    Work {
        agent: AgentId,
        todo: TodoId,
    },
}

impl Seat {
    pub const fn chat(agent: AgentId) -> Self {
        Self::Chat { agent, scroll: 0 }
    }

    pub const fn agent(self) -> AgentId {
        match self {
            Self::Chat { agent, .. } | Self::Work { agent, .. } => agent,
        }
    }
}

/// The open computer.
#[derive(Debug)]
pub struct Computer {
    desk: Desk,
    /// `None` hires an agent for the free desk.
    chat: Option<Chat>,
    page: Page,
    form: Form,
    confirms_fire: bool,
    notice: Option<Notice>,
    /// The last problem with the files of the choices.
    problem: Option<String>,
    /// The click or the key that opened the computer must not use its controls.
    opening: bool,
}

impl Computer {
    pub fn open(place: &Place, desk: Desk, elapsed: f64) -> Self {
        place.settings.refresh_content();
        let agent = place.agent_at(desk);
        let form = match agent {
            Some(agent) => Form::edit(agent),
            None => Form::hire(&place.source(), desk, elapsed),
        };
        let chat = agent.map(|agent| Chat::open(place.floor, agent.summary.id, elapsed));
        Self {
            desk,
            chat,
            page: Page::Activity,
            form,
            confirms_fire: false,
            notice: None,
            problem: None,
            opening: true,
        }
    }

    /// Show a place of the agent.
    pub fn show(&mut self, work: &mut Work, seat: Seat) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        match seat {
            Seat::Chat { scroll, .. } => chat.history.scroll = scroll,
            Seat::Work { todo, .. } => {
                work.open(chat.agent, Some(todo));
                self.page = Page::Work;
            }
        }
    }

    pub fn shows_work(&self) -> bool {
        self.page == Page::Work
    }

    pub fn desk(&self) -> Desk {
        self.desk
    }

    pub fn agent(&self) -> Option<AgentId> {
        self.chat.as_ref().map(|chat| chat.agent)
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// Stop the dictation. The text field is saved already.
    pub fn close(&mut self, settings: &dyn SettingsApi) {
        if let Some(chat) = &mut self.chat {
            chat.close(settings);
        }
    }

    fn say(&mut self, text: impl Into<String>, good: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            good,
        });
    }

    /// Returns true if the engine accepted the command.
    fn execute(&mut self, place: &Place, command: Command) -> bool {
        match place.floor.execute(command) {
            Ok(_) => {
                self.notice = None;
                true
            }
            Err(error) => {
                self.say(error, false);
                false
            }
        }
    }

    /// Hire or save. Returns true if the engine accepted it.
    fn submit(&mut self, place: &Place, agent: Option<&AgentSummary>) -> bool {
        let form = match self.form.read(agent) {
            Ok(form) => form,
            Err(problem) => {
                self.say(problem, false);
                return false;
            }
        };
        let command = match agent {
            Some(agent) => Command::Edit {
                agent: agent.id,
                form,
            },
            None => Command::Hire {
                desk: Some(self.desk),
                form,
            },
        };
        let accepted = self.execute(place, command);
        if accepted && agent.is_some() {
            self.say(SAVED, true);
        }
        accepted
    }

    /// The form still works with the choices that did load.
    fn report_problem(&mut self, settings: &dyn SettingsApi) {
        let problem = settings.models_warning().or(settings.content_problem());
        if problem != self.problem {
            self.problem.clone_from(&problem);
            if let Some(problem) = problem {
                self.say(problem, false);
            }
        }
    }

    /// Draw the computer. `back` is the name of the window that opened it.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        back: Option<&str>,
        work: &mut Work,
    ) -> Next {
        let agent = self.agent().map(|agent| place.view.agent(agent));
        let agent = match agent {
            // Another agent can remove this one.
            Some(None) => return Next::Back,
            Some(agent) => agent,
            // It can also hire someone for this desk.
            None if place.agent_at(self.desk).is_some() => return Next::Back,
            None => None,
        };
        let summary = agent.map(|agent| &agent.summary);
        self.report_problem(place.settings);
        let accept = ui.accept && !self.opening;
        self.opening = false;
        ui.accept = accept;
        let style = chat_style(&ui.theme);
        let context = agent.map(|agent| Context {
            floor: place.floor,
            settings: place.settings,
            agent,
            view: place.view,
        });
        if let (Some(chat), Some(context)) = (&mut self.chat, &context) {
            chat.begin(ui, context, &style);
        }

        let instructions = Field::Instructions(summary.map(|agent| agent.id));
        let voice = Voice::new(place.settings, instructions);
        // The buttons at the bottom come before the form.
        if (summary.is_none() || self.page == Page::Settings)
            && let Some(problem) = self.form.listen(ui, voice)
        {
            self.say(problem, false);
        }

        let mut label = format!("CLANKER PC \u{b7} DESK {}", self.desk);
        if let Some(summary) = summary {
            label.push_str(&format!(" \u{b7} {}", summary.name.to_uppercase()));
        }
        let case = ui.case(&label, SCREEN_COLUMNS * ui.cell, SCREEN_ROWS * ui.line);
        let outside = ui.input.clicked() && !case.outer.contains(ui.input.mouse());
        let has_menu = self.form.has_menu();
        // Escape or a click outside closes an open menu first.
        ui.accept = accept && !has_menu;
        let mut goes_back = ui.accept && ui.input.pressed(Key::KEY_ESCAPE);
        if goes_back && self.page == Page::Work {
            // Escape answers an open question first.
            goes_back = !work.keep();
        }
        let mut closes = ui.accept && outside;
        let screen = case.screen;
        let mut content = screen.shrink(GAP as f32);
        let all = content;
        if let Some(back) = back {
            content.height = ui.button_height() as f32;
            goes_back |= draw_back(ui, back, &mut content);
            content.height = all.height;
        }
        let was_work = self.page == Page::Work;
        let (gap, b) = (GAP as f32, ui.border as f32);
        let header = self.draw_header(ui, place, summary, content, &mut closes) + gap;
        if let (Some(summary), true, false) = (summary, self.page == Page::Work, was_work) {
            work.open(summary.id, None);
        }
        if self.page != Page::Activity {
            // The boxes of the other pages can record too.
            self.close(place.settings);
        }
        let is_form = summary.is_none() || self.page == Page::Settings;
        let content = all;
        ui.rule(content, content.y + header, ui.theme.border);
        let top = content.y + header + b + gap;
        let mut bottom = content.bottom();
        // The other pages have their own buttons at the bottom.
        if is_form {
            let height = ui.button_height() as f32;
            let row = Rect::new(content.x, bottom - height, content.width, height);
            ui.rule(content, row.y - gap - b, ui.theme.border);
            goes_back |= self.draw_footer(ui, place, summary, row, voice);
            bottom = row.y - 2.0 * gap - b;
        }
        if closes || goes_back {
            ui.accept = true;
            return if closes { Next::Close } else { Next::Back };
        }
        ui.accept = accept;
        let body = Rect::new(content.x, top, content.width, bottom - top);
        let mut next = Next::Stay;
        match (&mut self.chat, &context) {
            (Some(_), Some(context)) if self.page == Page::Work => {
                let agent = context.agent.summary.id;
                if let Some(todo) = work.update(ui, place, agent, body) {
                    next = Next::Go(Seat::Work { agent, todo }, Go::Whiteboard(todo));
                }
            }
            (Some(chat), Some(context)) if !is_form => {
                let notice = self.notice.as_ref().map(|notice| notice.text.as_str());
                draw_activity(ui, chat, context, &style, notice, body);
                if let Some(reference) = ui.follows.take() {
                    let (agent, scroll) = (chat.agent, chat.history.scroll);
                    next = Next::Go(Seat::Chat { agent, scroll }, reference.into());
                }
            }
            _ => {
                let source = place.source();
                let said = self.form.update(ui, &source, summary, body, screen, voice);
                match said {
                    Some(text) if text.is_empty() => self.notice = None,
                    Some(problem) => self.say(problem, false),
                    None => {}
                }
            }
        }
        ui.scanlines(screen);
        if let Some(notice) = self.notice.as_ref().filter(|notice| !notice.good) {
            ui.cues.error(&notice.text);
        }
        ui.accept = true;
        next
    }

    /// Returns the height.
    fn draw_header(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        agent: Option<&AgentSummary>,
        area: Rect,
        closes: &mut bool,
    ) -> f32 {
        let (line, cell) = (ui.line as f32, ui.cell as f32);
        let height = 2.0 * line;
        let mut right = area.right();
        let avatar = agent.map_or(self.form.avatar, |agent| agent.avatar);
        ui.portrait(avatar, Rect::new(area.x, area.y, height, height));
        let button = ui.from_right(&mut right, area.y, CLOSE);
        *closes |= ui.button(CLOSE, "", button, true, ButtonKind::Plain);
        let x = area.x + height + cell;
        let Some(agent) = agent else {
            let title = Rect::new(x, area.y, right - x, height);
            let color = ui.theme.heading;
            ui.label(HIRE_TITLE, title, color);
            return height;
        };
        for page in [Page::Settings, Page::Work, Page::Activity] {
            let label = page.label();
            let tab = ui.from_right(&mut right, area.y, label);
            let color = ui.choice_box(tab, self.page == page);
            let text = Rect {
                x: tab.x + cell,
                width: tab.width - cell,
                ..tab
            };
            ui.label(label, text, color);
            if ui.is_clicked(label, "", tab) {
                self.page = page;
                self.confirms_fire = false;
                self.notice = None;
            }
        }
        if agent.away.is_some() {
            let button = ui.from_right(&mut right, area.y, RETURN);
            if ui.button(RETURN, "", button, true, ButtonKind::Primary) {
                self.execute(place, Command::Return { agent: agent.id });
            }
        }
        let title = Rect::new(x, area.y, right - x, line);
        let failed = agent.process == ProcessState::Failed;
        let config = &agent.config;
        let setup = match &agent.away {
            Some(away) => format!("{}. {}", return_text(away, &ui.clock), away.reason_text()),
            None if failed => agent.status.clone(),
            None => format!(
                "{} \u{b7} {} \u{b7} {}",
                config.harness().label(),
                config.model(),
                config.thinking().label()
            ),
        };
        let theme = &ui.theme;
        let (heading, color) = if failed {
            (theme.heading, theme.danger_border)
        } else {
            (theme.heading, theme.muted)
        };
        ui.label(
            &format!("{}, {}", agent.name, state_text(agent)),
            title,
            heading,
        );
        let second = Rect {
            y: title.y + line,
            ..title
        };
        ui.label(&setup, second, color);
        height
    }

    /// Returns true if the computer must close.
    fn draw_footer(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        agent: Option<&AgentSummary>,
        row: Rect,
        voice: Voice,
    ) -> bool {
        let (mut left, mut right) = (row.x, row.right());
        let danger = ui.theme.danger_text;
        let mut message = self.notice.clone();
        let Some(agent) = agent else {
            let button = ui.from_right(&mut right, row.y, HIRE);
            let can_hire = voice.can_submit(ui, true);
            let clicked = ui.button(HIRE, "", button, can_hire, ButtonKind::Primary);
            if voice.submit(ui, clicked) && self.submit(place, None) {
                return true;
            }
            self.draw_message(ui, message, left, right, row, danger);
            return false;
        };
        if self.confirms_fire {
            let button = ui.from_right(&mut right, row.y, YES_FIRE);
            if ui.button(YES_FIRE, "", button, true, ButtonKind::DangerSolid) {
                self.confirms_fire = false;
                if self.execute(place, Command::Fire { agent: agent.id }) {
                    return true;
                }
            }
            right -= (FIRE_GAP_COLUMNS * ui.cell) as f32;
            let button = ui.from_right(&mut right, row.y, KEEP);
            if ui.button(KEEP, "", button, true, ButtonKind::Plain) {
                self.confirms_fire = false;
            }
            message = Some(Notice {
                text: format!("Fire {}?", agent.name),
                good: false,
            });
        } else {
            let button = ui.from_right(&mut right, row.y, SAVE);
            let can_save = voice.can_submit(ui, true);
            let clicked = ui.button(SAVE, "", button, can_save, ButtonKind::Primary);
            if voice.submit(ui, clicked) {
                self.submit(place, Some(agent));
            }
            let width = ui.button_width(FIRE) as f32;
            let button = Rect { width, ..row };
            left += width + (2 * GAP) as f32;
            if ui.button(FIRE, "", button, true, ButtonKind::Danger) {
                self.confirms_fire = true;
                self.notice = None;
            }
        }
        self.draw_message(ui, message, left, right, row, danger);
        false
    }

    fn draw_message(
        &self,
        ui: &mut Ui,
        message: Option<Notice>,
        left: f32,
        right: f32,
        row: Rect,
        danger: Color,
    ) {
        let Some(message) = message else {
            return;
        };
        let color = if message.good {
            ui.theme.heading
        } else {
            danger
        };
        let area = Rect::new(left, row.y, right - left, row.height);
        ui.label(&message.text, area, color);
    }
}

/// A line between the parts of the screen.
fn draw_context(ui: &mut Ui, agent: &AgentSummary, row: Rect) {
    let harness = agent.config.harness();
    let value = agent.context.describe(harness, agent.compact_threshold);
    let theme = &ui.theme;
    let (text, muted, empty) = (theme.text, theme.muted, theme.panel);
    let color = if value.percent >= CONTEXT_HIGH {
        theme.danger_border
    } else if value.percent >= CONTEXT_WARNING {
        theme.heading
    } else {
        theme.led
    };
    let label = (CONTEXT_LABEL_COLUMNS * ui.cell) as f32;
    let value_width = (columns(&value.text) * ui.cell) as f32;
    ui.label(
        "Context",
        Rect {
            width: label,
            ..row
        },
        muted,
    );
    // Blocks, as on an old terminal.
    let space = row.width - label - value_width - (2 * GAP) as f32;
    let blocks = space.max(0.0) as i32 / CONTEXT_BLOCK;
    let filled = (f64::from(blocks) * value.percent / 100.0 + 0.5) as i32;
    let (x, y) = ((row.x + label) as i32, row.center().y as i32);
    for i in 0..blocks {
        let area = Rect::at(
            x + i * CONTEXT_BLOCK,
            y - CONTEXT_BLOCK / 2,
            CONTEXT_BLOCK - 2,
            CONTEXT_BLOCK,
        );
        ui.fill(area, if i < filled { color } else { empty });
    }
    let area = Rect {
        x: row.right() - value_width,
        width: value_width,
        ..row
    };
    ui.label(&value.text, area, text);
}

fn draw_activity(
    ui: &mut Ui,
    chat: &mut Chat,
    context: &Context,
    style: &Style,
    notice: Option<&str>,
    area: Rect,
) {
    let row = ui.button_height();
    let height = row as f32;
    draw_context(ui, &context.agent.summary, Rect { height, ..area });
    let (x, y, width) = (area.x as i32, area.y as i32 + row + GAP, area.width as i32);
    let bottom = area.bottom() as i32;
    let input = chat.input_height(ui, width);
    let notice = chat.notice.as_deref().or(notice);
    let message = notice.map_or(0, |notice| ui.text_height(notice, width, None) + GAP);
    let frame = Rect::at(x, y, width, bottom - input - GAP - message - y);
    let history = frame.shrink((ui.border + FIELD_PAD) as f32);
    if history.height > 0.0 {
        ui.sunken(frame, false);
    }
    if let Some(notice) = notice {
        let color = ui.theme.heading;
        let at = (x, frame.bottom() as i32 + GAP);
        ui.paragraph(notice, at, width, None, color);
    }
    let people = context.people();
    chat.history.height(ui, true, &people, history.width as i32);
    let areas = (history, Rect::at(x, bottom - input, width, input));
    let enabled = ui.accept;
    chat.update(ui, context, style, areas, enabled);
}
