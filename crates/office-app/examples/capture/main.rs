//! Draw the scenes with fixture data and compare them with the reference pictures. See `tools/capture.sh`.
//!
//! The reference pictures show version 1. Each scene is drawn two times: with the furniture of version 1,
//! which must give the same pixels, and with the room of version 2.

mod back;
mod coffee;
#[path = "../../tests/common/mod.rs"]
mod common;
mod compact;
mod compare;
mod computer;
mod depth;
mod dialogs;
mod directory;
mod feedback;
mod floors;
mod machines;
mod mails;
mod phases;
mod plan;
mod printer;
mod rack;
mod refs;
mod scenes;
mod settings;
mod station;
mod tickets;
mod whiteboard;
mod windows;
mod work;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::tz::TimeZone;
use office_app::app::App;
use office_app::input::{Event, Key, Modifiers, Poll};
use office_app::render::Renderer;
use office_app::sound::Heard;
use office_app::ui::canvas::Point;
use office_app::ui::clock::{Clock, Phases};
use office_app::ui::controls::Control;
use office_app::ui::{Screen, text_size};
use office_app::window::{Shown, shoot};
use office_core::agent::Desk;
use office_core::api::FloorApi;
use office_core::ids::FloorId;
use office_core::machine::{Bay, Facing, MachineView};
use office_core::resources::Resources;
use office_core::theme::Themes;
use office_sim::elevator::Elevator;
use office_sim::map::{PropKind, RoomMap, TILE, Tile, View, Zone, spot_tile};
use office_sim::sim::{Errand, Leaver, LeaverStage, Place, Toast, Visit, Worker};
use raylib::prelude::{
    Color, Image, PixelFormat, RaylibDraw, RaylibHandle, RaylibScissorModeExt, RaylibThread,
    Rectangle,
};

use crate::back::BACK_SCENES;
use crate::coffee::COFFEE_SCENES;
use crate::common::{agent, agent_id};
use crate::compact::COMPACT_SCENES;
use crate::compare::{Comparison, Reference};
use crate::computer::{COMPUTER_SCENES, FORM_SCENES, LARGE};
use crate::depth::DEPTH_SCENES;
use crate::dialogs::DIALOG_SCENES;
use crate::directory::{DIRECTORY_SCENES, FIRST_START};
use crate::feedback::FEEDBACK_SCENES;
use crate::floors::FLOOR_SCENES;
use crate::machines::MACHINE_SCENES;
use crate::mails::{MAIL_ROOMS, MAIL_SCENES};
use crate::plan::{first_plan, second_row};
use crate::printer::PRINTER_SCENES;
use crate::rack::RACK_SCENES;
use crate::refs::REFERENCE_SCENES;
use crate::scenes::{NEW_SCENES, Pose, SCENES, Scene, Stage, Stand, Step};
use crate::settings::{SETTINGS_ERRORS, SETTINGS_SCENES};
use crate::station::STATION_SCENES;
use crate::tickets::{TICKET_ROOMS, TICKET_SCENES};
use crate::whiteboard::{TAG_SCENES, WHITEBOARD_SCENES};
use crate::windows::WINDOW_SCENES;
use crate::work::WORK_SCENES;

const FIT: &str = "--fit";
const BACKGROUND: Color = Color::new(0x18, 0x18, 0x18, 0xff);
/// A pointer outside the window.
const NO_POINTER: Point = Point { x: -1.0, y: -1.0 };
/// The message bar of the host app of version 1 below the room.
const HOST_BAR: i32 = 28;
/// Long enough for errands, popups and desk visits, so that the last frame does not end them.
const LONG: f32 = 60.0;
/// The seconds of a frame between two inputs. All fades end in it.
const SETTLE: f32 = 1.0;
/// A frame of an animation that a scene stops in the middle.
const SHORT_FRAME: f32 = 0.05;
/// More pages than each conversation of the scenes has.
const MAX_PAGES: usize = 20;
const MAX_ROWS: usize = 100;
const PICTURE_PAUSE: Duration = Duration::from_millis(5);
/// The search for the time of a reference picture.
const FIT_SECONDS: f64 = 16.0;
const FIT_STEP: f64 = 0.05;
/// All animations repeat in this time.
const PHASE_STEPS: u32 = 120;

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    First,
    Second,
}

impl Layout {
    const fn folder(self) -> &'static str {
        match self {
            Self::First => "v1",
            Self::Second => "v2",
        }
    }

    /// The room of version 1, or the one of a floor.
    fn map(self, room: FloorId, machines: &[MachineView]) -> RoomMap {
        match self {
            Self::First => RoomMap::new(first_plan(), machines),
            Self::Second => RoomMap::office(room, machines),
        }
    }
}

/// The window and the pictures, for all scenes.
struct Studio {
    // The textures must go away before the window.
    renderer: Renderer,
    themes: Themes,
    window: RaylibHandle,
    thread: RaylibThread,
}

/// A scene that is ready for its last frame.
struct Shot<'a> {
    scene: &'a Scene,
    stage: Stage,
    app: App,
    layout: Layout,
    /// The time of the last frame.
    elapsed: f64,
    /// The time that passed before the last frame.
    time: f64,
    phases: Phases,
}

fn standing_tile(stand: &Stand) -> (Tile, f32) {
    let Stand(_, _, x, y, facing) = *stand;
    // The tile is the end of the current step.
    let up = |value: i32| value.div_euclid(TILE) + i32::from(value.rem_euclid(TILE) != 0);
    let tile = match facing {
        Facing::Right => Tile::new(up(x), y / TILE),
        Facing::Left => Tile::new(x / TILE, y / TILE),
        Facing::Down => Tile::new(x / TILE, up(y)),
        Facing::Up => Tile::new(x / TILE, y / TILE),
    };
    let left = (tile.x * TILE - x).abs() + (tile.y * TILE - y).abs();
    (tile, left as f32)
}

impl<'a> Shot<'a> {
    fn new(studio: &Studio, scene: &'a Scene, layout: Layout) -> Self {
        let mut stage = Stage::new(scene.name);
        let themes = studio.themes.all();
        if let Some(theme) = themes.iter().find(|theme| scene.name.contains(&theme.id)) {
            stage.settings.set_theme(&theme.id);
        }
        stage.settings.set_sounds(false);
        (scene.build)(&mut stage);
        let mut app = App::new(
            stage.office.clone(),
            stage.settings.clone(),
            studio.themes.clone(),
            stage.start_folder.clone(),
        );
        if !stage.is_start {
            app.open(&stage.floor.view().path);
        }
        if let Some(path) = &stage.opens {
            app.open(path);
        }
        let (elapsed, phases) = phases::find(scene.name).unwrap_or((scene.elapsed, scene.phases));
        Self {
            elapsed,
            time: 0.0,
            scene,
            stage,
            app,
            layout,
            phases,
        }
    }

    fn worker(&self, layout: Layout, map: &RoomMap, stand: &Stand) -> Worker {
        let Stand(id, pose, _, _, facing) = *stand;
        let view = self.stage.floor.view();
        let fired = self.stage.fired.iter().find(|fired| fired.0 == id);
        let info = match (view.agent(agent_id(id)), fired) {
            (Some(agent), _) => agent.summary.clone(),
            (None, Some((id, name, desk))) => agent(*id, name, *desk).summary,
            (None, None) => panic!("{}: agent {id} is missing", self.scene.name),
        };
        let desk = usize::from(info.desk.get() - 1);
        let at_spot = |zone, index: usize, place| {
            let spot = map.spots(zone)[index];
            let mut worker = Worker::standing(info.clone(), spot_tile(spot), spot.facing, place);
            worker.arrived = true;
            worker
        };
        // An employee brings the newest mail.
        let letter = || {
            let mut errand = Errand::new(Place::Machine(Bay::MAIL), Visit::Tool, LONG);
            errand.letters = view
                .mails
                .newest()
                .map(|view| view.mail.id)
                .into_iter()
                .collect();
            errand
        };
        let seat = spot_tile(map.spots(Zone::Desks)[desk]);

        let mut worker = match pose {
            Pose::Walk | Pose::Carry | Pose::Leaves | Pose::Brings | Pose::HandsIn(_) => {
                let (mut tile, left) = standing_tile(stand);
                if layout == Layout::Second {
                    tile.y = second_row(tile.y);
                }
                let mut worker = Worker::standing(info, tile, facing, Place::Lounge);
                worker.offset = left;
                worker.carrying_box = pose == Pose::Carry;
                if pose == Pose::Brings {
                    worker.errands = vec![letter()];
                }
                if let Pose::HandsIn(lead) = pose {
                    let mut errand = Errand::new(Place::Agent, Visit::HandIn, LONG);
                    errand.target = Some(agent_id(lead));
                    errand.folder = true;
                    worker.errands = vec![errand];
                }
                worker
            }
            Pose::Unpack | Pose::Packs => {
                let beside = seat.step(Facing::Right);
                let mut worker = Worker::standing(info, beside, Facing::Up, Place::Desk);
                worker.carrying_box = pose == Pose::Unpack;
                worker.unpack_left = if pose == Pose::Unpack { LONG } else { 0.0 };
                worker
            }
            Pose::Seat | Pose::Rest => {
                let mut worker = at_spot(Zone::Desks, desk, Place::Desk);
                worker.desk_left = if pose == Pose::Seat { LONG } else { SETTLE };
                worker
            }
            Pose::Lounge => at_spot(Zone::Lounge, desk, Place::Lounge),
            Pose::Rack(spot) => {
                let mut worker = at_spot(Zone::ServerRack, spot, Place::ServerRack);
                // A turn ends a check of the rack, but not a tool call.
                let visit = if worker.info.turn.is_busy() {
                    Visit::Tool
                } else {
                    Visit::Check
                };
                worker.errands = vec![Errand::new(Place::ServerRack, visit, LONG)];
                worker.errands[0].spot = Some(spot);
                worker
            }
            Pose::Board(index) => {
                let mut worker = at_spot(Zone::Whiteboard, index, Place::Whiteboard);
                worker.errands = vec![Errand::new(Place::Whiteboard, Visit::Tool, LONG)];
                worker.errands[0].spot = Some(index);
                worker
            }
            Pose::Sofa => {
                let mut worker = at_spot(Zone::Sofa, desk, Place::Sofa);
                worker.seat_rise = map.seats()[desk].rise;
                worker
            }
            Pose::Bay(number, spot) => {
                let bay = Bay::try_from(number).expect("the bay exists");
                let mut worker = at_spot(Zone::Bay(bay), spot, Place::Machine(bay));
                worker.errands = vec![Errand::new(Place::Machine(bay), Visit::Tool, LONG)];
                worker.errands[0].spot = Some(spot);
                worker
            }
            Pose::Drops => {
                let place = Place::Machine(Bay::MAIL);
                let mut worker = at_spot(Zone::Bay(Bay::MAIL), 0, place);
                worker.errands = vec![letter()];
                worker.errands[0].spot = Some(0);
                worker
            }
            Pose::Table(index) => {
                let mut worker = at_spot(Zone::CoffeeTable, index, Place::CoffeeTable);
                worker.errands = vec![Errand::new(Place::CoffeeTable, Visit::Break, LONG)];
                worker.errands[0].spot = Some(index);
                worker
            }
            Pose::Visits(other) => {
                let (mut tile, _) = standing_tile(stand);
                if layout == Layout::Second {
                    tile.y = second_row(tile.y);
                }
                let mut worker = Worker::standing(info, tile, facing, Place::Agent);
                worker.arrived = true;
                worker.errands = vec![Errand::new(Place::Agent, Visit::Tool, LONG)];
                worker.errands[0].target = Some(agent_id(other));
                worker
            }
        };
        let left = self.stage.toast_seconds.iter().find(|left| left.0 == id);
        if let Some((_, text)) = self.stage.toasts.iter().find(|toast| toast.0 == id) {
            worker.toast = Toast {
                text: text.clone(),
                left: left.map_or(LONG, |left| left.1),
                held: false,
            };
        }
        worker
    }

    /// Put all employees at their places. The frames before can move them.
    fn place(&mut self, stands: &[Stand]) {
        let map = self.map(self.layout);
        let mut all: Vec<(Worker, Pose)> = stands
            .iter()
            .map(|stand| (self.worker(self.layout, &map, stand), stand.1))
            .collect();
        // An away agent has only its sign. The simulation still keeps it.
        for agent in &self.stage.floor.view().agents {
            let id = agent.summary.id;
            if !all.iter().any(|(worker, _)| worker.info.id == id) {
                assert!(agent.summary.away.is_some(), "{}: {id}", self.scene.name);
                let stand = Stand(id.get(), Pose::Seat, 0, 0, Facing::Up);
                all.push((self.worker(self.layout, &map, &stand), Pose::Seat));
            }
        }
        let sim = self.app.sim_mut().expect("the floor is open");
        sim.set_map(map);
        sim.elevator = Elevator::default();
        let (workers, leavers) = sim.scene_mut();
        *workers = Default::default();
        leavers.clear();
        for (worker, pose) in all {
            let stage = match pose {
                Pose::Packs => LeaverStage::Packs,
                Pose::Leaves => LeaverStage::ToElevator,
                _ => {
                    let index = usize::from(Desk::get(worker.info.desk) - 1);
                    workers[index] = Some(worker);
                    continue;
                }
            };
            leavers.push(Leaver {
                worker,
                stage,
                pack_left: LONG,
                age: 0.0,
            });
        }
    }

    fn map(&self, layout: Layout) -> RoomMap {
        layout.map(self.stage.room, &self.stage.floor.view().machines.machines)
    }

    fn stands(&self) -> &'static [Stand] {
        self.stage.stands.unwrap_or(self.scene.stands)
    }

    /// The same point of the same thing in this layout.
    fn point(&self, (x, y): (f32, f32)) -> Point {
        if self.stage.is_window {
            return Point::new(x, y);
        }
        self.room_point((x, y))
    }

    fn room_point(&self, (x, y): (f32, f32)) -> Point {
        if self.layout == Layout::First {
            return Point::new(x, y);
        }
        let (old, new) = (self.map(Layout::First), self.map(Layout::Second));
        for stand in self.stands() {
            let area = self.worker(Layout::First, &old, stand).area();
            let inside = x as i32 >= area.x
                && y as i32 >= area.y
                && (x as i32) < area.x + area.width
                && (y as i32) < area.bottom();
            if inside {
                let moved = self.worker(Layout::Second, &new, stand).area();
                return Point::new(x + (moved.x - area.x) as f32, y + (moved.y - area.y) as f32);
            }
        }
        let Some(prop) = old.prop_at(x, y) else {
            return Point::new(x, y);
        };
        let moved = new.props().iter().find(|other| other.kind == prop.kind);
        let moved = moved.expect("version 2 has all furniture of version 1");
        Point::new(
            x + (moved.sprite.x - prop.sprite.x) as f32,
            y + (moved.sprite.y - prop.sprite.y) as f32,
        )
    }

    fn frame(&mut self, studio: &mut Studio, elapsed: f64, delta: f32) {
        // Only the last frame has no length.
        let before = self.stage.before.filter(|_| delta > 0.0);
        if self.app.active().is_some() {
            self.place(before.unwrap_or(self.stands()));
        }
        let (width, height) = self.stage.size;
        let scale = View::fit(width, height).scale;
        let font = studio
            .renderer
            .use_font(&mut studio.window, &studio.thread, text_size(scale));
        let screen = Screen {
            width,
            height,
            scale,
            cell: font.expect("the font loads"),
        };
        let clock = Clock {
            elapsed,
            delta,
            now: self.stage.now(),
            zone: TimeZone::UTC,
            phases: if delta > 0.0 {
                Phases::default()
            } else {
                self.phases
            },
        };
        self.app.ui.input.begin_frame();
        let canvas = self.app.ui.canvas.clone();
        self.app.frame(&screen, clock);
        if self.app.ui.wants_shot {
            let Studio {
                window,
                thread,
                renderer,
                ..
            } = studio;
            renderer.prepare(window, thread, &canvas);
            let shown = Shown {
                canvas,
                width,
                height,
            };
            let shot = shoot(window, thread, renderer, &shown).recv();
            self.app.ui.shot = Some(shot.expect("the thread gives a picture"));
        }
    }

    /// Run the frames before the last one.
    fn prepare(&mut self, studio: &mut Studio) {
        // The first frame opens the floor, so it has no employees to place.
        self.app.ui.input.begin_frame();
        let screen = Screen {
            width: self.stage.size.0,
            height: self.stage.size.1,
            scale: 1,
            cell: 1,
        };
        self.app.frame(&screen, Clock::default());
        let mouse = self.stage.pointer.map_or(NO_POINTER, |at| self.point(at));
        self.app.ui.input.add(Poll {
            mouse,
            ..Poll::default()
        });
        let mut settle = SETTLE;
        self.frame(studio, self.time, settle);
        let mut button_down = false;
        for step in std::mem::take(&mut self.stage.steps) {
            let modifiers = Modifiers::default();
            match step {
                Step::Click(x, y) | Step::Open(x, y) => {
                    let at = match step {
                        Step::Open(..) => self.room_point((x, y)),
                        _ => self.point((x, y)),
                    };
                    self.app.ui.input.add(Poll {
                        mouse: at,
                        ..Poll::default()
                    });
                    self.app.ui.input.push(Event::Click { at, modifiers });
                }
                Step::Use(is_it, seconds) => {
                    let at = self.thing(is_it);
                    self.app.ui.input.add(Poll {
                        mouse: at,
                        ..Poll::default()
                    });
                    self.app.ui.input.push(Event::Click { at, modifiers });
                    settle = 0.0;
                    self.frame(studio, self.time, settle);
                    while self.app.ui.input.has_news() {
                        self.frame(studio, self.time, settle);
                    }
                    // The room limits the time of one frame.
                    for _ in 0..(seconds / SHORT_FRAME).round() as u32 {
                        self.frame(studio, self.time, SHORT_FRAME);
                    }
                }
                Step::Text(text) => {
                    for c in text.chars() {
                        self.app.ui.input.push(Event::Text(c));
                    }
                }
                Step::Hold(x, y) => {
                    self.frame(studio, self.time, settle);
                    self.load(studio, self.time);
                    button_down = true;
                    self.app.ui.input.add(Poll {
                        mouse: Point::new(x, y),
                        button_down,
                        click: true,
                        ..Poll::default()
                    });
                }
                Step::Release => {
                    button_down = false;
                    self.app.ui.input.add(Poll {
                        mouse: self.app.ui.input.pointer(),
                        ..Poll::default()
                    });
                }
                Step::Press(name) => {
                    // The last step can open a window, which comes with the next frame.
                    self.frame(studio, self.time, settle);
                    self.load(studio, self.time);
                    self.press(name, None);
                }
                Step::Choose(name, item) => {
                    self.frame(studio, self.time, settle);
                    self.press(name, Some(item));
                }
                Step::Hover(name, item) => {
                    self.frame(studio, self.time, settle);
                    let mouse = self.control(name, Some(item));
                    self.app.ui.input.add(Poll {
                        mouse,
                        ..Poll::default()
                    });
                }
                Step::Show(page) => self.app.show(page()),
                Step::Wait(seconds) => self.time += seconds,
                Step::Reveal(name) => self.reveal(studio, name),
                Step::Scroll(over, name, item) => self.scroll(studio, over, name, item),
                Step::Wheel(wheel) => self.app.ui.input.add(Poll {
                    mouse: self.app.ui.input.pointer(),
                    wheel,
                    ..Poll::default()
                }),
                Step::NewLine => self.app.ui.input.push(Event::Key {
                    key: Key::KEY_ENTER,
                    modifiers: Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    },
                }),
                Step::Change(change) => change(&self.stage),
                Step::Resize(width, height) => self.stage.size = (width, height),
                Step::Type(c) => self.app.ui.input.push(Event::Text(c)),
                Step::Point(x, y) => self.app.ui.input.add(Poll {
                    mouse: self.point((x, y)),
                    button_down,
                    ..Poll::default()
                }),
                Step::Chord(key, modifiers) => {
                    self.app.ui.input.push(Event::Key { key, modifiers });
                }
                Step::Key(key) => self.app.ui.input.push(Event::Key { key, modifiers }),
                Step::Folder => {
                    let files = self.stage.files.as_ref().expect("the scene has files");
                    for c in files.path().to_string_lossy().chars() {
                        self.app.ui.input.push(Event::Text(c));
                    }
                }
                Step::Drop(names) => {
                    let files = self.stage.files.as_ref().expect("the scene has files");
                    self.app.ui.input.add(Poll {
                        mouse: self.app.ui.input.pointer(),
                        files: names.iter().map(|name| files.path().join(name)).collect(),
                        ..Poll::default()
                    });
                }
                Step::Play(seconds) => {
                    let track = self.app.ui.listens.as_ref().expect("a file plays");
                    self.app.ui.heard = Some(Heard {
                        number: track.start.number,
                        at: Some(seconds),
                    });
                }
                Step::Hear(text) => self.stage.settings.say(text),
            }
            self.frame(studio, self.time, settle);
            while self.app.ui.input.has_news() {
                self.frame(studio, self.time, settle);
            }
        }
        self.frame(studio, self.time, settle);
    }

    /// The middle of a thing of the room.
    fn thing(&self, is_it: fn(&PropKind) -> bool) -> Point {
        let map = self.map(self.layout);
        let mut props = map.props().iter();
        let found = props.find(|prop| is_it(&prop.kind));
        let area = found.expect("the room has this thing").sprite;
        Point::new(
            (area.x + area.width / 2) as f32,
            (area.y + area.height / 2) as f32,
        )
    }

    /// Another thread reads the files of a window.
    fn load(&mut self, studio: &mut Studio, elapsed: f64) {
        while self.app.is_loading() {
            std::thread::sleep(PICTURE_PAUSE);
            self.frame(studio, elapsed, 0.0);
        }
    }

    fn control(&self, name: &str, item: Option<&str>) -> Point {
        let controls = &self.app.ui.controls;
        let is_it = |control: &&Control| {
            control.name == name && item.is_none_or(|item| control.item == item)
        };
        let Some(control) = controls.iter().find(is_it) else {
            let names: Vec<_> = controls.iter().map(|c| (&c.name, &c.item)).collect();
            panic!("{}: no {name} {item:?} in {names:?}", self.scene.name);
        };
        control.area.center()
    }

    fn press(&mut self, name: &str, item: Option<&str>) {
        let at = self.control(name, item);
        self.app.ui.input.add(Poll {
            mouse: at,
            ..Poll::default()
        });
        let modifiers = Modifiers::default();
        self.app.ui.input.push(Event::Click { at, modifiers });
    }

    fn scroll(&mut self, studio: &mut Studio, over: &str, name: &str, item: &str) {
        self.frame(studio, self.time, SETTLE);
        let mouse = self.control(over, None);
        let is_it =
            |control: &Control| control.name == name && (item.is_empty() || control.item == item);
        for _ in 0..MAX_ROWS {
            if self.app.ui.controls.iter().any(is_it) {
                return;
            }
            let wheel = -1.0;
            self.app.ui.input.add(Poll {
                mouse,
                wheel,
                ..Poll::default()
            });
            self.frame(studio, self.time, SETTLE);
        }
        panic!("{}: there is no {name} {item:?}", self.scene.name);
    }

    fn reveal(&mut self, studio: &mut Studio, name: &str) {
        let modifiers = Modifiers::default();
        for key in [Key::KEY_PAGE_DOWN, Key::KEY_PAGE_UP] {
            for _ in 0..MAX_PAGES {
                let is_visible = |control: &Control| control.name == name;
                if key == Key::KEY_PAGE_UP && self.app.ui.controls.iter().any(is_visible) {
                    return;
                }
                self.app.ui.input.push(Event::Key { key, modifiers });
                self.frame(studio, self.time, SETTLE);
            }
        }
        panic!("{}: there is no row {name}", self.scene.name);
    }

    fn draw(&mut self, studio: &mut Studio, elapsed: f64) -> Result<Image, Box<dyn Error>> {
        let elapsed = self.time + elapsed;
        self.frame(studio, elapsed, 0.0);
        let Studio { window, thread, .. } = studio;
        let (width, height) = self.stage.size;
        // Draw into the window as the host app did. The GPU rounds in another way in a texture, which is
        // upside down.
        resize(window, thread, width, height + HOST_BAR);
        self.load(studio, elapsed);
        let Studio {
            window,
            thread,
            renderer,
            ..
        } = studio;
        renderer.prepare(window, thread, &self.app.ui.canvas);
        // Another thread reads the pictures of the project.
        while renderer.is_loading() {
            std::thread::sleep(PICTURE_PAUSE);
            let (_, errors) = renderer.take_files(window, thread);
            if let Some(error) = errors.into_iter().next() {
                return Err(error.into());
            }
        }
        let mut drawing = window.begin_drawing(thread);
        drawing.clear_background(BACKGROUND);
        renderer.draw(&mut drawing, &self.app.ui.canvas);
        // The end of a clip area sends all commands to the GPU.
        drop(drawing.begin_scissor_mode(0, 0, width, height));
        let mut image = drawing.load_image_from_screen(thread);
        drop(drawing);
        image.crop(Rectangle::new(0.0, 0.0, width as f32, height as f32));
        image.set_format(PixelFormat::PIXELFORMAT_UNCOMPRESSED_R8G8B8);
        Ok(image)
    }
}

fn save(image: &Image, path: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(path.parent().ok_or("the path has no folder")?)?;
    image.export_image(&path.to_string_lossy());
    if path.is_file() {
        Ok(())
    } else {
        Err(format!("could not write {}", path.display()).into())
    }
}

/// The X server changes the size some time later.
fn resize(window: &mut RaylibHandle, thread: &RaylibThread, width: i32, height: i32) {
    if (window.get_screen_width(), window.get_screen_height()) == (width, height) {
        return;
    }
    window.set_window_size(width, height);
    while (window.get_render_width(), window.get_render_height()) != (width, height) {
        std::thread::sleep(PICTURE_PAUSE);
        window.poll_input_events();
    }
    // The back buffer gets its size with the next swap.
    drop(window.begin_drawing(thread));
    window.swap_screen_buffer();
}

/// Search the phase of each animation, and then the time, with the fewest different pixels.
fn fit(studio: &mut Studio, scene: &Scene, reference: &Reference) -> Result<(), Box<dyn Error>> {
    let mut shot = Shot::new(studio, scene, Layout::First);
    shot.phases = Phases::default();
    shot.prepare(studio);
    let mut count = |phases: Phases, elapsed| -> Result<usize, Box<dyn Error>> {
        shot.phases = phases;
        let image = shot.draw(studio, elapsed)?;
        Ok(Comparison::new(&image, reference).pixels)
    };
    // Each animation has its own part of the picture, so that each phase has its own search.
    let mut best = count(Phases::default(), 0.0)?;
    let mut elapsed = 0.0;
    let mut phases = Phases::default();
    let parts: [fn(&mut Phases) -> &mut f64; 3] = [
        |phases| &mut phases.caret,
        |phases| &mut phases.people,
        |phases| &mut phases.props,
    ];
    for part in parts {
        for step in 1..PHASE_STEPS {
            if best == 0 {
                break;
            }
            let mut next = phases;
            *part(&mut next) = f64::from(step) * FIT_STEP;
            let found = count(next, 0.0)?;
            if found < best {
                (phases, best) = (next, found);
            }
        }
    }
    // Other parts use the time itself.
    for step in 1..(FIT_SECONDS / FIT_STEP) as u32 {
        if best == 0 {
            break;
        }
        let next = f64::from(step) * FIT_STEP;
        let found = count(Phases::default(), next)?;
        if found < best {
            (phases, elapsed, best) = (Phases::default(), next, found);
        }
    }
    let Phases {
        caret,
        people,
        props,
    } = phases;
    println!(
        "{:32} {elapsed:.2} {caret:.2} {people:.2} {props:.2} {best}",
        scene.name
    );
    Ok(())
}

fn all_scenes() -> impl Iterator<Item = &'static Scene> {
    let computer = COMPUTER_SCENES.iter().chain([&LARGE]);
    let directory = DIRECTORY_SCENES.iter().chain([&FIRST_START]);

    SCENES
        .iter()
        .chain(computer)
        .chain(directory)
        .chain(COFFEE_SCENES)
        .chain(SETTINGS_SCENES)
        .chain(SETTINGS_ERRORS)
        .chain(WHITEBOARD_SCENES)
        .chain(RACK_SCENES)
        .chain(NEW_SCENES)
        .chain(DIALOG_SCENES)
        .chain(MACHINE_SCENES)
        .chain(TICKET_ROOMS)
        .chain(TICKET_SCENES)
        .chain(PRINTER_SCENES)
        .chain(MAIL_ROOMS)
        .chain(MAIL_SCENES)
        .chain(BACK_SCENES)
        .chain(REFERENCE_SCENES)
        .chain(FEEDBACK_SCENES)
        .chain(STATION_SCENES)
        .chain(COMPACT_SCENES)
        .chain(WINDOW_SCENES)
        .chain(WORK_SCENES)
        .chain(DEPTH_SCENES)
        .chain(FLOOR_SCENES)
        .chain(TAG_SCENES)
        .chain(FORM_SCENES)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let is_fit = arguments.iter().any(|argument| argument == FIT);
    arguments.retain(|argument| argument != FIT);
    if arguments.len() < 2 {
        return Err("usage: capture [--fit] <reference folder> <output folder> [scene...]".into());
    }
    let names = arguments.split_off(2);
    let (references, output) = (PathBuf::from(&arguments[0]), PathBuf::from(&arguments[1]));
    if let Some(name) = names
        .iter()
        .find(|name| !all_scenes().any(|scene| scene.name == **name))
    {
        return Err(format!("there is no scene {name}").into());
    }
    let resources = Resources::locate()?;
    let (mut window, thread) = office_app::window::open();
    let renderer = Renderer::load(&mut window, &thread, &resources)?;
    let mut studio = Studio {
        window,
        thread,
        renderer,
        themes: Themes::load(&resources)?,
    };
    if !is_fit {
        println!(
            "{:32} {:>8} {:>8}  {:24} {:>8}",
            "scene", "v1", "elevator", "box of v1", "v2"
        );
    }
    let mut different = 0;
    for scene in all_scenes() {
        if !names.is_empty() && !names.iter().any(|name| name == scene.name) {
            continue;
        }
        let file = format!("{}.png", scene.name);
        let mut new_scenes = NEW_SCENES
            .iter()
            .chain(DIALOG_SCENES)
            .chain(MACHINE_SCENES)
            .chain(TICKET_ROOMS)
            .chain(TICKET_SCENES)
            .chain(PRINTER_SCENES)
            .chain(MAIL_ROOMS)
            .chain(MAIL_SCENES)
            .chain(BACK_SCENES)
            .chain(REFERENCE_SCENES)
            .chain(FEEDBACK_SCENES)
            .chain(STATION_SCENES)
            .chain(COMPACT_SCENES)
            .chain(WINDOW_SCENES)
            // The rack of version 1 has no commands.
            .chain(RACK_SCENES)
            .chain(WORK_SCENES)
            .chain(DEPTH_SCENES)
            .chain(FLOOR_SCENES)
            .chain(TAG_SCENES)
            .chain(FORM_SCENES);
        if new_scenes.any(|new| new.name == scene.name) {
            if !is_fit {
                let mut shot = Shot::new(&studio, scene, Layout::Second);
                shot.prepare(&mut studio);
                let image = {
                    let elapsed = shot.elapsed;
                    shot.draw(&mut studio, elapsed)?
                };
                save(&image, &output.join(Layout::Second.folder()).join(&file))?;
                println!("{:32} has no reference", scene.name);
            }
            continue;
        }
        let reference = Reference::load(&references.join(&file))?;
        if is_fit {
            fit(&mut studio, scene, &reference)?;
            continue;
        }
        let mut results = Vec::new();
        for layout in [Layout::First, Layout::Second] {
            let mut shot = Shot::new(&studio, scene, layout);
            shot.prepare(&mut studio);
            let image = {
                let elapsed = shot.elapsed;
                shot.draw(&mut studio, elapsed)?
            };
            let result = Comparison::new(&image, &reference);
            let folder = output.join(layout.folder());
            save(&image, &folder.join(&file))?;
            let side_by_side = result.side_by_side(&image, &reference);
            save(&side_by_side, &folder.join("compare").join(&file))?;
            results.push(result);
        }
        different += u32::from(results[0].pixels > 0);
        println!(
            "{:32} {:>8} {:>8}  {:24} {:>8}",
            scene.name,
            results[0].pixels,
            results[0].elevator,
            results[0].area(),
            results[1].pixels + results[1].elevator
        );
    }
    if !is_fit {
        println!("{different} scenes differ in the layout of version 1");
    }
    Ok(())
}
