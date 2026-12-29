//! A conversation with an agent: the messages, the open question, and the text field.

use office_core::agent::TurnState;
use office_core::api::{
    AgentView, Command, DictationEvent, FloorApi, FloorView, Outcome, SettingsApi,
};
use office_core::ids::AgentId;
use office_core::question::{Answer, Question};

use super::canvas::{Color, Rect};
use super::cards::People;
use super::editor::{Editor, Layout, Mode, PROMPT_ROWS, Shape, Text, append_dictation};
use super::history::{History, Ink, MemoColors, WHEEL_ROWS};
use super::microphone::{FINISHING, Field, MIC, RECORDING};
use super::scroll::Drag;
use super::{GAP, Ui};
use crate::input::Key;

const TEXT_PAD: i32 = 4;
/// The visible rows of a question.
const QUESTION_ROWS: i32 = 8;
/// The visible rows of a question in a low window.
const LOW_QUESTION_ROWS: i32 = 2;
/// A longer option ends with "...".
const OPTION_ROWS: usize = 3;
/// A click on Send must not stop the turn that it starts.
const STOP_AFTER_SEND_SECONDS: f64 = 0.5;
const FIELD: Shape = Shape::Grow { rows: PROMPT_ROWS };
const FIELD_MODE: Mode = Mode {
    enabled: true,
    enter_adds_line: false,
};

const DISMISS: &str = "Dismiss";
const BACK: &str = "Back";
const NEXT: &str = "Next";
const SUBMIT: &str = "Submit";
// Of the same length, so that the button does not move.
const SEND: &str = "Send";
const STOP: &str = "Stop";
const ANSWER_PLACEHOLDER: &str = "Type an answer...";
const FIELD_CHANGED: &str = "Dictation stopped because the text field changed.";
const CHOSEN: &str = "[x] ";
const NOT_CHOSEN: &str = "[ ] ";
const CLEAR_COMMAND: &str = "/clear";
const NEW_COMMAND: &str = "/new";
const COMPACT_COMMAND: &str = "/compact";
pub const SIDE_COMMAND: &str = "/btw";
const SIDE_REFUSED: &str = "/btw is available only on the computer of the agent.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Plain,
    Primary,
    Danger,
}

/// Draws a button. Returns true for a click.
pub type Button = fn(&mut Ui, &str, Rect, bool, Role) -> bool;

/// The look of a chat, and what it can do.
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub ink: Ink,
    pub user_ink: Ink,
    pub thumb: Color,
    pub agent_fill: Color,
    pub agent_border: Color,
    pub user_fill: Color,
    pub user_border: Color,
    pub field: Color,
    pub field_border: Color,
    pub field_active: Color,
    pub card: Color,
    pub card_border: Color,
    pub card_text: Color,
    pub card_hover: Color,
    pub card_chosen: Color,
    pub memo_in: MemoColors,
    pub memo_out: MemoColors,
    pub button: Button,
    /// The computer shows the work of the agent, and it takes the command for a side question.
    pub work: bool,
}

/// What a chat reads and calls.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub floor: &'a dyn FloorApi,
    pub settings: &'a dyn SettingsApi,
    pub agent: &'a AgentView,
    pub view: &'a FloorView,
}

impl<'a> Context<'a> {
    pub fn people(&self) -> People<'a> {
        People {
            floor: self.view,
            own: self.agent.summary.id,
        }
    }
}

/// The place for the text of a dictation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spoken {
    Prompt,
    /// The answer on a page.
    Answer(usize),
}

/// The answer that the user writes.
#[derive(Clone, Debug, Default)]
struct Reply {
    chosen: Vec<usize>,
    text: String,
}

/// The state of the open question.
#[derive(Debug)]
struct Card {
    question: Question,
    replies: Vec<Reply>,
    page: usize,
    cursor: usize,
    /// The visible rows of the text.
    rows: i32,
    /// Pixels.
    scroll: i32,
    drag: Drag,
    editor: Editor,
    layout: Layout,
}

/// The conversation with one agent.
#[derive(Debug)]
pub struct Chat {
    pub agent: AgentId,
    pub history: History,
    revision: Option<u64>,
    pub draft: String,
    saved_draft: String,
    editor: Editor,
    layout: Layout,
    card: Option<Card>,
    spoken: Option<Spoken>,
    /// Send the prompt after the last text of the dictation.
    sends_after_dictation: bool,
    send_clicked_at: Option<f64>,
    pub notice: Option<String>,
}

fn text_pad(ui: &Ui) -> i32 {
    TEXT_PAD + ui.border
}

fn is_dictating(settings: &dyn SettingsApi) -> bool {
    let state = settings.dictation();
    state.recording || state.transcribing
}

fn is_running(agent: &AgentView) -> bool {
    matches!(
        agent.summary.turn,
        TurnState::Active | TurnState::Redirecting
    )
}

/// The text after a command, or `None` if the text is not this command.
fn command_text<'a>(text: &'a str, command: &str) -> Option<&'a str> {
    let blank = [' ', '\t', '\r', '\n'];
    let rest = text.trim_start_matches(blank).strip_prefix(command)?;
    let argument = rest.trim_start_matches(blank);
    (rest.is_empty() || argument.len() < rest.len()).then_some(argument)
}

impl Card {
    fn new(question: Question, elapsed: f64) -> Self {
        let replies = vec![Reply::default(); question.items.len()];
        let mut card = Self {
            question,
            replies,
            page: 0,
            cursor: 0,
            rows: QUESTION_ROWS,
            scroll: 0,
            drag: Drag::default(),
            editor: Editor::default(),
            layout: Layout::default(),
        };
        card.show(0, elapsed);
        card
    }

    fn show(&mut self, page: usize, elapsed: f64) {
        let item = &self.question.items[page];
        let focused = item.allow_freeform && item.options.is_empty();
        self.page = page;
        self.cursor = 0;
        self.scroll = 0;
        self.editor = Editor::at_end(&self.replies[page].text, focused, elapsed);
    }

    fn text(&self) -> String {
        let text = &self.question.items[self.page].text;
        match self.question.items.len() {
            1 => text.clone(),
            count => format!("({}/{count}) {text}", self.page + 1),
        }
    }

    /// The options with their marks.
    fn options(&self) -> Vec<(String, bool)> {
        let chosen = &self.replies[self.page].chosen;
        let options = self.question.items[self.page].options.iter().enumerate();
        options
            .map(|(i, option)| {
                let is_chosen = chosen.contains(&i);
                let mark = if is_chosen { CHOSEN } else { NOT_CHOSEN };
                (format!("{mark}{option}"), is_chosen)
            })
            .collect()
    }

    fn toggle(&mut self, option: usize) {
        let multiple = self.question.items[self.page].allow_multiple;
        let chosen = &mut self.replies[self.page].chosen;
        if chosen.contains(&option) {
            chosen.retain(|other| *other != option);
            return;
        }
        if !multiple {
            chosen.clear();
        }
        chosen.push(option);
        chosen.sort_unstable();
    }

    fn answers(&self) -> Vec<Answer> {
        let replies = self.replies.iter();
        replies
            .map(|reply| Answer {
                choices: reply.chosen.clone(),
                text: reply.text.clone(),
            })
            .collect()
    }

    /// Up and Down move between the options and the text field. Space selects an option.
    fn keys(&mut self, ui: &Ui) {
        let item = &self.question.items[self.page];
        let count = item.options.len();
        if count == 0 {
            return;
        }
        let editor = &mut self.editor;
        if ui.input.step(Key::KEY_UP) {
            if editor.focused {
                if ui.input.shift() || editor.caret != 0 {
                    return;
                }
                editor.focused = false;
                self.cursor = count - 1;
            } else {
                self.cursor = self.cursor.saturating_sub(1);
            }
        } else if !editor.focused && ui.input.step(Key::KEY_DOWN) {
            if self.cursor + 1 < count {
                self.cursor += 1;
            } else if item.allow_freeform {
                editor.focus(ui.clock.elapsed);
            }
        }
        if !self.editor.focused && ui.input.pressed(Key::KEY_SPACE) {
            self.toggle(self.cursor);
        }
    }

    /// A longer question scrolls.
    fn text_height(&self, ui: &Ui, width: i32) -> (i32, i32) {
        let content = ui.text_height(&self.text(), width, None);
        (content, content.min(self.rows * ui.line))
    }

    /// The text gets fewer rows if the space is too low.
    fn height(&mut self, ui: &Ui, width: i32, space: i32) -> i32 {
        let pad = text_pad(ui);
        let width = width - 2 * pad;
        let mut height = 2 * pad;
        let options = self.options();
        if !options.is_empty() {
            height += GAP;
        }
        for (option, _) in &options {
            height += ui.text_height(option, width - 2 * GAP, Some(OPTION_ROWS));
        }
        if self.question.items[self.page].allow_freeform {
            let text = &self.replies[self.page].text;
            let width = answer_width(ui, width);
            self.layout.place(ui, text, (0.0, 0), width, FIELD);
            height += self.layout.rect.height as i32 + GAP;
        }
        height += GAP + ui.button_height();
        self.rows = ((space - height) / ui.line).clamp(LOW_QUESTION_ROWS, QUESTION_ROWS);
        height + self.text_height(ui, width).1
    }

    /// Returns the height of the text.
    fn draw_text(
        &mut self,
        ui: &mut Ui,
        style: &Style,
        area: (i32, i32, i32),
        enabled: bool,
    ) -> i32 {
        let (x, y, width) = area;
        let text = self.text();
        let (content, height) = self.text_height(ui, width);
        if content == height {
            ui.paragraph(&text, (x, y), width, None, style.card_text);
            return height;
        }
        let view = Rect::at(x, y, width, height);
        if enabled && view.contains(ui.input.mouse()) {
            self.scroll -= ui.input.wheel_steps() * WHEEL_ROWS * ui.line;
        }
        self.scroll = self.scroll.clamp(0, content - height);
        // The bar is in the space beside the text.
        let track = Rect::at(x + width - TEXT_PAD, y, 2 * TEXT_PAD, height);
        ui.chat_bar(
            style,
            track,
            TEXT_PAD,
            content,
            enabled,
            &mut self.drag,
            &mut self.scroll,
        );
        ui.canvas.begin_clip(view);
        ui.paragraph(&text, (x, y - self.scroll), width, None, style.card_text);
        ui.canvas.end_clip();
        height
    }
}

/// The microphone is beside the text field of the answer.
fn answer_width(ui: &Ui, width: i32) -> i32 {
    width - 2 * ui.border - GAP - ui.button_width(MIC)
}

fn composer_buttons(ui: &Ui) -> i32 {
    2 * GAP + ui.button_width(MIC) + ui.button_width(SEND)
}

fn draw_field(
    ui: &mut Ui,
    style: &Style,
    editor: &Editor,
    layout: &Layout,
    text: &str,
    hint: &str,
) {
    let b = ui.border as f32;
    let area = Rect {
        x: layout.rect.x - b,
        width: layout.rect.width + 2.0 * b,
        ..layout.rect
    };
    let border = if editor.focused {
        style.field_active
    } else {
        style.field_border
    };
    ui.bordered(area, border, style.field);
    editor.draw(ui, layout, text, hint, true);
}

impl Chat {
    /// Open the conversation with the text that the user did not send.
    pub fn open(floor: &dyn FloorApi, agent: AgentId, elapsed: f64) -> Self {
        let draft = floor.draft(agent);
        Self {
            agent,
            history: History::default(),
            revision: None,
            editor: Editor::at_end(&draft, true, elapsed),
            saved_draft: draft.clone(),
            draft,
            layout: Layout::default(),
            card: None,
            spoken: None,
            sends_after_dictation: false,
            send_clicked_at: None,
            notice: None,
        }
    }

    /// The fields go away, so the microphone loses its box. The text is saved already.
    pub fn close(&mut self) {
        self.sends_after_dictation = false;
        self.spoken = None;
    }

    /// Another look shows the messages, so read them again.
    pub fn refresh(&mut self) {
        self.revision = None;
    }

    fn execute(&mut self, context: &Context, command: Command) -> Option<Outcome> {
        self.notice = None;
        match context.floor.execute(command) {
            Ok(outcome) => Some(outcome),
            Err(error) => {
                self.notice = Some(error);
                None
            }
        }
    }

    /// Read the news of the agent. Call it before the other functions of a frame.
    pub fn begin(&mut self, ui: &mut Ui, context: &Context, style: &Style) {
        if let Some(view) = context.floor.transcript(self.agent, self.revision) {
            self.revision = Some(view.revision);
            self.history.update(self.agent, &view.records, style.work);
        }
        self.update_question(ui, context);
        if context.agent.has_unsent {
            self.take_unsent(context);
        }
        self.poll_dictation(ui, context, style);
    }

    fn update_question(&mut self, ui: &Ui, context: &Context) {
        let question = context.agent.question.as_ref();
        let shown = self.card.as_ref().map(|card| card.question.id);
        if question.map(|question| question.id) == shown {
            return;
        }
        if self.spoken.is_some() && is_dictating(context.settings) {
            self.close();
            self.notice = Some(FIELD_CHANGED.into());
        }
        self.card = question.map(|question| Card::new(question.clone(), ui.clock.elapsed));
    }

    /// The harness could not take a prompt when it started. Put the prompt back before the new text.
    fn take_unsent(&mut self, context: &Context) {
        let agent = self.agent;
        match context.floor.execute(Command::TakeUnsent { agent }) {
            Ok(Outcome::Unsent(Some(mut text))) => {
                if !self.draft.is_empty() {
                    text.push('\n');
                }
                self.draft.insert_str(0, &text);
                self.editor = Editor::at_end(&self.draft, true, 0.0);
            }
            Ok(_) => {}
            Err(error) => self.notice = Some(error),
        }
    }

    fn poll_dictation(&mut self, ui: &mut Ui, context: &Context, style: &Style) {
        let Some(spoken) = self.spoken else {
            return;
        };
        if !ui.microphone.holds(Field::Chat(self.agent)) {
            self.close();
            return;
        }
        ui.microphone.see();
        // Read the state first. After its end, all texts are in the list.
        let state = context.settings.dictation();
        let active = state.recording || state.transcribing;
        for event in context.settings.drain_dictation() {
            match (event, spoken, &mut self.card) {
                (DictationEvent::Text(text), Spoken::Prompt, _) => {
                    self.editor.append_dictation(&mut self.draft, &text);
                }
                (DictationEvent::Text(text), Spoken::Answer(page), Some(card)) => {
                    let field = &mut card.replies[page].text;
                    if page == card.page {
                        card.editor.append_dictation(field, &text);
                    } else {
                        append_dictation(field, &text);
                    }
                }
                // The question is gone. `update_question` told the user.
                (DictationEvent::Text(_), Spoken::Answer(_), None) => {}
                (DictationEvent::Error(error), ..) => {
                    self.notice = Some(error);
                    self.sends_after_dictation = false;
                }
            }
        }
        if active {
            return;
        }
        self.spoken = None;
        ui.microphone.release();
        if std::mem::take(&mut self.sends_after_dictation) && state.heard {
            self.send(ui, context, style);
        }
    }

    fn toggle_dictation(&mut self, ui: &mut Ui, context: &Context, button: Rect) {
        self.notice = None;
        if self.spoken.is_some() {
            context.settings.stop_dictation();
            return;
        }
        let field = Field::Chat(self.agent);
        match ui.start_recording(context.settings, field, button) {
            Ok(false) => {}
            Ok(true) => {
                let card = self.card.as_ref();
                self.spoken = Some(card.map_or(Spoken::Prompt, |card| Spoken::Answer(card.page)));
            }
            Err(error) => self.notice = Some(error),
        }
    }

    fn send(&mut self, ui: &mut Ui, context: &Context, style: &Style) {
        let agent = self.agent;
        let text = self.draft.as_str();
        if text.trim().is_empty() || self.spoken.is_some() {
            return;
        }
        // With text after it, "/clear" is an ordinary prompt.
        let is_reset = |command| command_text(text, command) == Some("");
        let command = if let Some(question) = command_text(text, SIDE_COMMAND) {
            if !style.work {
                self.notice = Some(SIDE_REFUSED.into());
                return;
            }
            let text = question.to_owned();
            Command::SideQuestion { agent, text }
        } else if is_reset(CLEAR_COMMAND) || is_reset(NEW_COMMAND) {
            Command::Reset { agent }
        } else if let Some(instructions) = command_text(text, COMPACT_COMMAND) {
            let instructions = (!instructions.is_empty()).then(|| instructions.to_owned());
            Command::Compact {
                agent,
                instructions,
            }
        } else {
            let text = text.to_owned();
            Command::Prompt { agent, text }
        };
        if self.execute(context, command).is_none() {
            return;
        }
        ui.cues.send();
        self.draft.clear();
        self.editor = Editor::at_end("", true, ui.clock.elapsed);
        self.history.scroll = 0;
    }

    /// Ctrl+R does the same as a click.
    fn draw_microphone(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        style: &Style,
        area: Rect,
        enabled: bool,
    ) {
        let recording = self.spoken.is_some() && context.settings.dictation().recording;
        let waiting = self.spoken.is_some() && !recording;
        let enabled = enabled && !waiting && !ui.microphone_is_busy(context.settings);
        let shortcut = enabled && ui.input.control() && ui.input.pressed(Key::KEY_R);
        let (label, role) = match (recording, waiting) {
            (true, _) => (RECORDING, Role::Danger),
            (false, true) => (FINISHING, Role::Plain),
            (false, false) => (MIC, Role::Plain),
        };
        if (style.button)(ui, label, area, enabled, role) || shortcut {
            self.toggle_dictation(ui, context, area);
        }
    }

    /// The height of the text field or of the question.
    pub fn input_height(&mut self, ui: &Ui, width: i32, space: i32) -> i32 {
        if let Some(card) = &mut self.card {
            return card.height(ui, width, space);
        }
        let width = width - composer_buttons(ui) - 2 * ui.border;
        self.layout.place(ui, &self.draft, (0.0, 0), width, FIELD);
        self.layout.rect.height as i32
    }

    /// Draw the messages and the field, and handle their input. The heights come from the functions
    /// above.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        style: &Style,
        (history, input): (Rect, Rect),
        enabled: bool,
    ) {
        if history.height > 0.0 {
            let people = context.people();
            let notice = self.history.draw(ui, style, people, history, enabled);
            if let Some(notice) = notice {
                self.notice = Some(notice.into());
            }
        }
        if let Some(card) = self.card.take() {
            self.draw_question(ui, context, style, card, input, enabled);
        } else {
            self.draw_composer(ui, context, style, input, enabled);
        }
        if let Some(notice) = &self.notice {
            ui.cues.error(notice);
        }
        if self.draft != self.saved_draft {
            context.floor.save_draft(self.agent, &self.draft);
            self.saved_draft.clone_from(&self.draft);
        }
    }

    fn draw_question(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        style: &Style,
        mut card: Card,
        area: Rect,
        enabled: bool,
    ) {
        if enabled {
            card.keys(ui);
        }
        let (pad, button_height) = (text_pad(ui), ui.button_height());
        let paper = Rect {
            height: area.height - (button_height + GAP) as f32,
            ..area
        };
        ui.bordered(paper, style.card_border, style.card);
        let (x, width) = (area.x as i32 + pad, area.width as i32 - 2 * pad);
        let mut y = area.y as i32 + pad;
        y += card.draw_text(ui, style, (x, y, width), enabled);
        let options = card.options();
        if !options.is_empty() {
            y += GAP;
        }
        for (i, (option, is_chosen)) in options.into_iter().enumerate() {
            let inner = width - 2 * GAP;
            let height = ui.text_height(&option, inner, Some(OPTION_ROWS));
            let row = Rect::at(x, y, width, height);
            let hover = enabled && row.contains(ui.input.mouse());
            if hover {
                ui.point(row);
            }
            let mut is_chosen = is_chosen;
            let mut option = option;
            if hover && ui.input.clicked() {
                card.cursor = i;
                card.editor.focused = false;
                card.toggle(i);
                (option, is_chosen) = card.options().swap_remove(i);
            }
            if is_chosen || hover {
                let color = if is_chosen {
                    style.card_chosen
                } else {
                    style.card_hover
                };
                ui.fill(row, color);
            }
            if !card.editor.focused && card.cursor == i {
                ui.outline(row, ui.border, style.card_text);
            }
            let at = (x + GAP, y);
            ui.paragraph(&option, at, inner, Some(OPTION_ROWS), style.card_text);
            y += height;
        }
        let page = card.page;
        let item = &card.question.items[page];
        let microphone = ui.button_width(MIC);
        // The microphone needs to know the page.
        if item.allow_freeform {
            let only_text = item.options.is_empty();
            let focused = card.editor.focused;
            y += GAP + card.layout.rect.height as i32;
            let text = &mut card.replies[page].text;
            let (left, field) = ((x + ui.border) as f32, answer_width(ui, width));
            card.layout.place(ui, text, (left, y), field, FIELD);
            let mode = Mode {
                enabled,
                ..FIELD_MODE
            };
            let mut edit = Text::Edit(text);
            card.editor
                .update(ui, &mut edit, &mut card.layout, FIELD, mode);
            if !enabled || only_text {
                card.editor.focused = focused || only_text;
            }
            let row = card.layout.row_height();
            let button = Rect::at(x + width - microphone, y - row, microphone, row);
            let dictated = self.spoken.is_some();
            self.card = Some(card);
            self.draw_microphone(ui, context, style, button, enabled);
            let Some(after) = self.card.take() else {
                return;
            };
            card = after;
            if self.spoken.is_some() && !dictated {
                card.editor.focused = true;
            }
            let text = &card.replies[page].text;
            draw_field(
                ui,
                style,
                &card.editor,
                &card.layout,
                text,
                ANSWER_PLACEHOLDER,
            );
        } else if self.spoken.is_some() {
            // The dictation goes on for the answer on another page.
            let button = Rect::new(
                area.x + ((area.width as i32 - microphone) / 2) as f32,
                area.bottom() - button_height as f32,
                microphone as f32,
                button_height as f32,
            );
            self.draw_microphone(ui, context, style, button, enabled);
        }
        self.question_buttons(ui, context, style, card, area, enabled);
    }

    fn question_buttons(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        style: &Style,
        mut card: Card,
        area: Rect,
        enabled: bool,
    ) {
        let agent = context.agent;
        let (page, is_last) = (card.page, card.page + 1 == card.question.items.len());
        // The engine takes an answer only after the turn of the question ended.
        let ready = enabled && !agent.summary.turn.is_busy();
        let complete = card.question.is_answered(&card.answers()) && self.spoken.is_none();
        let shift = ui.input.shift();
        let enter = enabled && !shift && ui.input.enter();
        let tab = enabled && ui.input.pressed(Key::KEY_TAB);
        let (size, height) = (ui.button_width(DISMISS), ui.button_height());
        let (x, y) = (area.x as i32, area.bottom() as i32 - height);
        let button = |x| Rect::at(x, y, size, height);
        let running = is_running(agent);
        let left = if running {
            (style.button)(ui, STOP, button(x), enabled, Role::Danger)
        } else {
            (style.button)(ui, DISMISS, button(x), ready, Role::Plain)
        };
        let back =
            page > 0 && (style.button)(ui, BACK, button(x + size + GAP), enabled, Role::Plain);
        let right = button(x + area.width as i32 - size);
        let forward = if is_last {
            (style.button)(ui, SUBMIT, right, ready && complete, Role::Primary)
        } else {
            (style.button)(ui, NEXT, right, enabled, Role::Primary)
        };
        let submits = is_last && ready && complete && (forward || enter);
        if left && running {
            let agent = self.agent;
            self.execute(context, Command::Cancel { agent });
        } else if left || submits {
            if left {
                self.close();
            }
            let (agent, question) = (self.agent, card.question.id);
            let command = if left {
                Command::DismissQuestion { agent, question }
            } else {
                Command::Answer {
                    agent,
                    question,
                    answers: card.answers(),
                }
            };
            if self.execute(context, command).is_some() {
                self.history.scroll = 0;
                if submits {
                    ui.cues.send();
                }
            }
        } else if page > 0 && (back || (tab && shift)) {
            card.show(page - 1, ui.clock.elapsed);
        } else if !is_last && (forward || enter || (tab && !shift)) {
            card.show(page + 1, ui.clock.elapsed);
        }
        self.card = Some(card);
    }

    fn draw_composer(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        style: &Style,
        area: Rect,
        enabled: bool,
    ) {
        let (bottom, right) = (area.bottom() as i32, area.right() as i32);
        let left = area.x + ui.border as f32;
        let width = area.width as i32 - composer_buttons(ui) - 2 * ui.border;
        self.layout
            .place(ui, &self.draft, (left, bottom), width, FIELD);
        let mode = Mode {
            enabled,
            ..FIELD_MODE
        };
        let mut text = Text::Edit(&mut self.draft);
        self.editor
            .update(ui, &mut text, &mut self.layout, FIELD, mode);
        self.editor.focused = true; // The only text field.
        let name = &context.agent.summary.name;
        let hint = format!("Say something to {name}...");
        draw_field(ui, style, &self.editor, &self.layout, &self.draft, &hint);
        let row = self.layout.row_height();
        let (send, microphone) = (ui.button_width(SEND), ui.button_width(MIC));
        let button = Rect::at(
            right - send - GAP - microphone,
            bottom - row,
            microphone,
            row,
        );
        self.draw_microphone(ui, context, style, button, enabled);
        let microphone = button;
        let button = Rect::at(right - send, bottom - row, send, row);
        let enter = enabled && !ui.input.shift() && ui.input.enter();
        if enter && self.spoken.is_some() && context.settings.dictation().recording {
            self.toggle_dictation(ui, context, microphone);
            self.sends_after_dictation = true;
            return;
        }
        let has_text = !self.draft.trim().is_empty();
        // The button stops the turn until there is a prompt to send.
        if is_running(context.agent) && !has_text {
            let clicked = (style.button)(ui, STOP, button, enabled, Role::Danger);
            let since = |at: f64| ui.clock.elapsed - at;
            let is_new = self
                .send_clicked_at
                .is_some_and(|at| since(at) < STOP_AFTER_SEND_SECONDS);
            if clicked && !is_new {
                let agent = self.agent;
                self.execute(context, Command::Cancel { agent });
            }
            return;
        }
        let can_send = enabled && has_text && self.spoken.is_none();
        let clicked = (style.button)(ui, SEND, button, can_send, Role::Primary);
        if clicked {
            self.send_clicked_at = Some(ui.clock.elapsed);
        }
        if clicked || enter {
            self.send(ui, context, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_ends_with_a_space() {
        assert_eq!(command_text("/compact", COMPACT_COMMAND), Some(""));
        assert_eq!(
            command_text(" /compact  keep a", COMPACT_COMMAND),
            Some("keep a")
        );
        assert_eq!(command_text("/compacted", COMPACT_COMMAND), None);
        assert_eq!(command_text("say /compact", COMPACT_COMMAND), None);
    }
}
