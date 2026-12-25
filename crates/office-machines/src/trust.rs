//! The approval of the user, and the secret variables. Both are in the state folder of the user, never in the project.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use office_core::ids::MachineId;
use office_core::json;
use office_core::machine::{ApprovedFile, MachineApproval};
use office_core::state::{Folders, StateFolder, resolve};
use office_harnesses::environment::{Environment, is_executable};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::{MachineConfig, check_variable};

const TRUST_FILE: &str = "trusted-machines.json";
const SECRETS_FILE: &str = "machine-secrets.json";
const LOCK_FILE: &str = "machines.lock";
const VERSION: u32 = 1;
const HIDDEN: &str = "[hidden]";
pub const INTERPRETER_NOTE: &str = "An interpreter or a script can start other files of this project. \
     Office does not check those files, and their content can change without a new question.";

type Result<T> = std::result::Result<T, String>;

/// A path without `.` and `..`. The file does not have to exist.
fn normal(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            part => result.push(part),
        }
    }
    result
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The program that the command starts. A relative path starts at the project folder.
pub fn find_program(
    config: &MachineConfig,
    project: &Path,
    environment: &Environment,
) -> Result<PathBuf> {
    let command = &config.command;
    let path = if Path::new(command).components().count() > 1 || command.starts_with('.') {
        Some(project.join(command)).filter(|path| is_executable(path))
    } else {
        environment.find_program(command)
    };
    path.ok_or_else(|| format!("{command}: The program was not found, or it is not executable."))
}

/// If the text names a file of the project, add its hash.
fn add_file(files: &mut Vec<ApprovedFile>, project: &Path, text: &Path) -> Result<()> {
    let named = normal(&project.join(text));
    let Ok(real) = resolve(&named) else {
        return Ok(()); // This is not a file. Most arguments are not.
    };
    let inside = named.starts_with(project) || real.starts_with(project);
    if !inside || !real.is_file() || files.iter().any(|file| file.path == named) {
        return Ok(());
    }
    let sha256 = hash_file(&real).map_err(|error| format!("{}: {error}", named.display()))?;
    files.push(ApprovedFile {
        path: named,
        sha256,
    });
    Ok(())
}

/// The fields that the hash covers.
#[derive(Serialize)]
struct Covered<'a> {
    command: &'a str,
    args: &'a [String],
    env: &'a [(String, String)],
    secrets: &'a [String],
    files: &'a [ApprovedFile],
}

/// Read the files that the command names, and make the hash of all.
pub fn describe(
    config: &MachineConfig,
    project: &Path,
    environment: &Environment,
) -> Result<MachineApproval> {
    let project = resolve(project).map_err(|error| format!("{}: {error}", project.display()))?;
    let mut files = Vec::new();
    // A missing program is an error at the start. The user can approve before.
    if let Ok(program) = find_program(config, &project, environment) {
        add_file(&mut files, &project, &program)?;
    }
    for argument in &config.args {
        add_file(&mut files, &project, Path::new(argument))?;
        if let Some((_, value)) = argument.split_once('=') {
            add_file(&mut files, &project, Path::new(value))?;
        }
    }
    let covered = Covered {
        command: &config.command,
        args: &config.args,
        env: &config.env,
        secrets: &config.secrets,
        files: &files,
    };
    let data = serde_json::to_vec(&covered).map_err(|error| error.to_string())?;
    Ok(MachineApproval {
        hash: office_core::state::sha256_hex(&data),
        project,
        command: config.command.clone(),
        args: config.args.clone(),
        env: config.env.clone(),
        secrets: config.secrets.clone(),
        files,
        note: Some(INTERPRETER_NOTE),
        changed: false,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<T> {
    project: PathBuf,
    machine: MachineId,
    value: T,
}

/// The value is the SHA-256 hash of the approved form.
type Approved = Entry<String>;
/// The value has the variables.
type SecretValues = Entry<BTreeMap<String, String>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Store<T> {
    version: u32,
    machines: Vec<Entry<T>>,
}

fn load<T: for<'a> Deserialize<'a>>(folder: &StateFolder, name: &str) -> Result<Vec<Entry<T>>> {
    let Some(data) = folder.read(name).map_err(|error| error.to_string())? else {
        return Ok(Vec::new());
    };
    let problem = |error: String| format!("{}: {error}", folder.file(name).display());
    let store: Store<T> = json::parse(&data).map_err(problem)?;
    if store.version != VERSION {
        return Err(problem(format!(
            "version: {} is not supported.",
            store.version
        )));
    }
    Ok(store.machines)
}

fn save<T: Serialize>(folder: &StateFolder, name: &str, machines: Vec<Entry<T>>) -> Result<()> {
    let store = Store {
        version: VERSION,
        machines,
    };
    let data = serde_json::to_vec_pretty(&store).map_err(|error| error.to_string())?;
    folder
        .replace(name, &data)
        .map_err(|error| error.to_string())
}

/// The secret variables of one machine. The values are not in the debug text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets(BTreeMap<String, String>);

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Secrets {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub(crate) fn add(&mut self, name: &str, value: &str) {
        self.0.insert(name.to_owned(), value.to_owned());
    }

    /// Replace each secret value in the text.
    pub fn hide(&self, text: &str) -> String {
        let mut values: Vec<&String> = self.0.values().filter(|value| !value.is_empty()).collect();
        // A value can be a part of another value.
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        values.into_iter().fold(text.to_owned(), |text, value| {
            if text.contains(value.as_str()) {
                text.replace(value.as_str(), HIDDEN)
            } else {
                text
            }
        })
    }

    pub fn hide_json(&self, value: &mut Value) {
        if self.0.is_empty() {
            return;
        }
        match value {
            Value::String(text) => *text = self.hide(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.hide_json(item)),
            Value::Object(fields) => {
                *fields = std::mem::take(fields)
                    .into_iter()
                    .map(|(key, mut value)| {
                        self.hide_json(&mut value);
                        (self.hide(&key), value)
                    })
                    .collect();
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// The last answer of the user about one machine in this run.
#[derive(Clone, Copy, Debug, Default)]
struct Decision {
    /// Each answer has a new number.
    number: u64,
    /// No saved approval counts, until the user approves the machine again.
    is_denied: bool,
}

#[derive(Default)]
struct Memory {
    decisions: Mutex<BTreeMap<(PathBuf, MachineId), Decision>>,
    jobs: Mutex<VecDeque<Job>>,
    /// Held while a job writes.
    writer: Mutex<()>,
}

/// The files of the user with approvals and secret variables. All floors of the app share one store, because
/// it also knows the answers that are not in a file yet.
#[derive(Clone)]
pub struct TrustStore {
    folders: Folders,
    memory: Arc<Memory>,
}

fn guard<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Approved,
    /// The user approved another form of this machine.
    Changed,
    New,
}

impl TrustStore {
    pub fn new(folders: Folders) -> Self {
        Self {
            folders,
            memory: Arc::default(),
        }
    }

    fn decide(
        &self,
        project: &Path,
        machine: &MachineId,
        change: impl FnOnce(&mut Decision),
    ) -> u64 {
        let mut decisions = guard(&self.memory.decisions);
        let key = (project.to_owned(), machine.clone());
        let decision = decisions.entry(key).or_default();
        change(decision);
        decision.number
    }

    /// From now on no saved approval counts for this machine. It does not wait for the disk.
    pub(crate) fn deny(&self, project: &Path, machine: &MachineId) {
        self.decide(project, machine, |decision| {
            decision.number += 1;
            decision.is_denied = true;
        });
    }

    /// The user approved the machine. The approval counts after `allow` with this number.
    pub(crate) fn begin_approval(&self, project: &Path, machine: &MachineId) -> u64 {
        self.decide(project, machine, |decision| decision.number += 1)
    }

    /// False if the user gave another answer after the one with this number.
    pub(crate) fn is_last(&self, project: &Path, machine: &MachineId, number: u64) -> bool {
        self.decide(project, machine, |_| {}) == number
    }

    pub(crate) fn allow(&self, project: &Path, machine: &MachineId, number: u64) -> bool {
        let mut is_last = false;
        self.decide(project, machine, |decision| {
            is_last = decision.number == number;
            if is_last {
                decision.is_denied = false;
            }
        });
        is_last
    }

    fn is_denied(&self, project: &Path, machine: &MachineId) -> bool {
        let decisions = guard(&self.memory.decisions);
        let decision = decisions.get(&(project.to_owned(), machine.clone()));
        decision.is_some_and(|decision| decision.is_denied)
    }

    /// Add a change of the files. Call `run_job` once for it on a thread that can wait. The jobs run in
    /// the order of the answers, on any thread.
    pub(crate) fn add_job(&self, job: impl FnOnce() + Send + 'static) {
        guard(&self.memory.jobs).push_back(Box::new(job));
    }

    pub(crate) fn run_job(&self) {
        let _writer = guard(&self.memory.writer);
        let job = guard(&self.memory.jobs).pop_front();
        if let Some(job) = job {
            job();
        }
    }

    /// Wait until all changes are in the files.
    pub(crate) fn finish(&self) {
        while !guard(&self.memory.jobs).is_empty() {
            self.run_job();
        }
        drop(guard(&self.memory.writer));
    }

    fn open(&self) -> Result<Option<StateFolder>> {
        StateFolder::open(self.folders.app()).map_err(|error| error.to_string())
    }

    fn change<T: Clone + PartialEq + Serialize + for<'a> Deserialize<'a>>(
        &self,
        name: &str,
        change: impl FnOnce(&mut Vec<Entry<T>>),
    ) -> Result<()> {
        let folder = StateFolder::create(self.folders.app()).map_err(|error| error.to_string())?;
        // Another Office can change the same file.
        let _lock = folder.lock(LOCK_FILE).map_err(|error| error.to_string())?;
        let mut machines = load(&folder, name)?;
        let before = machines.clone();
        change(&mut machines);
        if machines == before {
            return Ok(());
        }
        save(&folder, name, machines)
    }

    pub fn check(&self, approval: &MachineApproval, machine: &MachineId) -> Result<Trust> {
        // The files can still have the approval that the user took back.
        let is_denied = self.is_denied(&approval.project, machine);
        let machines: Vec<Approved> = match self.open()? {
            Some(folder) => load(&folder, TRUST_FILE)?,
            None => Vec::new(),
        };
        let found = machines
            .iter()
            .find(|entry| entry.project == approval.project && entry.machine == *machine);
        Ok(match found {
            Some(entry) if entry.value == approval.hash && is_denied => Trust::New,
            Some(entry) if entry.value == approval.hash => Trust::Approved,
            Some(_) => Trust::Changed,
            None => Trust::New,
        })
    }

    pub fn approve(&self, approval: &MachineApproval, machine: &MachineId) -> Result<()> {
        self.change(TRUST_FILE, |machines: &mut Vec<Approved>| {
            machines.retain(|entry| entry.project != approval.project || entry.machine != *machine);
            machines.push(Entry {
                project: approval.project.clone(),
                machine: machine.clone(),
                value: approval.hash.clone(),
            });
        })
    }

    /// Remove the approval of a machine. With a hash, remove only the approval of this form.
    pub fn forget(&self, project: &Path, machine: &MachineId, hash: Option<&str>) -> Result<()> {
        self.change(TRUST_FILE, |machines: &mut Vec<Approved>| {
            machines.retain(|entry| {
                entry.project != project
                    || entry.machine != *machine
                    || hash.is_some_and(|hash| entry.value != hash)
            });
        })
    }

    pub fn secrets(&self, project: &Path, machine: &MachineId) -> Result<Secrets> {
        let machines: Vec<SecretValues> = match self.open()? {
            Some(folder) => load(&folder, SECRETS_FILE)?,
            None => Vec::new(),
        };
        let found = machines
            .into_iter()
            .find(|entry| entry.project == project && entry.machine == *machine);
        Ok(Secrets(
            found.map_or_else(BTreeMap::new, |entry| entry.value),
        ))
    }

    /// `None` removes the variable.
    pub fn set_secret(
        &self,
        project: &Path,
        machine: &MachineId,
        name: &str,
        value: Option<&str>,
    ) -> Result<()> {
        check_variable(name)?;
        if value.is_some_and(|value| value.is_empty() || value.contains('\0')) {
            return Err(format!(
                "{name}: The value is empty or has a NUL character."
            ));
        }
        self.change(SECRETS_FILE, |machines: &mut Vec<SecretValues>| {
            let known =
                |entry: &SecretValues| entry.project == project && entry.machine == *machine;
            let place = machines.iter().position(known).unwrap_or_else(|| {
                machines.push(Entry {
                    project: project.to_owned(),
                    machine: machine.clone(),
                    value: BTreeMap::new(),
                });
                machines.len() - 1
            });
            let variables = &mut machines[place].value;
            match value {
                Some(value) => {
                    variables.insert(name.to_owned(), value.to_owned());
                }
                None => {
                    variables.remove(name);
                }
            }
            if variables.is_empty() {
                machines.remove(place);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::TempDir;

    use super::*;
    use crate::config;

    struct Place {
        folder: TempDir,
        store: TrustStore,
    }

    impl Place {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            fs::create_dir(folder.path().join("project")).unwrap();
            let folders = Folders::new(folder.path().join("state"), folder.path().join("config"));
            Self {
                store: TrustStore::new(folders),
                folder,
            }
        }

        fn project(&self) -> PathBuf {
            resolve(&self.folder.path().join("project")).unwrap()
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.project().join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }

        fn describe(&self, fields: &str) -> MachineApproval {
            let text = format!(r#"{{"version": 1, "machines": [{{"id": "m", {fields}}}]}}"#);
            let machines = config::parse(text.as_bytes(), &self.project()).unwrap();
            describe(&machines[0], &self.project(), &Environment::default()).unwrap()
        }
    }

    fn id() -> MachineId {
        "m".parse().unwrap()
    }

    #[test]
    fn the_hash_covers_all_that_runs() {
        let place = Place::new();
        place.write("tool.py", "one");
        place.write("config.toml", "one");
        let fields =
            r#""command": "./tool.py", "args": ["--config=config.toml", "-v"], "env": {"A": "1"}"#;
        let first = place.describe(fields);
        assert_eq!(place.describe(fields), first);
        let names: Vec<_> = first
            .files
            .iter()
            .map(|file| file.path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["tool.py", "config.toml"]);
        let mut hashes = vec![first.hash.clone()];
        for changed in [
            r#""command": "tool.py", "args": ["--config=config.toml", "-v"], "env": {"A": "1"}"#,
            r#""command": "./tool.py", "args": ["--config=config.toml", "-q"], "env": {"A": "1"}"#,
            r#""command": "./tool.py", "args": ["--config=config.toml", "-v"], "env": {"A": "2"}"#,
            r#""command": "./tool.py", "args": ["--config=config.toml", "-v"], "env": {"A": "1"}, "secrets": ["B"]"#,
        ] {
            hashes.push(place.describe(changed).hash);
        }
        place.write("config.toml", "two");
        hashes.push(place.describe(fields).hash);
        place.write("tool.py", "two");
        hashes.push(place.describe(fields).hash);
        let count = hashes.len();
        hashes.sort();
        hashes.dedup();
        assert_eq!(hashes.len(), count);
    }

    #[test]
    fn a_link_out_of_the_project_is_covered_too() {
        let place = Place::new();
        let outside = place.folder.path().join("outside");
        fs::write(&outside, "one").unwrap();
        symlink(&outside, place.project().join("link")).unwrap();
        let fields = r#""command": "python3", "args": ["link"]"#;
        let first = place.describe(fields);
        assert_eq!(first.files.len(), 1);
        fs::write(&outside, "two").unwrap();
        assert_ne!(place.describe(fields).hash, first.hash);
        // A file outside, with an outside name, belongs to the system.
        let outside = format!(r#""command": "python3", "args": ["{}"]"#, outside.display());
        assert!(place.describe(&outside).files.is_empty());
    }

    #[test]
    fn an_approval_is_for_one_project_and_one_machine() {
        let place = Place::new();
        let approval = place.describe(r#""command": "x""#);
        assert_eq!(place.store.check(&approval, &id()), Ok(Trust::New));
        place.store.approve(&approval, &id()).unwrap();
        assert_eq!(place.store.check(&approval, &id()), Ok(Trust::Approved));
        let mut other = approval.clone();
        other.project = "/other".into();
        assert_eq!(place.store.check(&other, &id()), Ok(Trust::New));
        assert_eq!(
            place.store.check(&approval, &"n".parse().unwrap()),
            Ok(Trust::New)
        );
        let changed = place.describe(r#""command": "y""#);
        assert_eq!(place.store.check(&changed, &id()), Ok(Trust::Changed));
        place.store.approve(&changed, &id()).unwrap();
        assert_eq!(place.store.check(&approval, &id()), Ok(Trust::Changed));
    }

    #[test]
    fn a_damaged_trust_file_approves_nothing() {
        let place = Place::new();
        let approval = place.describe(r#""command": "x""#);
        place.store.approve(&approval, &id()).unwrap();
        let folder =
            StateFolder::create(place.folder.path().join("state/clanker-office-v2")).unwrap();
        folder
            .replace(
                TRUST_FILE,
                br#"{"version": 1, "machines": [{"project": "/"}]}"#,
            )
            .unwrap();
        let error = place.store.check(&approval, &id()).unwrap_err();
        assert!(error.contains("machines[0]"), "{error}");
        assert!(place.store.approve(&approval, &id()).is_err());
    }

    #[test]
    fn secrets_are_private_and_hidden() {
        let place = Place::new();
        let project = place.project();
        place
            .store
            .set_secret(&project, &id(), "TOKEN", Some("abc"))
            .unwrap();
        place
            .store
            .set_secret(&project, &id(), "LONG", Some("abcdef"))
            .unwrap();
        let path = place
            .folder
            .path()
            .join("state/clanker-office-v2")
            .join(SECRETS_FILE);
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let secrets = place.store.secrets(&project, &id()).unwrap();
        assert_eq!(format!("{secrets:?}"), r#"{"LONG", "TOKEN"}"#);
        assert_eq!(secrets.hide("x abcdef abc"), "x [hidden] [hidden]");
        let mut value = serde_json::json!({"abc": ["abcdef", 1, {"a": "abc"}]});
        secrets.hide_json(&mut value);
        assert_eq!(
            value.to_string(),
            r#"{"[hidden]":["[hidden]",1,{"a":"[hidden]"}]}"#
        );
        for name in ["TOKEN", "LONG"] {
            place.store.set_secret(&project, &id(), name, None).unwrap();
        }
        assert_eq!(place.store.secrets(&project, &id()), Ok(Secrets::default()));
        assert!(
            place
                .store
                .set_secret(&project, &id(), "A B", Some("x"))
                .is_err()
        );
    }
}
