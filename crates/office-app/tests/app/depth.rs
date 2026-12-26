//! The order of drawing: who is behind a prop, and who is in front of it.
use std::sync::Arc;

use office_app::assets::Sheet;
use office_app::ui::canvas::{Draw, Picture, Rect};
use office_core::agent::TurnState;
use office_core::machine::{Bay, Facing, MachinesView, Skin, Sprite};
use office_sim::map::{COLUMNS, Prop, PropKind, ROWS, TILE, Tile, spot_tile};
use office_sim::sim::{Errand, Place, Visit, Worker};

use crate::common::machine;
use crate::desktop::{Desktop, PROJECT, floor};

/// A room with a machine in each bay, and Ada.
fn room() -> Desktop {
    let floor = floor(1, PROJECT, &["Ada"]);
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
    Desktop::new(&[floor])
}

impl Desktop {
    fn put(&mut self, worker: Worker) {
        let (workers, _) = self.app.sim_mut().unwrap().scene_mut();
        workers[0] = Some(worker);
        self.advance(0.0);
    }

    /// The places of Ada and of a prop in the order of drawing.
    fn order(&self, prop: &Prop) -> (usize, Vec<usize>) {
        let area: Rect = prop.sprite.pixels().into();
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
    let mut desktop = room();
    let info = desktop.worker(1, 1).info.clone();
    let map = desktop.app.sim_mut().unwrap().map().clone();
    let tiles = (0..ROWS).flat_map(|y| (0..COLUMNS).map(move |x| Tile::new(x, y)));
    let mut behind = 0;
    for tile in tiles.filter(|tile| map.walkable(*tile) && !map.is_seat(*tile)) {
        for facing in [Facing::Left, Facing::Right, Facing::Up, Facing::Down] {
            let mut worker = Worker::standing(info.clone(), tile, facing, Place::Lounge);
            worker.offset = 8.0;
            let area = worker.area();
            desktop.put(worker);
            for prop in map.props() {
                let sprite = prop.sprite.pixels();
                let overlaps = area.x < sprite.x + sprite.width
                    && sprite.x < area.x + area.width
                    && area.y < sprite.bottom()
                    && sprite.y < area.bottom();
                // Between two tiles, the feet decide.
                let base = prop.base.map_or(sprite.bottom(), |base| base.y * TILE);
                if !overlaps || base < area.bottom() && area.bottom() < sprite.bottom() {
                    continue;
                }
                let is_behind = area.bottom() <= base;
                behind += usize::from(is_behind);
                let (ada, parts) = desktop.order(prop);
                assert!(
                    parts.iter().all(|part| (*part > ada) == is_behind),
                    "{:?} at {tile:?} to {facing:?}",
                    prop.kind
                );
            }
        }
    }
    assert!(behind > 100, "{behind}");
}

#[test]
fn an_employee_stands_between_the_rows_of_a_machine() {
    let mut desktop = room();
    let map = desktop.app.sim_mut().unwrap().map().clone();
    let is_machine = |prop: &&Prop| matches!(prop.kind, PropKind::Machine(..));
    for (bay, prop) in Bay::all().zip(map.props().iter().filter(is_machine)) {
        for (index, spot) in bay.spots().into_iter().enumerate() {
            let place = Place::Machine(bay);
            let info = desktop.worker(1, 1).info.clone();
            // It uses the machine.
            let mut worker = Worker::standing(info.clone(), spot_tile(spot), spot.facing, place);
            worker.arrived = true;
            let mut errand = Errand::new(place, Visit::Tool, 60.0);
            errand.spot = Some(index);
            worker.errands = vec![errand];
            desktop.put(worker);
            let (ada, parts) = desktop.order(prop);
            assert!(parts[0] < ada && ada < parts[1], "{bay} is in use");

            // It thinks at the same place after that.
            let worker = Worker::standing(info, spot_tile(spot), spot.facing, Place::Lounge);
            desktop.put(worker);
            assert!(desktop.worker(1, 1).is_thinking());
            let (ada, parts) = desktop.order(prop);
            assert!(parts[0] < ada && ada < parts[1], "Ada thinks at {bay}");
        }
    }
}
