//! The furniture of the rooms. There are five of them, and the floors use them in turn.

use Facing::{Down, Left, Right, Up};
use office_core::agent::Desk;
use office_core::ids::FloorId;
use office_core::machine::{Bay, Facing, Spot};

use crate::map::{
    Area, Beanbag, Counter, Cupboard, DESKS, Panel, Picture, Prop, PropKind, SofaSide, TILE, Tile,
};

const DESK_WIDTH: i32 = 3;
const TABLE_WIDTH: i32 = 2;
/// The width of a machine, and of most furniture that people use.
const MACHINE_WIDTH: i32 = 2;
/// An employee on a sofa that shows its front is above the tile before it, in room pixels.
const FRONT_RISE: i32 = 34;
/// The back of the sofa covers the legs.
const BACK_RISE: i32 = -5;
const BEANBAG_RISE: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rug {
    Work,
    Lounge,
    Mail,
    Machines,
    Kitchen,
}

/// A seat for a sleeping employee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub spot: Spot,
    /// How far the employee is above its tile, in room pixels.
    pub rise: i32,
}

/// Where the employees stand at a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// They look at the machine, and the user sees their backs.
    Front,
    /// They look at the user, and the machine covers their feet.
    Behind,
}

/// A place for a machine that two employees can use at the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The left tile of the base.
    pub base: Tile,
    pub side: Side,
}

impl Place {
    pub const fn new(x: i32, y: i32, side: Side) -> Self {
        Self {
            base: Tile::new(x, y),
            side,
        }
    }

    pub const fn area(self) -> Area {
        Area::new(self.base.x, self.base.y, MACHINE_WIDTH, 1)
    }

    /// From left to right.
    pub fn spots(self) -> [Spot; 2] {
        let Tile { x, y } = self.base;
        match self.side {
            Side::Front => [spot(x, y + 1, Up), spot(x + 1, y + 1, Up)],
            Side::Behind => [spot(x, y - 1, Down), spot(x + 1, y - 1, Down)],
        }
    }
}

/// The furniture of a room, and where the employees use it.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The later one of two props is in front if they end at the same line.
    pub props: Vec<Prop>,
    /// It stands at the places for the machines of the project while they are free.
    pub spare: Vec<Prop>,
    pub rugs: Vec<(Rug, Area)>,
    /// The seat of each desk.
    pub desks: [Spot; DESKS],
    pub lounge: [Spot; DESKS],
    pub seats: Vec<Seat>,
    pub coffee: Vec<Spot>,
    pub whiteboard: Vec<Spot>,
    pub printer: Vec<Spot>,
    pub server_rack: Vec<Spot>,
    pub entrance: Vec<Spot>,
    /// The places of the bays, in the order of their numbers.
    pub bays: [Place; Bay::COUNT],
}

fn spot(x: i32, y: i32, facing: Facing) -> Spot {
    // The room is smaller than 256 tiles.
    Spot::new(x as u8, y as u8, facing)
}

fn row(x: i32, y: i32, width: i32, facing: Facing) -> impl Iterator<Item = Spot> {
    (x..x + width).map(move |x| spot(x, y, facing))
}

/// Four columns of two rows, or two columns of four rows. The numbers go from left to right.
fn grid<const C: usize, const R: usize>(columns: [i32; C], rows: [i32; R]) -> [Tile; DESKS] {
    const { assert!(C * R == DESKS) };
    std::array::from_fn(|i| Tile::new(columns[i % C], rows[i / C]))
}

/// The desks of version 1 and of the rooms with four columns.
const DESK_COLUMNS: [i32; 4] = [1, 6, 11, 16];

impl Plan {
    /// `desks` are the left tiles of the desks. The seat is below the middle tile.
    pub fn new(desks: [Tile; DESKS], lounge: [Spot; DESKS], bays: [Place; Bay::COUNT]) -> Self {
        let desk =
            |(desk, tile): (Desk, Tile)| Prop::floor(PropKind::Desk(desk), tile.x, tile.y, 3);
        Self {
            props: Desk::all().zip(desks).map(desk).collect(),
            spare: Vec::new(),
            rugs: Vec::new(),
            desks: desks.map(|tile| spot(tile.x + DESK_WIDTH / 2, tile.y + 1, Up)),
            lounge,
            seats: Vec::new(),
            coffee: Vec::new(),
            whiteboard: Vec::new(),
            printer: Vec::new(),
            server_rack: Vec::new(),
            entrance: Vec::new(),
            bays,
        }
    }

    /// The room of a floor.
    pub fn floor(floor: FloorId) -> Self {
        const ROOMS: [fn() -> Plan; 5] = [
            Plan::studio,
            Plan::plaza,
            Plan::reception,
            Plan::front_desk,
            Plan::alcoves,
        ];
        ROOMS[(floor.get() as usize - 1) % ROOMS.len()]()
    }

    pub fn rug(&mut self, rug: Rug, x: i32, y: i32, width: i32, height: i32) {
        self.rugs.push((rug, Area::new(x, y, width, height)));
    }

    pub fn wall(&mut self, kind: PropKind, x: i32, width: i32, height: i32) {
        self.props.push(Prop::wall(kind, x, 0, width, height));
    }

    fn windows(&mut self, columns: &[i32]) {
        for x in columns {
            self.wall(PropKind::Window, *x, 2, 2);
        }
    }

    pub fn stand(&mut self, kind: PropKind, x: i32, y: i32, width: i32) {
        self.props.push(Prop::floor(kind, x, y, width));
    }

    /// It has only the height of its base.
    fn low(&mut self, kind: PropKind, x: i32, y: i32, width: i32) {
        self.props.push(Prop::low(kind, x, y, width));
    }

    pub fn whiteboard(&mut self, x: i32) {
        self.wall(PropKind::Whiteboard, x, 4, 2);
        // The middle is best.
        self.whiteboard = [1, 2, 0, 3].map(|i| spot(x + i, 2, Up)).into();
    }

    pub fn elevator(&mut self, x: i32) {
        self.wall(PropKind::Elevator, x, 2, 2);
        self.entrance = row(x, 2, 2, Down).collect();
    }

    pub fn printer(&mut self, x: i32, y: i32) {
        self.stand(PropKind::Printer, x, y, MACHINE_WIDTH);
        self.printer = row(x, y + 1, MACHINE_WIDTH, Up).collect();
    }

    pub fn server_rack(&mut self, x: i32, y: i32) {
        self.stand(PropKind::ServerRack, x, y, MACHINE_WIDTH);
        self.server_rack = row(x, y + 1, MACHINE_WIDTH, Up).collect();
    }

    pub fn coffee_table(&mut self, x: i32, y: i32) {
        self.low(PropKind::CoffeeTable, x, y, TABLE_WIDTH);
        self.coffee = vec![
            spot(x, y - 1, Down),
            spot(x + 1, y + 1, Up),
            spot(x - 1, y, Right),
            spot(x + 2, y, Left),
            spot(x + 1, y - 1, Down),
            spot(x, y + 1, Up),
            spot(x - 1, y + 1, Right),
            spot(x + 2, y + 1, Left),
        ];
    }

    fn seat(&mut self, x: i32, y: i32, facing: Facing, rise: i32) {
        let spot = spot(x, y, facing);
        self.seats.push(Seat { spot, rise });
    }

    pub fn sofa(&mut self, x: i32, y: i32) {
        self.stand(PropKind::Sofa(SofaSide::Front), x, y, 3);
        for x in x..x + 3 {
            self.seat(x, y + 1, Down, FRONT_RISE);
        }
    }

    /// A sofa before a TV. The user sees its back.
    fn sofa_back(&mut self, x: i32, y: i32, width: i32) {
        self.stand(PropKind::Sofa(SofaSide::Back), x, y, width);
        for x in x..x + width {
            self.seat(x, y - 1, Up, BACK_RISE);
        }
    }

    /// Employees can sleep on it.
    fn beanbag_seat(&mut self, color: Beanbag, x: i32, y: i32) {
        self.props.push(Prop {
            base: None,
            ..Prop::low(PropKind::Beanbag(color), x, y, 1)
        });
        self.seat(x, y, Up, BEANBAG_RISE);
    }

    /// It hangs on the wall above its cabinet, which blocks the way.
    fn tv(&mut self, x: i32, y: i32, width: i32) {
        self.props.push(Prop {
            kind: PropKind::Tv,
            sprite: Area::new(x, y - 2, width, 3).pixels(),
            base: Some(Area::new(x, y, width, 1)),
        });
    }

    /// A wall in the room, two tiles high. Things on it must come later.
    fn partition(&mut self, left: i32, right: i32, y: i32) {
        for x in left..=right {
            let panel = if x == left {
                Panel::Left
            } else if x == right {
                Panel::Right
            } else {
                Panel::Middle
            };
            let area = Area::new(x, y, 1, 2);
            self.props.push(Prop {
                kind: PropKind::Partition(panel),
                sprite: area.pixels(),
                base: Some(area),
            });
        }
    }

    fn picture(&mut self, picture: Picture, x: i32, y: i32) {
        let width = if picture == Picture::Shelf { 4 } else { 1 };
        let kind = PropKind::Picture(picture);
        self.props.push(Prop::wall(kind, x, y, width, 2));
    }

    fn kitchen(&mut self, cupboard: Cupboard, x: i32, y: i32) {
        self.stand(PropKind::Kitchenette(cupboard), x, y, 3);
    }

    fn one(&mut self, kind: PropKind, tiles: &[(i32, i32)]) {
        for (x, y) in tiles {
            self.stand(kind.clone(), *x, *y, 1);
        }
    }

    fn two(&mut self, kind: PropKind, x: i32, y: i32) {
        self.stand(kind, x, y, 2);
    }

    /// Desks in two columns, the machines in the middle, and a break room on the right.
    fn studio() -> Self {
        let lounge = [
            spot(18, 10, Right),
            spot(19, 10, Right),
            spot(23, 10, Left),
            spot(24, 13, Left),
            spot(18, 12, Right),
            spot(24, 12, Left),
            spot(19, 13, Right),
            spot(23, 13, Left),
        ];
        let bays = [
            Place::new(26, 2, Side::Front),
            Place::new(28, 2, Side::Front),
            Place::new(12, 10, Side::Front),
            Place::new(15, 10, Side::Front),
            Place::new(12, 13, Side::Behind),
            Place::new(15, 13, Side::Behind),
        ];
        let mut plan = Self::new(grid([2, 7], [4, 7, 10, 13]), lounge, bays);
        plan.rug(Rug::Work, 1, 3, 10, 13);
        plan.rug(Rug::Machines, 12, 9, 5, 5);
        plan.rug(Rug::Machines, 19, 2, 4, 3);
        plan.rug(Rug::Mail, 26, 2, 4, 3);
        plan.rug(Rug::Lounge, 18, 9, 7, 5);
        plan.rug(Rug::Kitchen, 25, 9, 5, 5);

        plan.windows(&[1, 11, 17]);
        // The last window is between two tiles, in the middle of its free wall.
        let mut window = Prop::wall(PropKind::Window, 23, 0, 2, 2);
        window.sprite.x += TILE / 2;
        plan.props.push(window);
        plan.wall(PropKind::Dartboard, 3, 1, 1);
        plan.whiteboard(6);
        plan.wall(PropKind::Clock, 13, 1, 1);
        plan.elevator(14);
        plan.printer(4, 2);
        plan.server_rack(19, 2);
        plan.two(PropKind::GitStation, 21, 2);
        plan.one(PropKind::Plant, &[(0, 2), (13, 2), (0, 15), (18, 14)]);
        plan.one(PropKind::Lamp, &[(0, 9), (18, 9)]);

        plan.partition(18, 29, 7);
        plan.picture(Picture::Planet, 19, 7);
        plan.picture(Picture::Cat, 23, 7);
        plan.tv(20, 9, 3);
        plan.coffee_table(20, 11);
        plan.sofa_back(20, 13, 3);
        plan.one(PropKind::SnackMachine, &[(24, 9)]);
        plan.one(PropKind::WaterDispenser, &[(25, 9)]);
        plan.one(PropKind::Fridge, &[(26, 9)]);
        plan.kitchen(Cupboard::Wall, 27, 9);
        plan.low(PropKind::Table, 27, 12, 1);

        plan.spare = vec![
            Prop::floor(PropKind::Bookshelf, 12, 10, 2),
            Prop::floor(PropKind::Planter, 15, 10, 2),
            Prop::low(PropKind::Beanbag(Beanbag::Blue), 13, 12, 1),
            Prop::low(PropKind::Beanbag(Beanbag::Yellow), 15, 12, 1),
        ];
        plan
    }

    /// The lounge in the middle, and the same desks on both sides.
    fn plaza() -> Self {
        let lounge = [
            spot(12, 7, Right),
            spot(17, 7, Left),
            spot(11, 8, Right),
            spot(18, 8, Left),
            spot(12, 9, Right),
            spot(17, 9, Left),
            spot(11, 10, Right),
            spot(18, 10, Left),
        ];
        let bays = [
            Place::new(0, 13, Side::Front),
            Place::new(4, 13, Side::Front),
            Place::new(11, 2, Side::Front),
            Place::new(17, 2, Side::Front),
            Place::new(21, 13, Side::Front),
            Place::new(27, 13, Side::Front),
        ];
        // The desks 1 to 4 are on the left.
        let tile = |i: usize| {
            let x = [1, 6, 21, 26][i % 2 + i / 4 * 2];
            Tile::new(x, [4, 8][i / 2 % 2])
        };
        let mut plan = Self::new(std::array::from_fn(tile), lounge, bays);
        for x in [0, 20] {
            plan.rug(Rug::Work, x, 3, 10, 4);
            plan.rug(Rug::Work, x, 7, 10, 4);
        }
        plan.rug(Rug::Lounge, 11, 6, 8, 5);
        plan.rug(Rug::Mail, 0, 13, 6, 3);
        plan.rug(Rug::Machines, 6, 13, 3, 3);
        plan.rug(Rug::Machines, 21, 13, 9, 3);
        plan.rug(Rug::Kitchen, 11, 14, 8, 2);

        plan.windows(&[1, 9, 19, 27]);
        plan.whiteboard(4);
        plan.wall(PropKind::Clock, 12, 1, 1);
        plan.elevator(14);
        plan.wall(PropKind::Dartboard, 17, 1, 1);
        plan.picture(Picture::Shelf, 22, 0);
        plan.one(PropKind::Plant, &[(0, 2), (29, 2)]);

        plan.partition(11, 18, 4);
        plan.tv(13, 6, 4);
        plan.coffee_table(14, 8);
        plan.sofa_back(13, 10, 4);
        plan.one(PropKind::Plant, &[(11, 6), (18, 6)]);

        plan.partition(0, 8, 11);
        plan.two(PropKind::Counter(Counter::Trays), 2, 13);
        plan.two(PropKind::GitStation, 6, 13);
        plan.partition(21, 29, 11);
        plan.printer(23, 13);
        plan.server_rack(25, 13);
        plan.one(PropKind::Plant, &[(8, 13), (29, 13), (11, 14)]);

        plan.partition(11, 18, 12);
        plan.one(PropKind::WaterDispenser, &[(12, 14)]);
        plan.one(PropKind::Fridge, &[(13, 14)]);
        plan.kitchen(Cupboard::Wall, 14, 14);
        plan.one(PropKind::SnackMachine, &[(17, 14)]);
        plan.one(PropKind::Lamp, &[(18, 14)]);

        plan.spare = vec![
            Prop::floor(PropKind::Lamp, 11, 2, 1),
            Prop::floor(PropKind::Lamp, 18, 2, 1),
            Prop::floor(PropKind::Bookshelf, 21, 13, 2),
            Prop::floor(PropKind::Planter, 27, 13, 2),
        ];
        plan
    }

    /// The tickets and the mail are beside the elevator, and the break room is at the wall on the right.
    fn reception() -> Self {
        let lounge = [
            spot(20, 3, Right),
            spot(28, 4, Left),
            spot(25, 6, Left),
            spot(24, 5, Left),
            spot(24, 4, Left),
            spot(20, 6, Right),
            spot(24, 6, Left),
            spot(25, 4, Left),
        ];
        let bays = [
            Place::new(5, 2, Side::Front),
            Place::new(11, 2, Side::Front),
            Place::new(19, 15, Side::Behind),
            Place::new(22, 15, Side::Behind),
            Place::new(25, 15, Side::Behind),
            Place::new(28, 15, Side::Behind),
        ];
        let mut plan = Self::new(grid(DESK_COLUMNS, [6, 10]), lounge, bays);
        plan.rug(Rug::Mail, 4, 2, 10, 3);
        plan.rug(Rug::Work, 0, 5, 20, 4);
        plan.rug(Rug::Work, 0, 9, 20, 4);
        plan.rug(Rug::Lounge, 20, 2, 5, 5);
        plan.rug(Rug::Kitchen, 25, 2, 5, 5);
        plan.rug(Rug::Machines, 21, 10, 9, 3);
        plan.rug(Rug::Mail, 6, 13, 8, 3);

        plan.picture(Picture::Planet, 1, 0);
        plan.elevator(2);
        plan.wall(PropKind::Clock, 4, 1, 1);
        plan.windows(&[7, 9, 18, 28]);
        plan.wall(PropKind::Dartboard, 13, 1, 1);
        plan.whiteboard(14);
        plan.two(PropKind::Counter(Counter::Bell), 7, 2);
        plan.two(PropKind::Counter(Counter::Trays), 9, 2);
        plan.one(PropKind::Plant, &[(0, 2), (29, 10), (0, 15), (17, 15)]);

        plan.one(PropKind::Lamp, &[(20, 2), (6, 14), (13, 14)]);
        plan.tv(21, 2, 3);
        plan.coffee_table(21, 4);
        plan.sofa_back(21, 6, 3);
        plan.one(PropKind::SnackMachine, &[(24, 2)]);
        plan.one(PropKind::WaterDispenser, &[(25, 2)]);
        plan.one(PropKind::Fridge, &[(26, 2)]);
        plan.kitchen(Cupboard::None, 27, 2);
        plan.low(PropKind::Table, 27, 5, 1);

        plan.partition(21, 29, 8);
        plan.picture(Picture::Cat, 23, 8);
        plan.picture(Picture::Mountain, 26, 8);
        plan.printer(21, 10);
        plan.server_rack(24, 10);
        plan.two(PropKind::GitStation, 27, 10);

        for x in [1, 3, 15] {
            plan.two(PropKind::Planter, x, 15);
        }
        plan.two(PropKind::Bookshelf, 7, 14);
        plan.low(PropKind::Beanbag(Beanbag::Blue), 9, 14, 1);
        plan.low(PropKind::Beanbag(Beanbag::Yellow), 10, 14, 1);
        plan.two(PropKind::Bookshelf, 11, 14);
        plan.spare = vec![
            Prop::floor(PropKind::Planter, 20, 15, 2),
            Prop::floor(PropKind::Plant, 22, 15, 1),
            Prop::floor(PropKind::Planter, 25, 15, 2),
            Prop::floor(PropKind::Plant, 27, 15, 1),
        ];
        plan
    }

    /// The employees stand behind the desk with the tickets and the mail, at the lower wall.
    fn front_desk() -> Self {
        let lounge = [
            spot(22, 6, Up),
            spot(23, 8, Right),
            spot(28, 8, Left),
            spot(23, 9, Right),
            spot(26, 6, Down),
            spot(24, 6, Down),
            spot(28, 6, Left),
            spot(28, 9, Left),
        ];
        let bays = [
            Place::new(4, 14, Side::Behind),
            Place::new(10, 14, Side::Behind),
            Place::new(1, 14, Side::Behind),
            Place::new(16, 14, Side::Behind),
            Place::new(24, 2, Side::Front),
            Place::new(26, 2, Side::Front),
        ];
        let mut plan = Self::new(grid(DESK_COLUMNS, [4, 8]), lounge, bays);
        plan.rug(Rug::Work, 0, 3, 20, 4);
        plan.rug(Rug::Work, 0, 7, 20, 4);
        plan.rug(Rug::Lounge, 22, 6, 7, 4);
        plan.rug(Rug::Mail, 3, 12, 10, 4);
        plan.rug(Rug::Machines, 13, 12, 5, 4);
        plan.rug(Rug::Lounge, 20, 12, 5, 4);
        plan.rug(Rug::Kitchen, 25, 12, 5, 4);

        plan.windows(&[2, 5, 18, 28]);
        plan.whiteboard(8);
        plan.wall(PropKind::Clock, 13, 1, 1);
        plan.elevator(15);
        plan.wall(PropKind::Dartboard, 17, 1, 1);
        plan.printer(20, 2);
        plan.server_rack(22, 2);
        plan.one(PropKind::Plant, &[(0, 2), (24, 12)]);
        plan.one(PropKind::Lamp, &[(28, 5), (0, 14), (20, 12)]);
        plan.one(PropKind::WaterDispenser, &[(22, 5)]);
        plan.sofa(24, 5);
        plan.coffee_table(25, 8);

        plan.two(PropKind::Counter(Counter::Trays), 6, 14);
        plan.two(PropKind::Counter(Counter::Bell), 8, 14);
        plan.two(PropKind::GitStation, 13, 14);

        plan.partition(20, 29, 10);
        plan.picture(Picture::Planet, 20, 10);
        plan.picture(Picture::Cat, 24, 10);
        plan.tv(21, 12, 3);
        plan.sofa_back(21, 14, 3);
        plan.one(PropKind::Fridge, &[(25, 12)]);
        plan.kitchen(Cupboard::Wall, 26, 12);
        plan.one(PropKind::SnackMachine, &[(29, 12)]);
        plan.spare = vec![
            Prop::floor(PropKind::Bookshelf, 1, 14, 2),
            Prop::floor(PropKind::Bookshelf, 16, 14, 2),
            Prop::floor(PropKind::Plant, 24, 2, 1),
            Prop::floor(PropKind::Planter, 25, 2, 2),
            Prop::floor(PropKind::Plant, 27, 2, 1),
        ];
        plan
    }

    /// Walls make small rooms at the lower side: the mail, the machines and the TV.
    fn alcoves() -> Self {
        let lounge = [
            spot(22, 6, Right),
            spot(23, 8, Right),
            spot(28, 8, Left),
            spot(25, 10, Up),
            spot(26, 6, Down),
            spot(24, 6, Down),
            spot(28, 6, Left),
            spot(27, 10, Up),
        ];
        let bays = [
            Place::new(1, 13, Side::Front),
            Place::new(5, 13, Side::Front),
            Place::new(10, 13, Side::Front),
            Place::new(16, 13, Side::Front),
            Place::new(20, 13, Side::Front),
            Place::new(22, 2, Side::Front),
        ];
        let mut plan = Self::new(grid(DESK_COLUMNS, [4, 8]), lounge, bays);
        plan.rug(Rug::Work, 0, 3, 20, 4);
        plan.rug(Rug::Work, 0, 7, 20, 4);
        plan.rug(Rug::Kitchen, 25, 2, 5, 2);
        plan.rug(Rug::Lounge, 22, 6, 7, 5);
        plan.rug(Rug::Mail, 0, 13, 8, 3);
        plan.rug(Rug::Machines, 10, 13, 8, 3);
        plan.rug(Rug::Lounge, 22, 13, 7, 3);

        plan.windows(&[1, 9, 16, 28]);
        plan.picture(Picture::Planet, 3, 0);
        plan.whiteboard(4);
        plan.picture(Picture::Mountain, 8, 0);
        plan.wall(PropKind::Clock, 12, 1, 1);
        plan.elevator(13);
        plan.wall(PropKind::Dartboard, 15, 1, 1);
        plan.printer(18, 2);
        plan.server_rack(20, 2);
        plan.one(PropKind::SnackMachine, &[(24, 2)]);
        plan.one(PropKind::WaterDispenser, &[(25, 2)]);
        plan.one(PropKind::Fridge, &[(26, 2)]);
        plan.kitchen(Cupboard::None, 27, 2);
        plan.one(PropKind::Plant, &[(0, 2), (22, 5)]);
        plan.sofa(24, 5);
        plan.one(PropKind::Lamp, &[(28, 5), (0, 13), (28, 13)]);
        plan.coffee_table(25, 8);

        plan.partition(0, 7, 11);
        plan.two(PropKind::Counter(Counter::Trays), 3, 13);
        plan.partition(10, 17, 11);
        plan.two(PropKind::GitStation, 13, 13);
        plan.partition(20, 29, 11);
        plan.picture(Picture::Cat, 23, 11);
        plan.picture(Picture::Rocket, 27, 11);
        plan.tv(24, 13, 3);
        plan.beanbag_seat(Beanbag::Blue, 24, 14);
        plan.beanbag_seat(Beanbag::Yellow, 26, 14);
        plan.one(PropKind::Plant, &[(7, 13), (22, 13), (29, 13)]);
        plan.spare = vec![
            Prop::floor(PropKind::Bookshelf, 10, 13, 2),
            Prop::floor(PropKind::Planter, 16, 13, 2),
            Prop::floor(PropKind::Bookshelf, 20, 13, 2),
            Prop::floor(PropKind::Plant, 23, 2, 1),
        ];
        plan
    }
}
