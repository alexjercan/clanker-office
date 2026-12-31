//! The pictures of the room. Each file has frames of the same size from left to right.

use office_core::agent::{AVATAR_COUNT, Avatar};
use office_core::machine::Skin;
use office_sim::decor::STEAM_FRAMES;
use office_sim::map::TILE;

pub const FOLDER: &str = "assets/office";
pub const FONT: &str = "assets/Iosevka-Term.ttf";
pub const ICON_SIZE: i32 = 16;
/// The rows of an employee sheet.
pub const EMPLOYEE_POSES: i32 = 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sheet {
    Room,
    RugWork,
    RugLounge,
    Light,
    GlowLamp,
    GlowScreen,
    GlowRack,
    Chair,
    DeskNumbers,
    Badges,
    Box,
    ToolIcons,
    FileIcons,
    Desk,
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
    Terminal,
    Radar,
    Cabinet,
    Tickets,
    /// The ticket that comes out of the machine.
    Ticket,
    /// The tickets in the tray. The frame is their number.
    TicketPile,
    Mailbox,
    /// The letter that falls into the mailbox.
    Letter,
    /// An employee carries it.
    SmallLetter,
    /// The work that an employee brings to the team lead.
    SmallFolder,
    /// The letters behind the window of the mailbox. The frame is their number.
    LetterPile,
    RugMail,
    RugMachines,
    RugKitchen,
    Tv,
    TvWide,
    GitStation,
    SofaBack,
    SofaBackWide,
    Counter,
    Bookshelf,
    Planter,
    Beanbag,
    Kitchenette,
    Fridge,
    SmallTable,
    SnackMachine,
    Pictures,
    Picture,
    Dartboard,
    /// In the board, and on its way.
    Dart,
    /// It comes out of the coffee machine.
    Steam,
    Partition,
    Employee(Avatar),
}

/// The file, the size of a frame, and the number of frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetInfo {
    pub file: &'static str,
    pub width: i32,
    pub height: i32,
    pub frames: i32,
}

const EMPLOYEES: [&str; AVATAR_COUNT as usize] = [
    "employee_1.png",
    "employee_2.png",
    "employee_3.png",
    "employee_4.png",
    "employee_5.png",
    "employee_6.png",
    "employee_7.png",
    "employee_8.png",
    "employee_9.png",
    "employee_10.png",
    "employee_11.png",
    "employee_12.png",
    "employee_13.png",
    "employee_14.png",
    "employee_15.png",
    "employee_16.png",
];

impl Sheet {
    const PROPS: [Self; 58] = [
        Self::Room,
        Self::RugWork,
        Self::RugLounge,
        Self::Light,
        Self::GlowLamp,
        Self::GlowScreen,
        Self::GlowRack,
        Self::Chair,
        Self::DeskNumbers,
        Self::Badges,
        Self::Box,
        Self::ToolIcons,
        Self::FileIcons,
        Self::Desk,
        Self::Whiteboard,
        Self::ServerRack,
        Self::Printer,
        Self::WaterDispenser,
        Self::Elevator,
        Self::Sofa,
        Self::CoffeeTable,
        Self::Plant,
        Self::Lamp,
        Self::Window,
        Self::Clock,
        Self::Terminal,
        Self::Radar,
        Self::Cabinet,
        Self::Tickets,
        Self::Ticket,
        Self::TicketPile,
        Self::Mailbox,
        Self::Letter,
        Self::SmallLetter,
        Self::SmallFolder,
        Self::LetterPile,
        Self::RugMail,
        Self::RugMachines,
        Self::RugKitchen,
        Self::Tv,
        Self::TvWide,
        Self::GitStation,
        Self::SofaBack,
        Self::SofaBackWide,
        Self::Counter,
        Self::Bookshelf,
        Self::Planter,
        Self::Beanbag,
        Self::Kitchenette,
        Self::Fridge,
        Self::SmallTable,
        Self::SnackMachine,
        Self::Pictures,
        Self::Picture,
        Self::Dartboard,
        Self::Dart,
        Self::Steam,
        Self::Partition,
    ];

    pub fn all() -> impl Iterator<Item = Self> {
        Self::PROPS
            .into_iter()
            .chain(Avatar::all().map(Self::Employee))
    }

    pub const fn info(self) -> SheetInfo {
        let (file, width, height, frames) = match self {
            Self::Room => ("room.png", 32, 32, 4),
            Self::RugWork => ("rug_work.png", 32, 96, 3),
            Self::RugLounge => ("rug_lounge.png", 32, 96, 3),
            Self::Light => ("light.png", 96, 96, 1),
            Self::GlowLamp => ("glow_lamp.png", 300, 260, 1),
            Self::GlowScreen => ("glow_screen.png", 112, 84, 1),
            Self::GlowRack => ("glow_rack.png", 90, 80, 1),
            Self::Chair => ("chair.png", 32, 32, 1),
            Self::DeskNumbers => ("desk_numbers.png", 16, 16, 8),
            Self::Badges => ("badges.png", 32, 32, 13),
            Self::Box => ("box.png", 32, 32, 1),
            Self::ToolIcons => ("tool_icons.png", ICON_SIZE, ICON_SIZE, 12),
            Self::FileIcons => ("file_icons.png", ICON_SIZE, ICON_SIZE, 11),
            Self::Desk => ("desk.png", 96, 64, 3),
            Self::Whiteboard => ("whiteboard.png", 128, 64, 1),
            Self::ServerRack => ("server_rack.png", 64, 64, 4),
            Self::Printer => ("printer.png", 64, 64, 3),
            Self::WaterDispenser => ("water_dispenser.png", 32, 64, 2),
            Self::Elevator => ("elevator.png", 64, 64, 4),
            Self::Sofa => ("sofa.png", 96, 64, 1),
            Self::CoffeeTable => ("coffee_table.png", 64, 32, 1),
            Self::Plant => ("plant.png", 32, 64, 1),
            Self::Lamp => ("lamp.png", 32, 64, 2),
            Self::Window => ("window.png", 64, 64, 4),
            Self::Clock => ("clock.png", 32, 32, 1),
            Self::Terminal => ("machine_terminal.png", 64, 64, 4),
            Self::Radar => ("machine_radar.png", 64, 64, 4),
            Self::Cabinet => ("machine_cabinet.png", 64, 64, 4),
            Self::Tickets => ("tickets.png", 64, 64, 3),
            Self::Ticket => ("ticket.png", 22, 13, 1),
            Self::TicketPile => ("ticket_pile.png", 28, 12, 7),
            Self::Mailbox => ("mailbox.png", 64, 64, 2),
            Self::Letter => ("letter.png", 24, 16, 1),
            Self::SmallLetter => ("letter_small.png", 16, 12, 1),
            Self::SmallFolder => ("folder_small.png", 16, 12, 1),
            Self::LetterPile => ("letter_pile.png", 32, 11, 6),
            Self::RugMail => ("rug_mail.png", 32, 96, 3),
            Self::RugMachines => ("rug_machines.png", 32, 96, 3),
            Self::RugKitchen => ("rug_kitchen.png", 32, 96, 3),
            Self::Tv => ("tv.png", 96, 96, 2),
            Self::TvWide => ("tv_wide.png", 128, 96, 2),
            Self::GitStation => ("git_station.png", 64, 64, 2),
            Self::SofaBack => ("sofa_back.png", 96, 64, 1),
            Self::SofaBackWide => ("sofa_back_wide.png", 128, 64, 1),
            Self::Counter => ("counter.png", 64, 64, 2),
            Self::Bookshelf => ("bookshelf.png", 64, 64, 3),
            Self::Planter => ("planter.png", 64, 64, 1),
            Self::Beanbag => ("beanbag.png", 32, 32, 2),
            Self::Kitchenette => ("kitchenette.png", 96, 64, 2),
            Self::Fridge => ("fridge.png", 32, 64, 3),
            Self::SmallTable => ("small_table.png", 32, 32, 1),
            Self::SnackMachine => ("snack_machine.png", 32, 64, 4),
            Self::Pictures => ("pictures.png", 128, 64, 1),
            Self::Picture => ("picture.png", 32, 64, 4),
            Self::Dartboard => ("dartboard.png", 32, 32, 1),
            Self::Dart => ("dart.png", 12, 12, 2),
            Self::Steam => ("steam.png", 16, 14, STEAM_FRAMES as i32),
            Self::Partition => ("partition.png", 32, 64, 3),
            Self::Employee(avatar) => (
                EMPLOYEES[avatar.get() as usize - 1],
                TILE,
                TILE * EMPLOYEE_POSES,
                4,
            ),
        };
        SheetInfo {
            file,
            width,
            height,
            frames,
        }
    }
}

impl From<Skin> for Sheet {
    fn from(skin: Skin) -> Self {
        match skin {
            Skin::Terminal => Self::Terminal,
            Skin::Radar => Self::Radar,
            Skin::Cabinet => Self::Cabinet,
        }
    }
}
