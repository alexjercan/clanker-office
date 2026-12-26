//! What the room and the inspector window show of a machine.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, MachineId};

/// The number of bays along the bottom of the room.
pub const BAY_COUNT: usize = 6;
const BAY_COLUMNS: [u8; BAY_COUNT] = [2, 7, 12, 17, 22, 27];
const BAY_ROW: u8 = 14;
const BAY_WIDTH: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Facing {
    Down,
    Up,
    Left,
    Right,
}

/// A tile where an employee uses a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    pub x: u8,
    pub y: u8,
    pub facing: Facing,
}

impl Spot {
    pub const fn new(x: u8, y: u8, facing: Facing) -> Self {
        Self { x, y, facing }
    }
}

/// The tiles that a machine blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Footprint {
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
}

/// One of the six places along the bottom of the room. The numbers start at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Bay(u8);

impl Bay {
    /// The bay of the ticket machine. No external machine can use it.
    pub const TICKETS: Self = Self(1);

    pub fn all() -> impl Iterator<Item = Self> {
        (1..).take(BAY_COUNT).map(Self)
    }

    /// The bay of the mail machine. No external machine can use it.
    pub const MAIL: Self = Self(2);

    /// The bays for the external machines.
    pub fn external() -> impl Iterator<Item = Self> {
        Self::all().filter(|bay| !matches!(*bay, Self::TICKETS | Self::MAIL))
    }

    pub const fn get(self) -> u8 {
        self.0
    }

    pub const fn footprint(self) -> Footprint {
        Footprint {
            x: BAY_COLUMNS[self.0 as usize - 1],
            y: BAY_ROW,
            width: BAY_WIDTH,
            height: 1,
        }
    }

    pub const fn spots(self) -> [Spot; 2] {
        let x = BAY_COLUMNS[self.0 as usize - 1];
        let spots = [
            Spot::new(x, BAY_ROW - 1, Facing::Down),
            Spot::new(x + 1, BAY_ROW - 1, Facing::Down),
        ];
        // An employee at the left place covers the number of the machine.
        if self.0 == Self::TICKETS.0 || self.0 == Self::MAIL.0 {
            [spots[1], spots[0]]
        } else {
            spots
        }
    }
}

impl TryFrom<u8> for Bay {
    type Error = String;

    fn try_from(number: u8) -> Result<Self, String> {
        if (1..=BAY_COUNT).contains(&usize::from(number)) {
            Ok(Self(number))
        } else {
            Err(format!(
                "Bay {number} does not exist. Use 1 to {BAY_COUNT}."
            ))
        }
    }
}

impl From<Bay> for u8 {
    fn from(bay: Bay) -> Self {
        bay.0
    }
}

impl fmt::Display for Bay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The look of an external machine without its own picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skin {
    #[default]
    Terminal,
    Radar,
    Cabinet,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sprite {
    Whiteboard,
    Printer,
    ServerRack,
    CoffeeTable,
    Tickets,
    Mail,
    Skin(Skin),
    /// A PNG file of the project.
    Picture(PathBuf),
}

/// The window that opens after a click on the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Inspector {
    Whiteboard,
    Printer,
    ServerRack,
    CoffeeTable,
    Tickets,
    Mail,
    Generic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineStatus {
    /// The user must approve the command first.
    NeedsApproval,
    /// The user refused the command.
    Refused,
    Starting,
    Ready,
    Failed(String),
}

impl MachineStatus {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::NeedsApproval => "Needs approval",
            Self::Refused => "Not allowed",
            Self::Starting => "Starting",
            Self::Ready => "Ready",
            Self::Failed(_) => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineTool {
    /// The name that the agents see.
    pub name: String,
    pub description: String,
}

/// A call that ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineCall {
    /// `None` for a test of the user.
    pub agent: Option<AgentId>,
    pub tool: String,
    /// JSON text.
    pub arguments: String,
    /// JSON or Markdown text. Secret values are hidden.
    pub result: String,
    pub failed: bool,
    /// Unix time in seconds.
    pub started_at: i64,
    pub duration_ms: u64,
}

/// A file of the project that the command names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApprovedFile {
    pub path: PathBuf,
    pub sha256: String,
}

/// All that the user must see before the command starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineApproval {
    /// Give this value back with the approval, so that the user approves what the window shows.
    pub hash: String,
    pub project: PathBuf,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Names of secret variables that the machine gets. Their values are not here.
    pub secrets: Vec<String>,
    pub files: Vec<ApprovedFile>,
    /// The command can use more files than the hash covers.
    pub note: Option<&'static str>,
    /// The user approved an earlier form of this machine.
    pub changed: bool,
}

/// The value of a secret variable. Its debug text does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(pub String);

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue")
    }
}

/// A secret variable of an external machine. The value never leaves the state folder and the process of the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretVariable {
    pub name: String,
    pub is_set: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineView {
    pub id: MachineId,
    pub name: String,
    pub sprite: Sprite,
    pub footprint: Footprint,
    pub spots: Vec<Spot>,
    pub inspector: Inspector,
    pub status: MachineStatus,
    pub tools: Vec<MachineTool>,
    /// Newest last.
    pub calls: Vec<MachineCall>,
    pub approval: Option<MachineApproval>,
    pub secrets: Vec<SecretVariable>,
}

/// All machines of a floor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachinesView {
    /// The fixed machines first, then the external machines from left to right.
    pub machines: Vec<MachineView>,
    /// Why the machine file of the project is not usable.
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bays_stand_along_the_bottom_wall() {
        let bays: Vec<Bay> = Bay::all().collect();
        assert_eq!(bays.len(), BAY_COUNT);
        assert_eq!(bays[4].footprint().x, 22);
        assert_eq!(
            bays[5].spots(),
            [
                Spot::new(27, 13, Facing::Down),
                Spot::new(28, 13, Facing::Down)
            ]
        );
        assert_eq!(
            Bay::try_from(7).unwrap_err(),
            "Bay 7 does not exist. Use 1 to 6."
        );
        assert!(Bay::try_from(0).is_err());
    }
}
