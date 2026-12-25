//! Open files with the default application of the desktop.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(windows)]
const OPENER: &str = "The Windows shell";
#[cfg(not(any(windows, target_os = "macos")))]
const OPENER: &str = "xdg-open";

const FAILED: &str = "Could not open the file in its default application.";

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

/// Wait until the program ends.
#[cfg(not(windows))]
fn start(program: &str, path: &Path) -> Result<(), String> {
    use office_harnesses::environment::Environment;
    use std::process::{Command, Stdio};
    let status = Command::new(program)
        .arg(path)
        .env_clear()
        .envs(Environment::inherit().iter())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("{program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} ended with {status}."))
    }
}

#[cfg(windows)]
fn start(program: &str, path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    /// Larger results are good.
    const LAST_ERROR: usize = 32;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path has a zero at its end. The other pointers can be null.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as usize;
    if result > LAST_ERROR {
        Ok(())
    } else {
        Err(format!("{program} gave the error {result}."))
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
        let (program, path) = (self.program.clone(), path.to_owned());
        // Also the look at the disk can need a long time.
        std::thread::spawn(move || {
            if !path.is_absolute() || !path.exists() {
                return fail(&format!("There is no file {}.", path.display()));
            }
            if let Err(reason) = start(&program, &path) {
                fail(&reason);
            }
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
