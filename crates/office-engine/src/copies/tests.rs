//! The copies with a real Git, in private folders.

use std::process::Command;

use office_core::work::WorkState;
use tempfile::TempDir;
use tokio::runtime::Runtime;

use super::*;

struct World {
    folder: TempDir,
    project: PathBuf,
    runtime: Runtime,
    environment: Environment,
    copies: Copies,
}

fn todo() -> TodoId {
    TodoId::new(4).unwrap()
}

impl World {
    fn new(folder_in_repository: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().join("the project").join(folder_in_repository);
        fs::create_dir_all(&project).unwrap();
        let project = project.canonicalize().unwrap();
        let mut environment = Environment::default();
        let path = Environment::inherit().get("PATH").unwrap().to_owned();
        environment.set("PATH", path);
        environment.set("HOME", folder.path());
        // The app can have variables of another repository.
        environment.set("GIT_DIR", "/nowhere");
        let settings = "[user]\n\tname = Test User\n\temail = test@example.com\n[init]\n\tdefaultBranch = main\n[color]\n\tui = always\n[diff]\n\tnoprefix = true\n\trelative = true\n[merge]\n\tff = only\n";
        fs::write(folder.path().join(".gitconfig"), settings).unwrap();
        let runtime = Runtime::new().unwrap();
        let floor = StateFolder::create(folder.path().join("state")).unwrap();
        let copies = Copies::new(&environment, runtime.handle().clone(), &project, &floor);
        Self {
            copies: copies.unwrap(),
            environment,
            runtime,
            project,
            folder,
        }
    }

    /// A repository with one commit.
    fn ready(folder: &str) -> Self {
        let world = Self::new(folder);
        world.git(&world.top(), &["init", "-q"]);
        world.write("a.txt", &lines(1..=30));
        world.write("dir/b c.txt", "one\n");
        world.commit(&world.top(), "First");
        world
    }

    fn names(&self) -> Vec<String> {
        let floor = StateFolder::create(self.folder.path().join("state")).unwrap();
        Copies::all(&floor).unwrap()
    }

    fn top(&self) -> PathBuf {
        let top = self.folder.path().join("the project");
        top.canonicalize().unwrap()
    }

    fn git(&self, folder: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(arguments)
            .current_dir(folder)
            .env_clear()
            .envs(self.environment.iter())
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{arguments:?}: {text}{output:?}");
        text.trim_end().to_owned()
    }

    fn write(&self, file: &str, text: &str) {
        write(&self.top().join(file), text);
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.top().join(file)).unwrap()
    }

    fn commit(&self, folder: &Path, title: &str) -> String {
        self.git(folder, &["add", "-A"]);
        self.git(folder, &["commit", "-q", "-m", title]);
        self.git(folder, &["rev-parse", "HEAD"])
    }

    fn start(&self) -> (WorkRecord, PathBuf) {
        let started = self.copies.start(todo(), "Draw the clock").unwrap();
        let copy = self.copies.copy(&started.branch);
        let work = WorkRecord::new(started.branch, started.target, started.base);
        (work, copy)
    }

    /// Work with one commit that is ready for review.
    fn handed_in(&self) -> (WorkRecord, PathBuf) {
        let (mut work, copy) = self.start();
        write(&copy.join("new/clock.txt"), "tick\n");
        write(&copy.join("a.txt"), &format!("top\n{}", lines(1..=30)));
        fs::remove_file(copy.join("dir/b c.txt")).unwrap();
        self.commit(&copy, "Draw");
        self.hand_in(&mut work);
        (work, copy)
    }

    fn hand_in(&self, work: &mut WorkRecord) {
        let done = self.copies.hand_in(work).unwrap();
        (work.head, work.base) = (Some(done.head), done.base);
        work.state = WorkState::ReadyForReview;
    }

    /// The files, the branch and the index of the project folder.
    fn state(&self) -> (String, String, String, bool) {
        let top = self.top();
        let all = [
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=all",
        ];
        (
            self.git(&top, &["rev-parse", "HEAD"]),
            self.git(&top, &all),
            self.read("a.txt"),
            top.join("new").exists(),
        )
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn lines(numbers: std::ops::RangeInclusive<u32>) -> String {
    numbers.map(|number| format!("{number}\n")).collect()
}

fn short(files: &[FileChange]) -> Vec<(&str, String)> {
    let files = files.iter();
    files
        .map(|file| (file.kind.letter(), path_text(&file.path)))
        .collect()
}

fn texts_of(lines: &FileLines, kind: LineKind) -> Vec<&str> {
    let lines = lines.lines().iter().filter(|line| line.kind == kind);
    lines.map(|line| line.text.as_str()).collect()
}

#[test]
fn work_goes_from_its_copy_into_the_project() {
    let world = World::ready("");
    let (mut work, copy) = world.start();
    assert_eq!(work.branch, "todo-4-draw-the-clock");
    assert_eq!(work.target, "main");
    assert_eq!(world.copies.work_folder(&work.branch).unwrap(), copy);
    assert_eq!(
        world.copies.hand_in(&work).unwrap_err(),
        CopyError::NoChange
    );

    write(&copy.join("clock \u{e9}.txt"), "tick");
    fs::write(copy.join("picture"), b"a\0b").unwrap();
    world.git(&copy, &["mv", "dir/b c.txt", "dir/d.txt"]);
    let first = world.commit(&copy, "Draw \"it\"");
    write(&copy.join("a.txt"), &lines(2..=31));
    write(&copy.join("open"), "x\r\n");
    let error = world.copies.hand_in(&work).unwrap_err();
    assert_eq!(
        error,
        CopyError::NotCommitted(vec!["a.txt".into(), "open".into()])
    );

    let changes = world.copies.work_changes(&work).unwrap();
    let [open, commit] = &changes.entries[..] else {
        panic!("{changes:?}");
    };
    assert_eq!(open.part, ChangePart::Open);
    assert!(open.at > 0);
    assert_eq!(
        short(&open.files),
        [("M", "a.txt".into()), ("A", "open".into())]
    );
    assert_eq!(commit.part, ChangePart::Commit(first));
    assert_eq!(commit.title, "Draw \"it\"");
    let files = [
        ("A", "clock \u{e9}.txt".to_owned()),
        ("R", "dir/d.txt".into()),
        ("A", "picture".into()),
    ];
    assert_eq!(short(&commit.files), files);
    assert_eq!(
        changes.lines(),
        LineCount {
            added: 3,
            removed: 1
        }
    );

    let show = |entry: &ChangeEntry, file: usize, mode| {
        let file = &entry.files[file];
        world
            .copies
            .file(Some(&work), &entry.part, file, mode)
            .unwrap()
    };
    let diff = show(open, 0, FileMode::Changes);
    assert_eq!(texts_of(&diff, LineKind::Added), ["31"]);
    assert_eq!(texts_of(&diff, LineKind::Removed), ["1"]);
    let diff = show(open, 1, FileMode::Changes);
    assert_eq!(texts_of(&diff, LineKind::Added), ["x\r"]);
    assert_eq!(show(open, 0, FileMode::File).lines().len(), 30);
    let diff = show(commit, 0, FileMode::Changes);
    assert_eq!(texts_of(&diff, LineKind::Added), ["tick"]);
    let notes = texts_of(&diff, LineKind::Note);
    assert_eq!(notes.last(), Some(&"No newline at end of file"));
    assert_eq!(show(commit, 1, FileMode::File).lines()[0].text, "one");
    assert_eq!(show(commit, 1, FileMode::Changes).lines(), []);
    for mode in [FileMode::Changes, FileMode::File] {
        assert_eq!(show(commit, 2, mode), FileLines::Binary);
    }

    world.commit(&copy, "More");
    world.hand_in(&mut work);
    let (files, open) = world.copies.work_files(&work).unwrap();
    assert_eq!((files.len(), open.len()), (5, 0));

    // Other changes of the user stay.
    world.write("mine.txt", "mine");
    world.write("dir/staged", "staged");
    world.git(&world.top(), &["add", "dir/staged"]);
    let title = "# Draw the clock";
    let prepared = world.copies.prepare(&work, title).unwrap();
    assert_eq!(
        world.git(&world.top(), &["rev-parse", "main"]),
        prepared.from
    );
    world
        .copies
        .keep(&work.branch, work.head.as_ref().unwrap())
        .unwrap();
    world
        .copies
        .land(&work.target, &prepared.from, &prepared.to)
        .unwrap();
    // One more time is the same.
    world
        .copies
        .land(&work.target, &prepared.from, &prepared.to)
        .unwrap();
    assert_eq!(world.read("a.txt"), lines(2..=31));
    assert_eq!(world.read("clock \u{e9}.txt"), "tick");
    let status = world.git(&world.top(), &["status", "--porcelain"]);
    assert_eq!(status, "A  dir/staged\n?? mine.txt");
    let log = world.git(&world.top(), &["log", "--format=%an|%ae|%cn|%B"]);
    assert_eq!(
        log.lines().next(),
        Some("Test User|test@example.com|Test User|# Draw the clock")
    );
    let parent = world.git(&world.top(), &["rev-parse", "HEAD^"]);
    assert_eq!(parent, prepared.from);

    assert!(world.copies.remove(&work.branch, false).unwrap());
    world.copies.remove(&work.branch, true).unwrap();
    assert!(!copy.exists());
    assert_eq!(
        world.git(&world.top(), &["branch", "--format=%(refname:short)"]),
        "main"
    );
    work.state = WorkState::Approved;
    let later = world.copies.work_changes(&work).unwrap();
    assert_eq!(later.entries.len(), 2);
    let entry = &later.entries[1];
    let lines = world
        .copies
        .file(Some(&work), &entry.part, &entry.files[0], FileMode::Changes);
    assert_eq!(texts_of(&lines.unwrap(), LineKind::Added), ["tick"]);
    // The name stays in use as long as the to-do is there.
    let again = world.copies.start(todo(), "Draw the clock").unwrap();
    assert_eq!(again.branch, "todo-4-draw-the-clock-2");
    world.copies.forget(&work.branch).unwrap();
    assert!(world.git(&world.top(), &["for-each-ref", KEPT]).is_empty());
}

#[test]
fn a_name_of_the_user_is_never_used() {
    let world = World::ready("");
    world.git(&world.top(), &["branch", "todo-4-draw-the-clock"]);
    StateFolder::create(world.copies.copy("todo-4-draw-the-clock-2")).unwrap();
    let (work, _) = world.start();
    assert_eq!(work.branch, "todo-4-draw-the-clock-3");
    assert_eq!(world.names().len(), 2);
}

#[test]
fn a_project_that_cannot_have_a_copy_says_why() {
    let world = World::new("");
    let start = |world: &World| world.copies.start(todo(), "x").unwrap_err();
    assert_eq!(start(&world), CopyError::Git(GitError::NoRepository));
    let error = world.copies.project_changes().unwrap_err();
    assert_eq!(error.to_string(), "The project is not a Git repository.");

    world.git(&world.top(), &["init", "-q"]);
    assert_eq!(start(&world), CopyError::Unborn);
    // The first files show also without a commit.
    world.write("a", "1\n");
    let changes = world.copies.project_changes().unwrap();
    assert_eq!(short(&changes.entries[0].files), [("A", "a".into())]);
    let entry = &changes.entries[0];
    let lines = world
        .copies
        .file(None, &entry.part, &entry.files[0], FileMode::Changes);
    assert_eq!(texts_of(&lines.unwrap(), LineKind::Added), ["1"]);

    world.commit(&world.top(), "First");
    assert!(world.copies.project_changes().unwrap().entries.is_empty());
    world.git(&world.top(), &["checkout", "-q", "--detach"]);
    assert_eq!(start(&world), CopyError::Detached);
    assert!(world.names().is_empty());
    let branches = world.git(&world.top(), &["branch", "--format=%(refname:short)"]);
    assert!(!branches.contains("todo"), "{branches}");
}

#[test]
fn a_project_can_be_a_folder_of_the_repository() {
    let world = World::ready("apps/office one");
    let (mut work, copy) = world.start();
    // The first commit does not have the folder.
    let folder = world.copies.work_folder(&work.branch).unwrap();
    assert_eq!(folder, copy.join("apps/office one"));
    write(&folder.join("main.rs"), "fn main() {}\n");
    world.commit(&copy, "Main");
    let changes = world.copies.work_changes(&work).unwrap();
    let name = "apps/office one/main.rs".to_owned();
    assert_eq!(short(&changes.entries[0].files), [("A", name.clone())]);
    world.hand_in(&mut work);
    for file in ["main.rs", &name] {
        let place = world.copies.line(&work, file, LineSide::New, 1).unwrap();
        assert_eq!(
            (place.file, place.line_text),
            (name.clone(), "fn main() {}".into())
        );
    }

    // Only the changes of the project folder show without a copy.
    world.write("outside", "x");
    write(&world.project.join("inside"), "x");
    let changes = world.copies.project_changes().unwrap();
    let inside = ("A", "apps/office one/inside".to_owned());
    assert_eq!(short(&changes.entries[0].files), [inside]);

    let prepared = world.copies.prepare(&work, "Main").unwrap();
    world
        .copies
        .land("main", &prepared.from, &prepared.to)
        .unwrap();
    assert!(world.project.join("main.rs").is_file());
}

#[test]
fn an_approval_never_touches_changes_of_the_user() {
    let world = World::ready("");
    let (work, copy) = world.handed_in();
    let blocked = |world: &World, files: &[&str]| {
        let before = world.state();
        let error = world.copies.prepare(&work, "Draw").unwrap_err();
        let files = files.iter().map(|file| (*file).to_owned()).collect();
        assert_eq!(error, CopyError::Blocked(files));
        assert_eq!(world.state(), before);
    };
    world.write("a.txt", "mine\n");
    blocked(&world, &["a.txt"]);
    world.git(&world.top(), &["add", "a.txt"]);
    write(&world.top().join("a.txt"), &lines(1..=30));
    blocked(&world, &["a.txt"]);
    world.git(&world.top(), &["reset", "-q", "--hard"]);

    world.write("new/clock.txt", "mine\n");
    blocked(&world, &["new/clock.txt"]);
    // Git would replace an ignored file.
    world.write(".git/info/exclude", "clock.txt\nnew\n");
    blocked(&world, &["new/clock.txt"]);
    fs::remove_dir_all(world.top().join("new")).unwrap();
    world.write("new", "a file");
    blocked(&world, &["new"]);
    fs::remove_file(world.top().join("new")).unwrap();
    world.write("new/clock.txt/deep", "mine");
    blocked(&world, &["new/clock.txt/deep"]);
    fs::remove_dir_all(world.top().join("new")).unwrap();

    world.git(&world.top(), &["checkout", "-q", "-b", "other"]);
    let error = world.copies.prepare(&work, "Draw").unwrap_err();
    assert_eq!(error, CopyError::OtherBranch("main".into()));
    world.git(&world.top(), &["checkout", "-q", "--detach"]);
    assert_eq!(
        world.copies.prepare(&work, "Draw").unwrap_err(),
        CopyError::Detached
    );
    world.git(&world.top(), &["checkout", "-q", "main"]);

    // The copy must be what the agent handed in.
    write(&copy.join("late"), "x");
    assert_eq!(
        world.copies.prepare(&work, "Draw").unwrap_err(),
        CopyError::Changed
    );
    world.commit(&copy, "Late");
    assert_eq!(
        world.copies.prepare(&work, "Draw").unwrap_err(),
        CopyError::Changed
    );
    world.git(&copy, &["reset", "-q", "--hard", "HEAD^"]);
    world.copies.prepare(&work, "Draw").unwrap();
}

#[test]
fn a_conflict_changes_nothing_and_the_update_solves_it() {
    let world = World::ready("");
    let (mut work, copy) = world.handed_in();
    world.write("a.txt", &format!("mine\n{}", lines(1..=30)));
    world.write("more", "more");
    world.commit(&world.top(), "Mine");
    let before = world.state();
    let error = world.copies.prepare(&work, "Draw").unwrap_err();
    assert_eq!(error, CopyError::Conflict(vec!["a.txt".into()]));
    assert_eq!(world.state(), before);

    assert_eq!(world.copies.update(&work).unwrap(), ["a.txt"]);
    // One more call gives the same files.
    assert_eq!(world.copies.update(&work).unwrap(), ["a.txt"]);
    let open = world.copies.work_changes(&work).unwrap();
    assert_eq!(open.entries[0].part, ChangePart::Open);
    write(
        &copy.join("a.txt"),
        &format!("mine\ntop\n{}", lines(1..=30)),
    );
    world.git(&copy, &["add", "-A"]);
    assert!(matches!(
        world.copies.hand_in(&work),
        Err(CopyError::NotCommitted(_))
    ));
    world.git(&copy, &["commit", "-q", "--no-edit"]);
    assert!(world.copies.update(&work).unwrap().is_empty());
    world.hand_in(&mut work);
    assert_eq!(work.base, before.0);
    // The part of the user is not in the work.
    let (files, _) = world.copies.work_files(&work).unwrap();
    assert_eq!(short(&files).len(), 3);
    let changes = world.copies.work_changes(&work).unwrap();
    let titles: Vec<_> = changes.entries.iter().map(|it| it.title.as_str()).collect();
    assert_eq!(titles, ["Update from main", "Draw"]);
    let prepared = world.copies.prepare(&work, "Draw").unwrap();
    world
        .copies
        .land("main", &prepared.from, &prepared.to)
        .unwrap();
    assert!(world.read("a.txt").starts_with("mine\ntop\n1\n"));

    // A second approval has nothing to do.
    let again = world.copies.prepare(&work, "Draw").unwrap();
    assert_eq!(again.from, again.to);
    world.copies.land("main", &again.from, &again.to).unwrap();
}

#[test]
fn an_update_without_a_conflict_shows_no_change() {
    let world = World::ready("");
    let (work, copy) = world.start();
    write(&copy.join("x"), "x");
    world.commit(&copy, "X");
    world.write("y", "y");
    world.commit(&world.top(), "Y");
    assert!(world.copies.update(&work).unwrap().is_empty());
    assert!(copy.join("y").is_file());
    let changes = world.copies.work_changes(&work).unwrap();
    assert_eq!(changes.entries.len(), 1);
    write(&copy.join("x"), "z");
    let error = world.copies.update(&work).unwrap_err();
    assert_eq!(error, CopyError::NotCommitted(vec!["x".into()]));
}

#[test]
fn an_interrupted_approval_goes_back() {
    let world = World::ready("");
    let (work, _) = world.handed_in();
    let before = world.state();
    let prepared = world.copies.prepare(&work, "Draw").unwrap();
    let (from, to) = (prepared.from.as_str(), prepared.to.as_str());

    // Git wrote all files and the index, but not the branch.
    world.git(&world.top(), &["read-tree", "-m", "-u", from, to]);
    assert!(world.top().join("new/clock.txt").is_file());
    world.copies.undo("main", from, to).unwrap();
    assert_eq!(world.state(), before);
    assert_eq!(world.read("dir/b c.txt"), "one\n");

    // Git wrote a part of the files, and no index.
    world.write("new/clock.txt", "tick\n");
    world.copies.undo("main", from, to).unwrap();
    assert_eq!(world.state(), before);
    world.write("a.txt", "half");
    let error = world.copies.undo("main", from, to).unwrap_err();
    assert_eq!(error, CopyError::Blocked(vec!["a.txt".into()]));
    assert_eq!(world.read("a.txt"), "half");
    world.git(&world.top(), &["reset", "-q", "--hard"]);

    // A lock of another Git stops the approval.
    world.write(".git/index.lock", "");
    let error = world.copies.land("main", from, to).unwrap_err();
    assert!(error.to_string().contains("index.lock"), "{error}");
    fs::remove_file(world.top().join(".git/index.lock")).unwrap();
    assert_eq!(world.state(), before);
    assert!(!world.copies.has_landed("main", to).unwrap());
    world.copies.land("main", from, to).unwrap();
    // After the last step there is nothing to undo.
    world.copies.undo("main", from, to).unwrap();
    assert!(world.top().join("new/clock.txt").is_file());
}

#[test]
fn a_lost_copy_is_an_error() {
    let world = World::ready("");
    let (work, copy) = world.handed_in();
    let gone = CopyError::Gone(copy.display().to_string());
    fs::remove_dir_all(&copy).unwrap();
    assert_eq!(world.copies.hand_in(&work).unwrap_err(), gone);
    assert_eq!(world.copies.update(&work).unwrap_err(), gone);
    assert_eq!(world.copies.work_changes(&work).unwrap_err(), gone);
    assert_eq!(world.copies.prepare(&work, "Draw").unwrap_err(), gone);
    // The commits are still there, so the copy can come back.
    let add = [
        "worktree",
        "add",
        "-q",
        "-f",
        copy.to_str().unwrap(),
        &work.branch,
    ];
    world.git(&world.top(), &add);
    world.copies.prepare(&work, "Draw").unwrap();
    fs::remove_dir_all(&copy).unwrap();
    assert!(!world.copies.remove(&work.branch, false).unwrap());
    assert!(world.copies.remove(&work.branch, true).unwrap());
    assert!(
        !world
            .git(&world.top(), &["worktree", "list"])
            .contains("todo-4")
    );

    let (work, copy) = world.start();
    world.git(&copy, &["checkout", "-q", "--detach"]);
    let lost = CopyError::LostBranch(work.branch.clone());
    assert_eq!(world.copies.hand_in(&work).unwrap_err(), lost);
}

#[test]
fn only_a_copy_without_own_changes_goes_away_alone() {
    let world = World::ready("");
    let (work, copy) = world.start();
    write(&copy.join("x"), "x");
    assert!(!world.copies.remove(&work.branch, false).unwrap());
    world.commit(&copy, "X");
    assert!(!world.copies.remove(&work.branch, false).unwrap());
    assert!(copy.join("x").is_file());
    let head = world.git(&copy, &["rev-parse", "HEAD"]);
    world.copies.keep(&work.branch, &head).unwrap();
    // The private name has the commit now. An ignored file does not matter.
    world.write(".git/info/exclude", "target\n");
    write(&copy.join("target/big"), "x");
    assert!(world.copies.remove(&work.branch, false).unwrap());
    assert!(!copy.exists());
}

#[test]
fn a_comment_of_an_agent_finds_the_commit_of_its_line() {
    let world = World::ready("");
    let (mut work, copy) = world.start();
    write(&copy.join("a.txt"), &format!("new\n{}", lines(1..=29)));
    let first = world.commit(&copy, "First change");
    write(
        &copy.join("a.txt"),
        &format!("more\nnew\n{}", lines(1..=29)),
    );
    let second = world.commit(&copy, "Second change");
    world.hand_in(&mut work);
    let line = |side, line| world.copies.line(&work, "a.txt", side, line);
    let at = |side, number| {
        let place = line(side, number).unwrap();
        (place.commit, place.line, place.line_text)
    };
    assert_eq!(at(LineSide::New, 1), (Some(second), 1, "more".into()));
    assert_eq!(at(LineSide::New, 2), (Some(first.clone()), 1, "new".into()));
    assert_eq!(at(LineSide::New, 5), (None, 5, "3".into()));
    assert_eq!(at(LineSide::Old, 30), (Some(first), 30, "30".into()));
    assert_eq!(at(LineSide::Old, 3), (None, 3, "3".into()));
    for bad in [0, 99] {
        assert!(matches!(
            line(LineSide::New, bad),
            Err(CopyError::LineNotFound { .. })
        ));
    }
    let error = world.copies.line(&work, "dir/b c.txt", LineSide::New, 1);
    assert!(matches!(error, Err(CopyError::FileNotFound(_))));
}

#[test]
fn a_missing_git_is_an_error() {
    let world = World::new("");
    let mut environment = Environment::default();
    environment.set("PATH", world.folder.path());
    let floor = StateFolder::create(world.folder.path().join("state")).unwrap();
    let runtime = world.runtime.handle().clone();
    let error = Copies::new(&environment, runtime, &world.project, &floor).err();
    assert_eq!(error, Some(CopyError::Git(GitError::Missing)));
}

#[test]
fn a_change_in_the_same_moment_as_the_index_is_open() {
    let world = World::ready("");
    let (work, copy) = world.start();
    let index = PathBuf::from(world.git(&copy, &["rev-parse", "--git-path", "index"]));
    let index = copy.join(index);
    let moment = UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 123_456_700);
    let set_time = |path: &Path| {
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(moment).unwrap();
    };
    // Only the size and the time of the file count then.
    world.git(&copy, &["config", "core.trustctime", "false"]);
    let file = copy.join("dir/b c.txt");
    set_time(&file);
    world.git(&copy, &["add", "-A"]);
    write(&file, "two\n");
    set_time(&file);
    set_time(&index);

    let open = |count: usize| {
        let changes = world.copies.work_changes(&work).unwrap();
        let entry = &changes.entries[0];
        assert_eq!(entry.part, ChangePart::Open);
        assert_eq!(entry.files.len(), count);
        let changed = entry.files.iter().find(|it| it.path.ends_with("b c.txt"));
        let lines = world.copies.file(
            Some(&work),
            &entry.part,
            changed.unwrap(),
            FileMode::Changes,
        );
        assert_eq!(lines.unwrap().lines().len(), 3);
    };
    open(1);
    // Git writes the copied index again for a new file.
    write(&copy.join("new.txt"), "new\n");
    open(2);
    let time = index.metadata().unwrap().modified().unwrap();
    assert_eq!(time, moment);
}
