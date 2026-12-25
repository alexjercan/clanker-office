//! The model list of each harness.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::harness::{ConfigError, Harness};
use crate::json;
use crate::settings::{Loaded, SeedTexts, seed};
use crate::state::{Folders, StateFolder};
use crate::text::has_line_control_characters;

pub const MODEL_LIMIT: usize = 32;
const FILE: &str = "models.json";
const LOCK: &str = "models.lock";

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ModelError {
    #[error(transparent)]
    Id(ConfigError),
    #[error("Enter a valid display name.")]
    Label,
    #[error("This model ID is already in the list.")]
    Duplicate,
    #[error("This harness has reached the model limit.")]
    Limit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl Model {
    /// The name on the screen.
    pub fn name(&self) -> &str {
        if self.label.is_empty() {
            &self.id
        } else {
            &self.label
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelCatalog {
    lists: BTreeMap<Harness, Vec<Model>>,
}

const DEFAULTS: &[(Harness, &str, &str)] = &[
    (
        Harness::Pi,
        "gemma/gemma-4-12B-it-qat",
        "Gemma 4 12B (llama.cpp)",
    ),
    (Harness::Claude, "opus", "Claude Opus"),
    (Harness::Claude, "sonnet", "Claude Sonnet"),
    (Harness::Claude, "haiku", "Claude Haiku"),
    (Harness::Agy, "gemini-4-neon", "Gemini 4 Neon"),
    (Harness::Codex, "gpt-6.2-sol", "GPT 6.2 Sol"),
    (Harness::Codex, "gpt-6-luna", "GPT 6 Luna"),
    (Harness::Copilot, "auto", "Copilot Auto"),
];

impl ModelCatalog {
    pub fn defaults() -> Self {
        let mut catalog = Self::default();
        for (harness, id, label) in DEFAULTS {
            let model = Model {
                id: (*id).into(),
                label: (*label).into(),
            };
            catalog.lists.entry(*harness).or_default().push(model);
        }
        catalog
    }

    pub fn models(&self, harness: Harness) -> &[Model] {
        self.lists.get(&harness).map_or(&[], Vec::as_slice)
    }

    pub fn add(&mut self, harness: Harness, model: Model) -> Result<(), ModelError> {
        harness.check_model(&model.id).map_err(ModelError::Id)?;
        if has_line_control_characters(&model.label) {
            return Err(ModelError::Label);
        }
        let list = self.lists.entry(harness).or_default();
        if list.iter().any(|known| known.id == model.id) {
            return Err(ModelError::Duplicate);
        }
        if list.len() == MODEL_LIMIT {
            return Err(ModelError::Limit);
        }
        list.push(model);
        Ok(())
    }

    pub fn remove(&mut self, harness: Harness, id: &str) {
        if let Some(list) = self.lists.get_mut(&harness) {
            list.retain(|model| model.id != id);
        }
    }

    fn parse(data: &[u8]) -> Result<Self, String> {
        // A map with text keys gives better error texts.
        let lists: BTreeMap<String, Vec<Model>> = json::parse(data)?;
        let mut catalog = Self::default();
        for (harness, list) in lists {
            let harness: Harness = harness
                .parse()
                .map_err(|error: ConfigError| error.to_string())?;
            for (index, model) in list.into_iter().enumerate() {
                catalog
                    .add(harness, model)
                    .map_err(|error| format!("{harness}[{index}]: {error}"))?;
            }
        }
        Ok(catalog)
    }

    fn write(&self, folder: &StateFolder) -> Result<(), String> {
        // The user can edit this file, so all lists are there.
        let lists: BTreeMap<_, _> = Harness::ALL
            .map(|harness| (harness, self.models(harness)))
            .into();
        let data = serde_json::to_vec_pretty(&lists).map_err(|error| error.to_string())?;
        folder
            .replace(FILE, &data)
            .map_err(|error| error.to_string())
    }

    fn open(folders: &Folders) -> Result<(StateFolder, crate::state::StateLock), String> {
        let folder = StateFolder::create(folders.app());
        let result = folder.and_then(|folder| {
            let lock = folder.lock(LOCK)?;
            Ok((folder, lock))
        });
        result.map_err(|error| format!("Could not open the model catalog. {error}"))
    }

    fn read(folders: &Folders, folder: &StateFolder) -> Result<Loaded<Self>, String> {
        if let Some(data) = folder
            .read(FILE)
            .map_err(|error| format!("Could not read models.json. {error}"))?
        {
            let value = Self::parse(&data).map_err(|error| {
                format!("Fix the invalid model catalog in models.json. {error}")
            })?;
            return Ok(Loaded {
                value,
                warning: None,
            });
        }
        const TEXTS: SeedTexts = SeedTexts {
            subject: "model catalog",
            verb: "is",
            fallback: "Using default models.",
        };
        match seed(folders, folder, FILE, &TEXTS, Self::parse) {
            Ok(Some(value)) => Ok(Loaded {
                value,
                warning: None,
            }),
            Ok(None) => {
                let value = Self::defaults();
                let warning = value
                    .write(folder)
                    .err()
                    .map(|error| format!("Could not create models.json. {error}"));
                Ok(Loaded { value, warning })
            }
            Err(warning) => Ok(Loaded {
                value: Self::defaults(),
                warning: Some(warning),
            }),
        }
    }

    /// The first call copies the catalog of an older app, or saves the defaults.
    pub fn load(folders: &Folders) -> Result<Loaded<Self>, String> {
        let (folder, _lock) = Self::open(folders)?;
        Self::read(folders, &folder)
    }

    /// Read the file again, change it and save it. Another process can change it too.
    pub fn change(
        folders: &Folders,
        change: impl FnOnce(&mut Self) -> Result<(), ModelError>,
    ) -> Result<Self, String> {
        let (folder, _lock) = Self::open(folders)?;
        let mut catalog = Self::read(folders, &folder)?.value;
        change(&mut catalog).map_err(|error| error.to_string())?;
        catalog
            .write(&folder)
            .map_err(|error| format!("Could not save models.json. {error}"))?;
        Ok(catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, label: &str) -> Model {
        Model {
            id: id.into(),
            label: label.into(),
        }
    }

    #[test]
    fn models_are_checked() {
        let mut catalog = ModelCatalog::defaults();
        assert_eq!(catalog.models(Harness::Claude).len(), 3);
        assert_eq!(
            catalog.add(Harness::Pi, model("x", "")),
            Err(ModelError::Id(ConfigError::PiModel))
        );
        assert_eq!(
            catalog.add(Harness::Claude, model("opus", "")),
            Err(ModelError::Duplicate)
        );
        assert_eq!(
            catalog.add(Harness::Claude, model("x", "a\nb")),
            Err(ModelError::Label)
        );
        catalog.add(Harness::Codex, model("opus", "")).unwrap();
        assert_eq!(catalog.models(Harness::Codex)[2].name(), "opus");
        for i in catalog.models(Harness::Agy).len()..MODEL_LIMIT {
            catalog
                .add(Harness::Agy, model(&format!("m{i}"), ""))
                .unwrap();
        }
        assert_eq!(
            catalog.add(Harness::Agy, model("last", "")),
            Err(ModelError::Limit)
        );
    }

    #[test]
    fn changes_are_saved() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let loaded = ModelCatalog::load(&folders).unwrap();
        assert_eq!(
            loaded,
            Loaded {
                value: ModelCatalog::defaults(),
                warning: None
            }
        );
        ModelCatalog::change(&folders, |catalog| {
            catalog.remove(Harness::Claude, "opus");
            catalog.add(Harness::Claude, model("new", "New"))
        })
        .unwrap();
        let catalog = ModelCatalog::load(&folders).unwrap().value;
        let ids: Vec<_> = catalog
            .models(Harness::Claude)
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids, ["sonnet", "haiku", "new"]);
    }

    #[test]
    fn an_invalid_file_is_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let folder = StateFolder::create(folders.app()).unwrap();
        for (text, problem) in [
            (r#"{"other":[]}"#, "other"),
            (
                r#"{"pi":[{"id":"x"}]}"#,
                "pi[0]: Enter a Pi model ID in provider/model format.",
            ),
            (
                r#"{"claude":[{"id":"x"},{"id":"x"}]}"#,
                "claude[1]: This model ID is already in the list.",
            ),
            (r#"{"claude":[{"name":"x"}]}"#, "claude[0]"),
        ] {
            folder.replace(FILE, text.as_bytes()).unwrap();
            let error = ModelCatalog::load(&folders).unwrap_err();
            assert!(
                error.starts_with("Fix the invalid model catalog in models.json. "),
                "{error}"
            );
            assert!(error.contains(problem), "{error}");
            assert!(ModelCatalog::change(&folders, |_| Ok(())).is_err());
            assert_eq!(folder.read(FILE).unwrap().unwrap(), text.as_bytes());
        }
    }

    #[test]
    fn the_catalog_of_the_c_version_comes_first() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders::new(root.path().join("s"), root.path().join("c"));
        let write = |path, text: &str| {
            StateFolder::create(path)
                .unwrap()
                .replace(FILE, text.as_bytes())
                .unwrap();
        };
        write(folders.clanker(), r#"{"claude":[{"id":"from-clanker"}]}"#);
        write(folders.old_app(), r#"{"claude":[{"id":"from-office"}]}"#);
        let catalog = ModelCatalog::load(&folders).unwrap().value;
        assert_eq!(catalog.models(Harness::Claude), [model("from-office", "")]);
        assert!(catalog.models(Harness::Pi).is_empty());
    }
}
