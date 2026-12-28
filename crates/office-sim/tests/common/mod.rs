//! Agents for the tests of the room.
#![allow(dead_code)]

use office_core::agent::{AgentSummary, Avatar, Desk, ProcessState, TurnState};
use office_core::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use office_core::ids::{AgentId, FloorId};
use office_core::machine::{Bay, Inspector, MachineStatus, MachineView, Skin, Sprite};

pub fn id(id: u32) -> AgentId {
    AgentId::new(id).unwrap()
}

pub fn agent(number: u32, desk: u8) -> AgentSummary {
    AgentSummary {
        id: id(number),
        name: format!("Agent {number}"),
        config: AgentConfig::new(Harness::Pi, "a/b", Thinking::Low).unwrap(),
        desk: Desk::new(desk).unwrap(),
        avatar: Avatar::new(desk).unwrap(),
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

/// The number of a floor. The floors 1 to 5 have all rooms.
pub fn floor(number: u32) -> FloorId {
    FloorId::new(number).unwrap()
}

pub fn bay(number: u8) -> Bay {
    Bay::try_from(number).unwrap()
}

/// An external machine in a bay.
pub fn machine(name: &str, bay: Bay) -> MachineView {
    MachineView {
        id: name.parse().unwrap(),
        name: name.to_owned(),
        sprite: Sprite::Skin(Skin::Radar),
        bay: Some(bay),
        inspector: Inspector::Generic,
        status: MachineStatus::Ready,
        tools: Vec::new(),
        calls: Vec::new(),
        approval: None,
        secrets: Vec::new(),
    }
}
