//! The room: tiles, props, and the places where employees stand.

use office_core::agent::{DESK_COUNT, Desk};
use office_core::ids::MachineId;
use office_core::machine::{Bay, Facing, Footprint, Inspector, MachineView, Spot};

pub const TILE: i32 = 32;
pub const COLUMNS: i32 = 30;
pub const ROWS: i32 = 16;
pub const WALL_ROWS: i32 = 2;
/// The size of the room in room pixels.
pub const WIDTH: i32 = COLUMNS * TILE;
pub const HEIGHT: i32 = ROWS * TILE;
pub const DESKS: usize = DESK_COUNT as usize;

/// The order of the rows of an employee sheet.
pub const DIRECTIONS: [Facing; 4] = [Facing::Down, Facing::Left, Facing::Right, Facing::Up];

/// The place of a direction in `DIRECTIONS`.
pub const fn direction_index(facing: Facing) -> usize {
    match facing {
        Facing::Down => 0,
        Facing::Left => 1,
        Facing::Right => 2,
        Facing::Up => 3,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
}

impl Tile {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub const fn step(self, facing: Facing) -> Self {
        let (x, y) = offset(facing);
        Self::new(self.x + x, self.y + y)
    }
}

/// One step in a direction.
pub const fn offset(facing: Facing) -> (i32, i32) {
    match facing {
        Facing::Down => (0, 1),
        Facing::Left => (-1, 0),
        Facing::Right => (1, 0),
        Facing::Up => (0, -1),
    }
}

/// A rectangle of tiles or of pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub const fn contains(self, tile: Tile) -> bool {
        tile.x >= self.x
            && tile.x < self.x + self.width
            && tile.y >= self.y
            && tile.y < self.y + self.height
    }

    pub fn contains_point(self, x: f32, y: f32) -> bool {
        x >= self.x as f32
            && x < (self.x + self.width) as f32
            && y >= self.y as f32
            && y < (self.y + self.height) as f32
    }

    /// An area of tiles in room pixels.
    pub const fn pixels(self) -> Self {
        Self::new(
            self.x * TILE,
            self.y * TILE,
            self.width * TILE,
            self.height * TILE,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropKind {
    Desk(Desk),
    Whiteboard,
    ServerRack,
    Printer,
    WaterDispenser,
    Elevator,
    Sofa,
    CoffeeTable,
    Plant,
    Lamp,
    Window,
    Clock,
    /// The tickets, the mail or an external machine, in a bay.
    Machine(MachineId, Bay),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prop {
    pub kind: PropKind,
    /// The tiles that the image covers. The image can be higher than the base.
    pub sprite: Area,
    /// The tiles that block the way. Props on the wall have none.
    pub base: Option<Area>,
}

impl Prop {
    fn wall(kind: PropKind, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            kind,
            sprite: Area::new(x, y, width, height),
            base: None,
        }
    }

    /// A standing prop is two tiles high and blocks its bottom row.
    fn floor(kind: PropKind, x: i32, y: i32, width: i32) -> Self {
        Self {
            kind,
            sprite: Area::new(x, y - 1, width, 2),
            base: Some(Area::new(x, y, width, 1)),
        }
    }
}

/// Places where an employee stands or sits to use a part of the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    /// Spot i is the seat of desk i + 1.
    Desks,
    Whiteboard,
    ServerRack,
    Printer,
    /// Spot i belongs to the employee of desk i + 1, so all can be idle at the same time.
    Lounge,
    /// Seats for sleeping employees. The tile is the one in front of the sofa.
    Sofa,
    CoffeeTable,
    Entrance,
    Bay(Bay),
}

impl Zone {
    pub fn all() -> impl Iterator<Item = Self> {
        [
            Self::Desks,
            Self::Whiteboard,
            Self::ServerRack,
            Self::Printer,
            Self::Lounge,
            Self::Sofa,
            Self::CoffeeTable,
            Self::Entrance,
        ]
        .into_iter()
        .chain(Bay::all().map(Self::Bay))
    }
}

/// The positions of the fixed parts of a room.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The left tile and the row of each desk base. The seat is below its middle tile.
    pub desks: [Tile; DESKS],
    pub printer: Tile,
    pub server_rack: Tile,
    pub water: Tile,
    pub sofa: Tile,
    pub coffee_table: Tile,
    pub lamps: Vec<Tile>,
    pub plants: Vec<Tile>,
    pub lounge: [Spot; DESKS],
    pub coffee: [Spot; DESKS],
    pub work_rugs: [Area; 2],
    pub lounge_rug: Area,
}

impl Plan {
    /// The room of version 2.
    pub fn office() -> Self {
        use Facing::{Down, Left, Right, Up};
        Self {
            desks: [
                Tile::new(1, 4),
                Tile::new(6, 4),
                Tile::new(11, 4),
                Tile::new(16, 4),
                Tile::new(1, 8),
                Tile::new(6, 8),
                Tile::new(11, 8),
                Tile::new(16, 8),
            ],
            printer: Tile::new(21, 2),
            server_rack: Tile::new(27, 2),
            water: Tile::new(22, 5),
            sofa: Tile::new(24, 5),
            coffee_table: Tile::new(25, 8),
            lamps: vec![Tile::new(28, 5), Tile::new(0, 14)],
            plants: vec![Tile::new(0, 2), Tile::new(29, 14)],
            lounge: [
                Spot::new(22, 6, Up),
                Spot::new(23, 8, Right),
                Spot::new(28, 8, Left),
                Spot::new(25, 10, Up),
                Spot::new(26, 6, Down),
                Spot::new(24, 6, Down),
                Spot::new(28, 6, Left),
                Spot::new(27, 10, Up),
            ],
            coffee: [
                Spot::new(25, 7, Down),
                Spot::new(26, 9, Up),
                Spot::new(24, 8, Right),
                Spot::new(27, 8, Left),
                Spot::new(26, 7, Down),
                Spot::new(25, 9, Up),
                Spot::new(24, 9, Right),
                Spot::new(27, 9, Left),
            ],
            work_rugs: [Area::new(0, 3, 20, 4), Area::new(0, 7, 20, 4)],
            lounge_rug: Area::new(22, 6, 7, 5),
        }
    }
}

const WHITEBOARD_SPOTS: [Spot; 4] = [
    Spot::new(9, 2, Facing::Up),
    Spot::new(10, 2, Facing::Up),
    Spot::new(8, 2, Facing::Up),
    Spot::new(11, 2, Facing::Up),
];
const ENTRANCE_SPOTS: [Spot; 2] = [
    Spot::new(15, 2, Facing::Down),
    Spot::new(16, 2, Facing::Down),
];
const SOFA_WIDTH: i32 = 3;
const BAY_SPRITE_WIDTH: i32 = 2;

fn spot(tile: Tile, facing: Facing) -> Spot {
    // The room is smaller than 256 tiles.
    Spot::new(tile.x as u8, tile.y as u8, facing)
}

pub const fn spot_tile(spot: Spot) -> Tile {
    Tile::new(spot.x as i32, spot.y as i32)
}

fn footprint_area(area: Footprint) -> Area {
    Area::new(
        area.x.into(),
        area.y.into(),
        area.width.into(),
        area.height.into(),
    )
}

/// The tiles that stop the way.
type Blocked = [[bool; COLUMNS as usize]; ROWS as usize];

#[derive(Clone, Debug)]
pub struct RoomMap {
    /// In the order of the bottom of the image, so later props are in front.
    props: Vec<Prop>,
    blocked: Blocked,
    desks: [Spot; DESKS],
    lounge: [Spot; DESKS],
    sofa: Vec<Spot>,
    coffee: Vec<Spot>,
    whiteboard: Vec<Spot>,
    printer: Vec<Spot>,
    server_rack: Vec<Spot>,
    bays: Vec<(MachineId, Bay, Vec<Spot>)>,
    pub work_rugs: [Area; 2],
    pub lounge_rug: Area,
}

impl RoomMap {
    /// The room of a floor with its machines. The fixed machines also say where to stand.
    pub fn office(machines: &[MachineView]) -> Self {
        Self::new(&Plan::office(), machines)
    }

    pub fn new(plan: &Plan, machines: &[MachineView]) -> Self {
        let seat = |desk: Tile| spot(Tile::new(desk.x + 1, desk.y + 1), Facing::Up);
        let pair = |base: Tile| {
            vec![
                spot(Tile::new(base.x, base.y + 1), Facing::Up),
                spot(Tile::new(base.x + 1, base.y + 1), Facing::Up),
            ]
        };
        let mut map = Self {
            props: fixed_props(plan),
            blocked: [[false; COLUMNS as usize]; ROWS as usize],
            desks: plan.desks.map(seat),
            lounge: plan.lounge,
            sofa: (0..SOFA_WIDTH)
                .map(|x| spot(Tile::new(plan.sofa.x + x, plan.sofa.y + 1), Facing::Down))
                .collect(),
            coffee: plan.coffee.to_vec(),
            whiteboard: WHITEBOARD_SPOTS.to_vec(),
            printer: pair(plan.printer),
            server_rack: pair(plan.server_rack),
            bays: Vec::new(),
            work_rugs: plan.work_rugs,
            lounge_rug: plan.lounge_rug,
        };
        for machine in machines {
            match machine.inspector {
                Inspector::Whiteboard => map.whiteboard = machine.spots.clone(),
                Inspector::Printer => map.printer = machine.spots.clone(),
                Inspector::ServerRack => map.server_rack = machine.spots.clone(),
                Inspector::CoffeeTable => map.coffee = machine.spots.clone(),
                Inspector::Tickets | Inspector::Mail | Inspector::Generic => {
                    map.add_machine(machine)
                }
            }
        }
        map.props.sort_by_key(|prop| prop.sprite.bottom());
        for prop in &map.props {
            let Some(base) = prop.base else { continue };
            for y in base.y..base.bottom() {
                for x in base.x..base.x + base.width {
                    map.blocked[y as usize][x as usize] = true;
                }
            }
        }
        map
    }

    fn add_machine(&mut self, machine: &MachineView) {
        // The machine module checks that each of these machines has its own bay.
        let Some(bay) = Bay::all().find(|bay| bay.footprint() == machine.footprint) else {
            return;
        };
        let base = footprint_area(machine.footprint);
        self.props.push(Prop {
            kind: PropKind::Machine(machine.id.clone(), bay),
            sprite: Area::new(base.x, base.y - 1, BAY_SPRITE_WIDTH, 2),
            base: Some(base),
        });
        self.bays
            .push((machine.id.clone(), bay, machine.spots.clone()));
    }

    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    pub fn bay_of(&self, machine: &MachineId) -> Option<Bay> {
        let found = self.bays.iter().find(|(id, _, _)| id == machine);
        found.map(|(_, bay, _)| *bay)
    }

    /// The machine in a bay, if the floor has it.
    pub fn machine_in(&self, bay: Bay) -> Option<&Prop> {
        let mut props = self.props.iter();
        props.find(|prop| matches!(prop.kind, PropKind::Machine(_, known) if known == bay))
    }

    /// An empty bay has no spots.
    pub fn spots(&self, zone: Zone) -> &[Spot] {
        match zone {
            Zone::Desks => &self.desks,
            Zone::Whiteboard => &self.whiteboard,
            Zone::ServerRack => &self.server_rack,
            Zone::Printer => &self.printer,
            Zone::Lounge => &self.lounge,
            Zone::Sofa => &self.sofa,
            Zone::CoffeeTable => &self.coffee,
            Zone::Entrance => &ENTRANCE_SPOTS,
            Zone::Bay(bay) => self
                .bays
                .iter()
                .find(|(_, known, _)| *known == bay)
                .map_or(&[], |(_, _, spots)| spots),
        }
    }

    pub fn seat(&self, desk: Desk) -> Spot {
        self.desks[desk_index(desk)]
    }

    pub fn is_seat(&self, tile: Tile) -> bool {
        self.desks.iter().any(|seat| spot_tile(*seat) == tile)
    }

    pub fn walkable(&self, tile: Tile) -> bool {
        let ground = Area::new(0, WALL_ROWS, COLUMNS, ROWS - WALL_ROWS);
        ground.contains(tile) && !self.blocked[tile.y as usize][tile.x as usize]
    }

    /// The front prop on a tile.
    pub fn prop_at(&self, tile: Tile) -> Option<&Prop> {
        self.props
            .iter()
            .rev()
            .find(|prop| prop.sprite.contains(tile))
    }
}

pub fn desk_index(desk: Desk) -> usize {
    usize::from(desk.get()) - 1
}

fn fixed_props(plan: &Plan) -> Vec<Prop> {
    let mut props = vec![
        Prop::wall(PropKind::Clock, 13, 0, 1, 1),
        Prop::wall(PropKind::Window, 2, 0, 2, 2),
        Prop::wall(PropKind::Window, 5, 0, 2, 2),
        Prop::wall(PropKind::Whiteboard, 8, 0, 4, 2),
        Prop::wall(PropKind::Elevator, 15, 0, 2, 2),
        Prop::wall(PropKind::Window, 18, 0, 2, 2),
        Prop::wall(PropKind::Window, 24, 0, 2, 2),
        Prop::floor(PropKind::Printer, plan.printer.x, plan.printer.y, 2),
        Prop::floor(
            PropKind::ServerRack,
            plan.server_rack.x,
            plan.server_rack.y,
            2,
        ),
        Prop::floor(PropKind::WaterDispenser, plan.water.x, plan.water.y, 1),
        Prop::floor(PropKind::Sofa, plan.sofa.x, plan.sofa.y, SOFA_WIDTH),
    ];
    let table = Area::new(plan.coffee_table.x, plan.coffee_table.y, 2, 1);
    props.push(Prop {
        kind: PropKind::CoffeeTable,
        sprite: table,
        base: Some(table),
    });
    let single = |kind: PropKind| move |tile: &Tile| Prop::floor(kind.clone(), tile.x, tile.y, 1);
    props.extend(plan.lamps.iter().map(single(PropKind::Lamp)));
    props.extend(plan.plants.iter().map(single(PropKind::Plant)));
    let desks = Desk::all().zip(&plan.desks);
    props.extend(desks.map(|(desk, tile)| Prop::floor(PropKind::Desk(desk), tile.x, tile.y, 3)));
    props
}

/// The place of the room in the window. The room is in the center and uses the largest whole scale
/// that fits. A window that is smaller than the room shows the center of the room at scale 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub scale: i32,
    pub x: i32,
    pub y: i32,
}

impl View {
    pub fn fit(width: i32, height: i32) -> Self {
        let scale = (width / WIDTH).min(height / HEIGHT).max(1);
        Self {
            scale,
            x: (width - WIDTH * scale) / 2,
            y: (height - HEIGHT * scale) / 2,
        }
    }

    /// An area in room pixels on the screen.
    pub const fn screen(self, room: Area) -> Area {
        Area::new(
            self.x + room.x * self.scale,
            self.y + room.y * self.scale,
            room.width * self.scale,
            room.height * self.scale,
        )
    }

    /// A screen point in room pixels. `None` outside the room.
    pub fn point(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let scale = self.scale as f32;
        let (x, y) = ((x - self.x as f32) / scale, (y - self.y as f32) / scale);
        let inside = x >= 0.0 && y >= 0.0 && x < WIDTH as f32 && y < HEIGHT as f32;
        inside.then_some((x, y))
    }

    pub fn tile(self, x: f32, y: f32) -> Option<Tile> {
        let (x, y) = self.point(x, y)?;
        Some(Tile::new(x as i32 / TILE, y as i32 / TILE))
    }
}
