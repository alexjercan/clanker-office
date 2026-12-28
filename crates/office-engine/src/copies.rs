//! The copies of the project for the work of single to-dos, as Git worktrees. This part knows no state of the floor.
//! Each function waits for Git, so it must not run in the thread of the user interface.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::UNIX_EPOCH;

use office_core::ids::TodoId;
use office_core::state::StateFolder;
use office_core::work::{
    ChangeEntry, ChangeKind, ChangePart, Changes, FileChange, FileLines, FileMode, LineCount,
    LineKind, LinePlace, LineSide, WorkRecord, branch_name, is_branch, path_text,
};
use office_harnesses::environment::Environment;
use thiserror::Error;
use tokio::runtime::Handle;

use crate::git::{Call, Git, GitError, parts, path, path_bytes, paths};

/// The folder in the state folder of the floor.
pub(crate) const FOLDER: &str = "work";
/// The commits of approved work stay reachable below it.
const KEPT: &str = "refs/clanker-office";
pub(crate) const HEADS: &str = "refs/heads/";
pub(crate) const HEAD: &str = "HEAD";
const MERGE_HEAD: &str = "MERGE_HEAD";
/// `git update-ref` makes the reference only if it does not exist.
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";
/// A copy of an index, for the changes with new files.
const INDEX_PREFIX: &str = ".index-";
const INDEX_VARIABLE: &str = "GIT_INDEX_FILE";
/// It starts the line of a commit in the list of commits. Then come the time and the title.
const COMMIT_MARK: u8 = 1;
const COMMIT_FORMAT: &str = "--format=%x01%H%x00%ct%x00%s";
const FILE_MIB: u64 = 16;
const FILE_LIMIT: u64 = FILE_MIB * 1024 * 1024;
/// The settings of the user must not change the form of the output.
pub(crate) const DIFF: [&str; 7] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--submodule=short",
    "--inter-hunk-context=0",
    "-M",
    "--no-relative",
];
/// The number of equal lines around a change. It makes a patch.
const LINES: &str = "-U3";
pub(crate) const LIST: [&str; 4] = ["--raw", "--numstat", "--no-abbrev", "-z"];
/// A merge without the extras that the user can have in the settings.
const MERGE: [&str; 7] = [
    "merge",
    "--quiet",
    "--no-stat",
    "--no-squash",
    "--no-autostash",
    "--no-verify-signatures",
    "--no-edit",
];
/// The names of files in messages.
const NAMES_SHOWN: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub(crate) enum CopyError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("The project folder is not on a branch.")]
    Detached,
    #[error("The project has no commit yet.")]
    Unborn,
    #[error("The project folder is not on the branch \"{0}\".")]
    OtherBranch(String),
    #[error("The branch \"{0}\" does not exist any more.")]
    NoBranch(String),
    #[error("The copy of the project is gone: {0}")]
    Gone(String),
    #[error("The copy of the project is not on its branch \"{0}\".")]
    LostBranch(String),
    #[error("These files are not committed:\n{}", names(.0))]
    NotCommitted(Vec<String>),
    #[error("The last update of the copy is not committed.")]
    Merging,
    #[error("The work has no change.")]
    NoChange,
    #[error("The work changed after it was handed in. The agent must hand it in again.")]
    Changed,
    #[error("The project folder has other changes in the same files:\n{}", names(.0))]
    Blocked(Vec<String>),
    #[error("The work and the project have different changes in the same lines:\n{}", names(.0))]
    Conflict(Vec<String>),
    #[error("The work does not change the file \"{0}\".")]
    FileNotFound(String),
    #[error("The file \"{file}\" has no line {line} on this side.")]
    LineNotFound { file: String, line: u32 },
    #[error("The file is larger than {FILE_MIB} MiB.")]
    FileSize,
    #[error("{path}: {error}")]
    File { path: String, error: String },
}

type Result<T> = std::result::Result<T, CopyError>;

pub(crate) fn names(files: &[String]) -> String {
    let mut text = files[..files.len().min(NAMES_SHOWN)].join("\n");
    if files.len() > NAMES_SHOWN {
        text.push_str(&format!("\nand {} more", files.len() - NAMES_SHOWN));
    }
    text
}

fn file_error(path: &Path) -> impl Fn(io::Error) -> CopyError + '_ {
    move |error| CopyError::File {
        path: path.display().to_string(),
        error: error.to_string(),
    }
}

/// Git reads the data of a file again if the file is not older than the index. So the copy keeps the time
/// of the index. With a newer time, Git does not see a change directly after the index was written.
fn copy_index(own: &Path, copy: &Path) -> Result<()> {
    let mut from = match File::open(own) {
        Ok(file) => file,
        // Nothing was ever added.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(file_error(own)(error)),
    };
    // Git can replace the file at any time. The time and the data come from the same open file.
    let time = from.metadata().and_then(|data| data.modified());
    let time = time.map_err(file_error(own))?;
    let mut to = File::create_new(copy).map_err(file_error(copy))?;
    io::copy(&mut from, &mut to).map_err(file_error(copy))?;
    to.set_modified(time).map_err(file_error(copy))
}

fn texts(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| path_text(path)).collect()
}

/// The folder has something with this name, also a link to nothing.
fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn branch_ref(branch: &str) -> String {
    format!("{HEADS}{branch}")
}

fn kept_ref(branch: &str) -> String {
    format!("{KEPT}/{branch}")
}

/// A new copy.
#[derive(Debug)]
pub(crate) struct Started {
    pub branch: String,
    pub target: String,
    pub base: String,
}

/// The commits of a work that the agent hands in.
#[derive(Debug)]
pub(crate) struct HandedIn {
    pub head: String,
    pub base: String,
}

/// An approval that passed all checks. The project folder did not change.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub base: String,
    pub from: String,
    pub to: String,
}

/// A temporary index file.
struct Index(PathBuf);

impl Drop for Index {
    fn drop(&mut self) {
        // The next start of the floor removes a file that stays.
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) struct Copies {
    git: Git,
    project: PathBuf,
    folder: PathBuf,
    last_index: AtomicU32,
}

impl Copies {
    pub fn new(
        environment: &Environment,
        runtime: Handle,
        project: &Path,
        floor: &StateFolder,
    ) -> Result<Self> {
        Ok(Self {
            git: Git::new(environment, runtime)?,
            project: project.to_owned(),
            folder: floor.path().join(FOLDER),
            last_index: AtomicU32::new(0),
        })
    }

    /// The top folder of a copy.
    pub fn copy(&self, branch: &str) -> PathBuf {
        self.folder.join(branch)
    }

    /// The top folder of the repository, and the way from there to the project.
    fn repository(&self) -> Result<(PathBuf, PathBuf)> {
        let folders = ["rev-parse", "--show-toplevel", "--show-prefix"];
        let text = self.git.call(&self.project, folders).text()?;
        let (top, prefix) = text.split_once('\n').unwrap_or((&text, ""));
        Ok((PathBuf::from(top.trim_end()), PathBuf::from(prefix)))
    }

    /// The folder in a copy that is the project.
    pub fn work_folder(&self, branch: &str) -> Result<PathBuf> {
        let (_, prefix) = self.repository()?;
        let copy = self.existing(branch)?;
        if prefix.as_os_str().is_empty() {
            return Ok(copy);
        }
        // The folder of the project can be new, so the commit does not have it.
        let folder = copy.join(prefix.components().collect::<PathBuf>());
        fs::create_dir_all(&folder).map_err(file_error(&folder))?;
        Ok(folder)
    }

    /// The top folder of a copy. Without its `.git` file Git would look in the folders above it.
    fn existing(&self, branch: &str) -> Result<PathBuf> {
        let copy = self.copy(branch);
        if copy.join(".git").is_file() {
            Ok(copy)
        } else {
            Err(CopyError::Gone(copy.display().to_string()))
        }
    }

    /// The branch of a folder. `None`: the folder is on a single commit.
    fn branch_of(&self, folder: &Path) -> Result<Option<String>> {
        let name = ["symbolic-ref", "--quiet", HEAD];
        let name = self.git.call(folder, name).found()?;
        Ok(name.map(|name| name.strip_prefix(HEADS).unwrap_or(&name).to_owned()))
    }

    fn commit_of(&self, folder: &Path, name: &str) -> Result<Option<String>> {
        let commit = format!("{name}^{{commit}}");
        let commit = ["rev-parse", "--verify", "--quiet", &commit];
        Ok(self.git.call(folder, commit).found()?)
    }

    fn target_commit(&self, target: &str) -> Result<String> {
        let commit = self.commit_of(&self.project, &branch_ref(target))?;
        commit.ok_or_else(|| CopyError::NoBranch(target.to_owned()))
    }

    fn merge_base(&self, one: &str, other: &str) -> Result<String> {
        let base = ["merge-base", one, other];
        let base = self.git.call(&self.project, base).found()?;
        base.ok_or_else(|| {
            GitError::Failed("the work has no common commit with the project.".into()).into()
        })
    }

    /// Make a copy with a new branch. After an error there is no copy and no branch.
    pub fn start(&self, todo: TodoId, title: &str) -> Result<Started> {
        self.git.check_version(&self.project)?;
        self.repository()?;
        let target = self.branch_of(&self.project)?.ok_or(CopyError::Detached)?;
        let base = self.commit_of(&self.project, HEAD)?;
        let base = base.ok_or(CopyError::Unborn)?;
        StateFolder::create(&self.folder).map_err(|error| CopyError::File {
            path: self.folder.display().to_string(),
            error: error.to_string(),
        })?;
        let mut copy = 1;
        let branch = loop {
            let name = branch_name(todo, title, copy);
            if !self.is_taken(&name)? {
                break name;
            }
            copy += 1;
        };
        let reference = branch_ref(&branch);
        let make = ["update-ref", &reference, &base, NO_COMMIT];
        self.git.call(&self.project, make).done()?;
        let folder = self.copy(&branch);
        let add = self
            .git
            .call(&self.project, ["worktree", "add", "--quiet"])
            .args([folder.as_os_str(), branch.as_ref()]);
        if let Err(error) = add.slow().done() {
            // The error of the clean-up would hide the real one.
            let _ = self.remove(&branch, true);
            return Err(error.into());
        }
        Ok(Started {
            branch,
            target,
            base,
        })
    }

    /// Never take over what Office did not make now.
    fn is_taken(&self, branch: &str) -> Result<bool> {
        if exists(&self.copy(branch)) {
            return Ok(true);
        }
        for name in [branch_ref(branch), kept_ref(branch)] {
            let find = ["rev-parse", "--verify", "--quiet", &name];
            if self.git.call(&self.project, find).found()?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Remove a copy and its branch. Without `force`, one with changes that are nowhere else stays.
    /// The result is false if it stays.
    pub fn remove(&self, branch: &str, force: bool) -> Result<bool> {
        let folder = self.copy(branch);
        if !force && !self.is_unused(branch)? {
            return Ok(false);
        }
        let remove = || {
            let remove = ["worktree", "remove", "--force", "--force"];
            let remove = self.git.call(&self.project, remove).args([&folder]);
            remove.slow().done()
        };
        // A folder that Git does not know as a copy gives a no.
        let removed = remove();
        if exists(&folder) {
            fs::remove_dir_all(&folder).map_err(file_error(&folder))?;
            // A damaged copy. Now Git can forget it, if it knows it.
            let _ = remove();
        } else if let Err(error @ GitError::NoRepository) = removed {
            return Err(error.into());
        }
        let reference = branch_ref(branch);
        if self.commit_of(&self.project, &reference)?.is_some() {
            let delete = ["update-ref", "-d", &reference];
            self.git.call(&self.project, delete).done()?;
        }
        Ok(true)
    }

    /// All that is in the copy is also somewhere else.
    fn is_unused(&self, branch: &str) -> Result<bool> {
        let folder = self.copy(branch);
        if folder.join(".git").is_file() {
            if !self.open_files(&folder)?.is_empty() {
                return Ok(false);
            }
            // The folder can be on another commit than the branch.
            let head = self.commit_of(&folder, HEAD)?;
            if let Some(head) = head
                && self.has_own_commit(&head, branch)?
            {
                return Ok(false);
            }
        } else if exists(&folder) {
            return Ok(false);
        }
        let head = self.commit_of(&self.project, &branch_ref(branch))?;
        head.map_or(Ok(true), |head| Ok(!self.has_own_commit(&head, branch)?))
    }

    /// Only this branch has the commit.
    fn has_own_commit(&self, commit: &str, branch: &str) -> Result<bool> {
        let exclude = format!("--exclude={branch}");
        let kept = format!("--glob={KEPT}");
        let own = [
            "rev-list",
            "--max-count=1",
            commit,
            "--not",
            &exclude,
            "--branches",
            "--remotes",
            "--tags",
            &kept,
        ];
        Ok(!self.git.call(&self.project, own).text()?.is_empty())
    }

    /// The names of all copies on the disk. Old temporary files go away. It does not need Git.
    pub fn all(floor: &StateFolder) -> Result<Vec<String>> {
        let folder = floor.path().join(FOLDER);
        let Ok(entries) = fs::read_dir(&folder) else {
            // There was no work yet.
            return Ok(Vec::new());
        };
        let mut all = Vec::new();
        for entry in entries {
            let entry = entry.map_err(file_error(&folder))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(INDEX_PREFIX) {
                fs::remove_file(entry.path()).map_err(file_error(&entry.path()))?;
            } else if is_branch(&name) {
                all.push(name);
            }
        }
        all.sort();
        Ok(all)
    }

    /// Files with changes that are not committed.
    fn open_files(&self, folder: &Path) -> Result<Vec<String>> {
        let status = [
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ];
        let status = self.git.call(folder, status).bytes()?;
        // Each entry starts with two letters and a space.
        let files = parts(&status).filter_map(|entry| entry.get(3..));
        Ok(files.map(|file| path_text(&path(file))).collect())
    }

    /// A copy that is ready for a change by Office.
    fn clean_copy(&self, work: &WorkRecord) -> Result<PathBuf> {
        let copy = self.existing(&work.branch)?;
        if self.branch_of(&copy)?.as_ref() != Some(&work.branch) {
            return Err(CopyError::LostBranch(work.branch.clone()));
        }
        let open = self.open_files(&copy)?;
        if !open.is_empty() {
            return Err(CopyError::NotCommitted(open));
        }
        if self.commit_of(&copy, MERGE_HEAD)?.is_some() {
            return Err(CopyError::Merging);
        }
        Ok(copy)
    }

    pub fn hand_in(&self, work: &WorkRecord) -> Result<HandedIn> {
        let copy = self.clean_copy(work)?;
        let head = self.commit_of(&copy, HEAD)?.ok_or(CopyError::NoChange)?;
        let base = self.merge_base(&self.target_commit(&work.target)?, &head)?;
        let same = ["diff", "--quiet", "--no-ext-diff", &base, &head];
        if self.git.call(&self.project, same).either()?.0 {
            return Err(CopyError::NoChange);
        }
        Ok(HandedIn { head, base })
    }

    /// Bring the newest commits of the target branch into the copy. The result has the files with a conflict:
    /// then the merge waits in the copy.
    pub fn update(&self, work: &WorkRecord) -> Result<Vec<String>> {
        let copy = self.existing(&work.branch)?;
        let waiting = self.unmerged(&copy)?;
        if !waiting.is_empty() {
            return Ok(waiting);
        }
        self.clean_copy(work)?;
        let target = self.target_commit(&work.target)?;
        let message = format!("Update from {}", work.target);
        let merge = self
            .git
            .call(&copy, MERGE)
            .args(["--ff", "--commit", "-m", &message, &target]);
        match merge.slow().answer()? {
            Ok(_) => Ok(Vec::new()),
            Err(problem) => {
                let conflicts = self.unmerged(&copy)?;
                if conflicts.is_empty() {
                    return Err(GitError::Failed(problem).into());
                }
                Ok(conflicts)
            }
        }
    }

    fn unmerged(&self, copy: &Path) -> Result<Vec<String>> {
        let unmerged = [
            "diff",
            "--name-only",
            "--diff-filter=U",
            "-z",
            "--no-relative",
        ];
        let files = self.git.call(copy, unmerged).bytes()?;
        Ok(texts(&paths(&files)))
    }

    /// Check an approval, and make its commit. The project folder and its branch do not change.
    pub fn prepare(&self, work: &WorkRecord, title: &str) -> Result<Prepared> {
        self.git.check_version(&self.project)?;
        let (top, _) = self.repository()?;
        match self.branch_of(&self.project)? {
            Some(branch) if branch == work.target => {}
            Some(_) => return Err(CopyError::OtherBranch(work.target.clone())),
            None => return Err(CopyError::Detached),
        }
        let copy = self.clean_copy(work).map_err(|error| match error {
            CopyError::NotCommitted(_) | CopyError::Merging => CopyError::Changed,
            error => error,
        })?;
        let head = self.commit_of(&copy, HEAD)?;
        let head = head.filter(|head| Some(head) == work.head.as_ref());
        let head = head.ok_or(CopyError::Changed)?;
        let from = self.target_commit(&work.target)?;
        let base = self.merge_base(&from, &head)?;

        let test = [
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
            &from,
            &head,
        ];
        let (clean, output) = self.git.call(&self.project, test).slow().either()?;
        let mut output = parts(&output);
        let tree = String::from_utf8_lossy(output.next().unwrap_or_default()).into_owned();
        if !clean {
            let files: BTreeSet<_> = output.map(|file| path_text(&path(file))).collect();
            return Err(CopyError::Conflict(files.into_iter().collect()));
        }
        let old_tree = format!("{from}^{{tree}}");
        let old_tree = ["rev-parse", "--verify", &old_tree];
        if self.git.call(&self.project, old_tree).text()? == tree {
            // The project has all changes already.
            let to = from.clone();
            return Ok(Prepared { base, from, to });
        }
        let blocked = self.blocked(&top, &from, &tree)?;
        if !blocked.is_empty() {
            return Err(CopyError::Blocked(blocked));
        }
        let sign = ["config", "--type=bool", "--get", "commit.gpgSign"];
        let sign = self.git.call(&self.project, sign).found()?;
        let sign = (sign.as_deref() == Some("true")).then_some("-S");
        let commit = self
            .git
            .call(
                &self.project,
                ["commit-tree", &tree, "-p", &from, "-F", "-"],
            )
            .args(sign);
        let to = commit.input(title.as_bytes().to_vec()).slow().text()?;
        Ok(Prepared { base, from, to })
    }

    fn changed(&self, from: &str, to: &str, more: &[&str]) -> Result<Vec<PathBuf>> {
        let diff = [
            "diff",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-relative",
            "-z",
        ];
        let files = self
            .git
            .call(&self.project, diff)
            .args(more)
            .args([from, to]);
        Ok(paths(&files.bytes()?))
    }

    /// Local changes of the user in files that the approval changes.
    fn blocked(&self, top: &Path, from: &str, to: &str) -> Result<Vec<String>> {
        let changed: BTreeSet<PathBuf> = self.changed(from, to, &[])?.into_iter().collect();
        let mut blocked = BTreeSet::new();
        for more in [&[][..], &["--cached"]] {
            let local = [
                "diff",
                "--name-only",
                "--no-renames",
                "--no-ext-diff",
                "--no-relative",
                "-z",
            ];
            let local = self.git.call(top, local).args(more).args([HEAD]);
            blocked.extend(
                paths(&local.bytes()?)
                    .into_iter()
                    .filter(|file| changed.contains(file)),
            );
        }
        // Git replaces an ignored file without a question.
        for file in self.changed(from, to, &["--diff-filter=A"])? {
            let above = file.ancestors().skip(1).find(|above| {
                let folder = top.join(above);
                exists(&folder) && !folder.is_dir()
            });
            if let Some(above) = above.filter(|above| !changed.contains(*above)) {
                blocked.insert(above.to_owned());
            }
            let place = top.join(&file);
            let Ok(found) = place.symlink_metadata() else {
                continue;
            };
            if found.is_dir() {
                let inside = self.git.call(top, ["ls-files", "--others", "-z", "--"]);
                blocked.extend(paths(&inside.args([&file]).bytes()?));
            } else if !(cfg!(windows) && only_the_case_differs(&file, &changed)) {
                blocked.insert(file);
            }
        }
        Ok(blocked.iter().map(|file| path_text(file)).collect())
    }

    /// Keep the commits of an approved work, also without its branch.
    pub fn keep(&self, branch: &str, head: &str) -> Result<()> {
        let keep = ["update-ref", &kept_ref(branch), head];
        Ok(self.git.call(&self.project, keep).done()?)
    }

    pub fn forget(&self, branch: &str) -> Result<()> {
        let forget = ["update-ref", "-d", &kept_ref(branch)];
        Ok(self.git.call(&self.project, forget).done()?)
    }

    /// Move the project folder and its branch to the new commit. After an error both are as before.
    pub fn land(&self, target: &str, from: &str, to: &str) -> Result<()> {
        if self.has_landed(target, to)? {
            return Ok(());
        }
        let merge = self.git.call(&self.project, MERGE).args(["--ff-only", to]);
        let result = merge.slow().done();
        if self.has_landed(target, to)? {
            return Ok(());
        }
        self.undo(target, from, to)?;
        let unknown = || GitError::Failed("the project did not change.".into());
        Err(result.err().unwrap_or_else(unknown).into())
    }

    /// The target branch has the commit.
    pub fn has_landed(&self, target: &str, to: &str) -> Result<bool> {
        let tip = self.target_commit(target)?;
        let above = ["merge-base", "--is-ancestor", to, &tip];
        Ok(self.git.call(&self.project, above).either()?.0)
    }

    /// Bring back the files that an interrupted approval wrote. Files with other data stay, and give an error.
    pub fn undo(&self, target: &str, from: &str, to: &str) -> Result<()> {
        let is_there = self.branch_of(&self.project)?.as_deref() == Some(target)
            && self.commit_of(&self.project, HEAD)?.as_deref() == Some(from);
        if !is_there || from == to {
            return Ok(());
        }
        let (top, _) = self.repository()?;

        let (differs_from_old, differs_from_new) =
            (self.differing(&top, from)?, self.differing(&top, to)?);
        let added: BTreeSet<PathBuf> = self
            .changed(from, to, &["--diff-filter=A"])?
            .into_iter()
            .collect();
        let changed = self.changed(from, to, &[])?;
        // The user had nothing in the index for these files, else the approval did not start.
        let reset = [
            "reset",
            "--quiet",
            from,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        with_paths(self.git.call(&top, reset), &changed)
            .slow()
            .done()?;
        let (mut restore, mut other) = (Vec::new(), Vec::new());
        for file in changed {
            let place = top.join(&file);
            let is_new = !differs_from_new.contains(&file);
            if added.contains(&file) {
                if !exists(&place) {
                    continue;
                }
                if is_new {
                    fs::remove_file(&place).map_err(file_error(&place))?;
                    remove_empty_folders(&top, &file);
                } else {
                    other.push(file);
                }
            } else if differs_from_old.contains(&file) {
                if is_new || !exists(&place) {
                    restore.push(file);
                } else {
                    other.push(file);
                }
            }
        }
        if !restore.is_empty() {
            let call = self.git.call(
                &top,
                [
                    "restore",
                    "--worktree",
                    "--source",
                    from,
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ],
            );
            with_paths(call, &restore).slow().done()?;
        }
        if other.is_empty() {
            Ok(())
        } else {
            Err(CopyError::Blocked(texts(&other)))
        }
    }

    /// The files of a commit that are different or missing in a folder. The index of the folder does not matter.
    fn differing(&self, top: &Path, commit: &str) -> Result<BTreeSet<PathBuf>> {
        let index = self.new_index()?;
        let read = self.git.call(top, ["read-tree", commit]);
        read.env(INDEX_VARIABLE, &index.0).slow().done()?;
        let diff = ["diff", "--name-only", "--no-renames", "--no-ext-diff", "-z"];
        let diff = self.git.call(top, diff).env(INDEX_VARIABLE, &index.0);
        Ok(paths(&diff.slow().bytes()?).into_iter().collect())
    }

    fn new_index(&self) -> Result<Index> {
        StateFolder::create(&self.folder).map_err(|error| CopyError::File {
            path: self.folder.display().to_string(),
            error: error.to_string(),
        })?;
        let number = self.last_index.fetch_add(1, Ordering::Relaxed);
        let name = format!("{INDEX_PREFIX}{}-{number}", std::process::id());
        Ok(Index(self.folder.join(name)))
    }

    /// An index that also has the new files of a folder. Their data is not in the repository.
    fn index_with_new(&self, folder: &Path, new: &[PathBuf]) -> Result<Index> {
        let index = self.new_index()?;
        let own = self.git.call(folder, ["rev-parse", "--git-path", "index"]);
        let own = folder.join(own.text()?);
        copy_index(&own, &index.0)?;
        if !new.is_empty() {
            let add = [
                "add",
                "--intent-to-add",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ];
            let add = self.git.call(folder, add).env(INDEX_VARIABLE, &index.0);
            with_paths(add, new).done()?;
        }
        Ok(index)
    }

    /// The commit or the empty state that open changes compare with.
    fn open_base(&self, folder: &Path) -> Result<String> {
        if let Some(head) = self.commit_of(folder, HEAD)? {
            return Ok(head);
        }
        let empty = ["hash-object", "-t", "tree", "--stdin"];
        Ok(self.git.call(folder, empty).text()?)
    }

    /// The changes that are not committed. The paths start at the top folder.
    fn open_changes(&self, folder: &Path, limit: &Path) -> Result<Option<ChangeEntry>> {
        let limit = (!limit.as_os_str().is_empty()).then_some(limit);
        let new = ["ls-files", "-z", "--others", "--exclude-standard", "--"];
        let new = self.git.call(folder, new).args(limit).bytes()?;
        // A folder at the end of a path is another repository.
        let new: Vec<PathBuf> = parts(&new)
            .filter(|file| !file.ends_with(b"/"))
            .map(path)
            .collect();
        let index = self.index_with_new(folder, &new)?;
        let base = self.open_base(folder)?;
        let diff = self.git.call(folder, ["diff"]).args(DIFF).args(LIST);
        let diff = diff
            .env(INDEX_VARIABLE, &index.0)
            .args([base.as_str(), "--"]);
        let files = parse_list(&diff.args(limit).bytes()?).files;
        if files.is_empty() {
            return Ok(None);
        }
        let times = files.iter().filter_map(|file| {
            let time = folder.join(&file.path).symlink_metadata().ok()?.modified();
            let time = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
            i64::try_from(time.as_secs()).ok()
        });
        Ok(Some(ChangeEntry {
            part: ChangePart::Open,
            title: String::new(),
            at: times.max().unwrap_or_default(),
            files,
        }))
    }

    /// The commits of `head` that `known` does not have, the newest first.
    fn commits(&self, head: &str, known: &str) -> Result<Vec<ChangeEntry>> {
        let log = [
            "log",
            "--first-parent",
            "--diff-merges=remerge",
            "--no-show-signature",
            "--encoding=UTF-8",
            COMMIT_FORMAT,
        ];
        let log = self.git.call(&self.project, log).args(DIFF).args(LIST);
        let output = log.args([head, "--not", known, "--"]).slow().bytes()?;
        let mut entries = parse_list(&output).commits;
        // An update without a conflict has no change of the agent.
        entries.retain(|entry| !entry.files.is_empty());
        Ok(entries)
    }

    /// The open changes of the project folder. Git cannot tell who made them.
    pub fn project_changes(&self) -> Result<Changes> {
        let (top, prefix) = self.repository()?;
        let open = self.open_changes(&top, &prefix)?;
        Ok(Changes {
            entries: open.into_iter().collect(),
        })
    }

    /// The commit that has the target branch of a work. A lost branch does not hide the work.
    fn known(&self, work: &WorkRecord) -> Result<String> {
        match self.target_commit(&work.target) {
            Ok(_) if work.is_approved() => Ok(work.base.clone()),
            Err(CopyError::NoBranch(_)) => Ok(work.base.clone()),
            other => other,
        }
    }

    fn head(&self, work: &WorkRecord) -> Result<String> {
        if work.is_approved() {
            return Ok(work.head.clone().unwrap_or_else(|| work.base.clone()));
        }
        let head = self.commit_of(&self.project, &branch_ref(&work.branch))?;
        head.ok_or_else(|| CopyError::NoBranch(work.branch.clone()))
    }

    pub fn work_changes(&self, work: &WorkRecord) -> Result<Changes> {
        let mut entries = Vec::new();
        if !work.is_approved() {
            let copy = self.existing(&work.branch)?;
            entries.extend(self.open_changes(&copy, Path::new(""))?);
        }
        entries.extend(self.commits(&self.head(work)?, &self.known(work)?)?);
        Ok(Changes { entries })
    }

    /// The complete change of a work, and the files that are not committed.
    pub fn work_files(&self, work: &WorkRecord) -> Result<(Vec<FileChange>, Vec<String>)> {
        let head = self.head(work)?;
        let base = self.merge_base(&self.known(work)?, &head)?;
        let open = if work.is_approved() {
            Vec::new()
        } else {
            self.open_files(&self.existing(&work.branch)?)?
        };
        Ok((self.files_between(&base, &head)?, open))
    }

    fn files_between(&self, base: &str, head: &str) -> Result<Vec<FileChange>> {
        let diff = self.git.call(&self.project, ["diff"]).args(DIFF).args(LIST);
        Ok(parse_list(&diff.args([base, head]).slow().bytes()?).files)
    }

    /// The lines of one file. `work`: `None` for the project folder.
    pub fn file(
        &self,
        work: Option<&WorkRecord>,
        part: &ChangePart,
        file: &FileChange,
        mode: FileMode,
    ) -> Result<FileLines> {
        let folder = match (work, part) {
            (Some(work), ChangePart::Open) => self.existing(&work.branch)?,
            _ => self.repository()?.0,
        };
        let names = || file.old_path.iter().chain([&file.path]);
        match (part, mode) {
            (ChangePart::Commit(commit), FileMode::Changes) => {
                let show = [
                    "show",
                    "--format=",
                    "--diff-merges=remerge",
                    "--no-show-signature",
                ];
                let show = self.git.call(&folder, show).args(DIFF);
                let show = show.args([LINES, commit, "--"]).args(names());
                Ok(FileLines::from_diff(&show.bytes()?))
            }
            (ChangePart::Open, FileMode::Changes) => {
                let is_new = file.kind != ChangeKind::Deleted;
                let new = ["ls-files", "-z", "--others", "--"];
                let new = self.git.call(&folder, new).args([&file.path]).bytes()?;
                let new = if is_new { paths(&new) } else { Vec::new() };
                let index = self.index_with_new(&folder, &new)?;
                let base = self.open_base(&folder)?;
                let diff = self.git.call(&folder, ["diff"]).args(DIFF);
                let diff = diff.env(INDEX_VARIABLE, &index.0);
                let diff = diff.args([LINES, &base, "--"]).args(names());
                Ok(FileLines::from_diff(&diff.bytes()?))
            }
            (ChangePart::Commit(commit), FileMode::File) => {
                let commit = if file.kind == ChangeKind::Deleted {
                    format!("{commit}^")
                } else {
                    commit.clone()
                };
                self.blob(&folder, &commit, &file.path)
            }
            (ChangePart::Open, FileMode::File) if file.kind == ChangeKind::Deleted => {
                self.blob(&folder, HEAD, &file.path)
            }
            (ChangePart::Open, FileMode::File) => read_file(&folder.join(&file.path)),
        }
    }

    fn blob(&self, folder: &Path, commit: &str, file: &Path) -> Result<FileLines> {
        let mut name = std::ffi::OsString::from(format!("{commit}:"));
        name.push(file);
        let blob = self.git.call(folder, ["cat-file", "blob"]).args([name]);
        Ok(FileLines::from_file(&blob.bytes()?))
    }

    /// Find a line for a comment of an agent. The numbers are the ones of the complete change.
    pub fn line(
        &self,
        work: &WorkRecord,
        file: &str,
        side: LineSide,
        line: u32,
    ) -> Result<LinePlace> {
        let head = self.head(work)?;
        let base = self.merge_base(&self.known(work)?, &head)?;
        let files = self.files_between(&base, &head)?;
        let (_, prefix) = self.repository()?;
        // An agent can start at the project folder or at the top folder.
        let below = path_text(&prefix.join(file));
        let found = [file, &below]
            .into_iter()
            .find_map(|name| files.iter().find(|file| file.is_named(name)));
        let found = found.ok_or_else(|| CopyError::FileNotFound(file.to_owned()))?;
        let (commit, path) = match side {
            LineSide::Old => (&base, found.old_path.as_ref().unwrap_or(&found.path)),
            LineSide::New => (&head, &found.path),
        };
        let missing = || CopyError::LineNotFound {
            file: file.to_owned(),
            line,
        };
        let is_missing = match side {
            LineSide::Old => found.kind == ChangeKind::Added,
            LineSide::New => found.kind == ChangeKind::Deleted,
        };
        if is_missing {
            return Err(missing());
        }
        let lines = self.blob(&self.project, commit, path)?;
        let index = usize::try_from(line)
            .ok()
            .and_then(|line| line.checked_sub(1));
        let text = index
            .and_then(|index| lines.lines().get(index))
            .ok_or_else(missing)?;
        let place = LinePlace {
            file: path_text(path),
            side,
            line,
            line_text: text.text.clone(),
            commit: None,
        };
        let source = match side {
            LineSide::New => self.new_line(&base, &head, &place)?,
            LineSide::Old => self.removed_line(&base, &head, &place)?,
        };
        Ok(source.unwrap_or(place))
    }

    /// The commit that wrote a line, and its place there. `None`: the work did not change it.
    fn new_line(&self, base: &str, head: &str, place: &LinePlace) -> Result<Option<LinePlace>> {
        let range = format!("{base}..{head}");
        let lines = format!("-L{0},{0}", place.line);
        let blame = ["blame", "--porcelain", &lines, &range, "--"];
        let (top, _) = self.repository()?;
        let blame = self
            .git
            .call(&top, blame)
            .args([&place.file])
            .slow()
            .text()?;
        let mut fields = blame.lines();
        let mut first = fields.next().unwrap_or_default().split(' ');
        let (commit, number) = (first.next(), first.next().and_then(|it| it.parse().ok()));
        let mut file = None;
        for field in fields.take_while(|line| !line.starts_with('\t')) {
            if field == "boundary" {
                return Ok(None);
            }
            // Git quotes a name with special characters. Then the file has the name of today.
            let name = field.strip_prefix("filename ");
            file = name.filter(|name| !name.starts_with('"')).or(file);
        }
        Ok(commit.zip(number).map(|(commit, line)| LinePlace {
            file: file.unwrap_or(&place.file).to_owned(),
            line,
            commit: Some(commit.to_owned()),
            ..place.clone()
        }))
    }

    /// The commit that removed a line.
    fn removed_line(&self, base: &str, head: &str, place: &LinePlace) -> Result<Option<LinePlace>> {
        for entry in self.commits(head, base)? {
            for file in entry.files.iter().filter(|file| file.is_named(&place.file)) {
                let lines = self.file(None, &entry.part, file, FileMode::Changes)?;
                let removed = lines.find(place).map(|index| &lines.lines()[index]);
                let removed = removed.filter(|line| line.kind == LineKind::Removed);
                if let Some(line) = removed.and_then(|line| line.old) {
                    return Ok(Some(LinePlace {
                        line,
                        commit: entry.part.commit().map(str::to_owned),
                        ..place.clone()
                    }));
                }
            }
        }
        Ok(None)
    }
}

fn with_paths<'a>(call: Call<'a>, paths: &[PathBuf]) -> Call<'a> {
    let paths: Vec<Vec<u8>> = paths.iter().map(|path| path_bytes(path)).collect();
    call.input(paths.join(&0))
}

/// The approval writes `App.rs`, and removes `app.rs`.
fn only_the_case_differs(file: &Path, changed: &BTreeSet<PathBuf>) -> bool {
    let name = |path: &Path| path_text(path).to_lowercase();
    changed
        .iter()
        .any(|other| other != file && name(other) == name(file))
}

/// Folders that an interrupted approval made for its files.
fn remove_empty_folders(top: &Path, file: &Path) {
    for folder in file
        .ancestors()
        .skip(1)
        .filter(|it| !it.as_os_str().is_empty())
    {
        // It fails if the folder has other files.
        if fs::remove_dir(top.join(folder)).is_err() {
            return;
        }
    }
}

fn read_file(path: &Path) -> Result<FileLines> {
    let error = file_error(path);
    let found = path.symlink_metadata().map_err(&error)?;
    if found.is_symlink() {
        // Git has the target of a link as its text.
        let target = fs::read_link(path).map_err(&error)?;
        return Ok(FileLines::from_file(path_text(&target).as_bytes()));
    }
    let mut data = Vec::new();
    let file = fs::File::open(path).map_err(&error)?;
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(&error)?;
    if data.len() as u64 > FILE_LIMIT {
        return Err(CopyError::FileSize);
    }
    Ok(FileLines::from_file(&data))
}

/// The output of `git log` or `git diff` with `LIST`.
#[derive(Debug, Default)]
pub(crate) struct List {
    /// Files before the first commit.
    pub files: Vec<FileChange>,
    commits: Vec<ChangeEntry>,
}

/// Each commit has first all files with their kinds, then all files with their numbers of lines.
pub(crate) fn parse_list(output: &[u8]) -> List {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let mut parts = output.split(|byte| *byte == 0);
    let mut list = List::default();
    // The next file that gets its numbers.
    let mut counted = 0;
    while let Some(part) = parts.next() {
        let part = part.strip_prefix(b"\n").unwrap_or(part);
        let files = match list.commits.last_mut() {
            Some(entry) => &mut entry.files,
            None => &mut list.files,
        };
        match part.first() {
            None => {}
            Some(&COMMIT_MARK) => {
                let at = text(parts.next().unwrap_or_default());
                counted = 0;
                list.commits.push(ChangeEntry {
                    part: ChangePart::Commit(text(&part[1..])),
                    title: text(parts.next().unwrap_or_default()),
                    at: at.parse().unwrap_or_default(),
                    files: Vec::new(),
                });
            }
            Some(b':') => {
                let kind = part.rsplit(|byte| *byte == b' ').next();
                let kind = match kind.and_then(<[u8]>::first) {
                    Some(b'A') => ChangeKind::Added,
                    Some(b'D') => ChangeKind::Deleted,
                    Some(b'R') => ChangeKind::Renamed,
                    _ => ChangeKind::Modified,
                };
                let mut name = || path(parts.next().unwrap_or_default());
                let old_path = (kind == ChangeKind::Renamed).then(&mut name);
                files.push(FileChange {
                    path: name(),
                    old_path,
                    kind,
                    lines: None,
                });
            }
            Some(_) => {
                let mut fields = part.splitn(3, |byte| *byte == b'\t');
                let mut number = || text(fields.next().unwrap_or_default()).parse().ok();
                // A binary file has lines instead of the numbers.
                let (added, removed) = (number(), number());
                if fields.next().is_none_or(<[u8]>::is_empty) {
                    // The two names of a renamed file.
                    parts.by_ref().take(2).for_each(drop);
                }
                if let Some(file) = files.get_mut(counted) {
                    file.lines = added
                        .zip(removed)
                        .map(|(added, removed)| LineCount { added, removed });
                }
                counted += 1;
            }
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_has_open_files_and_commits() {
        let id = "a".repeat(40);
        let raw = |kind: &str| format!(":100644 100644 {id} {id} {kind}");
        let open = [
            &raw("M"),
            "a b",
            &raw("R090"),
            "old",
            "new",
            "1\t2\ta b",
            "3\t0\t",
            "old",
            "new",
            "",
        ];
        let list = parse_list(open.join("\0").as_bytes());
        assert!(list.commits.is_empty());
        let lines = |added, removed| Some(LineCount { added, removed });
        let file = |path: &str, old: Option<&str>, kind, lines| FileChange {
            path: path.into(),
            old_path: old.map(PathBuf::from),
            kind,
            lines,
        };
        let files = [
            file("a b", None, ChangeKind::Modified, lines(1, 2)),
            file("new", Some("old"), ChangeKind::Renamed, lines(3, 0)),
        ];
        assert_eq!(list.files, files);

        let log = [
            &format!("\u{1}{id}"),
            "17",
            "",
            &format!("\n{}", raw("A")),
            "x",
            &raw("D"),
            "y",
            "-\t-\tx",
            "0\t4\ty",
            &format!("\u{1}{id}"),
            "16",
            "Title",
            "",
        ];
        let list = parse_list(log.join("\0").as_bytes());
        assert!(list.files.is_empty());
        let [first, second] = &list.commits[..] else {
            panic!("{list:?}");
        };
        assert_eq!((first.title.as_str(), first.at), ("", 17));
        let files = [
            file("x", None, ChangeKind::Added, None),
            file("y", None, ChangeKind::Deleted, lines(0, 4)),
        ];
        assert_eq!(first.files, files);
        assert_eq!((second.title.as_str(), second.files.len()), ("Title", 0));
    }
}

/// Tests with a real Git.
#[cfg(all(test, unix))]
#[path = "copies/tests.rs"]
mod repository_tests;
