//! The machine file of a project: `.office/machines.json`.
//!
//! ```json
//! {
//!   "version": 1,
//!   "machines": [
//!     {
//!       "id": "tests", "name": "Test runner", "bay": 3, "skin": "radar",
//!       "command": "python3", "args": ["tools/tests.py"], "env": {"MODE": "fast"},
//!       "secrets": ["SERVICE_TOKEN"]
//!     }
//!   ]
//! }
//! ```
//!
//! `secrets` has names only. The user sets the values, and they stay out of the project.

use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use office_core::ids::MachineId;
use office_core::json;
use office_core::machine::{Bay, Skin, Sprite};
use office_core::state::resolve;
use office_core::text::has_line_control_characters;
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::builtin;

/// The path in the project.
pub const FILE: &str = ".office/machines.json";
const VERSION: u32 = 1;
const FILE_MAX: u64 = 1 << 20;
/// It is between the ID of the machine and the name of its tool.
pub const SEPARATOR: &str = "__";
const PICTURE_EXTENSION: &str = "png";

/// Parts of variable names that tell of a secret.
const SECRET_WORDS: [&str; 12] = [
    "KEY",
    "KEYS",
    "TOKEN",
    "SECRET",
    "SECRETS",
    "PASSWORD",
    "PASSWD",
    "PASSPHRASE",
    "PWD",
    "CREDENTIAL",
    "CREDENTIALS",
    "PAT",
];
const SECRET_ENDS: [&str; 5] = ["APIKEY", "TOKEN", "SECRET", "PASSWORD", "PASSPHRASE"];
/// The start of values that known services use for keys and tokens.
const SECRET_STARTS: [&str; 14] = [
    "sk-",
    "sk_live_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
    "eyJhbGciOi",
];
const PRIVATE_KEY: &str = "PRIVATE KEY-----";

/// The name and the value of each variable, in the order of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Variables(pub Vec<(String, String)>);

impl<'de> Deserialize<'de> for Variables {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Variables;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with strings")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Variables, A::Error> {
                let mut items: Vec<(String, String)> = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    if items.iter().any(|(known, _)| *known == name) {
                        return Err(A::Error::custom(format!("{name} is here two times")));
                    }
                    items.push((name, map.next_value()?));
                }
                Ok(Variables(items))
            }
        }
        reader.deserialize_map(Reader)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileForm {
    version: u32,
    machines: Vec<MachineForm>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MachineForm {
    id: MachineId,
    name: Option<String>,
    #[serde(default = "enabled")]
    enabled: bool,
    bay: Option<Bay>,
    skin: Option<Skin>,
    sprite: Option<PathBuf>,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: Variables,
    #[serde(default)]
    secrets: Vec<String>,
}

const fn enabled() -> bool {
    true
}

/// A checked machine of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineConfig {
    pub id: MachineId,
    pub name: String,
    pub bay: Bay,
    pub sprite: Sprite,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub secrets: Vec<String>,
}

fn is_variable(name: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !name.is_empty() && name.chars().all(known) && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// The error text for a wrong variable name.
pub fn check_variable(name: &str) -> Result<(), String> {
    if is_variable(name) {
        Ok(())
    } else {
        Err(format!(
            "\"{name}\" is not a variable name. Use letters, digits and _."
        ))
    }
}

fn is_secret_value(value: &str) -> bool {
    SECRET_STARTS.iter().any(|start| value.starts_with(start)) || value.contains(PRIVATE_KEY)
}

fn is_secret(name: &str, value: &str) -> bool {
    // A number or a switch is not a key: MAX_KEYS=100.
    let plain = value.is_empty()
        || value.chars().all(|c| c.is_ascii_digit())
        || ["true", "false", "yes", "no", "on", "off"].contains(&value);
    if plain {
        return false;
    }
    let name = name.to_ascii_uppercase();
    name.split('_').any(|word| SECRET_WORDS.contains(&word))
        || SECRET_ENDS.iter().any(|end| name.ends_with(end))
        || is_secret_value(value)
}

/// Read the machines of the project. No file means no machines.
pub fn read(project: &Path) -> Result<Vec<MachineConfig>, String> {
    let named = |error: String| format!("{FILE}: {error}");
    let path = project.join(FILE);
    // Check the type first, because a read of a pipe does not end.
    match fs::metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(named(error.to_string())),
        Ok(meta) if !meta.is_file() => return Err(named("This is not a regular file.".into())),
        Ok(_) => {}
    }
    let mut data = Vec::new();
    File::open(&path)
        .and_then(|file| file.take(FILE_MAX + 1).read_to_end(&mut data))
        .map_err(|error| named(error.to_string()))?;
    if data.len() as u64 > FILE_MAX {
        return Err(named("The file is larger than 1 MiB.".into()));
    }
    parse(&data, project).map_err(named)
}

pub fn parse(data: &[u8], project: &Path) -> Result<Vec<MachineConfig>, String> {
    let file: FileForm = json::parse(data)?;
    if file.version != VERSION {
        return Err(format!(
            "version: {} is not supported. Use {VERSION}.",
            file.version
        ));
    }
    check_ids(&file.machines)?;
    let forms: Vec<(usize, MachineForm)> = file
        .machines
        .into_iter()
        .enumerate()
        .filter(|(_, form)| form.enabled)
        .collect();
    let mut free: Vec<Bay> = Bay::external().collect();
    if forms.len() > free.len() {
        return Err(format!(
            "machines: {} machines are enabled. An office has {} bays for them.",
            forms.len(),
            free.len()
        ));
    }
    for (i, form) in &forms {
        if let Some(bay) = form.bay {
            let fixed = match bay {
                Bay::TICKETS => Some("ticket machine"),
                Bay::MAIL => Some("mail machine"),
                _ => None,
            };
            if let Some(fixed) = fixed {
                return Err(format!(
                    "machines[{i}].bay: Bay {bay} has the fixed {fixed}. Use another bay."
                ));
            }
            let place = free.iter().position(|known| *known == bay).ok_or_else(|| {
                format!("machines[{i}].bay: Another machine uses bay {bay} already.")
            })?;
            free.remove(place);
        }
    }
    let mut free = free.into_iter();
    forms
        .into_iter()
        .map(|(i, form)| {
            // The count is checked, so there is a bay.
            let bay = form
                .bay
                .or_else(|| free.next())
                .ok_or("machines: No free bay.")?;
            form.check(bay, project)
                .map_err(|(field, error)| format!("machines[{i}].{field}: {error}"))
        })
        .collect()
}

fn check_ids(forms: &[MachineForm]) -> Result<(), String> {
    for (i, form) in forms.iter().enumerate() {
        let id = form.id.as_str();
        let problem = |text: String| Err(format!("machines[{i}].id: {text}"));
        if builtin::id::ALL.contains(&id) {
            return problem(format!("\"{id}\" is the ID of a fixed machine."));
        }
        for other in &forms[..i] {
            let other = other.id.as_str();
            if other == id {
                return problem(format!("Another machine has the ID \"{id}\" already."));
            }
            // "a" with the tool "b__c" and "a__b" with the tool "c" give the same name.
            let (first, second) = (format!("{id}{SEPARATOR}"), format!("{other}{SEPARATOR}"));
            if first.starts_with(&second) || second.starts_with(&first) {
                return problem(format!(
                    "The IDs \"{other}\" and \"{id}\" can give the same tool names. Change one of them."
                ));
            }
        }
    }
    Ok(())
}

impl MachineForm {
    fn check(self, bay: Bay, project: &Path) -> Result<MachineConfig, (String, String)> {
        let at = |field: &str| {
            let field = field.to_owned();
            move |error: String| (field, error)
        };
        let name = self.name.unwrap_or_else(|| self.id.to_string());
        if name.trim().is_empty() || has_line_control_characters(&name) {
            return Err(at("name")("Use one line of text.".into()));
        }
        if self.command.trim().is_empty() || self.command.contains('\0') {
            return Err(at("command")(
                "Give the name or the path of a program.".into(),
            ));
        }
        for (i, argument) in self.args.iter().enumerate() {
            let field = format!("args[{i}]");
            if argument.contains('\0') {
                return Err(at(&field)("The text has a NUL character.".into()));
            }
            let value = argument.split_once('=').map_or("", |(_, value)| value);
            if is_secret_value(argument) || is_secret_value(value) {
                return Err(at(&field)(
                    "This looks like a key or a token. Do not store it in the project. \
                     Add a variable name to \"secrets\", and set its value in the window of the machine."
                        .into(),
                ));
            }
        }
        for (name, value) in &self.env.0 {
            check_variable(name).map_err(at("env"))?;
            if value.contains('\0') {
                return Err(at(&format!("env.{name}"))(
                    "The text has a NUL character.".into(),
                ));
            }
            if is_secret(name, value) {
                return Err(at(&format!("env.{name}"))(format!(
                    "{name} looks like a key or a token. Do not store it in the project. \
                     Move the name to \"secrets\", and set its value in the window of the machine."
                )));
            }
        }
        for (i, name) in self.secrets.iter().enumerate() {
            let field = format!("secrets[{i}]");
            check_variable(name).map_err(at(&field))?;
            if self.secrets[..i].contains(name) || self.env.0.iter().any(|(other, _)| other == name)
            {
                return Err(at(&field)(format!("{name} is here two times.")));
            }
        }
        let sprite = match (self.sprite, self.skin) {
            (Some(_), Some(_)) => {
                return Err(at("sprite")("Use \"sprite\" or \"skin\", not both.".into()));
            }
            (Some(path), None) => picture(project, &path).map_err(at("sprite"))?,
            (None, skin) => Sprite::Skin(skin.unwrap_or_default()),
        };
        Ok(MachineConfig {
            id: self.id,
            name: name.trim().to_owned(),
            bay,
            sprite,
            command: self.command,
            args: self.args,
            env: self.env.0,
            secrets: self.secrets,
        })
    }
}

fn picture(project: &Path, path: &Path) -> Result<Sprite, String> {
    if path.is_absolute() || !path.extension().is_some_and(|end| end == PICTURE_EXTENSION) {
        return Err("Use a relative path to a PNG file of the project.".into());
    }
    let show = |error: &dyn fmt::Display| format!("{}: {error}", path.display());
    let project = resolve(project).map_err(|error| show(&error))?;
    let file = resolve(&project.join(path)).map_err(|error| show(&error))?;
    if !file.starts_with(&project) {
        return Err(show(&"The file is not in the project."));
    }
    if !file.is_file() {
        return Err(show(&"This is not a regular file."));
    }
    Ok(Sprite::Picture(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machines(list: &str) -> Result<Vec<MachineConfig>, String> {
        let text = format!("{{\"version\": 1, \"machines\": [{list}]}}");
        parse(text.as_bytes(), Path::new("/nonexistent"))
    }

    fn error(list: &str) -> String {
        machines(list).expect_err(list)
    }

    #[test]
    fn machines_fill_the_free_bays() {
        let list = machines(
            r#"{"id": "a", "command": "x"}, {"id": "b", "name": "Bee", "bay": 3, "skin": "radar", "command": "y",
                "args": ["1"], "env": {"Z": "1", "A": "2"}, "secrets": ["S"]},
               {"id": "c", "command": "x", "enabled": false}, {"id": "d", "command": "x"}"#,
        )
        .unwrap();
        let bays: Vec<_> = list
            .iter()
            .map(|machine| {
                (
                    machine.id.as_str(),
                    machine.name.as_str(),
                    machine.bay.get(),
                )
            })
            .collect();
        assert_eq!(bays, [("a", "a", 4), ("b", "Bee", 3), ("d", "d", 5)]);
        assert_eq!(list[1].sprite, Sprite::Skin(Skin::Radar));
        assert_eq!(list[1].env[0].0, "Z");
    }

    #[test]
    fn errors_name_the_field() {
        for (list, text) in [
            (
                r#"{"id": "A", "command": "x"}"#,
                "machines[0].id: The machine ID \"A\" is not valid",
            ),
            (r#"{"id": "a"}"#, "machines[0]: missing field `command`"),
            (
                r#"{"id": "a", "command": "x", "cwd": "/"}"#,
                "machines[0].cwd: unknown field `cwd`",
            ),
            (
                r#"{"id": "a", "command": " "}"#,
                "machines[0].command: Give the name",
            ),
            (
                r#"{"id": "a", "command": "x", "bay": 7}"#,
                "machines[0].bay: Bay 7 does not exist. Use 1 to 6.",
            ),
            (
                r#"{"id": "a", "command": "x", "bay": 1}"#,
                "machines[0].bay: Bay 1 has the fixed ticket machine. Use another bay.",
            ),
            (
                r#"{"id": "a", "command": "x", "bay": 2}"#,
                "machines[0].bay: Bay 2 has the fixed mail machine. Use another bay.",
            ),
            (
                r#"{"id": "tickets", "command": "x"}"#,
                "machines[0].id: \"tickets\" is the ID of a fixed machine.",
            ),
            (
                r#"{"id": "a", "command": "x", "skin": "blue"}"#,
                "machines[0].skin: unknown variant `blue`",
            ),
            (
                r#"{"id": "a", "command": "x", "env": {"A": 1}}"#,
                "machines[0].env.A: invalid type",
            ),
            (
                r#"{"id": "a", "command": "x", "env": {"A": "1", "A": "2"}}"#,
                "machines[0].env: A is here two times",
            ),
            (
                r#"{"id": "a", "command": "x", "env": {"A=B": "1"}}"#,
                "machines[0].env: \"A=B\" is not a variable name.",
            ),
            (
                r#"{"id": "a", "command": "x", "secrets": ["A", "A"]}"#,
                "machines[0].secrets[1]: A is here two times.",
            ),
            (
                r#"{"id": "a", "command": "x", "sprite": "/a.png"}"#,
                "machines[0].sprite: Use a relative path",
            ),
            (
                r#"{"id": "a", "command": "x", "sprite": "a.gif"}"#,
                "machines[0].sprite: Use a relative path",
            ),
            (
                r#"{"id": "a", "command": "x"}, {"id": "a", "command": "x"}"#,
                "machines[1].id: Another machine has the ID \"a\" already.",
            ),
            (
                r#"{"id": "a", "command": "x", "bay": 3}, {"id": "b", "command": "x", "bay": 3}"#,
                "machines[1].bay: Another machine uses bay 3 already.",
            ),
            (
                r#"{"id": "printer", "command": "x"}"#,
                "machines[0].id: \"printer\" is the ID of a fixed machine.",
            ),
            (
                r#"{"id": "a", "command": "x"}, {"id": "a__b", "command": "x"}"#,
                "machines[1].id: The IDs \"a\" and \"a__b\" can give the same tool names.",
            ),
            (
                r#"{"id": "a_", "command": "x"}, {"id": "a", "command": "x"}"#,
                "machines[1].id: The IDs \"a_\" and \"a\" can give the same tool names.",
            ),
        ] {
            let found = error(list);
            assert!(found.starts_with(text), "{found}\n{text}");
        }
        let many: Vec<String> = (0..6)
            .map(|i| format!(r#"{{"id": "m{i}", "command": "x"}}"#))
            .collect();
        assert_eq!(
            error(&many.join(",")),
            "machines: 6 machines are enabled. An office has 4 bays for them."
        );
        assert!(
            parse(br#"{"version": 2, "machines": []}"#, Path::new("/"))
                .unwrap_err()
                .starts_with("version: 2 is not supported.")
        );
    }

    #[test]
    fn keys_and_tokens_must_not_be_in_the_project() {
        for (name, value) in [
            ("API_KEY", "abc"),
            ("github_token", "abc"),
            ("OPENAI_APIKEY", "abc"),
            ("DB_PASSWORD", "abc"),
            ("ACCESSTOKEN", "abc"),
            ("OTHER", "ghp_abcdef"),
            ("OTHER", "-----BEGIN RSA PRIVATE KEY-----"),
        ] {
            let text = error(&format!(
                r#"{{"id": "a", "command": "x", "env": {{"{name}": "{value}"}}}}"#
            ));
            assert!(
                text.starts_with(&format!("machines[0].env.{name}: {name} looks like a key")),
                "{text}"
            );
            assert!(!text.contains(value), "the error has the value");
        }
        let text = error(r#"{"id": "a", "command": "x", "args": ["--token=sk-123"]}"#);
        assert!(
            text.starts_with("machines[0].args[0]: This looks like a key") && !text.contains("123")
        );
        machines(
            r#"{"id": "a", "command": "x", "env": {"MAX_TOKEN": "100", "KEYBOARD": "us", "MONKEY": "x", "API_KEY": ""}}"#,
        )
        .unwrap();
    }

    #[test]
    fn a_picture_must_be_in_the_project() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(folder.path().join("out.png"), "").unwrap();
        fs::write(project.join("in.png"), "").unwrap();
        assert!(matches!(
            picture(&project, Path::new("in.png")),
            Ok(Sprite::Picture(_))
        ));
        assert!(
            picture(&project, Path::new("../out.png"))
                .unwrap_err()
                .ends_with("The file is not in the project.")
        );
        assert!(picture(&project, Path::new("none.png")).is_err());
    }

    #[test]
    fn a_project_without_the_file_has_no_machines() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read(folder.path()), Ok(Vec::new()));
        fs::create_dir_all(folder.path().join(FILE)).unwrap();
        assert_eq!(
            read(folder.path()).unwrap_err(),
            ".office/machines.json: This is not a regular file."
        );
    }
}
