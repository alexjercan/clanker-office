//! Settings files of the user, for all floors.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::json;
use crate::state::{Folders, StateError, StateFolder};

pub const VOICE_DEFAULT_URL: &str = "http://127.0.0.1:10301/inference";
const VOICE_FILE: &str = "voice.json";
const VOICE_LOCK: &str = "voice.lock";

pub const THEME_FILE: &str = "theme";
pub const SOUNDS_FILE: &str = "sounds";
/// The project of the floor for the bug reports.
pub const REPORT_FLOOR_FILE: &str = "report-floor";
const LOOK_LOCK: &str = "look.lock";
const SOUNDS_ON: &str = "on";
const SOUNDS_OFF: &str = "off";
const THEME_PROBLEM: &str = "Could not read the saved theme.";
const SOUNDS_PROBLEM: &str = "Could not read the saved sound setting.";
const REPORT_FLOOR_PROBLEM: &str = "Could not read the saved floor for bug reports.";
const THEME_NOT_SAVED: &str = "Could not save the theme.";
const SOUNDS_NOT_SAVED: &str = "Could not save the sound setting.";
const REPORT_FLOOR_NOT_SAVED: &str = "Could not save the floor for bug reports.";
const REPORT_FLOOR_NOT_TEXT: &str = "Its path is not valid Unicode text.";
const SOUNDS_INVALID: &str = "The saved sound setting is not on or off.";

/// A loaded setting, and a text for the user if the source was not usable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded<T> {
    pub value: T,
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum VoiceError {
    #[error("Enter an HTTP or HTTPS endpoint URL without credentials.")]
    Url,
    #[error("Enter an environment variable name for the API key.")]
    KeyName,
    #[error("Speech-to-text endpoint not configured.")]
    NotConfigured,
    #[error("The API key environment variable is empty or missing.")]
    KeyMissing,
    #[error("The API key contains a line break.")]
    KeyLineBreak,
}

/// The speech-to-text service. An empty URL turns dictation off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceSettings {
    pub url: String,
    pub model: String,
    /// The name of the environment variable with the key. Never the key.
    #[serde(rename = "keyEnv")]
    pub key_env: String,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            url: VOICE_DEFAULT_URL.into(),
            model: String::new(),
            key_env: String::new(),
        }
    }
}

impl VoiceSettings {
    pub fn check(&self) -> Result<(), VoiceError> {
        if !self.url.is_empty() {
            let url = Url::parse(&self.url).map_err(|_| VoiceError::Url)?;
            let plain = url.username().is_empty() && url.password().is_none();
            if !matches!(url.scheme(), "http" | "https") || !url.has_host() || !plain {
                return Err(VoiceError::Url);
            }
        }
        let known = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if !self.key_env.chars().all(known)
            || self.key_env.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err(VoiceError::KeyName);
        }
        Ok(())
    }

    /// Check that a request can start. The result is the API key, if one is configured.
    pub fn key(
        &self,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<String>, VoiceError> {
        if self.url.is_empty() {
            return Err(VoiceError::NotConfigured);
        }
        self.check()?;
        if self.key_env.is_empty() {
            return Ok(None);
        }
        let key = variable(&self.key_env)
            .filter(|key| !key.is_empty())
            .ok_or(VoiceError::KeyMissing)?;
        if key.contains(['\r', '\n']) {
            return Err(VoiceError::KeyLineBreak);
        }
        Ok(Some(key))
    }

    fn parse(data: &[u8]) -> Result<Self, String> {
        let settings: Self = json::parse(data)?;
        settings.check().map_err(|error| error.to_string())?;
        Ok(settings)
    }

    /// The first call saves the defaults.
    pub fn load(folders: &Folders) -> Result<Loaded<Self>, String> {
        let folder = StateFolder::create(folders.app()).map_err(|error| error.to_string())?;
        let _lock = folder.lock(VOICE_LOCK).map_err(|error| error.to_string())?;
        if let Some(data) = folder.read(VOICE_FILE).map_err(|error| error.to_string())? {
            let value = Self::parse(&data)
                .map_err(|error| format!("{}: {error}", folder.file(VOICE_FILE).display()))?;
            return Ok(Loaded {
                value,
                warning: None,
            });
        }
        let value = Self::default();
        let warning = value
            .write(&folder)
            .err()
            .map(|error| format!("Could not save the default Office dictation settings. {error}"));
        Ok(Loaded { value, warning })
    }

    fn write(&self, folder: &StateFolder) -> Result<(), String> {
        let data = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        folder
            .replace(VOICE_FILE, &data)
            .map_err(|error| error.to_string())
    }

    pub fn save(&self, folders: &Folders) -> Result<(), String> {
        self.check().map_err(|error| error.to_string())?;
        let folder = StateFolder::create(folders.app()).map_err(|error| error.to_string())?;
        let _lock = folder.lock(VOICE_LOCK).map_err(|error| error.to_string())?;
        self.write(&folder)
    }
}

/// The look and the sound of the app, and the floor for bug reports. All floors and the start screen have the
/// same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookSettings {
    /// The ID of a theme. `None` means the default theme.
    pub theme: Option<String>,
    pub sounds: bool,
    /// The project that gets the bug reports. `None` until the user chooses one.
    pub report_floor: Option<PathBuf>,
}

/// Why the file of a setting is not usable, or does not have the newest value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookProblems {
    pub theme: Option<String>,
    pub sounds: Option<String>,
    pub report_floor: Option<String>,
}

impl LookProblems {
    pub fn text(&self) -> Option<String> {
        let problems: Vec<&str> = [&self.theme, &self.sounds, &self.report_floor]
            .into_iter()
            .filter_map(|problem| problem.as_deref())
            .collect();
        (!problems.is_empty()).then(|| problems.join(" "))
    }
}

impl Default for LookSettings {
    fn default() -> Self {
        Self {
            theme: None,
            sounds: true,
            report_floor: None,
        }
    }
}

impl LookSettings {
    /// A setting that is not usable gets its default value and a problem. Its file stays until the user
    /// changes the setting.
    pub fn load(folders: &Folders) -> Result<(Self, LookProblems), String> {
        let folder = StateFolder::create(folders.app()).map_err(|error| error.to_string())?;
        // The private-file check can fail while another app replaces the file, so the lock is better. The
        // files are complete without it too, so an app that keeps the lock does not hide the settings.
        let _lock = folder.lock_in_time(LOOK_LOCK).ok();
        let read = |name: &str, problem: &str| match folder.read(name) {
            Ok(data) => {
                let text = data.map(|data| String::from_utf8_lossy(&data).trim().to_owned());
                (text, None)
            }
            Err(error) => (None, Some(format!("{problem} {error}"))),
        };
        let (theme, theme_problem) = read(THEME_FILE, THEME_PROBLEM);
        let (sounds, mut sounds_problem) = read(SOUNDS_FILE, SOUNDS_PROBLEM);
        let (report_floor, report_floor_problem) = read(REPORT_FLOOR_FILE, REPORT_FLOOR_PROBLEM);
        let sounds = match sounds.as_deref() {
            None | Some(SOUNDS_ON) => true,
            Some(SOUNDS_OFF) => false,
            Some(_) => {
                sounds_problem = Some(SOUNDS_INVALID.to_owned());
                true
            }
        };
        let look = Self {
            theme: theme.filter(|theme| !theme.is_empty()),
            sounds,
            report_floor: report_floor
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
        };
        let problems = LookProblems {
            theme: theme_problem,
            sounds: sounds_problem,
            report_floor: report_floor_problem,
        };
        Ok((look, problems))
    }

    pub fn save_theme(folders: &Folders, theme: &str) -> Result<(), String> {
        Self::write(folders, THEME_FILE, theme)
            .map_err(|error| format!("{THEME_NOT_SAVED} {error}"))
    }

    pub fn save_sounds(folders: &Folders, on: bool) -> Result<(), String> {
        let text = if on { SOUNDS_ON } else { SOUNDS_OFF };
        Self::write(folders, SOUNDS_FILE, text)
            .map_err(|error| format!("{SOUNDS_NOT_SAVED} {error}"))
    }

    pub fn save_report_floor(folders: &Folders, project: &Path) -> Result<(), String> {
        let text = project
            .to_str()
            .ok_or_else(|| format!("{REPORT_FLOOR_NOT_SAVED} {REPORT_FLOOR_NOT_TEXT}"))?;
        Self::write(folders, REPORT_FLOOR_FILE, text)
            .map_err(|error| format!("{REPORT_FLOOR_NOT_SAVED} {error}"))
    }

    /// Each setting has its own file, so another app with old values cannot undo the other setting.
    fn write(folders: &Folders, name: &str, text: &str) -> Result<(), StateError> {
        let folder = StateFolder::create(folders.app())?;
        let _lock = folder.lock_in_time(LOOK_LOCK)?;
        folder.replace(name, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(root: &tempfile::TempDir) -> Folders {
        Folders::new(root.path().join("s"), root.path().join("c"))
    }

    fn voice(url: &str, key_env: &str) -> VoiceSettings {
        VoiceSettings {
            url: url.into(),
            model: String::new(),
            key_env: key_env.into(),
        }
    }

    #[test]
    fn voice_settings_are_checked() {
        for (url, key, result) in [
            ("", "", Ok(())),
            (VOICE_DEFAULT_URL, "API_KEY", Ok(())),
            ("https://example.com/v1", "", Ok(())),
            ("ftp://example.com", "", Err(VoiceError::Url)),
            ("http://user:pass@example.com", "", Err(VoiceError::Url)),
            ("example.com", "", Err(VoiceError::Url)),
            ("", "1KEY", Err(VoiceError::KeyName)),
            ("", "sk-secret", Err(VoiceError::KeyName)),
        ] {
            assert_eq!(voice(url, key).check(), result, "{url} {key}");
        }
    }

    #[test]
    fn the_key_comes_from_the_environment() {
        let with = |value: Option<&str>| {
            let value = value.map(String::from);
            voice(VOICE_DEFAULT_URL, "KEY").key(move |name| value.clone().filter(|_| name == "KEY"))
        };
        assert_eq!(with(Some("secret")), Ok(Some("secret".into())));
        assert_eq!(with(None), Err(VoiceError::KeyMissing));
        assert_eq!(with(Some("")), Err(VoiceError::KeyMissing));
        assert_eq!(with(Some("a\nb")), Err(VoiceError::KeyLineBreak));
        assert_eq!(voice("", "").key(|_| None), Err(VoiceError::NotConfigured));
        assert_eq!(voice(VOICE_DEFAULT_URL, "").key(|_| None), Ok(None));
    }

    #[test]
    fn voice_settings_are_saved() {
        let root = tempfile::tempdir().unwrap();
        let folders = folders(&root);
        let mut settings = VoiceSettings::load(&folders).unwrap();
        assert_eq!(settings.value, VoiceSettings::default());
        assert_eq!(settings.warning, None);
        settings.value.model = "n".into();
        settings.value.save(&folders).unwrap();
        assert_eq!(VoiceSettings::load(&folders).unwrap(), settings);
        assert_eq!(
            voice("x", "").save(&folders),
            Err(VoiceError::Url.to_string())
        );
        let app = StateFolder::create(folders.app()).unwrap();
        app.replace(VOICE_FILE, b"[]").unwrap();
        let error = VoiceSettings::load(&folders).unwrap_err();
        assert!(error.contains("voice.json: "), "{error}");
    }

    #[test]
    fn the_look_has_plain_files() {
        let root = tempfile::tempdir().unwrap();
        let folders = folders(&root);
        let load = || {
            let (look, problems) = LookSettings::load(&folders).unwrap();
            (look, problems.text())
        };
        assert_eq!(load(), (LookSettings::default(), None));
        LookSettings::save_theme(&folders, "retro-90s").unwrap();
        LookSettings::save_sounds(&folders, false).unwrap();
        // The files of an app without the floor for bug reports are complete.
        assert_eq!(load().0.report_floor, None);
        assert_eq!(load().1, None);
        LookSettings::save_report_floor(&folders, Path::new("/projects/my office")).unwrap();
        let settings = |sounds| LookSettings {
            theme: Some("retro-90s".into()),
            sounds,
            report_floor: Some("/projects/my office".into()),
        };
        assert_eq!(load(), (settings(false), None));
        // One damaged file does not change the other setting.
        let folder = StateFolder::create(folders.app()).unwrap();
        folder.replace(SOUNDS_FILE, b"loud").unwrap();
        assert_eq!(load(), (settings(true), Some(SOUNDS_INVALID.into())));
        // A new theme does not touch the damaged file.
        LookSettings::save_theme(&folders, "retro-90s").unwrap();
        assert_eq!(folder.read(SOUNDS_FILE).unwrap().unwrap(), b"loud");
    }
}
