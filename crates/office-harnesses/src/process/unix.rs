//! A process group of Unix.

use std::io;

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use tokio::process::{Child, Command};

use crate::usage::Family;

/// `None` after the ID of the group is free for other processes.
#[derive(Debug)]
pub struct Group(Option<Pid>);

/// Call it before the start.
pub fn prepare(command: &mut Command) {
    command.process_group(0);
}

impl Group {
    /// Call it directly after the start.
    #[allow(clippy::unnecessary_wraps, reason = "Windows can fail here")]
    pub fn start(child: &Child) -> io::Result<Self> {
        let id = child.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        Ok(Self(id))
    }

    fn signal(&self, signal: Signal) {
        if let Some(group) = self.0 {
            // The only possible error is an empty group.
            let _ = kill_process_group(group, signal);
        }
    }

    pub fn ask_to_end(&self) {
        self.signal(Signal::TERM);
    }

    pub fn kill(&self) {
        self.signal(Signal::KILL);
    }

    pub fn family(&self) -> Option<Family> {
        Family::new(self.0?.as_raw_nonzero().get().cast_unsigned())
    }

    /// The first process gives its ID back, so this value must not use it again.
    pub fn release(&mut self) {
        self.0 = None;
    }

    pub fn has_exited(&self, _: &mut Child) -> bool {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        self.0
            .is_none_or(|id| !matches!(waitid(WaitId::Pid(id), options), Ok(None)))
    }
}
