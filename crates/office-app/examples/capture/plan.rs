//! The furniture of version 1, for an exact comparison with the reference pictures.

use office_core::machine::Facing::{Down, Left, Right, Up};
use office_core::machine::Spot;
use office_sim::map::{Area, Plan, Tile};

pub fn first_plan() -> Plan {
    let desk = |index: usize| {
        let (x, y) = (index % 4, index / 4);
        Tile::new(1 + 5 * x as i32, 5 + 5 * y as i32)
    };
    Plan {
        desks: std::array::from_fn(desk),
        printer: Tile::new(21, 2),
        server_rack: Tile::new(27, 2),
        water: Tile::new(22, 7),
        sofa: Tile::new(24, 7),
        coffee_table: Tile::new(25, 10),
        lamps: vec![Tile::new(28, 7), Tile::new(0, 14)],
        plants: vec![Tile::new(0, 2), Tile::new(20, 14), Tile::new(29, 14)],
        lounge: [
            Spot::new(22, 8, Up),
            Spot::new(23, 10, Right),
            Spot::new(28, 10, Left),
            Spot::new(25, 12, Up),
            Spot::new(26, 8, Down),
            Spot::new(24, 8, Down),
            Spot::new(28, 8, Left),
            Spot::new(27, 12, Up),
        ],
        coffee: [
            Spot::new(25, 9, Down),
            Spot::new(26, 11, Up),
            Spot::new(24, 10, Right),
            Spot::new(27, 10, Left),
            Spot::new(26, 9, Down),
            Spot::new(25, 11, Up),
            Spot::new(24, 11, Right),
            Spot::new(27, 11, Left),
        ],
        work_rugs: [Area::new(0, 4, 20, 4), Area::new(0, 9, 20, 4)],
        lounge_rug: Area::new(23, 8, 6, 5),
    }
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
