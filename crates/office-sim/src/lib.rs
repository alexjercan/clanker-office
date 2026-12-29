//! The room of an office: its map, the employees that walk in it, the light and the sound cues.
//!
//! This crate draws nothing. The caller gives the time, so the same calls have the same result each time.

pub mod cues;
pub mod decor;
pub mod elevator;
pub mod light;
pub mod map;
mod path;
pub mod plan;
pub mod sim;
