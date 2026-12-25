//! What the user and other agents see of one agent.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::harness::{AgentConfig, ContextUsage, Harness};
use crate::ids::AgentId;

pub const DESK_COUNT: u8 = 8;
pub const AVATAR_COUNT: u8 = 8;
/// Two failures in sequence send an agent away.
pub const TURN_FAILURE_LIMIT: u8 = 2;
/// The text while the account probe runs.
pub const AWAY_CHECKING: &str = "Checking the agent account after a failure.";
/// The end of an away text for the user.
pub const AWAY_USER_HINT: &str = " Click Return to continue.";

macro_rules! place_number {
    ($(#[$doc:meta])* $name:ident, $count:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "u8", into = "u8")]
        pub struct $name(u8);

        impl $name {
            pub const FIRST: Self = Self(1);

            pub const fn new(value: u8) -> Option<Self> {
                if value >= 1 && value <= $count { Some(Self(value)) } else { None }
            }

            pub const fn get(self) -> u8 {
                self.0
            }

            pub fn all() -> impl Iterator<Item = Self> {
                (1..=$count).map(Self)
            }
        }

        impl TryFrom<u8> for $name {
            type Error = String;

            fn try_from(value: u8) -> Result<Self, String> {
                Self::new(value).ok_or_else(|| format!("{value} is not from 1 to {}", $count))
            }
        }

        impl From<$name> for u8 {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

place_number!(
    /// A desk of the room, from 1.
    Desk,
    DESK_COUNT
);
place_number!(
    /// The look of an employee, from 1.
    Avatar,
    AVATAR_COUNT
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TurnState {
    Idle,
    Active,
    Cancelling,
    /// The user sent a new prompt during a turn. The old turn must end first.
    Redirecting,
    Compacting,
}

impl TurnState {
    pub const fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// Is the command line tool running?
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProcessState {
    /// It stopped after an idle time, or it did not start yet. The next work starts it.
    Sleeping,
    /// It runs, but it does not take prompts yet.
    Starting,
    Running,
    /// It could not start, or it stopped because of an error.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AwayReason {
    HarnessUnavailable,
    StartFailed,
    Exited,
    SignedOut,
    UsageLimit,
    FailedTurns,
    FailedAfterReturn,
}

impl AwayReason {
    /// In the order of the numbers in the state files of the C version, from 1.
    pub const ALL: [Self; 7] = [
        Self::HarnessUnavailable,
        Self::StartFailed,
        Self::Exited,
        Self::SignedOut,
        Self::UsageLimit,
        Self::FailedTurns,
        Self::FailedAfterReturn,
    ];

    pub const fn text(self) -> &'static str {
        match self {
            Self::HarnessUnavailable => "harness unavailable",
            Self::StartFailed => "harness could not start",
            Self::Exited => "CLI exited",
            Self::SignedOut => "not signed in",
            Self::UsageLimit => "usage limit",
            Self::FailedTurns => "two failed turns",
            Self::FailedAfterReturn => "failed after return",
        }
    }

    /// The error of the last turn tells more than the reason. Only Pi has no other quota report.
    pub fn uses_detail(self, harness: Harness) -> bool {
        harness == Harness::Pi && matches!(self, Self::FailedTurns | Self::FailedAfterReturn)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Away {
    pub reason: AwayReason,
    /// The last error text. It replaces the text of the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Unix time in seconds of the automatic return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// The agent that leads the reports of this agent now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substitute: Option<AgentId>,
}

impl Away {
    pub fn reason_text(&self) -> &str {
        self.detail
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(self.reason.text())
    }

    /// `format_time` shows a Unix time as local time in the form "2026-01-31 14:05 CET".
    pub fn text(&self, name: &str, format_time: impl Fn(i64) -> String) -> String {
        match self.until {
            Some(until) => format!(
                "{name} is away: {}. Expected return: {}.",
                self.reason_text(),
                format_time(until)
            ),
            None => format!("{name} is away: {}.", self.reason_text()),
        }
    }
}

/// The state of an agent in the result of `list_agents`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Away,
    WaitingForUser,
    Sleeping,
    Active,
    Idle,
}

impl AgentState {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Away => "away",
            Self::WaitingForUser => "waiting_for_user",
            Self::Sleeping => "sleeping",
            Self::Active => "active",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSummary {
    pub id: AgentId,
    pub name: String,
    pub config: AgentConfig,
    pub desk: Desk,
    pub avatar: Avatar,
    /// The normal lead. It stays the same when that lead is away.
    pub parent: Option<AgentId>,
    /// The lead now. An agent without a lead can ask the user.
    pub reporting_to: Option<AgentId>,
    /// The agent replaces an away lead.
    pub acting_lead: bool,
    pub collapsed: bool,
    pub process: ProcessState,
    pub turn: TurnState,
    pub away: Option<Away>,
    /// The account probe runs after a failure.
    pub checking: bool,
    /// The agent has an open question.
    pub waiting: bool,
    /// A side question runs.
    pub side_question: bool,
    pub context: ContextUsage,
    /// Zero turns automatic compaction off.
    pub compact_threshold: u32,
    pub auto_claim_todos: bool,
    pub background_active: u32,
    /// Messages of other agents that wait for this agent.
    pub queued_messages: u32,
    /// What the agent does now, or why its tool failed.
    pub status: String,
}

impl AgentSummary {
    pub fn state(&self) -> AgentState {
        if self.away.is_some() {
            AgentState::Away
        } else if self.waiting {
            AgentState::WaitingForUser
        } else if matches!(self.process, ProcessState::Sleeping | ProcessState::Failed) {
            AgentState::Sleeping
        } else if self.turn.is_busy() || self.process == ProcessState::Starting {
            AgentState::Active
        } else {
            AgentState::Idle
        }
    }
}

/// Why a hire or an edit is not possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum AgentError {
    #[error("Enter a non-blank name on one line.")]
    Name,
    #[error("Initial instructions must be valid UTF-8 text without control characters.")]
    InitialPrompt,
    #[error("Auto-compact threshold is too large.")]
    Threshold,
    #[error("Invalid attached skills.")]
    Skills,
    #[error("Unknown agent")]
    Unknown,
    #[error("The agent to report to does not exist.")]
    UnknownParent,
    #[error("An agent cannot report to itself or to an agent below it.")]
    ParentCycle,
    #[error("All desks of the office are taken.")]
    NoDesk,
    #[error("This desk is taken.")]
    DeskTaken,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Thinking;

    fn summary() -> AgentSummary {
        AgentSummary {
            id: AgentId::FIRST,
            name: "Ada".into(),
            config: AgentConfig::new(Harness::Pi, "a/b", Thinking::Low).unwrap(),
            desk: Desk::FIRST,
            avatar: Avatar::FIRST,
            parent: None,
            reporting_to: None,
            acting_lead: false,
            collapsed: false,
            process: ProcessState::Running,
            turn: TurnState::Idle,
            away: None,
            checking: false,
            waiting: false,
            side_question: false,
            context: ContextUsage::default(),
            compact_threshold: 0,
            auto_claim_todos: false,
            background_active: 0,
            queued_messages: 0,
            status: String::new(),
        }
    }

    #[test]
    fn the_first_matching_state_wins() {
        let mut agent = summary();
        assert_eq!(agent.state(), AgentState::Idle);
        agent.turn = TurnState::Compacting;
        assert_eq!(agent.state(), AgentState::Active);
        agent.process = ProcessState::Sleeping;
        assert_eq!(agent.state(), AgentState::Sleeping);
        agent.waiting = true;
        assert_eq!(agent.state(), AgentState::WaitingForUser);
        agent.away = Some(Away {
            reason: AwayReason::Exited,
            detail: None,
            until: None,
            substitute: None,
        });
        assert_eq!(agent.state(), AgentState::Away);
    }

    #[test]
    fn away_texts_give_the_reason_and_the_return() {
        let mut away = Away {
            reason: AwayReason::UsageLimit,
            detail: None,
            until: Some(7),
            substitute: None,
        };
        let time = |at: i64| format!("T{at}");
        assert_eq!(
            away.text("Ada", time),
            "Ada is away: usage limit. Expected return: T7."
        );
        away = Away {
            reason: AwayReason::FailedTurns,
            detail: Some("No credit".into()),
            until: None,
            substitute: None,
        };
        assert_eq!(away.text("Ada", time), "Ada is away: No credit.");
        assert!(AwayReason::FailedTurns.uses_detail(Harness::Pi));
        assert!(!AwayReason::FailedTurns.uses_detail(Harness::Claude));
        assert!(!AwayReason::Exited.uses_detail(Harness::Pi));
    }

    #[test]
    fn desks_are_from_one_to_eight() {
        assert_eq!(Desk::new(0), None);
        assert_eq!(Desk::new(9), None);
        assert_eq!(Desk::all().count(), 8);
        assert!(serde_json::from_str::<Avatar>("9").is_err());
    }
}
