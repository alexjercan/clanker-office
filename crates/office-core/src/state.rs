//! Private folders for the saved state.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;

#[cfg_attr(unix, path = "state/unix.rs")]
#[cfg_attr(windows, path = "state/windows.rs")]
mod private;

/// The state folder of this version.
pub const APP_FOLDER: &str = "clanker-office-v2";
/// The state folder of the C version, and the folder for the content of the user.
pub const OFFICE_FOLDER: &str = "clanker-office";
/// The state folder of the Clanker app.
pub const CLANKER_FOLDER: &str = "clanker";
const TEMPORARY_SUFFIX: &str = ".tmp";
/// Larger state files are not valid.
const FILE_MAX: u64 = 1 << 30;

#[derive(Debug, Error)]
pub enum StateError {
    #[error("Set HOME, or set {0} to an absolute path.")]
    NoHome(&'static str),
    #[error("{path}: {source}", path = path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is not private. Only its owner may have access to it.", path = .0.display())]
    NotPrivate(PathBuf),
    #[error("{path} is larger than 1 GiB.", path = .0.display())]
    TooLarge(PathBuf),
}

impl StateError {
    fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

type Result<T> = std::result::Result<T, StateError>;

/// The base folders of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    state: PathBuf,
    config: PathBuf,
}

impl Folders {
    pub fn new(state: impl Into<PathBuf>, config: impl Into<PathBuf>) -> Self {
        Self {
            state: state.into(),
            config: config.into(),
        }
    }

    #[cfg(unix)]
    pub fn from_env() -> Result<Self> {
        let find = |name: &'static str, fallback: &str| {
            let absolute = |path: &PathBuf| path.is_absolute();
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(absolute)
                .or_else(|| {
                    let home = std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .filter(absolute)?;
                    Some(home.join(fallback))
                })
                .ok_or(StateError::NoHome(name))
        };
        Ok(Self::new(
            find("XDG_STATE_HOME", ".local/state")?,
            find("XDG_CONFIG_HOME", ".config")?,
        ))
    }

    #[cfg(windows)]
    pub fn from_env() -> Result<Self> {
        const NAME: &str = "LOCALAPPDATA";
        let data = std::env::var_os(NAME)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or(StateError::NoHome(NAME))?;
        Ok(Self::new(data.clone(), data))
    }

    /// The state of this version.
    pub fn app(&self) -> PathBuf {
        self.state.join(APP_FOLDER)
    }

    /// The state of one project.
    pub fn floor(&self, project: &Path) -> PathBuf {
        self.app().join(project_key(project))
    }

    /// The state of the C version.
    pub fn old_app(&self) -> PathBuf {
        self.state.join(OFFICE_FOLDER)
    }

    /// The state of the C version for one project.
    pub fn old_floor(&self, project: &Path) -> PathBuf {
        self.old_app().join(project_key(project))
    }

    /// The state of the Clanker app. Both apps use its settings.
    pub fn clanker(&self) -> PathBuf {
        self.state.join(CLANKER_FOLDER)
    }

    /// Skills and prompts of the user.
    pub fn user_content(&self) -> PathBuf {
        self.config.join(OFFICE_FOLDER)
    }
}

/// SHA-256 of data that comes in parts.
#[derive(Clone, Default)]
pub struct Hasher(Sha256);

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn finish(self) -> String {
        let hash = self.0.finalize();
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Hasher::default();
    hasher.update(data);
    hasher.finish()
}

/// The full path of a file or folder that exists, without links.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize().map(private::usual_path)
}

/// The folder name of a project. The path must be resolved.
pub fn project_key(project: &Path) -> String {
    sha256_hex(project.as_os_str().as_encoded_bytes())
}

/// A folder that only the user can read. File names have no folder parts.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StateFolder {
    path: PathBuf,
}

/// It holds an exclusive lock until it is dropped.
#[derive(Debug)]
pub struct StateLock {
    file: File,
}

impl Drop for StateLock {
    fn drop(&mut self) {
        // Without this, the lock stays while a child process has a copy of the handle, before it starts
        // its program. If the unlock fails, the close of the file still ends the lock.
        let _ = self.file.unlock();
    }
}

impl StateFolder {
    /// Open a folder. Create it and its parents if they are missing.
    pub fn create(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        private::create_folder(&path).map_err(StateError::io(&path))?;
        Self::check(path)
    }

    /// Open a folder that exists. Nothing is written.
    pub fn open(path: impl Into<PathBuf>) -> Result<Option<Self>> {
        let path = path.into();
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            _ => Self::check(path).map(Some),
        }
    }

    fn check(path: PathBuf) -> Result<Self> {
        if private::is_private_folder(&path).map_err(StateError::io(&path))? {
            Ok(Self { path })
        } else {
            Err(StateError::NotPrivate(path))
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self, name: &str) -> PathBuf {
        debug_assert_eq!(
            Path::new(name).file_name(),
            Some(OsStr::new(name)),
            "a plain file name"
        );
        self.path.join(name)
    }

    fn open_file(&self, name: &str, options: &mut OpenOptions) -> Result<File> {
        let path = self.file(name);
        let file = private::options(options)
            .open(&path)
            .map_err(StateError::io(&path))?;
        if private::is_private_file(&file).map_err(StateError::io(&path))? {
            Ok(file)
        } else {
            Err(StateError::NotPrivate(path))
        }
    }

    /// Open a file. Create it if it is missing.
    fn create_or_open(&self, name: &str, options: &mut OpenOptions) -> Result<File> {
        let path = self.file(name);
        private::create_file(&path).map_err(StateError::io(&path))?;
        self.open_file(name, options)
    }

    /// `None` if there is no such file.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let file = match self.open_file(name, OpenOptions::new().read(true)) {
            Err(StateError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            file => file?,
        };
        let mut data = Vec::new();
        file.take(FILE_MAX + 1)
            .read_to_end(&mut data)
            .map_err(StateError::io(&self.file(name)))?;
        if data.len() as u64 > FILE_MAX {
            return Err(StateError::TooLarge(self.file(name)));
        }
        Ok(Some(data))
    }

    /// Replace the whole file. After a crash the file has the old or the new data.
    pub fn replace(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.file(name);
        let temporary = format!("{name}{TEMPORARY_SUFFIX}");
        // A crash can leave this file.
        self.remove(&temporary)?;
        let mut options = OpenOptions::new();
        let mut file = self.create_or_open(&temporary, options.write(true).truncate(true))?;
        file.write_all(data)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(self.file(&temporary), &path))
            .and_then(|()| private::sync_folder(&self.path))
            .map_err(StateError::io(&path))
    }

    /// Add data at the end. After an error the file has its old length.
    pub fn append(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.file(name);
        let mut options = OpenOptions::new();
        // Not the append mode: Windows then permits no change of the length.
        let mut file = self.create_or_open(name, options.read(true).write(true))?;
        let size = file.seek(SeekFrom::End(0)).map_err(StateError::io(&path))?;
        file.write_all(data)
            .and_then(|()| file.sync_all())
            .inspect_err(|_| {
                // The first error is more important than an error here.
                let _ = file.set_len(size);
            })
            .map_err(StateError::io(&path))
    }

    /// Create an empty private file. `None`: the name is in use.
    pub fn create_new(&self, name: &str) -> Result<Option<File>> {
        let path = self.file(name);
        if !private::create_file(&path).map_err(StateError::io(&path))? {
            return Ok(None);
        }
        self.open_file(name, OpenOptions::new().write(true))
            .map(Some)
    }

    /// Create an empty private file for output that comes in parts. An older file goes away.
    pub fn create_file(&self, name: &str) -> Result<File> {
        self.remove(name)?;
        self.create_or_open(name, OpenOptions::new().append(true))
    }

    /// Make a complete file of `create_file` read-only and give it its last name. After a crash the file is
    /// complete, or it still has its first name.
    pub fn seal(&self, file: &File, from: &str, to: &str) -> Result<()> {
        let path = self.file(to);
        let protect = || {
            let mut access = file.metadata()?.permissions();
            access.set_readonly(true);
            file.set_permissions(access)
        };
        protect()
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(self.file(from), &path))
            .and_then(|()| private::sync_folder(&self.path))
            .map_err(StateError::io(&path))
    }

    /// The names of all files and folders in it.
    pub fn names(&self) -> Result<Vec<String>> {
        let entries = fs::read_dir(&self.path).map_err(StateError::io(&self.path))?;
        entries
            .map(|entry| {
                let entry = entry.map_err(StateError::io(&self.path))?;
                Ok(entry.file_name().to_string_lossy().into_owned())
            })
            .collect()
    }

    /// Remove a file. A missing file is not an error.
    pub fn remove(&self, name: &str) -> Result<()> {
        let path = self.file(name);
        match private::permit_removal(&path).and_then(|()| fs::remove_file(&path)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(StateError::io(&path)(error))
            }
            _ => Ok(()),
        }
    }

    /// Remove a folder in this folder, with all files in it.
    pub fn remove_folder(&self, name: &str) -> Result<()> {
        let path = self.file(name);
        match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(StateError::io(&path)(error))
            }
            _ => Ok(()),
        }
    }

    fn lock_file(&self, name: &str) -> Result<File> {
        // Do not cut the file: the lock is on the file, not on its data.
        self.create_or_open(name, OpenOptions::new().read(true).write(true))
    }

    /// `None` if another process holds the lock.
    pub fn try_lock(&self, name: &str) -> Result<Option<StateLock>> {
        let file = self.lock_file(name)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(StateLock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(StateError::io(&self.file(name))(error)),
        }
    }

    /// Lock a file that exists, without a change of the folder. `Ok(None)`: another process holds the lock.
    /// `Ok(Some(None))`: there is no lock file, so there is no owner.
    pub fn try_lock_existing(&self, name: &str) -> Result<Option<Option<StateLock>>> {
        let file = match self.open_file(name, OpenOptions::new().read(true)) {
            Err(StateError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(Some(None));
            }
            file => file?,
        };
        match file.try_lock() {
            Ok(()) => Ok(Some(Some(StateLock { file }))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(StateError::io(&self.file(name))(error)),
        }
    }

    /// Wait for the lock. Use it only for short changes of shared files.
    pub fn lock(&self, name: &str) -> Result<StateLock> {
        let file = self.lock_file(name)?;
        file.lock().map_err(StateError::io(&self.file(name)))?;
        Ok(StateLock { file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn folder() -> (tempfile::TempDir, StateFolder) {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("a/b")).unwrap();
        (root, folder)
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn files_and_folders_are_private() {
        let (_root, folder) = folder();
        folder.replace("x", b"1").unwrap();
        folder.append("y", b"1").unwrap();
        assert_eq!(mode(folder.path()), 0o700);
        assert_eq!(mode(&folder.file("x")), 0o600);
        assert_eq!(mode(&folder.file("y")), 0o600);
        fs::set_permissions(folder.file("x"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(folder.read("x"), Err(StateError::NotPrivate(_))));
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            StateFolder::create(folder.path()),
            Err(StateError::NotPrivate(_))
        ));
    }

    #[test]
    fn links_are_refused() {
        let (_root, folder) = folder();
        folder.replace("x", b"1").unwrap();
        #[cfg(unix)]
        {
            symlink(folder.file("x"), folder.file("link")).unwrap();
            assert!(folder.read("link").is_err());
            assert!(folder.append("link", b"2").is_err());
        }
        fs::hard_link(folder.file("x"), folder.file("hard")).unwrap();
        assert!(matches!(folder.read("x"), Err(StateError::NotPrivate(_))));
    }

    #[test]
    fn files_are_replaced_appended_and_removed() {
        let (_root, folder) = folder();
        assert_eq!(folder.read("x").unwrap(), None);
        folder.append("x", b"a").unwrap();
        folder.append("x", b"b").unwrap();
        assert_eq!(folder.read("x").unwrap().unwrap(), b"ab");
        fs::write(folder.file("x.tmp"), b"old").unwrap();
        folder.replace("x", b"c").unwrap();
        assert_eq!(folder.read("x").unwrap().unwrap(), b"c");
        folder.remove("x").unwrap();
        folder.remove("x").unwrap();
        assert_eq!(folder.read("x").unwrap(), None);
        folder
            .create_new("x")
            .unwrap()
            .unwrap()
            .write_all(b"n")
            .unwrap();
        assert!(folder.create_new("x").unwrap().is_none());
        assert_eq!(folder.read("x").unwrap().unwrap(), b"n");
        let mut part = folder.create_file("part").unwrap();
        part.write_all(b"copy").unwrap();
        folder.seal(&part, "part", "copy").unwrap();
        drop(part);
        assert_eq!(folder.read("copy").unwrap().unwrap(), b"copy");
        assert!(fs::write(folder.file("copy"), b"new").is_err());
        let mut names = folder.names().unwrap();
        names.sort();
        assert_eq!(names, ["copy", "x"]);
        folder.remove("copy").unwrap();
        assert_eq!(folder.names().unwrap(), ["x"]);
        let inner = StateFolder::create(folder.path().join("inner")).unwrap();
        inner.append("y", b"1").unwrap();
        folder.remove_folder("inner").unwrap();
        folder.remove_folder("inner").unwrap();
        assert!(!inner.path().exists() && folder.file("x").exists());
    }

    #[test]
    fn a_copy_of_the_handle_does_not_keep_the_lock() {
        let (_root, folder) = folder();
        let lock = folder.try_lock("l").unwrap().unwrap();
        // A child process has such a copy until it starts its program.
        let _copy = lock.file.try_clone().unwrap();
        drop(lock);
        assert!(folder.try_lock("l").unwrap().is_some());
    }

    #[test]
    fn only_one_owner_has_the_lock() {
        let (_root, folder) = folder();
        let lock = folder.try_lock("l").unwrap().unwrap();
        assert!(folder.try_lock("l").unwrap().is_none());
        drop(lock);
        assert!(folder.try_lock("l").unwrap().is_some());
    }

    #[test]
    fn open_does_not_create() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("none");
        assert_eq!(StateFolder::open(&path).unwrap(), None);
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_of_everybody_is_refused() {
        let (root, folder) = folder();
        assert!(StateFolder::open(folder.path()).unwrap().is_some());
        // Files that other programs make have the access list of the system.
        fs::write(folder.file("shared"), b"1").unwrap();
        let access = std::process::Command::new("icacls")
            .arg(folder.file("shared"))
            .args(["/grant", "*S-1-1-0:F"])
            .output();
        assert!(access.is_ok(), "{access:?}");
        assert!(matches!(
            folder.read("shared"),
            Err(StateError::NotPrivate(_))
        ));
        let shared = root.path().join("shared");
        fs::create_dir(&shared).unwrap();
        assert!(matches!(
            StateFolder::create(&shared),
            Err(StateError::NotPrivate(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_resolved_path_has_the_usual_form() {
        let folder = tempfile::tempdir().unwrap();
        let path = resolve(folder.path()).unwrap();
        assert!(path.is_absolute() && !path.to_str().unwrap().starts_with(r"\\?"));
        assert_eq!(
            private::usual_path(PathBuf::from(r"\\?\UNC\server\share\a")),
            Path::new(r"\\server\share\a")
        );
    }

    #[test]
    fn the_project_key_is_the_hash_of_the_path() {
        let folders = Folders::new("/s", "/c");
        let key = "8a5edab282632443219e051e4ade2d1d5bbc671c781051bf1437897cbdfea0f1";
        assert_eq!(
            folders.floor(Path::new("/")),
            Path::new("/s/clanker-office-v2").join(key)
        );
        assert_eq!(
            folders.old_floor(Path::new("/")),
            Path::new("/s/clanker-office").join(key)
        );
        assert_eq!(folders.user_content(), Path::new("/c/clanker-office"));
    }
}
