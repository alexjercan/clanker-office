//! The open windows of a floor. They are in one order from the back to the front, and only one of them has the
//! keyboard. In a small office, the front window covers the room, and the others wait behind their tabs.

use office_core::agent::Desk;
use office_core::api::{FloorApi, FloorView, SettingsApi};
use office_core::ids::AgentId;
use office_core::theme::Themes;
use office_sim::map::View;
use office_sim::sim::Sim;

use crate::input::Key;
use crate::ui::MARGIN;
use crate::ui::Ui;
use crate::ui::bubble::{self, Bubble};
use crate::ui::canvas::{Point, Rect};
use crate::ui::computer::{self, Computer, Place, Seat};
use crate::ui::frame::{Recording, RecordingClick, Tab, TabClick, WindowId};
use crate::ui::microphone::Request;
use crate::ui::prop::{self, Go, Memory, Page, PageKind, Prop};
use crate::ui::settings::{self, Settings};
use crate::ui::tooltip::Tooltip;
use crate::ui::work::Work;

/// An office with less space than this shows one window at a time.
const SMALL_COLUMNS: i32 = 130;
const SMALL_ROWS: i32 = 19;
/// Of the office. Two or three windows fit beside each other.
const SIZE: (f32, f32) = (0.57, 0.65);
/// The rows of the whiteboard have more columns.
const BOARD_SIZE: (f32, f32) = (0.64, 0.65);
/// The largest screen in columns and rows of text.
const SCREEN: (i32, i32) = (116, 27);
const BOARD_SCREEN: (i32, i32) = (148, 30);
/// A window that the user moves keeps this part of its title in the office, in cells.
const GRIP_COLUMNS: i32 = 10;
/// The step to the next window at the same place, in borders.
const STAGGER: i32 = 14;
/// Seconds of the list of windows after a step with the keys.
const LIST_TIME: f64 = 1.0;

/// What a window shows.
#[derive(Debug)]
enum Inside {
    /// The chat at the employee.
    Bubble(Box<Bubble>),
    /// The computer is in front of the page that opened it.
    Pages {
        computer: Option<Box<Computer>>,
        prop: Option<Box<Prop>>,
    },
    Settings(Box<Settings>),
}

/// Only one window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Agent(AgentId),
    Desk(Desk),
    Page(PageKind),
    Settings,
}

#[derive(Debug)]
struct Window {
    id: WindowId,
    inside: Inside,
    /// Where the user moved it, or its first place. A bubble without a place is at its employee.
    at: Option<Point>,
    /// The place of the last frame.
    area: Rect,
    /// The click or the key that opened it must not use its controls.
    is_new: bool,
    /// The user closed it, but it waits for the last text of its recording.
    is_closing: bool,
}

/// What has the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pointer {
    #[default]
    Room,
    Window(WindowId),
    /// The tabs and the signs of the recording.
    Signs,
    /// A window over the whole office.
    Nothing,
}

/// The user moves a window.
#[derive(Clone, Copy, Debug)]
struct Move {
    window: WindowId,
    /// From the corner of the window.
    from: Point,
}

#[derive(Debug, Default)]
pub struct Windows {
    /// The last one is in front.
    list: Vec<Window>,
    last_id: u32,
    /// The window with the keyboard. Without it, the user is in the room.
    focus: Option<WindowId>,
    pointer: Pointer,
    /// What got the press of the button. It keeps the pointer until the button is up.
    pressed: Option<Pointer>,
    moves: Option<Move>,
    /// The places of the tabs and of the signs in the last frame.
    signs: Vec<Rect>,
    /// The size of the office in the last frame with windows beside each other.
    office: (i32, i32),
    /// The list of windows shows until this time.
    list_until: Option<f64>,
}

/// What the windows need of the floor.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub floor: &'a dyn FloorApi,
    pub settings: &'a dyn SettingsApi,
    pub themes: &'a Themes,
    pub view: &'a FloorView,
    pub sim: &'a Sim,
    pub room: View,
    /// A window over the whole office has the input.
    pub is_covered: bool,
}

impl<'a> Scene<'a> {
    fn place(&self) -> Place<'a> {
        Place {
            floor: self.floor,
            settings: self.settings,
            view: self.view,
        }
    }
}

/// What happens after a frame of a window.
enum Next {
    Stay,
    Close,
    Prop(prop::Next),
    Computer(computer::Next),
    /// A link in a bubble.
    Follow(Seat, Go),
}

impl Window {
    fn kind(&self) -> Option<Kind> {
        match &self.inside {
            Inside::Bubble(bubble) => Some(Kind::Agent(bubble.agent())),
            Inside::Settings(_) => Some(Kind::Settings),
            Inside::Pages { computer, prop } => match (computer, prop) {
                (Some(computer), _) => Some(match computer.agent() {
                    Some(agent) => Kind::Agent(agent),
                    None => Kind::Desk(computer.desk()),
                }),
                (None, Some(prop)) => Some(Kind::Page(prop.page().kind())),
                (None, None) => None,
            },
        }
    }

    fn title(&self, view: &FloorView, memory: &Memory) -> String {
        match (self.kind(), &self.inside) {
            (Some(Kind::Agent(agent)), _) => view
                .agent(agent)
                .map_or_else(String::new, |agent| agent.summary.name.clone()),
            (Some(Kind::Desk(desk)), _) => format!("Desk {desk}"),
            (_, Inside::Pages { prop, .. }) => prop
                .as_ref()
                .map_or_else(String::new, |prop| prop.name(memory, view)),
            _ => settings::TITLE.to_owned(),
        }
    }

    fn page(&self) -> Option<&Prop> {
        match &self.inside {
            Inside::Pages {
                computer: None,
                prop: Some(prop),
            } => Some(prop),
            _ => None,
        }
    }

    fn computer(&self) -> Option<&Computer> {
        match &self.inside {
            Inside::Pages { computer, .. } => computer.as_deref(),
            _ => None,
        }
    }

    fn is_bubble(&self) -> bool {
        matches!(self.inside, Inside::Bubble(_))
    }

    /// The open image of the printer has the complete office.
    fn is_full(&self, scene: &Scene, memory: &mut Memory) -> bool {
        self.page()
            .is_some_and(|prop| prop.shows_image(memory, scene.view))
    }

    fn size(&self, ui: &Ui) -> (i32, i32) {
        let part = |(width, height): (f32, f32), (columns, rows): (i32, i32)| {
            let frame = ui.window_frame();
            (
                ((ui.width as f32 * width) as i32).min(columns * ui.cell + frame.0),
                ((ui.height as f32 * height) as i32).min(rows * ui.line + frame.1),
            )
        };
        match self.page().map(Prop::page) {
            Some(Page::Whiteboard) => part(BOARD_SIZE, BOARD_SCREEN),
            _ if matches!(self.inside, Inside::Settings(_)) => {
                let size = part(SIZE, SCREEN);
                (size.0.min(settings::WIDTH + ui.window_frame().0), size.1)
            }
            _ => part(SIZE, SCREEN),
        }
    }
}

/// The part of an area that another one covers.
fn covered(area: Rect, other: Rect) -> f32 {
    let common = area.common(&other);
    common.width.max(0.0) * common.height.max(0.0)
}

fn is_small(ui: &Ui) -> bool {
    ui.width < SMALL_COLUMNS * ui.cell || ui.height < SMALL_ROWS * ui.line
}

impl Windows {
    pub fn is_empty(&self) -> bool {
        !self.list.iter().any(|window| !window.is_closing)
    }

    /// A window has the keyboard.
    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }

    /// In a small office, a window can cover the complete room.
    pub fn hides_room(&self, ui: &Ui) -> bool {
        let focus = self.focus.and_then(|id| self.find(id));
        is_small(ui) && focus.is_some_and(|window| !window.is_bubble())
    }

    /// The pointer is on the room, and not on a window.
    pub fn leaves_pointer(&self) -> bool {
        self.pointer == Pointer::Room
    }

    /// Each open window with its desk, in the order of opening, for the sounds.
    pub fn marks(&self) -> Vec<(u32, Option<u8>)> {
        let open = self.list.iter().filter(|window| !window.is_closing);
        let marks = open.map(|window| match &window.inside {
            Inside::Pages {
                computer: Some(computer),
                ..
            } => (window.id.0, Some(computer.desk().get())),
            _ => (window.id.0, None),
        });
        let mut marks: Vec<_> = marks.collect();
        marks.sort_unstable();
        marks
    }

    /// From the front to the back.
    fn open(&self) -> impl Iterator<Item = &Window> {
        self.list.iter().rev().filter(|window| !window.is_closing)
    }

    /// The bubble that is the nearest to the front.
    pub fn bubble(&self) -> Option<&Bubble> {
        self.open().find_map(|window| match &window.inside {
            Inside::Bubble(bubble) => Some(&**bubble),
            _ => None,
        })
    }

    pub fn computer(&self) -> Option<&Computer> {
        self.open().find_map(|window| match &window.inside {
            Inside::Pages { computer, .. } => computer.as_deref(),
            _ => None,
        })
    }

    pub fn prop(&self) -> Option<&Prop> {
        self.open().find_map(Window::page)
    }

    pub fn clock(&self) -> Option<&Settings> {
        self.open().find_map(|window| match &window.inside {
            Inside::Settings(settings) => Some(&**settings),
            _ => None,
        })
    }

    /// The titles from the back to the front.
    pub fn titles(&self, view: &FloorView, memory: &Memory) -> Vec<String> {
        let titles = self.open().map(|window| window.title(view, memory));
        let mut titles: Vec<_> = titles.collect();
        titles.reverse();
        titles
    }

    /// The title of the window with the keyboard.
    pub fn focused(&self, view: &FloorView, memory: &Memory) -> Option<String> {
        let window = self.find(self.focus?)?;
        Some(window.title(view, memory))
    }

    /// The place of a window in the last frame.
    pub fn area(&self, title: &str, view: &FloorView, memory: &Memory) -> Option<Rect> {
        let mut open = self.open();
        let window = open.find(|window| window.title(view, memory) == title)?;
        Some(window.area)
    }

    /// Another thread still reads a file for a window that shows.
    pub fn is_loading(&self, memory: &Memory) -> bool {
        self.open().any(|window| match &window.inside {
            Inside::Pages {
                computer: Some(computer),
                ..
            } => {
                let work = computer.agent().and_then(|agent| memory.works.get(&agent));
                computer.shows_work() && work.is_some_and(Work::is_loading)
            }
            _ => window.page().is_some_and(|prop| prop.is_loading(memory)),
        })
    }

    /// The agents of the conversations that the user sees.
    pub fn agents(&self, ui: &Ui) -> Vec<AgentId> {
        let small = is_small(ui);
        let shown = self.open().filter(|window| self.shows(window, small));
        shown
            .filter_map(|window| match window.kind() {
                Some(Kind::Agent(agent)) => Some(agent),
                _ => None,
            })
            .collect()
    }

    fn shows(&self, window: &Window, small: bool) -> bool {
        !window.is_closing && (!small || self.focus == Some(window.id))
    }

    fn find(&self, id: WindowId) -> Option<&Window> {
        self.list.iter().find(|window| window.id == id)
    }

    fn find_mut(&mut self, id: WindowId) -> Option<&mut Window> {
        self.list.iter_mut().find(|window| window.id == id)
    }

    fn of_kind(&self, kind: &Kind) -> Option<WindowId> {
        let mut list = self.list.iter();
        let window = list.find(|window| window.kind().as_ref() == Some(kind))?;
        Some(window.id)
    }

    /// Bring a window to the front, and give it the keyboard.
    fn raise(&mut self, id: WindowId) {
        if let Some(index) = self.list.iter().position(|window| window.id == id) {
            let mut window = self.list.remove(index);
            window.is_closing = false;
            self.list.push(window);
            self.focus = Some(id);
        }
    }

    fn add(&mut self, inside: Inside) -> WindowId {
        self.last_id += 1;
        let id = WindowId(self.last_id);
        self.list.push(Window {
            id,
            inside,
            at: None,
            area: Rect::default(),
            is_new: true,
            is_closing: false,
        });
        self.focus = Some(id);
        id
    }

    /// The front window that stays gets the keyboard.
    fn remove(&mut self, id: WindowId) {
        self.list.retain(|window| window.id != id);
        self.leave(id);
    }

    fn leave(&mut self, id: WindowId) {
        if self.focus == Some(id) {
            let front = self.open().next().map(|window| window.id);
            self.focus = front;
        }
    }

    /// The recording of a window ends with its last text, so the window waits for it out of sight.
    fn close(&mut self, ui: &mut Ui, settings: &dyn SettingsApi, id: WindowId) {
        if ui.microphone.window() != Some(id) {
            self.remove(id);
            return;
        }
        ui.microphone.stop(settings);
        if let Some(window) = self.find_mut(id) {
            window.is_closing = true;
        }
        self.leave(id);
    }

    /// Show the window of a page. `make` is only for a new window.
    pub fn show_page(&mut self, kind: PageKind, make: impl FnOnce() -> Page) {
        match self.of_kind(&Kind::Page(kind)) {
            Some(id) => self.raise(id),
            None => {
                self.add(Inside::Pages {
                    computer: None,
                    prop: Some(Box::new(Prop::open(make()))),
                });
            }
        }
    }

    pub fn show_settings(&mut self, settings: &dyn SettingsApi, notice: Option<String>) {
        match self.of_kind(&Kind::Settings) {
            Some(id) if notice.is_none() => self.raise(id),
            old => {
                if let Some(id) = old {
                    self.remove(id);
                }
                let settings = Settings::open(settings, notice);
                self.add(Inside::Settings(Box::new(settings)));
            }
        }
    }

    pub fn close_page(&mut self, kind: PageKind) {
        if let Some(id) = self.of_kind(&Kind::Page(kind)) {
            self.remove(id);
        }
    }

    /// The chat with an agent. Its computer can be open already.
    pub fn show_chat(&mut self, floor: &dyn FloorApi, agent: AgentId, elapsed: f64) {
        match self.of_kind(&Kind::Agent(agent)) {
            Some(id) => self.raise(id),
            None => {
                let bubble = Bubble::open(floor, agent, elapsed);
                self.add(Inside::Bubble(Box::new(bubble)));
            }
        }
    }

    /// The computer of a desk. An open bubble of its agent becomes the computer, with its recording.
    pub fn show_computer(&mut self, place: &Place, desk: Desk, elapsed: f64) {
        let mut agents = place.view.agents.iter();
        let agent = agents.find(|agent| agent.summary.desk == desk);
        let kind = agent.map_or(Kind::Desk(desk), |agent| Kind::Agent(agent.summary.id));
        match self.of_kind(&kind) {
            Some(id) => {
                self.raise(id);
                if let Some(window) = self.find_mut(id) {
                    window.become_computer(place, desk, elapsed);
                }
            }
            None => {
                let computer = Computer::open(place, desk, elapsed);
                self.add(Inside::Pages {
                    computer: Some(Box::new(computer)),
                    prop: None,
                });
            }
        }
    }

    /// Go to the next window in the order of opening.
    fn cycle(&mut self, step: isize, elapsed: f64) {
        let mut ids: Vec<_> = self.open().map(|window| window.id).collect();
        ids.sort_unstable();
        let front = self.open().next().map(|window| window.id);
        let Some(front) = front else {
            return;
        };
        let next = if self.focus.is_none() {
            front
        } else {
            let index = ids.iter().position(|id| *id == front).unwrap_or_default();
            let count = ids.len() as isize;
            ids[(index as isize + step).rem_euclid(count) as usize]
        };
        self.raise(next);
        self.list_until = Some(elapsed + LIST_TIME);
    }

    /// Call it before the room uses the input. It gives the pointer to one window, or to the room.
    pub fn begin(&mut self, ui: &mut Ui, is_covered: bool) {
        let small = is_small(ui);
        ui.top = if small && !self.is_empty() {
            ui.title_height()
        } else {
            0
        };
        if is_covered {
            self.pointer = Pointer::Nothing;
            self.pressed = None;
            self.moves = None;
            return;
        }
        if ui.input.alt() {
            let back = ui.input.take_key(Key::KEY_LEFT);
            if back || ui.input.take_key(Key::KEY_RIGHT) {
                self.cycle(if back { -1 } else { 1 }, ui.clock.elapsed);
            }
        }
        if ui.microphone.request.is_some() && ui.input.pressed(Key::KEY_ESCAPE) {
            ui.input.take_key(Key::KEY_ESCAPE);
            ui.microphone.request = None;
        }

        let mouse = ui.input.mouse();
        let below = if self.signs.iter().any(|sign| sign.contains(mouse)) {
            Pointer::Signs
        } else {
            let mut shown = self.open().filter(|window| self.shows(window, small));
            let window = shown.find(|window| window.area.contains(mouse));
            // Past the edge of the office is no part of the room, also if the room goes on there.
            let is_inside = Rect::at(0, 0, ui.width, ui.height).contains(mouse);
            let rest = if is_inside {
                Pointer::Room
            } else {
                Pointer::Nothing
            };
            window.map_or(rest, |window| Pointer::Window(window.id))
        };
        if !ui.input.button_down() {
            self.pressed = None;
        }
        if ui.input.clicked() {
            self.pressed = Some(below);
            self.moves = None;
            match below {
                Pointer::Window(id) => {
                    self.raise(id);
                    self.grip(ui, id, small);
                }
                Pointer::Room => self.focus = None,
                Pointer::Signs | Pointer::Nothing => {}
            }
            if below != Pointer::Signs {
                ui.microphone.request = None;
            }
        }
        self.pointer = self.pressed.unwrap_or(below);
        self.follow_pointer(ui);
    }

    /// The press can start to move the window.
    fn grip(&mut self, ui: &Ui, id: WindowId, small: bool) {
        let mouse = ui.input.mouse();
        let Some(window) = self.find(id).filter(|_| !small) else {
            return;
        };
        let area = window.area;
        let grip = match &window.inside {
            Inside::Bubble(bubble) => bubble.grip(ui),
            // An image has the complete office.
            _ if area.width as i32 == ui.width => return,
            _ => ui.window_grip(area),
        };
        self.moves = grip.contains(mouse).then_some(Move {
            window: id,
            from: Point::new(mouse.x - area.x, mouse.y - area.y),
        });
    }

    fn follow_pointer(&mut self, ui: &Ui) {
        let Some(moves) = self.moves else {
            return;
        };
        if !ui.input.button_down() {
            self.moves = None;
            return;
        }
        let mouse = ui.input.mouse();
        let Some(window) = self.find_mut(moves.window) else {
            return;
        };
        let at = Point::new(mouse.x - moves.from.x, mouse.y - moves.from.y);
        // A click alone does not take a bubble away from its employee.
        if (at.x, at.y) != (window.area.x, window.area.y) {
            window.at = Some(at);
        }
    }

    /// A part of the title stays in the office.
    fn keep_inside(ui: &Ui, at: Point, width: f32) -> Point {
        let grip = (GRIP_COLUMNS * ui.cell) as f32;
        let bottom = (ui.height - ui.title_height()) as f32;
        Point::new(
            at.x.min(ui.width as f32 - grip).max(grip - width).trunc(),
            at.y.min(bottom).max(0.0).trunc(),
        )
    }

    /// The office has another size, and no window hangs over its edge.
    fn bring_inside(&mut self, ui: &Ui) {
        for window in &mut self.list {
            let (width, height) = match window.inside {
                Inside::Bubble(_) => (window.area.width as i32, window.area.height as i32),
                _ => window.size(ui),
            };
            if let Some(at) = &mut window.at {
                at.x = at.x.min((ui.width - MARGIN - width) as f32).max(0.0);
                at.y = at.y.min((ui.height - MARGIN - height) as f32).max(0.0);
            }
        }
    }

    /// The corner that covers the least of the other windows. The lower corners leave the wall free.
    fn first_place(&self, ui: &Ui, window: &Window, (width, height): (i32, i32)) -> Point {
        let (left, right) = (MARGIN, ui.width - MARGIN - width);
        let (top, bottom) = (
            ui.title_height() + MARGIN,
            (ui.height - MARGIN - height).max(0),
        );
        let is_chat = matches!(window.kind(), Some(Kind::Agent(_) | Kind::Desk(_)));
        let (near, far) = if is_chat {
            (left, right)
        } else {
            (right, left)
        };
        let corners = [(near, bottom), (far, bottom), (near, top), (far, top)];
        let others: Vec<Rect> = self.open().map(|other| other.area).collect();
        let cover = |(x, y): (i32, i32)| -> i64 {
            let area = Rect::at(x, y, width, height);
            let covered = others.iter().map(|other| covered(area, *other));
            covered.sum::<f32>() as i64
        };
        // The first one of equal corners.
        let (mut x, mut y) = corners
            .into_iter()
            .min_by_key(|corner| cover(*corner))
            .unwrap_or((near, bottom));
        let step = STAGGER * ui.border;
        let is_used = |x: i32, y: i32| {
            let near = |a: f32, b: i32| (a as i32 - b).abs() < step / 2;
            others
                .iter()
                .any(|other| near(other.x, x) && near(other.y, y))
        };
        for _ in 0..others.len() {
            if !is_used(x, y) {
                break;
            }
            x += if x > ui.width / 2 - width / 2 {
                -step
            } else {
                step
            };
            y += if y > top { -step } else { step };
        }
        Point::new(x as f32, y as f32)
    }

    /// The place of a window with a title.
    fn arrange(&self, ui: &Ui, window: &mut Window, is_full: bool, small: bool) -> Rect {
        if small {
            return Rect::at(0, ui.top, ui.width, ui.height - ui.top);
        }
        if is_full {
            return Rect::at(0, 0, ui.width, ui.height);
        }
        let size = window.size(ui);
        let at = match window.at {
            Some(at) => at,
            None => self.first_place(ui, window, size),
        };
        let at = Self::keep_inside(ui, at, size.0 as f32);
        window.at = Some(at);
        Rect::new(at.x, at.y, size.0 as f32, size.1 as f32)
    }

    /// Draw all windows from the back to the front, and then the signs of the recording.
    pub fn draw(&mut self, ui: &mut Ui, scene: &Scene, memory: &mut Memory) {
        let small = is_small(ui);
        if !small && self.office != (ui.width, ui.height) {
            self.office = (ui.width, ui.height);
            self.bring_inside(ui);
        }
        let ids: Vec<_> = self.list.iter().map(|window| window.id).collect();
        let mut after = Vec::new();
        for id in ids {
            let Some(index) = self.list.iter().position(|window| window.id == id) else {
                continue;
            };
            let mut window = self.list.remove(index);
            let is_shown = self.shows(&window, small);
            let records = ui.microphone.window() == Some(id);
            if window.is_closing && !records {
                continue;
            }
            if !is_shown && matches!(window.page().map(Prop::page), Some(Page::Printer)) {
                memory.printer.pause_sound();
            }
            // The box of a recording takes the text also out of sight.
            if is_shown || records {
                let next = self.draw_window(ui, scene, memory, &mut window, is_shown, small);
                if !matches!(next, Next::Stay) {
                    after.push((id, next));
                }
            }
            self.list.insert(index, window);
        }
        ui.window = None;
        ui.has_keys = true;
        for (id, next) in after {
            self.follow(ui, scene, memory, id, next);
        }
        for window in &mut self.list {
            window.is_new = false;
        }
        ui.accept = !scene.is_covered;
        self.draw_signs(ui, scene, memory, small);
        ui.accept = true;
    }

    /// Only the window with the pointer and the window with the keyboard get their input.
    fn draw_window(
        &self,
        ui: &mut Ui,
        scene: &Scene,
        memory: &mut Memory,
        window: &mut Window,
        is_shown: bool,
        small: bool,
    ) -> Next {
        let id = window.id;
        let accept = is_shown && !scene.is_covered && !window.is_new;
        let has_keys = accept && self.focus == Some(id);
        let has_pointer = accept && self.pointer == Pointer::Window(id);
        let pointer = (!has_pointer).then(|| ui.input.take_pointer());
        let keys = (!has_keys).then(|| ui.input.hide_keys());
        let pasted = ui.pasted.take_if(|_| !has_keys);
        let takes_images = ui.takes_images;
        let start = (ui.canvas.commands.len(), ui.controls.len());
        ui.window = Some(id);
        ui.has_keys = has_keys;
        ui.accept = accept;

        let next = self.draw_inside(ui, scene, memory, window, small);

        if !is_shown {
            ui.canvas.commands.truncate(start.0);
            ui.controls.truncate(start.1);
            ui.card = Tooltip::default();
        }
        if !has_keys {
            ui.takes_images = takes_images;
        }
        if pasted.is_some() {
            ui.pasted = pasted;
        }
        if let Some(keys) = keys {
            ui.input.show_keys(keys);
        }
        if let Some(pointer) = pointer {
            ui.input.give_pointer(pointer);
        }
        next
    }

    fn draw_inside(
        &self,
        ui: &mut Ui,
        scene: &Scene,
        memory: &mut Memory,
        window: &mut Window,
        small: bool,
    ) -> Next {
        let accept = ui.accept;
        if let Inside::Bubble(bubble) = &mut window.inside {
            let place = bubble::Place {
                floor: scene.floor,
                settings: scene.settings,
                sim: scene.sim,
                view: scene.room,
            };
            let agent = scene.view.agent(bubble.agent());
            let moved = window.at.filter(|_| !small);
            let moved = moved.map(|at| Self::keep_inside(ui, at, window.area.width));
            let stays = bubble.update(ui, &place, agent, moved);
            window.area = bubble.area;
            let follows = ui.follows.take();
            return match follows {
                Some(reference) => Next::Follow(Seat::chat(bubble.agent()), reference.into()),
                None if stays => Next::Stay,
                None => Next::Close,
            };
        }
        let is_full = window.is_full(scene, memory);
        window.area = self.arrange(ui, window, is_full, small);
        let title = window.title(scene.view, memory);
        let (case, closes) = if small {
            (ui.small_window_case(window.area), false)
        } else {
            let recording = ui.microphone.window() == Some(window.id);
            let recording =
                (recording && scene.settings.dictation().recording).then(|| Recording {
                    title: &title,
                    seconds: ui.microphone.duration(ui.clock.elapsed),
                });
            let is_front = self.focus == Some(window.id);
            ui.window_case(&title, window.area, is_front, recording)
        };
        let place = scene.place();
        let recording = self.recording_page(ui);
        let next = match &mut window.inside {
            Inside::Bubble(_) => Next::Stay,
            Inside::Settings(settings) => {
                let context = settings::Context {
                    settings: scene.settings,
                    themes: scene.themes,
                    browser_issue: scene.view.browser_issue.as_deref(),
                };
                match settings.update(ui, case.screen, &context) {
                    true => Next::Stay,
                    false => Next::Close,
                }
            }
            Inside::Pages {
                computer: Some(computer),
                prop,
            } => {
                let back = prop.as_ref().map(|prop| prop.name(memory, scene.view));
                let mut nobody = Work::default();
                let work = match computer.agent() {
                    Some(agent) => memory.works.entry(agent).or_default(),
                    None => &mut nobody,
                };
                let next = computer.update(ui, case.screen, &place, back.as_deref(), work);
                match next {
                    computer::Next::Stay => Next::Stay,
                    next => Next::Computer(next),
                }
            }
            Inside::Pages {
                prop: Some(prop), ..
            } => match prop.update(
                ui,
                case.screen,
                &place,
                scene.sim,
                memory,
                recording.as_ref(),
            ) {
                prop::Next::Stay => Next::Stay,
                prop::Next::Close => Next::Close,
                next => Next::Prop(next),
            },
            Inside::Pages { .. } => Next::Close,
        };
        ui.accept = accept;
        if closes { Next::Close } else { next }
    }

    /// Do what a window asked for.
    fn follow(
        &mut self,
        ui: &mut Ui,
        scene: &Scene,
        memory: &mut Memory,
        id: WindowId,
        next: Next,
    ) {
        let place = scene.place();
        match next {
            Next::Stay => {}
            Next::Close => {
                // A window that waits for its last text has nothing to wait for any more.
                if self.find(id).is_some_and(|window| window.is_closing) {
                    self.remove(id);
                } else {
                    self.close(ui, scene.settings, id);
                }
            }
            Next::Prop(prop::Next::Stay | prop::Next::Close) => {}
            Next::Prop(prop::Next::Recording) => {
                if let Some(records) = ui.microphone.window() {
                    self.ask_first(ui, scene.settings, records);
                }
            }
            Next::Prop(prop::Next::Go(go)) => {
                let is_new = ui.microphone.window() == Some(id);
                if !self.go_elsewhere(ui, &place, memory, id, go) {
                    let window = self.find_mut(id).filter(|_| !is_new);
                    if let Some(Inside::Pages {
                        prop: Some(prop), ..
                    }) = window.map(|window| &mut window.inside)
                    {
                        prop.go(&place, memory, go);
                    } else {
                        let prop = Prop::at(&place, memory, go);
                        self.add(Inside::Pages {
                            computer: None,
                            prop: Some(Box::new(prop)),
                        });
                    }
                }
            }
            Next::Prop(prop::Next::Computer(seat)) => {
                self.sit(ui, &place, memory, id, seat);
            }
            Next::Prop(prop::Next::OnlyComputer(seat)) => {
                if let Some(Inside::Pages { prop, .. }) =
                    self.find_mut(id).map(|window| &mut window.inside)
                {
                    *prop = None;
                }
                self.sit(ui, &place, memory, id, seat);
            }
            Next::Computer(computer::Next::Stay) => {}
            Next::Computer(computer::Next::Back) => {
                if let Some(Inside::Pages { computer, prop }) =
                    self.find_mut(id).map(|window| &mut window.inside)
                {
                    if prop.is_none() {
                        return self.follow(ui, scene, memory, id, Next::Close);
                    }
                    *computer = None;
                }
            }
            Next::Computer(computer::Next::Go(seat, go)) => {
                let recording = self.recording_page(ui);
                let is_new = ui.microphone.window() == Some(id);
                if !self.go_elsewhere(ui, &place, memory, id, go) {
                    let window = self.find_mut(id).filter(|_| !is_new);
                    if let Some(Inside::Pages { computer, prop }) =
                        window.map(|window| &mut window.inside)
                    {
                        *computer = None;
                        // Two windows share the place in a page, so the page of a recording must not change.
                        let is_free = |prop: &Prop| Some(prop.page().kind()) != recording;
                        let behind = prop.take().map(|prop| *prop).filter(is_free);
                        let next = Prop::from_computer(behind, &place, memory, seat, go);
                        *prop = Some(Box::new(next));
                    } else {
                        self.add_link(&place, memory, seat, go);
                    }
                }
            }
            Next::Follow(seat, go) => {
                if !self.go_elsewhere(ui, &place, memory, id, go) {
                    self.add_link(&place, memory, seat, go);
                }
            }
        }
        self.settle(id);
    }

    /// The link of a chat that stays open gets its own window.
    fn add_link(&mut self, place: &Place, memory: &mut Memory, seat: Seat, go: Go) {
        let prop = Prop::from_computer(None, place, memory, seat, go);
        self.add(Inside::Pages {
            computer: None,
            prop: Some(Box::new(prop)),
        });
    }

    /// The page of the window that records.
    fn recording_page(&self, ui: &Ui) -> Option<PageKind> {
        let window = self.find(ui.microphone.window()?)?;
        window.page().map(|prop| prop.page().kind())
    }

    /// A link must not end the recording of a window. Show the window and what records. The user decides.
    fn ask_first(&mut self, ui: &mut Ui, settings: &dyn SettingsApi, id: WindowId) {
        self.raise(id);
        if settings.dictation().recording {
            ui.microphone.request = Some(Request {
                window: Some(id),
                near: None,
            });
        }
    }

    /// The page of a link can be open in another window. Returns true if that window has the link now, or if
    /// it records and must stay.
    fn go_elsewhere(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        memory: &mut Memory,
        id: WindowId,
        go: Go,
    ) -> bool {
        let Some(kind) = go.page() else {
            return false;
        };
        let Some(other) = self.of_kind(&Kind::Page(kind)) else {
            return false;
        };
        let page = self.find(other).and_then(Window::page);
        let changes = page.is_some_and(|prop| !prop.is_there(memory, go));
        if changes && ui.microphone.window() == Some(other) {
            self.ask_first(ui, place.settings, other);
            return true;
        }
        if other == id {
            return false;
        }
        self.raise(other);
        if let Some(Inside::Pages {
            prop: Some(prop), ..
        }) = self.find_mut(other).map(|window| &mut window.inside)
        {
            prop.go(place, memory, go);
        }
        true
    }

    /// Open the computer of a seat in front of the page of a window, or in the window that shows its agent.
    fn sit(&mut self, ui: &mut Ui, place: &Place, memory: &mut Memory, id: WindowId, seat: Seat) {
        let agent = seat.agent();
        let Some(view) = place.view.agent(agent) else {
            return;
        };
        let (desk, elapsed) = (view.summary.desk, ui.clock.elapsed);
        let other = self.of_kind(&Kind::Agent(agent));
        if let (Some(other), Seat::Work { todo, .. }) = (other, seat)
            && ui.microphone.window() == Some(other)
        {
            let computer = self.find(other).and_then(Window::computer);
            let shows_work = computer.is_some_and(Computer::shows_work);
            let shown = memory.works.get(&agent).and_then(Work::todo);
            if !shows_work || shown != Some(todo) {
                return self.ask_first(ui, place.settings, other);
            }
        }
        let records = ui.microphone.window() == Some(id);
        if other.is_some() || records {
            if let Seat::Chat { .. } = seat {
                // A bubble shows the same conversation.
                match other {
                    Some(other) => self.raise(other),
                    None => self.show_computer(place, desk, elapsed),
                }
            } else {
                self.show_computer(place, desk, elapsed);
            }
        } else if let Some(Inside::Pages { computer, .. }) =
            self.find_mut(id).map(|window| &mut window.inside)
        {
            *computer = Some(Box::new(Computer::open(place, desk, elapsed)));
        }
        let window = self.of_kind(&Kind::Agent(agent));
        if let Some(Inside::Pages {
            computer: Some(computer),
            ..
        }) = window
            .and_then(|window| self.find_mut(window))
            .map(|window| &mut window.inside)
        {
            let work = memory.works.entry(agent).or_default();
            computer.show(work, seat);
        }
    }

    /// A window that has nothing to show, or shows the same as another one, goes away.
    fn settle(&mut self, id: WindowId) {
        let Some(window) = self.find(id) else {
            return;
        };
        let kind = window.kind();
        let mut others = self.list.iter().filter(|other| other.id != id);
        let same = others.find(|other| kind.is_some() && other.kind() == kind);
        let same = same.map(|other| other.id);
        if kind.is_none() || same.is_some() {
            let had_focus = self.focus == Some(id);
            self.remove(id);
            if let Some(same) = same.filter(|_| had_focus) {
                self.raise(same);
            }
        }
    }

    fn draw_signs(&mut self, ui: &mut Ui, scene: &Scene, memory: &Memory, small: bool) {
        self.signs.clear();
        let mut open: Vec<_> = self.open().collect();
        open.sort_unstable_by_key(|window| window.id);
        let ids: Vec<_> = open.iter().map(|window| window.id).collect();
        let titles: Vec<_> = open
            .iter()
            .map(|window| window.title(scene.view, memory))
            .collect();
        let is_recording = scene.settings.dictation().recording;
        let records = ui.microphone.window().filter(|_| is_recording);
        let tabs: Vec<_> = ids
            .iter()
            .zip(&titles)
            .map(|(id, title)| Tab {
                title,
                is_open: self.focus == Some(*id),
                records: records == Some(*id),
            })
            .collect();
        let source = records.and_then(|id| self.find(id));
        let source = source.map(|window| window.title(scene.view, memory));
        let recording = source.as_ref().map(|title| Recording {
            title,
            seconds: ui.microphone.duration(ui.clock.elapsed),
        });

        let (hidden, bar) = (self.pointer != Pointer::Signs, ui.title_height());
        let pointer = hidden.then(|| ui.input.take_pointer());
        let close = ui.button_width(crate::ui::frame::CLOSE) + 2 * ui.border;
        let sign = recording.as_ref().map(|recording| {
            let width = ui.recording_sign_width(recording);
            let x = if small && !tabs.is_empty() {
                ui.width - close - width
            } else {
                (ui.width - width) / 2
            };
            Rect::at(x, 0, width, bar)
        });
        let mut signs = Vec::new();
        let mut tab = None;
        if small && !tabs.is_empty() {
            let end = sign.map_or(0.0, |sign| sign.width + ui.border as f32);
            tab = ui.window_tabs(&tabs, end);
            signs.push(Rect::at(0, 0, ui.width, bar));
        }
        let mut click = None;
        if let (Some(recording), Some(area)) = (&recording, sign) {
            click = ui.recording_sign(recording, area);
            signs.push(area);
        }
        if self
            .list_until
            .is_some_and(|until| ui.clock.elapsed < until)
        {
            ui.window_list(&tabs);
        }
        if let Some(recording) = &recording {
            self.ask(ui, scene.is_covered);
            if let Some(request) = ui.microphone.request {
                let area = ui.recording_box(recording, request.near);
                click = click.or(ui.recording_question(recording.title, area));
                signs.push(area);
            }
        }
        if let Some(pointer) = pointer {
            ui.input.give_pointer(pointer);
        }
        self.signs = signs;
        match tab {
            None => {}
            Some(TabClick::Room) => self.focus = None,
            Some(TabClick::Window(index)) => self.raise(ids[index]),
            Some(TabClick::Close) => {
                if let Some(id) = self.focus {
                    self.close(ui, scene.settings, id);
                }
            }
        }
        match click {
            None => {}
            Some(RecordingClick::Stop) => ui.microphone.stop(scene.settings),
            Some(RecordingClick::Show) => {
                ui.microphone.request = None;
                if let Some(id) = records {
                    self.raise(id);
                }
            }
        }
    }

    /// Ctrl+R in a window without a box for the microphone, or in the room.
    fn ask(&self, ui: &mut Ui, is_covered: bool) {
        let microphone = &mut ui.microphone;
        if microphone
            .request
            .is_some_and(|own| own.window != self.focus)
        {
            microphone.request = None;
        }
        let wants = !is_covered && ui.input.control() && ui.input.pressed(Key::KEY_R);
        if wants && microphone.request.is_none() && microphone.is_elsewhere(self.focus) {
            microphone.request = Some(Request {
                window: self.focus,
                near: None,
            });
        }
    }
}

impl Window {
    fn become_computer(&mut self, place: &Place, desk: Desk, elapsed: f64) {
        if !self.is_bubble() {
            return;
        }
        let computer = Computer::open(place, desk, elapsed);
        let pages = Inside::Pages {
            computer: Some(Box::new(computer)),
            prop: None,
        };
        let old = std::mem::replace(&mut self.inside, pages);
        // The computer has its own first place.
        self.at = None;
        self.is_new = true;
        if let (
            Inside::Bubble(bubble),
            Inside::Pages {
                computer: Some(computer),
                ..
            },
        ) = (old, &mut self.inside)
        {
            computer.take_chat(bubble.chat);
        }
    }
}
