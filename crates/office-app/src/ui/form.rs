//! The form that hires an agent and changes its settings.

use office_core::agent::{AVATAR_COUNT, AgentSummary, Avatar};
use office_core::api::{AgentForm, AgentView, FloorView, SettingsApi};
use office_core::content::{Prompt, SkillId};
use office_core::harness::{
    AUTO_COMPACT_DEFAULT, AgentConfig, Harness, Thinking, parse_threshold, threshold_text,
};
use office_core::ids::AgentId;
use office_core::models::Model;

use super::canvas::{Color, Rect, Shade};
use super::controls::{FIELD_PAD, LIST_BAR_SPACE};
use super::editor::{Editor, FIELD_HEIGHT};
use super::microphone::{MIC, Voice};
use super::scroll::Drag;
use super::{GAP, Ui, columns, menu};
use crate::input::Key;

const PROMPT_ROWS: i32 = 4;
const PORTRAIT: f32 = 32.0;
const AVATAR_COLUMNS: u8 = 8;
const AVATAR_ROWS: u8 = AVATAR_COUNT.div_ceil(AVATAR_COLUMNS);
const AVATAR_GAP: f32 = 2.0;
/// Of the row for the token count.
const THRESHOLD_PART: f32 = 0.36;
/// The labeled rows of the left column above the last one, without the picture.
const LEFT_ROWS: i32 = 5;
const WHEEL_LINES: i32 = 2;
/// A padlock has 7 parts of the 9 parts of a line.
const LOCK_LINE_PARTS: i32 = 9;
const LOCK_PARTS: i32 = 7;
/// Of the panel color over a picture that the user cannot choose.
const LOCKED_FADE: f32 = 0.45;
const TAKEN_FADE: f32 = 0.7;

const NAME: &str = "Name";
const REPORTS_TO: &str = "Reports to";
const LOOK: &str = "Look";
const HARNESS: &str = "Harness";
const MODEL: &str = "Model";
const THINKING: &str = "Thinking";
const THRESHOLD: &str = "Auto-compact at";
const AUTO_CLAIM: &str = "Auto-claim to-dos";
const INSTRUCTIONS: &str = "Instructions";
const PRESET: &str = "Preset";
const AVATAR: &str = "Avatar";
const SKILL: &str = "Skill";
const BOSS: &str = "You (Boss)";
const PARENT_LEFT: &str = "Someone who left. Select again.";
const NO_HARNESS: &str = "No harness CLI found";
const NO_MODELS: &str = "Add models in the clock settings";
const NO_SKILLS: &str = "No skills found";
const FILE_MISSING: &str = " (file is missing)";

const ENTER_NAME: &str = "Enter a name.";
const HARNESS_CHANGED: &str = "The harness changed. Open the computer again.";
const SELECT_CONFIG: &str = "Select a harness, a model, and a thinking level.";
const ENTER_THRESHOLD: &str = "Enter a token count such as 250K, or leave it blank.";

/// A list that opens below its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Parent,
    Harness,
    Model,
    Preset,
}

/// What the form reads.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub floor: &'a FloorView,
    pub settings: &'a dyn SettingsApi,
}

impl Source<'_> {
    fn parent_name(&self, parent: Option<AgentId>) -> &str {
        let Some(parent) = parent else {
            return BOSS;
        };
        let agent = self.floor.agent(parent);
        agent.map_or(PARENT_LEFT, |agent| &agent.summary.name)
    }

    /// True if the agent is the root or reports to it, also through other agents.
    fn reports_to(&self, agent: AgentId, root: AgentId) -> bool {
        let mut next = Some(agent);
        for _ in 0..=self.floor.agents.len() {
            match next {
                Some(id) if id == root => return true,
                Some(id) => {
                    next = self.floor.agent(id).and_then(|agent| agent.summary.parent);
                }
                None => return false,
            }
        }
        false
    }

    fn is_taken(&self, avatar: Avatar) -> bool {
        let mut agents = self.floor.agents.iter();
        agents.any(|agent| agent.summary.avatar == avatar)
    }

    fn is_available(&self, harness: Harness) -> bool {
        self.settings.harness_problem(harness).is_none()
    }

    /// The prompts of all projects first, then those of this project.
    fn presets(&self) -> Vec<Prompt> {
        let common = self.settings.prompts();
        common.iter().chain(&self.floor.presets).cloned().collect()
    }
}

#[derive(Debug)]
pub struct Form {
    /// `None` hires.
    agent: Option<AgentId>,
    name: String,
    threshold: String,
    prompt: String,
    parent: Option<AgentId>,
    pub avatar: Avatar,
    harness: Option<Harness>,
    /// The ID. Empty if there is no model.
    model: String,
    /// The model of the agent. The catalog does not need to have it.
    used_model: Option<String>,
    thinking: Thinking,
    auto_claim: bool,
    skills: Vec<SkillId>,
    name_edit: Editor,
    threshold_edit: Editor,
    prompt_edit: Editor,
    menu: Option<Menu>,
    menu_list: menu::Menu,
    scroll: i32,
    drag: Drag,
    skill_first: i32,
    skill_drag: Drag,
}

/// Labeled rows from the top.
struct Column {
    x: f32,
    y: f32,
    width: f32,
}

impl Column {
    fn row(&mut self, ui: &mut Ui, label: &str, height: f32) -> Rect {
        let line = ui.line as f32;
        let muted = ui.theme.muted;
        ui.label(label, Rect::new(self.x, self.y, self.width, line), muted);
        let area = Rect::new(self.x, self.y + line, self.width, height);
        self.y += line + height + GAP as f32;
        area
    }

    /// A row that the user can only read, with a padlock after its label.
    fn locked_row(&mut self, ui: &mut Ui, label: &str, height: f32) -> Rect {
        let x = self.x as i32 + (columns(label) + 1) * ui.cell;
        ui.lock(x, self.y as i32);
        self.row(ui, label, height)
    }

    fn locked_text(&mut self, ui: &mut Ui, label: &str, value: &str, height: f32) {
        let row = self.locked_row(ui, label, height);
        let (border, fill, text) = (ui.theme.border, ui.theme.panel, ui.theme.muted);
        ui.bordered(row, border, fill);
        let pad = (ui.border + FIELD_PAD) as f32;
        let inner = Rect::new(row.x + pad, row.y, row.width - 2.0 * pad, row.height);
        ui.label(value, inner, text);
    }
}

impl Ui {
    /// A small padlock in the middle of a text line.
    fn lock(&mut self, x: i32, y: i32) {
        let p = self.line / LOCK_LINE_PARTS;
        let y = y + (self.line - LOCK_PARTS * p) / 2;
        let (color, hole) = (self.theme.muted, self.theme.screen);
        self.fill(Rect::at(x + p, y, 3 * p, p), color);
        self.fill(Rect::at(x + p, y + p, p, 2 * p), color);
        self.fill(Rect::at(x + 3 * p, y + p, p, 2 * p), color);
        self.fill(Rect::at(x, y + 3 * p, 5 * p, 4 * p), color);
        self.fill(Rect::at(x + 2 * p, y + 4 * p, p, 2 * p), hole);
    }
}

fn mark(on: bool) -> char {
    if on { 'x' } else { ' ' }
}

/// The color of a toggle.
fn toggle_color(ui: &Ui, area: Rect, on: bool) -> Color {
    if ui.hovers(area) {
        ui.theme.heading
    } else if on {
        ui.theme.text
    } else {
        ui.theme.muted
    }
}

fn default_thinking(harness: Harness) -> Thinking {
    let wanted = if harness == Harness::Copilot {
        Thinking::Default
    } else {
        Thinking::Medium
    };
    let levels = harness.levels();
    if levels.contains(&wanted) {
        wanted
    } else {
        levels[0]
    }
}

impl Form {
    pub fn hire(source: &Source, elapsed: f64) -> Self {
        // There are more looks than desks.
        let free = Avatar::all().find(|avatar| !source.is_taken(*avatar));
        let mut form = Self::empty(free.unwrap_or(Avatar::FIRST));
        form.set_threshold(AUTO_COMPACT_DEFAULT);
        let mut harnesses = [Harness::Codex].into_iter().chain(Harness::ALL);
        if let Some(harness) = harnesses.find(|harness| source.is_available(*harness)) {
            form.choose_harness(source, harness);
        }
        form.name_edit.focus(elapsed);
        form
    }

    pub fn edit(agent: &AgentView) -> Self {
        let summary = &agent.summary;
        let config = &summary.config;
        let mut form = Self {
            agent: Some(summary.id),
            name: summary.name.clone(),
            prompt: agent.initial_prompt.clone(),
            parent: summary.parent,
            harness: Some(config.harness()),
            model: config.model().to_owned(),
            used_model: Some(config.model().to_owned()),
            thinking: config.thinking(),
            auto_claim: summary.auto_claim_todos,
            skills: agent.skills.clone(),
            ..Self::empty(summary.avatar)
        };
        if summary.compact_threshold > 0 {
            form.set_threshold(summary.compact_threshold);
        }
        form
    }

    fn empty(avatar: Avatar) -> Self {
        Self {
            agent: None,
            name: String::new(),
            threshold: String::new(),
            prompt: String::new(),
            parent: None,
            avatar,
            harness: None,
            model: String::new(),
            used_model: None,
            thinking: Thinking::Default,
            auto_claim: false,
            skills: Vec::new(),
            name_edit: Editor::default(),
            threshold_edit: Editor::default(),
            prompt_edit: Editor::default(),
            menu: None,
            menu_list: menu::Menu::default(),
            scroll: 0,
            drag: Drag::default(),
            skill_first: 0,
            skill_drag: Drag::default(),
        }
    }

    fn set_threshold(&mut self, threshold: u32) {
        self.threshold = threshold_text(threshold);
        self.threshold_edit = Editor::at_end(&self.threshold, false, 0.0);
    }

    /// An open menu takes Escape and the clicks.
    pub fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    fn models(&self, source: &Source) -> Vec<Model> {
        let Some(harness) = self.harness else {
            return Vec::new();
        };
        let mut models = source.settings.models().models(harness).to_vec();
        if let Some(used) = &self.used_model
            && !models.iter().any(|model| model.id == *used)
        {
            models.push(Model {
                id: used.clone(),
                label: String::new(),
            });
        }
        models
    }

    fn choose_harness(&mut self, source: &Source, harness: Harness) {
        self.harness = Some(harness);
        self.thinking = default_thinking(harness);
        let models = self.models(source);
        self.model = models
            .first()
            .map_or_else(String::new, |model| model.id.clone());
    }

    /// The values for the engine, or the problem for the user. `agent` is `None` for a new agent.
    pub fn read(&self, agent: Option<&AgentSummary>) -> Result<AgentForm, String> {
        let name = agent.map_or(&self.name, |agent| &agent.name);
        if name.trim().is_empty() {
            return Err(ENTER_NAME.into());
        }
        if agent.is_some_and(|agent| Some(agent.config.harness()) != self.harness) {
            return Err(HARNESS_CHANGED.into());
        }
        let harness = self.harness.filter(|_| !self.model.is_empty());
        let harness = harness.ok_or(SELECT_CONFIG)?;
        let compact_threshold = parse_threshold(&self.threshold).map_err(|_| ENTER_THRESHOLD)?;
        let config = AgentConfig::new(harness, &self.model, self.thinking)
            .map_err(|error| error.to_string())?;
        Ok(AgentForm {
            name: name.clone(),
            config,
            avatar: self.avatar,
            parent: self.parent,
            compact_threshold,
            auto_claim_todos: self.auto_claim,
            initial_prompt: self.prompt.clone(),
            skills: self.skills.clone(),
        })
    }

    fn focus_next(&mut self, elapsed: f64) {
        let mut order = vec![
            &mut self.name_edit,
            &mut self.threshold_edit,
            &mut self.prompt_edit,
        ];
        // The name of an agent does not change.
        if self.agent.is_some() {
            order.remove(0);
        }
        let at = order.iter().position(|editor| editor.focused);
        let next = at.map_or(0, |at| (at + 1) % order.len());
        order.iter_mut().for_each(|editor| editor.focused = false);
        order[next].focus(elapsed);
    }

    /// Take the spoken text of the instructions. Returns a problem.
    pub fn listen(&mut self, ui: &mut Ui, voice: Voice) -> Option<String> {
        voice.poll(ui, &mut self.prompt_edit, &mut self.prompt)
    }

    /// The same form hires and edits. `agent` is `None` for a new agent. Only a new agent can choose its
    /// name, look, and harness. A menu can cover other parts of the screen.
    /// Returns the new text of the message line after a click on the microphone.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        source: &Source,
        agent: Option<&AgentSummary>,
        area: Rect,
        screen: Rect,
        voice: Voice,
    ) -> Option<String> {
        let (line, gap) = (ui.line, GAP as f32);
        let row = (line + 2 * FIELD_PAD) as f32;
        let picture = PORTRAIT * ui.scale;
        let half = (area.width - 2.0 * gap) / 2.0;
        let avatar_size = picture.min(half / f32::from(AVATAR_COLUMNS) - AVATAR_GAP);
        let look = if agent.is_some() {
            picture
        } else {
            f32::from(AVATAR_ROWS) * (avatar_size + AVATAR_GAP) - AVATAR_GAP
        };
        let left_height = (LEFT_ROWS * (line + GAP + row as i32) + line + GAP) as f32 + look.ceil();
        let content = (left_height as i32).max(area.height as i32);
        self.scroll = self.scroll.clamp(0, content - area.height as i32);
        let (accept, menu) = (ui.accept, self.menu);
        let wheel = accept && area.contains(ui.input.mouse());
        // A menu covers the form.
        ui.accept &= menu.is_none();
        ui.begin_clip(area);
        let top = area.y - self.scroll as f32;
        let mut left = Column {
            x: area.x,
            y: top,
            width: half,
        };
        let mut right = Column {
            x: area.x + half + 2.0 * gap,
            y: top,
            width: half - gap,
        };

        if let Some(agent) = agent {
            left.locked_text(ui, NAME, &agent.name, row);
        } else {
            let field = left.row(ui, NAME, row);
            ui.line_field(
                NAME,
                &mut self.name_edit,
                &mut self.name,
                field,
                "Employee name",
            );
        }
        let parent_box = left.row(ui, REPORTS_TO, row);
        let parent = source.parent_name(self.parent);
        self.select_box(ui, REPORTS_TO, parent, parent_box, Menu::Parent, true);
        if let Some(agent) = agent {
            let row = left.locked_row(ui, LOOK, picture);
            let picture = Rect::new(row.x, row.y, picture, picture);
            let (border, panel) = (ui.theme.border, ui.theme.panel);
            ui.bordered(picture, border, panel);
            ui.portrait(agent.avatar, picture);
            ui.fill(picture, panel.fade(LOCKED_FADE));
        } else {
            let place = left.row(ui, LOOK, look);
            self.avatars(ui, source, place, avatar_size);
        }
        let harness = self.harness.map_or(NO_HARNESS, Harness::label);
        let mut harness_box = Rect::default();
        if agent.is_some() {
            left.locked_text(ui, HARNESS, harness, row);
        } else {
            harness_box = left.row(ui, HARNESS, row);
            self.select_box(ui, HARNESS, harness, harness_box, Menu::Harness, true);
        }
        let model_box = left.row(ui, MODEL, row);
        let models = self.models(source);
        let model = models.iter().find(|model| model.id == self.model);
        let name = model.map_or(NO_MODELS, Model::name);
        self.select_box(ui, MODEL, name, model_box, Menu::Model, !models.is_empty());
        let levels = left.row(ui, THINKING, row);
        self.levels(ui, levels);

        let claims = right.row(ui, THRESHOLD, row);
        let threshold = Rect {
            width: (claims.width * THRESHOLD_PART).floor(),
            ..claims
        };
        ui.line_field(
            THRESHOLD,
            &mut self.threshold_edit,
            &mut self.threshold,
            threshold,
            "Off",
        );
        let toggle = Rect {
            x: threshold.right() + 2.0 * gap,
            width: claims.width - threshold.width - 2.0 * gap,
            ..claims
        };
        let label = format!("[{}] {AUTO_CLAIM}", mark(self.auto_claim));
        let color = toggle_color(ui, toggle, self.auto_claim);
        ui.label(&label, toggle, color);
        if ui.is_clicked(AUTO_CLAIM, "", toggle) {
            self.auto_claim = !self.auto_claim;
        }
        let mut preset_box = right.row(ui, INSTRUCTIONS, row);
        let mut end = preset_box.right();
        let microphone = Rect {
            height: row,
            ..ui.from_right(&mut end, preset_box.y, MIC)
        };
        preset_box.width = end - preset_box.x;
        let said = voice.button(ui, microphone);
        self.select_box(
            ui,
            PRESET,
            "Use a preset...",
            preset_box,
            Menu::Preset,
            true,
        );
        right.y -= gap - 2.0;
        let height = (PROMPT_ROWS - 1) * line + FIELD_HEIGHT;
        let prompt = Rect::new(right.x, right.y, right.width, height as f32);
        ui.text_field(
            INSTRUCTIONS,
            &mut self.prompt_edit,
            &mut self.prompt,
            prompt,
            "What this agent does",
        );
        right.y += prompt.height + gap;
        let space = top + content as f32 - right.y - line as f32;
        let skills = right.row(ui, &format!("Skills ({})", self.skills.len()), space);
        self.skills(ui, source, skills);

        let mouse = ui.input.mouse();
        if wheel && menu.is_none() && !prompt.contains(mouse) && !skills.contains(mouse) {
            self.scroll -= (ui.input.wheel() * (WHEEL_LINES * line) as f32) as i32;
        }
        if ui.accept && ui.input.pressed(Key::KEY_TAB) {
            self.focus_next(ui.clock.elapsed);
        }
        ui.end_clip();
        let size = (area.height as i32, content);
        ui.thin_scroll(area, GAP, size, &mut self.drag, &mut self.scroll);
        ui.accept = accept;
        if let Some(menu) = menu {
            let place = match menu {
                Menu::Parent => parent_box,
                Menu::Harness => harness_box,
                Menu::Model => model_box,
                Menu::Preset => preset_box,
            };
            self.update_menu(ui, source, menu, place, screen);
        }
        said
    }

    fn select_box(
        &mut self,
        ui: &mut Ui,
        name: &str,
        value: &str,
        area: Rect,
        menu: Menu,
        enabled: bool,
    ) {
        let is_open = self.menu == Some(menu);
        if ui.select_box(name, value, area, is_open, enabled) {
            self.menu = Some(menu);
            self.menu_list = menu::Menu::default();
        }
    }

    /// A look that another agent has is gray, and a click on it does nothing.
    fn avatars(&mut self, ui: &mut Ui, source: &Source, place: Rect, size: f32) {
        let step = place.width / f32::from(AVATAR_COLUMNS);
        for (i, avatar) in (0..).zip(Avatar::all()) {
            let (column, row) = (i % AVATAR_COLUMNS, i / AVATAR_COLUMNS);
            let area = Rect::new(
                place.x + f32::from(column) * step,
                place.y + f32::from(row) * (size + AVATAR_GAP),
                size,
                size,
            );
            if source.is_taken(avatar) {
                let (border, panel) = (ui.theme.border, ui.theme.panel);
                ui.bordered(area, border, panel);
                ui.portrait(avatar, area);
                ui.fill(area, panel.fade(TAKEN_FADE));
                continue;
            }
            ui.choice_box(area, self.avatar == avatar);
            ui.portrait(avatar, area);
            if ui.is_clicked(AVATAR, &avatar.to_string(), area) {
                self.avatar = avatar;
            }
        }
    }

    fn levels(&mut self, ui: &mut Ui, row: Rect) {
        let Some(harness) = self.harness else {
            return;
        };
        let levels = harness.levels();
        let step = row.width / levels.len() as f32;
        for (i, level) in levels.iter().enumerate() {
            let area = Rect {
                x: row.x + (i as f32 * step).floor(),
                width: step.floor() - 2.0,
                ..row
            };
            let label = level.label();
            let color = ui.choice_box(area, self.thinking == *level);
            let width = ((columns(label) * ui.cell) as f32).min(area.width);
            let text = Rect {
                x: area.x + ((area.width - width) / 2.0).floor(),
                width,
                ..area
            };
            ui.label(label, text, color);
            if ui.is_clicked(THINKING, label, area) {
                self.thinking = *level;
            }
        }
    }

    fn skills(&mut self, ui: &mut Ui, source: &Source, area: Rect) {
        let known = source.settings.skills();
        let is_missing = |id: &SkillId| !known.iter().any(|skill| skill.id == *id);
        // Attached skills without a file come first, so that the user can remove them.
        let missing = self.skills.iter().filter(|id| is_missing(id));
        let mut rows: Vec<(SkillId, bool)> = missing.map(|id| (id.clone(), true)).collect();
        rows.extend(known.iter().map(|skill| (skill.id.clone(), false)));
        ui.sunken(area, false);
        let (b, pad) = (ui.border as f32, (ui.border + FIELD_PAD) as f32);
        let mut list = Rect::new(
            area.x + pad,
            area.y + b,
            area.width - 2.0 * pad,
            area.height - 2.0 * b,
        );
        let line = ui.line;
        let visible = ui.wheel_rows(list, line, rows.len(), &mut self.skill_first);
        let track = Rect {
            x: area.x + b,
            width: area.width - 2.0 * b,
            ..list
        };
        let size = (visible, rows.len() as i32);
        ui.thin_scroll(
            track,
            LIST_BAR_SPACE,
            size,
            &mut self.skill_drag,
            &mut self.skill_first,
        );
        if size.1 > visible {
            list.width -= (LIST_BAR_SPACE - FIELD_PAD) as f32;
        }
        let row = |i: i32| Rect {
            y: list.y + (i * line) as f32,
            height: line as f32,
            ..list
        };
        if rows.is_empty() {
            let muted = ui.theme.muted;
            ui.label(NO_SKILLS, row(0), muted);
        }
        let first = self.skill_first as usize;
        for (i, (id, is_missing)) in (0..visible).zip(rows.iter().skip(first)) {
            let area = row(i);
            let on = self.skills.contains(id);
            let (note, color) = if *is_missing {
                (FILE_MISSING, ui.theme.danger_border)
            } else {
                ("", toggle_color(ui, area, on))
            };
            ui.label(&format!("[{}] {id}{note}", mark(on)), area, color);
            if ui.is_clicked(SKILL, id.as_str(), area) {
                if on {
                    self.skills.retain(|other| other != id);
                } else {
                    self.skills.push(id.clone());
                }
            }
        }
    }

    /// The agents that do not make a loop. `None` is the user.
    fn parents(&self, source: &Source) -> Vec<Option<AgentId>> {
        let mut agents: Vec<_> = source
            .floor
            .agents
            .iter()
            .map(|agent| &agent.summary)
            .collect();
        agents.sort_by_key(|agent| agent.desk);
        let makes_loop = |id| self.agent.is_some_and(|own| source.reports_to(id, own));
        let ids = agents.iter().map(|agent| agent.id);
        let ids = ids.filter(|id| !makes_loop(*id)).map(Some);
        std::iter::once(None).chain(ids).collect()
    }

    fn update_menu(&mut self, ui: &mut Ui, source: &Source, menu: Menu, place: Rect, screen: Rect) {
        let parents = self.parents(source);
        let harnesses = Harness::ALL.into_iter();
        let harnesses: Vec<_> = harnesses.filter(|h| source.is_available(*h)).collect();
        let (models, presets) = (self.models(source), source.presets());
        let names: Vec<&str> = match menu {
            Menu::Parent => parents.iter().map(|id| source.parent_name(*id)).collect(),
            Menu::Harness => harnesses.iter().map(|harness| harness.label()).collect(),
            Menu::Model => models.iter().map(Model::name).collect(),
            Menu::Preset => presets.iter().map(|preset| preset.name.as_str()).collect(),
        };
        let answer = self.menu_list.update(ui, &names, place, screen);
        if let Some(picked) = answer.picked {
            match menu {
                Menu::Parent => self.parent = parents[picked],
                Menu::Harness => self.choose_harness(source, harnesses[picked]),
                Menu::Model => self.model.clone_from(&models[picked].id),
                Menu::Preset => {
                    self.prompt.clone_from(&presets[picked].text);
                    self.prompt_edit = Editor::default();
                }
            }
        }
        if answer.closes {
            self.menu = None;
        }
    }
}
