//! Agents for the tests of the room.
#![allow(dead_code)]

use office_core::agent::{AgentSummary, Avatar, Desk, ProcessState, TurnState};
use office_core::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use office_core::ids::AgentId;
use office_core::machine::{
    Facing, Footprint, Inspector, MachineStatus, MachineView, Skin, Spot, Sprite,
};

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

/// An external machine in a bay.
pub fn machine(name: &str, x: u8) -> MachineView {
    MachineView {
        id: name.parse().unwrap(),
        name: name.to_owned(),
        sprite: Sprite::Skin(Skin::Radar),
        footprint: Footprint {
            x,
            y: 14,
            width: 2,
            height: 1,
        },
        spots: vec![
            Spot::new(x, 13, Facing::Down),
            Spot::new(x + 1, 13, Facing::Down),
        ],
        inspector: Inspector::Generic,
        status: MachineStatus::Ready,
        tools: Vec::new(),
        calls: Vec::new(),
        approval: None,
        secrets: Vec::new(),
    }
}
