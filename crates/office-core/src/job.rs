//! What the user interface and the agents see of a background job.

use serde::{Deserialize, Serialize};

use crate::ids::JobId;

pub const RUNNING_LIMIT: usize = 4;
pub const HISTORY_LIMIT: usize = 16;
pub const RETENTION_SECONDS: i64 = 60 * 60;
pub const ARGUMENT_LIMIT: usize = 64;
pub const DEFAULT_TIMEOUT_SECONDS: u32 = 1800;
pub const MAX_TIMEOUT_SECONDS: u32 = 21600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Starting,
    Running,
    Cancelling,
    TimingOut,
    Finishing,
    Exited,
    Terminated,
    Cancelled,
    TimedOut,
    Failed,
}

impl JobState {
    /// The name in tool results.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::TimingOut => "timing_out",
            Self::Finishing => "finishing",
            Self::Exited => "exited",
            Self::Terminated => "terminated",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Failed => "failed",
        }
    }

    /// The process or its output is still open.
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued
                | Self::Starting
                | Self::Running
                | Self::Cancelling
                | Self::TimingOut
                | Self::Finishing
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobView {
    pub id: JobId,
    pub state: JobState,
    /// The program and all its arguments.
    pub argv: Vec<String>,
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    /// Unix time in seconds. `None` when the process did not start.
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// `None` when the process did not start.
    pub duration_ms: Option<u64>,
    /// It changes when the output changes.
    pub output_revision: u64,
}

impl JobView {
    /// The full command as one line. An argument with spaces or special characters is a JSON string.
    pub fn command_line(&self) -> String {
        let quoted = |word: &String| {
            let special = |c: char| c.is_ascii_control() || " \"'\\".contains(c);
            if word.is_empty() || word.contains(special) {
                serde_json::Value::from(word.as_str()).to_string()
            } else {
                word.clone()
            }
        };
        self.argv.iter().map(quoted).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOutput {
    pub text: String,
    /// The start of the output is not in `text`.
    pub truncated: bool,
    pub revision: u64,
}

/// "12.3s", "5m 00s" or "1h 05m".
pub fn duration_text(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    match seconds {
        0..=59 => format!("{}.{}s", seconds, milliseconds % 1000 / 100),
        60..=3599 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_have_two_units() {
        for (ms, text) in [
            (0, "0.0s"),
            (12_345, "12.3s"),
            (59_999, "59.9s"),
            (300_000, "5m 00s"),
            (3_900_000, "1h 05m"),
        ] {
            assert_eq!(duration_text(ms), text);
        }
    }

    #[test]
    fn the_command_line_shows_all_arguments() {
        let job = JobView {
            id: JobId::FIRST,
            state: JobState::Running,
            argv: ["bash", "-c", "echo 'a b'", ""].map(String::from).to_vec(),
            error: None,
            exit_code: None,
            started_at: None,
            ended_at: None,
            duration_ms: None,
            output_revision: 0,
        };
        assert_eq!(job.command_line(), r#"bash -c "echo 'a b'" """#);
        assert_eq!(
            serde_json::to_string(&JobState::TimingOut).unwrap(),
            "\"timing_out\""
        );
    }
}
