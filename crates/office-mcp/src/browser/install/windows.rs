//! On Windows, the registry of the user has the path of the manifest for each browser.

use std::io;
use std::path::{Path, PathBuf};

use windows_registry::CURRENT_USER;

use super::{Browser, DATA_FOLDER, HostManifests, write};
use crate::browser::HOST_NAME;

const LOCAL_DATA: &str = "LOCALAPPDATA";
const SOFTWARE: &str = "Software";
const TEST_SOFTWARE: &str = r"Software\clanker-office-tests";
const HOSTS: &str = "NativeMessagingHosts";
/// The name, the key, and the folder with the profiles below the local data of the user.
const CHROMIUM_BROWSERS: [(&str, &str, &str); 3] = [
    (
        "Google Chrome",
        r"Google\Chrome",
        r"Google\Chrome\User Data",
    ),
    ("Chromium", "Chromium", r"Chromium\User Data"),
    (
        "Microsoft Edge",
        r"Microsoft\Edge",
        r"Microsoft\Edge\User Data",
    ),
];
const FIREFOX_KEY: &str = "Mozilla";
/// The name of the default value of a key.
const DEFAULT_VALUE: &str = "";

/// The places where the browsers have their files and their keys.
#[derive(Clone, Debug)]
pub struct Places {
    pub local_data: PathBuf,
    /// The key below `HKEY_CURRENT_USER` that has the keys of all programs.
    pub software: String,
}

impl Places {
    /// The places and the folder for the data of programs. `None` without a folder for local data.
    pub(super) fn from_env() -> Option<(Self, PathBuf)> {
        let data = std::env::var_os(LOCAL_DATA)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())?;
        let places = Self {
            local_data: data.clone(),
            software: SOFTWARE.to_owned(),
        };
        Some((places, data))
    }

    /// The keys do not touch the keys of the browsers.
    pub(super) fn below(folder: &Path) -> (Self, PathBuf) {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let data = folder.join("data");
        let places = Self {
            local_data: data.clone(),
            software: format!(r"{TEST_SOFTWARE}\{name}"),
        };
        (places, data)
    }

    /// Our own key of a browser. No other key is changed.
    pub fn key(&self, browser: &str) -> String {
        format!(r"{}\{browser}\{HOSTS}\{HOST_NAME}", self.software)
    }

    /// Chrome, Chromium and Edge get the host only if they have a profile. Firefox always gets it, because
    /// the Firefox of the Microsoft Store has its profile in another folder.
    pub(super) fn register(
        &self,
        manifests: &HostManifests,
    ) -> Vec<(&'static str, io::Result<()>)> {
        let folder = manifests.data.join(DATA_FOLDER);
        let register = |browser: Browser, key: &str| {
            let file = format!("{HOST_NAME}.{}.json", browser.folder());
            write(&folder, &file, &manifests.text(browser))?;
            let path = folder.join(file);
            let path = path.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
            CURRENT_USER
                .create(self.key(key))
                .and_then(|key| key.set_string(DEFAULT_VALUE, path))
                .map_err(|error| io::Error::other(error.message()))
        };
        let mut results: Vec<_> = CHROMIUM_BROWSERS
            .into_iter()
            .filter(|(_, _, profiles)| self.local_data.join(profiles).is_dir())
            .map(|(name, key, _)| (name, register(Browser::Chromium, key)))
            .collect();
        results.push((
            Browser::Firefox.name(),
            register(Browser::Firefox, FIREFOX_KEY),
        ));
        results
    }
}
