//! The order of drawing: who is behind a prop, and who is in front of it.
use std::sync::Arc;

use office_app::assets::Sheet;
use office_app::ui::canvas::{Draw, Picture, Rect};
use office_core::agent::TurnState;
use office_core::machine::{Bay, Facing, MachinesView, Skin, Sprite};
use office_sim::map::{COLUMNS, HEIGHT, Prop, PropKind, ROWS, TILE, Tile, WIDTH, Zone, spot_tile};
use office_sim::sim::{Errand, Place, Visit, Worker};

use crate::common::machine;
use crate::desktop::{Desktop, PROJECT, floor};

/// The floors with all rooms.
const FLOORS: std::ops::RangeInclusive<u32> = 1..=5;

/// The room of a floor with a machine in each bay, and Ada.
fn room(number: u32) -> Desktop {
    let floor = floor(number, PROJECT, &["Ada"]);
    let machines = Bay::all().map(|bay| machine(bay, Sprite::Skin(Skin::Terminal)));
    let machines = machines.collect();
    floor.change(|view| {
        view.machines = Arc::new(MachinesView {
            machines,
            problem: None,
        });
    });
    // She has a turn, so she stays where she stands.
    floor.change_agent(1, |agent| agent.summary.turn = TurnState::Active);
    let mut desktop = Desktop::new(&[floor]);
    desktop.size = (WIDTH, HEIGHT);
    desktop.frame();
    desktop
}

impl Desktop {
    fn put(&mut self, worker: Worker) {
        let (workers, _) = self.app.sim_mut().unwrap().scene_mut();
        workers[0] = Some(worker);
        self.advance(0.0);
    }

    /// The places of Ada and of a prop in the order of drawing.
    fn order(&self, prop: &Prop) -> (usize, Vec<usize>) {
        let area: Rect = prop.sprite.into();
        let (mut ada, mut parts) = (None, Vec::new());
        for (index, command) in self.app.ui.canvas.commands.iter().enumerate() {
            match command {
                Draw::Image {
                    picture: Picture::Sheet(Sheet::Employee(_)),
                    ..
                } => ada = Some(index),
                Draw::Image { target, .. } if *target == area => parts.push(index),
                _ => {}
            }
        }
        assert!(!parts.is_empty(), "{:?} is in the room", prop.kind);
        (ada.expect("Ada is in the room"), parts)
    }
}

#[test]
fn an_employee_walks_behind_and_in_front_of_each_prop() {
    for number in FLOORS {
        walk(number);
    }
}

fn walk(number: u32) {
    let mut desktop = room(number);
    let info = desktop.worker(number, 1).info.clone();
    let map = desktop.app.sim_mut().unwrap().map().clone();
    let tiles = (0..ROWS).flat_map(|y| (0..COLUMNS).map(move |x| Tile::new(x, y)));
    let mut behind = 0;
    for tile in tiles.filter(|tile| map.walkable(*tile) && !map.is_seat(*tile)) {
        for facing in [Facing::Left, Facing::Right, Facing::Up, Facing::Down] {
            let mut worker = Worker::standing(info.clone(), tile, facing, Place::Lounge);
            // Nobody comes out of a prop.
            let from = match facing {
                Facing::Left => tile.step(Facing::Right),
                Facing::Right => tile.step(Facing::Left),
                Facing::Up => tile.step(Facing::Down),
                Facing::Down => tile.step(Facing::Up),
            };
            if !map.walkable(from) {
                continue;
            }
            worker.offset = 8.0;
            let area = worker.area();
            desktop.put(worker);
            for prop in map.props() {
                let sprite = prop.sprite;
                let overlaps = area.x < sprite.x + sprite.width
                    && sprite.x < area.x + area.width
                    && area.y < sprite.bottom()
                    && sprite.y < area.bottom();
                // Between two tiles, the feet decide.
                let base = match prop.kind {
                    // An employee on a beanbag is in front of it.
                    PropKind::Beanbag(_) => sprite.y,
                    _ => prop.base.map_or(sprite.bottom(), |base| base.y * TILE),
                };
                if !overlaps || base < area.bottom() && area.bottom() < sprite.bottom() {
                    continue;
                }
                let is_behind = area.bottom() <= base;
                behind += usize::from(is_behind);
                let (ada, parts) = desktop.order(prop);
                assert!(
                    parts.iter().all(|part| (*part > ada) == is_behind),
                    "floor {number}: {:?} at {tile:?} to {facing:?}",
                    prop.kind
                );
            }
        }
    }
    assert!(behind > 100, "{behind}");
}

#[test]
fn an_employee_uses_a_machine_from_its_side() {
    for number in FLOORS {
        let mut desktop = room(number);
        let map = desktop.app.sim_mut().unwrap().map().clone();
        for bay in Bay::all() {
            let prop = map.machine_in(bay).unwrap();
            // It stands behind the machine and before its back row, or in front of all.
            let check = |desktop: &Desktop, what: &str| {
                let (ada, parts) = desktop.order(prop);
                let is_right = if map.is_used_from_behind(bay) {
                    parts[0] < ada && ada < parts[1]
                } else {
                    parts.iter().all(|part| *part < ada)
                };
                assert!(is_right, "floor {number}: {bay} {what}");
            };
            for (index, spot) in map.spots(Zone::Bay(bay)).iter().enumerate() {
                let place = Place::Machine(bay);
                let info = desktop.worker(number, 1).info.clone();
                let standing =
                    |place| Worker::standing(info.clone(), spot_tile(*spot), spot.facing, place);
                let mut worker = standing(place);
                worker.arrived = true;
                let mut errand = Errand::new(place, Visit::Tool, 60.0);
                errand.spot = Some(index);
                worker.errands = vec![errand];
                desktop.put(worker);
                check(&desktop, "is in use");

                // It thinks at the same place after that.
                desktop.put(standing(Place::Lounge));
                assert!(desktop.worker(number, 1).is_thinking());
                check(&desktop, "is where Ada thinks");
            }
        }
    }
}
