//! The history of the project, and the two actions of the user with its remote repository.
//! No tool of an agent may use this part. Each function waits for Git.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use office_core::repository::{
    Commit, CommitRef, Head, History, PushPlan, RefKind, RemoteBranch, Upstream,
};
use office_core::work::FileChange;
use office_harnesses::environment::Environment;
use thiserror::Error;
use tokio::runtime::Handle;

use crate::copies::{DIFF, HEAD, HEADS, LIST, names, parse_list};
use crate::floor::{Shared, lock};
use crate::git::{Git, GitError};

const REMOTES: &str = "refs/remotes/";
const TAGS: &str = "refs/tags/";
const SYNC_TIME: Duration = Duration::from_secs(120);
/// The own checks of the user can run before a push.
const PUSH_TIME: Duration = Duration::from_secs(300);
const REMOTE_READ_TIME: Duration = Duration::from_secs(30);
const REF_FORMAT: &str = "--format=%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00%(refname)%00%(symref)";
const UPSTREAM_FORMAT: &str =
    "--format=%(refname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)";
const COMMIT_FORMAT: &str = "--format=tformat:%H%x00%P%x00%an%x00%ct%x00%s";
const COMMIT_FIELDS: usize = 5;
const COMMIT_TYPE: &str = "commit";
const HASH_LENGTHS: [usize; 2] = [40, 64];
const HIDDEN: &str = "***";
const SSH_SCHEMES: [&str; 4] = ["ssh", "git", "git+ssh", "ssh+git"];

// Texts of Git. The runner sets the language.
const DIVERGED: [&str; 2] = ["Not possible to fast-forward", "can't be fast-forwarded"];
const OVERWRITTEN: &str = "would be overwritten by merge";
const REJECTED: [&str; 2] = ["(fetch first)", "(non-fast-forward)"];

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub(crate) enum RepositoryError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("The project is not on a branch.")]
    Detached,
    #[error("The branch \"{0}\" has no commit yet.")]
    Unborn(String),
    #[error("{0} has no upstream branch.")]
    NoUpstream(String),
    #[error("The branch or its upstream branch changed. Look at it again.")]
    Changed,
    #[error("{branch} and {upstream} have different commits. Sync does not combine them.")]
    Diverged {
        branch: String,
        upstream: RemoteBranch,
    },
    #[error("Sync would overwrite your local changes:\n{}", names(.0))]
    LocalChanges(Vec<String>),
    #[error("{0} does not exist any more.")]
    Gone(RemoteBranch),
    #[error("{0} has more than one address for a push.")]
    ManyUrls(String),
    #[error("{0} has commits that this project does not have. Sync first.")]
    Behind(RemoteBranch),
    #[error("The push did not end in time. {0} did not get the commits.")]
    PushTime(RemoteBranch),
    #[error("The push did not end in time. It is not known if {0} has the commits.")]
    PushUnknown(RemoteBranch),
    #[error("This is not a commit: {0}")]
    NoCommit(String),
}

type Result<T> = std::result::Result<T, RepositoryError>;

/// The address without its secrets: a password, a token in place of the name, and all after "?" or "#".
/// Git accepts addresses that a parser refuses, so this reads only the text. In doubt it hides more.
fn shown_url(url: &str) -> String {
    // The short form of SSH and a folder have no password.
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let (host, path) = match (host.rsplit_once('@'), path.rsplit_once('@')) {
        // The host can be a part of the password, so no part is safe.
        (Some(_), Some(_)) => return format!("{scheme}://{HIDDEN}"),
        // This can be a password with one of the characters that end a host.
        (None, Some((_, end))) if host.contains(':') => {
            let (host, path) = end.split_at(end.find(['/', '?', '#']).unwrap_or(end.len()));
            (format!("{HIDDEN}@{host}"), path)
        }
        (Some((user, host)), None) => {
            // SSH needs the name, and it is not a secret there.
            let name = SSH_SCHEMES.contains(&scheme).then_some(user);
            let user = match name.map(|name| name.split_once(':')) {
                Some(None) => user.to_owned(),
                Some(Some((name, _))) => format!("{name}:{HIDDEN}"),
                None => HIDDEN.to_owned(),
            };
            (format!("{user}@{host}"), path)
        }
        (None, _) => (host.to_owned(), path),
    };
    let path = match path.find(['?', '#']) {
        Some(end) => format!("{}{HIDDEN}", &path[..=end]),
        None => path.to_owned(),
    };
    // The path can have another address in it.
    format!("{scheme}://{host}{}", shown_url(&path))
}

struct Reference {
    commit: String,
    known: CommitRef,
}

pub(crate) struct Repository {
    git: Git,
    project: PathBuf,
}

impl Repository {
    pub fn new(environment: &Environment, runtime: Handle, project: &Path) -> Result<Self> {
        Ok(Self {
            git: Git::new(environment, runtime)?,
            project: project.to_owned(),
        })
    }

    fn call<'a>(&'a self, arguments: &[&str]) -> crate::git::Call<'a> {
        self.git.call(&self.project, arguments)
    }

    fn commit_of(&self, name: &str) -> Result<Option<String>> {
        let commit = format!("{name}^{{commit}}");
        let found = self.call(&["rev-parse", "--verify", "--quiet", &commit]);
        Ok(found.found()?)
    }

    fn head(&self) -> Result<Head> {
        let commit = self.commit_of(HEAD)?;
        let name = self.call(&["symbolic-ref", "--quiet", HEAD]).found()?;
        match (name, commit) {
            (Some(name), commit) => Ok(Head::Branch {
                name: name.strip_prefix(HEADS).unwrap_or(&name).to_owned(),
                commit,
            }),
            (None, Some(commit)) => Ok(Head::Detached(commit)),
            (None, None) => Err(RepositoryError::Detached),
        }
    }

    pub fn remotes(&self) -> Result<Vec<String>> {
        let text = self.call(&["remote"]).text()?;
        Ok(text.lines().map(str::to_owned).collect())
    }

    /// The branch of another repository that a branch follows, and the name of its local mark.
    fn followed(&self, branch: &str) -> Result<Option<(RemoteBranch, String)>> {
        let name = format!("{HEADS}{branch}");
        let output = self
            .call(&["for-each-ref", UPSTREAM_FORMAT, &name])
            .text()?;
        // The pattern also finds the branches below a folder with this name.
        let line = output
            .lines()
            .find_map(|line| line.strip_prefix(&name)?.strip_prefix('\0'));
        let mut fields = line.unwrap_or_default().split('\0');
        let mut field = || fields.next().unwrap_or_default();
        let (mark, remote, target) = (field(), field(), field());
        let Some(target) = target.strip_prefix(HEADS) else {
            return Ok(None);
        };
        // The branch can also follow a local branch, or an address without a name.
        if !self.remotes()?.iter().any(|known| known == remote) {
            return Ok(None);
        }
        let at = RemoteBranch {
            remote: remote.to_owned(),
            branch: target.to_owned(),
        };
        let mark = if mark.starts_with(REMOTES) {
            mark.to_owned()
        } else {
            format!("{REMOTES}{at}")
        };
        Ok(Some((at, mark)))
    }

    /// The current branch and what it follows.
    fn current(&self) -> Result<(String, Option<String>, RemoteBranch, String)> {
        let Head::Branch { name, commit } = self.head()? else {
            return Err(RepositoryError::Detached);
        };
        let Some((at, mark)) = self.followed(&name)? else {
            return Err(RepositoryError::NoUpstream(name));
        };
        Ok((name, commit, at, mark))
    }

    /// All branches and tags that are commits.
    fn references(&self) -> Result<Vec<Reference>> {
        let patterns = [HEADS, REMOTES, TAGS];
        let output = self.call(&["for-each-ref", REF_FORMAT]).args(patterns);
        let output = output.text()?;
        let read = |line: &str| {
            let fields: Vec<&str> = line.split('\0').collect();
            let [id, kind, inner, inner_kind, name, link] = fields[..] else {
                return None;
            };
            let commit = match (kind, inner_kind) {
                (COMMIT_TYPE, _) => id,
                (_, COMMIT_TYPE) => inner,
                _ => return None,
            };
            let kinds = [
                (HEADS, RefKind::Branch),
                (REMOTES, RefKind::Remote),
                (TAGS, RefKind::Tag),
            ];
            let (name, kind) = kinds
                .iter()
                .find_map(|(prefix, kind)| Some((name.strip_prefix(prefix)?, *kind)))?;
            // `origin/HEAD` is only another name for a branch.
            link.is_empty().then(|| Reference {
                commit: commit.to_owned(),
                known: CommitRef {
                    kind,
                    name: name.to_owned(),
                },
            })
        };
        Ok(output.lines().filter_map(read).collect())
    }

    fn upstream(&self, branch: &str, commit: &str) -> Result<Option<(Upstream, HashSet<String>)>> {
        let Some((at, mark)) = self.followed(branch)? else {
            return Ok(None);
        };
        let mut upstream = Upstream {
            at,
            commit: self.commit_of(&mark)?,
            ahead: 0,
            behind: 0,
        };
        let mut unpushed = HashSet::new();
        if let Some(other) = &upstream.commit {
            let range = format!("{commit}...{other}");
            let sides = self.call(&["rev-list", "--left-right", &range]).text()?;
            for line in sides.lines() {
                if let Some(own) = line.strip_prefix('<') {
                    unpushed.insert(own.to_owned());
                } else {
                    upstream.behind += 1;
                }
            }
            upstream.ahead = unpushed.len();
        }
        Ok(Some((upstream, unpushed)))
    }

    /// The newest commits of all branches and tags. `None` if there is no repository.
    pub fn history(&self, limit: usize) -> Result<Option<History>> {
        match self.call(&["rev-parse", "--git-dir"]).text() {
            Err(GitError::NoRepository) => return Ok(None),
            result => result?,
        };
        let head = self.head()?;
        let references = self.references()?;
        let (branch, commit) = match &head {
            Head::Branch { name, commit } => (Some(name), commit.as_ref()),
            Head::Detached(commit) => (None, Some(commit)),
        };
        let upstream = match branch.zip(commit) {
            Some((branch, commit)) => self.upstream(branch, commit)?,
            None => None,
        };
        let (upstream, unpushed) = upstream.unzip();
        let unpushed = unpushed.unwrap_or_default();
        // The list starts at the commits that were read above, also if a branch moves now.
        let mut marks: BTreeMap<&str, Vec<CommitRef>> = BTreeMap::new();
        if let Some(commit) = commit {
            marks.entry(commit).or_default().push(CommitRef {
                kind: RefKind::Head,
                name: HEAD.to_owned(),
            });
        }
        for reference in &references {
            let entry = marks.entry(&reference.commit).or_default();
            entry.push(reference.known.clone());
        }
        marks.values_mut().for_each(|refs| refs.sort());
        let mut history = History {
            head: head.clone(),
            upstream,
            commits: Vec::new(),
            more: false,
        };
        if marks.is_empty() || limit == 0 {
            history.more = !marks.is_empty();
            return Ok(Some(history));
        }
        let starts: String = marks.keys().map(|commit| format!("{commit}\n")).collect();
        let count = format!("--max-count={}", limit.saturating_add(1));
        let list = [
            "log",
            "--topo-order",
            "--no-show-signature",
            "--no-color",
            "--encoding=UTF-8",
            "-z",
            COMMIT_FORMAT,
            &count,
            "--stdin",
        ];
        let output = self.call(&list).input(starts.into_bytes()).bytes()?;
        let fields: Vec<_> = output
            .split(|byte| *byte == 0)
            .map(String::from_utf8_lossy)
            .collect();
        let (commits, _) = fields.as_chunks::<COMMIT_FIELDS>();
        for [hash, parents, author, at, title] in commits {
            let hash = hash.to_string();
            history.commits.push(Commit {
                parents: parents
                    .split(' ')
                    .filter(|hash| !hash.is_empty())
                    .map(str::to_owned)
                    .collect(),
                author: author.to_string(),
                at: at.parse().unwrap_or_default(),
                title: title.to_string(),
                refs: marks.remove(hash.as_str()).unwrap_or_default(),
                unpushed: unpushed.contains(&hash),
                hash,
            });
        }
        history.more = history.commits.len() > limit;
        history.commits.truncate(limit);
        Ok(Some(history))
    }

    /// The files of a commit, compared with its first parent.
    pub fn files(&self, hash: &str) -> Result<Vec<FileChange>> {
        // A name could be an option for Git.
        let is_hash =
            HASH_LENGTHS.contains(&hash.len()) && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !is_hash {
            return Err(RepositoryError::NoCommit(hash.to_owned()));
        }
        let show = [
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--root",
            "--diff-merges=first-parent",
        ];
        let list = self.call(&show).args(DIFF).args(LIST).args([hash]);
        Ok(parse_list(&list.bytes()?).files)
    }

    /// Bring the upstream branch into the current branch, only without a new commit.
    pub fn sync(&self, branch: &str, from: &RemoteBranch) -> Result<()> {
        let (current, _, at, mark) = self.current()?;
        if current != branch || at != *from {
            return Err(RepositoryError::Changed);
        }
        let map = format!("+{HEADS}{}:{mark}", from.branch);
        let pull = [
            "pull",
            "--ff-only",
            "--no-rebase",
            "--no-autostash",
            "--no-squash",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            "--refmap=",
            &from.remote,
            &map,
        ];
        let error = match self.call(&pull).within(SYNC_TIME).problem()? {
            None => return Ok(()),
            Some(error) => error,
        };
        if DIVERGED.iter().any(|text| error.contains(text)) {
            return Err(RepositoryError::Diverged {
                branch: current,
                upstream: at,
            });
        }
        if error.contains(OVERWRITTEN) {
            // Git writes each file on a line that starts with a tab.
            let files = error.lines().filter_map(|line| line.strip_prefix('\t'));
            return Err(RepositoryError::LocalChanges(
                files.map(str::to_owned).collect(),
            ));
        }
        Err(self.failed(&from.remote, error)?)
    }

    /// The addresses of a remote. A text of Git must not show their passwords.
    fn urls(&self, remote: &str, options: &[&str]) -> Result<Vec<String>> {
        let urls = self
            .call(&["remote", "get-url"])
            .args(options)
            .args([remote]);
        Ok(urls.text()?.lines().map(str::to_owned).collect())
    }

    /// The address for reads, for example to find the page of the project.
    pub fn url(&self, remote: &str) -> Result<Option<String>> {
        Ok(self.urls(remote, &[])?.into_iter().next())
    }

    fn failed(&self, remote: &str, mut error: String) -> Result<RepositoryError> {
        let mut urls = self.urls(remote, &["--all"])?;
        urls.extend(self.urls(remote, &["--push", "--all"])?);
        for url in urls {
            error = error.replace(&url, &shown_url(&url));
        }
        Ok(GitError::Failed(error).into())
    }

    /// The plan, and the address as Git uses it.
    fn planned(&self) -> Result<(PushPlan, String)> {
        let (branch, commit, to, mark) = self.current()?;
        let Some(commit) = commit else {
            return Err(RepositoryError::Unborn(branch));
        };
        if self.commit_of(&mark)?.is_none() {
            return Err(RepositoryError::Gone(to));
        }
        let mut urls = self.urls(&to.remote, &["--push", "--all"])?;
        let url = urls.pop().filter(|_| urls.is_empty());
        let url = url.ok_or_else(|| RepositoryError::ManyUrls(to.remote.clone()))?;
        let plan = PushPlan {
            branch,
            commit,
            url: shown_url(&url),
            to,
        };
        Ok((plan, url))
    }

    pub fn plan_push(&self) -> Result<PushPlan> {
        Ok(self.planned()?.0)
    }

    /// The commit of the branch in the repository that gets the push.
    fn remote_commit(&self, to: &RemoteBranch, url: &str) -> Result<Option<String>> {
        // The name is better: the arguments of a process are not a secret.
        let same = self.url(&to.remote)?.is_some_and(|read| read == url);
        let place = if same { &to.remote } else { url };
        let name = format!("{HEADS}{}", to.branch);
        let read = self.call(&["ls-remote", "--refs", place, &name]);
        let read = read.within(REMOTE_READ_TIME).text();
        let output = match read {
            Err(GitError::Failed(error)) => return Err(self.failed(&to.remote, error)?),
            read => read?,
        };
        let mut lines = output.lines().filter_map(|line| line.split_once('\t'));
        Ok(lines
            .find(|(_, found)| *found == name)
            .map(|(commit, _)| commit.to_owned()))
    }

    /// Do the push that the user saw. It never replaces commits of others and never makes a branch.
    pub fn push(&self, plan: &PushPlan) -> Result<()> {
        let (now, url) = self.planned()?;
        if now != *plan {
            return Err(RepositoryError::Changed);
        }
        if self.remote_commit(&plan.to, &url)?.is_none() {
            return Err(RepositoryError::Gone(plan.to.clone()));
        }
        let target = format!("{}:{HEADS}{}", plan.commit, plan.to.branch);
        let push = [
            "push",
            "--no-follow-tags",
            "--recurse-submodules=no",
            &plan.to.remote,
            &target,
        ];
        let error = match self.call(&push).within(PUSH_TIME).problem() {
            Ok(None) => return Ok(()),
            Ok(Some(error)) => error,
            Err(GitError::Time(_)) => {
                return match self.remote_commit(&plan.to, &url) {
                    Ok(Some(commit)) if commit == plan.commit => Ok(()),
                    Ok(_) => Err(RepositoryError::PushTime(plan.to.clone())),
                    Err(_) => Err(RepositoryError::PushUnknown(plan.to.clone())),
                };
            }
            Err(error) => return Err(error.into()),
        };
        if REJECTED.iter().any(|text| error.contains(text)) {
            return Err(RepositoryError::Behind(plan.to.clone()));
        }
        Err(self.failed(&plan.to.remote, error)?)
    }

    /// The remote whose page the user wants to see.
    pub fn main_remote(&self) -> Result<Option<String>> {
        if let Head::Branch { name, .. } = self.head()?
            && let Some((at, _)) = self.followed(&name)?
        {
            return Ok(Some(at.remote));
        }
        let mut remotes = self.remotes()?;
        if let Some(origin) = remotes.iter().position(|remote| remote == "origin") {
            return Ok(Some(remotes.swap_remove(origin)));
        }
        Ok(remotes.pop().filter(|_| remotes.is_empty()))
    }
}

impl Shared {
    /// The user can install Git while the office runs.
    pub fn repository(&self) -> Result<Repository> {
        let runtime = self.common.runtime.clone();
        Repository::new(&self.environment, runtime, &self.project)
    }

    pub fn sync_project(&self, branch: &str, from: &RemoteBranch) -> Result<()> {
        // An approval writes the same files.
        let _turn = lock(&self.work_turn);
        self.repository()?.sync(branch, from)
    }

    pub fn push_project(&self, plan: &PushPlan) -> Result<()> {
        // Agents can go on during a long push, but a second push must wait.
        let _turn = lock(&self.push_turn);
        self.repository()?.push(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_does_not_show_its_password() {
        let shown = |url| shown_url(url);
        let same = [
            "git@github.com:someone/office.git",
            "ssh://git@github.com/someone/office.git",
            "https://github.com/someone/office.git",
            "https://example.com:8443/someone/office.git",
            "https://example.com/@someone/office.git",
            "/srv/office.git",
            "C:\\office.git",
        ];
        for url in same {
            assert_eq!(shown(url), url);
        }
        for (url, expected) in [
            (
                "https://me:secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "https://secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "ftp://secret@example.com/o.git",
                "ftp://***@example.com/o.git",
            ),
            (
                "ssh://git:secret@example.com/o.git",
                "ssh://git:***@example.com/o.git",
            ),
            // Characters that end a host, also after a part that looks like a port.
            (
                "https://me:top#secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "https://me:top?secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "https://me:top/secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "https://me:12#secret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            (
                "https://me:se@cret@example.com/o.git",
                "https://***@example.com/o.git",
            ),
            ("https://me:se@cret/secret@example.com/o.git", "https://***"),
            // The program of another address, and an address in a path.
            (
                "codecommit::https://me:secret@example.com/o.git",
                "codecommit::https://***@example.com/o.git",
            ),
            (
                "https://example.com/https://me:secret@example.org/o.git",
                "https://example.com/https://***@example.org/o.git",
            ),
            (
                "https://example.com/o.git?token=secret",
                "https://example.com/o.git?***",
            ),
            (
                "https://example.com?token=secret",
                "https://example.com?***",
            ),
            (
                "https://example.com/o.git#secret",
                "https://example.com/o.git#***",
            ),
            (
                "https://me:secret@example.com/o.git?token=secret",
                "https://***@example.com/o.git?***",
            ),
        ] {
            assert_eq!(shown(url), expected, "{url}");
        }
    }
}
