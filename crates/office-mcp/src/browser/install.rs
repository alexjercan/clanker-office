//! Tell the browsers about the native host, and copy the extension to a folder that stays after an update.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::{CHROMIUM_ORIGIN, FIREFOX_ID, HOST_NAME};

const CHROMIUM_PROFILES: [&str; 2] = ["chromium", "google-chrome"];
const CHROMIUM_HOSTS: &str = "NativeMessagingHosts";
const FIREFOX_HOME: &str = ".mozilla";
const FIREFOX_CONFIG: &str = "mozilla";
const FIREFOX_HOSTS: &str = "native-messaging-hosts";
const EXTENSION_FOLDER: &str = "clanker/extensions/chromium";
const EXTENSION_MANIFEST: &str = "manifest.chromium.json";
const EXTENSION_FILES: [&str; 5] = [
    "background.js",
    "content.js",
    "popup.html",
    "popup.js",
    "protocol.js",
];

/// The folders of the user that the browsers read. Tests give private folders.
#[derive(Clone, Debug)]
pub struct BrowserFolders {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    /// The path of `clanker-browser-host`.
    pub host_program: PathBuf,
    /// The source files of the extension.
    pub extension: PathBuf,
}

impl BrowserFolders {
    /// `None` without a home folder.
    #[cfg(unix)]
    pub fn from_env(host_program: PathBuf, extension: PathBuf) -> Option<Self> {
        let folder = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = folder("HOME")?;
        Some(Self {
            config: folder("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            data: folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
            home,
            host_program,
            extension,
        })
    }

    /// Browser review is only for Linux.
    #[cfg(not(unix))]
    pub fn from_env(_: PathBuf, _: PathBuf) -> Option<Self> {
        None
    }

    /// Install the files. Each problem is one text. Browser review still works with the files that are there.
    pub fn install(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.host_program.is_file() {
            problems.push(format!(
                "The browser review host is missing: {}",
                self.host_program.display()
            ));
        }
        for (browser, result) in [
            ("Chromium", self.register_chromium()),
            ("Firefox", self.register_firefox()),
        ] {
            if let Err(error) = result {
                problems.push(format!(
                    "Could not register the browser review host for {browser}: {error}"
                ));
            }
        }
        if let Err(error) = self.copy_extension() {
            problems.push(format!(
                "Could not copy the Chromium review extension from {}: {error}",
                self.extension.display()
            ));
        }
        problems
    }

    fn manifest(&self, callers: (&str, &str)) -> String {
        let (key, caller) = callers;
        let manifest = json!({
            "name": HOST_NAME,
            "description": "Clanker browser review",
            "path": self.host_program,
            "type": "stdio",
            key: [caller],
        });
        format!("{manifest:#}\n")
    }

    /// Only for browsers that already have a profile.
    fn register_chromium(&self) -> io::Result<()> {
        let manifest = self.manifest(("allowed_origins", CHROMIUM_ORIGIN));
        for profile in CHROMIUM_PROFILES {
            let folder = self.config.join(profile);
            if folder.is_dir() {
                write(&folder.join(CHROMIUM_HOSTS), &host_file(), &manifest)?;
            }
        }
        Ok(())
    }

    fn register_firefox(&self) -> io::Result<()> {
        let home = self.home.join(FIREFOX_HOME);
        if home.is_dir() || self.config.join(FIREFOX_CONFIG).is_dir() {
            let manifest = self.manifest(("allowed_extensions", FIREFOX_ID));
            write(&home.join(FIREFOX_HOSTS), &host_file(), &manifest)?;
        }
        Ok(())
    }

    fn copy_extension(&self) -> io::Result<()> {
        let target = self.data.join(EXTENSION_FOLDER);
        for name in EXTENSION_FILES {
            write(
                &target,
                name,
                &fs::read_to_string(self.extension.join(name))?,
            )?;
        }
        // The browser reads this file first, so write it last.
        let manifest = fs::read_to_string(self.extension.join(EXTENSION_MANIFEST))?;
        write(&target, "manifest.json", &manifest)
    }
}

fn host_file() -> String {
    format!("{HOST_NAME}.json")
}

/// Replace a file that other programs read.
fn write(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let temporary = folder.join(format!("{name}.tmp"));
    fs::write(&temporary, text)?;
    fs::rename(temporary, folder.join(name))
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn only_browsers_with_a_profile_get_the_host() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        fs::create_dir_all(place("config/chromium")).unwrap();
        fs::write(place("host"), "").unwrap();
        let folders = BrowserFolders {
            home: place("home"),
            config: place("config"),
            data: place("data"),
            host_program: place("host"),
            extension: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension")),
        };
        assert_eq!(folders.install(), Vec::<String>::new());
        let path = place("config/chromium/NativeMessagingHosts/com.clanker.review.json");
        let manifest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            manifest["path"].as_str().unwrap(),
            place("host").to_str().unwrap()
        );
        assert_eq!(manifest["allowed_origins"][0], CHROMIUM_ORIGIN);
        assert!(!place("config/google-chrome").exists() && !place("home").exists());
        assert!(place("data/clanker/extensions/chromium/manifest.json").is_file());

        fs::create_dir_all(place("home/.mozilla")).unwrap();
        fs::remove_file(place("host")).unwrap();
        let problems = folders.install();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("The browser review host is missing"));
        let path = place("home/.mozilla/native-messaging-hosts/com.clanker.review.json");
        let manifest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(manifest["allowed_extensions"][0], FIREFOX_ID);
    }
}
