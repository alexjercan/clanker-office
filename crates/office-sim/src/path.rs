//! The search for the way through the room.

use std::collections::VecDeque;

use office_core::machine::Facing;

use crate::map::{COLUMNS, DIRECTIONS, ROWS, RoomMap, Tile, direction_index};

/// The first step of a shortest way to one of the goals. The start is not a goal.
pub fn first_step(map: &RoomMap, start: Tile, facing: Facing, goals: &[Tile]) -> Option<Facing> {
    let mut origin = [[None; COLUMNS as usize]; ROWS as usize];
    let mut queue = VecDeque::from([(start, None)]);
    while let Some((tile, first)) = queue.pop_front() {
        for i in 0..DIRECTIONS.len() {
            // Try the current direction first, so that equal ways have few turns.
            let direction = DIRECTIONS[(direction_index(facing) + i) % DIRECTIONS.len()];
            let next = tile.step(direction);
            if next == start || !map.walkable(next) {
                continue;
            }
            let seen = &mut origin[next.y as usize][next.x as usize];
            if seen.is_some() {
                continue;
            }
            let goal = goals.contains(&next);
            // Nobody walks through chairs.
            if !goal && map.is_seat(next) {
                continue;
            }
            let first = first.unwrap_or(direction);
            if goal {
                return Some(first);
            }
            *seen = Some(first);
            queue.push_back((next, Some(first)));
        }
    }
    None
}
