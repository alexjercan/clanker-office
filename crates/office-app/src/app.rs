//! All floors, and the frame of the active one. It reads only the API traits, and it never waits.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use office_core::agent::Desk;
use office_core::api::{
    AgentView, CloseResult, FloorApi, FloorView, OfficeApi, OpenState, SettingsApi,
};
use office_core::ids::{AgentId, FloorId, MachineId};
use office_core::machine::{self, MachineApproval, MachineStatus, MachineView};
use office_core::theme::{ThemeColors, Themes};
use office_sim::cues::{Cue, OpenWindows, Pointer, RoomCues};
use office_sim::light::light_at;
use office_sim::map::{PropKind, RoomMap, View};
use office_sim::sim::{Gathering, Sim};

use crate::input::Key;
use crate::mailbox::{MailLook, Mailbox};
use crate::pan::Pan;
use crate::room::{Nameplates, Room, Target};
use crate::start::{Decision, Opening};
use crate::ticket_printer::{Look, TicketPrinter};
use crate::ui::approval::{Approval, needs_answer};
use crate::ui::banner::Banner;
use crate::ui::bubble::Bubble;
use crate::ui::canvas::Rect;
use crate::ui::clock::Clock;
use crate::ui::computer::{Computer, Place};
use crate::ui::directory::{Choice, Directory};
use crate::ui::feedback::Feedback;
use crate::ui::inspector::Inspector;
use crate::ui::jobs::Jobs;
use crate::ui::notice::Notices;
use crate::ui::prop::{Memory, Page, PageKind, Prop};
use crate::ui::settings::Settings;
use crate::ui::toast::Toasts;
use crate::ui::tooltip::{Facts, Tooltip};
use crate::ui::utilization::Utilization;
use crate::ui::{Screen, Ui};
use crate::windows::{Scene, Windows};

const TITLE: &str = "Office";
/// Seconds after Ctrl+Space in which S opens the Building Directory.
const PREFIX_TIME: f64 = 2.0;

/// A live project.
struct Floor {
    /// The part of the room that a small window shows.
    pan: Pan,
    api: Arc<dyn FloorApi>,
    view: Arc<FloorView>,
    sim: Sim,
    cues: RoomCues,
    toasts: Toasts,
    tickets: TicketPrinter,
    mailbox: Mailbox,
    plates: Nameplates,
    /// They stay open while the user visits another floor.
    windows: Windows,
    memory: Memory,
    /// In front of the windows.
    approval: Option<Approval>,
    /// In front of all other windows of the floor.
    feedback: Option<Feedback>,
    /// The user wants to answer later. The hashes tell what these machines asked for.
    postponed: Vec<(MachineId, String)>,
}

impl Floor {
    fn new(api: Arc<dyn FloorApi>) -> Self {
        let view = api.view();
        Self {
            pan: Pan::default(),
            sim: Sim::new(RoomMap::office(view.floor, &view.machines.machines)),
            view,
            api,
            cues: RoomCues::default(),
            toasts: Toasts::default(),
            tickets: TicketPrinter::default(),
            mailbox: Mailbox::default(),
            plates: Nameplates::default(),
            windows: Windows::default(),
            memory: Memory::default(),
            approval: None,
            feedback: None,
            postponed: Vec::new(),
        }
    }

    /// A window over all others has the input.
    fn is_covered(&self) -> bool {
        self.approval.is_some() || self.feedback.is_some()
    }

    /// The user is in the room, and not in a window.
    fn is_free(&self) -> bool {
        !self.is_covered() && !self.windows.has_focus()
    }

    fn agent(&self, id: AgentId) -> Option<&AgentView> {
        self.view.agents.iter().find(|agent| agent.summary.id == id)
    }

    /// Take the news of the engine, and move the employees. A meeting goes on without its window. Returns
    /// the sounds, for the active floor.
    fn update(&mut self, seconds: f32, elapsed: f64, is_active: bool) -> Vec<Cue> {
        let mut cues = Vec::new();
        let view = self.api.view();
        if !Arc::ptr_eq(&view.machines, &self.view.machines) {
            self.sim
                .set_map(RoomMap::office(view.floor, &view.machines.machines));
        }
        self.view = view;
        self.sim
            .sync(self.view.agents.iter().map(|agent| &agent.summary));
        let batch = self.api.drain_events();
        if batch.lost > 0 {
            eprintln!("office: Missed {} agent events", batch.lost);
        }
        let meetings = &mut self.memory.lounge.meetings;
        for event in &batch.events {
            self.sim.event(event);
            meetings.event(event, &self.view, elapsed);
        }
        meetings.tick(&*self.api, elapsed);
        let call = meetings.take_call();
        if let Some(call) = call {
            self.sim.gather(call);
        }
        if call == Some(Gathering::Break) {
            // There is nothing to read, so show the room.
            self.windows.close_page(PageKind::CoffeeTable);
        }
        self.sim.update(seconds);
        if call.is_some() {
            cues.push(Cue::CoffeeGather);
        }
        if is_active {
            for event in &batch.tickets {
                self.tickets.add(event.ticket);
            }
            if self.tickets.update(&self.view, elapsed) {
                cues.push(Cue::TicketPrint);
            }
            for mail in self.sim.take_letters() {
                self.mailbox.add(mail);
            }
            let carried = self.sim.carried_letters();
            if self.mailbox.update(&self.view, carried, elapsed) {
                cues.push(Cue::MailDrop);
            }
        } else {
            self.tickets.clear();
            self.mailbox.clear();
            self.sim.take_letters();
        }
        cues
    }

    /// Another window opens over all windows. A recording ends, and its last text still arrives.
    fn cover(ui: &mut Ui, settings: &dyn SettingsApi) {
        ui.microphone.stop(settings);
        ui.selection.clear();
    }

    fn open_feedback(&mut self, ui: &mut Ui, office: &dyn OfficeApi, settings: &dyn SettingsApi) {
        if self.feedback.is_some() {
            return;
        }
        Self::cover(ui, settings);
        self.feedback = Some(Feedback::open(ui, office, settings, &self.view.path));
    }

    /// A new machine asks the user, but only if the user is in the room.
    fn ask_for_machines(&mut self) {
        if !self.is_free() {
            return;
        }
        let waits = |machine: &&MachineView| {
            let postponed = |approval: &MachineApproval| {
                let mut postponed = self.postponed.iter();
                postponed.any(|(id, hash)| *id == machine.id && *hash == approval.hash)
            };
            let approval = machine.approval.as_ref();
            machine.status == MachineStatus::NeedsApproval
                && approval.is_some_and(|approval| !postponed(approval))
        };
        let machine = self.view.machines.machines.iter().find(waits);
        self.approval = machine.map(|machine| Approval::open(machine.id.clone()));
    }

    /// The window closed. If the machine still waits, the user must click on it.
    fn postpone(&mut self, machine: &MachineId) {
        let view = self.api.view();
        let mut machines = view.machines.machines.iter();
        let machine = machines.find(|other| other.id == *machine);
        if let Some(MachineView {
            id,
            approval: Some(approval),
            ..
        }) = machine
        {
            self.postponed.push((id.clone(), approval.hash.clone()));
        }
    }

    /// A click on a machine. It can wait for the user.
    fn open_machine(&mut self, machine: MachineId) {
        let mut machines = self.view.machines.machines.iter();
        match machines.find(|other| other.id == machine) {
            Some(other) if needs_answer(other) => self.approval = Some(Approval::open(machine)),
            Some(other) if other.inspector == machine::Inspector::Tickets => {
                let memory = &mut self.memory;
                self.windows.show_page(PageKind::Tickets, || {
                    memory.tickets.open();
                    Page::Tickets
                });
            }
            Some(other) if other.inspector == machine::Inspector::Mail => {
                let memory = &mut self.memory;
                self.windows.show_page(PageKind::Mail, || {
                    memory.mails.open();
                    Page::Mail
                });
            }
            Some(_) => {
                let kind = PageKind::Machine(machine.clone());
                self.windows
                    .show_page(kind, || Page::Machine(Box::new(Inspector::open(machine))));
            }
            None => {}
        }
    }

    fn open_computer(&mut self, desk: Desk, settings: &dyn SettingsApi, elapsed: f64) {
        let place = Place {
            floor: &*self.api,
            settings,
            view: &self.view,
        };
        self.windows.show_computer(&place, desk, elapsed);
    }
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
    directory: Option<Directory>,
    /// The click of this frame opened the directory, so it must not use or close it.
    is_door_click: bool,
    /// The time of Ctrl+Space, until the next key.
    prefix: Option<f64>,
    notices: Notices,
    banner: Banner,
    /// Why the saved look is not usable. The clock window of the first floor tells the user.
    look_problem: Option<String>,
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
        let theme = settings.look().theme;
        let missing = theme.filter(|theme| themes.find(theme).is_none());
        let look_problem = missing.map_or_else(
            || settings.look_problem(),
            |theme| {
                Some(format!(
                    "The theme {theme} does not exist. Select another one."
                ))
            },
        );
        let directory = Directory::start(&*office, &folder);
        Self {
            office,
            settings,
            themes,
            ui: Ui::default(),
            folder,
            floors: BTreeMap::new(),
            active: None,
            opening: None,
            directory: Some(directory),
            is_door_click: false,
            prefix: None,
            notices: Notices::default(),
            banner: Banner::default(),
            look_problem,
            cues: Vec::new(),
        }
    }

    /// The start with a project. The directory shows only if the user goes back to it.
    pub fn open(&mut self, path: &Path) {
        self.directory = None;
        self.begin_open(path);
    }

    fn begin_open(&mut self, path: &Path) {
        let id = self.office.open(path);
        self.opening = Some(Opening::new(id, path, self.ui.clock.elapsed));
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
        self.floors.get(&self.active?)?.windows.bubble()
    }

    pub fn computer(&self) -> Option<&Computer> {
        self.floors.get(&self.active?)?.windows.computer()
    }

    pub fn approval(&self) -> Option<&Approval> {
        self.floors.get(&self.active?)?.approval.as_ref()
    }

    /// Open a window of the active floor.
    pub fn show(&mut self, page: Page) {
        let floor = self.active.and_then(|active| self.floors.get_mut(&active));
        if let Some(floor) = floor {
            floor.windows.show_page(page.kind(), || page);
        }
    }

    pub fn prop(&self) -> Option<&Prop> {
        self.floors.get(&self.active?)?.windows.prop()
    }

    pub fn clock(&self) -> Option<&Settings> {
        self.floors.get(&self.active?)?.windows.clock()
    }

    /// The titles of the open windows of the active floor. The last one is in front.
    pub fn windows(&self) -> Vec<String> {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.map_or_else(Vec::new, |floor| {
            floor.windows.titles(&floor.view, &floor.memory)
        })
    }

    /// The title of the window with the keyboard.
    pub fn focus(&self) -> Option<String> {
        let floor = self.floors.get(&self.active?)?;
        floor.windows.focused(&floor.view, &floor.memory)
    }

    /// The place of an open window.
    pub fn window_area(&self, title: &str) -> Option<Rect> {
        let floor = self.floors.get(&self.active?)?;
        floor.windows.area(title, &floor.view, &floor.memory)
    }

    pub fn feedback(&self) -> Option<&Feedback> {
        self.floors.get(&self.active?)?.feedback.as_ref()
    }

    /// Another thread still reads a file for an open window.
    pub fn is_loading(&self) -> bool {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.is_some_and(|floor| floor.windows.is_loading(&floor.memory))
    }

    pub fn directory(&self) -> Option<&Directory> {
        self.directory.as_ref()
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
        floor.is_some_and(|floor| {
            floor.sim.is_moving()
                || floor.tickets.is_moving()
                || floor.mailbox.is_moving()
                || floor.pan.is_moving
                || !floor.is_free()
                || floor.windows.is_moving(&floor.memory)
        }) || self.has_start_window()
            // The next frame ends the recording of a closed window.
            || self.ui.microphone.is_active()
    }

    /// A small window shows another part of the room.
    pub fn is_sliding(&self) -> bool {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.is_some_and(|floor| floor.pan.is_moving)
    }

    /// Go to a live floor at once. The windows of the old floor wait for the user.
    pub fn visit(&mut self, id: FloorId) {
        if self.active == Some(id) || !self.floors.contains_key(&id) {
            return;
        }
        let old = self.active.and_then(|active| self.floors.get_mut(&active));
        if let Some(old) = old {
            old.approval = None;
            old.sim.hold_toast(None);
            old.memory.printer.pause();
        }
        self.active = Some(id);
        if let Some(floor) = self.floors.get_mut(&id) {
            floor.sim.elevator.call();
            if let Some(problem) = self.look_problem.take() {
                floor.windows.show_settings(&*self.settings, Some(problem));
            }
        }
    }

    /// Read the news of all live floors.
    fn update_floors(&mut self, seconds: f32, elapsed: f64) {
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
            let is_active = self.active == Some(*id);
            let cues = floor.update(seconds, elapsed, is_active);
            if is_active {
                self.cues.extend(cues);
            }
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
            // The user closed the active floor.
            self.active = None;
            match self.floors.keys().next().copied() {
                Some(next) => self.visit(next),
                None => self.show_start(),
            }
        }
        if let Some(opening) = &self.opening
            && let OpenState::Ready(id) = self.office.opening(opening.id)
            && self.floors.contains_key(&id)
        {
            // A floor that shows already can have a new directory in front of it.
            if !opening.is_there {
                self.directory = None;
                self.visit(id);
            }
            self.opening = None;
        }
    }

    fn colors(&self, theme: Option<&str>) -> &ThemeColors {
        let found = theme.and_then(|id| self.themes.find(id));
        &found.unwrap_or(self.themes.default_theme()).colors
    }

    /// Fill `ui.canvas` for one frame. Call `ui.input.begin_frame` before. Returns the sounds.
    pub fn frame(&mut self, screen: &Screen, clock: Clock) -> Vec<Cue> {
        let seconds = clock.delta;
        self.update_floors(seconds, clock.elapsed);
        self.update_prefix(clock.elapsed);
        let look = self.settings.look();
        let colors = self.colors(look.theme.as_deref()).clone();
        self.ui.begin(screen, clock, &colors);

        // The notices are in front of all windows. A drag can go over them, and over the banner.
        let input = &mut self.ui.input;
        let is_drag = input.button_down() && !input.clicked();
        let covers = |area: Rect| area.contains(input.mouse()) && !is_drag;
        let is_covered = covers(self.notices.area) || covers(self.banner.area);
        let hidden = is_covered.then(|| input.take_pointer());
        let mut tooltip = Tooltip::default();
        if let Some(id) = self.active {
            // The floor leaves the map for the frame, so that the functions below can use `self`.
            if let Some(mut floor) = self.floors.remove(&id) {
                tooltip = self.draw_floor(&mut floor, seconds);
                self.floors.insert(id, floor);
            }
        }
        self.draw_start();
        if let Some(pointer) = hidden {
            self.ui.input.give_pointer(pointer);
        }
        self.draw_banner();
        self.notices.update(&mut self.ui);
        self.ui.microphone.end_frame(&*self.settings);
        self.ui.selection.end(&self.ui.input);
        let pointer = self.ui.input.pointer();
        let card = std::mem::take(&mut self.ui.card);
        let shown = if card.is_empty() { &tooltip } else { &card };
        self.ui.tooltip(shown, pointer);

        let floor = self.active.and_then(|id| self.floors.get(&id));
        let open = OpenWindows {
            windows: floor.map_or_else(Vec::new, |floor| floor.windows.marks()),
            clock: self.clock().is_some(),
            over_all: self.approval().is_some() || self.feedback().is_some(),
            directory: self.has_start_window(),
        };
        let mouse = self.ui.input.mouse();
        let pointer = Pointer {
            x: mouse.x,
            y: mouse.y,
            pressed: self.ui.input.clicked(),
        };
        let cue = self.ui.cues.finish(open, pointer);
        self.cues.extend(cue);
        let floor = self.active.and_then(|id| self.floors.get(&id));
        self.ui.input.keys_are_commands =
            !self.has_start_window() && floor.is_none_or(Floor::is_free);
        let cues = std::mem::take(&mut self.cues);
        if self.settings.look().sounds {
            cues
        } else {
            Vec::new()
        }
    }

    /// Ctrl+Space and then S opens the Building Directory over all windows of the floor. Ctrl can be up or
    /// down for the S. Another key ends the shortcut, and only Escape does nothing else.
    fn update_prefix(&mut self, elapsed: f64) {
        let is_free = self.active.is_some() && !self.has_start_window();
        let since = self.prefix.take();
        let since = since.filter(|since| is_free && elapsed - since <= PREFIX_TIME);
        let input = &mut self.ui.input;
        if is_free && input.control() && input.pressed(Key::KEY_SPACE) {
            input.take_keys();
            self.prefix = Some(elapsed);
        } else if since.is_some() {
            if input.is_held_space() {
                // The user let go of Ctrl first.
                input.take_keys();
                self.prefix = since;
            } else if input.is_s() {
                input.take_keys();
                self.open_elevator();
            } else if !input.take_key(Key::KEY_ESCAPE) && !input.has_press() {
                self.prefix = since;
            }
        }
        self.ui.input.keys_come_alone = self.prefix.is_some();
    }

    fn open_elevator(&mut self) {
        let floor = self.active.and_then(|id| self.floors.get_mut(&id));
        if let Some(floor) = floor {
            Floor::cover(&mut self.ui, &*self.settings);
            self.directory = Some(Directory::switch(&*self.office, &floor.view.path));
        }
    }

    fn has_start_window(&self) -> bool {
        self.directory.is_some() || self.waits_for_floor()
    }

    fn waits_for_floor(&self) -> bool {
        let opening = self.opening.as_ref();
        opening.is_some_and(|opening| opening.blocks(&self.office.opening(opening.id)))
    }

    /// Offer the restart in front of the windows, but not in front of a page that covers the small office.
    fn draw_banner(&mut self) {
        let is_free = !self.has_start_window();
        let floor = self.active.and_then(|id| self.floors.get(&id));
        let shows =
            |floor: &&Floor| is_free && !floor.is_covered() && !floor.windows.hides_room(&self.ui);
        let error = match floor.filter(shows) {
            Some(floor) => {
                let below = self.notices.area;
                self.banner
                    .update(&mut self.ui, &*floor.api, &floor.view, below)
            }
            None => {
                self.banner.hide();
                None
            }
        };
        if let Some(error) = error {
            self.notice(error);
        }
    }

    fn draw_floor(&mut self, floor: &mut Floor, seconds: f32) -> Tooltip {
        let is_behind = self.has_start_window();
        floor
            .windows
            .begin(&mut self.ui, is_behind || floor.is_covered());
        let is_free = floor.windows.leaves_pointer();
        let view = floor.pan.update(&self.ui, is_free);
        let tickets = floor.tickets.look(&floor.view, self.ui.clock.elapsed);
        let mails = floor.mailbox.look(self.ui.clock.elapsed);
        let light = light_at(self.ui.clock.day_seconds());
        floor.sim.decor.follow_day(light.lamps);
        floor.plates = Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
            tickets,
            mails,
        }
        .draw();
        if !self.has_start_window() && self.ui.input.pressed(Key::KEY_F10) {
            floor.open_feedback(&mut self.ui, &*self.office, &*self.settings);
        }
        self.handle_keys(floor);
        let tooltip = self.handle_mouse(floor, view);
        // They show the text already.
        for agent in floor.windows.agents(&self.ui) {
            floor.sim.drop_toast(agent);
        }
        let now = self.ui.clock.now;
        let cues = floor.cues.update(&floor.sim, seconds, now);
        self.cues.extend(cues);
        Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
            tickets,
            mails,
        }
        .badges();
        let map = floor.sim.map();
        floor.tickets.draw(&mut self.ui, view, map);
        floor.mailbox.draw(&mut self.ui, view, map);
        floor.toasts.draw(&mut self.ui, view, &floor.sim);
        // The room can have opened one of them.
        let is_behind = self.has_start_window();
        let mut hidden = (is_behind || floor.is_covered()).then(|| self.ui.input.hide());
        let scene = Scene {
            floor: &*floor.api,
            settings: &*self.settings,
            themes: &self.themes,
            view: &floor.view,
            sim: &floor.sim,
            room: view,
            is_covered: hidden.is_some(),
        };
        floor.windows.draw(&mut self.ui, &scene, &mut floor.memory);
        if let Some(hidden) = hidden.take_if(|_| !is_behind) {
            self.ui.input.show(hidden);
        }
        if !self.has_start_window() {
            floor.ask_for_machines();
        }
        let has_feedback = floor.feedback.is_some();
        let below = (has_feedback && !is_behind).then(|| self.ui.input.hide());
        if let Some(mut approval) = floor.approval.take() {
            self.ui.accept = !has_feedback && !is_behind;
            if approval.update(&mut self.ui, &*floor.api) {
                floor.approval = Some(approval);
            } else {
                floor.postpone(approval.machine());
            }
            self.ui.accept = true;
        }
        if let Some(below) = below {
            self.ui.input.show(below);
        }
        if let Some(mut feedback) = floor.feedback.take() {
            self.ui.accept = !is_behind;
            let stays = feedback.update(&mut self.ui, &*self.office, &*self.settings);
            floor.feedback = stays.then_some(feedback);
            self.ui.accept = true;
        }
        if let Some(hidden) = hidden {
            self.ui.input.show(hidden);
        }
        tooltip
    }

    /// The number of a desk opens its computer. A window with the keyboard gets the keys instead.
    fn handle_keys(&mut self, floor: &mut Floor) {
        if self.has_start_window() || !floor.is_free() {
            return;
        }
        if let Some(desk) = self.ui.input.number().and_then(Desk::new) {
            floor.open_computer(desk, &*self.settings, self.ui.clock.elapsed);
        }
    }

    /// Hover shows a tooltip, or keeps a popup. A click on an agent or its popup opens its bubble.
    fn handle_mouse(&mut self, floor: &mut Floor, view: View) -> Tooltip {
        let mouse = self.ui.input.mouse();
        let clicked = self.ui.input.clicked();
        let elapsed = self.ui.clock.elapsed;
        let is_free = floor.windows.leaves_pointer();
        let speaker = floor.toasts.at(mouse).filter(|_| is_free);
        floor.sim.hold_toast(speaker);
        if !is_free || speaker.is_some() {
            floor.sim.decor.hover(None);
        }
        if !is_free {
            return Tooltip::default();
        }
        if let Some(speaker) = speaker {
            // An away agent has no bubble, but it has a computer.
            let agent = floor.agent(speaker).map(|agent| &agent.summary);
            let away = agent.filter(|agent| agent.away.is_some());
            match away.map(|agent| agent.desk) {
                _ if !clicked => {}
                Some(desk) => floor.open_computer(desk, &*self.settings, elapsed),
                None => floor.windows.show_chat(&*floor.api, speaker, elapsed),
            }
            return Tooltip::default();
        }
        let mut room = Room {
            ui: &mut self.ui,
            view,
            floor: &floor.view,
            sim: &floor.sim,
            tickets: Look::default(),
            mails: MailLook::default(),
        };
        let target = room.target(&floor.plates, mouse);
        let facts_clock = room.ui.clock.clone();
        let facts_theme = room.ui.theme.clone();
        let meeting = floor.memory.lounge.meetings.status();
        let facts = Facts {
            floor: &floor.view,
            sim: &floor.sim,
            clock: &facts_clock,
            theme: &facts_theme,
            meeting: meeting.as_deref(),
        };
        let tooltip = match &target {
            Some(Target::Worker(worker)) => Tooltip::agent(&facts, worker),
            Some(Target::Prop(prop)) => Tooltip::prop(&facts, &prop.kind),
            None => Tooltip::default(),
        };
        if let Some(target) = &target {
            room.highlight(target);
        }
        let below = match &target {
            Some(Target::Prop(prop)) => Some(prop),
            _ => None,
        };
        floor.sim.decor.hover(below);
        if !clicked {
            return tooltip;
        }
        if let Some(Target::Worker(worker)) = &target {
            let agent = worker.info.id;
            floor.windows.show_chat(&*floor.api, agent, elapsed);
        }
        if let Some(Target::Prop(prop)) = &target {
            match &prop.kind {
                PropKind::Machine(id, _) => floor.open_machine(id.clone()),
                PropKind::Whiteboard => {
                    let kind = PageKind::Whiteboard;
                    floor.windows.show_page(kind, || Page::Whiteboard);
                }
                PropKind::Printer => {
                    let memory = &mut floor.memory;
                    floor.windows.show_page(PageKind::Printer, || {
                        memory.printer.open();
                        Page::Printer
                    });
                }
                PropKind::ServerRack => {
                    let page = || Page::ServerRack(Jobs::default());
                    floor.windows.show_page(PageKind::ServerRack, page);
                }
                PropKind::CoffeeTable => {
                    let kind = PageKind::CoffeeTable;
                    floor.windows.show_page(kind, || Page::CoffeeTable);
                }
                PropKind::Clock => floor.windows.show_settings(&*self.settings, None),
                PropKind::Desk(desk) => floor.open_computer(*desk, &*self.settings, elapsed),
                PropKind::WaterDispenser => self.cues.push(Cue::WaterGlug),
                PropKind::Elevator => {
                    Floor::cover(&mut self.ui, &*self.settings);
                    self.directory = Some(Directory::switch(&*self.office, &floor.view.path));
                    self.is_door_click = true;
                }
                PropKind::Tv => {
                    let page = || Page::Utilization(Utilization::default());
                    floor.windows.show_page(PageKind::Utilization, page);
                }
                PropKind::GitStation => {
                    let page = || Page::Git(Box::default());
                    floor.windows.show_page(PageKind::Git, page);
                }
                PropKind::Fridge
                | PropKind::Kitchenette(_)
                | PropKind::SnackMachine
                | PropKind::Bookshelf
                | PropKind::Lamp
                | PropKind::Dartboard
                | PropKind::Picture(_) => {
                    let lamps = light_at(self.ui.clock.day_seconds()).lamps;
                    self.cues.extend(floor.sim.decor.click(prop, lamps));
                }
                PropKind::Table
                | PropKind::Sofa(_)
                | PropKind::Beanbag(_)
                | PropKind::Counter(_)
                | PropKind::Planter
                | PropKind::Plant
                | PropKind::Window
                | PropKind::Partition(_) => {}
            }
        }
        tooltip
    }

    fn draw_start(&mut self) {
        let elapsed = self.ui.clock.elapsed;
        let is_door_click = std::mem::take(&mut self.is_door_click);
        let state = self
            .opening
            .as_ref()
            .map(|opening| self.office.opening(opening.id));
        let is_dialog = self
            .opening
            .as_ref()
            .zip(state.as_ref())
            .is_some_and(|(opening, state)| opening.is_visible(state, elapsed));
        if let (Some(opening), Some(state), true) = (&mut self.opening, &state, is_dialog) {
            match opening.update(&mut self.ui, state) {
                Some(Decision::Answer(answer)) => self.office.answer(opening.id, answer),
                Some(Decision::Back) => {
                    self.opening = None;
                    if self.directory.is_none() && self.active.is_none() {
                        self.show_start();
                    }
                }
                None => {}
            }
        } else if let Some(mut directory) = self.directory.take() {
            self.ui.accept &= !self.waits_for_floor() && !is_door_click;
            let choice = directory.update(&mut self.ui, &*self.office, self.active);
            self.directory = Some(directory);
            match choice {
                Some(Choice::Enter(path)) => self.enter(&path),
                Some(Choice::Evict { floor, force }) => self.evict(floor, force),
                Some(Choice::Close) => self.directory = None,
                None => {}
            }
        }
        self.ui.accept = true;
    }

    fn show_start(&mut self) {
        if self.directory.is_none() {
            self.directory = Some(Directory::start(&*self.office, &self.folder));
        }
    }

    fn enter(&mut self, path: &Path) {
        let mut floors = self.floors.iter();
        let live = floors.find(|(_, floor)| floor.view.path == path);
        let live = live.map(|(id, _)| *id);
        if live.is_some() && live == self.active {
            self.directory = None;
            return;
        }
        // The engine records the visit. A live floor shows at once.
        self.begin_open(path);
        if let Some(floor) = live {
            self.directory = None;
            self.visit(floor);
            if let Some(opening) = &mut self.opening {
                opening.is_there = true;
            }
        }
    }

    /// The saved state stays. A new visit gets a new floor number.
    fn evict(&mut self, floor: FloorId, force: bool) {
        if !matches!(self.office.close(floor, force), CloseResult::Working(_)) {
            self.office.forget(floor);
            return;
        }
        // The work started after the question.
        if let (Some(directory), Some(floor)) = (&mut self.directory, self.floors.get(&floor)) {
            directory.ask_again(&*self.office, &floor.view.path);
        }
    }
}
