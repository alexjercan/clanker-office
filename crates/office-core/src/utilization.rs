//! What the computer and the processes of a floor use.

use crate::ids::AgentId;
use crate::rack::JobKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProcessOwner {
    /// The harness of an agent, with all that it starts.
    Agent(AgentId),
    /// A job of an agent, or of the user.
    Job(JobKey),
}

/// Numbers of the complete computer or of some processes. `None`: the system does not tell it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// Percent of all processors together.
    pub cpu: Option<f32>,
    /// Bytes. The memory that processes share can count more than once.
    pub memory: Option<u64>,
    /// Percent.
    pub gpu: Option<f32>,
    /// Bytes.
    pub gpu_memory: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessUsage {
    pub owner: ProcessOwner,
    pub usage: Usage,
    /// The system did not show all processes of this owner.
    pub partial: bool,
}

/// The size of the files in bytes. A file with more than one name counts one time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskUsage {
    /// The project folder without its build output.
    pub project: u64,
    /// Folders such as `target` in the project.
    pub build: u64,
    /// The copies of the project for the work, with their build output.
    pub works: u64,
    pub printer: u64,
    /// The rest of the state of the floor.
    pub state: u64,
    /// Some files were not readable.
    pub partial: bool,
    /// Unix time in seconds.
    pub scanned_at: i64,
}

impl DiskUsage {
    pub const fn total(&self) -> u64 {
        self.project + self.build + self.works + self.printer + self.state
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UtilizationView {
    /// Unix time in seconds. `None` before the first numbers.
    pub at: Option<i64>,
    /// The complete computer, with this project.
    pub host: Usage,
    /// Bytes.
    pub memory_total: Option<u64>,
    pub gpu_memory_total: Option<u64>,
    /// The sum of `processes`.
    pub project: Usage,
    /// In the order of the owners.
    pub processes: Vec<ProcessUsage>,
    /// The last complete scan.
    pub disk: Option<DiskUsage>,
    pub scanning: bool,
}
