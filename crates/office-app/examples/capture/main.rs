//! Draw the scenes with fixture data and compare them with the reference pictures. See `tools/capture.sh`.
//!
//! The reference pictures show version 1. Each scene is drawn two times: with the furniture of version 1,
//! which must give the same pixels, and with the room of version 2.

#[path = "../../tests/common/mod.rs"]
mod common;
mod compare;
mod plan;
mod scenes;

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::tz::TimeZone;
use office_app::app::App;
use office_app::input::{Event, Modifiers, Poll};
use office_app::render::Renderer;
use office_app::ui::canvas::Point;
use office_app::ui::clock::Clock;
use office_app::ui::{Screen, text_size};
use office_core::agent::Desk;
use office_core::api::FloorApi;
use office_core::machine::{Bay, Facing, MachineView};
use office_core::resources::Resources;
use office_core::theme::Themes;
use office_sim::elevator::Elevator;
use office_sim::map::{RoomMap, TILE, Tile, View, Zone, spot_tile};
use office_sim::sim::{Errand, Leaver, LeaverStage, Place, Toast, Visit, Worker};
use raylib::prelude::{
    Color, Image, PixelFormat, RaylibDraw, RaylibHandle, RaylibTexture2D, RaylibTextureModeExt,
    RaylibThread,
};

use crate::common::{FakeOffice, agent, agent_id};
use crate::compare::{Comparison, Reference};
use crate::plan::{first_plan, second_row};
use crate::scenes::{NEW_SCENES, Pose, SCENES, Scene, Stage, Stand, Step};

const FIT: &str = "--fit";
const BACKGROUND: Color = Color::new(0x18, 0x18, 0x18, 0xff);
/// A pointer outside the window.
const NO_POINTER: Point = Point { x: -1.0, y: -1.0 };
/// Long enough for errands, popups and desk visits, so that the last frame does not end them.
const LONG: f32 = 60.0;
/// The seconds of a frame between two inputs. All fades end in it.
const SETTLE: f32 = 1.0;
const PICTURE_PAUSE: Duration = Duration::from_millis(5);
/// The search for the time of a reference picture.
const FIT_STEP: f64 = 0.05;
const FIT_STEPS: u32 = 320;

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

    fn map(self, machines: &[MachineView]) -> RoomMap {
        match self {
            Self::First => RoomMap::new(&first_plan(), machines),
            Self::Second => RoomMap::office(machines),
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
        let mut stage = Stage::new();
        (scene.build)(&mut stage);
        let themes = studio.themes.all();
        if let Some(theme) = themes.iter().find(|theme| scene.name.contains(&theme.id)) {
            stage.floor.set_theme(&theme.id);
        }
        stage.floor.set_sounds(false);
        let office = FakeOffice::new(std::slice::from_ref(&stage.floor));
        let mut app = App::new(
            office,
            stage.settings.clone(),
            studio.themes.clone(),
            PathBuf::from("/project"),
        );
        app.open(Path::new("/project"));
        Self {
            scene,
            stage,
            app,
            layout,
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
        let seat = spot_tile(map.spots(Zone::Desks)[desk]);
        let mut worker = match pose {
            Pose::Walk | Pose::Carry | Pose::Leaves => {
                let (mut tile, left) = standing_tile(stand);
                if layout == Layout::Second {
                    tile.y = second_row(tile.y);
                }
                let mut worker = Worker::standing(info, tile, facing, Place::Lounge);
                worker.offset = left;
                worker.carrying_box = pose == Pose::Carry;
                worker
            }
            Pose::Unpack | Pose::Packs => {
                let beside = seat.step(Facing::Right);
                let mut worker = Worker::standing(info, beside, Facing::Up, Place::Desk);
                worker.carrying_box = pose == Pose::Unpack;
                worker.unpack_left = if pose == Pose::Unpack { LONG } else { 0.0 };
                worker
            }
            Pose::Seat => {
                let mut worker = at_spot(Zone::Desks, desk, Place::Desk);
                worker.desk_left = LONG;
                worker
            }
            Pose::Lounge => at_spot(Zone::Lounge, desk, Place::Lounge),
            Pose::Rack => {
                let mut worker = at_spot(Zone::ServerRack, 0, Place::ServerRack);
                worker.errands = vec![Errand::new(Place::ServerRack, Visit::Check, LONG)];
                worker.errands[0].spot = Some(0);
                worker
            }
            Pose::Board(index) => {
                let mut worker = at_spot(Zone::Whiteboard, index, Place::Whiteboard);
                worker.errands = vec![Errand::new(Place::Whiteboard, Visit::Tool, LONG)];
                worker.errands[0].spot = Some(index);
                worker
            }
            Pose::Sofa => at_spot(Zone::Sofa, desk, Place::Sofa),
            Pose::Bay(number) => {
                let bay = Bay::try_from(number).expect("the bay exists");
                let mut worker = at_spot(Zone::Bay(bay), 0, Place::Machine(bay));
                worker.errands = vec![Errand::new(Place::Machine(bay), Visit::Tool, LONG)];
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
        if let Some((_, text)) = self.stage.toasts.iter().find(|toast| toast.0 == id) {
            worker.toast = Toast {
                text: text.clone(),
                left: LONG,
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
        layout.map(&self.stage.floor.view().machines.machines)
    }

    /// The same point of the same thing in this layout.
    fn point(&self, (x, y): (f32, f32)) -> Point {
        if self.layout == Layout::First {
            return Point::new(x, y);
        }
        let (old, new) = (self.map(Layout::First), self.map(Layout::Second));
        for stand in self.scene.stands {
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
        let tile = Tile::new(x as i32 / TILE, y as i32 / TILE);
        let Some(prop) = old.prop_at(tile) else {
            return Point::new(x, y);
        };
        let moved = new.props().iter().find(|other| other.kind == prop.kind);
        let moved = moved.expect("version 2 has all furniture of version 1");
        Point::new(
            x + ((moved.sprite.x - prop.sprite.x) * TILE) as f32,
            y + ((moved.sprite.y - prop.sprite.y) * TILE) as f32,
        )
    }

    fn frame(&mut self, studio: &mut Studio, elapsed: f64, delta: f32) {
        // Only the last frame has no length.
        let before = self.stage.before.filter(|_| delta > 0.0);
        self.place(before.unwrap_or(self.scene.stands));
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
            now: (self.stage.hour * 60 + self.stage.minute) * 60,
            zone: TimeZone::UTC,
        };
        self.app.ui.input.begin_frame();
        self.app.frame(&screen, clock);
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
        self.frame(studio, 0.0, SETTLE);
        for step in std::mem::take(&mut self.stage.steps) {
            let modifiers = Modifiers::default();
            match step {
                Step::Click(x, y) => {
                    let at = self.point((x, y));
                    self.app.ui.input.add(Poll {
                        mouse: at,
                        ..Poll::default()
                    });
                    self.app.ui.input.push(Event::Click { at, modifiers });
                }
                Step::Text(text) => {
                    for c in text.chars() {
                        self.app.ui.input.push(Event::Text(c));
                    }
                }
                Step::Point(x, y) => self.app.ui.input.add(Poll {
                    mouse: self.point((x, y)),
                    ..Poll::default()
                }),
                Step::Key(key) => self.app.ui.input.push(Event::Key { key, modifiers }),
                Step::Hear(text) => self.stage.settings.say(text),
            }
            self.frame(studio, 0.0, SETTLE);
            while self.app.ui.input.has_news() {
                self.frame(studio, 0.0, SETTLE);
            }
        }
        self.frame(studio, 0.0, SETTLE);
    }

    fn draw(&mut self, studio: &mut Studio, elapsed: f64) -> Result<Image, Box<dyn Error>> {
        self.frame(studio, elapsed, 0.0);
        let Studio {
            window,
            thread,
            renderer,
            ..
        } = studio;
        let (width, height) = self.stage.size;
        let mut target = window.load_render_texture(thread, width as u32, height as u32)?;
        renderer.prepare(window, thread, &self.app.ui.canvas);
        // Another thread reads the pictures of the project.
        while renderer.is_loading() {
            std::thread::sleep(PICTURE_PAUSE);
            let (_, errors) = renderer.take_files(window, thread);
            if let Some(error) = errors.into_iter().next() {
                return Err(error.into());
            }
        }
        let mut drawing = window.begin_texture_mode(thread, &mut target);
        drawing.clear_background(BACKGROUND);
        renderer.draw(&mut drawing, &self.app.ui.canvas);
        drop(drawing);
        let mut image = target.load_image()?;
        image.flip_vertical();
        // The window has no transparent pixels, but the texture has.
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

/// Search the time with the fewest different pixels.
fn fit(studio: &mut Studio, scene: &Scene, reference: &Reference) -> Result<(), Box<dyn Error>> {
    let mut best = (usize::MAX, 0.0);
    let mut shot = Shot::new(studio, scene, Layout::First);
    shot.prepare(studio);
    for step in 0..FIT_STEPS {
        let elapsed = f64::from(step) * FIT_STEP;
        let image = shot.draw(studio, elapsed)?;
        let found = Comparison::new(&image, reference).pixels;
        if found < best.0 {
            best = (found, elapsed);
        }
    }
    println!("{:32} {:.2} {}", scene.name, best.1, best.0);
    Ok(())
}

fn all_scenes() -> impl Iterator<Item = &'static Scene> {
    SCENES.iter().chain(NEW_SCENES)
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
        if NEW_SCENES.iter().any(|new| new.name == scene.name) {
            if !is_fit {
                let mut shot = Shot::new(&studio, scene, Layout::Second);
                shot.prepare(&mut studio);
                let image = shot.draw(&mut studio, scene.elapsed)?;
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
            let image = shot.draw(&mut studio, scene.elapsed)?;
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
