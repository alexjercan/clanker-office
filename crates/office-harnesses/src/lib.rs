//! The command line tools of the agents: Claude, Pi, Codex, AGY and Copilot.
//!
//! `protocol` has the wire protocols as pure state machines. `session` runs one process with its protocol.
//! `fork` asks one question to a copy of a session. `probe` reads accounts and quotas. `voice` records and
//! transcribes speech.

pub mod environment;
pub mod fork;
mod json;
pub mod launch;
pub mod probe;
pub mod process;
pub mod protocol;
pub mod session;
pub mod usage;
pub mod voice;
