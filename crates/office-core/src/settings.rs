//! Settings files of the user and of each floor.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::json;
use crate::state::{Folders, StateFolder};

pub const VOICE_DEFAULT_URL: &str = "http://127.0.0.1:10301/inference";
const VOICE_FILE: &str = "voice.json";
const VOICE_LOCK: &str = "voice.lock";

/// Files of one floor.
pub const THEME_FILE: &str = "theme";
pub const SOUNDS_FILE: &str = "sounds";
const SOUNDS_ON: &str = "on";
const SOUNDS_OFF: &str = "off";
const THEME_PROBLEM: &str = "Could not read the saved theme.";
const SOUNDS_PROBLEM: &str = "Could not read the saved sound setting.";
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

/// The look and the sound of one floor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorSettings {
    /// The ID of a theme. `None` means the default theme.
    pub theme: Option<String>,
    pub sounds: bool,
}

impl Default for FloorSettings {
    fn default() -> Self {
        Self {
            theme: None,
            sounds: true,
        }
    }
}

impl FloorSettings {
    /// Read the settings of a floor. The floor can be closed. A setting that is not usable gets its default
    /// value and a warning.
    pub fn load(folder: &StateFolder) -> Loaded<Self> {
        let mut warnings = Vec::new();
        let mut read = |name: &str, problem: &str| match folder.read(name) {
            Ok(data) => data.map(|data| String::from_utf8_lossy(&data).trim().to_owned()),
            Err(error) => {
                warnings.push(format!("{problem} {error}"));
                None
            }
        };
        let theme = read(THEME_FILE, THEME_PROBLEM).filter(|theme| !theme.is_empty());
        let sounds = read(SOUNDS_FILE, SOUNDS_PROBLEM);
        let sounds = match sounds.as_deref() {
            None | Some(SOUNDS_ON) => true,
            Some(SOUNDS_OFF) => false,
            Some(_) => {
                warnings.push(SOUNDS_INVALID.to_owned());
                true
            }
        };
        Loaded {
            value: Self { theme, sounds },
            warning: (!warnings.is_empty()).then(|| warnings.join(" ")),
        }
    }

    pub const fn sounds_text(on: bool) -> &'static str {
        if on { SOUNDS_ON } else { SOUNDS_OFF }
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
    fn floor_settings_have_plain_files() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("f")).unwrap();
        let load = || {
            let loaded = FloorSettings::load(&folder);
            (loaded.value, loaded.warning)
        };
        assert_eq!(load(), (FloorSettings::default(), None));
        folder.replace(THEME_FILE, b"retro-90s\n").unwrap();
        folder
            .replace(SOUNDS_FILE, FloorSettings::sounds_text(false).as_bytes())
            .unwrap();
        let settings = |sounds| FloorSettings {
            theme: Some("retro-90s".into()),
            sounds,
        };
        assert_eq!(load(), (settings(false), None));
        // One damaged file does not change the other setting.
        folder.replace(SOUNDS_FILE, b"loud").unwrap();
        assert_eq!(load(), (settings(true), Some(SOUNDS_INVALID.into())));
    }
}
