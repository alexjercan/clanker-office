//! Ask one question to a temporary copy of a session. The agent does not see it.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use office_core::text;
use thiserror::Error;
use tokio::sync::mpsc;

use crate::protocol::{Action, Failure, OpenSession, TurnEnd};
use crate::session::{ProcessEvent, Session, SessionOptions, StartError, Started};

/// The time for one answer.
pub const ANSWER_TIME: Duration = Duration::from_secs(120);
/// A longer answer is cut.
pub const ANSWER_LIMIT: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ForkError {
    #[error(transparent)]
    Start(#[from] StartError),
    #[error(transparent)]
    Failed(#[from] Failure),
    #[error("The provider did not complete the answer.")]
    Incomplete,
    #[error("The provider returned an empty answer.")]
    Empty,
    #[error("Could not send the question.")]
    NotSent,
    #[error("Timed out waiting for the answer.")]
    Timeout,
    #[error("The question was cancelled.")]
    Cancelled,
}

pub struct Question {
    /// `open` must be a fork, and `mcp` must be `None`.
    pub session: SessionOptions,
    pub text: String,
    pub time: Duration,
}

/// The answer of the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub result: Result<String, ForkError>,
    /// The session file of the copy is still on the disk.
    pub warning: Option<String>,
}

async fn answer(
    session: &mut Session,
    events: &mut mpsc::Receiver<ProcessEvent>,
    first: Vec<Action>,
    question: &str,
) -> Result<String, ForkError> {
    let mut waiting = VecDeque::from(first);
    let mut answer = String::new();
    loop {
        while let Some(action) = waiting.pop_front() {
            match action {
                Action::Ready => {
                    waiting.extend(session.prompt(question).map_err(|_| ForkError::NotSent)?)
                }
                Action::Text { text, append } => {
                    // Only the last message is the answer.
                    if !append {
                        answer.clear();
                    }
                    // The text can be longer than the limit. Then the end cuts it.
                    if answer.len() <= ANSWER_LIMIT {
                        answer.push_str(&text);
                    }
                }
                Action::TurnEnded(TurnEnd::Completed(_)) if answer.is_empty() => {
                    return Err(ForkError::Empty);
                }
                Action::TurnEnded(TurnEnd::Completed(_)) => {
                    return Ok(text::truncate(&answer, ANSWER_LIMIT).into_owned());
                }
                Action::TurnEnded(TurnEnd::Cancelled) => return Err(ForkError::Incomplete),
                Action::TurnEnded(TurnEnd::Failed(message)) => {
                    return Err(Failure::new(message).into());
                }
                Action::Failed(failure) => return Err(failure.into()),
                _ => {}
            }
        }
        // The last event is always an end, so a closed channel is not normal.
        let event = events.recv().await.ok_or(ForkError::Incomplete)?;
        waiting.extend(session.receive(event));
    }
}

/// Remove only the file of this copy. Its name must end with the ID that Clanker chose.
fn remove_session_file(file: &str, copy: &str) -> Result<(), String> {
    let path = Path::new(file);
    if !path.is_absolute() || !file.ends_with(&format!("_{copy}.jsonl")) {
        return Err(format!(
            "Did not delete an unexpected forked session file: {file}"
        ));
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
            "Could not delete the forked session file {file}: {error}"
        )),
        _ => Ok(()),
    }
}

/// Start the copy, get one answer, and remove the copy. `cancelled` ends the question early.
/// Do not drop this future: a dropped question can leave the session file of Pi.
pub async fn ask(question: Question, cancelled: impl Future<Output = ()>) -> Answer {
    let failed = |error| Answer {
        result: Err(error),
        warning: None,
    };
    let OpenSession::Fork { copy, .. } = question.session.open.clone() else {
        return failed(ForkError::NotSent);
    };
    let Started {
        mut session,
        actions,
        mut events,
        family: _,
    } = match Session::start(question.session) {
        Ok(started) => started,
        Err(error) => return failed(error.into()),
    };
    let result = tokio::select! {
        result = answer(&mut session, &mut events, actions, &question.text) => result,
        () = cancelled => Err(ForkError::Cancelled),
        () = tokio::time::sleep(question.time) => Err(ForkError::Timeout),
    };
    let file = session.fork_file().map(str::to_owned);
    // The process can still write the file, so remove it after the end. An error here is a panic of the task.
    let _ = session.stop().await;
    let warning = file.and_then(|file| remove_session_file(&file, copy.as_str()).err());
    Answer { result, warning }
}
