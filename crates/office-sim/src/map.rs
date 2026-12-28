//! The room: tiles, props, and the places where employees stand.

use office_core::agent::{DESK_COUNT, Desk};
use office_core::ids::{FloorId, MachineId};
use office_core::machine::{Bay, Facing, MachineView, Spot};

use crate::plan::{Place, Plan, Rug, Seat, Side};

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

    pub const fn tile(tile: Tile) -> Self {
        Self::new(tile.x, tile.y, 1, 1)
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

    pub const fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.bottom()
            && other.y < self.bottom()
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

/// The side of a sofa that the user sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SofaSide {
    Front,
    Back,
}

/// The parts of a wall in the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Picture {
    Planet,
    Mountain,
    Cat,
    Rocket,
    /// Three pictures above a small shelf.
    Shelf,
}

/// The desk between the tickets and the mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Counter {
    Trays,
    Bell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Beanbag {
    Blue,
    Yellow,
}

/// What hangs above a kitchenette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cupboard {
    Wall,
    /// There is a window.
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropKind {
    Desk(Desk),
    Whiteboard,
    ServerRack,
    Printer,
    /// The user sees the usage of the models on it.
    Tv,
    GitStation,
    WaterDispenser,
    Fridge,
    Kitchenette(Cupboard),
    SnackMachine,
    Table,
    Elevator,
    Sofa(SofaSide),
    Beanbag(Beanbag),
    CoffeeTable,
    Counter(Counter),
    Bookshelf,
    Planter,
    Plant,
    Lamp,
    Window,
    Clock,
    Dartboard,
    Picture(Picture),
    /// It is a part of the building, so it has no name.
    Partition(Panel),
    /// The tickets, the mail or an external machine, in a bay.
    Machine(MachineId, Bay),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prop {
    pub kind: PropKind,
    /// The place of the image in room pixels. It can be higher than the base.
    pub sprite: Area,
    /// The tiles that block the way. Props on the wall have none.
    pub base: Option<Area>,
}

impl Prop {
    pub fn wall(kind: PropKind, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            kind,
            sprite: Area::new(x, y, width, height).pixels(),
            base: None,
        }
    }

    /// A standing prop is two tiles high and blocks its bottom row.
    pub fn floor(kind: PropKind, x: i32, y: i32, width: i32) -> Self {
        Self {
            kind,
            sprite: Area::new(x, y - 1, width, 2).pixels(),
            base: Some(Area::new(x, y, width, 1)),
        }
    }

    /// A prop that is as high as its base.
    pub fn low(kind: PropKind, x: i32, y: i32, width: i32) -> Self {
        let base = Area::new(x, y, width, 1);
        Self {
            kind,
            sprite: base.pixels(),
            base: Some(base),
        }
    }

    /// The tiles of the base in room pixels. A prop on the wall has its image.
    pub fn foot(&self) -> Area {
        self.base.map_or(self.sprite, Area::pixels)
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
    /// Seats for sleeping employees, on a sofa or on a beanbag. The tile of a sofa is the one in front of it.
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

pub const fn spot_tile(spot: Spot) -> Tile {
    Tile::new(spot.x as i32, spot.y as i32)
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
    seats: Vec<Seat>,
    /// The spots of the seats.
    sofa: Vec<Spot>,
    coffee: Vec<Spot>,
    whiteboard: Vec<Spot>,
    printer: Vec<Spot>,
    server_rack: Vec<Spot>,
    entrance: Vec<Spot>,
    bays: Vec<(MachineId, Bay, Side, [Spot; 2])>,
    pub rugs: Vec<(Rug, Area)>,
}

impl RoomMap {
    /// The room of a floor with its machines.
    pub fn office(floor: FloorId, machines: &[MachineView]) -> Self {
        Self::new(Plan::floor(floor), machines)
    }

    pub fn new(plan: Plan, machines: &[MachineView]) -> Self {
        let mut map = Self {
            props: plan.props,
            blocked: [[false; COLUMNS as usize]; ROWS as usize],
            desks: plan.desks,
            lounge: plan.lounge,
            sofa: plan.seats.iter().map(|seat| seat.spot).collect(),
            seats: plan.seats,
            coffee: plan.coffee,
            whiteboard: plan.whiteboard,
            printer: plan.printer,
            server_rack: plan.server_rack,
            entrance: plan.entrance,
            bays: Vec::new(),
            rugs: plan.rugs,
        };
        let mut used = Vec::new();
        for machine in machines {
            if let Some(bay) = machine.bay {
                let place = plan.bays[usize::from(bay.get()) - 1];
                map.add_machine(&machine.id, bay, place);
                used.push(place);
            }
        }
        // A machine takes the place of the furniture that stands there or in front of it.
        map.props.extend(plan.spare.into_iter().filter(|prop| {
            let is_free = |tile: Tile| prop.base.is_none_or(|base| !base.contains(tile));
            used.iter().all(|place| {
                prop.base.is_none_or(|base| !base.overlaps(place.area()))
                    && place.spots().map(spot_tile).into_iter().all(is_free)
            })
        }));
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

    fn add_machine(&mut self, machine: &MachineId, bay: Bay, place: Place) {
        let Area { x, y, width, .. } = place.area();
        let kind = PropKind::Machine(machine.clone(), bay);
        self.props.push(Prop::floor(kind, x, y, width));
        let mut spots = place.spots();
        if matches!(bay, Bay::TICKETS | Bay::MAIL) {
            // An employee at the left place covers the number of the machine.
            spots.reverse();
        }
        self.bays.push((machine.clone(), bay, place.side, spots));
    }

    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    pub fn bay_of(&self, machine: &MachineId) -> Option<Bay> {
        let found = self.bays.iter().find(|(id, ..)| id == machine);
        found.map(|(_, bay, ..)| *bay)
    }

    /// The machine in a bay, if the floor has it.
    pub fn machine_in(&self, bay: Bay) -> Option<&Prop> {
        let mut props = self.props.iter();
        props.find(|prop| matches!(prop.kind, PropKind::Machine(_, known) if known == bay))
    }

    /// The employees stand between the two rows of this machine.
    pub fn is_used_from_behind(&self, bay: Bay) -> bool {
        self.bays
            .iter()
            .any(|(_, known, side, _)| *known == bay && *side == Side::Behind)
    }

    /// An employee stands on this tile when it uses a machine from behind.
    pub fn is_behind_machine(&self, tile: Tile) -> bool {
        self.bays.iter().any(|(_, _, side, spots)| {
            *side == Side::Behind && spots.iter().any(|spot| spot_tile(*spot) == tile)
        })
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
            Zone::Entrance => &self.entrance,
            Zone::Bay(bay) => self
                .bays
                .iter()
                .find(|(_, known, ..)| *known == bay)
                .map_or(&[], |(.., spots)| spots),
        }
    }

    /// The seats of `Zone::Sofa`.
    pub fn seats(&self) -> &[Seat] {
        &self.seats
    }

    pub fn seat(&self, desk: Desk) -> Spot {
        self.desks[desk_index(desk)]
    }

    /// Nobody walks through a chair or a beanbag.
    pub fn is_seat(&self, tile: Tile) -> bool {
        let bag = |prop: &Prop| {
            matches!(prop.kind, PropKind::Beanbag(_)) && prop.sprite == Area::tile(tile).pixels()
        };
        self.desks.iter().any(|seat| spot_tile(*seat) == tile) || self.props.iter().any(bag)
    }

    pub fn walkable(&self, tile: Tile) -> bool {
        let ground = Area::new(0, WALL_ROWS, COLUMNS, ROWS - WALL_ROWS);
        ground.contains(tile) && !self.blocked[tile.y as usize][tile.x as usize]
    }

    /// The front prop at a point in room pixels.
    pub fn prop_at(&self, x: f32, y: f32) -> Option<&Prop> {
        self.props
            .iter()
            .rev()
            .find(|prop| prop.sprite.contains_point(x, y))
    }
}

pub fn desk_index(desk: Desk) -> usize {
    usize::from(desk.get()) - 1
}

/// The place of the room in the window. The room is in the center and uses the largest whole scale
/// that fits. A window that is smaller than the room shows a part of it at scale 1, first the center.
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

    /// Move the room in the window. An edge of the room never comes into the window, and a room that
    /// fits stays in the center.
    #[must_use]
    pub fn moved(self, width: i32, height: i32, x: i32, y: i32) -> Self {
        let place = |center: i32, by: i32, window: i32, room: i32| {
            if room > window {
                (center + by).clamp(window - room, 0)
            } else {
                center
            }
        };
        Self {
            scale: self.scale,
            x: place(self.x, x, width, WIDTH * self.scale),
            y: place(self.y, y, height, HEIGHT * self.scale),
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
}
