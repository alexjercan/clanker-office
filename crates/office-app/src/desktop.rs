//! Open files with the default application of the desktop.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(windows)]
const OPENER: &str = "explorer";
#[cfg(not(any(windows, target_os = "macos")))]
const OPENER: &str = "xdg-open";

const FAILED: &str = "Could not open the file in its default application.";
/// The code of `explorer` does not tell if it worked.
const HAS_RESULT: bool = !cfg!(windows);

/// It starts the applications, and it collects their problems.
#[derive(Debug)]
pub struct Desktop {
    program: String,
    problems: (Sender<String>, Receiver<String>),
}

impl Default for Desktop {
    fn default() -> Self {
        Self::new(OPENER)
    }
}

impl Desktop {
    pub fn new(program: &str) -> Self {
        Self {
            program: program.into(),
            problems: mpsc::channel(),
        }
    }

    /// Open a file, and do not wait for the application.
    pub fn open(&self, path: &Path) {
        let problems = self.problems.0.clone();
        let fail = move |reason: &str| {
            // The receiver is gone only at the end of the app.
            let _ = problems.send(format!("{FAILED} {reason}"));
        };
        if !path.is_absolute() || !path.exists() {
            return fail(&format!("There is no file {}.", path.display()));
        }
        let mut command = Command::new(&self.program);
        command
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let program = self.program.clone();
        std::thread::spawn(move || match command.status() {
            Ok(status) if HAS_RESULT && !status.success() => {
                fail(&format!("{program} ended with {status}."));
            }
            Ok(_) => {}
            Err(error) => fail(&format!("{program}: {error}")),
        });
    }

    /// The problems since the last call.
    pub fn problems(&self) -> Vec<String> {
        self.problems.1.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn problem(desktop: &Desktop) -> String {
        let wait = Duration::from_secs(10);
        desktop.problems.1.recv_timeout(wait).unwrap()
    }

    #[test]
    fn a_missing_file_is_a_problem() {
        let desktop = Desktop::new("true");
        desktop.open(Path::new("/no/such/file"));
        assert_eq!(
            problem(&desktop),
            format!("{FAILED} There is no file /no/such/file.")
        );
        desktop.open(Path::new("relative"));
        assert!(problem(&desktop).starts_with(FAILED));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_application_is_a_problem() {
        let folder = std::env::temp_dir();
        let desktop = Desktop::new("false");
        desktop.open(&folder);
        assert!(problem(&desktop).contains("false ended with"));
        let desktop = Desktop::new("no-such-program-of-the-office");
        desktop.open(&folder);
        assert!(problem(&desktop).contains("no-such-program-of-the-office"));
    }
}
