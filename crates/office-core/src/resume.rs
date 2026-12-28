//! Interrupted turns in the app state folder, shared by Office processes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::ids::AgentId;
use crate::json;
use crate::state::{Folders, StateFolder, StateLock};

const FILE: &str = "resume.json";
const LOCK: &str = "resume.lock";
const VERSION: u32 = 1;
const LOCK_WAIT: Duration = Duration::from_secs(1);
const LOCK_RETRY: Duration = Duration::from_millis(20);

pub type ResumeFloors = BTreeMap<PathBuf, BTreeSet<AgentId>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u32,
    floors: ResumeFloors,
}

#[derive(Clone)]
pub struct ResumeFile {
    folders: Folders,
}

impl ResumeFile {
    pub fn new(folders: Folders) -> Self {
        Self { folders }
    }

    /// A missing file has no interrupted turns.
    pub fn load(&self) -> Result<ResumeFloors, String> {
        let folder = StateFolder::open(self.folders.app()).map_err(|error| error.to_string())?;
        let Some(folder) = folder else {
            return Ok(ResumeFloors::new());
        };
        // The private-file check requires a single link. A replacement can
        // unlink the old file between opening it and checking its metadata.
        let _lock = lock(&folder)?;
        read(&folder)
    }

    pub fn agents(&self, project: &Path) -> Result<BTreeSet<AgentId>, String> {
        Ok(self.load()?.remove(project).unwrap_or_default())
    }

    pub fn remove(&self, project: &Path) -> Result<(), String> {
        self.set(project, BTreeSet::new())
    }

    pub fn set(&self, project: &Path, agents: BTreeSet<AgentId>) -> Result<(), String> {
        let folder = StateFolder::create(self.folders.app()).map_err(|error| error.to_string())?;
        let _lock = lock(&folder)?;
        let mut floors = read(&folder)?;
        if agents.is_empty() {
            if floors.remove(project).is_none() {
                return Ok(());
            }
        } else {
            if floors.get(project) == Some(&agents) {
                return Ok(());
            }
            floors.insert(project.to_owned(), agents);
        }
        let saved = Saved {
            version: VERSION,
            floors,
        };
        let data = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
        folder
            .replace(FILE, &data)
            .map_err(|error| error.to_string())
    }
}

fn lock(folder: &StateFolder) -> Result<StateLock, String> {
    let start = Instant::now();
    loop {
        if let Some(lock) = folder.try_lock(LOCK).map_err(|error| error.to_string())? {
            return Ok(lock);
        }
        let remaining = LOCK_WAIT.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(format!(
                "{}: timed out waiting for the lock.",
                folder.file(LOCK).display()
            ));
        }
        std::thread::sleep(LOCK_RETRY.min(remaining));
    }
}

fn read(folder: &StateFolder) -> Result<ResumeFloors, String> {
    let Some(data) = folder.read(FILE).map_err(|error| error.to_string())? else {
        return Ok(ResumeFloors::new());
    };
    let path = folder.file(FILE);
    let problem = |error| format!("{}: {error}", path.display());
    json::check_version(&data, VERSION).map_err(problem)?;
    let saved: Saved = json::parse(&data).map_err(problem)?;
    if saved
        .floors
        .iter()
        .any(|(path, ids)| !path.is_absolute() || ids.is_empty())
    {
        return Err(problem(
            "expected absolute floor paths with working agents".into(),
        ));
    }
    Ok(saved.floors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_can_be_updated_and_consumed_independently() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let file = ResumeFile::new(folders.clone());
        let first = root.path().join("first");
        let second = root.path().join("second");
        let agents = BTreeSet::from([AgentId::new(1).unwrap(), AgentId::new(3).unwrap()]);

        assert!(file.load().unwrap().is_empty());
        assert!(!folders.app().join(FILE).exists());
        file.set(&first, agents.clone()).unwrap();
        ResumeFile::new(folders.clone())
            .set(&second, agents.clone())
            .unwrap();
        assert_eq!(file.agents(&first).unwrap(), agents);
        file.remove(&first).unwrap();
        assert!(file.agents(&first).unwrap().is_empty());
        assert_eq!(
            file.load().unwrap(),
            BTreeMap::from([(second.clone(), agents)])
        );
        file.set(&second, BTreeSet::new()).unwrap();
        assert_eq!(
            std::fs::read(folders.app().join(FILE)).unwrap(),
            br#"{"version":1,"floors":{}}"#
        );
    }

    #[test]
    fn bad_or_unsupported_files_are_preserved() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let folder = StateFolder::create(folders.app()).unwrap();
        let file = ResumeFile::new(folders);
        for (data, error) in [
            (
                r#"{"version":2,"floors":{}}"#,
                "version: 2 is not supported",
            ),
            (
                r#"{"version":1,"floors":{"relative":[1]}}"#,
                "expected absolute floor paths",
            ),
            (r#"{"version":1,"floors":[]}"#, "floors: "),
        ] {
            folder.replace(FILE, data.as_bytes()).unwrap();
            assert!(file.load().unwrap_err().contains(error));
            assert!(file.remove(root.path()).is_err());
            assert_eq!(folder.read(FILE).unwrap().unwrap(), data.as_bytes());
        }
    }
}
