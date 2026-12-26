//! The machines of an office floor. Each machine has a place in the room, tools for the agents, and a window.
//!
//! `builtin` has the fixed machines. `external` runs the machines of `.office/machines.json`. `registry` has all
//! machines of one floor.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use office_core::event::Activity;
use office_core::host::FloorHost;
use office_core::ids::{AgentId, MachineId};
use office_core::machine::{Footprint, Inspector, MachineView, Spot, Sprite};
use serde_json::{Map, Value};

pub mod arguments;
pub mod builtin;
mod client;
pub mod config;
pub mod external;
pub mod registry;
pub mod tool;
pub mod trust;

pub use registry::{MachineOptions, Machines};
pub use tool::{Reply, Tool};
pub use trust::TrustStore;

/// One tool call of an agent.
pub struct Call {
    pub host: Arc<dyn FloorHost>,
    pub agent: AgentId,
    /// The name in `tools/list`.
    pub tool: String,
    pub arguments: Map<String, Value>,
}

pub type CallFuture = Pin<Box<dyn Future<Output = Reply> + Send>>;

pub trait OfficeMachine: Send + Sync {
    fn id(&self) -> &MachineId;
    fn name(&self) -> &str;
    fn sprite(&self) -> Sprite;
    /// The tiles that the machine blocks.
    fn footprint(&self) -> Footprint;
    /// Where employees use the machine. The first free spot is best.
    fn spots(&self) -> Vec<Spot>;
    fn inspector(&self) -> Inspector;
    /// Empty while the machine does not run.
    fn tools(&self) -> Arc<Vec<Tool>>;
    /// It sends the activity to the host, and runs in a tokio runtime.
    fn call(&self, call: Call) -> CallFuture;
    /// What the room shows for a call of this tool. `None`: the host sends it.
    fn activity(&self, tool: &str) -> Option<Activity>;
    fn view(&self) -> MachineView;
}
