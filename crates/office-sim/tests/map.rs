//! The room of version 2: free spots, reachable places, the view and the hit tests.

mod common;

use std::collections::{HashMap, HashSet};

use common::machine;
use office_core::agent::Desk;
use office_core::ids::MachineId;
use office_core::machine::{Bay, Facing, Spot};
use office_sim::map::{
    Area, COLUMNS, HEIGHT, Prop, PropKind, ROWS, RoomMap, TILE, Tile, View, WALL_ROWS, WIDTH, Zone,
    spot_tile,
};

fn full() -> RoomMap {
    let machines: Vec<_> = Bay::all()
        .map(|bay| machine(&format!("m{bay}"), bay.footprint().x))
        .collect();
    RoomMap::office(&machines)
}

fn reached(map: &RoomMap) -> HashSet<Tile> {
    let mut seen = HashSet::new();
    let mut open = vec![spot_tile(map.spots(Zone::Entrance)[0])];
    while let Some(tile) = open.pop() {
        if !map.walkable(tile) || !seen.insert(tile) {
            continue;
        }
        // Nobody walks through a chair, so a chair is the end of a way.
        if !map.is_seat(tile) {
            let steps = [Facing::Down, Facing::Left, Facing::Right, Facing::Up];
            open.extend(steps.map(|step| tile.step(step)));
        }
    }
    seen
}

#[test]
fn every_spot_is_free_and_reachable() {
    for map in [RoomMap::office(&[]), full()] {
        let reached = reached(&map);
        for zone in Zone::all() {
            let spots = map.spots(zone);
            assert!(!spots.is_empty() || matches!(zone, Zone::Bay(_)));
            for spot in spots {
                assert!(reached.contains(&spot_tile(*spot)), "{zone:?} {spot:?}");
            }
        }
    }
}

#[test]
fn no_two_employees_share_a_spot() {
    let map = full();
    let mut used = HashMap::new();
    for zone in Zone::all() {
        // A seat on the sofa is above its tile, so another employee can stand before it.
        if zone == Zone::Sofa {
            continue;
        }
        for spot in map.spots(zone) {
            let before = used.insert(spot_tile(*spot), zone);
            assert_eq!(before, None, "{zone:?} {spot:?}");
        }
    }
}

fn tiles(map: &RoomMap, zone: Zone) -> Vec<(u8, u8)> {
    map.spots(zone)
        .iter()
        .map(|spot| (spot.x, spot.y))
        .collect()
}

#[test]
fn the_tiles_are_the_ones_of_the_specification() {
    let map = full();
    let bases = |wanted: fn(&PropKind) -> bool| -> Vec<(i32, i32, i32)> {
        map.props()
            .iter()
            .filter(|prop| wanted(&prop.kind))
            .map(|prop| {
                let area = prop.base.unwrap_or(prop.sprite);
                (area.x, area.y, area.width)
            })
            .collect()
    };
    assert_eq!(
        bases(|kind| matches!(kind, PropKind::Desk(_))),
        [
            (1, 4, 3),
            (6, 4, 3),
            (11, 4, 3),
            (16, 4, 3),
            (1, 8, 3),
            (6, 8, 3),
            (11, 8, 3),
            (16, 8, 3)
        ]
    );
    assert_eq!(bases(|kind| *kind == PropKind::Clock), [(13, 0, 1)]);
    assert_eq!(bases(|kind| *kind == PropKind::Whiteboard), [(8, 0, 4)]);
    assert_eq!(bases(|kind| *kind == PropKind::Elevator), [(15, 0, 2)]);
    assert_eq!(
        bases(|kind| *kind == PropKind::Window),
        [(2, 0, 2), (5, 0, 2), (18, 0, 2), (24, 0, 2)]
    );
    assert_eq!(bases(|kind| *kind == PropKind::Printer), [(21, 2, 2)]);
    assert_eq!(bases(|kind| *kind == PropKind::ServerRack), [(27, 2, 2)]);
    assert_eq!(
        bases(|kind| *kind == PropKind::WaterDispenser),
        [(22, 5, 1)]
    );
    assert_eq!(bases(|kind| *kind == PropKind::Sofa), [(24, 5, 3)]);
    assert_eq!(bases(|kind| *kind == PropKind::CoffeeTable), [(25, 8, 2)]);
    assert_eq!(
        bases(|kind| *kind == PropKind::Lamp),
        [(28, 5, 1), (0, 14, 1)]
    );
    assert_eq!(
        bases(|kind| *kind == PropKind::Plant),
        [(0, 2, 1), (29, 14, 1)]
    );
    assert_eq!(
        bases(|kind| matches!(kind, PropKind::Machine(..))),
        [2, 7, 12, 17, 22, 27].map(|x| (x, 14, 2))
    );

    assert_eq!(
        tiles(&map, Zone::Desks),
        [
            (2, 5),
            (7, 5),
            (12, 5),
            (17, 5),
            (2, 9),
            (7, 9),
            (12, 9),
            (17, 9)
        ]
    );
    assert_eq!(
        tiles(&map, Zone::Lounge),
        [
            (22, 6),
            (23, 8),
            (28, 8),
            (25, 10),
            (26, 6),
            (24, 6),
            (28, 6),
            (27, 10)
        ]
    );
    assert_eq!(
        tiles(&map, Zone::CoffeeTable),
        [
            (25, 7),
            (26, 9),
            (24, 8),
            (27, 8),
            (26, 7),
            (25, 9),
            (24, 9),
            (27, 9)
        ]
    );
    assert_eq!(tiles(&map, Zone::Entrance), [(15, 2), (16, 2)]);
    for bay in Bay::all() {
        let x = bay.footprint().x;
        assert_eq!(
            map.spots(Zone::Bay(bay)),
            [
                Spot::new(x, 13, Facing::Down),
                Spot::new(x + 1, 13, Facing::Down)
            ]
        );
    }
    // The lower corridor is free over the full width.
    for y in 11..=12 {
        assert!((0..COLUMNS).all(|x| map.walkable(Tile::new(x, y))));
    }
}

#[test]
fn an_empty_bay_is_open_floor() {
    let empty = RoomMap::office(&[]);
    let one = RoomMap::office(&[machine("radar", 12)]);
    for x in [12, 13] {
        assert!(empty.walkable(Tile::new(x, 14)));
        assert!(!one.walkable(Tile::new(x, 14)));
        assert!(one.walkable(Tile::new(x, 13)));
        assert_eq!(empty.prop_at(Tile::new(x, 14)), None);
    }
    let bay = one.bay_of(&"radar".parse().unwrap()).unwrap();
    assert_eq!(bay.get(), 3);
    assert_eq!(empty.bay_of(&"radar".parse().unwrap()), None);
}

#[test]
fn props_are_in_the_order_of_their_bottom() {
    let map = full();
    let bottoms: Vec<i32> = map
        .props()
        .iter()
        .map(|prop| prop.sprite.bottom())
        .collect();
    assert!(bottoms.is_sorted());
    for desk in Desk::all() {
        let seat = spot_tile(map.seat(desk));
        assert_eq!(seat.y, if desk.get() <= 4 { 5 } else { 9 });
        assert_eq!(
            map.prop_at(seat.step(Facing::Up)).unwrap().kind,
            PropKind::Desk(desk)
        );
    }
    for tile in [
        Tile::new(0, WALL_ROWS - 1),
        Tile::new(-1, 5),
        Tile::new(0, ROWS),
    ] {
        assert!(!map.walkable(tile));
    }
}

#[test]
fn the_view_uses_the_largest_whole_scale() {
    let room = View {
        scale: 1,
        x: 0,
        y: 0,
    };
    assert_eq!(View::fit(WIDTH, HEIGHT), room);
    assert_eq!(View::fit(WIDTH * 2 - 1, HEIGHT * 2).scale, 1);
    assert_eq!(View::fit(WIDTH * 2, HEIGHT * 2).scale, 2);
    assert_eq!(View::fit(WIDTH * 3, HEIGHT * 4).scale, 3);
    let small = View::fit(640, 360);
    assert_eq!((small.scale, small.x, small.y), (1, -160, -76));

    let view = View::fit(WIDTH * 2 + 20, HEIGHT * 2 + 10);
    assert_eq!((view.x, view.y), (10, 5));
    assert_eq!(view.tile(9.0, 5.0), None);
    assert_eq!(view.tile(10.0, 5.0), Some(Tile::new(0, 0)));
    assert_eq!(view.tile(74.0, 68.0), Some(Tile::new(1, 0)));
    assert_eq!(view.tile((10 + WIDTH * 2) as f32, 5.0), None);
    assert_eq!(
        view.screen(Area::new(1, 1, 1, 1).pixels()),
        Area::new(10 + 2 * TILE, 5 + 2 * TILE, 2 * TILE, 2 * TILE)
    );
    assert_eq!(RoomMap::office(&[]).prop_at(Tile::new(0, 0)), None);
}

#[test]
fn the_fixed_machines_say_the_same_spots() {
    let machines: Vec<_> = office_machines::builtin::machines()
        .iter()
        .map(office_machines::OfficeMachine::view)
        .collect();
    let (own, declared) = (RoomMap::office(&[]), RoomMap::office(&machines));
    let fixed = [Bay::TICKETS, Bay::MAIL];
    for zone in Zone::all() {
        if fixed.map(Zone::Bay).contains(&zone) {
            continue;
        }
        assert_eq!(own.spots(zone), declared.spots(zone), "{zone:?}");
    }
    // The map does not know the machines in the bays.
    let (bays, others): (Vec<Prop>, _) = declared
        .props()
        .iter()
        .cloned()
        .partition(|prop| matches!(prop.kind, PropKind::Machine(..)));
    assert_eq!(own.props(), others);
    let ids = [
        office_machines::builtin::id::TICKETS,
        office_machines::builtin::id::MAIL,
    ];
    assert_eq!(bays.len(), ids.len());
    for (id, bay) in ids.into_iter().zip(fixed) {
        let kind = PropKind::Machine(id.parse::<MachineId>().unwrap(), bay);
        assert!(bays.iter().any(|prop| prop.kind == kind), "{id}");
        assert_eq!(declared.spots(Zone::Bay(bay)), bay.spots());
    }
}
