//! Typed IDs. The numbers start at 1, so `Option` replaces the zero of the C version.

use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

macro_rules! number_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(NonZeroU32);

        impl $name {
            pub const FIRST: Self = Self(NonZeroU32::MIN);

            /// `None` for zero.
            pub const fn new(value: u32) -> Option<Self> {
                match NonZeroU32::new(value) {
                    Some(value) => Some(Self(value)),
                    None => None,
                }
            }

            pub const fn get(self) -> u32 {
                self.0.get()
            }

            /// The ID after this one, or `None` when all IDs are used.
            pub fn next(self) -> Option<Self> {
                self.0.checked_add(1).map(Self)
            }

            /// The ID after `last`. The first ID follows `None`.
            pub fn after(last: Option<Self>) -> Option<Self> {
                last.map_or(Some(Self::FIRST), Self::next)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

number_id!(
    /// An agent of one floor. IDs start at 1 on each floor.
    AgentId
);
number_id!(
    /// The stable number of a floor in the Building Directory.
    FloorId
);
number_id!(
    /// A to-do of one floor. IDs are never used again.
    TodoId
);
number_id!(
    /// A ticket of one floor. IDs are never used again.
    TicketId
);
number_id!(
    /// A file in the printer of one floor. IDs are never used again.
    FileId
);
number_id!(
    /// A mail of one floor. IDs are never used again.
    MailId
);
number_id!(
    /// A comment on the work of one to-do.
    CommentId
);
number_id!(
    /// A saved command of a floor.
    CommandId
);
number_id!(
    /// A background job of one agent.
    JobId
);
number_id!(
    /// A question of an agent to the user.
    QuestionId
);
number_id!(
    /// A message between agents of one floor.
    MessageId
);

/// The longest machine ID that leaves space for a tool name.
pub const MACHINE_ID_MAX: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error(
    "The machine ID \"{0}\" is not valid. Use 1 to {MACHINE_ID_MAX} characters from a-z, 0-9, _ and -."
)]
pub struct MachineIdError(pub String);

/// The ID of a machine: `[a-z0-9_-]+`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MachineId(String);

impl MachineId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for MachineId {
    type Error = MachineIdError;

    fn try_from(text: String) -> Result<Self, MachineIdError> {
        let known = |c: u8| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
        if text.is_empty() || text.len() > MACHINE_ID_MAX || !text.bytes().all(known) {
            return Err(MachineIdError(text));
        }
        Ok(Self(text))
    }
}

impl FromStr for MachineId {
    type Err = MachineIdError;

    fn from_str(text: &str) -> Result<Self, MachineIdError> {
        text.to_owned().try_into()
    }
}

impl From<MachineId> for String {
    fn from(id: MachineId) -> Self {
        id.0
    }
}

impl fmt::Display for MachineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_start_at_one_and_end_at_the_limit() {
        assert_eq!(AgentId::new(0), None);
        assert_eq!(AgentId::after(None), AgentId::new(1));
        assert_eq!(AgentId::after(AgentId::new(6)), AgentId::new(7));
        assert_eq!(AgentId::after(AgentId::new(u32::MAX)), None);
        assert!(serde_json::from_str::<TodoId>("0").is_err());
        assert_eq!(serde_json::to_string(&TodoId::new(4)).unwrap(), "4");
    }

    #[test]
    fn machine_ids_use_a_small_character_set() {
        assert_eq!(
            "my-tool_2".parse::<MachineId>().unwrap().as_str(),
            "my-tool_2"
        );
        for text in ["", "Upper", "a b", "a/b", &"a".repeat(41)] {
            assert!(text.parse::<MachineId>().is_err(), "{text}");
        }
    }
}
