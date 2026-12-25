//! The clock on the wall: the theme and the sounds of the floor, and the settings of all floors.

use office_core::account::{AccountState, AccountView, Quota};
use office_core::api::{FloorApi, SettingsApi, VoiceCheck, VoiceView};
use office_core::harness::Harness;
use office_core::models::Model;
use office_core::settings::{FloorSettings, VoiceSettings};
use office_core::theme::{ThemeColors, Themes};

use super::canvas::{Color, Rect};
use super::controls::ButtonKind;
use super::editor::{Editor, Layout, Mode, Shape, Text};
use super::scroll::{Bar, Drag};
use super::{MARGIN, PAD, Ui, columns};
use crate::input::Key;

/// The size of the screen at 1x.
const SCREEN_WIDTH: i32 = 488;
const CASE_RIM: i32 = 24;
const GAP: i32 = PAD;
const ACCOUNT_ROWS: i32 = 28;
const TAB_RULE: i32 = 1;
const SCROLL_WIDTH: i32 = 5;
const WHEEL_LINES: i32 = 3;
const SWATCHES: i32 = 7;
/// The rows of a message beside a button.
const STATUS_ROWS: usize = 2;
const HEALTH_ROWS: usize = 4;
const STATUS_MARK: i32 = 5;
const METER_HEIGHT: i32 = 6;
const METER_MARK_WIDTH: i32 = 2;
const METER_MARK_HEIGHT: i32 = 14;
const QUOTA_NAME_PERCENT: i32 = 45;
const CONTROL_PAD: i32 = 6;

const CASE: &str = "OFFICE CLOCK";
const TITLE: &str = "Office Settings";
const CLOSE: &str = "X";
const TAB: &str = "Tab";
const THEMES: &str = "Color theme";
const THEME: &str = "Theme";
const AUDIO: &str = "Audio Settings";
const SOUNDS: &str = "Sounds";
const ON: &str = "On";
const OFF: &str = "Off";
const REFRESH: &str = "Refresh";
const ENDPOINT: &str = "Endpoint URL";
const SPEECH_MODEL: &str = "Model";
const KEY_VARIABLE: &str = "API key variable";
const OPTIONAL: &str = "Optional";
const HARNESS: &str = "Harness";
const DISPLAY_NAME: &str = "Display name";
const MODEL_ID: &str = "Model ID";
const MODEL_ID_HINT: &str = "Model ID from harness";
const SAVE: &str = "Save";
const SAVED: &str = "Saved.";
const ADD_MODEL: &str = "Add model";
const MODEL_ADDED: &str = "Model added.";
const MODEL_REMOVED: &str = "Model removed.";
const NO_MODELS: &str = "No models for this harness.";
const REMOVE: &str = "Remove";

const HARNESSES: [Harness; 5] = [
    Harness::Codex,
    Harness::Claude,
    Harness::Agy,
    Harness::Pi,
    Harness::Copilot,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Office,
    Accounts,
    Dictation,
    Models,
}

impl Page {
    const ALL: [Self; 4] = [Self::Office, Self::Accounts, Self::Dictation, Self::Models];

    const fn label(self) -> &'static str {
        match self {
            Self::Office => "Office",
            Self::Accounts => "Accounts",
            Self::Dictation => "Dictation",
            Self::Models => "Models",
        }
    }
}

/// What the window reads and changes.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub floor: &'a dyn FloorApi,
    pub settings: &'a dyn SettingsApi,
    pub themes: &'a Themes,
    /// Why this app has no browser review.
    pub browser_issue: Option<&'a str>,
}

#[derive(Clone, Debug)]
struct Feedback {
    text: String,
    is_error: bool,
}

impl Feedback {
    fn new(text: impl Into<String>, is_error: bool) -> Self {
        Self {
            text: text.into(),
            is_error,
        }
    }

    fn of(result: Result<(), String>, done: &str) -> Self {
        match result {
            Ok(()) => Self::new(done, false),
            Err(error) => Self::new(error, true),
        }
    }
}

/// The state of a part of the dictation.
struct Health {
    text: String,
    tone: Tone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Good,
    Checking,
    Bad,
}

impl Health {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }

    fn recorder(voice: &VoiceView) -> Self {
        match &voice.recorder_unavailable {
            Some(problem) => Self::new(Tone::Bad, problem),
            None => Self::new(Tone::Good, format!("{} available", voice.recorder)),
        }
    }

    fn microphone(voice: &VoiceView) -> Self {
        match &voice.microphone {
            VoiceCheck::Checking => Self::new(Tone::Checking, "Checking the default microphone..."),
            VoiceCheck::Ready => Self::new(Tone::Good, "Input detected"),
            VoiceCheck::Failed(error) => Self::new(Tone::Bad, error),
            VoiceCheck::NotChecked => Self::new(Tone::Bad, "Microphone not detected."),
        }
    }

    /// `None` if the service works.
    fn service(voice: &VoiceView) -> Option<Self> {
        if let Some(warning) = &voice.warning {
            return Some(Self::new(Tone::Bad, warning));
        }
        match &voice.check {
            VoiceCheck::Ready => None,
            VoiceCheck::Checking => Some(Self::new(Tone::Checking, "Checking speech-to-text...")),
            VoiceCheck::Failed(error) => Some(Self::new(Tone::Bad, error)),
            VoiceCheck::NotChecked => Some(Self::new(
                Tone::Bad,
                "Speech-to-text endpoint not configured.",
            )),
        }
    }
}

/// The open window.
#[derive(Debug)]
pub struct Settings {
    page: Page,
    offset: i32,
    drag: Drag,
    /// The click that opened the window must not use its controls.
    opening: bool,
    /// Why the saved settings of the floor are not usable.
    notice: Option<String>,
    speech: VoiceSettings,
    speech_fields: [Editor; 3],
    speech_feedback: Option<Feedback>,
    harness: Harness,
    harness_open: bool,
    model: Model,
    model_fields: [Editor; 2],
    model_feedback: Option<Feedback>,
    accounts_checked: bool,
    microphone_checked: bool,
}

fn no_model() -> Model {
    Model {
        id: String::new(),
        label: String::new(),
    }
}

impl Settings {
    pub fn open(settings: &dyn SettingsApi, notice: Option<String>) -> Self {
        settings.refresh_content();
        Self {
            page: Page::Office,
            offset: 0,
            drag: Drag::default(),
            opening: true,
            notice,
            speech: settings.voice().settings,
            speech_fields: Default::default(),
            speech_feedback: None,
            harness: HARNESSES[0],
            harness_open: false,
            model: no_model(),
            model_fields: Default::default(),
            model_feedback: None,
            accounts_checked: false,
            microphone_checked: false,
        }
    }

    fn select(&mut self, page: Page, settings: &dyn SettingsApi) {
        self.page = page;
        self.offset = 0;
        self.drag = Drag::default();
        self.speech_fields = Default::default();
        self.model_fields = Default::default();
        self.harness_open = false;
        if page == Page::Accounts && !std::mem::replace(&mut self.accounts_checked, true) {
            settings.refresh_content();
            settings.refresh_accounts();
        }
        if page == Page::Dictation && !std::mem::replace(&mut self.microphone_checked, true) {
            settings.check_microphone();
        }
    }

    /// Draw the window. Returns false if it must close.
    pub fn update(&mut self, ui: &mut Ui, context: &Context) -> bool {
        let accept = ui.accept && !std::mem::take(&mut self.opening);
        ui.accept = accept;
        let button = control_height(ui);
        let fit = ui.width - 2 * MARGIN - CASE_RIM;
        let measure = Rect::at(0, 0, fit.min(SCREEN_WIDTH) - 2 * GAP, 0);
        let height = match self.page {
            Page::Accounts => ACCOUNT_ROWS * ui.line,
            _ => self.body(ui, context, measure, false),
        };
        let header = 2 * (button + GAP) + TAB_RULE;
        let case = ui.case(CASE, SCREEN_WIDTH, height + header + 2 * GAP);
        let content = case.screen.shrink(GAP as f32);

        let mut right = content.right();
        let y = content.y + ((button - ui.button_height()) / 2) as f32;
        let close = ui.from_right(&mut right, y, CLOSE);
        let mut closes = ui.button(CLOSE, "", close, true, ButtonKind::Plain);
        let columns = (content.width as i32 - close.width as i32) / ui.cell;
        let y = content.y as i32 + (button - ui.line) / 2;
        let heading = ui.theme.heading;
        ui.text(TITLE, content.x as i32, y, columns, heading);
        let tabs = Rect {
            y: content.y + (button + GAP) as f32,
            height: button as f32,
            ..content
        };
        let next = self.tabs(ui, tabs);
        let split = content.y + (header - GAP / 2) as f32;
        let border = ui.theme.border;
        thin_rule(
            ui,
            content.x as i32,
            content.right() as i32,
            split as i32,
            border,
        );

        let area = Rect {
            y: content.y + header as f32,
            height: content.height - header as f32,
            ..content
        };
        if area.height > 0.0 && area.width > (SCROLL_WIDTH + GAP) as f32 {
            let mut height = self.body(ui, context, area, false);
            if height > area.height as i32 && self.page != Page::Office {
                let narrow = Rect {
                    width: area.width - (SCROLL_WIDTH + GAP / 2) as f32,
                    ..area
                };
                height = self.body(ui, context, narrow, false);
            }
            let clip = self.scroll(ui, area, height);
            let body = Rect {
                y: clip.y - self.offset as f32,
                ..clip
            };
            ui.accept = accept && !self.drag.is_active();
            ui.begin_clip(clip);
            self.body(ui, context, body, true);
            ui.end_clip();
            ui.accept = accept;
        }
        ui.scanlines(case.screen);
        closes |= ui.input.clicked() && !case.outer.contains(ui.input.mouse());
        closes |= ui.input.pressed(Key::KEY_ESCAPE);
        if next != self.page {
            self.select(next, context.settings);
        }
        ui.accept = true;
        !(accept && closes)
    }

    fn tabs(&self, ui: &mut Ui, area: Rect) -> Page {
        let count = Page::ALL.len() as f32;
        let gap = (GAP / 2) as f32;
        let width = (area.width - (count - 1.0) * gap) / count;
        let mut next = self.page;
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let tab = Rect {
                x: area.x + i as f32 * (width + gap),
                width,
                ..area
            };
            let selected = page == self.page;
            let hover = ui.hovers(tab);
            let theme = &ui.theme;
            let (fill, text) = if selected {
                (theme.accent, theme.accent_text)
            } else {
                (theme.button, theme.text)
            };
            let border = if selected || hover {
                theme.accent_border
            } else {
                theme.button_border
            };
            ui.fill(tab, fill);
            ui.outline(tab, if selected { 2 } else { 1 }, border);
            let room = width as i32 / ui.cell - 1;
            let used = columns(page.label()).min(room) * ui.cell;
            let x = (tab.x + (width - used as f32) / 2.0) as i32;
            let y = (tab.y + ((tab.height as i32 - ui.line) / 2) as f32) as i32;
            ui.text(page.label(), x, y, room, text);
            if ui.is_clicked(TAB, page.label(), tab) {
                next = page;
            }
        }
        next
    }

    /// Returns the area of the content beside the scrollbar.
    fn scroll(&mut self, ui: &mut Ui, area: Rect, height: i32) -> Rect {
        let bar = Bar {
            track: Rect {
                x: area.right() - SCROLL_WIDTH as f32,
                width: SCROLL_WIDTH as f32,
                ..area
            },
            visible: area.height as i32,
            content: height,
            minimum: ui.line,
        };
        let limit = bar.limit();
        if ui.hovers(area) {
            self.offset -= (ui.input.wheel() * (WHEEL_LINES * ui.line) as f32) as i32;
        }
        self.offset = self.offset.clamp(0, limit);
        if limit == 0 {
            self.drag = Drag::default();
            return area;
        }
        let hover = ui.hovers(bar.track);
        let thumb = ui.scroll_bar(&bar, hover, &mut self.drag, &mut self.offset);
        let color = ui.theme.border_active;
        ui.fill(thumb, color);
        Rect {
            width: area.width - (SCROLL_WIDTH + GAP / 2) as f32,
            ..area
        }
    }

    /// Draw the page, or only measure it. Returns its height.
    fn body(&mut self, ui: &mut Ui, context: &Context, area: Rect, draws: bool) -> i32 {
        let mut sheet = Sheet {
            x: area.x as i32,
            y: area.y as i32,
            width: area.width as i32,
            line: ui.line,
            draws,
            ui,
        };
        match self.page {
            Page::Office => self.office(&mut sheet, context, area),
            Page::Accounts => accounts(&mut sheet, context.settings),
            Page::Dictation => self.dictation(&mut sheet, context.settings),
            Page::Models => self.models(&mut sheet, context.settings),
        }
        sheet.y - area.y as i32
    }

    fn office(&mut self, sheet: &mut Sheet, context: &Context, area: Rect) {
        let line = sheet.line;
        let label = line + GAP / 2;
        let row_height = line + 2 * GAP;
        let muted = sheet.ui.theme.muted;
        sheet.text(THEMES, sheet.x, sheet.y, sheet.width, muted);
        sheet.y += label;

        let settings = context.floor.settings();
        let themes = context.themes.all();
        let wanted = settings.theme.as_deref();
        let found = wanted.and_then(|id| context.themes.find(id));
        let current = &found.unwrap_or(context.themes.default_theme()).id;
        let mut chosen = None;
        for (i, theme) in themes.iter().enumerate() {
            let row = Rect::new(area.x, sheet.y as f32, area.width, row_height as f32);
            if sheet.draws {
                let room = area.width as i32 - (SWATCHES * line + GAP) - 2 * GAP;
                let columns = room / sheet.ui.cell;
                if option(
                    sheet.ui,
                    row,
                    THEME,
                    &theme.name,
                    theme.id == *current,
                    columns,
                ) {
                    chosen = Some(i);
                }
                swatches(sheet.ui, &theme.colors, row);
            }
            sheet.y += row_height + GAP / 2;
        }
        if sheet.draws && sheet.ui.accept {
            let input = &sheet.ui.input;
            let step = i32::from(input.step(Key::KEY_DOWN)) - i32::from(input.step(Key::KEY_UP));
            let position = themes.iter().position(|theme| theme.id == *current);
            let next = position.map_or(0, |position| position as i32) + step;
            if step != 0 && (0..themes.len() as i32).contains(&next) {
                chosen = Some(next as usize);
            }
        }

        sheet.y += GAP;
        sheet.text(AUDIO, sheet.x, sheet.y, sheet.width, muted);
        sheet.y += label;
        let row = Rect::new(area.x, sheet.y as f32, area.width, row_height as f32);
        let mut toggled = false;
        if sheet.draws {
            let ui = &mut *sheet.ui;
            let sounds = settings.sounds;
            let value = if sounds { ON } else { OFF };
            let used = columns(value);
            let room = (area.width as i32 - 2 * GAP) / ui.cell - used - 1;
            toggled = option(ui, row, SOUNDS, SOUNDS, sounds, room);
            let color = if sounds {
                ui.theme.accent_text
            } else {
                ui.theme.text
            };
            let x = row.right() as i32 - GAP - used * ui.cell;
            ui.text(value, x, sheet.y + GAP, used, color);
        }
        sheet.y += row_height;
        if let Some(issue) = context.browser_issue {
            sheet.y += GAP;
            sheet.text(issue, sheet.x, sheet.y, sheet.width, muted);
            sheet.y += line;
        }
        if let Some(notice) = &self.notice {
            sheet.y += GAP;
            let color = sheet.ui.theme.danger_text;
            sheet.text(notice, sheet.x, sheet.y, sheet.width, color);
            sheet.y += line;
            sheet.ui.cues.error(notice);
        }
        // The engine reports a file that it cannot write.
        if let Some(chosen) = chosen {
            context.floor.save_settings(FloorSettings {
                theme: Some(themes[chosen].id.clone()),
                ..settings
            });
            self.notice = None;
        } else if toggled {
            context.floor.save_settings(FloorSettings {
                sounds: !settings.sounds,
                ..settings
            });
            self.notice = None;
        }
    }

    fn dictation(&mut self, sheet: &mut Sheet, settings: &dyn SettingsApi) {
        sheet.heading(Page::Dictation.label());
        let voice = settings.voice();
        let (recorder, microphone) = (Health::recorder(&voice), Health::microphone(&voice));
        let half = (sheet.width - GAP) / 2;
        let rest = sheet.width - half - GAP;
        let rows = |text: &str, width: i32| {
            sheet
                .ui
                .text_height(text, width - 3 * GAP, Some(HEALTH_ROWS))
        };
        let height = rows(&recorder.text, half).max(rows(&microphone.text, rest));
        let height = 2 * GAP + sheet.line + height;
        sheet.health("Recorder", &recorder, (sheet.x, half, height));
        sheet.health(
            "Microphone",
            &microphone,
            (sheet.x + half + GAP, rest, height),
        );
        sheet.y += height + GAP;

        let step = sheet.line + control_height(sheet.ui) + GAP;
        sheet.card(3 * step + STATUS_ROWS as i32 * sheet.line + 2 * GAP);
        sheet.x += GAP;
        sheet.y += GAP;
        sheet.width -= 2 * GAP;
        let speech = &mut self.speech;
        let fields = [
            (ENDPOINT, "", &mut speech.url),
            (SPEECH_MODEL, OPTIONAL, &mut speech.model),
            (KEY_VARIABLE, OPTIONAL, &mut speech.key_env),
        ];
        for ((name, hint, value), editor) in fields.into_iter().zip(&mut self.speech_fields) {
            sheet.field(name, hint, editor, value, (sheet.x, sheet.width));
            sheet.y += step;
        }
        let save = sheet.right_button(SAVE);
        if sheet.button(SAVE, "", save, true) {
            let result = settings.save_voice(self.speech.clone());
            if result.is_ok() {
                settings.check_voice(self.speech.clone());
                settings.check_microphone();
            }
            self.speech_feedback = Some(Feedback::of(result, SAVED));
        }
        let voice = settings.voice();
        let service = Health::service(&voice);
        let has_service = !voice.settings.url.is_empty();
        let mut feedback = self.speech_feedback.clone();
        match &feedback {
            Some(Feedback {
                is_error: false, ..
            }) if has_service || voice.warning.is_some() => {
                if let Some(Health { text, tone }) = service {
                    feedback = Some(Feedback::new(text, tone == Tone::Bad));
                }
            }
            None => {
                let warning = voice.warning;
                feedback = warning.map(|warning| Feedback::new(warning, true));
            }
            Some(_) => {}
        }
        sheet.feedback(feedback.as_ref(), sheet.x, save.x as i32 - sheet.x - GAP);
        sheet.y += STATUS_ROWS as i32 * sheet.line + GAP;
    }

    fn change_model(&mut self, settings: &dyn SettingsApi, result: Result<(), String>, done: &str) {
        // The state of the Pi account depends on its models.
        if result.is_ok() && self.harness == Harness::Pi && self.accounts_checked {
            settings.refresh_accounts();
        }
        self.model_feedback = Some(Feedback::of(result, done));
    }

    fn models(&mut self, sheet: &mut Sheet, settings: &dyn SettingsApi) {
        sheet.heading(Page::Models.label());
        let catalog = settings.models();
        let warning = settings.models_warning();
        let list = catalog.models(self.harness);
        let control = control_height(sheet.ui);
        let (line, status) = (sheet.line, STATUS_ROWS as i32 * sheet.line);
        let row = control + GAP / 2;
        let model_height = 2 * line + GAP / 2;
        let has_problem = warning.is_some() || list.is_empty();
        let options = if self.harness_open {
            HARNESSES.len() as i32 * row
        } else {
            0
        };
        let problem = if has_problem { status } else { 0 };
        let rows = list.len() as i32 * model_height + problem;
        sheet.card(line + row + options + rows + 3 * GAP);
        sheet.x += GAP;
        sheet.width -= 2 * GAP;
        sheet.y += GAP;
        let color = sheet.ui.theme.text;
        sheet.text(HARNESS, sheet.x, sheet.y, sheet.width, color);
        sheet.y += line;
        let area = Rect::at(sheet.x, sheet.y, sheet.width, control);
        let mut toggled = self.harness_box(sheet, area);
        sheet.y += row;
        let mut selected = self.harness;
        if self.harness_open {
            for harness in HARNESSES {
                let area = Rect::at(sheet.x, sheet.y, sheet.width, control);
                if sheet.button(harness.label(), "", area, false) {
                    selected = harness;
                    toggled = true;
                }
                sheet.y += row;
            }
        }

        sheet.y += GAP / 2;
        if has_problem {
            let feedback = match warning {
                Some(warning) => Feedback::new(warning, true),
                None => Feedback::new(NO_MODELS, false),
            };
            sheet.feedback(Some(&feedback), sheet.x, sheet.width);
            sheet.y += status;
        }
        let mut removed = None;
        for model in list {
            let theme = &sheet.ui.theme;
            let (text, muted, border) = (theme.text, theme.muted, theme.border);
            sheet.rule(border);
            let mut action = sheet.right_button(REMOVE);
            action.y += ((model_height - control) / 2) as f32;
            let width = action.x as i32 - sheet.x - GAP;
            sheet.text(model.name(), sheet.x, sheet.y, width, text);
            if !model.label.is_empty() {
                sheet.text(&model.id, sheet.x, sheet.y + line, width, muted);
            }
            if sheet.button(REMOVE, &model.id, action, false) {
                removed = Some(model.id.clone());
            }
            sheet.y += model_height;
        }
        if let Some(id) = removed {
            let result = settings.remove_model(self.harness, &id);
            self.change_model(settings, result, MODEL_REMOVED);
        }
        sheet.y += 3 * GAP;

        // The form has its own card, with the padding outside of the fields.
        sheet.x -= GAP;
        sheet.y -= GAP;
        sheet.width += 2 * GAP;
        sheet.card(line + control + 3 * GAP + status);
        sheet.x += GAP;
        sheet.y += GAP;
        sheet.width -= 2 * GAP;
        let half = (sheet.width - GAP) / 2;
        let [label, id] = &mut self.model_fields;
        let place = (sheet.x, half);
        sheet.field(DISPLAY_NAME, OPTIONAL, label, &mut self.model.label, place);
        let place = (sheet.x + half + GAP, sheet.width - half - GAP);
        sheet.field(MODEL_ID, MODEL_ID_HINT, id, &mut self.model.id, place);
        sheet.y += line + control + GAP;
        let add = sheet.right_button(ADD_MODEL);
        if sheet.button(ADD_MODEL, "", add, true) {
            let result = settings.add_model(self.harness, self.model.clone());
            if result.is_ok() {
                self.model = no_model();
                self.model_fields = Default::default();
            }
            self.change_model(settings, result, MODEL_ADDED);
        }
        let width = add.x as i32 - sheet.x - GAP;
        sheet.feedback(self.model_feedback.as_ref(), sheet.x, width);
        sheet.y += status + GAP;
        if selected != self.harness {
            self.harness = selected;
            self.harness_open = false;
            self.model = no_model();
            self.model_fields = Default::default();
            self.model_feedback = None;
        } else if toggled {
            self.harness_open = !self.harness_open;
        }
    }

    fn harness_box(&self, sheet: &mut Sheet, area: Rect) -> bool {
        if !sheet.draws {
            return false;
        }
        let ui = &mut *sheet.ui;
        let theme = &ui.theme;
        let border = if ui.hovers(area) || self.harness_open {
            theme.accent_border
        } else {
            theme.border
        };
        let (fill, text) = (theme.input, theme.text);
        ui.bordered(area, border, fill);
        let y = (area.y + (area.height - ui.line as f32) / 2.0) as i32;
        let x = area.x as i32 + GAP;
        let width = area.width as i32 - 3 * GAP;
        ui.text(self.harness.label(), x, y, width / ui.cell, text);
        let arrow = if self.harness_open { "^" } else { "v" };
        ui.text(arrow, x + width, y, 2 * GAP / ui.cell, text);
        ui.is_clicked(HARNESS, "", area)
    }
}

fn control_height(ui: &Ui) -> i32 {
    ui.line + 2 * CONTROL_PAD
}

fn thin_rule(ui: &mut Ui, left: i32, right: i32, y: i32, color: Color) {
    ui.fill(Rect::at(left, y, right - left, 1), color);
}

/// A row that can be on or off. Returns true for a click.
fn option(ui: &mut Ui, row: Rect, name: &str, label: &str, active: bool, columns: i32) -> bool {
    let hover = ui.hovers(row);
    let theme = &ui.theme;
    let (fill, text) = if active {
        (theme.accent, theme.accent_text)
    } else if hover {
        (theme.panel, theme.text)
    } else {
        (theme.input, theme.text)
    };
    let border = if active || hover {
        theme.accent_border
    } else {
        theme.border
    };
    ui.fill(row, fill);
    ui.outline(row, ui.border, border);
    let mark = if active { "x" } else { " " };
    let (x, y) = (row.x as i32 + GAP, row.y as i32 + GAP);
    ui.text(&format!("[{mark}] {label}"), x, y, columns, text);
    ui.is_clicked(name, label, row)
}

fn swatches(ui: &mut Ui, colors: &ThemeColors, row: Rect) {
    let border = ui.theme.border;
    let size = ui.line as f32;
    let right = row.right() - GAP as f32;
    let colors: [Color; SWATCHES as usize] = [
        colors.casing,
        colors.screen,
        colors.accent,
        colors.text,
        colors.heading,
        colors.accent_border,
        colors.danger_solid,
    ];
    for (i, color) in colors.into_iter().enumerate() {
        let x = right - (SWATCHES - i as i32) as f32 * size;
        let y = row.y + (row.height - size) / 2.0;
        let area = Rect::new(x, y, size, size);
        ui.fill(area, color);
        ui.outline(area, 1, border);
    }
}

fn accounts(sheet: &mut Sheet, settings: &dyn SettingsApi) {
    let reload = sheet.right_button(REFRESH);
    sheet.heading(Page::Accounts.label());
    let accounts = settings.accounts();
    for harness in HARNESSES {
        if let Some(account) = accounts.iter().find(|account| account.harness == harness) {
            sheet.account(settings, account);
        }
    }
    if sheet.button(REFRESH, "", reload, false) {
        settings.refresh_content();
        settings.refresh_accounts();
    }
}

fn account_status(settings: &dyn SettingsApi, view: &AccountView) -> String {
    let is_pi = view.harness == Harness::Pi;
    if is_pi && settings.models().models(Harness::Pi).is_empty() {
        let warning = settings.models_warning();
        return warning.unwrap_or_else(|| "Add a Pi model in Models.".into());
    }
    match view.account.state {
        AccountState::Connected if is_pi => "Ready",
        AccountState::Connected => "Signed in",
        AccountState::Checking => "Checking sign-in...",
        AccountState::SignedOut => "Signed out",
        AccountState::Unavailable => "Account check failed.",
    }
    .into()
}

fn quota_name(quota: &Quota) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const WEEK: u64 = 7 * DAY;
    if let Some(label) = quota.label {
        return label.into();
    }
    match quota.period_seconds {
        None | Some(0) => "Usage limit".into(),
        Some(WEEK) => "Weekly limit".into(),
        Some(period) if period % DAY == 0 => format!("{}-day limit", period / DAY),
        Some(period) if period % HOUR == 0 => format!("{}-hour limit", period / HOUR),
        Some(period) if period % MINUTE == 0 => format!("{}-min limit", period / MINUTE),
        Some(period) => format!("{period}-sec limit"),
    }
}

/// The part of the period that is over, from 0 to 1.
fn quota_elapsed(quota: &Quota, now: i64) -> Option<f64> {
    let period = quota.period_seconds.filter(|period| *period > 0)?;
    let reset = quota.reset_at.filter(|reset| *reset > 0)?;
    let left = (reset - now) as f64 / period as f64;
    Some((1.0 - left).clamp(0.0, 1.0))
}

/// A page under construction. Without `draws`, it only finds its height.
struct Sheet<'a> {
    ui: &'a mut Ui,
    x: i32,
    y: i32,
    width: i32,
    line: i32,
    draws: bool,
}

impl Sheet<'_> {
    fn text(&mut self, text: &str, x: i32, y: i32, width: i32, color: Color) {
        if self.draws && width > 0 {
            let columns = width / self.ui.cell;
            self.ui.text(text, x, y, columns, color);
        }
    }

    fn heading(&mut self, title: &str) {
        let color = self.ui.theme.heading;
        self.text(title, self.x, self.y, self.width, color);
        self.y += control_height(self.ui) + GAP;
    }

    /// A box from here down.
    fn card(&mut self, height: i32) {
        let area = Rect::at(self.x, self.y, self.width, height);
        self.panel(area);
    }

    fn panel(&mut self, area: Rect) {
        if self.draws {
            let (border, fill) = (self.ui.theme.border, self.ui.theme.panel);
            self.ui.bordered(area, border, fill);
        }
    }

    /// A line above the next row.
    fn rule(&mut self, color: Color) {
        if self.draws {
            let (left, right) = (self.x, self.x + self.width);
            thin_rule(self.ui, left, right, self.y - GAP / 4, color);
        }
    }

    fn right_button(&self, label: &str) -> Rect {
        let width = self.ui.button_width(label);
        let height = control_height(self.ui);
        Rect::at(self.x + self.width - width, self.y, width, height)
    }

    fn button(&mut self, label: &str, item: &str, area: Rect, primary: bool) -> bool {
        if !self.draws {
            return false;
        }
        let ui = &mut *self.ui;
        let hover = ui.hovers(area);
        let theme = &ui.theme;
        let (fill, border, text) = if primary {
            (theme.primary, theme.primary_border, theme.primary_text)
        } else {
            (theme.button, theme.button_border, theme.text)
        };
        let border = if hover { theme.accent_border } else { border };
        ui.fill(area, fill);
        ui.outline(area, 1, border);
        let room = area.width as i32 / ui.cell;
        let left = (area.width - (columns(label) * ui.cell) as f32) / 2.0;
        let x = (area.x + left.max(0.0)) as i32;
        let y = (area.y + (area.height - ui.line as f32) / 2.0) as i32;
        ui.text(label, x, y, room, text);
        ui.is_clicked(label, item, area)
    }

    fn feedback(&mut self, feedback: Option<&Feedback>, x: i32, width: i32) {
        if let Some(Feedback { text, is_error }) = feedback.filter(|_| self.draws) {
            let theme = &self.ui.theme;
            let color = if *is_error {
                theme.danger_text
            } else {
                theme.muted
            };
            let at = (x, self.y);
            self.ui.paragraph(text, at, width, Some(STATUS_ROWS), color);
        }
    }

    /// A field of one line below its name.
    fn field(
        &mut self,
        name: &str,
        hint: &str,
        editor: &mut Editor,
        value: &mut String,
        (x, width): (i32, i32),
    ) {
        let color = self.ui.theme.text;
        self.text(name, x, self.y, width, color);
        let ui = &mut *self.ui;
        let border = ui.border;
        if !self.draws || width <= 2 * border {
            return;
        }
        let height = control_height(ui);
        let area = Rect::at(x, self.y + self.line, width, height);
        let shape = Shape::Line { height };
        let mut layout = Layout::default();
        let place = ((x + border) as f32, area.y as i32);
        layout.place(ui, value, place, width - 2 * border, shape);
        editor.keep_caret(value);
        ui.is_clicked(name, "", area);
        if ui.accept {
            let mode = Mode {
                enabled: true,
                enter_adds_line: false,
            };
            editor.update(ui, &mut Text::Edit(value), &mut layout, shape, mode);
        }
        let theme = &ui.theme;
        let (fill, edge) = if editor.focused {
            (theme.input, theme.accent_border)
        } else {
            (theme.input, theme.border)
        };
        ui.fill(area, fill);
        ui.outline(area, 1, edge);
        editor.draw(ui, &layout, value, hint, true);
    }

    fn health(&mut self, name: &str, health: &Health, (x, width, height): (i32, i32, i32)) {
        self.panel(Rect::at(x, self.y, width, height));
        let theme = &self.ui.theme;
        let heading = theme.heading;
        let ink = match health.tone {
            Tone::Good => theme.ok_text,
            Tone::Checking => theme.muted,
            Tone::Bad => theme.danger_text,
        };
        self.text(name, x + GAP, self.y + GAP, width - 2 * GAP, heading);
        if self.draws {
            let y = self.y + GAP + self.line;
            self.mark(x + GAP, y, ink);
            let (at, width) = ((x + 2 * GAP, y), width - 3 * GAP);
            let limit = Some(HEALTH_ROWS);
            self.ui.paragraph(&health.text, at, width, limit, ink);
        }
    }

    /// A small square in the middle of a line.
    fn mark(&mut self, x: i32, y: i32, color: Color) {
        let y = y + (self.line - STATUS_MARK) / 2;
        self.ui
            .fill(Rect::at(x, y, STATUS_MARK, STATUS_MARK), color);
    }

    fn account(&mut self, settings: &dyn SettingsApi, view: &AccountView) {
        let missing = view.unavailable.clone();
        let missing = missing.or_else(|| settings.harness_problem(view.harness));
        let state = view.account.state;
        let is = |other| missing.is_none() && state == other;
        let signed_in = is(AccountState::Connected);
        let signed_out = is(AccountState::SignedOut);
        let pending = is(AccountState::Checking);
        let status = missing.unwrap_or_else(|| account_status(settings, view));
        let quotas: &[Quota] = if signed_in { &view.account.quotas } else { &[] };
        let (cell, line, label) = (self.ui.cell, self.line, view.harness.label());
        let (x, width) = (self.x + GAP, self.width - 2 * GAP);
        let badge_width = (columns(&status) + 1) * cell;
        let has_badge =
            (signed_in || signed_out) && width >= badge_width + (columns(label) + 1) * cell;
        let status_height = if has_badge {
            0
        } else {
            self.ui.text_height(&status, width, Some(STATUS_ROWS))
        };
        let usage = if !quotas.is_empty() {
            quotas.len() as i32 * (2 * line + GAP / 2)
        } else if signed_in || signed_out {
            line
        } else {
            0
        };
        let height = 2 * GAP + line + status_height + usage;
        let end = self.y + height + GAP / 2;
        self.card(height);
        self.y += GAP;
        let theme = &self.ui.theme;
        let (heading, muted, border) = (theme.heading, theme.muted, theme.border);
        let ink = if signed_in {
            theme.ok_text
        } else {
            theme.run_text
        };
        let room = if has_badge {
            width - badge_width - cell
        } else {
            width
        };
        self.text(label, x, self.y, room, heading);
        if has_badge && self.draws {
            let left = x + width - badge_width;
            self.mark(left, self.y, ink);
            self.text(&status, left + cell, self.y, badge_width - cell, ink);
        }
        self.y += line;
        if !has_badge {
            let feedback = Feedback::new(status, !signed_in && !pending);
            self.feedback(Some(&feedback), x, width);
        }
        self.y += status_height;
        if signed_out {
            self.text("Limits unavailable.", x, self.y, width, muted);
        } else if signed_in && quotas.is_empty() {
            let usage = if view.checking {
                "Checking usage limits..."
            } else {
                "No usage limits reported."
            };
            self.text(usage, x, self.y, width, muted);
        }
        for (i, quota) in quotas.iter().enumerate() {
            if self.draws && i > 0 {
                thin_rule(self.ui, x, x + width, self.y - GAP / 4, border);
            }
            self.quota(quota, x, width);
        }
        self.y = end;
    }

    fn quota(&mut self, quota: &Quota, x: i32, width: i32) {
        let theme = &self.ui.theme;
        let (text, muted, input, bar) = (theme.text, theme.muted, theme.input, theme.accent_border);
        let used = format!("{:.0}% used", quota.percent_used);
        let left = width * QUOTA_NAME_PERCENT / 100;
        let right = columns(&used) * self.ui.cell;
        let track = width - left - right - 2 * GAP;
        self.text(&quota_name(quota), x, self.y, left, text);
        self.text(&used, x + width - right, self.y, right, muted);
        if self.draws && track > 0 {
            let start = x + left + GAP;
            let y = self.y as f32 + (self.line - METER_HEIGHT) as f32 / 2.0;
            let (height, width) = (METER_HEIGHT as f32, track as f32);
            let area = Rect::new(start as f32, y, width, height);
            self.ui.fill(area, input);
            let part = quota.percent_used.clamp(0.0, 100.0) as f32 / 100.0;
            let fill = Rect {
                width: width * part,
                ..area
            };
            self.ui.fill(fill, bar);
            let elapsed = quota_elapsed(quota, self.ui.clock.now);
            if let Some(elapsed) = elapsed.filter(|_| track > METER_MARK_WIDTH) {
                let offset = (elapsed * f64::from(track - METER_MARK_WIDTH) + 0.5) as i32;
                let y = self.y + (self.line - METER_MARK_HEIGHT) / 2;
                let mark = Rect::at(start + offset, y, METER_MARK_WIDTH, METER_MARK_HEIGHT);
                self.ui.fill(mark, text);
            }
        }
        let reset = quota.reset_at.and_then(|at| self.ui.clock.reset_text(at));
        if let Some(reset) = reset {
            self.text(&reset, x, self.y + self.line, width, muted);
        }
        self.y += 2 * self.line + GAP / 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quota(period_seconds: Option<u64>, reset_at: Option<i64>) -> Quota {
        Quota {
            percent_used: 10.0,
            period_seconds,
            reset_at,
            label: None,
        }
    }

    #[test]
    fn a_quota_has_the_name_of_its_period() {
        let name = |period| quota_name(&quota(period, None));
        assert_eq!(name(None), "Usage limit");
        assert_eq!(name(Some(18_000)), "5-hour limit");
        assert_eq!(name(Some(604_800)), "Weekly limit");
        assert_eq!(name(Some(172_800)), "2-day limit");
        assert_eq!(name(Some(90)), "90-sec limit");
        assert_eq!(name(Some(180)), "3-min limit");
    }

    #[test]
    fn the_mark_shows_the_elapsed_part() {
        assert_eq!(quota_elapsed(&quota(Some(100), Some(75)), 0), Some(0.25));
        assert_eq!(quota_elapsed(&quota(Some(100), Some(500)), 0), Some(0.0));
        assert_eq!(quota_elapsed(&quota(Some(100), Some(5)), 50), Some(1.0));
        assert_eq!(quota_elapsed(&quota(None, Some(5)), 0), None);
    }
}
