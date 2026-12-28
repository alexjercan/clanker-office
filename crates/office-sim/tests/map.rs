//! The five rooms: free spots, reachable places, the view and the hit tests.

mod common;

use std::collections::{HashMap, HashSet};

use common::{floor, machine};
use office_core::agent::Desk;
use office_core::ids::FloorId;
use office_core::machine::{Bay, Facing, MachineView};
use office_sim::map::{
    Area, COLUMNS, DESKS, HEIGHT, PropKind, ROWS, RoomMap, TILE, Tile, View, WALL_ROWS, WIDTH,
    Zone, spot_tile,
};
use office_sim::plan::Plan;

const FLOORS: [u32; 5] = [1, 2, 3, 4, 5];

/// The machines in these bays.
fn machines(bays: impl Iterator<Item = Bay>) -> Vec<MachineView> {
    bays.map(|bay| machine(&format!("m{bay}"), bay)).collect()
}

/// Each room with each group of own machines. The tickets and the mail are always there.
fn rooms() -> impl Iterator<Item = (String, RoomMap)> {
    FLOORS.into_iter().flat_map(|number| {
        (0..1 << Bay::external().count()).map(move |group| {
            let own = Bay::external().enumerate();
            let own = own.filter(|(i, _)| group >> i & 1 == 1).map(|(_, bay)| bay);
            let all = machines([Bay::TICKETS, Bay::MAIL].into_iter().chain(own));
            let map = RoomMap::office(floor(number), &all);
            (format!("floor {number}, own machines {group:04b}"), map)
        })
    })
}

/// The tiles that an employee from the elevator can reach if another one stands on `other`.
fn reached(map: &RoomMap, other: Option<Tile>) -> HashSet<Tile> {
    let mut seen = HashSet::new();
    let entrance = map.spots(Zone::Entrance).iter().copied().map(spot_tile);
    let mut open: Vec<Tile> = entrance.filter(|tile| Some(*tile) != other).collect();
    while let Some(tile) = open.pop() {
        if !map.walkable(tile) || Some(tile) == other || !seen.insert(tile) {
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

fn spots(map: &RoomMap) -> Vec<(Zone, Tile)> {
    let spots = |zone| {
        map.spots(zone)
            .iter()
            .map(move |spot| (zone, spot_tile(*spot)))
    };
    Zone::all().flat_map(spots).collect()
}

#[test]
fn the_floors_use_the_rooms_in_turn() {
    let kinds = |number: u32| {
        let plan = Plan::floor(FloorId::new(number).unwrap());
        (plan.props, plan.spare)
    };
    for number in FLOORS {
        assert_eq!(kinds(number), kinds(number + 5));
        assert_eq!(kinds(number), kinds(number + 45));
        assert_ne!(kinds(number), kinds(number + 1));
    }
}

#[test]
fn every_spot_is_free_and_reachable() {
    for (name, map) in rooms() {
        let reached = reached(&map, None);
        for (zone, tile) in spots(&map) {
            assert!(reached.contains(&tile), "{name}: {zone:?} {tile:?}");
        }
        for desk in Desk::all() {
            // The place to pack and to unpack.
            let beside = spot_tile(map.seat(desk)).step(Facing::Right);
            assert!(reached.contains(&beside), "{name}: beside desk {desk:?}");
        }
        for zone in Zone::all() {
            let known = map.spots(zone).len();
            match zone {
                Zone::Desks | Zone::Lounge | Zone::CoffeeTable => assert_eq!(known, DESKS),
                Zone::Bay(bay) => assert_eq!(known == 0, map.machine_in(bay).is_none()),
                _ => assert!(known >= 2, "{name}: {zone:?}"),
            }
        }
        // No part of the floor is closed.
        for (x, y) in (0..COLUMNS).flat_map(|x| (WALL_ROWS..ROWS).map(move |y| (x, y))) {
            let tile = Tile::new(x, y);
            assert!(
                !map.walkable(tile) || reached.contains(&tile),
                "{name}: {tile:?} is closed"
            );
        }
    }
}

#[test]
fn an_employee_at_its_place_closes_no_way() {
    for (name, map) in rooms() {
        let all = spots(&map);
        for (zone, tile) in &all {
            let reached = reached(&map, Some(*tile));
            for (other, goal) in &all {
                assert!(
                    goal == tile || reached.contains(goal),
                    "{name}: {zone:?} {tile:?} closes the way to {other:?} {goal:?}"
                );
            }
        }
    }
}

#[test]
fn only_the_seats_of_a_sofa_share_a_tile() {
    for (name, map) in rooms() {
        let mut used = HashMap::new();
        for (zone, tile) in spots(&map)
            .into_iter()
            .filter(|(zone, _)| *zone != Zone::Sofa)
        {
            let before = used.insert(tile, zone);
            assert_eq!(before, None, "{name}: {zone:?} {tile:?}");
        }
        for seat in map.seats() {
            // Other employees can stand before a sofa that shows its front. The simulation keeps the
            // places of the coffee table free if they are on the seats of a sofa that shows its back.
            let other = used.get(&spot_tile(seat.spot));
            let is_front = seat.spot.facing == Facing::Down;
            assert!(
                other.is_none() || is_front || other == Some(&Zone::CoffeeTable),
                "{name}: {seat:?} {other:?}"
            );
        }
    }
}

#[test]
fn no_two_props_are_on_the_same_tile() {
    for (name, map) in rooms() {
        let mut used = HashMap::new();
        for prop in map.props() {
            let room = Area::new(0, 0, WIDTH, HEIGHT);
            let end = prop.sprite.x + prop.sprite.width;
            assert!(prop.sprite.x >= 0 && prop.sprite.y >= 0, "{name}: {prop:?}");
            assert!(end <= room.width && prop.sprite.bottom() <= room.height);
            let Some(base) = prop.base else { continue };
            assert!(base.y >= WALL_ROWS, "{name}: {prop:?}");
            for tile in (base.x..base.x + base.width)
                .flat_map(|x| (base.y..base.bottom()).map(move |y| Tile::new(x, y)))
            {
                let before = used.insert(tile, &prop.kind);
                assert_eq!(before, None, "{name}: {:?} {tile:?}", prop.kind);
            }
        }
        // On the upper wall.
        let wall = map.props().iter().filter(|prop| prop.sprite.y == 0);
        let wall: Vec<_> = wall.filter(|prop| prop.base.is_none()).collect();
        for (i, one) in wall.iter().enumerate() {
            for other in &wall[i + 1..] {
                assert!(
                    !one.sprite.overlaps(other.sprite),
                    "{name}: {:?} {:?}",
                    one.kind,
                    other.kind
                );
            }
        }
    }
}

#[test]
fn every_room_has_all_furniture() {
    for (name, map) in rooms() {
        let count = |wanted: fn(&PropKind) -> bool| {
            let props = map.props().iter();
            props.filter(|prop| wanted(&prop.kind)).count()
        };
        assert_eq!(count(|kind| matches!(kind, PropKind::Desk(_))), DESKS);
        assert_eq!(count(|kind| *kind == PropKind::Window), 4, "{name}");
        let single: [fn(&PropKind) -> bool; 13] = [
            |kind| *kind == PropKind::Whiteboard,
            |kind| *kind == PropKind::Elevator,
            |kind| *kind == PropKind::Clock,
            |kind| *kind == PropKind::Printer,
            |kind| *kind == PropKind::ServerRack,
            |kind| *kind == PropKind::Tv,
            |kind| *kind == PropKind::GitStation,
            |kind| *kind == PropKind::CoffeeTable,
            |kind| *kind == PropKind::WaterDispenser,
            |kind| *kind == PropKind::Fridge,
            |kind| matches!(kind, PropKind::Kitchenette(_)),
            |kind| *kind == PropKind::SnackMachine,
            |kind| *kind == PropKind::Dartboard,
        ];
        for wanted in single {
            assert_eq!(count(wanted), 1, "{name}");
        }
        assert!(count(|kind| matches!(kind, PropKind::Picture(_))) >= 1);
        assert!(count(|kind| matches!(kind, PropKind::Sofa(_))) >= 1);
    }
}

#[test]
fn a_machine_takes_the_place_of_the_furniture() {
    for number in FLOORS {
        let empty = RoomMap::office(floor(number), &[]);
        assert_eq!(empty.props().len(), {
            let plan = Plan::floor(floor(number));
            plan.props.len() + plan.spare.len()
        });
        for bay in Bay::all() {
            let one = RoomMap::office(floor(number), &machines(std::iter::once(bay)));
            let id = format!("m{bay}").parse().unwrap();
            assert_eq!((one.bay_of(&id), empty.bay_of(&id)), (Some(bay), None));
            let base = one.machine_in(bay).unwrap().base.unwrap();
            assert!(!one.walkable(Tile::new(base.x, base.y)));
            assert!(empty.machine_in(bay).is_none() && empty.spots(Zone::Bay(bay)).is_empty());
            // The other furniture stays.
            for prop in empty
                .props()
                .iter()
                .filter(|prop| !one.props().contains(prop))
            {
                let near = Area::new(base.x, base.y - 1, base.width, 3);
                assert!(near.overlaps(prop.base.unwrap()), "{bay}: {prop:?}");
            }
        }
    }
}

#[test]
fn props_are_in_the_order_of_their_bottom() {
    for (_, map) in rooms() {
        let bottoms = map.props().iter().map(|prop| prop.sprite.bottom());
        assert!(bottoms.is_sorted());
        for desk in Desk::all() {
            let above = spot_tile(map.seat(desk)).step(Facing::Up);
            let middle = |tile: i32| (tile * TILE + TILE / 2) as f32;
            let prop = map.prop_at(middle(above.x), middle(above.y)).unwrap();
            assert_eq!(prop.kind, PropKind::Desk(desk));
        }
        for tile in [
            Tile::new(0, WALL_ROWS - 1),
            Tile::new(-1, 5),
            Tile::new(0, ROWS),
        ] {
            assert!(!map.walkable(tile));
        }
    }
}

#[test]
fn a_window_can_be_between_two_tiles() {
    let map = RoomMap::office(floor(1), &[]);
    let window = |x: f32| {
        let prop = map.prop_at(x * TILE as f32, 20.0);
        prop.is_some_and(|prop| prop.kind == PropKind::Window)
    };
    assert_eq!(
        [23.4, 23.6, 25.4, 25.6].map(window),
        [false, true, true, false]
    );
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
    let moved = |x, y| {
        let view = small.moved(640, 360, x, y);
        (view.x, view.y)
    };
    assert_eq!(moved(10, -10), (-150, -86));
    assert_eq!(moved(900, 900), (0, 0));
    assert_eq!(moved(-900, -900), (640 - WIDTH, 360 - HEIGHT));
    // Only the width is too small.
    let narrow = View::fit(640, HEIGHT + 20).moved(640, HEIGHT + 20, 900, 900);
    assert_eq!((narrow.x, narrow.y), (0, 10));

    let view = View::fit(WIDTH * 2 + 20, HEIGHT * 2 + 10);
    assert_eq!((view.x, view.y), (10, 5));
    assert_eq!(view.point(9.0, 5.0), None);
    assert_eq!(view.point(10.0, 5.0), Some((0.0, 0.0)));
    assert_eq!(view.point(74.0, 68.0), Some((32.0, 31.5)));
    assert_eq!(view.point((10 + WIDTH * 2) as f32, 5.0), None);
    assert_eq!(
        view.screen(Area::new(1, 1, 1, 1).pixels()),
        Area::new(10 + 2 * TILE, 5 + 2 * TILE, 2 * TILE, 2 * TILE)
    );
}
