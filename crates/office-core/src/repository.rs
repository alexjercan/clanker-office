//! The history of the project in Git, and its page on GitHub.

use std::fmt;

/// A branch in another repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranch {
    pub remote: String,
    pub branch: String,
}

impl fmt::Display for RemoteBranch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.remote, self.branch)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// Without a commit, the branch is new and empty.
    Branch {
        name: String,
        commit: Option<String>,
    },
    /// A single commit without a branch.
    Detached(String),
}

/// The branch that the current branch follows, as this computer knows it since the last contact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub at: RemoteBranch,
    /// `None`: this computer does not know the branch, or it does not exist any more.
    pub commit: Option<String>,
    /// Commits that only the current branch has.
    pub ahead: usize,
    /// Commits that only the upstream branch has.
    pub behind: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Head,
    Branch,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CommitRef {
    pub kind: RefKind,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// The complete hash.
    pub hash: String,
    /// The hashes of the commits before it. They can be missing in the list.
    pub parents: Vec<String>,
    pub title: String,
    pub author: String,
    /// Unix time in seconds.
    pub at: i64,
    pub refs: Vec<CommitRef>,
    /// The upstream branch does not have it. Always false without a known upstream branch.
    pub unpushed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    pub head: Head,
    /// `None` without a branch or without its upstream branch.
    pub upstream: Option<Upstream>,
    /// A commit comes before its parents.
    pub commits: Vec<Commit>,
    /// There are older commits.
    pub more: bool,
}

/// What a push would do. The user confirms it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushPlan {
    pub branch: String,
    /// The complete hash.
    pub commit: String,
    pub to: RemoteBranch,
    /// The address without a password.
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Running,
    Passed,
    Failed,
    /// Skipped or cancelled.
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub branch: String,
    pub draft: bool,
    /// `None` without checks.
    pub checks: Option<CheckState>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRun {
    pub name: String,
    pub branch: String,
    /// The complete hash.
    pub commit: String,
    pub state: CheckState,
    /// Unix time in seconds.
    pub started_at: Option<i64>,
    /// `None` while it runs.
    pub ended_at: Option<i64>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    /// Unix time in seconds.
    pub at: Option<i64>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubOverview {
    /// "owner/name".
    pub repository: String,
    pub pulls: Vec<PullRequest>,
    pub runs: Vec<CheckRun>,
    pub releases: Vec<Release>,
    /// Unix time in seconds of the last good answer.
    pub at: i64,
    /// The last refresh failed, so the lists are old.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitHubProblem {
    NoProgram,
    NoLogin,
    NoRepository,
    NoRemote,
}

impl GitHubProblem {
    pub const fn text(self) -> &'static str {
        match self {
            Self::NoProgram => "gh is not installed",
            Self::NoLogin => "gh is not logged in",
            Self::NoRepository => "The project is not a Git repository",
            Self::NoRemote => "The project has no GitHub remote",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHub {
    Disconnected(GitHubProblem),
    Connected(GitHubOverview),
}
