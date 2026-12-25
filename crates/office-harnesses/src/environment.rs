//! The environment variables for child processes.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

const PATH: &str = "PATH";
/// A launcher can set variables only for the window. Here are their names, with colons between them.
const WINDOW_VARIABLES: &str = "OFFICE_WINDOW_VARIABLES";

/// A copy of the environment. Tests give their own, so they never change the environment of the process.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Environment(BTreeMap<OsString, OsString>);

/// Windows does not distinguish `Path` from `PATH`.
fn key(name: impl Into<OsString>) -> OsString {
    let mut name = name.into();
    if cfg!(windows) {
        name.make_ascii_uppercase();
    }
    name
}

/// Can this user run the file?
#[cfg(unix)]
pub fn is_executable(path: &Path) -> bool {
    path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

#[cfg(not(unix))]
pub fn is_executable(path: &Path) -> bool {
    path.is_file()
}

impl Environment {
    /// The environment of this process, without the variables that are only for its window.
    pub fn inherit() -> Self {
        let mut all = Self(
            std::env::vars_os()
                .map(|(name, value)| (key(name), value))
                .collect(),
        );
        all.remove_window_variables();
        all
    }

    fn remove_window_variables(&mut self) {
        let names = self.get(WINDOW_VARIABLES).map(OsStr::to_string_lossy);
        let names = names.unwrap_or_default().into_owned();
        for name in names.split(':').chain([WINDOW_VARIABLES]) {
            self.remove(name);
        }
    }

    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.0.get(&key(name)).map(OsString::as_os_str)
    }

    pub fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.0.insert(key(name), value.into());
    }

    pub fn remove(&mut self, name: &str) {
        self.0.remove(&key(name));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&OsString, &OsString)> {
        self.0.iter()
    }

    /// Find a program on `PATH`.
    pub fn find_program(&self, name: &str) -> Option<PathBuf> {
        let suffix = std::env::consts::EXE_SUFFIX;
        let has_suffix = name.to_ascii_lowercase().ends_with(suffix);
        let file = format!("{name}{}", if has_suffix { "" } else { suffix });
        std::env::split_paths(self.get(PATH)?)
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join(&file))
            .find(|path| is_executable(path))
    }
}

/// The values can be secret, so print only the names.
impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variables_of_the_window_stay_here() {
        let mut environment = Environment::default();
        for name in ["GL", "DRIVER", "HOME"] {
            environment.set(name, "x");
        }
        environment.set(WINDOW_VARIABLES, "GL:DRIVER");
        environment.remove_window_variables();
        let names: Vec<_> = environment.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["HOME"]);
        environment.remove_window_variables();
        assert_eq!(environment.iter().count(), 1);
    }
}
