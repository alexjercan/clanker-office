//! What the computer and single process families use now: processor, memory and graphics card.

mod gpu;
#[cfg_attr(unix, path = "usage/linux.rs")]
#[cfg_attr(windows, path = "usage/windows.rs")]
mod system;

pub use gpu::{Gpu, GpuReading};
pub use system::{Family, Reading};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}

/// Time of all processors since the start of the computer. The unit is the one of `FamilyUse::time`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTime {
    pub busy: u64,
    pub total: u64,
}

/// A process and all that it started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FamilyUse {
    /// The processor time until now. It also has the time of most children that ended.
    pub time: u64,
    pub memory: u64,
    pub processes: Vec<u32>,
    /// The system did not show all processes.
    pub partial: bool,
}
