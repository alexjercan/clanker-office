//! The history of the project, Sync, Push and GitHub, with a real Git and a fake `gh`.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use common::{Floor, LIMIT, World};
use office_core::harness::Harness;
use office_core::repository::{
    CheckState, CommitRef, GitHub, GitHubOverview, GitHubProblem, Head, History, PushPlan, RefKind,
    RemoteBranch,
};
use office_core::work::{FileChange, path_text};
use serde_json::Value;

const MANY: usize = 100;

/// A project with one commit, and a remote repository that has it.
struct Setup {
    world: World,
    remote: PathBuf,
    other: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let world = World::new();
        world.repository(world.folder.path());
        let (remote, other) = (world.path("remote.git"), world.path("other"));
        let root = world.folder.path();
        world.git(root, &["init", "-q", "--bare", "remote.git"]);
        let setup = Self {
            world,
            remote,
            other,
        };
        setup.git(&["remote", "add", "origin", setup.remote.to_str().unwrap()]);
        setup.git(&["push", "-q", "-u", "origin", "main"]);
        setup
    }

    fn git(&self, arguments: &[&str]) -> String {
        let text = self.world.git(&self.world.project(), arguments);
        text.trim().to_owned()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.world.project().join(name), text).unwrap();
    }

    fn commit(&self, name: &str, text: &str) -> String {
        self.write(name, text);
        self.world.commit(&self.world.project(), name);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Another person adds a commit to the remote repository.
    fn commit_of_other(&self, name: &str, text: &str) -> String {
        if !self.other.exists() {
            let remote = self.remote.to_str().unwrap();
            let root = self.world.folder.path();
            self.world.git(root, &["clone", "-q", remote, "other"]);
        }
        fs::write(self.other.join(name), text).unwrap();
        self.world.commit(&self.other, name);
        self.world
            .git(&self.other, &["push", "-q", "origin", "main"]);
        self.remote_main()
    }

    fn remote_git(&self, arguments: &[&str]) -> String {
        self.world.git(&self.remote, arguments).trim().to_owned()
    }

    fn remote_main(&self) -> String {
        self.remote_git(&["rev-parse", "refs/heads/main"])
    }
}

fn wait<T>(answer: &Receiver<T>) -> T {
    answer.recv_timeout(LIMIT).expect("an answer comes")
}

fn history(floor: &Floor<'_>) -> History {
    let history = wait(&floor.api.history(MANY)).unwrap();
    history.expect("the project has a repository")
}

fn origin() -> RemoteBranch {
    RemoteBranch {
        remote: "origin".into(),
        branch: "main".into(),
    }
}

fn sync(floor: &Floor<'_>) -> Result<(), String> {
    wait(&floor.api.sync("main".into(), origin()))
}

fn plan(floor: &Floor<'_>) -> PushPlan {
    wait(&floor.api.push_plan()).unwrap()
}

fn push(floor: &Floor<'_>, plan: &PushPlan) -> Result<(), String> {
    wait(&floor.api.push(plan.clone()))
}

fn named(kind: RefKind, name: &str) -> CommitRef {
    CommitRef {
        kind,
        name: name.into(),
    }
}

/// The name, the new lines and the removed lines of each file.
fn numbers(files: &[FileChange]) -> Vec<(String, u32, u32)> {
    let read = |file: &FileChange| {
        let lines = file.lines.expect("it is a text file");
        (path_text(&file.path), lines.added, lines.removed)
    };
    files.iter().map(read).collect()
}

#[test]
fn a_project_without_git_has_no_history() {
    let world = World::new();
    world.link("git");
    let floor = world.open();
    assert_eq!(wait(&floor.api.history(MANY)), Ok(None));
    for error in [
        wait(&floor.api.push_plan()).unwrap_err(),
        sync(&floor).unwrap_err(),
    ] {
        assert!(error.contains("not a Git repository"), "{error}");
    }
    let none = Ok(GitHub::Disconnected(GitHubProblem::NoRepository));
    assert_eq!(wait(&floor.api.github()), none);
}

#[test]
fn a_new_repository_and_a_branch_without_upstream_have_clean_states() {
    let world = World::new();
    world.link("git");
    let project = world.project();
    world.git(&project, &["init", "-q", "-b", "main"]);
    let floor = world.open();
    let new = history(&floor);
    let head = Head::Branch {
        name: "main".into(),
        commit: None,
    };
    assert_eq!((new.head, new.upstream), (head, None));
    assert!(new.commits.is_empty() && !new.more);

    let setup = Setup::new();
    setup.git(&["checkout", "-q", "-b", "own"]);
    let commit = setup.commit("a.txt", "a\n");
    let floor = setup.world.open();
    let own = history(&floor);
    assert_eq!(own.upstream, None);
    assert!(own.commits.iter().all(|commit| !commit.unpushed));
    let error = "own has no upstream branch.";
    assert_eq!(wait(&floor.api.push_plan()).unwrap_err(), error);
    let result = wait(&floor.api.sync("own".into(), origin()));
    assert_eq!(result.unwrap_err(), error);

    setup.git(&["checkout", "-q", "--detach"]);
    let detached = history(&floor);
    assert_eq!(detached.head, Head::Detached(commit));
    assert_eq!(detached.upstream, None);
    let error = wait(&floor.api.push_plan()).unwrap_err();
    assert_eq!(error, "The project is not on a branch.");
}

#[test]
fn the_history_has_parents_names_and_the_state_of_each_commit() {
    let setup = Setup::new();
    let first = setup.git(&["rev-parse", "HEAD"]);
    setup.git(&["tag", "-a", "v1", "-m", "one"]);
    // A tag of a file is not a commit.
    setup.git(&["tag", "file", "HEAD^{tree}"]);
    setup.git(&["checkout", "-q", "-b", "side"]);
    let side = setup.commit("side.txt", "1\n2\n");
    setup.git(&["checkout", "-q", "main"]);
    let main = setup.commit("main.txt", "1\n");
    setup.git(&["merge", "-q", "--no-ff", "-m", "Merge side", "side"]);
    let merge = setup.git(&["rev-parse", "HEAD"]);

    let floor = setup.world.open();
    let history = history(&floor);
    let upstream = history.upstream.as_ref().unwrap();
    assert_eq!((upstream.ahead, upstream.behind), (3, 0));
    assert_eq!(
        (&upstream.at, &upstream.commit),
        (&origin(), &Some(first.clone()))
    );
    assert_eq!(history.commits.len(), 4);
    let newest = &history.commits[0];
    assert_eq!(newest.hash, merge);
    assert_eq!(newest.parents, [main.clone(), side.clone()]);
    assert_eq!(
        (&*newest.title, &*newest.author),
        ("Merge side", "Test User")
    );
    assert!(newest.at > 0);
    assert_eq!(
        newest.refs,
        [named(RefKind::Head, "HEAD"), named(RefKind::Branch, "main")]
    );
    let oldest = &history.commits[3];
    assert_eq!((&oldest.hash, oldest.parents.len()), (&first, 0));
    assert_eq!(
        oldest.refs,
        [
            named(RefKind::Remote, "origin/main"),
            named(RefKind::Tag, "v1")
        ]
    );
    let unpushed: Vec<_> = history
        .commits
        .iter()
        .map(|commit| commit.unpushed)
        .collect();
    assert_eq!(unpushed, [true, true, true, false]);

    let short = wait(&floor.api.history(2)).unwrap().unwrap();
    assert!(short.more && short.commits.len() == 2);
    let all = wait(&floor.api.history(4)).unwrap().unwrap();
    assert!(!all.more);

    // A merge shows what it brought into its first parent.
    let files = wait(&floor.api.commit_files(merge)).unwrap();
    assert_eq!(numbers(&files), [("side.txt".to_owned(), 2, 0)]);
}

#[test]
fn the_files_of_a_commit_have_their_numbers() {
    let setup = Setup::new();
    let first = setup.commit("a b.txt", "1\n2\n3\n");
    let second = setup.commit("a b.txt", "1\n3\n4\n5\n");
    let floor = setup.world.open();
    let files = |hash: &str| wait(&floor.api.commit_files(hash.into()));
    let of_first = files(&first).unwrap();
    assert_eq!(numbers(&of_first), [("a b.txt".to_owned(), 3, 0)]);
    let of_second = files(&second).unwrap();
    assert_eq!(numbers(&of_second), [("a b.txt".to_owned(), 2, 1)]);
    let root = setup.git(&["rev-list", "--max-parents=0", "HEAD"]);
    assert!(!files(&root).unwrap().is_empty());
    for wrong in ["HEAD", "--output=/tmp/x", ""] {
        assert!(files(wrong).unwrap_err().contains("not a commit"));
    }
}

#[test]
fn sync_takes_new_commits_and_keeps_other_local_changes() {
    let setup = Setup::new();
    let new = setup.commit_of_other("new.txt", "new\n");
    setup.world.git(&setup.other, &["tag", "v9"]);
    setup
        .world
        .git(&setup.other, &["push", "-q", "origin", "v9"]);
    setup.write("mine.txt", "mine\n");
    // Settings of the user do not change what the button does.
    setup.git(&["config", "pull.rebase", "true"]);
    setup.git(&["config", "remote.origin.tagOpt", "--tags"]);
    let floor = setup.world.open();
    sync(&floor).unwrap();
    assert_eq!(setup.git(&["rev-parse", "HEAD"]), new);
    assert_eq!(setup.git(&["rev-parse", "origin/main"]), new);
    assert_eq!(setup.git(&["tag"]), "");
    let mine = fs::read_to_string(setup.world.project().join("mine.txt")).unwrap();
    assert_eq!(mine, "mine\n");
    // Nothing new is not an error.
    sync(&floor).unwrap();
    let wrong = wait(&floor.api.sync("other".into(), origin()));
    assert!(wrong.unwrap_err().contains("changed"));
}

#[test]
fn sync_does_not_combine_different_commits() {
    let setup = Setup::new();
    let theirs = setup.commit_of_other("theirs.txt", "1\n");
    let mine = setup.commit("mine.txt", "1\n");
    setup.git(&["config", "pull.rebase", "true"]);
    let floor = setup.world.open();
    let error = sync(&floor).unwrap_err();
    assert_eq!(
        error,
        "main and origin/main have different commits. Sync does not combine them."
    );
    assert_eq!(setup.git(&["rev-parse", "HEAD"]), mine);
    // The history shows both sides now.
    let history = history(&floor);
    let upstream = history.upstream.unwrap();
    assert_eq!((upstream.ahead, upstream.behind), (1, 1));
    assert!(history.commits.iter().any(|commit| commit.hash == theirs));
    // A push does not replace the commit of the other person.
    let error = push(&floor, &plan(&floor)).unwrap_err();
    assert!(error.contains("Sync first"), "{error}");
    assert_eq!(setup.remote_main(), theirs);
}

#[test]
fn sync_does_not_overwrite_local_changes() {
    let setup = Setup::new();
    setup.commit("a.txt", "old\n");
    setup.git(&["push", "-q"]);
    let before = setup.git(&["rev-parse", "HEAD"]);
    setup.commit_of_other("a.txt", "theirs\n");
    setup.write("a.txt", "mine\n");
    let floor = setup.world.open();
    let changed = "Sync would overwrite your local changes:\na.txt";
    assert_eq!(sync(&floor).unwrap_err(), changed);
    let text = || fs::read_to_string(setup.world.project().join("a.txt")).unwrap();
    assert_eq!(text(), "mine\n");
    assert_eq!(setup.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(setup.git(&["stash", "list"]), "");

    // Git does not know this file yet, but Sync would write it.
    setup.git(&["checkout", "-q", "a.txt"]);
    setup.commit_of_other("b.txt", "theirs\n");
    setup.write("b.txt", "mine\n");
    let error = sync(&floor).unwrap_err();
    assert_eq!(error, "Sync would overwrite your local changes:\nb.txt");
}

#[test]
fn push_sends_only_the_commits_of_the_branch() {
    let setup = Setup::new();
    let commit = setup.commit("a.txt", "1\n");
    setup.git(&["tag", "-a", "v1", "-m", "one"]);
    setup.git(&["branch", "private"]);
    setup.git(&["config", "push.followTags", "true"]);
    setup.git(&["config", "push.default", "matching"]);
    let floor = setup.world.open();
    let plan = plan(&floor);
    let expected = PushPlan {
        branch: "main".into(),
        commit: commit.clone(),
        to: origin(),
        url: setup.remote.to_str().unwrap().into(),
    };
    assert_eq!(plan, expected);
    push(&floor, &plan).unwrap();
    assert_eq!(setup.remote_main(), commit);
    let refs = setup.remote_git(&["for-each-ref", "--format=%(refname)"]);
    assert_eq!(refs, "refs/heads/main");
    assert_eq!(history(&floor).upstream.unwrap().ahead, 0);

    // The user must see each new commit before the push.
    setup.commit("b.txt", "1\n");
    let error = push(&floor, &plan).unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(setup.remote_main(), commit);
}

#[test]
fn push_goes_to_the_named_upstream_and_shows_its_errors() {
    let setup = Setup::new();
    let root = setup.world.folder.path();
    setup
        .world
        .git(root, &["init", "-q", "--bare", "second.git"]);
    let second = setup.world.path("second.git");
    setup.git(&["remote", "add", "second", second.to_str().unwrap()]);
    setup.git(&["push", "-q", "-u", "second", "main:release"]);
    setup.git(&["config", "remote.pushDefault", "origin"]);
    let before = setup.remote_main();
    let commit = setup.commit("a.txt", "1\n");
    let floor = setup.world.open();
    let to_second = plan(&floor);
    assert_eq!(to_second.to.to_string(), "second/release");

    // The own check of the user stops it, and its text arrives.
    let hook = setup.world.project().join(".git/hooks/pre-push");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho 'the tests failed' >&2\nexit 1\n").unwrap();
    make_program(&hook);
    let error = push(&floor, &to_second).unwrap_err();
    assert!(error.contains("the tests failed"), "{error}");
    fs::remove_file(&hook).unwrap();

    push(&floor, &to_second).unwrap();
    let release = setup
        .world
        .git(&second, &["rev-parse", "refs/heads/release"]);
    assert_eq!(release.trim(), commit);
    assert_eq!(setup.remote_main(), before);

    // Another person deleted the branch. A push must not make it again.
    setup
        .world
        .git(&second, &["update-ref", "-d", "refs/heads/release"]);
    setup.commit("b.txt", "1\n");
    let error = push(&floor, &plan(&floor)).unwrap_err();
    assert_eq!(error, "second/release does not exist any more.");
    assert_eq!(setup.world.git(&second, &["for-each-ref"]), "");

    let origin = setup.remote.to_str().unwrap();
    setup.git(&["remote", "set-url", "--add", "--push", "second", origin]);
    setup.git(&[
        "remote",
        "set-url",
        "--add",
        "--push",
        "second",
        second.to_str().unwrap(),
    ]);
    let error = wait(&floor.api.push_plan()).unwrap_err();
    assert!(error.contains("more than one address"), "{error}");
}

#[test]
fn an_error_does_not_show_a_password() {
    let setup = Setup::new();
    // Nothing listens on this port.
    let url = "http://me:topsecret@127.0.0.1:9/office.git";
    setup.git(&["remote", "set-url", "origin", url]);
    let floor = setup.world.open();
    let plan = plan(&floor);
    assert_eq!(plan.url, "http://***@127.0.0.1:9/office.git");
    for error in [sync(&floor).unwrap_err(), push(&floor, &plan).unwrap_err()] {
        assert!(!error.contains("topsecret"), "{error}");
    }
}

#[test]
fn agents_have_no_tool_for_the_repository() {
    let setup = Setup::new();
    let floor = setup.world.open();
    floor.hire("Ada", Harness::Codex, None);
    let mcp = setup.world.mcp(Harness::Codex);
    let tools = mcp.rpc("tools/list", serde_json::json!({}));
    let tools = tools["tools"].as_array().unwrap();
    assert!(!tools.is_empty());
    let name = |tool: &Value| tool["name"].as_str().unwrap().to_owned();
    for name in tools.iter().map(name) {
        let is_private = ["git", "sync", "push", "history", "utilization", "disk"]
            .iter()
            .any(|part| name.contains(part));
        assert!(!is_private, "{name}");
    }
}

fn make_program(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// It answers from files, and an `error` file gives its code and text.
const GH: &str = r#"#!/bin/sh
folder="${0%/bin/gh}/gh"
echo "$*" >> "$folder/calls"
if [ -f "$folder/error" ]; then
    read -r code text < "$folder/error"
    echo "$text" >&2
    exit "$code"
fi
[ "$1" = auth ] && exit 1
cat "$folder/$1.json"
"#;

fn github(floor: &Floor<'_>) -> Result<GitHub, String> {
    wait(&floor.api.github())
}

fn connected(floor: &Floor<'_>) -> GitHubOverview {
    match github(floor) {
        Ok(GitHub::Connected(overview)) => overview,
        other => panic!("{other:?}"),
    }
}

#[test]
fn github_shows_pull_requests_runs_and_releases() {
    let setup = Setup::new();
    let world = &setup.world;
    let floor = world.open();
    let without = |problem| Ok(GitHub::Disconnected(problem));
    // The remote is a folder.
    assert_eq!(github(&floor), without(GitHubProblem::NoRemote));
    let page = "git@github.com:someone/office.git";
    setup.git(&["remote", "set-url", "origin", page]);
    assert_eq!(github(&floor), without(GitHubProblem::NoProgram));

    world.link("cat");
    let folder = world.path("gh");
    fs::create_dir(&folder).unwrap();
    world.install("gh", GH);
    let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
    write(
        "error",
        "4 To get started with GitHub CLI, please run: gh auth login\n",
    );
    assert_eq!(github(&floor), without(GitHubProblem::NoLogin));
    write("error", "1 HTTP 401: Bad credentials\n");
    assert_eq!(github(&floor), without(GitHubProblem::NoLogin));
    write("error", "1 error connecting to api.github.com\n");
    let error = github(&floor).unwrap_err();
    assert_eq!(error, "GitHub: error connecting to api.github.com");
    fs::remove_file(folder.join("error")).unwrap();

    write(
        "pr.json",
        r#"[{"number":7,"title":"Draw","author":{"login":"ada"},"headRefName":"draw","isDraft":true,
        "statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}],"url":"https://github.com/someone/office/pull/7"}]"#,
    );
    write(
        "run.json",
        r#"[{"workflowName":"CI","name":"Draw","headBranch":"draw","headSha":"abc","status":"in_progress","conclusion":"",
        "startedAt":"2026-12-28T10:00:00Z","updatedAt":"2026-12-28T10:01:00Z","url":"javascript:alert(1)"}]"#,
    );
    write(
        "release.json",
        r#"[{"tagName":"v1","name":"One","publishedAt":"2026-12-28T10:00:00Z"}]"#,
    );
    let overview = connected(&floor);
    assert_eq!(overview.repository, "someone/office");
    let pull = &overview.pulls[0];
    assert_eq!(
        (pull.number, pull.draft, pull.checks),
        (7, true, Some(CheckState::Passed))
    );
    assert_eq!((&*pull.author, &*pull.branch), ("ada", "draw"));
    let run = &overview.runs[0];
    assert_eq!(
        (&*run.name, run.state, run.ended_at),
        ("CI", CheckState::Running, None)
    );
    assert!(run.started_at.is_some());
    assert_eq!(run.url, "", "only an address of the web is usable");
    let release = &overview.releases[0];
    assert_eq!(
        release.url,
        "https://github.com/someone/office/releases/tag/v1"
    );
    assert_eq!(overview.error, None);

    // Without the network, the last answer stays.
    write("error", "1 no network\n");
    let old = connected(&floor);
    assert_eq!(old.error.as_deref(), Some("GitHub: no network"));
    assert_eq!((old.at, old.pulls), (overview.at, overview.pulls));

    // It asks only for the repository of the remote, and it changes nothing.
    let calls = fs::read_to_string(folder.join("calls")).unwrap();
    for call in calls.lines() {
        assert!(
            call.contains(" list ") && call.ends_with("--repo github.com/someone/office"),
            "{call}"
        );
    }
    fs::remove_file(folder.join("error")).unwrap();
    setup.git(&["remote", "set-url", "origin", "git@git.example.com:a/b.git"]);
    assert_eq!(github(&floor), without(GitHubProblem::NoRemote));
}
