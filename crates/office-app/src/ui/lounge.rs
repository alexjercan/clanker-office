//! The coffee table: the team, a retro, and a message for everybody.

use office_core::agent::{AgentSummary, ProcessState};
use office_core::api::{Command, DictationEvent, SettingsApi};
use office_core::ids::{AgentId, TodoId};
use office_sim::sim::{Gathering, Place as Spot, Sim};

use super::canvas::Rect;
use super::controls::{BadgeKind, ButtonKind, FIELD_PAD, Scroll};
use super::editor::Editor;
use super::prop::{Frame, Go, Message as Line, agent_name, agents_by_desk};
use super::tooltip::{return_text, state_text};
use super::work::{self, SHOW_WORK};
use super::{GAP, Ui, columns};
use crate::input::Key;
use crate::meetings::{MeetingKind, Meetings, Message, Sent};

const FACE_LINES: i32 = 2;
const COMPOSER_LINES: i32 = 3;
/// Where the to-do of an employee starts.
const WORK_PERCENT: f32 = 43.0;
const DOT: &str = " \u{b7} ";
const TITLE: &str = "COFFEE TABLE";
const TAB: &str = "Tab";
const TEAM: &str = "Employees";
const FEED: &str = "Messages";
const MESSAGE: &str = "Message";
const BREAK: &str = "Call Break";
const START_RETRO: &str = "Start Retro";
const SEND: &str = "Send";
const MIC: &str = "Mic";
const RECORDING: &str = "Rec";
const FINISHING: &str = "...";
const RETURN: &str = "Return";
const FAILED: &str = "Failed";
const BREAK_ABOUT: &str = "Call idle employees away from their desks to the coffee table.";
const RETRO_ABOUT: &str =
    "Share blockers and fixes, then combine the takeaways for AGENTS.md and the docs.";
const NOBODY: &str = "Nobody works here yet. Click a free desk to hire somebody.";
const RETRO_HINT: &str = "Everybody answers here, and the boss combines the takeaways.";
const ALL_HANDS_HINT: &str = "Your message and the answers of everybody show here.";
const RETRO_FIELD: &str = "Reply to the takeaways of the retro...";
const ALL_HANDS_FIELD: &str = "Send a message to everybody in the office...";
const RETURNED: &str = "Employee returned.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Team,
    Meeting(MeetingKind),
}

impl Tab {
    const ALL: [Self; 3] = [
        Self::Team,
        Self::Meeting(MeetingKind::Retro),
        Self::Meeting(MeetingKind::AllHands),
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Team => "Team",
            Self::Meeting(kind) => kind.label(),
        }
    }
}

/// The message box and the scroll position of a meeting.
#[derive(Debug, Default)]
struct Composer {
    scroll: Scroll,
    editor: Editor,
    draft: String,
}

/// The coffee table of a floor. It keeps its state when the window closes.
#[derive(Debug, Default)]
pub struct Lounge {
    pub meetings: Meetings,
    tab: Tab,
    team: Scroll,
    retro: Composer,
    all_hands: Composer,
    /// The microphone writes into the open message.
    dictates: bool,
    /// Send the message after the last text of the dictation.
    sends_after_dictation: bool,
}

/// What the state of the microphone needs of a frame.
struct Send<'a> {
    kind: MeetingKind,
    enabled: bool,
    hint: &'a str,
}

impl Lounge {
    /// The window closes. Drop the rest of the recording.
    pub fn close(&mut self, settings: &dyn SettingsApi) {
        if std::mem::take(&mut self.dictates) {
            settings.cancel_dictation();
        }
        self.sends_after_dictation = false;
    }

    /// The employees walk to the table now. The window must close for a break.
    pub fn take_call(&mut self) -> Option<Gathering> {
        self.meetings.take_call()
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            sim,
            header,
            body,
            message,
            go,
        } = frame;
        let color = ui.theme.heading;
        ui.label(TITLE, header, color);
        let mut x = header.x + ((columns(TITLE) + 2) * ui.cell) as f32;
        let mut next = self.tab;
        for tab in Tab::ALL {
            let width = ui.button_width(tab.label()) as f32;
            let area = Rect { x, width, ..header };
            if ui.choice(TAB, tab.label(), area, tab == self.tab) {
                next = tab;
            }
            x += width + GAP as f32;
        }
        if next != self.tab {
            // The microphone writes only into a visible field.
            self.close(place.settings);
        }
        self.tab = next;
        let window = Window {
            place,
            sim,
            message,
        };
        match self.tab {
            Tab::Team => self.draw_team(ui, window, body, go),
            Tab::Meeting(MeetingKind::Retro) => self.draw_retro(ui, window, body),
            Tab::Meeting(MeetingKind::AllHands) => self.draw_all_hands(ui, window, body),
        }
    }

    fn draw_team(&mut self, ui: &mut Ui, window: Window, mut area: Rect, go: &mut Option<Go>) {
        let team = agents_by_desk(window.place);
        let has_team = window.is_staffed();
        if toolbar(
            ui,
            &mut area,
            BREAK_ABOUT,
            BREAK,
            has_team,
            ButtonKind::Plain,
        ) {
            self.meetings.call_break();
        }
        let gap = GAP;
        let card = FACE_LINES * ui.line + 2 * (ui.border + gap);
        let height =
            |agent: &AgentSummary| card + if agent.away.is_some() { 2 * ui.line } else { 0 };
        let heights: Vec<i32> = team.iter().map(|agent| height(agent)).collect();
        let total = heights.iter().map(|height| height + gap).sum::<i32>() - gap;
        let view = ui.scroll_area(TEAM, area, total.max(0), false, &mut self.team);
        if team.is_empty() {
            let row = Rect {
                height: ui.line as f32,
                ..view
            };
            let color = ui.theme.muted;
            ui.label(NOBODY, row, color);
        }
        let mut y = view.y - self.team.offset as f32;
        let mut returns = None;
        for (agent, height) in team.into_iter().zip(heights) {
            let area = Rect {
                y,
                height: height as f32,
                ..view
            };
            match window.draw_employee(ui, agent, area) {
                Some(Act::Return) => returns = Some(agent.id),
                Some(Act::Work(todo)) => *go = Some(Go::Work(agent.id, todo)),
                None => {}
            }
            y += (height + gap) as f32;
        }
        ui.end_scroll();
        if let Some(agent) = returns {
            let command = Command::Return { agent };
            if window.message.execute(window.place, command).is_some() {
                window.message.done(RETURNED);
            }
        }
    }

    fn draw_retro(&mut self, ui: &mut Ui, mut window: Window, mut area: Rect) {
        let can_start = window.is_staffed() && !self.meetings.retro_runs();
        let kind = ButtonKind::Primary;
        if toolbar(ui, &mut area, RETRO_ABOUT, START_RETRO, can_start, kind) {
            let elapsed = ui.clock.elapsed;
            let sent = self.meetings.start_retro(window.place.floor, elapsed);
            self.retro.scroll = Scroll::default();
            window.report(ui, sent);
        }
        let takeaways = self.meetings.takeaways();
        let enabled = takeaways.is_some_and(|message| message.done);
        let hint = takeaways.map(|message| format!("Reply to {}...", message.name));
        let send = Send {
            kind: MeetingKind::Retro,
            enabled,
            hint: hint.as_deref().unwrap_or(RETRO_FIELD),
        };
        self.draw_composer(ui, window, &mut area, &send);
        self.draw_feed(ui, area, MeetingKind::Retro, RETRO_HINT);
    }

    fn draw_all_hands(&mut self, ui: &mut Ui, window: Window, mut area: Rect) {
        let send = Send {
            kind: MeetingKind::AllHands,
            enabled: window.is_staffed(),
            hint: ALL_HANDS_FIELD,
        };
        self.draw_composer(ui, window, &mut area, &send);
        self.draw_feed(ui, area, MeetingKind::AllHands, ALL_HANDS_HINT);
    }

    fn composer(&mut self, kind: MeetingKind) -> &mut Composer {
        match kind {
            MeetingKind::Retro => &mut self.retro,
            MeetingKind::AllHands => &mut self.all_hands,
        }
    }

    /// Take the new text. Returns true if the last text arrived and the message must go now.
    fn poll_dictation(&mut self, kind: MeetingKind, window: &mut Window) -> bool {
        if !self.dictates {
            return false;
        }
        // Read the state first. After its end, all texts are in the list.
        let settings = window.place.settings;
        let state = settings.dictation();
        for event in settings.drain_dictation() {
            match event {
                DictationEvent::Text(text) => {
                    let Composer { editor, draft, .. } = self.composer(kind);
                    editor.append_dictation(draft, &text);
                }
                DictationEvent::Error(error) => {
                    window.message.error(error);
                    self.sends_after_dictation = false;
                }
            }
        }
        if state.recording || state.transcribing {
            return false;
        }
        self.dictates = false;
        std::mem::take(&mut self.sends_after_dictation) && state.heard
    }

    fn toggle_dictation(&mut self, window: &mut Window) {
        let settings = window.place.settings;
        window.message.clear();
        if self.dictates {
            settings.stop_dictation();
            return;
        }
        match settings.start_dictation() {
            Ok(()) => self.dictates = true,
            Err(error) => window.message.error(error),
        }
    }

    fn draw_composer(&mut self, ui: &mut Ui, mut window: Window, area: &mut Rect, send: &Send) {
        let height = (COMPOSER_LINES * ui.line + 2 * (ui.border + FIELD_PAD)) as f32;
        let bar = Rect {
            y: area.bottom() - height,
            height,
            ..*area
        };
        area.height -= height + GAP as f32;
        let spoken = self.poll_dictation(send.kind, &mut window);
        let mut right = bar.right();
        let y = bar.bottom() - ui.button_height() as f32;
        let button = ui.from_right(&mut right, y, SEND);
        let microphone = ui.from_right(&mut right, y, MIC);
        let elapsed = ui.clock.elapsed;
        let Composer { editor, draft, .. } = self.composer(send.kind);
        // The only text field.
        if !editor.focused {
            editor.focus(elapsed);
        }
        let field = Rect {
            width: right - bar.x,
            ..bar
        };
        let enter = ui.message_field(MESSAGE, editor, draft, field, send.hint);
        let recording = self.dictates && window.place.settings.dictation().recording;
        let waiting = self.dictates && !recording;
        // Ctrl+R does the same as a click.
        let shortcut = ui.accept && !waiting && ui.input.control() && ui.input.pressed(Key::KEY_R);
        let (label, kind) = match (recording, waiting) {
            (true, _) => (RECORDING, ButtonKind::Danger),
            (false, true) => (FINISHING, ButtonKind::Plain),
            (false, false) => (MIC, ButtonKind::Plain),
        };
        if ui.button(label, "", microphone, !waiting, kind) || shortcut {
            self.toggle_dictation(&mut window);
        } else if enter && recording {
            self.toggle_dictation(&mut window);
            self.sends_after_dictation = true;
        }
        let has_text = !self.composer(send.kind).draft.trim().is_empty();
        let ready = send.enabled && has_text && !self.dictates;
        let clicked = ui.button(SEND, "", button, ready, ButtonKind::Primary);
        if clicked || ((enter || spoken) && ready) {
            self.send(ui, window, send.kind);
        }
    }

    /// A message for everybody, or a reply to the agent that combined the retro.
    fn send(&mut self, ui: &mut Ui, mut window: Window, kind: MeetingKind) {
        let (floor, elapsed) = (window.place.floor, ui.clock.elapsed);
        let composer = self.composer(kind);
        composer.scroll.follow();
        let text = composer.draft.clone();
        let is_sent = match kind {
            MeetingKind::AllHands => {
                let sent = self.meetings.tell_everybody(floor, &text, elapsed);
                window.report(ui, sent)
            }
            MeetingKind::Retro => match self.meetings.reply(floor, &text, elapsed) {
                Ok(()) => {
                    window.message.clear();
                    ui.cues.send();
                    true
                }
                Err(error) => {
                    window.message.error(error);
                    false
                }
            },
        };
        // Without a delivery, the text stays in the field. The answers in the window say why.
        if is_sent {
            let composer = self.composer(kind);
            composer.draft.clear();
            composer.editor = Editor::at_end("", true, elapsed);
        }
    }

    fn draw_feed(&mut self, ui: &mut Ui, area: Rect, kind: MeetingKind, hint: &str) {
        let width = ui.scroll_width(area) - 2 * (ui.border + GAP);
        let messages = self.meetings.messages_mut(kind).iter_mut();
        let heights: Vec<i32> = messages
            .map(|message| message_height(ui, message, width))
            .collect();
        let total = heights.iter().map(|height| height + GAP).sum::<i32>() - GAP;
        let scroll = &mut self.composer(kind).scroll;
        let view = ui.scroll_area(FEED, area, total.max(0), true, scroll);
        let mut y = view.y - scroll.offset as f32;
        let messages = self.meetings.messages(kind);
        if messages.is_empty() {
            let row = Rect {
                height: ui.line as f32,
                ..view
            };
            let color = ui.theme.muted;
            ui.label(hint, row, color);
        }
        for (message, height) in messages.iter().zip(heights) {
            let area = Rect {
                y,
                height: height as f32,
                ..view
            };
            if area.overlaps(&view) {
                draw_message(ui, message, area);
            }
            y += (height + GAP) as f32;
        }
        ui.end_scroll();
    }
}

/// What a click in the row of an employee does.
enum Act {
    Return,
    Work(TodoId),
}

/// What a tab needs of the window.
struct Window<'a, 'b> {
    place: &'a super::computer::Place<'b>,
    sim: &'a Sim,
    message: &'a mut Line,
}

impl Window<'_, '_> {
    /// Somebody can get a message.
    fn is_staffed(&self) -> bool {
        let mut agents = self.place.view.agents.iter();
        agents.any(|agent| agent.summary.away.is_none())
    }

    /// Tell how many agents missed the message. Returns true if somebody got it.
    fn report(&mut self, ui: &mut Ui, sent: Sent) -> bool {
        let Sent { asked, missed } = sent;
        if missed > 0 {
            let text = format!("{missed} of {asked} agents did not get the message.");
            self.message.error(text);
        } else {
            self.message.clear();
        }
        if missed < asked {
            ui.cues.send();
        }
        missed < asked
    }

    fn state(&self, agent: &AgentSummary, rests: bool) -> &'static str {
        let worker = self.sim.worker(agent.id).filter(|_| rests);
        match worker.map(|worker| (worker.place, worker.arrived)) {
            Some((Spot::Lounge, true)) => "Lounge",
            Some((Spot::CoffeeTable, _)) => "Coffee table",
            _ => state_text(agent),
        }
    }

    fn role(&self, agent: &AgentSummary) -> String {
        let desk = agent.desk;
        let lead = if agent.acting_lead {
            format!("Temporary lead{DOT}")
        } else {
            String::new()
        };
        let boss = |id: AgentId| agent_name(self.place, id);
        match agent.reporting_to.and_then(boss) {
            Some(boss) => format!("{lead}Reports to {boss}{DOT}Desk {desk}"),
            None if agent.acting_lead => format!("{lead}Desk {desk}"),
            None => format!("Boss{DOT}Reports to you{DOT}Desk {desk}"),
        }
    }

    fn draw_employee(&self, ui: &mut Ui, agent: &AgentSummary, area: Rect) -> Option<Act> {
        let (line, cell) = (ui.line as f32, ui.cell as f32);
        let inset = (ui.border + GAP) as f32;
        let face = FACE_LINES as f32 * line;
        let card = face + 2.0 * inset;
        let theme = &ui.theme;
        let (border, fill) = (theme.border, theme.panel);
        let (heading, muted, text) = (theme.heading, theme.muted, theme.text);
        let failed = agent.process == ProcessState::Failed;
        let rests = agent.away.is_none()
            && !failed
            && !agent.waiting
            && agent.process != ProcessState::Starting
            && !agent.turn.is_busy()
            && agent.background_active == 0;
        ui.bordered(area, border, fill);
        let place = Rect::new(area.x + inset, area.y + inset, face, face);
        ui.portrait(agent.avatar, place);
        let x = place.right() + cell;
        let mut edge = area.right() - inset;
        let y = area.y + ((card as i32 - ui.button_height()) / 2) as f32;
        let kind = if agent.away.is_some() || failed {
            BadgeKind::Error
        } else if rests {
            BadgeKind::Ok
        } else {
            BadgeKind::Run
        };
        let mut act = None;
        let mut right = ui.badge(self.state(agent, rests), edge, y, kind) - GAP as f32;
        let todo = work::current(self.place.view, agent.id);
        let shown = todo.filter(|todo| todo.record.work.is_some());
        let button = ui.from_right(&mut right, y, SHOW_WORK);
        let is_clicked = ui.button(
            SHOW_WORK,
            &agent.name,
            button,
            shown.is_some(),
            ButtonKind::Plain,
        );
        if let Some(todo) = shown.filter(|_| is_clicked) {
            act = Some(Act::Work(todo.id()));
        }
        if let Some(todo) = todo {
            let x = (area.x + area.width * WORK_PERCENT / 100.0).trunc();
            let row = |index: f32| Rect::new(x, area.y + inset + index * line, right - x, line);
            let title = format!("#{} {}", todo.id(), todo.record.title);
            ui.label(&title, row(0.0), text);
            ui.label(work::state_label(todo), row(1.0), muted);
            right = x - cell;
        }
        let row =
            |index: f32, right: f32| Rect::new(x, area.y + inset + index * line, right - x, line);
        ui.label(&agent.name, row(0.0, right), heading);
        ui.label(&self.role(agent), row(1.0, right), muted);
        let Some(away) = &agent.away else {
            return act;
        };
        let y = area.bottom() - inset - ui.button_height() as f32;
        let button = ui.from_right(&mut edge, y, RETURN);
        if ui.button(RETURN, &agent.name, button, true, ButtonKind::Primary) {
            act = Some(Act::Return);
        }
        let right = button.x - cell;
        ui.label(away.reason_text(), row(2.0, right), text);
        let back = return_text(away, &ui.clock);
        ui.label(&back, row(3.0, right), muted);
        act
    }
}

/// A line about the tab and its button. Returns true for a click.
fn toolbar(
    ui: &mut Ui,
    area: &mut Rect,
    about: &str,
    label: &str,
    enabled: bool,
    kind: ButtonKind,
) -> bool {
    let inset = (ui.border + GAP) as f32;
    let bar = Rect {
        height: ui.button_height() as f32 + 2.0 * inset,
        ..*area
    };
    let (border, fill, muted) = (ui.theme.border, ui.theme.panel, ui.theme.muted);
    ui.bordered(bar, border, fill);
    let mut right = bar.right() - inset;
    let button = ui.from_right(&mut right, bar.y + inset, label);
    let clicked = ui.button(label, "", button, enabled, kind);
    let text = Rect {
        x: bar.x + inset,
        width: right - bar.x - inset,
        ..bar
    };
    ui.label(about, text, muted);
    let height = bar.height + GAP as f32;
    area.y += height;
    area.height -= height;
    clicked
}

fn message_height(ui: &Ui, message: &mut Message, width: i32) -> i32 {
    let text = match message.size {
        Some((known, height)) if known == width => height,
        _ if message.text.is_empty() => 0,
        _ => ui.text_height(&message.text, width, None),
    };
    message.size = Some((width, text));
    let head = if message.agent.is_some() {
        FACE_LINES * ui.line
    } else {
        ui.button_height()
    };
    let reason = if message.agent.is_some() && message.failed {
        ui.text_height(&message.state, width, None)
    } else {
        0
    };
    let docs = if message.docs.is_empty() {
        0
    } else {
        ui.button_height() + GAP
    };
    let gap = if text + reason > 0 { GAP } else { 0 };
    2 * (ui.border + GAP) + head + gap + reason + text + docs
}

fn draw_message(ui: &mut Ui, message: &Message, area: Rect) {
    let (cell, inset) = (ui.cell as f32, (ui.border + GAP) as f32);
    let width = area.width as i32 - 2 * (ui.border + GAP);
    let badge = ui.button_height();
    let theme = &ui.theme;
    let is_user = message.agent.is_none();
    let (border, fill) = match (is_user, message.combines) {
        (true, _) => (theme.accent_border, theme.accent),
        (false, true) => (theme.ok_border, theme.panel),
        (false, false) => (theme.border, theme.panel),
    };
    let (name, role, text) = if is_user {
        (theme.accent_text, theme.accent_text, theme.accent_text)
    } else {
        (theme.heading, theme.muted, theme.text)
    };
    let error = theme.err_text;
    ui.bordered(area, border, fill);
    let head = if is_user { badge } else { FACE_LINES * ui.line };
    let left = area.x + inset;
    let mut y = (area.y + inset) as i32;
    let mut row = Rect::new(left, y as f32, width as f32, head as f32);
    if let Some((_, avatar)) = message.agent {
        let face = Rect {
            width: head as f32,
            ..row
        };
        ui.portrait(avatar, face);
        row.x += head as f32 + cell;
    }
    let mut right = area.right() - inset;
    if !message.state.is_empty() {
        let label = if message.failed && !is_user {
            FAILED
        } else {
            &message.state
        };
        let kind = match (message.failed, message.done) {
            (true, _) => BadgeKind::Error,
            (false, true) => BadgeKind::Ok,
            (false, false) => BadgeKind::Run,
        };
        right = ui.badge(label, right, (y + (head - badge) / 2) as f32, kind) - cell;
    }
    row.width = right - row.x;
    ui.label(&message.name, row, name);
    let used = ((columns(&message.name) + 2) * ui.cell) as f32;
    let rest = Rect {
        x: row.x + used,
        width: row.width - used,
        ..row
    };
    ui.label(&message.role, rest, role);
    y += head + GAP;
    if !is_user && message.failed {
        ui.paragraph(&message.state, (left as i32, y), width, None, error);
        y += ui.text_height(&message.state, width, None);
    }
    ui.paragraph(&message.text, (left as i32, y), width, None, text);
    if message.docs.is_empty() {
        return;
    }
    let height = message.size.map_or(0, |(_, height)| height);
    y += height + GAP;
    let wide = (columns(&message.docs) + 2).min(width / ui.cell) * ui.cell;
    ui.badge(&message.docs, left + wide as f32, y as f32, BadgeKind::Ok);
}
