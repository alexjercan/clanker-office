//! The live state of the floors: agents, turns, messages, jobs and their processes. It has no user interface.

mod agent;
mod away;
mod bridge_control;
mod command;
mod copies;
mod files;
mod floor;
mod git;
mod github;
mod hooks;
mod jobs;
mod mails;
mod office;
mod repository;
mod saver;
mod settings;
mod side;
mod state;
mod store;
mod text;

mod tickets;
pub mod tool_names;
mod turn;
mod utilization;
mod work;
mod works;

pub use office::{FLOOR_LIMIT, IDLE_SLEEP, IDLE_SLEEP_VARIABLE, Office, OfficeOptions, idle_sleep};
pub use settings::Settings;

mod rack_commands;
mod rack_queue;
mod rack_store;
