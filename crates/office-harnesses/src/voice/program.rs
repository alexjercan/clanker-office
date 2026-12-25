//! The microphone on Linux: the recorder of PipeWire writes its samples to a pipe.

use std::path::Path;

use tokio::io::AsyncReadExt;
use tokio::process::ChildStdout;
use tokio::time::Instant;

use super::{DictationError, Source};
use crate::environment::Environment;
use crate::launch::Launch;
use crate::process::{ErrorOutput, Process, STOP_GRACE};

/// The name of the recorder in messages.
pub const RECORDER: &str = "PipeWire";
pub(super) const RECORDER_PROGRAM: &str = "pw-record";
const RECORDER_ARGUMENTS: [&str; 8] = [
    "--raw",
    "--format",
    "s16",
    "--rate",
    "16000",
    "--channels",
    "1",
    "-",
];
const PART_BYTES: usize = 64 * 1024;

fn recorder(environment: &Environment) -> Option<Launch> {
    Some(Launch {
        program: environment.find_program(RECORDER_PROGRAM)?,
        arguments: RECORDER_ARGUMENTS.iter().map(Into::into).collect(),
        environment: environment.clone(),
    })
}

/// Why the microphone cannot start.
pub fn recorder_unavailable(environment: &Environment) -> Option<DictationError> {
    recorder(environment)
        .is_none()
        .then_some(DictationError::NoRecorder)
}

pub(super) struct Recorder {
    process: Process,
    output: ChildStdout,
    part: Vec<u8>,
    /// After a stop, the time to end the program by force.
    kill: Option<Instant>,
}

pub(super) fn open(
    folder: &Path,
    environment: &Environment,
    errors: ErrorOutput,
) -> Result<Recorder, DictationError> {
    let launch = recorder(environment).ok_or(DictationError::NoRecorder)?;
    let mut process = Process::start(&launch, folder, errors)
        .map_err(|error| DictationError::Start(error.to_string()))?;
    drop(process.take_input());
    let output = process.take_output().ok_or(DictationError::Read)?;
    Ok(Recorder {
        process,
        output,
        part: vec![0; PART_BYTES],
        kill: None,
    })
}

impl Source for Recorder {
    async fn read(&mut self, audio: &mut Vec<u8>) -> Result<usize, DictationError> {
        loop {
            let kill = self.kill;
            let kill_time = async {
                match kill {
                    Some(time) => tokio::time::sleep_until(time).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                count = self.output.read(&mut self.part) => {
                    let count = count.map_err(|_| DictationError::Read)?;
                    audio.extend_from_slice(&self.part[..count]);
                    return Ok(count);
                }
                () = kill_time => {
                    self.process.request_kill();
                    self.kill = Some(Instant::now() + STOP_GRACE);
                }
            }
        }
    }

    /// The recorder writes its last samples and ends.
    fn stop(&mut self) {
        self.process.request_stop();
        self.kill = Some(Instant::now() + STOP_GRACE);
    }

    /// The process group ends when the recorder is dropped.
    async fn close(&mut self) -> Result<(), DictationError> {
        Ok(())
    }
}
