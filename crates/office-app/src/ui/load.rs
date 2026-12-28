//! Values that another thread reads for a window.

use std::sync::mpsc::{Receiver, TryRecvError};

const NO_ANSWER: &str = "The office stopped the work.";

/// A value that another thread reads.
#[derive(Debug)]
pub struct Load<T> {
    pub value: Option<Result<T, String>>,
    pub waits: Option<Receiver<Result<T, String>>>,
    /// The time of the last answer.
    pub at: f64,
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self {
            value: None,
            waits: None,
            at: 0.0,
        }
    }
}

impl<T> Load<T> {
    pub fn request(&mut self, waits: Receiver<Result<T, String>>) {
        self.waits = Some(waits);
    }

    /// Returns true for an answer.
    pub fn poll(&mut self, elapsed: f64) -> bool {
        let Some(value) = poll(&mut self.waits) else {
            return false;
        };
        self.at = elapsed;
        self.value = Some(value);
        true
    }

    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()?.as_ref().ok()
    }

    pub fn problem(&self) -> Option<&str> {
        Some(self.value.as_ref()?.as_ref().err()?.as_str())
    }
}

/// The answer of another thread, if it is there.
pub fn poll<T>(waits: &mut Option<Receiver<Result<T, String>>>) -> Option<Result<T, String>> {
    let answer = match waits.as_ref()?.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(NO_ANSWER.to_owned()),
    };
    *waits = None;
    Some(answer)
}
