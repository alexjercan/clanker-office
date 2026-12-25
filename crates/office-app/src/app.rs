//! All floors, and the frame of the active one. It reads only the API traits, and it never waits.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use office_core::api::{
    AgentView, CloseResult, FloorApi, FloorView, OfficeApi, OpenId, OpenState, SettingsApi,
};
use office_core::ids::{AgentId, FloorId};
use office_core::theme::{ThemeColors, Themes};
use office_sim::cues::{Cue, OpenWindows, Pointer, RoomCues};
use office_sim::map::{PropKind, RoomMap, View};
use office_sim::sim::Sim;

use crate::input::Key;
use crate::room::{Nameplates, Room, Target};
use crate::start::{self, Choice, Floors};
use crate::ui::bubble::{Bubble, Place};
use crate::ui::canvas::Rect;
use crate::ui::clock::Clock;
use crate::ui::controls::ButtonKind;
use crate::ui::toast::Toasts;
use crate::ui::tooltip::{Facts, Tooltip};
use crate::ui::{GAP, MARGIN, PAD, Screen, Ui};

const TITLE: &str = "Office";
const DISMISS: &str = "Dismiss";
const NOTICE_COLUMNS: i32 = 70;
/// The full text is also in the log.
const NOTICE_ROWS: usize = 8;

/// A live project.
struct Floor {
    api: Arc<dyn FloorApi>,
    view: Arc<FloorView>,
    sim: Sim,
    cues: RoomCues,
    toasts: Toasts,
    plates: Nameplates,
    bubble: Option<Bubble>,
}

impl Floor {
    fn new(api: Arc<dyn FloorApi>) -> Self {
        let view = api.view();
        Self {
            sim: Sim::new(RoomMap::office(&view.machines.machines)),
            view,
            api,
            cues: RoomCues::default(),
            toasts: Toasts::default(),
            plates: Nameplates::default(),
            bubble: None,
        }
    }

    fn agent(&self, id: AgentId) -> Option<&AgentView> {
        self.view.agents.iter().find(|agent| agent.summary.id == id)
    }

    /// Take the news of the engine, and move the employees.
    fn update(&mut self, seconds: f32) {
        let view = self.api.view();
        if !Arc::ptr_eq(&view.machines, &self.view.machines) {
            self.sim.set_map(RoomMap::office(&view.machines.machines));
        }
        self.view = view;
        self.sim
            .sync(self.view.agents.iter().map(|agent| &agent.summary));
        let batch = self.api.drain_events();
        if batch.lost > 0 {
            eprintln!("office: Missed {} agent events", batch.lost);
        }
        for event in &batch.events {
            self.sim.event(event);
        }
        self.sim.update(seconds);
    }

    fn close_windows(&mut self, settings: &dyn SettingsApi) {
        if let Some(mut bubble) = self.bubble.take() {
            bubble.chat.close(settings);
        }
        self.sim.hold_toast(None);
    }

    /// `None` closes the bubble.
    fn show_bubble(&mut self, agent: Option<AgentId>, settings: &dyn SettingsApi, elapsed: f64) {
        if let Some(mut bubble) = self.bubble.take() {
            bubble.chat.close(settings);
        }
        self.bubble = agent.map(|agent| Bubble::open(&*self.api, agent, elapsed));
    }
}

/// A project that is not ready yet.
struct Opening {
    id: OpenId,
    path: PathBuf,
}

pub struct App {
    office: Arc<dyn OfficeApi>,
    settings: Arc<dyn SettingsApi>,
    themes: Themes,
    pub ui: Ui,
    /// The folder that the user can open without a file dialog.
    folder: PathBuf,
    floors: BTreeMap<FloorId, Floor>,
    active: Option<FloorId>,
    opening: Option<Opening>,
    directory: Option<Floors>,
    notices: Vec<String>,
    notice_area: Rect,
    /// The sounds of this frame.
    cues: Vec<Cue>,
}

impl App {
    /// Show the floors. Call `open` to start with a project.
    pub fn new(
        office: Arc<dyn OfficeApi>,
        settings: Arc<dyn SettingsApi>,
        themes: Themes,
        folder: PathBuf,
    ) -> Self {
        Self {
            office,
            settings,
            themes,
            ui: Ui::default(),
            folder,
            floors: BTreeMap::new(),
            active: None,
            opening: None,
            directory: Some(Floors::default()),
            notices: Vec::new(),
            notice_area: Rect::default(),
            cues: Vec::new(),
        }
    }

    pub fn open(&mut self, path: &Path) {
        self.directory = None;
        self.opening = Some(Opening {
            id: self.office.open(path),
            path: path.to_owned(),
        });
    }

    pub fn active(&self) -> Option<FloorId> {
        self.active
    }

    /// The employees of the active floor. The capture tool puts them at fixed places.
    pub fn sim_mut(&mut self) -> Option<&mut Sim> {
        let floor = self.floors.get_mut(&self.active?)?;
        Some(&mut floor.sim)
    }

    pub fn sim(&self, floor: FloorId) -> Option<&Sim> {
        self.floors.get(&floor).map(|floor| &floor.sim)
    }

    pub fn bubble(&self) -> Option<&Bubble> {
        self.floors.get(&self.active?)?.bubble.as_ref()
    }

    pub fn bubble_mut(&mut self) -> Option<&mut Bubble> {
        self.floors.get_mut(&self.active?)?.bubble.as_mut()
    }

    /// The popups of the active floor.
    pub fn toasts(&self) -> Option<&Toasts> {
        Some(&self.floors.get(&self.active?)?.toasts)
    }

    /// Tell the user about a problem.
    pub fn notice(&mut self, text: String) {
        eprintln!("office: {text}");
        self.notices.push(text);
    }

    pub fn title(&self) -> String {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        let name = floor.and_then(|floor| floor.view.path.file_name());
        name.map_or_else(
            || TITLE.to_owned(),
            |name| format!("{} - {TITLE}", name.display()),
        )
    }

    /// Something in the window moves, so it needs the full frame rate.
    pub fn is_moving(&self) -> bool {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.is_some_and(|floor| floor.sim.is_moving() || floor.bubble.is_some())
    }

    /// Go to a live floor at once. The windows of the old floor close.
    pub fn visit(&mut self, id: FloorId) {
        self.directory = None;
        if self.active == Some(id) || !self.floors.contains_key(&id) {
            return;
        }
        let old = self.active.and_then(|active| self.floors.get_mut(&active));
        if let Some(old) = old {
            old.close_windows(&*self.settings);
        }
        self.active = Some(id);
        if let Some(floor) = self.floors.get_mut(&id) {
            floor.sim.elevator.call();
        }
    }

    /// Read the news of all live floors.
    fn update_floors(&mut self, seconds: f32) {
        let live = self.office.floors();
        let live: Vec<_> = live
            .iter()
            .filter(|entry| entry.live.is_some())
            .map(|entry| entry.floor)
            .collect();
        self.floors.retain(|id, _| live.contains(id));
        for id in live {
            if !self.floors.contains_key(&id)
                && let Some(api) = self.office.floor(id)
            {
                self.floors.insert(id, Floor::new(api));
            }
        }
        let mut notices = self.office.drain_notices();
        for (id, floor) in &mut self.floors {
            floor.update(seconds);
            let place = |text| match self.active {
                Some(active) if active == *id => text,
                _ => format!("F{id}: {text}"),
            };
            notices.extend(floor.api.drain_notices().into_iter().map(place));
        }
        for text in notices {
            self.notice(text);
        }
        if self.active.is_some_and(|id| !self.floors.contains_key(&id)) {
            self.active = None;
            match self.floors.keys().next().copied() {
                Some(next) => self.visit(next),
                None => self.directory = Some(Floors::default()),
            }
        }
        if let Some(opening) = &self.opening
            && let OpenState::Ready(id) = self.office.opening(opening.id)
            && self.floors.contains_key(&id)
        {
            self.opening = None;
            self.visit(id);
        }
    }

    fn colors(&self, theme: Option<&str>) -> &ThemeColors {
        let found = theme.and_then(|id| self.themes.find(id));
        &found.unwrap_or(self.themes.default_theme()).colors
    }

    /// Fill `ui.canvas` for one frame. Call `ui.input.begin_frame` before. Returns the sounds.
    pub fn frame(&mut self, screen: &Screen, clock: Clock) -> Vec<Cue> {
        let seconds = clock.delta;
        self.update_floors(seconds);
        let active = self.active.and_then(|id| self.floors.get(&id));
        let settings = active.map(|floor| floor.api.settings()).unwrap_or_default();
        let colors = self.colors(settings.theme.as_deref()).clone();
        self.ui.begin(screen, clock, &colors);

        let mut tooltip = Tooltip::default();
        if let Some(id) = self.active {
            // The floor leaves the map for the frame, so that the functions below can use `self`.
            if let Some(mut floor) = self.floors.remove(&id) {
                tooltip = self.draw_floor(&mut floor, seconds);
                self.floors.insert(id, floor);
            }
        }
        self.draw_start();
        self.draw_notices();
        let pointer = self.ui.input.pointer();
        self.ui.tooltip(&tooltip, pointer);

        let open = OpenWindows {
            bubble: self.bubble().map(Bubble::agent),
            directory: self.has_start_window(),
            ..OpenWindows::default()
        };
        let mouse = self.ui.input.mouse();
        let pointer = Pointer {
            x: mouse.x,
            y: mouse.y,
            pressed: self.ui.input.clicked(),
        };
        let cue = self.ui.cues.finish(open, pointer);
        self.cues.extend(cue);
        let cues = std::mem::take(&mut self.cues);
        if settings.sounds { cues } else { Vec::new() }
    }

    fn has_start_window(&self) -> bool {
        self.directory.is_some() || self.opening.is_some()
    }

    fn draw_floor(&mut self, floor: &mut Floor, seconds: f32) -> Tooltip {
        let view = View::fit(self.ui.width, self.ui.height);
        floor.plates = Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
        }
        .draw();
        let tooltip = self.handle_mouse(floor, view);
        if let Some(bubble) = &floor.bubble {
            // The bubble shows the text already.
            floor.sim.drop_toast(bubble.agent());
        }
        let now = self.ui.clock.now;
        let cues = floor.cues.update(&floor.sim, seconds, now);
        self.cues.extend(cues);
        Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
        }
        .badges();
        floor.toasts.draw(&mut self.ui, view, &floor.sim);
        if let Some(mut bubble) = floor.bubble.take() {
            // A window above the bubble gets the input.
            self.ui.accept = !self.has_start_window();
            let place = Place {
                floor: &*floor.api,
                settings: &*self.settings,
                sim: &floor.sim,
                view,
            };
            let agent = floor.agent(bubble.agent());
            if bubble.update(&mut self.ui, &place, agent) {
                floor.bubble = Some(bubble);
            } else {
                bubble.chat.close(&*self.settings);
            }
            self.ui.accept = true;
        }
        tooltip
    }

    /// Hover shows a tooltip, or keeps a popup. A click on an agent or its popup opens its bubble, and a
    /// click outside closes it.
    fn handle_mouse(&mut self, floor: &mut Floor, view: View) -> Tooltip {
        let mouse = self.ui.input.mouse();
        let clicked = self.ui.input.clicked();
        let elapsed = self.ui.clock.elapsed;
        let open = floor.bubble.as_ref().map(Bubble::agent);
        let is_free = !self.has_start_window()
            && !self.notice_area.contains(mouse)
            && !floor
                .bubble
                .as_ref()
                .is_some_and(|bubble| bubble.contains(mouse));
        let speaker = floor.toasts.at(mouse).filter(|_| is_free);
        floor.sim.hold_toast(speaker);
        if !is_free {
            return Tooltip::default();
        }
        if let Some(speaker) = speaker {
            // An away agent has no bubble. Its computer comes with the windows.
            let away = floor
                .agent(speaker)
                .is_some_and(|agent| agent.summary.away.is_some());
            if clicked && !away {
                floor.show_bubble(Some(speaker), &*self.settings, elapsed);
            }
            return Tooltip::default();
        }
        let mut room = Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
        };
        let target = room.target(&floor.plates, mouse);
        let facts_clock = room.ui.clock.clone();
        let facts_theme = room.ui.theme.clone();
        let facts = Facts {
            floor: &floor.view,
            sim: &floor.sim,
            clock: &facts_clock,
            theme: &facts_theme,
        };
        let tooltip = match &target {
            Some(Target::Worker(worker)) => Tooltip::agent(&facts, worker),
            Some(Target::Prop(prop)) => Tooltip::prop(&facts, &prop.kind),
            None => Tooltip::default(),
        };
        if let Some(target) = &target {
            room.highlight(target);
        }
        if !clicked {
            return tooltip;
        }
        let agent = match &target {
            Some(Target::Worker(worker)) => Some(worker.info.id),
            _ => None,
        };
        if open.is_some() || agent.is_some() {
            // A second click on the same agent closes its bubble.
            let next = agent.filter(|agent| Some(*agent) != open);
            floor.show_bubble(next, &*self.settings, elapsed);
        }
        // A click that closes the bubble does nothing else.
        if let Some(Target::Prop(prop)) = &target
            && open.is_none()
        {
            match prop.kind {
                PropKind::WaterDispenser => self.cues.push(Cue::WaterGlug),
                PropKind::Elevator => {
                    self.directory = Some(Floors::default());
                    // The same click must not use a control of the window.
                    self.ui.accept = false;
                }
                _ => {}
            }
        }
        tooltip
    }

    fn draw_start(&mut self) {
        if let Some(opening) = &self.opening {
            let state = self.office.opening(opening.id);
            let id = opening.id;
            match start::opening(&mut self.ui, &opening.path, &state) {
                Some(Some(answer)) => self.office.answer(id, answer),
                Some(None) => {
                    self.opening = None;
                    self.show_floors_without_a_room();
                }
                None => {}
            }
        } else if let Some(mut directory) = self.directory.take() {
            let floors = self.office.floors();
            let escape = self.ui.accept && self.ui.input.pressed(Key::KEY_ESCAPE);
            let choice = directory.update(&mut self.ui, &self.folder, &floors, self.active);
            self.directory = Some(directory);
            let cancel = (escape && self.active.is_some()).then_some(Choice::Cancel);
            if let Some(choice) = choice.or(cancel) {
                self.choose(choice);
            }
        }
        self.ui.accept = true;
    }

    fn show_floors_without_a_room(&mut self) {
        self.directory = self.active.is_none().then(Floors::default);
    }

    fn choose(&mut self, choice: Choice) {
        match choice {
            Choice::Open(path) => self.open(&path),
            Choice::Visit(floor) => self.visit(floor),
            Choice::Cancel => self.directory = None,
            Choice::CloseFloor { floor, force } => {
                let result = self.office.close(floor, force);
                if let Some(directory) = &mut self.directory {
                    let works = matches!(result, CloseResult::Working(_));
                    directory.working = works.then_some(floor);
                }
            }
        }
    }

    /// Provisional: errors that belong to no window.
    fn draw_notices(&mut self) {
        self.notice_area = Rect::default();
        let Some(text) = self.notices.first().cloned() else {
            return;
        };
        let ui = &mut self.ui;
        let label = match self.notices.len() {
            1 => DISMISS.to_owned(),
            count => format!("{DISMISS} 1/{count}"),
        };
        let button = (ui.button_width(&label), ui.button_height());
        let width = (NOTICE_COLUMNS * ui.cell).min(ui.width - 2 * (MARGIN + PAD));
        let height = ui.text_height(&text, width, Some(NOTICE_ROWS));
        let area = Rect::at(
            (ui.width - width) / 2 - PAD,
            ui.height - MARGIN - height - button.1 - GAP - 2 * PAD,
            width + 2 * PAD,
            height + button.1 + GAP + 2 * PAD,
        );
        let (border, color) = (ui.theme.err_border, ui.theme.err_text);
        ui.panel(area, border);
        let (x, y) = (area.x as i32 + PAD, area.y as i32 + PAD);
        ui.paragraph(&text, (x, y), width, Some(NOTICE_ROWS), color);
        let place = Rect::at(
            area.right() as i32 - PAD - button.0,
            y + height + GAP,
            button.0,
            button.1,
        );
        ui.cues.error(&text);
        if ui.button(&label, "", place, true, ButtonKind::Plain) {
            self.notices.remove(0);
        }
        self.notice_area = area;
    }
}
