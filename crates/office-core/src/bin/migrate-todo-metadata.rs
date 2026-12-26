use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use office_core::floor::{FLOOR_FILE, FLOOR_LOCK, FloorFile, VERSION};
use office_core::state::StateFolder;
use office_core::todo::{TodoPriority, key};
use serde_json::{Value, json};

const SOURCE_VERSION: u64 = 1;
const BACKUP: &str = "floor.json.v1.bak";

fn migrate(path: &Path, apply: bool) -> Result<&'static str, Box<dyn Error>> {
    if path.file_name() != Some(OsStr::new(FLOOR_FILE)) {
        return Err("Supply a path to floor.json.".into());
    }
    let path = std::path::absolute(path)?;
    let parent = path
        .parent()
        .ok_or("The floor file has no parent folder.")?;
    let folder = StateFolder::open(parent)?.ok_or("The floor folder does not exist.")?;
    let _lock = folder
        .try_lock(FLOOR_LOCK)?
        .ok_or("The floor is in use. Close Office before migration.")?;
    let source = folder
        .read(FLOOR_FILE)?
        .ok_or("The floor file is missing.")?;
    let mut floor: Value = office_core::json::parse(&source)?;
    let version = floor["version"].as_u64().ok_or("Invalid floor version.")?;
    if version == u64::from(VERSION) {
        FloorFile::parse(&source)?;
        return Ok("Already migrated.");
    }
    if version != SOURCE_VERSION {
        return Err(format!("Cannot migrate floor version {version}. Expected version 1.").into());
    }
    let tasks = floor
        .get_mut("todos")
        .and_then(|todos| todos.get_mut(key::TASKS))
        .and_then(Value::as_array_mut)
        .ok_or("Expected a todos.tasks array.")?;
    for (index, task) in tasks.iter_mut().enumerate() {
        let fields = task
            .as_object_mut()
            .ok_or_else(|| format!("Expected an object at todos.tasks[{index}]."))?;
        if fields.contains_key(key::PRIORITY) || fields.contains_key(key::TAGS) {
            return Err(format!("Unexpected priority or tags in v1 todos.tasks[{index}].").into());
        }
        fields.insert(key::PRIORITY.into(), json!(TodoPriority::default()));
        fields.insert(key::TAGS.into(), json!([]));
    }
    floor["version"] = json!(VERSION);
    let updated = serde_json::to_vec(&floor)?;
    FloorFile::parse(&updated)?;
    if !apply {
        return Ok("Ready to migrate. Use --apply to write the changes.");
    }

    if let Some(mut backup) = folder.create_new(BACKUP)? {
        backup.write_all(&source)?;
        backup.sync_all()?;
    } else if folder.read(BACKUP)?.as_deref() != Some(source.as_slice()) {
        return Err(
            "floor.json.v1.bak differs from floor.json. Check the backup and move it to another path before retrying --apply."
                .into(),
        );
    }
    folder.replace(FLOOR_FILE, &updated)?;
    Ok("Migrated. Backup: floor.json.v1.bak.")
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    let apply = args.next_if(|arg| arg == "--apply").is_some();
    if args.peek().is_none() {
        eprintln!("Usage: migrate-todo-metadata [--apply] floor.json ...");
        return ExitCode::FAILURE;
    }
    let mut result = ExitCode::SUCCESS;
    for path in args.map(PathBuf::from) {
        match migrate(&path, apply) {
            Ok(message) => println!("{}: {message}", path.display()),
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                result = ExitCode::FAILURE;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(folder: &StateFolder) -> Vec<u8> {
        let data = br#"{
          "version": 1, "agents": [],
          "todos": {"last_id": 2, "collapsed": false, "tasks": [
            {"id": 1, "status": "in_progress", "title": "Parent"},
            {"id": 2, "status": "completed", "title": "Child", "parent_id": 1}
          ]}
        }"#;
        folder.replace(FLOOR_FILE, data).unwrap();
        data.to_vec()
    }

    #[test]
    fn dry_run_and_apply_preserve_v1_data() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("floor")).unwrap();
        let old = source(&folder);
        let path = folder.file(FLOOR_FILE);
        migrate(&path, false).unwrap();
        assert_eq!(folder.read(FLOOR_FILE).unwrap(), Some(old.clone()));
        assert_eq!(folder.read(BACKUP).unwrap(), None);

        migrate(&path, true).unwrap();
        assert_eq!(folder.read(BACKUP).unwrap(), Some(old));
        let current = folder.read(FLOOR_FILE).unwrap().unwrap();
        let (floor, _) = FloorFile::parse(&current).unwrap();
        assert_eq!(floor.version, VERSION);
        assert_eq!(floor.todos.tasks.len(), 2);
        assert!(
            floor
                .todos
                .tasks
                .iter()
                .all(|task| task.priority == TodoPriority::Normal && task.tags.is_empty())
        );
        assert_eq!(
            floor.todos.tasks[1].parent_id,
            Some(floor.todos.tasks[0].id)
        );
        assert_eq!(migrate(&path, true).unwrap(), "Already migrated.");
    }

    #[test]
    fn a_lock_bad_data_or_different_backup_prevents_writes() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("floor")).unwrap();
        let old = source(&folder);
        let path = folder.file(FLOOR_FILE);
        let lock = folder.lock(FLOOR_LOCK).unwrap();
        assert!(migrate(&path, true).is_err());
        drop(lock);
        assert_eq!(folder.read(BACKUP).unwrap(), None);

        for bad in [
            br#"{"version":3}"#.as_slice(),
            br#"{"version":1,"todos":{}}"#,
            br#"{"version":1,"todos":"x"}"#,
        ] {
            folder.replace(FLOOR_FILE, bad).unwrap();
            assert!(migrate(&path, true).is_err());
            assert_eq!(folder.read(FLOOR_FILE).unwrap().as_deref(), Some(bad));
            assert_eq!(folder.read(BACKUP).unwrap(), None);
        }
        assert_eq!(
            migrate(&path, true).unwrap_err().to_string(),
            "Expected a todos.tasks array."
        );
        source(&folder);
        folder.replace(BACKUP, b"existing").unwrap();
        let error = migrate(&path, true).unwrap_err().to_string();
        assert!(error.contains("Check the backup and move it"));
        assert_eq!(folder.read(FLOOR_FILE).unwrap(), Some(old));
        assert_eq!(folder.read(BACKUP).unwrap().unwrap(), b"existing");
    }

    #[test]
    fn an_interrupted_migration_can_reuse_a_matching_backup() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("floor")).unwrap();
        let old = source(&folder);
        folder.replace(BACKUP, &old).unwrap();
        migrate(&folder.file(FLOOR_FILE), true).unwrap();
        let current = folder.read(FLOOR_FILE).unwrap().unwrap();
        assert_eq!(FloorFile::parse(&current).unwrap().0.version, VERSION);
        assert_eq!(folder.read(BACKUP).unwrap(), Some(old));
    }
}
