//! On Linux, each browser has a folder for the manifests of its hosts.

use std::io;
use std::path::{Path, PathBuf};

use super::{Browser, HostManifests, write};
use crate::browser::HOST_NAME;

const CHROMIUM_PROFILES: [&str; 2] = ["chromium", "google-chrome"];
const CHROMIUM_HOSTS: &str = "NativeMessagingHosts";
const FIREFOX_HOME: &str = ".mozilla";
const FIREFOX_CONFIG: &str = "mozilla";
const FIREFOX_HOSTS: &str = "native-messaging-hosts";

/// The folders where the browsers have their files.
#[derive(Clone, Debug)]
pub struct Places {
    pub home: PathBuf,
    pub config: PathBuf,
}

fn folder(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

impl Places {
    /// The places and the folder for the data of programs. `None` without a home folder.
    pub(super) fn from_env() -> Option<(Self, PathBuf)> {
        let home = folder("HOME")?;
        let data = folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let config = folder("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        Some((Self { home, config }, data))
    }

    pub(super) fn below(folder: &Path) -> (Self, PathBuf) {
        let places = Self {
            home: folder.join("home"),
            config: folder.join("config"),
        };
        (places, folder.join("data"))
    }

    /// Only browsers that have a profile get the host.
    pub(super) fn register(
        &self,
        manifests: &HostManifests,
    ) -> Vec<(&'static str, io::Result<()>)> {
        let file = format!("{HOST_NAME}.json");
        let chromium = || {
            for profile in CHROMIUM_PROFILES {
                let folder = self.config.join(profile);
                if folder.is_dir() {
                    let hosts = folder.join(CHROMIUM_HOSTS);
                    write(&hosts, &file, &manifests.text(Browser::Chromium))?;
                }
            }
            Ok(())
        };
        let firefox = || {
            let home = self.home.join(FIREFOX_HOME);
            if home.is_dir() || self.config.join(FIREFOX_CONFIG).is_dir() {
                let hosts = home.join(FIREFOX_HOSTS);
                write(&hosts, &file, &manifests.text(Browser::Firefox))?;
            }
            Ok(())
        };
        vec![
            (Browser::Chromium.name(), chromium()),
            (Browser::Firefox.name(), firefox()),
        ]
    }
}
