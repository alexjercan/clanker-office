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
use crate::ui::bubble::{Bubble, Place};
use crate::ui::canvas::Rect;
use crate::ui::clock::Clock;
use crate::ui::computer::{self, Computer, Seat};
use crate::ui::directory::{Choice, Directory};
use crate::ui::feedback::Feedback;
use crate::ui::inspector::Inspector;
use crate::ui::jobs::Jobs;
use crate::ui::notice::Notices;
use crate::ui::prop::{Memory, Next, Page, Prop};
use crate::ui::settings::{self, Settings};
use crate::ui::toast::Toasts;
use crate::ui::tooltip::{Facts, Tooltip};
use crate::ui::utilization::Utilization;
use crate::ui::{Screen, Ui};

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
    bubble: Option<Bubble>,
    /// In front of the window that opened it.
    computer: Option<Computer>,
    approval: Option<Approval>,
    prop: Option<Prop>,
    memory: Memory,
    /// The window of the clock on the wall.
    clock: Option<Settings>,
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
            bubble: None,
            computer: None,
            approval: None,
            prop: None,
            memory: Memory::default(),
            clock: None,
            feedback: None,
            postponed: Vec::new(),
        }
    }

    fn has_window(&self) -> bool {
        self.computer.is_some()
            || self.approval.is_some()
            || self.prop.is_some()
            || self.clock.is_some()
            || self.feedback.is_some()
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
            self.prop = None;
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

    /// The window that the user sees, and not the one behind a computer.
    fn open_prop(&self) -> Option<&Prop> {
        self.prop.as_ref().filter(|_| self.computer.is_none())
    }

    /// The bug report stays, because its text is saved nowhere.
    fn close_windows(&mut self, settings: &dyn SettingsApi) {
        if let Some(mut bubble) = self.bubble.take() {
            bubble.chat.close(settings);
        }
        if let Some(mut computer) = self.computer.take() {
            computer.close(settings);
        }
        self.prop = None;
        self.approval = None;
        self.clock = None;
        self.sim.hold_toast(None);
    }

    /// Another window opens over the windows of the floor. A recording in one of them ends.
    fn cover(&mut self, ui: &mut Ui, settings: &dyn SettingsApi) {
        if let Some(bubble) = &mut self.bubble {
            bubble.chat.close(settings);
        }
        if let Some(computer) = &mut self.computer {
            computer.close(settings);
        }
        ui.microphone.cancel(settings);
        ui.selection.clear();
    }

    fn open_feedback(&mut self, ui: &mut Ui, settings: &dyn SettingsApi) {
        if self.feedback.is_some() {
            return;
        }
        self.cover(ui, settings);
        self.feedback = Some(Feedback::open(ui));
    }

    /// A new machine asks the user, but only if nothing else is open.
    fn ask_for_machines(&mut self) {
        if self.has_window() || self.bubble.is_some() {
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
                self.memory.tickets.open();
                self.prop = Some(Prop::open(Page::Tickets));
            }
            Some(other) if other.inspector == machine::Inspector::Mail => {
                self.memory.mails.open();
                self.prop = Some(Prop::open(Page::Mail));
            }
            Some(_) => {
                self.prop = Some(Prop::open(Page::Machine(Box::new(Inspector::open(
                    machine,
                )))))
            }
            None => {}
        }
    }

    fn open_computer(&mut self, desk: Desk, settings: &dyn SettingsApi, elapsed: f64) {
        self.close_windows(settings);
        self.show_computer(desk, settings, elapsed);
    }

    /// The window of a prop stays behind the computer.
    fn show_computer(&mut self, desk: Desk, settings: &dyn SettingsApi, elapsed: f64) {
        let place = computer::Place {
            floor: &*self.api,
            settings,
            view: &self.view,
        };
        self.computer = Some(Computer::open(&place, desk, elapsed));
    }

    /// `None` closes the bubble.
    fn show_bubble(&mut self, agent: Option<AgentId>, settings: &dyn SettingsApi, elapsed: f64) {
        if let Some(mut bubble) = self.bubble.take() {
            bubble.chat.close(settings);
        }
        self.bubble = agent.map(|agent| Bubble::open(&*self.api, agent, elapsed));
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
        self.floors.get(&self.active?)?.bubble.as_ref()
    }

    pub fn computer(&self) -> Option<&Computer> {
        self.floors.get(&self.active?)?.computer.as_ref()
    }

    pub fn approval(&self) -> Option<&Approval> {
        self.floors.get(&self.active?)?.approval.as_ref()
    }

    /// Open a window of the active floor in place of the open one.
    pub fn show(&mut self, page: Page) {
        let floor = self.active.and_then(|active| self.floors.get_mut(&active));
        if let Some(floor) = floor {
            floor.prop = Some(Prop::open(page));
        }
    }

    pub fn prop(&self) -> Option<&Prop> {
        self.floors.get(&self.active?)?.open_prop()
    }

    pub fn clock(&self) -> Option<&Settings> {
        self.floors.get(&self.active?)?.clock.as_ref()
    }

    pub fn feedback(&self) -> Option<&Feedback> {
        self.floors.get(&self.active?)?.feedback.as_ref()
    }

    /// Another thread still reads a file for an open window.
    pub fn is_loading(&self) -> bool {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.is_some_and(|floor| {
            let prop = floor.open_prop();
            let computer = floor.computer.as_ref();
            let shows_work = computer.is_some_and(Computer::shows_work);
            shows_work && floor.memory.work.is_loading()
                || prop.is_some_and(|prop| prop.is_loading(&floor.memory))
        })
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
                || floor.bubble.is_some()
                || floor.has_window()
        }) || self.has_start_window()
            // The next frame ends the recording of a closed window.
            || self.ui.microphone.is_active()
    }

    /// A small window shows another part of the room.
    pub fn is_sliding(&self) -> bool {
        let floor = self.active.and_then(|active| self.floors.get(&active));
        floor.is_some_and(|floor| floor.pan.is_moving)
    }

    /// Go to a live floor at once. The windows of the old floor close.
    pub fn visit(&mut self, id: FloorId) {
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
            if let Some(problem) = self.look_problem.take() {
                floor.clock = Some(Settings::open(&*self.settings, Some(problem)));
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

        let open = OpenWindows {
            desk: self.computer().map(|computer| computer.desk().get()),
            bubble: self.bubble().map(Bubble::agent),
            directory: self.has_start_window(),
            prop: self.approval().is_some() || self.prop().is_some() || self.feedback().is_some(),
            clock: self.clock().is_some(),
        };
        let mouse = self.ui.input.mouse();
        let pointer = Pointer {
            x: mouse.x,
            y: mouse.y,
            pressed: self.ui.input.clicked(),
        };
        let cue = self.ui.cues.finish(open, pointer);
        self.cues.extend(cue);
        let has_window = |floor: &Floor| floor.has_window() || floor.bubble.is_some();
        let floor = self.active.and_then(|id| self.floors.get(&id));
        self.ui.input.keys_are_commands =
            !self.has_start_window() && !floor.is_some_and(has_window);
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
            floor.cover(&mut self.ui, &*self.settings);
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

    /// Offer the restart in the room, but not behind another window.
    fn draw_banner(&mut self) {
        let is_free = !self.has_start_window();
        let floor = self.active.and_then(|id| self.floors.get(&id));
        let error = match floor.filter(|floor| is_free && !floor.has_window()) {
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
        let is_free = !self.has_start_window() && !floor.has_window() && floor.bubble.is_none();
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
            floor.open_feedback(&mut self.ui, &*self.settings);
        }
        self.handle_keys(floor);
        let tooltip = self.handle_mouse(floor, view);
        let bubble = floor.bubble.as_ref().map(Bubble::agent);
        let computer = floor.computer.as_ref().and_then(Computer::agent);
        // They show the text already.
        for agent in bubble.into_iter().chain(computer) {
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
        let is_behind = self.has_start_window();
        let mut hidden = (is_behind || floor.feedback.is_some()).then(|| self.ui.input.hide());
        // A window above gets the input.
        let accept = hidden.is_none();
        if let Some(mut bubble) = floor.bubble.take() {
            self.ui.accept = accept;
            let place = Place {
                floor: &*floor.api,
                settings: &*self.settings,
                sim: &floor.sim,
                view,
            };
            let agent = floor.agent(bubble.agent());
            let stays = bubble.update(&mut self.ui, &place, agent);
            let follows = self.ui.follows.take();
            if let Some(reference) = follows {
                let place = computer::Place {
                    floor: &*floor.api,
                    settings: &*self.settings,
                    view: &floor.view,
                };
                let (seat, go) = (Seat::chat(bubble.agent()), reference.into());
                let prop = floor.prop.take();
                let prop = Prop::from_computer(prop, &place, &mut floor.memory, seat, go);
                floor.prop = Some(prop);
            }
            if stays && follows.is_none() {
                floor.bubble = Some(bubble);
            } else {
                bubble.chat.close(&*self.settings);
            }
            self.ui.accept = true;
        }
        if let Some(mut computer) = floor.computer.take() {
            self.ui.accept = accept;
            let place = computer::Place {
                floor: &*floor.api,
                settings: &*self.settings,
                view: &floor.view,
            };
            let prop = floor.prop.as_ref();
            let back = prop.map(|prop| prop.name(&floor.memory, &floor.view));
            let work = &mut floor.memory.work;
            let next = computer.update(&mut self.ui, &place, back.as_deref(), work);
            if next == computer::Next::Stay {
                floor.computer = Some(computer);
            } else {
                computer.close(&*self.settings);
            }
            match next {
                computer::Next::Close => floor.prop = None,
                computer::Next::Go(seat, go) => {
                    let prop = floor.prop.take();
                    let prop = Prop::from_computer(prop, &place, &mut floor.memory, seat, go);
                    floor.prop = Some(prop);
                }
                computer::Next::Stay | computer::Next::Back => {}
            }
            self.ui.accept = true;
            // The window behind it gets only the next input.
        } else if let Some(mut prop) = floor.prop.take() {
            self.ui.accept = accept;
            let place = computer::Place {
                floor: &*floor.api,
                settings: &*self.settings,
                view: &floor.view,
            };
            let next = prop.update(&mut self.ui, &place, &floor.sim, &mut floor.memory);
            if !matches!(next, Next::Close | Next::OnlyComputer(_)) {
                floor.prop = Some(prop);
            }
            let seat = match next {
                Next::Stay | Next::Close => None,
                Next::Computer(seat) | Next::OnlyComputer(seat) => Some(seat),
            };
            if let Some(seat) = seat
                && let Some(agent) = floor.view.agent(seat.agent())
            {
                let desk = agent.summary.desk;
                floor.show_computer(desk, &*self.settings, self.ui.clock.elapsed);
                if let Some(computer) = &mut floor.computer {
                    computer.show(&mut floor.memory.work, seat);
                }
            }
            self.ui.accept = true;
        }
        if let Some(mut clock) = floor.clock.take() {
            self.ui.accept = accept;
            let context = settings::Context {
                settings: &*self.settings,
                themes: &self.themes,
                browser_issue: floor.view.browser_issue.as_deref(),
            };
            floor.clock = clock.update(&mut self.ui, &context).then_some(clock);
            self.ui.accept = true;
        }
        if !self.has_start_window() {
            floor.ask_for_machines();
        }
        if let Some(mut approval) = floor.approval.take() {
            self.ui.accept = accept;
            if approval.update(&mut self.ui, &*floor.api) {
                floor.approval = Some(approval);
            } else {
                floor.postpone(approval.machine());
            }
            self.ui.accept = true;
        }
        if let Some(hidden) = hidden.take_if(|_| !is_behind) {
            self.ui.input.show(hidden);
        }
        if let Some(mut feedback) = floor.feedback.take() {
            self.ui.accept = !is_behind;
            let stays = feedback.update(&mut self.ui, &*floor.api, &*self.settings);
            floor.feedback = stays.then_some(feedback);
            self.ui.accept = true;
        }
        if let Some(hidden) = hidden {
            self.ui.input.show(hidden);
        }
        tooltip
    }

    /// The number of a desk opens its computer. An open window or bubble gets the keys instead.
    fn handle_keys(&mut self, floor: &mut Floor) {
        let has_window = self.has_start_window() || floor.has_window() || floor.bubble.is_some();
        if has_window {
            return;
        }
        if let Some(desk) = self.ui.input.number().and_then(Desk::new) {
            floor.open_computer(desk, &*self.settings, self.ui.clock.elapsed);
        }
    }

    /// Hover shows a tooltip, or keeps a popup. A click on an agent or its popup opens its bubble, and a
    /// click outside closes it.
    fn handle_mouse(&mut self, floor: &mut Floor, view: View) -> Tooltip {
        let mouse = self.ui.input.mouse();
        let clicked = self.ui.input.clicked();
        let elapsed = self.ui.clock.elapsed;
        let open = floor.bubble.as_ref().map(Bubble::agent);
        let is_free = !self.has_start_window()
            && !floor.has_window()
            && !floor
                .bubble
                .as_ref()
                .is_some_and(|bubble| bubble.contains(mouse));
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
                None => floor.show_bubble(Some(speaker), &*self.settings, elapsed),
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
            match &prop.kind {
                PropKind::Machine(id, _) => floor.open_machine(id.clone()),
                PropKind::Whiteboard => floor.prop = Some(Prop::open(Page::Whiteboard)),
                PropKind::Printer => {
                    floor.memory.printer.open();
                    floor.prop = Some(Prop::open(Page::Printer));
                }
                PropKind::ServerRack => {
                    floor.prop = Some(Prop::open(Page::ServerRack(Jobs::default())));
                }
                PropKind::CoffeeTable => floor.prop = Some(Prop::open(Page::CoffeeTable)),
                PropKind::Clock => floor.clock = Some(Settings::open(&*self.settings, None)),
                PropKind::Desk(desk) => floor.open_computer(*desk, &*self.settings, elapsed),
                PropKind::WaterDispenser => self.cues.push(Cue::WaterGlug),
                PropKind::Elevator => {
                    self.directory = Some(Directory::switch(&*self.office, &floor.view.path));
                    // The same click must not use a control of the window.
                    self.ui.accept = false;
                }
                PropKind::Tv => {
                    floor.prop = Some(Prop::open(Page::Utilization(Utilization::default())));
                }
                PropKind::GitStation => floor.prop = Some(Prop::open(Page::Git(Box::default()))),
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
            self.ui.accept &= !self.waits_for_floor();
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
