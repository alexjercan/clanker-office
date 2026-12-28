//! The real program under its own X server, with real input and fakes for the harnesses. It needs the
//! tools of `nix develop .#ci`.

#![cfg(target_os = "linux")]

#[path = "../../../office-engine/tests/common/mod.rs"]
mod world;

mod agents;
mod drop;
mod feedback;
mod floors;
mod git;
mod input;
mod life;
mod machines;
mod mails;
mod printer;
mod props;
mod screen;
mod settings;
mod storage;
mod tickets;
mod work;
