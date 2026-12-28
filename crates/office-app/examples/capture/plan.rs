//! The furniture of version 1, for an exact comparison with the reference pictures.

use office_core::machine::Facing::{Down, Left, Right, Up};
use office_core::machine::{Bay, Spot};
use office_sim::map::{PropKind, TILE, Tile};
use office_sim::plan::{Place, Plan, Rug, Side};

/// The left tile of the first machine, and the distance to the next one.
const BAY_COLUMNS: (i32, i32) = (2, 5);
const BAY_ROW: i32 = 14;

pub fn first_plan() -> Plan {
    let desk = |index: usize| {
        let (x, y) = (index % 4, index / 4);
        Tile::new(1 + 5 * x as i32, 5 + 5 * y as i32)
    };
    let lounge = [
        Spot::new(22, 8, Up),
        Spot::new(23, 10, Right),
        Spot::new(28, 10, Left),
        Spot::new(25, 12, Up),
        Spot::new(26, 8, Down),
        Spot::new(24, 8, Down),
        Spot::new(28, 8, Left),
        Spot::new(27, 12, Up),
    ];
    let bay = |index: usize| {
        let x = BAY_COLUMNS.0 + BAY_COLUMNS.1 * index as i32;
        Place::new(x, BAY_ROW, Side::Behind)
    };
    let mut plan = Plan::new(std::array::from_fn(desk), lounge, std::array::from_fn(bay));
    plan.rug(Rug::Work, 0, 4, 20, 4);
    plan.rug(Rug::Work, 0, 9, 20, 4);
    plan.rug(Rug::Lounge, 23, 8, 6, 5);
    plan.wall(PropKind::Clock, 13, 1, 1);
    for x in [2, 5, 18, 24] {
        plan.wall(PropKind::Window, x, 2, 2);
    }
    plan.whiteboard(8);
    plan.elevator(15);
    plan.printer(21, 2);
    plan.server_rack(27, 2);
    plan.stand(PropKind::WaterDispenser, 22, 7, 1);
    plan.sofa(24, 7);
    plan.coffee_table(25, 10);
    for (x, y) in [(28, 7), (0, 14)] {
        plan.stand(PropKind::Lamp, x, y, 1);
    }
    for (x, y) in [(0, 2), (20, 14), (29, 14)] {
        plan.stand(PropKind::Plant, x, y, 1);
    }
    plan
}

/// A point on a machine in the room of version 1.
pub fn machine_point(bay: Bay) -> (f32, f32) {
    let base = first_plan().bays[usize::from(bay.get()) - 1].base;
    let middle = |tile: i32| (tile * TILE + TILE / 2) as f32;
    (middle(base.x), middle(base.y))
}

/// The row of version 2 for a row of version 1. The desks and the lounge are higher.
pub const fn second_row(row: i32) -> i32 {
    match row {
        ..=2 => row,
        3..=7 => row - 1,
        8..=11 => row - 2,
        _ => row - 1,
    }
}
