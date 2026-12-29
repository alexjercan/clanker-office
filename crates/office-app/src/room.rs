//! Draws the room of a floor: the ground, the props and the employees, the light, and the signs above it.

use office_core::agent::{AgentSummary, Avatar};
use office_core::api::FloorView;
use office_core::machine::{Bay, Facing, Sprite};
use office_core::theme::Rgba;
use office_sim::decor::FRIDGE_OPEN;
use office_sim::light::{Light, hour_angle, light_at, minute_angle};
use office_sim::map::{
    Area, Beanbag, COLUMNS, Counter, Cupboard, DESKS, HEIGHT, Panel, Picture as WallPicture, Prop,
    PropKind, ROWS, SofaSide, TILE, View, WALL_ROWS, WIDTH, Zone, desk_index, direction_index,
    spot_tile,
};
use office_sim::plan::Rug;
use office_sim::sim::{Badge, Leaver, LeaverStage, Place, SEATED_RISE, Sim, Worker};

use crate::assets::Sheet;
use crate::mailbox::MailLook;
use crate::ticket_printer::{Look, Paper};
use crate::ui::canvas::{Color, Draw, Lamp, LightLayer, Picture, Point, Rect, Shade, WHITE, rgb};
use crate::ui::tooltip::return_text;
use crate::ui::{Ui, columns};

const EMPLOYEE_FRAMES: i32 = 4;
const TYPE_FRAME_RATE: i32 = 6;
const PROP_FRAME_RATE: i32 = 3;
/// The charts and the lamps of a screen change slowly.
const SCREEN_FRAME_RATE: i32 = 1;
const WALK_FRAME_RATE: i32 = 8;
const IDLE_FRAME_RATE: i32 = 2;
const TALK_FRAME_RATE: i32 = 5;
const SPEECH_FRAME_RATE: i32 = 3;
const HOURGLASS_FRAME_RATE: i32 = 2;
const SLEEP_FRAME_RATE: i32 = 2;
/// The chair back covers the legs of a seated employee.
const CHAIR_RISE: i32 = 2;
/// The plate with the name of the agent, on top of its monitor.
const PLATE_COLUMNS: i32 = 16;
const AWAY_PLATE_COLUMNS: i32 = 24;
const PLATE_PAD: i32 = 4;
const PLATE_DROP: i32 = 6;
const HIGHLIGHT_ALPHA: f32 = 0.8;
const LINE_ALPHA: f32 = 0.9;
const LINE_WIDTH: i32 = 2;
/// The color of an outline and of the line to the lead.
const HIGHLIGHT: Color = rgb(0xff, 0xdd, 0x33);
/// The color of a line to a report.
const REPORT: Color = rgb(0x9e, 0x95, 0xc7);
/// The position of a badge above the image of an employee, in room pixels.
const BADGE_RISE: i32 = 24;
const BADGE_PULSE_RATE: f64 = 5.0;
const BADGE_PULSE: f64 = 2.0;
/// The position of the box of a new or fired employee, from the image of the employee, in room pixels.
const BOX_DESK_RISE: i32 = 48;
const BOX_CARRY_RISE: i32 = 3;
/// The body hides a lower box.
const BOX_BEHIND_RISE: i32 = 12;
const BOX_SIDE: i32 = 7;
/// The clock, in room pixels. The hands turn around the center of its sheet.
const CLOCK_CENTER: (i32, i32) = (15, 16);
const CLOCK_RADIUS: i32 = 10;
const HOUR_HAND: i32 = 5;
const MINUTE_HAND: i32 = 8;
const HOUR_COLOR: Color = rgb(52, 54, 72);
const MINUTE_COLOR: Color = rgb(208, 72, 72);
/// The place of the number on a desk, from the base of the desk.
const DESK_NUMBER: (i32, i32) = (10, 9);
const RUG_PARTS: i32 = 3;
/// The display above the doors of the elevator, in pixels of its sheet.
const DISPLAY: Area = Area::new(22, 8, 20, 6);
const DIGIT_WIDTH: i32 = 3;
/// The rows of the characters on the display, from the top. The left pixel is the highest bit.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 3, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 2, 2, 2],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];
const FLOOR_LETTER: [u8; 5] = [7, 4, 6, 4, 4];
/// The display of the ticket machine and of the mailbox, in pixels of its sheet. Its pixels are larger.
const COUNTER: Area = Area::new(18, 18, 14, 10);
const COUNTER_PIXEL: i32 = 2;
const COUNTER_DIGITS: usize = 2;
const COUNTER_LIMIT: usize = 99;
const COUNTER_WAITING: Color = rgb(248, 208, 88);
const COUNTER_EMPTY: Color = rgb(124, 198, 96);
const COUNTER_MAIL: Color = rgb(244, 244, 236);
/// The ticket in the slot, the tray and the way between them, in pixels of the sheet.
const TICKET_SLOT: (i32, i32) = (20, 32);
const TICKET_FALL: f32 = 12.0;
const TICKET_TRAY: (i32, i32) = (18, 44);
/// The display of the mailbox is lower than the one of the ticket machine.
const MAIL_COUNTER: (i32, i32) = (17, 25);
/// The lower side of the letter in the slot, and the letters behind the window, in pixels of the sheet.
const LETTER_SLOT: (i32, i32) = (18, 16);
const LETTER_PILE: (i32, i32) = (17, 46);
/// A letter or a folder in the hands of an employee, from its image.
const HAND: (i32, i32) = (17, 7);

/// The steam above the coffee machine, in pixels of the sheet of the kitchenette.
const STEAM: (i32, i32) = (10, 0);
/// The tip of a dart that is in the board, in pixels of its sheet.
const DART_TIP: (i32, i32) = (0, 11);
/// The frames in the sheets of the pictures. A frame hangs from its upper edge.
const PICTURE_FRAME: &[Area] = &[Area::new(0, 16, 32, 29)];
const SHELF_FRAMES: &[Area] = &[
    Area::new(0, 11, 40, 40),
    Area::new(40, 7, 48, 34),
    Area::new(88, 11, 40, 40),
];
/// The shelf below the pictures does not move.
const SHELF: Area = Area::new(40, 41, 48, 23);
/// The inside of the open fridge, in pixels of its sheet.
const FRIDGE_INSIDE: Area = Area::new(5, 10, 19, 47);

/// The order of drawing for things that end at the same line, from the back.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Layer {
    /// Props, the front of the machines, and chairs.
    Fixed,
    /// It walks past behind a machine, or it is not at a machine.
    Employee,
    /// All rows of a machine above its front.
    MachineTop,
    /// It stands at a machine, between its rows.
    AtMachine,
}

/// The frames of the room sheet.
#[derive(Clone, Copy)]
enum Ground {
    Floor,
    FloorAlternate,
    WallTop,
    WallBottom,
}

/// The frames of the ticket machine.
#[derive(Clone, Copy)]
enum TicketFrame {
    Empty,
    Waiting,
    /// Its lamp is on.
    Lit,
}

/// The frames of the mailbox. The flag is up for unread mail.
#[derive(Clone, Copy)]
enum MailFrame {
    FlagDown,
    FlagUp,
}

/// The rows of an employee sheet. A pose with a direction has one row for each direction.
#[derive(Clone, Copy)]
enum Pose {
    Walk(Facing),
    Idle(Facing),
    Talk(Facing),
    Type,
}

impl Pose {
    const fn row(self) -> i32 {
        match self {
            Self::Walk(facing) => direction_index(facing) as i32,
            Self::Idle(facing) => 4 + direction_index(facing) as i32,
            Self::Talk(facing) => 8 + direction_index(facing) as i32,
            Self::Type => 12,
        }
    }
}

/// The head in the picture of an employee.
const FACE: Rect = Rect {
    x: 6.0,
    y: 4.0,
    width: 20.0,
    height: 18.0,
};

/// The part of the room under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Worker(Box<Worker>),
    Prop(Prop),
}

/// The areas of the signs of the last frame, in the order of the desks. Empty for a free desk.
pub type Nameplates = [Rect; DESKS];

/// The room in one frame.
pub struct Room<'a> {
    pub ui: &'a mut Ui,
    pub view: View,
    pub floor: &'a FloorView,
    pub sim: &'a Sim,
    /// The ticket machine.
    pub tickets: Look,
    pub mails: MailLook,
}

fn employee(avatar: Avatar, row: i32, frame: i32) -> (Sheet, Rect) {
    let source = Rect::at(frame * TILE, row * TILE, TILE, TILE);
    (Sheet::Employee(avatar), source)
}

impl Ui {
    /// The face of an employee who looks at the user.
    pub fn portrait(&mut self, avatar: Avatar, target: Rect) {
        let (sheet, source) = employee(avatar, Pose::Idle(Facing::Down).row(), 0);
        self.canvas.commands.push(Draw::Image {
            picture: Picture::Sheet(sheet),
            source,
            target,
            tint: WHITE,
        });
    }

    /// Only the head, for a small box.
    pub fn face(&mut self, avatar: Avatar, target: Rect) {
        let (sheet, row) = employee(avatar, Pose::Idle(Facing::Down).row(), 0);
        self.canvas.commands.push(Draw::Image {
            picture: Picture::Sheet(sheet),
            source: Rect {
                x: row.x + FACE.x,
                y: row.y + FACE.y,
                ..FACE
            },
            target,
            tint: WHITE,
        });
    }
}

impl Room<'_> {
    fn step(seconds: f64, rate: i32, offset: i32, frames: i32) -> i32 {
        let step = (seconds * f64::from(rate)).floor() as i64;
        (step + i64::from(offset)).rem_euclid(i64::from(frames)) as i32
    }

    /// The frame of an employee.
    fn frame(&self, rate: i32, offset: i32, frames: i32) -> i32 {
        let clock = &self.ui.clock;
        Self::step(clock.elapsed + clock.phases.people, rate, offset, frames)
    }

    /// The frame of a prop that moves.
    fn prop_frame(&self, offset: i32, frames: i32) -> i32 {
        let clock = &self.ui.clock;
        let seconds = clock.elapsed + clock.phases.props;
        Self::step(seconds, PROP_FRAME_RATE, offset, frames)
    }

    fn screen_frame(&self, frames: i32) -> i32 {
        let clock = &self.ui.clock;
        let seconds = clock.elapsed + clock.phases.props;
        Self::step(seconds, SCREEN_FRAME_RATE, 0, frames)
    }

    /// Draw a part of a sheet at a position in room pixels.
    fn part(&mut self, sheet: Sheet, source: Rect, x: i32, y: i32, tint: Color) {
        let area = Area::new(x, y, source.width as i32, source.height as i32);
        self.ui.canvas.commands.push(Draw::Image {
            picture: Picture::Sheet(sheet),
            source,
            target: self.view.screen(area).into(),
            tint,
        });
    }

    fn tinted(&mut self, sheet: Sheet, frame: i32, x: i32, y: i32, tint: Color) {
        let info = sheet.info();
        let source = Rect::at(frame * info.width, 0, info.width, info.height);
        self.part(sheet, source, x, y, tint);
    }

    fn sprite(&mut self, sheet: Sheet, frame: i32, x: i32, y: i32) {
        self.tinted(sheet, frame, x, y, WHITE);
    }

    fn pixel(&mut self, x: i32, y: i32, color: Color) {
        let area = self.view.screen(Area::new(x, y, 1, 1));
        self.ui.fill(area.into(), color);
    }

    fn ground(&mut self) {
        for y in 0..ROWS {
            for x in 0..COLUMNS {
                let tile = if y + 1 < WALL_ROWS {
                    Ground::WallTop
                } else if y < WALL_ROWS {
                    Ground::WallBottom
                } else if (x + y) % 2 == 1 {
                    Ground::FloorAlternate
                } else {
                    Ground::Floor
                };
                self.sprite(Sheet::Room, tile as i32, x * TILE, y * TILE);
            }
        }
        let sim = self.sim;
        for (rug, area) in &sim.map().rugs {
            let sheet = match rug {
                Rug::Work => Sheet::RugWork,
                Rug::Lounge => Sheet::RugLounge,
                Rug::Mail => Sheet::RugMail,
                Rug::Machines => Sheet::RugMachines,
                Rug::Kitchen => Sheet::RugKitchen,
            };
            self.rug(sheet, *area);
        }
    }

    fn rug(&mut self, sheet: Sheet, area: Area) {
        let slice = |offset: i32, length: i32| {
            if offset == 0 {
                0
            } else if offset == length - 1 {
                RUG_PARTS - 1
            } else {
                1
            }
        };
        for y in 0..area.height {
            for x in 0..area.width {
                let (column, row) = (slice(x, area.width), slice(y, area.height));
                let source = Rect::at(column * TILE, row * TILE, TILE, TILE);
                let at = ((area.x + x) * TILE, (area.y + y) * TILE);
                self.part(sheet, source, at.0, at.1, WHITE);
            }
        }
    }

    /// The pools of light on the floor.
    fn lamp_pools(&mut self, light: &Light) {
        let sim = self.sim;
        let info = Sheet::Light.info();
        for prop in sim.map().props() {
            if prop.kind != PropKind::Lamp {
                continue;
            }
            let strength = sim.decor.lamp(prop, light.lamps);
            if strength == 0 {
                continue;
            }
            let tint = Rgba {
                a: strength,
                ..WHITE
            };
            // Center the pool of light on the foot of the lamp.
            let foot = prop.foot();
            let x = foot.x + (TILE - info.width) / 2;
            let y = foot.y + (TILE - info.height) / 2;
            self.tinted(Sheet::Light, 0, x, y, tint);
        }
    }

    /// Whole room pixels, like the art.
    fn hand(&mut self, (x, y): (i32, i32), degrees: f32, length: i32, color: Color) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        for i in 0..=length {
            let step = |part: f32| (i as f32 * part).round() as i32;
            self.pixel(x + step(sin), y - step(cos), color);
        }
    }

    /// Frame 0 of a machine is idle. The others show work.
    fn work_frame(&self, uses: Place, frames: i32) -> i32 {
        if self.sim.anyone_uses(uses) {
            1 + self.prop_frame(0, frames - 1)
        } else {
            0
        }
    }

    fn prop(&mut self, prop: &Prop, light: &Light) {
        let Area { x, y, .. } = prop.sprite;
        let sim = self.sim;
        let (sheet, frame) = match &prop.kind {
            PropKind::Window => {
                let fade = WHITE.fade(light.fade);
                self.sprite(Sheet::Window, light.from.frame(), x, y);
                self.tinted(Sheet::Window, light.to.frame(), x, y, fade);
                return;
            }
            PropKind::Lamp => {
                let tint = Rgba {
                    a: sim.decor.lamp(prop, light.lamps),
                    ..WHITE
                };
                self.sprite(Sheet::Lamp, 0, x, y);
                self.tinted(Sheet::Lamp, 1, x, y, tint);
                return;
            }
            PropKind::Clock => {
                self.sprite(Sheet::Clock, 0, x, y);
                let center = (x + CLOCK_CENTER.0, y + CLOCK_CENTER.1);
                let time = self.ui.clock.day_seconds();
                self.hand(center, minute_angle(time), MINUTE_HAND, MINUTE_COLOR);
                self.hand(center, hour_angle(time), HOUR_HAND, HOUR_COLOR);
                return;
            }
            PropKind::Desk(desk) => {
                // Frame 0 is a dark monitor. The others show code.
                let number = i32::from(desk.get());
                let seated = sim
                    .at_desk(desk_index(*desk))
                    .is_some_and(Worker::is_seated);
                let frame = if seated {
                    let frames = Sheet::Desk.info().frames;
                    1 + self.prop_frame(number, frames - 1)
                } else {
                    0
                };
                self.sprite(Sheet::Desk, frame, x, y);
                let base = prop.foot();
                let at = (base.x + DESK_NUMBER.0, base.y + DESK_NUMBER.1);
                self.sprite(Sheet::DeskNumbers, number - 1, at.0, at.1);
                return;
            }
            PropKind::Machine(id, bay) => {
                let machines = &self.floor.machines.machines;
                let machine = machines.iter().find(|machine| machine.id == *id);
                let sheet = match machine.map(|machine| &machine.sprite) {
                    Some(Sprite::Picture(path)) => {
                        let target = self.view.screen(prop.sprite).into();
                        self.ui.canvas.commands.push(Draw::Image {
                            picture: Picture::File(path.clone()),
                            source: Rect::default(),
                            target,
                            tint: WHITE,
                        });
                        return;
                    }
                    Some(Sprite::Tickets) => return self.ticket_machine(x, y),
                    Some(Sprite::Mail) => return self.mailbox(x, y),
                    Some(Sprite::Skin(skin)) => Sheet::from(*skin),
                    // The fixed machines are no bay machines, and the room can be older than the list.
                    _ => return,
                };
                (
                    sheet,
                    self.work_frame(Place::Machine(*bay), sheet.info().frames),
                )
            }
            PropKind::ServerRack => {
                let works = sim.anyone_uses(Place::ServerRack)
                    || sim
                        .workers()
                        .any(|worker| worker.info.background_active > 0);
                let frame = if works {
                    self.prop_frame(0, Sheet::ServerRack.info().frames)
                } else {
                    0
                };
                (Sheet::ServerRack, frame)
            }
            PropKind::Printer => {
                let frames = Sheet::Printer.info().frames;
                (Sheet::Printer, self.work_frame(Place::Printer, frames))
            }
            PropKind::WaterDispenser => {
                let frames = Sheet::WaterDispenser.info().frames;
                let frame = self.prop_frame(0, frames);
                (Sheet::WaterDispenser, frame)
            }
            PropKind::Elevator => (Sheet::Elevator, i32::from(sim.elevator.frame())),
            PropKind::Whiteboard => (Sheet::Whiteboard, 0),
            PropKind::Tv => {
                let sheet = if prop.sprite.width == Sheet::TvWide.info().width {
                    Sheet::TvWide
                } else {
                    Sheet::Tv
                };
                (sheet, self.screen_frame(sheet.info().frames))
            }
            PropKind::GitStation => {
                let frames = Sheet::GitStation.info().frames;
                (Sheet::GitStation, self.screen_frame(frames))
            }
            PropKind::Kitchenette(cupboard) => {
                let frame = match cupboard {
                    Cupboard::Wall => 0,
                    Cupboard::None => 1,
                };
                self.sprite(Sheet::Kitchenette, frame, x, y);
                if let Some(frame) = sim.decor.steam(prop) {
                    let (x, y) = (x + STEAM.0, y + STEAM.1);
                    self.sprite(Sheet::Steam, i32::from(frame), x, y);
                }
                return;
            }
            PropKind::Dartboard => {
                self.sprite(Sheet::Dartboard, 0, x, y);
                for dart in sim.decor.darts() {
                    let (x, y) = (x + dart.x - DART_TIP.0, y + dart.y - DART_TIP.1);
                    self.sprite(Sheet::Dart, i32::from(dart.flies), x, y);
                }
                return;
            }
            PropKind::Picture(picture) => return self.picture(prop, *picture),
            PropKind::Fridge => (Sheet::Fridge, i32::from(sim.decor.frame(prop))),
            PropKind::SnackMachine => (Sheet::SnackMachine, i32::from(sim.decor.frame(prop))),
            PropKind::Table => (Sheet::SmallTable, 0),
            PropKind::Sofa(SofaSide::Front) => (Sheet::Sofa, 0),
            PropKind::Sofa(SofaSide::Back) => {
                if prop.sprite.width == Sheet::SofaBackWide.info().width {
                    (Sheet::SofaBackWide, 0)
                } else {
                    (Sheet::SofaBack, 0)
                }
            }
            PropKind::Beanbag(Beanbag::Blue) => (Sheet::Beanbag, 0),
            PropKind::Beanbag(Beanbag::Yellow) => (Sheet::Beanbag, 1),
            PropKind::Counter(Counter::Trays) => (Sheet::Counter, 0),
            PropKind::Counter(Counter::Bell) => (Sheet::Counter, 1),
            PropKind::Bookshelf => (Sheet::Bookshelf, i32::from(sim.decor.frame(prop))),
            PropKind::Planter => (Sheet::Planter, 0),
            PropKind::Partition(Panel::Left) => (Sheet::Partition, 0),
            PropKind::Partition(Panel::Middle) => (Sheet::Partition, 1),
            PropKind::Partition(Panel::Right) => (Sheet::Partition, 2),
            PropKind::CoffeeTable => (Sheet::CoffeeTable, 0),
            PropKind::Plant => (Sheet::Plant, 0),
        };
        self.sprite(sheet, frame, x, y);
    }

    /// A picture that sways has the art of the picture at rest. Only its rows move to the side.
    fn picture(&mut self, prop: &Prop, picture: WallPicture) {
        let (sheet, number, frames) = match picture {
            WallPicture::Planet => (Sheet::Picture, 0, PICTURE_FRAME),
            WallPicture::Mountain => (Sheet::Picture, 1, PICTURE_FRAME),
            WallPicture::Cat => (Sheet::Picture, 2, PICTURE_FRAME),
            WallPicture::Rocket => (Sheet::Picture, 3, PICTURE_FRAME),
            WallPicture::Shelf => (Sheet::Pictures, 0, SHELF_FRAMES),
        };
        let Area { x, y, .. } = prop.sprite;
        let tilt = self.sim.decor.tilt(prop);
        if tilt.round() == 0.0 {
            return self.sprite(sheet, number, x, y);
        }
        let left = number * sheet.info().width;
        let mut part = |area: Area, side: i32| {
            let source = Rect::at(left + area.x, area.y, area.width, area.height);
            self.part(sheet, source, x + area.x + side, y + area.y, WHITE);
        };
        for frame in frames {
            for row in 0..frame.height {
                let side = (tilt * row as f32 / (frame.height - 1) as f32).round() as i32;
                let row = Area::new(frame.x, frame.y + row, frame.width, 1);
                part(row, side);
            }
        }
        if picture == WallPicture::Shelf {
            part(SHELF, 0);
        }
    }

    fn ticket_machine(&mut self, x: i32, y: i32) {
        let look = self.tickets;
        let frame = match (look.is_lit, look.waiting) {
            (true, _) => TicketFrame::Lit,
            (false, 0) => TicketFrame::Empty,
            (false, _) => TicketFrame::Waiting,
        };
        self.sprite(Sheet::Tickets, frame as i32, x, y);
        let color = if look.waiting > 0 {
            COUNTER_WAITING
        } else {
            COUNTER_EMPTY
        };
        self.counter(look.waiting, (x + COUNTER.x, y + COUNTER.y), color);

        let full = Sheet::TicketPile.info().frames - 1;
        let tray = (x + TICKET_TRAY.0, y + TICKET_TRAY.1);
        self.sprite(
            Sheet::TicketPile,
            full.min(look.tray as i32),
            tray.0,
            tray.1,
        );
        let (x, y) = (x + TICKET_SLOT.0, y + TICKET_SLOT.1);
        let info = Sheet::Ticket.info();
        match look.paper {
            Some(Paper::Printed(part)) => {
                // The lower end comes out first.
                let height = ((part * info.height as f32).round() as i32).max(1);
                let source = Rect::at(0, info.height - height, info.width, height);
                self.part(Sheet::Ticket, source, x, y, WHITE);
            }
            Some(Paper::Falling(part)) => {
                let way = (part * part * TICKET_FALL).round() as i32;
                self.sprite(Sheet::Ticket, 0, x, y + way);
            }
            None => {}
        }
    }

    fn mailbox(&mut self, x: i32, y: i32) {
        let look = self.mails;
        // The flag goes up when the letter is in the box.
        let frame = if look.unread > 0 && look.letter.is_none() {
            MailFrame::FlagUp
        } else {
            MailFrame::FlagDown
        };
        self.sprite(Sheet::Mailbox, frame as i32, x, y);
        let color = if look.unread > 0 {
            COUNTER_MAIL
        } else {
            COUNTER_EMPTY
        };
        let place = (x + MAIL_COUNTER.0, y + MAIL_COUNTER.1);
        self.counter(look.unread, place, color);
        let full = Sheet::LetterPile.info().frames - 1;
        let letters = look
            .unread
            .saturating_sub(usize::from(look.letter.is_some()));
        self.sprite(
            Sheet::LetterPile,
            full.min(letters as i32),
            x + LETTER_PILE.0,
            y + LETTER_PILE.1,
        );
    }

    /// The part of the letter above the slot.
    fn falling_letter(&mut self, prop: &Prop) {
        let Some(part) = self.mails.letter else {
            return;
        };
        let Area { x, y, .. } = prop.sprite;
        let info = Sheet::Letter.info();
        let height = (((1.0 - part) * info.height as f32).round() as i32).max(1);
        let source = Rect::at(0, 0, info.width, height);
        let (x, y) = (x + LETTER_SLOT.0, y + LETTER_SLOT.1 - height);
        self.part(Sheet::Letter, source, x, y, WHITE);
    }

    /// A number on the display of a machine.
    fn counter(&mut self, number: usize, (x, y): (i32, i32), color: Color) {
        let number = number.min(COUNTER_LIMIT);
        let number = format!("{number:COUNTER_DIGITS$}");
        for (i, digit) in (0..).zip(number.bytes()) {
            if digit.is_ascii_digit() {
                let left = x + i * COUNTER.width / COUNTER_DIGITS as i32;
                let glyph = DIGITS[usize::from(digit - b'0')];
                self.digit(&glyph, (left, y), COUNTER_PIXEL, color);
            }
        }
    }

    /// Draw a character of the displays. Each of its pixels has a size in room pixels.
    fn digit(&mut self, glyph: &[u8; 5], (x, y): (i32, i32), size: i32, color: Color) {
        for (row, bits) in (0..).zip(glyph) {
            for column in 0..DIGIT_WIDTH {
                if bits >> (DIGIT_WIDTH - 1 - column) & 1 == 1 {
                    let area = Area::new(x + column * size, y + row * size, size, size);
                    let area = self.view.screen(area);
                    self.ui.fill(area.into(), color);
                }
            }
        }
    }

    fn chair(&mut self, desk: usize) {
        let seat = spot_tile(self.sim.map().spots(Zone::Desks)[desk]);
        self.sprite(Sheet::Chair, 0, seat.x * TILE, seat.y * TILE - CHAIR_RISE);
    }

    fn employee(&mut self, worker: &Worker, pose: Pose, frame: i32, tint: Color) {
        let (sheet, source) = employee(worker.info.avatar, pose.row(), frame);
        let area = worker.area();
        self.part(sheet, source, area.x, area.y, tint);
    }

    /// The box stands on the desk, or the employee carries it in front of its body.
    fn box_owner(&mut self, worker: &Worker, on_desk: bool, tint: Color) {
        let facing = worker.facing;
        let (pose, rate) = if on_desk {
            (Pose::Talk(facing), TALK_FRAME_RATE)
        } else if worker.is_walking() {
            (Pose::Walk(facing), WALK_FRAME_RATE)
        } else {
            (Pose::Idle(facing), IDLE_FRAME_RATE)
        };
        let number = i32::from(worker.info.desk.get());
        let frame = self.frame(rate, number, EMPLOYEE_FRAMES);
        let behind = facing == Facing::Up;
        let rise = match (on_desk, behind) {
            (true, _) => BOX_DESK_RISE,
            (false, true) => BOX_BEHIND_RISE + frame % 2,
            (false, false) => BOX_CARRY_RISE + frame % 2,
        };
        let side = match facing {
            Facing::Left => -BOX_SIDE,
            Facing::Right => BOX_SIDE,
            Facing::Up | Facing::Down => 0,
        };
        let area = worker.area();
        let (x, y) = (area.x + side, area.y - rise);
        if behind {
            self.tinted(Sheet::Box, 0, x, y, tint);
        }
        self.employee(worker, pose, frame, tint);
        if !behind {
            self.tinted(Sheet::Box, 0, x, y, tint);
        }
    }

    fn worker(&mut self, worker: &Worker) {
        if worker.carrying_box {
            let tint = WHITE.fade(worker.alpha(self.sim.map()));
            self.box_owner(worker, worker.unpack_left > 0.0, tint);
            return;
        }
        let facing = worker.facing;
        // At the whiteboard and at a machine, the talk pose looks like writing.
        let uses_hands = matches!(
            worker.place,
            Place::Agent | Place::Whiteboard | Place::Machine(_)
        );
        let (pose, rate) = if worker.is_walking() {
            (Pose::Walk(facing), WALK_FRAME_RATE)
        } else if worker.is_typing() {
            (Pose::Type, TYPE_FRAME_RATE)
        } else if worker.arrived && uses_hands || worker.speaks_at_table() {
            (Pose::Talk(facing), TALK_FRAME_RATE)
        } else {
            (Pose::Idle(facing), IDLE_FRAME_RATE)
        };
        let desk = desk_index(worker.info.desk);
        let frame = self.frame(rate, desk as i32, EMPLOYEE_FRAMES);
        let paper = if worker.carries_letter() {
            Some(Sheet::SmallLetter)
        } else {
            worker.carries_folder().then_some(Sheet::SmallFolder)
        };
        let area = worker.area();
        let (x, y) = (area.x + HAND.0, area.y + HAND.1);
        // The body is in front of the hands if the employee looks away.
        if let Some(sheet) = paper.filter(|_| facing == Facing::Up) {
            self.sprite(sheet, 0, x, y);
        }
        self.employee(worker, pose, frame, WHITE);
        if let Some(sheet) = paper.filter(|_| facing != Facing::Up) {
            self.sprite(sheet, 0, x, y);
        }
        if worker.is_seated() {
            self.chair(desk);
        }
    }

    fn leaver(&mut self, leaver: &Leaver) {
        let worker = &leaver.worker;
        if leaver.stage != LeaverStage::ToDesk {
            let packs = leaver.stage == LeaverStage::Packs;
            self.box_owner(worker, packs, WHITE.fade(leaver.alpha()));
            return;
        }
        let (pose, rate) = if worker.is_walking() {
            (Pose::Walk(worker.facing), WALK_FRAME_RATE)
        } else {
            (Pose::Idle(worker.facing), IDLE_FRAME_RATE)
        };
        let number = i32::from(worker.info.desk.get());
        let frame = self.frame(rate, number, EMPLOYEE_FRAMES);
        self.employee(worker, pose, frame, WHITE);
    }

    /// The place of an employee in the order of drawing.
    fn depth(&self, worker: &Worker, feet: i32) -> (i32, Layer) {
        let at_machine = self.sim.map().is_behind_machine(worker.tile);
        let layer = if at_machine && !worker.is_walking() {
            Layer::AtMachine
        } else {
            Layer::Employee
        };
        (feet, layer)
    }

    /// Draw row by row from the back, so that employees walk behind and in front of the props.
    fn people_and_props(&mut self, light: &Light) {
        enum Item<'a> {
            Prop(&'a Prop),
            /// A row of a machine, from 0. An employee that stands at the machine is between its rows.
            MachineRow(&'a Prop, i32),
            /// It is before the employee that drops it.
            Letter(&'a Prop),
            Chair(usize),
            Worker(&'a Worker),
            Leaver(&'a Leaver),
        }
        let sim = self.sim;
        let mut items = Vec::new();
        for prop in sim.map().props() {
            if let PropKind::Machine(_, bay) = &prop.kind {
                let bottom = prop.sprite.bottom();
                if *bay == Bay::MAIL {
                    items.push(((bottom - 1, Layer::Fixed), Item::Letter(prop)));
                }
                if !sim.map().is_used_from_behind(*bay) {
                    items.push(((bottom, Layer::Fixed), Item::Prop(prop)));
                    continue;
                }
                let rows = prop.sprite.height / TILE;
                items.extend((0..rows).map(|row| {
                    let bottom = prop.sprite.y + (row + 1) * TILE;
                    let layer = if row + 1 < rows {
                        Layer::MachineTop
                    } else {
                        Layer::Fixed
                    };
                    ((bottom, layer), Item::MachineRow(prop, row))
                }));
            } else {
                let bottom = prop.sprite.bottom();
                items.push(((bottom, Layer::Fixed), Item::Prop(prop)));
            }
        }
        for (desk, seat) in sim.map().spots(Zone::Desks).iter().enumerate() {
            if !sim.at_desk(desk).is_some_and(Worker::is_seated) {
                let bottom = (spot_tile(*seat).y + 1) * TILE;
                items.push(((bottom, Layer::Fixed), Item::Chair(desk)));
            }
        }
        let workers = sim.workers().filter(|worker| !worker.is_away());
        items.extend(workers.map(|it| (self.depth(it, it.feet()), Item::Worker(it))));
        let leavers = sim.leavers().iter();
        items.extend(leavers.map(|leaver| {
            let worker = &leaver.worker;
            let depth = self.depth(worker, worker.area().bottom());
            (depth, Item::Leaver(leaver))
        }));
        // Items of the same row and layer keep their order: props before chairs, workers before leavers.
        items.sort_by_key(|(depth, _)| *depth);
        for (_, item) in items {
            match item {
                Item::Prop(prop) => self.prop(prop, light),
                Item::MachineRow(prop, row) => {
                    let mut area = prop.sprite;
                    area.y += row * TILE;
                    area.height = TILE;
                    self.ui.canvas.begin_clip(self.view.screen(area).into());
                    self.prop(prop, light);
                    self.ui.canvas.end_clip();
                }
                Item::Letter(prop) => self.falling_letter(prop),
                Item::Chair(desk) => self.chair(desk),
                Item::Worker(worker) => self.worker(worker),
                Item::Leaver(leaver) => self.leaver(leaver),
            }
        }
    }

    /// The light of one prop: its glow, and the parts that shine and so keep their full color.
    fn lamps(&self, prop: &Prop, light: &Light, lamps: &mut Vec<Lamp>) {
        let Area { x, y, .. } = prop.sprite;
        let level = match prop.kind {
            PropKind::Lamp => self.sim.decor.lamp(prop, light.lamps),
            _ => light.lamps,
        };
        let strength = rgb(level, level, level);
        let glow = |sheet, x, y| Lamp::Glow {
            sheet,
            x,
            y,
            strength,
        };
        let shape = |x, y, width, height, strength| Lamp::Box {
            area: Area::new(x, y, width, height),
            strength,
        };
        match prop.kind {
            PropKind::Window => lamps.push(shape(x + 7, y + 14, 50, 32, WHITE)),
            PropKind::Clock => lamps.push(Lamp::Disc {
                x: x + CLOCK_CENTER.0,
                y: y + CLOCK_CENTER.1,
                radius: CLOCK_RADIUS,
                strength,
            }),
            PropKind::Lamp => {
                lamps.push(glow(Sheet::GlowLamp, x + 16, y + 34));
                lamps.push(shape(x + 7, y + 9, 18, 16, strength));
            }
            PropKind::ServerRack => lamps.push(glow(Sheet::GlowRack, x + 32, y + 40)),
            PropKind::Tv => {
                let width = prop.sprite.width;
                lamps.push(glow(Sheet::GlowScreen, x + width / 2, y + 40));
                lamps.push(shape(x + 7, y + 11, width - 14, 39, WHITE));
            }
            PropKind::GitStation => lamps.push(shape(x + 10, y + 9, 44, 25, WHITE)),
            PropKind::Fridge if self.sim.decor.frame(prop) == FRIDGE_OPEN => {
                let Area {
                    x: left,
                    y: top,
                    width,
                    height,
                } = FRIDGE_INSIDE;
                lamps.push(shape(x + left, y + top, width, height, WHITE));
            }
            PropKind::SnackMachine => lamps.push(shape(x + 6, y + 11, 16, 30, WHITE)),
            PropKind::Desk(desk) => {
                let worker = self.sim.at_desk(desk_index(desk));
                if worker.is_some_and(Worker::is_seated) {
                    lamps.push(glow(Sheet::GlowScreen, x + 48, y + 28));
                    lamps.push(shape(x + 32, y + 8, 32, 19, WHITE));
                }
            }
            _ => {}
        }
    }

    /// Multiply the room by its light. By day there is nothing to do.
    fn light(&mut self, light: &Light) {
        let [r, g, b] = light.tint;
        let tint = rgb(r, g, b);
        if light.lamps == 0 && tint == WHITE {
            return;
        }
        let mut lamps = Vec::new();
        for prop in self.sim.map().props() {
            self.lamps(prop, light, &mut lamps);
        }
        let room = Area::new(0, 0, WIDTH, HEIGHT);
        self.ui.canvas.commands.push(Draw::Light(LightLayer {
            tint,
            lamps,
            target: self.view.screen(room).into(),
        }));
    }

    /// The number of the floor above the doors of the elevator. It glows, so the light does not change it.
    fn floor_number(&mut self) {
        let props = self.sim.map().props();
        let Some(elevator) = props.iter().find(|prop| prop.kind == PropKind::Elevator) else {
            return;
        };
        let at = elevator.sprite;
        let digits = self.floor.floor.to_string();
        let digits = digits.bytes().filter(u8::is_ascii_digit);
        let mut glyphs = vec![FLOOR_LETTER];
        glyphs.extend(digits.map(|digit| DIGITS[usize::from(digit - b'0')]));
        // A very high floor has no space for the letter.
        if glyphs.len() as i32 * (DIGIT_WIDTH + 1) - 1 > DISPLAY.width {
            glyphs.remove(0);
        }
        let width = glyphs.len() as i32 * (DIGIT_WIDTH + 1) - 1;
        let color = self.ui.theme.led;
        let left = at.x + DISPLAY.x + (DISPLAY.width - width) / 2;
        for (i, glyph) in (0..).zip(&glyphs) {
            let x = left + i * (DIGIT_WIDTH + 1);
            self.digit(glyph, (x, at.y + DISPLAY.y), 1, color);
        }
    }

    /// Room text has the size of the window text, so that it stays readable at each scale.
    fn nameplate(&mut self, desk: &Prop, agent: &AgentSummary) -> Rect {
        let theme = self.ui.theme.clone();
        let mut rows = vec![(agent.name.clone(), theme.text)];
        let mut limit = PLATE_COLUMNS;
        if let Some(away) = &agent.away {
            limit = AWAY_PLATE_COLUMNS;
            rows = vec![
                (format!("{}: Away", agent.name), theme.heading),
                (away.reason_text().to_owned(), theme.text),
                (return_text(away, &self.ui.clock), theme.muted),
            ];
        }
        let widest = rows.iter().map(|(text, _)| columns(text)).max();
        let columns = widest.unwrap_or(0).min(limit);
        let area = self.view.screen(desk.sprite);
        let ui = &mut *self.ui;
        let pad = PLATE_PAD + ui.border;
        let width = columns * ui.cell + 2 * pad;
        let height = rows.len() as i32 * ui.line + 2 * ui.border;
        let x = (area.x as f32 + (area.width - width) as f32 / 2.0) as i32;
        // The desks can be close to each other. Do not cover the employee at the desk above.
        let seats = self.sim.map().spots(Zone::Desks).iter().map(|seat| {
            let feet = spot_tile(*seat).step(Facing::Down);
            Area::tile(feet).pixels()
        });
        let above = seats
            .filter(|feet| {
                feet.x >= desk.sprite.x
                    && feet.x < desk.sprite.x + desk.sprite.width
                    && feet.y <= desk.sprite.y
            })
            .map(|feet| self.view.screen(feet).y - SEATED_RISE * self.view.scale)
            .max();
        let y = area.y + PLATE_DROP * self.view.scale - height;
        let y = above.map_or(y, |above| y.max(above));
        let plate = Rect::at(x, y, width, height);
        ui.panel(plate, theme.border);
        for (i, (text, color)) in (0..).zip(&rows) {
            ui.text(text, x + pad, y + ui.border + i * ui.line, columns, *color);
        }
        plate
    }

    /// After the light, so that the names are easy to read at night.
    fn nameplates(&mut self) -> Nameplates {
        let mut plates = Nameplates::default();
        let sim = self.sim;
        for prop in sim.map().props() {
            let PropKind::Desk(desk) = prop.kind else {
                continue;
            };
            let desk = desk_index(desk);
            if let Some(worker) = sim.at_desk(desk) {
                plates[desk] = self.nameplate(prop, &worker.info);
            }
        }
        plates
    }

    /// Draw the room and the signs of the desks.
    pub fn draw(&mut self) -> Nameplates {
        let light = light_at(self.ui.clock.day_seconds());
        self.ground();
        self.lamp_pools(&light);
        self.people_and_props(&light);
        self.light(&light);
        self.floor_number();
        self.nameplates()
    }

    /// The states above the employees.
    pub fn badges(&mut self) {
        let sim = self.sim;
        for worker in sim.workers() {
            let Some(badge) = worker.badge() else {
                continue;
            };
            let (first, rate, frames) = match badge {
                Badge::Question => (0, 0, 1),
                Badge::Error => (1, 0, 1),
                Badge::Speech => (2, SPEECH_FRAME_RATE, 3),
                Badge::Hourglass => (5, HOURGLASS_FRAME_RATE, 4),
                Badge::Sleep => (9, SLEEP_FRAME_RATE, 4),
            };
            let mut rise = BADGE_RISE;
            if matches!(badge, Badge::Question | Badge::Error) {
                let clock = &self.ui.clock;
                let pulse = ((clock.elapsed + clock.phases.people) * BADGE_PULSE_RATE).sin();
                rise += (BADGE_PULSE * pulse).round() as i32;
            }
            let frame = first + self.frame(rate, 0, frames);
            let area = worker.area();
            self.sprite(Sheet::Badges, frame, area.x, area.y - rise);
        }
    }

    fn center(&self, worker: &Worker) -> Point {
        Rect::from(self.view.screen(worker.area())).center()
    }

    /// Show who the agent reports to, and who reports to it.
    fn hierarchy(&mut self, worker: &Worker) {
        let sim = self.sim;
        for other in sim.workers().filter(|other| !other.is_away()) {
            let is_lead = worker.info.reporting_to == Some(other.info.id);
            if !is_lead && other.info.reporting_to != Some(worker.info.id) {
                continue;
            }
            let color = if is_lead { HIGHLIGHT } else { REPORT };
            let line = Draw::Line {
                from: self.center(worker),
                to: self.center(other),
                width: (LINE_WIDTH * self.view.scale) as f32,
                color: color.fade(LINE_ALPHA),
            };
            self.ui.canvas.commands.push(line);
        }
    }

    /// Mark the part of the room under the pointer.
    pub fn highlight(&mut self, target: &Target) {
        let area = match target {
            Target::Worker(worker) => {
                self.hierarchy(worker);
                worker.area()
            }
            Target::Prop(prop) => prop.sprite,
        };
        let color = HIGHLIGHT.fade(HIGHLIGHT_ALPHA);
        let area = self.view.screen(area).into();
        self.ui.outline(area, self.view.scale, color);
    }

    /// The part of the room at a point of the window. The sign of an away agent belongs to its desk.
    pub fn target(&self, plates: &Nameplates, mouse: Point) -> Option<Target> {
        let props = self.sim.map().props();
        let sign = props.iter().find(|prop| {
            let PropKind::Desk(desk) = prop.kind else {
                return false;
            };
            let desk = desk_index(desk);
            let away = self.sim.at_desk(desk).is_some_and(Worker::is_away);
            away && plates[desk].contains(mouse)
        });
        if let Some(sign) = sign {
            return Some(Target::Prop(sign.clone()));
        }
        let room = self.view.point(mouse.x, mouse.y);
        let (x, y) = room?;
        if let Some(worker) = self.sim.worker_at(x, y) {
            return Some(Target::Worker(Box::new(worker.clone())));
        }
        let prop = self.sim.map().prop_at(x, y)?;
        // A wall is not a thing to use.
        let is_wall = matches!(prop.kind, PropKind::Partition(_));
        (!is_wall).then(|| Target::Prop(prop.clone()))
    }
}
