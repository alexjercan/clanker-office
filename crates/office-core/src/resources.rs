//! Find the files that ship with the program.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::state::resolve;

/// Set this to use another resource folder, such as the source tree.
pub const RESOURCES_VARIABLE: &str = "OFFICE_RESOURCES";
const INSTALLED_RESOURCES: &str = "../share/office";
const MARKER: &str = "assets/office/room.png";

#[derive(Debug, Error)]
pub enum ResourceError {
    #[error("Could not find the path of the program: {0}")]
    Program(std::io::Error),
    #[error("Could not find the Office resources in {0}.")]
    Missing(PathBuf),
}

/// The folder that contains `assets` and `extension`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resources(PathBuf);

impl Resources {
    /// Use the override if there is one. If not, use the folder next to the installed program.
    pub fn locate() -> Result<Self, ResourceError> {
        if let Some(folder) = std::env::var_os(RESOURCES_VARIABLE) {
            return Self::at(PathBuf::from(folder));
        }
        let program = std::env::current_exe().map_err(ResourceError::Program)?;
        let folder = program.parent().unwrap_or(Path::new("/"));
        Self::at(folder.join(INSTALLED_RESOURCES))
    }

    pub fn at(folder: PathBuf) -> Result<Self, ResourceError> {
        match resolve(&folder) {
            Ok(folder) if folder.join(MARKER).is_file() => Ok(Self(folder)),
            _ => Err(ResourceError::Missing(folder)),
        }
    }

    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_source_tree() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let resources = Resources::at(root).expect("source tree");
        assert!(resources.path("assets/Iosevka-Term.ttf").is_file());
    }

    #[test]
    fn reports_a_missing_folder() {
        let error = Resources::at(PathBuf::from("/nonexistent/office")).expect_err("missing");
        assert_eq!(
            error.to_string(),
            "Could not find the Office resources in /nonexistent/office."
        );
    }
}
