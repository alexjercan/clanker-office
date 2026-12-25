//! Child processes with their own process group.

use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use crate::launch::Launch;

/// The time between the request to end and the kill.
pub const STOP_GRACE: Duration = Duration::from_millis(300);
/// How often to look for the end of a process whose output is still open.
pub(crate) const EXIT_CHECK: Duration = Duration::from_millis(250);
#[cfg(unix)]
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
    #[cfg(unix)]
    group: Option<rustix::process::Pid>,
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
        #[cfg(unix)]
        command.process_group(0);
        let child = command.spawn()?;
        Ok(Self {
            #[cfg(unix)]
            group: child
                .id()
                .and_then(|id| rustix::process::Pid::from_raw(id.cast_signed())),
            child,
        })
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
    #[cfg(unix)]
    pub fn has_exited(&mut self) -> bool {
        use rustix::process::{WaitId, WaitIdOptions, waitid};
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        self.group
            .is_none_or(|id| !matches!(waitid(WaitId::Pid(id), options), Ok(None)))
    }

    #[cfg(not(unix))]
    pub fn has_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        if let Some(group) = self.group {
            // The only possible error is an empty group.
            let _ = rustix::process::kill_process_group(group, signal);
        }
    }

    /// Ask the group to end. Its output stays open.
    pub fn request_stop(&mut self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
        #[cfg(not(unix))]
        self.request_kill();
    }

    /// Kill the group. Its output stays open.
    pub fn request_kill(&mut self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::KILL);
        #[cfg(not(unix))]
        let _ = self.child.start_kill(); // The only error is a process that ended.
    }

    /// Kill the group and release its ID. It gives the exit code of the first process.
    async fn kill(mut self) -> Option<i32> {
        // Kill before the wait, because the wait releases the ID of the group.
        self.request_kill();
        #[cfg(unix)]
        {
            self.group = None;
        }
        self.child.wait().await.ok()?.code()
    }

    /// End the group: first with a request, then with a kill.
    pub async fn stop(mut self) {
        drop(self.child.stdin.take());
        self.request_stop();
        tokio::time::sleep(STOP_GRACE).await;
        self.kill().await;
    }

    /// Wait for the end of the first process, then kill the rest of its group.
    /// It gives the exit code. A signal gives `None`.
    pub async fn finish(mut self) -> Option<i32> {
        #[cfg(unix)]
        while !self.has_exited() {
            tokio::time::sleep(EXIT_POLL).await;
        }
        #[cfg(not(unix))]
        let _ = self.child.wait().await;
        self.kill().await
    }
}

#[cfg(unix)]
impl Drop for Process {
    fn drop(&mut self) {
        self.signal(rustix::process::Signal::KILL);
    }
}
