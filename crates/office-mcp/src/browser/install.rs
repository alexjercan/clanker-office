//! Tell the browsers about the native host, and copy the extension to a folder that stays after an update.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::{CHROMIUM_ORIGIN, EXTENSION_NAME, FIREFOX_ID, HOST_NAME, HOST_PROGRAM};

#[cfg_attr(windows, path = "install/windows.rs")]
#[cfg_attr(not(windows), path = "install/unix.rs")]
mod platform;

pub use platform::Places;

/// Our folder below the data of the user.
const DATA_FOLDER: &str = "clanker-office-design";
const EXTENSION_MANIFEST: &str = "manifest.json";
const EXTENSION_FILES: [&str; 5] = [
    "background.js",
    "content.js",
    "popup.html",
    "popup.js",
    "protocol.js",
];

/// The kinds of browsers. They need different manifests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browser {
    Chromium,
    Firefox,
}

impl Browser {
    const ALL: [Self; 2] = [Self::Chromium, Self::Firefox];

    const fn name(self) -> &'static str {
        match self {
            Self::Chromium => "Chromium",
            Self::Firefox => "Firefox",
        }
    }

    /// The folder of the copied extension.
    const fn folder(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
        }
    }

    const fn extension_manifest(self) -> &'static str {
        match self {
            Self::Chromium => "manifest.chromium.json",
            Self::Firefox => "manifest.firefox.json",
        }
    }

    /// The key of the host manifest for the permitted extensions, and our extension.
    const fn caller(self) -> (&'static str, &'static str) {
        match self {
            Self::Chromium => ("allowed_origins", CHROMIUM_ORIGIN),
            Self::Firefox => ("allowed_extensions", FIREFOX_ID),
        }
    }
}

struct HostManifests<'a> {
    host_program: &'a Path,
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "Linux has a folder for each browser")
    )]
    data: &'a Path,
}

impl HostManifests<'_> {
    fn text(&self, browser: Browser) -> String {
        let (key, caller) = browser.caller();
        let manifest = json!({
            "name": HOST_NAME,
            "description": EXTENSION_NAME,
            "path": self.host_program,
            "type": "stdio",
            key: [caller],
        });
        format!("{manifest:#}\n")
    }
}

/// Where the files for the browsers go.
#[derive(Clone, Debug)]
pub struct BrowserFolders {
    pub places: Places,
    /// The folder for the data of all programs.
    pub data: PathBuf,
    pub host_program: PathBuf,
    /// The source files of the extension.
    pub extension: PathBuf,
}

impl BrowserFolders {
    /// The native host is in the folder of the app. `None` without a folder of the user.
    pub fn from_env(app: &Path, extension: PathBuf) -> Option<Self> {
        let (places, data) = Places::from_env()?;
        Some(Self {
            places,
            data,
            host_program: app.with_file_name(HOST_PROGRAM),
            extension,
        })
    }

    /// All places are private to a test.
    pub fn below(folder: &Path, host_program: PathBuf, extension: PathBuf) -> Self {
        let (places, data) = Places::below(folder);
        Self {
            places,
            data,
            host_program,
            extension,
        }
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
        let manifests = HostManifests {
            host_program: &self.host_program,
            data: &self.data,
        };
        for (browser, result) in self.places.register(&manifests) {
            if let Err(error) = result {
                problems.push(format!(
                    "Could not register the browser review host for {browser}: {error}"
                ));
            }
        }
        for browser in Browser::ALL {
            if let Err(error) = self.copy_extension(browser) {
                problems.push(format!(
                    "Could not copy the {EXTENSION_NAME} extension for {} from {}: {error}",
                    browser.name(),
                    self.extension.display()
                ));
            }
        }
        problems
    }

    fn copy_extension(&self, browser: Browser) -> io::Result<()> {
        let target = self.data.join(DATA_FOLDER).join(browser.folder());
        let read = |name: &str| fs::read_to_string(self.extension.join(name));
        for name in EXTENSION_FILES {
            write(&target, name, &read(name)?)?;
        }
        // The browser reads this file first, so write it last.
        let manifest = read(browser.extension_manifest())?;
        write(&target, EXTENSION_MANIFEST, &manifest)
    }
}

/// Replace a file that other programs read.
fn write(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    let path = folder.join(name);
    if fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(());
    }
    fs::create_dir_all(folder)?;
    let temporary = folder.join(format!("{name}.tmp"));
    fs::write(&temporary, text)?;
    fs::rename(temporary, path)
}
