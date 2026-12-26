//! Skills and prompts: Markdown files of the user or of the package.

use std::fmt;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::resources::Resources;
use crate::state::Folders;

pub const SKILL_LIMIT: usize = 32;
pub const SKILL_ID_MAX: usize = 63;
pub const MARKDOWN_MAX: u64 = 32 * 1024;
const PACKAGED: &str = "assets/office";
const SKILLS: &str = "skills";
const PROMPTS: &str = "prompts";
const CUSTOM_PROMPTS: &str = "custom";
const SKILL_FILE: &str = "SKILL.md";
const MARKDOWN_EXTENSION: &str = ".md";
const FRONTMATTER: &str = "---";
const FRONTMATTER_NAME: &str = "name:";
const FRONTMATTER_DESCRIPTION: &str = "description:";
const PROMPT_NAME_MAX: usize = 63;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error(
    "\"{0}\" is not a valid skill ID. Use 1 to {SKILL_ID_MAX} lowercase letters, digits and single hyphens."
)]
pub struct SkillIdError(pub String);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SkillId(String);

impl SkillId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SkillId {
    type Error = SkillIdError;

    fn try_from(id: String) -> Result<Self, SkillIdError> {
        let known = |c: u8| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-');
        let hyphens = id.starts_with('-') || id.ends_with('-') || id.contains("--");
        if id.is_empty() || id.len() > SKILL_ID_MAX || hyphens || !id.bytes().all(known) {
            return Err(SkillIdError(id));
        }
        Ok(Self(id))
    }
}

impl FromStr for SkillId {
    type Err = SkillIdError;

    fn from_str(id: &str) -> Result<Self, SkillIdError> {
        id.to_owned().try_into()
    }
}

impl From<SkillId> for String {
    fn from(id: SkillId) -> Self {
        id.0
    }
}

impl fmt::Display for SkillId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Check the skills of one agent.
pub fn check_skills(ids: &[SkillId]) -> bool {
    ids.len() <= SKILL_LIMIT && (1..ids.len()).all(|i| !ids[..i].contains(&ids[i]))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub id: SkillId,
    pub description: String,
    pub text: String,
}

/// A named text for the initial instructions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub name: String,
    pub text: String,
}

/// The packaged templates of the hire form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptTemplate {
    TeamLead,
    Engineer,
    Reviewer,
}

impl PromptTemplate {
    pub const ALL: [Self; 3] = [Self::TeamLead, Self::Engineer, Self::Reviewer];

    pub const fn id(self) -> &'static str {
        match self {
            Self::TeamLead => "team-lead",
            Self::Engineer => "engineer",
            Self::Reviewer => "reviewer",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TeamLead => "Team Lead",
            Self::Engineer => "Engineer",
            Self::Reviewer => "Reviewer",
        }
    }
}

/// The usable items, and the first problem for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing<T> {
    pub items: Vec<T>,
    pub problem: Option<String>,
}

/// Where the Markdown files are. A file of the user replaces the packaged file with the same ID.
#[derive(Clone, Debug)]
pub struct Content {
    user: PathBuf,
    packaged: PathBuf,
}

enum ReadError {
    NotFound,
    Invalid,
}

fn read_markdown(path: &Path) -> Result<String, ReadError> {
    let file = fs::File::open(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound => ReadError::NotFound,
        _ => ReadError::Invalid,
    })?;
    let mut data = Vec::new();
    file.take(MARKDOWN_MAX + 1)
        .read_to_end(&mut data)
        .map_err(|_| ReadError::Invalid)?;
    if data.len() as u64 > MARKDOWN_MAX {
        return Err(ReadError::Invalid);
    }
    let text = String::from_utf8(data)
        .map_err(|_| ReadError::Invalid)?
        .replace("\r\n", "\n");
    if text.contains('\r') || crate::text::has_control_characters(&text) {
        return Err(ReadError::Invalid);
    }
    Ok(text)
}

fn parse_skill(id: &SkillId, text: &str) -> Option<Skill> {
    let (first, mut rest) = text.split_once('\n')?;
    if first.trim() != FRONTMATTER {
        return None;
    }
    let (mut name, mut description) = (None, None);
    loop {
        let (line, next) = rest.split_once('\n')?;
        rest = next;
        let line = line.trim_end();
        if line == FRONTMATTER {
            break;
        }
        if let Some(value) = line.strip_prefix(FRONTMATTER_NAME) {
            name.get_or_insert(value.trim());
        } else if let Some(value) = line.strip_prefix(FRONTMATTER_DESCRIPTION) {
            description.get_or_insert(value.trim());
        }
    }
    let description = description.filter(|text| !text.is_empty())?;
    let text = rest.trim();
    (name == Some(id.as_str()) && !text.is_empty()).then(|| Skill {
        id: id.clone(),
        description: description.to_owned(),
        text: text.to_owned(),
    })
}

/// The name can be a file name on each system.
fn is_portable_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') {
        return false;
    }
    if name.contains(|c: char| c < ' ' || c == '\u{7f}' || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    // Windows reserves device names even with a file extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let port = |prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n: &str| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") && !port("COM") && !port("LPT")
}

impl Content {
    pub fn new(folders: &Folders, resources: &Resources) -> Self {
        Self {
            user: folders.user_content(),
            packaged: resources.path(PACKAGED),
        }
    }

    fn read(&self, relative: &Path) -> Option<String> {
        match read_markdown(&self.user.join(relative)) {
            Err(ReadError::NotFound) => read_markdown(&self.packaged.join(relative)).ok(),
            text => text.ok(),
        }
    }

    /// `None` if the skill is missing or not valid.
    pub fn skill(&self, id: &SkillId) -> Option<Skill> {
        let text = self.read(&Path::new(SKILLS).join(id.as_str()).join(SKILL_FILE))?;
        parse_skill(id, &text)
    }

    pub fn template(&self, template: PromptTemplate) -> Result<Prompt, String> {
        let file = format!("{}{MARKDOWN_EXTENSION}", template.id());
        let text = self
            .read(&Path::new(PROMPTS).join(&file))
            .map(|text| text.trim().to_owned());
        match text.filter(|text| !text.is_empty()) {
            Some(text) => Ok(Prompt {
                name: template.label().into(),
                text,
            }),
            None => Err(format!("Could not load {PROMPTS}/{file}.")),
        }
    }

    /// All skills, sorted by ID.
    pub fn skills(&self) -> Listing<Skill> {
        let mut problem = None;
        let mut ids = Vec::new();
        for root in [&self.user, &self.packaged] {
            if let Err(text) = find_skills(&root.join(SKILLS), &mut ids) {
                problem.get_or_insert(text);
            }
        }
        ids.sort();
        let mut items = Vec::new();
        for id in ids {
            match self.skill(&id) {
                Some(skill) => items.push(skill),
                None => {
                    problem.get_or_insert_with(|| format!("Could not load {id}/{SKILL_FILE}."));
                }
            }
        }
        Listing { items, problem }
    }

    /// The Markdown files in the custom prompts folder of the user, sorted by name.
    pub fn custom_prompts(&self) -> Listing<Prompt> {
        let mut items = Vec::new();
        let mut problem = None;
        let unreadable = || "Could not open the custom prompts folder.".to_owned();
        let entries = match fs::read_dir(self.user.join(PROMPTS).join(CUSTOM_PROMPTS)) {
            Ok(entries) => entries,
            Err(error) => {
                let problem = (error.kind() != ErrorKind::NotFound).then(unreadable);
                return Listing { items, problem };
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                problem.get_or_insert_with(unreadable);
                break;
            };
            let file = entry.file_name();
            let file = file.to_string_lossy();
            let Some(name) = file.strip_suffix(MARKDOWN_EXTENSION) else {
                continue;
            };
            if name.len() > PROMPT_NAME_MAX {
                problem.get_or_insert_with(|| "A custom prompt filename is too long.".to_owned());
                continue;
            }
            let text = read_markdown(&entry.path())
                .ok()
                .filter(|text| !text.trim().is_empty());
            match text.filter(|_| entry.path().is_file() && is_portable_name(name)) {
                Some(text) => items.push(Prompt {
                    name: name.to_owned(),
                    text,
                }),
                None => {
                    problem.get_or_insert_with(|| {
                        format!("Could not read a custom prompt Markdown file. ({file})")
                    });
                }
            }
        }
        items.sort_by(|a: &Prompt, b| a.name.cmp(&b.name));
        Listing { items, problem }
    }
}

/// Add the names of the skill folders. A missing folder has no skills.
fn find_skills(root: &Path, ids: &mut Vec<SkillId>) -> Result<(), String> {
    let unreadable = || "Could not open a skills folder.".to_owned();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(unreadable()),
    };
    let mut result = Ok(());
    for entry in entries {
        let entry = entry.map_err(|_| unreadable())?;
        if !entry.path().join(SKILL_FILE).is_file() {
            continue;
        }
        let Ok(id) = entry.file_name().to_string_lossy().parse::<SkillId>() else {
            result = result.and(Err(
                "A skill folder name is not a valid skill ID.".to_owned()
            ));
            continue;
        };
        if ids.contains(&id) {
            continue;
        }
        if ids.len() == SKILL_LIMIT {
            return result.and(Err(
                "There are more skills than Clanker can list.".to_owned()
            ));
        }
        ids.push(id);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(root: &tempfile::TempDir) -> Content {
        Content {
            user: root.path().join("user"),
            packaged: root.path().join("packaged"),
        }
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn skill_text(name: &str, description: &str) -> String {
        format!(
            "---\r\nname: {name}\r\ndescription: {description}\r\n---\r\n\r\nBody of {name}\r\n"
        )
    }

    #[test]
    fn skill_ids_are_strict() {
        for id in ["a", "to-do2", &"a".repeat(63)] {
            assert!(id.parse::<SkillId>().is_ok(), "{id}");
        }
        for id in ["", "-a", "a-", "a--b", "A", "a_b", "a/b", &"a".repeat(64)] {
            assert!(id.parse::<SkillId>().is_err(), "{id}");
        }
        let ids = ["a", "b", "a"].map(|id| id.parse().unwrap());
        assert!(check_skills(&ids[..2]) && !check_skills(&ids));
    }

    #[test]
    fn the_packaged_content_is_valid() {
        let resources =
            Resources::at(concat!(env!("CARGO_MANIFEST_DIR"), "/../..").into()).unwrap();
        let content = Content::new(&Folders::new("/nonexistent", "/nonexistent"), &resources);
        let skills = content.skills();
        assert_eq!(skills.problem, None);
        let ids: Vec<_> = skills.items.iter().map(|skill| skill.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "attachments",
                "background-jobs",
                "questions",
                "todos",
                "work"
            ]
        );
        for template in PromptTemplate::ALL {
            assert!(!content.template(template).unwrap().text.is_empty());
        }
    }

    #[test]
    fn a_user_file_replaces_the_packaged_file() {
        let root = tempfile::tempdir().unwrap();
        let content = content(&root);
        write(
            content.packaged.join("skills/a/SKILL.md"),
            &skill_text("a", "packaged"),
        );
        write(
            content.packaged.join("skills/b/SKILL.md"),
            &skill_text("b", "packaged"),
        );
        write(
            content.user.join("skills/b/SKILL.md"),
            &skill_text("b", "user"),
        );
        let listing = content.skills();
        let found: Vec<_> = listing
            .items
            .iter()
            .map(|s| (s.id.as_str(), s.description.as_str()))
            .collect();
        assert_eq!(found, [("a", "packaged"), ("b", "user")]);
        assert_eq!(listing.items[0].text, "Body of a");
        // A broken file of the user is an error, not a reason to use the packaged file.
        write(content.user.join("skills/b/SKILL.md"), "no frontmatter");
        let listing = content.skills();
        assert_eq!(listing.items.len(), 1);
        assert_eq!(
            listing.problem.as_deref(),
            Some("Could not load b/SKILL.md.")
        );
    }

    #[test]
    fn broken_skills_are_not_loaded() {
        let id: SkillId = "a".parse().unwrap();
        for text in [
            "",
            "---\nname: b\ndescription: x\n---\nBody",
            "---\nname: a\ndescription:\n---\nBody",
            "---\nname: a\ndescription: x\n---\n \n",
            "---\nname: a\ndescription: x\nBody",
        ] {
            assert_eq!(parse_skill(&id, text), None, "{text}");
        }
        let root = tempfile::tempdir().unwrap();
        let content = content(&root);
        write(content.user.join("skills/Bad/SKILL.md"), "x");
        let problem = content.skills().problem;
        assert_eq!(
            problem.as_deref(),
            Some("A skill folder name is not a valid skill ID.")
        );
    }

    #[test]
    fn custom_prompts_come_from_markdown_files() {
        let root = tempfile::tempdir().unwrap();
        let content = content(&root);
        assert_eq!(
            content.custom_prompts(),
            Listing {
                items: vec![],
                problem: None
            }
        );
        let folder = content.user.join("prompts/custom");
        write(folder.join("Tester.md"), "Test\r\nall");
        write(folder.join("Analyst.md"), "Think");
        write(folder.join("notes.txt"), "x");
        let listing = content.custom_prompts();
        assert_eq!(listing.problem, None);
        assert_eq!(
            listing.items[0],
            Prompt {
                name: "Analyst".into(),
                text: "Think".into()
            }
        );
        assert_eq!(listing.items[1].text, "Test\nall");
        write(folder.join("Large.md"), &"x".repeat(33 * 1024));
        let listing = content.custom_prompts();
        assert_eq!(listing.items.len(), 2);
        assert!(listing.problem.unwrap().contains("Large.md"));
    }

    #[test]
    fn prompt_names_work_on_each_system() {
        for name in ["Review", "a.b", "COM", "COM10", "Common"] {
            assert!(is_portable_name(name), "{name}");
        }
        for name in [
            "", ".a", "a.", "a/b", "a:b", "con", "nul.txt", "COM1", "lpt9.x",
        ] {
            assert!(!is_portable_name(name), "{name}");
        }
    }
}
