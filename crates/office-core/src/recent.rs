//! The list of the Building Directory: known projects and their stable floor numbers.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ids::FloorId;
use crate::json;
use crate::state::{Folders, StateFolder};

pub const RECENT_LIMIT: usize = 32;
const FILE: &str = "recent.json";
const LOCK: &str = "recent.lock";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentFloor {
    pub path: PathBuf,
    pub floor: FloorId,
}

/// Newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentFloors {
    next_floor: FloorId,
    floors: Vec<RecentFloor>,
}

impl Default for RecentFloors {
    fn default() -> Self {
        Self {
            next_floor: FloorId::FIRST,
            floors: Vec::new(),
        }
    }
}

/// The file of the C version.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldRecent {
    folders: Vec<PathBuf>,
}

impl RecentFloors {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let list: Self = json::parse(data)?;
        list.check()?;
        Ok(list)
    }

    fn check(&self) -> Result<(), String> {
        if self.floors.len() > RECENT_LIMIT {
            return Err(format!("floors has more than {RECENT_LIMIT} entries"));
        }
        let (mut paths, mut numbers) = (HashSet::new(), HashSet::new());
        for (index, entry) in self.floors.iter().enumerate() {
            let problem = if !entry.path.is_absolute() {
                "path is not absolute"
            } else if !paths.insert(&entry.path) {
                "path is there two times"
            } else if !numbers.insert(entry.floor) {
                "floor is there two times"
            } else if entry.floor >= self.next_floor {
                "floor is not less than next_floor"
            } else {
                continue;
            };
            return Err(format!("floors[{index}]: {problem}"));
        }
        Ok(())
    }

    /// The list of the C version. The oldest project gets the first floor.
    fn import(data: &[u8]) -> Result<Self, String> {
        let old: OldRecent = json::parse(data)?;
        let mut list = Self::default();
        for (index, path) in old.folders.iter().take(RECENT_LIMIT).enumerate().rev() {
            if !path.is_absolute() {
                return Err(format!("folders[{index}] is not an absolute path"));
            }
            list.visit(path, |_| false)
                .ok_or("There are no more floor numbers.")?;
        }
        Ok(list)
    }

    pub fn floors(&self) -> &[RecentFloor] {
        &self.floors
    }

    pub fn find(&self, path: &Path) -> Option<FloorId> {
        self.floors
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.floor)
    }

    /// Move a project to the front. A new project gets the next number.
    /// A full list drops its oldest entry that is not live.
    /// `None` means that all numbers are used.
    pub fn visit(&mut self, path: &Path, is_live: impl Fn(FloorId) -> bool) -> Option<FloorId> {
        let entry = match self.floors.iter().position(|entry| entry.path == path) {
            Some(index) => self.floors.remove(index),
            None => {
                let floor = self.next_floor;
                self.next_floor = floor.next()?;
                RecentFloor {
                    path: path.to_owned(),
                    floor,
                }
            }
        };
        let floor = entry.floor;
        self.floors.insert(0, entry);
        if self.floors.len() > RECENT_LIMIT
            && let Some(oldest) = self
                .floors
                .iter()
                .skip(1)
                .rposition(|entry| !is_live(entry.floor))
        {
            self.floors.remove(oldest + 1);
        }
        Some(floor)
    }

    /// The other floors keep their numbers.
    pub fn remove(&mut self, floor: FloorId) {
        self.floors.retain(|entry| entry.floor != floor);
    }
}

/// The file with the list. Other Office processes can change it too.
#[derive(Clone, Debug)]
pub struct RecentFile {
    folders: Folders,
}

impl RecentFile {
    pub fn new(folders: Folders) -> Self {
        Self { folders }
    }

    /// An invalid file stays as it is, and gives an error.
    pub fn load(&self) -> Result<RecentFloors, String> {
        self.change(|_| Ok(())).map(|(list, ())| list)
    }

    /// Add a project, or move it to the front.
    pub fn visit(
        &self,
        path: &Path,
        is_live: impl Fn(FloorId) -> bool,
    ) -> Result<(RecentFloors, FloorId), String> {
        self.change(|list| {
            list.visit(path, is_live)
                .ok_or_else(|| "There are no more floor numbers.".to_owned())
        })
    }

    pub fn remove(&self, floor: FloorId) -> Result<RecentFloors, String> {
        self.change(|list| {
            list.remove(floor);
            Ok(())
        })
        .map(|(list, ())| list)
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut RecentFloors) -> Result<T, String>,
    ) -> Result<(RecentFloors, T), String> {
        let folder = StateFolder::create(self.folders.app()).map_err(|error| error.to_string())?;
        let _lock = folder.lock(LOCK).map_err(|error| error.to_string())?;
        let name = |error: String| format!("{}: {error}", folder.file(FILE).display());
        let (old, mut list) = match folder.read(FILE).map_err(|error| error.to_string())? {
            Some(data) => {
                let list = RecentFloors::parse(&data).map_err(name)?;
                (Some(list.clone()), list)
            }
            None => (None, self.import()?),
        };
        let result = change(&mut list)?;
        if old.as_ref() != Some(&list) {
            let data = serde_json::to_vec(&list).map_err(|error| error.to_string())?;
            folder
                .replace(FILE, &data)
                .map_err(|error| error.to_string())?;
        }
        Ok((list, result))
    }

    fn import(&self) -> Result<RecentFloors, String> {
        let old = StateFolder::open(self.folders.old_app()).map_err(|error| error.to_string())?;
        let Some(folder) = old else {
            return Ok(RecentFloors::default());
        };
        match folder.read(FILE).map_err(|error| error.to_string())? {
            Some(data) => RecentFloors::import(&data)
                .map_err(|error| format!("{}: {error}", folder.file(FILE).display())),
            None => Ok(RecentFloors::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(list: &RecentFloors) -> Vec<u32> {
        list.floors.iter().map(|entry| entry.floor.get()).collect()
    }

    fn visit(list: &mut RecentFloors, path: &str) -> u32 {
        list.visit(Path::new(path), |_| false).unwrap().get()
    }

    #[test]
    fn floors_keep_their_numbers() {
        let mut list = RecentFloors::default();
        assert_eq!(
            [
                visit(&mut list, "/a"),
                visit(&mut list, "/b"),
                visit(&mut list, "/c")
            ],
            [1, 2, 3]
        );
        assert_eq!(visit(&mut list, "/a"), 1);
        assert_eq!(numbers(&list), [1, 3, 2]);
        list.remove(FloorId::new(3).unwrap());
        assert_eq!(visit(&mut list, "/c"), 4);
        assert_eq!(numbers(&list), [4, 1, 2]);
    }

    #[test]
    fn a_full_list_drops_the_oldest_floor_that_is_not_live() {
        let mut list = RecentFloors::default();
        for i in 1..=RECENT_LIMIT {
            visit(&mut list, &format!("/{i}"));
        }
        list.visit(Path::new("/new"), |floor| floor.get() <= 2)
            .unwrap();
        assert_eq!(list.floors.len(), RECENT_LIMIT);
        assert!(list.find(Path::new("/1")).is_some() && list.find(Path::new("/2")).is_some());
        assert!(list.find(Path::new("/3")).is_none());
    }

    #[cfg(unix)] // The paths are absolute only there.
    #[test]
    fn the_file_has_the_specified_form() {
        let mut list = RecentFloors::default();
        visit(&mut list, "/abs/path");
        let text = serde_json::to_string(&list).unwrap();
        assert_eq!(
            text,
            r#"{"next_floor":2,"floors":[{"path":"/abs/path","floor":1}]}"#
        );
        assert_eq!(RecentFloors::parse(text.as_bytes()), Ok(list));
        for (text, error) in [
            (
                r#"{"next_floor":2,"floors":[{"path":"a","floor":1}]}"#,
                "floors[0]: path is not absolute",
            ),
            (
                r#"{"next_floor":1,"floors":[{"path":"/a","floor":1}]}"#,
                "floors[0]: floor is not less",
            ),
            (
                r#"{"next_floor":2,"floors":[{"path":"/a","floor":0}]}"#,
                "floors[0].floor: ",
            ),
        ] {
            let found = RecentFloors::parse(text.as_bytes()).unwrap_err();
            assert!(found.starts_with(error), "{found}");
        }
    }

    #[cfg(unix)] // The paths are absolute only there.
    #[test]
    fn an_invalid_file_stays() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let file = RecentFile::new(folders.clone());
        assert_eq!(
            file.visit(Path::new("/a"), |_| false).unwrap().1,
            FloorId::FIRST
        );
        assert_eq!(
            file.load().unwrap().find(Path::new("/a")),
            Some(FloorId::FIRST)
        );
        let folder = StateFolder::create(folders.app()).unwrap();
        folder.replace(FILE, b"{}").unwrap();
        assert!(
            file.visit(Path::new("/b"), |_| false)
                .unwrap_err()
                .contains("recent.json: ")
        );
        assert_eq!(folder.read(FILE).unwrap().unwrap(), b"{}");
    }

    #[cfg(unix)] // The paths are absolute only there.
    #[test]
    fn the_list_of_the_c_version_is_imported_once() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let old = StateFolder::create(folders.old_app()).unwrap();
        old.replace(FILE, br#"{"folders":["/new","/old"]}"#)
            .unwrap();
        let file = RecentFile::new(folders);
        let list = file.load().unwrap();
        assert_eq!(
            list.floors()[0],
            RecentFloor {
                path: "/new".into(),
                floor: FloorId::new(2).unwrap()
            }
        );
        assert_eq!(numbers(&list), [2, 1]);
        old.replace(FILE, br#"{"folders":[]}"#).unwrap();
        assert_eq!(numbers(&file.load().unwrap()), [2, 1]);
    }
}
