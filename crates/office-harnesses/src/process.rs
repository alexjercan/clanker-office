//! Child processes with their own process group.

#[cfg_attr(unix, path = "process/unix.rs")]
#[cfg_attr(windows, path = "process/windows.rs")]
mod group;

use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use self::group::Group;
use crate::launch::Launch;
use crate::usage::Family;

/// The time between the request to end and the kill.
pub const STOP_GRACE: Duration = Duration::from_millis(300);
/// How often to look for the end of a process whose output is still open.
pub(crate) const EXIT_CHECK: Duration = Duration::from_millis(250);
const EXIT_POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorOutput {
    /// The terminal of Clanker Office shows it.
    Inherit,
    Capture,
    Discard,
}

/// A process and all its children. When this value goes away, the whole group gets a kill.
#[derive(Debug)]
pub struct Process {
    child: Child,
    group: Group,
}

impl Process {
    /// It must run in a tokio runtime.
    pub fn start(launch: &Launch, folder: &Path, error: ErrorOutput) -> io::Result<Self> {
        let error = match error {
            ErrorOutput::Inherit => Stdio::inherit(),
            ErrorOutput::Capture => Stdio::piped(),
            ErrorOutput::Discard => Stdio::null(),
        };
        Self::spawn(launch, folder, Stdio::piped(), Stdio::piped(), error)
    }

    /// Start a process with piped input and discarded output.
    pub fn start_quiet(launch: &Launch, folder: &Path) -> io::Result<Self> {
        Self::spawn(launch, folder, Stdio::piped(), Stdio::null(), Stdio::null())
    }

    /// Start a process without input. Its output and its errors go to one pipe, in their order.
    pub fn start_merged(
        launch: &Launch,
        folder: &Path,
        output: io::PipeWriter,
    ) -> io::Result<Self> {
        let errors = output.try_clone()?;
        Self::spawn(launch, folder, Stdio::null(), output.into(), errors.into())
    }

    fn spawn(
        launch: &Launch,
        folder: &Path,
        input: Stdio,
        output: Stdio,
        error: Stdio,
    ) -> io::Result<Self> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.arguments)
            .env_clear()
            .envs(launch.environment.iter())
            .current_dir(folder)
            .stdin(input)
            .stdout(output)
            .stderr(error)
            .kill_on_drop(true);
        group::prepare(&mut command);
        let child = command.spawn()?;
        let group = Group::start(&child)?;
        Ok(Self { child, group })
    }

    /// For the numbers of the process and its children. `None` if the process ended.
    pub fn family(&self) -> Option<Family> {
        self.group.family()
    }

    pub fn take_input(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_output(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_errors(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Did the first process end? This does not release its ID, so a later signal cannot reach a stranger.
    pub fn has_exited(&mut self) -> bool {
        self.group.has_exited(&mut self.child)
    }

    /// Ask the group to end. Its output stays open.
    pub fn request_stop(&mut self) {
        // Windows has no signal for this, but the end of the input asks for the same.
        drop(self.child.stdin.take());
        self.group.ask_to_end();
    }

    /// Kill the group. Its output stays open.
    pub fn request_kill(&mut self) {
        self.group.kill();
    }

    /// Kill the group and release its ID. It gives the exit code of the first process.
    async fn kill(mut self) -> Option<i32> {
        // Kill before the wait, because the wait releases the ID of the group.
        self.group.kill();
        self.group.release();
        self.child.wait().await.ok()?.code()
    }

    /// End the group: first with a request, then with a kill.
    pub async fn stop(mut self) {
        self.request_stop();
        tokio::time::sleep(STOP_GRACE).await;
        self.kill().await;
    }

    /// Wait for the first process to end without releasing the group ID.
    pub async fn wait_for_exit(&mut self) {
        while !self.has_exited() {
            tokio::time::sleep(EXIT_POLL).await;
        }
    }

    /// Wait for the end of the first process, then kill the rest of its group.
    /// It gives the exit code. A signal gives `None`.
    pub async fn finish(mut self) -> Option<i32> {
        self.wait_for_exit().await;
        self.kill().await
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.group.kill();
    }
}
