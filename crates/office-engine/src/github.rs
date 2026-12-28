//! The page of the project on GitHub, from the program `gh` with the login of the user. It only reads.
//! No tool of an agent may use this part.

use std::path::Path;
use std::time::Duration;

use office_core::repository::{
    CheckRun, CheckState, GitHub, GitHubOverview, GitHubProblem, PullRequest, Release,
};
use office_core::time;
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::floor::{Shared, lock};
use crate::git::{GitError, Output, collect};
use crate::repository::RepositoryError;

const PROGRAM: &str = "gh";
const HOST: &str = "github.com";
/// SSH through the port of HTTPS has its own name.
const SSH_HOST: &str = "ssh.github.com";
const TIME: Duration = Duration::from_secs(20);
/// The exit code of `gh` without a login.
const NO_LOGIN: i32 = 4;
/// GitHub does not accept the login any more.
const OLD_LOGIN: &str = "HTTP 401";
const VARIABLES: [(&str, &str); 5] = [
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_SPINNER_DISABLED", "1"),
    ("NO_COLOR", "1"),
    ("GH_PAGER", "cat"),
];
const PULLS: [&str; 7] = [
    "pr",
    "list",
    "--state=open",
    "--limit=30",
    "--json",
    "number,title,author,headRefName,isDraft,statusCheckRollup,url",
    "--repo",
];
const RUNS: [&str; 6] = [
    "run",
    "list",
    "--limit=20",
    "--json",
    "workflowName,name,headBranch,headSha,status,conclusion,startedAt,updatedAt,url",
    "--repo",
];
const RELEASES: [&str; 7] = [
    "release",
    "list",
    "--exclude-drafts",
    "--limit=20",
    "--json",
    "tagName,name,publishedAt",
    "--repo",
];

/// A repository on a server of GitHub.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    host: String,
    /// "owner/name".
    name: String,
}

impl Place {
    /// Read the address of a remote. A folder is not on a server.
    fn read(url: &str) -> Option<Self> {
        let (host, path) = match Url::parse(url) {
            Ok(url) if ["https", "http", "ssh", "git"].contains(&url.scheme()) => {
                (url.host_str()?.to_owned(), url.path().to_owned())
            }
            _ if url.contains("://") => return None,
            // The short form of SSH: "git@host:owner/name".
            _ => {
                let (host, path) = url.split_once(':')?;
                let host = host.rsplit('@').next()?;
                // One letter is a drive of Windows.
                if host.len() < 2 || host.contains(['/', '\\']) {
                    return None;
                }
                (host.to_owned(), path.to_owned())
            }
        };
        let path = path.trim_matches('/');
        let name = path.strip_suffix(".git").unwrap_or(path);
        let (owner, repository) = name.split_once('/')?;
        if owner.is_empty() || repository.is_empty() || repository.contains('/') {
            return None;
        }
        let host = host.to_ascii_lowercase();
        Some(Self {
            host: if host == SSH_HOST { HOST.into() } else { host },
            name: name.to_owned(),
        })
    }

    fn argument(&self) -> String {
        format!("{}/{}", self.host, self.name)
    }

    fn release_url(&self, tag: &str) -> Option<String> {
        let mut url = Url::parse(&format!("https://{}", self.argument())).ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(["releases", "tag"])
            .extend(tag.split('/'));
        Some(url.into())
    }
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

/// An entry of the checks of a pull request: a check has a status, an older service has a state.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Check {
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u64,
    title: String,
    author: Author,
    head_ref_name: String,
    is_draft: bool,
    status_check_rollup: Option<Vec<Check>>,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    workflow_name: String,
    name: String,
    head_branch: String,
    head_sha: String,
    status: String,
    conclusion: String,
    started_at: Option<String>,
    updated_at: Option<String>,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Published {
    tag_name: String,
    name: String,
    published_at: Option<String>,
}

/// The lists use small letters for a run, and capital letters for a pull request.
fn state(status: &str, conclusion: &str) -> CheckState {
    if !status.eq_ignore_ascii_case("completed") {
        return CheckState::Running;
    }
    match conclusion.to_ascii_lowercase().as_str() {
        "success" => CheckState::Passed,
        "neutral" | "skipped" | "cancelled" | "stale" => CheckState::Neutral,
        _ => CheckState::Failed,
    }
}

impl Check {
    fn state(&self) -> CheckState {
        match self.state.as_deref() {
            Some("SUCCESS") => CheckState::Passed,
            Some("PENDING" | "EXPECTED") => CheckState::Running,
            Some(_) => CheckState::Failed,
            None => state(
                self.status.as_deref().unwrap_or_default(),
                self.conclusion.as_deref().unwrap_or_default(),
            ),
        }
    }
}

/// One failed check is enough. `None` without checks.
fn all_checks(checks: &[Check]) -> Option<CheckState> {
    let states: Vec<_> = checks.iter().map(Check::state).collect();
    let order = [
        CheckState::Failed,
        CheckState::Running,
        CheckState::Passed,
        CheckState::Neutral,
    ];
    order.into_iter().find(|state| states.contains(state))
}

/// The browser opens it, so another kind of address is not usable.
fn web(url: String) -> String {
    if url.starts_with("https://") || url.starts_with("http://") {
        url
    } else {
        String::new()
    }
}

fn overview(
    place: &Place,
    pulls: Vec<Pull>,
    runs: Vec<Run>,
    releases: Vec<Published>,
) -> GitHubOverview {
    let pulls = pulls.into_iter().map(|pull| PullRequest {
        number: pull.number,
        title: pull.title,
        author: pull.author.login,
        branch: pull.head_ref_name,
        draft: pull.is_draft,
        checks: all_checks(&pull.status_check_rollup.unwrap_or_default()),
        url: web(pull.url),
    });
    let at = |text: Option<String>| time::parse(&text?);
    let runs = runs.into_iter().map(|run| {
        let state = state(&run.status, &run.conclusion);
        let is_named = !run.workflow_name.is_empty();
        CheckRun {
            name: if is_named {
                run.workflow_name
            } else {
                run.name
            },
            branch: run.head_branch,
            commit: run.head_sha,
            state,
            started_at: at(run.started_at),
            ended_at: at(run.updated_at).filter(|_| state != CheckState::Running),
            url: web(run.url),
        }
    });
    let releases = releases.into_iter().map(|release| Release {
        url: place.release_url(&release.tag_name).unwrap_or_default(),
        at: at(release.published_at),
        name: release.name,
        tag: release.tag_name,
    });
    GitHubOverview {
        repository: place.name.clone(),
        pulls: pulls.collect(),
        runs: runs.collect(),
        releases: releases.collect(),
        at: time::now(),
        error: None,
    }
}

enum Problem {
    Known(GitHubProblem),
    Failed(String),
}

fn failed(error: impl std::fmt::Display) -> Problem {
    Problem::Failed(format!("GitHub: {error}"))
}

struct Client<'a> {
    launch: Launch,
    folder: &'a Path,
}

impl<'a> Client<'a> {
    fn new(environment: &Environment, folder: &'a Path) -> Result<Self, Problem> {
        let program = environment
            .find_program(PROGRAM)
            .ok_or(Problem::Known(GitHubProblem::NoProgram))?;
        let mut environment = environment.clone();
        for (name, value) in VARIABLES {
            environment.set(name, value);
        }
        let launch = Launch {
            program,
            arguments: Vec::new(),
            environment,
        };
        Ok(Self { launch, folder })
    }

    async fn run(&self, arguments: &[&str], last: &str) -> Result<Output, Problem> {
        let mut launch = self.launch.clone();
        launch.arguments = arguments.iter().chain([&last]).map(Into::into).collect();
        let output = tokio::time::timeout(TIME, collect(&launch, self.folder, Vec::new())).await;
        match output {
            Err(_) => Err(failed(format!(
                "no answer after {} seconds.",
                TIME.as_secs()
            ))),
            Ok(Err(GitError::Start(error))) => Err(failed(error)),
            Ok(Err(_)) => Err(failed("the answer is too large.")),
            Ok(Ok(output)) => Ok(output),
        }
    }

    async fn list<T: DeserializeOwned>(
        &self,
        arguments: &[&str],
        place: &str,
    ) -> Result<Vec<T>, Problem> {
        let output = self.run(arguments, place).await?;
        if output.code == Some(0) {
            return serde_json::from_slice(&output.text).map_err(failed);
        }
        let error = String::from_utf8_lossy(&output.errors);
        if output.code == Some(NO_LOGIN) || error.contains(OLD_LOGIN) {
            return Err(Problem::Known(GitHubProblem::NoLogin));
        }
        Err(failed(error.trim()))
    }

    /// Another server is one of GitHub only if the user has a login there.
    async fn check_host(&self, place: &Place) -> Result<(), Problem> {
        if place.host == HOST {
            return Ok(());
        }
        let login = self
            .run(&["auth", "token", "--hostname"], &place.host)
            .await?;
        if login.code == Some(0) {
            Ok(())
        } else {
            Err(Problem::Known(GitHubProblem::NoRemote))
        }
    }

    async fn read(&self, place: &Place) -> Result<GitHubOverview, Problem> {
        self.check_host(place).await?;
        let argument = place.argument();
        let (pulls, runs, releases) = tokio::try_join!(
            self.list(&PULLS, &argument),
            self.list(&RUNS, &argument),
            self.list(&RELEASES, &argument),
        )?;
        Ok(overview(place, pulls, runs, releases))
    }
}

impl Shared {
    fn github_place(&self) -> Result<Place, Problem> {
        let known = |error| match error {
            RepositoryError::Git(GitError::NoRepository) => {
                Problem::Known(GitHubProblem::NoRepository)
            }
            error => Problem::Failed(error.to_string()),
        };
        let repository = self.repository().map_err(known)?;
        let remote = repository.main_remote().map_err(known)?;
        let url = match remote {
            Some(remote) => repository.url(&remote).map_err(known)?,
            None => None,
        };
        let place = url.as_deref().and_then(Place::read);
        place.ok_or(Problem::Known(GitHubProblem::NoRemote))
    }

    /// Ask GitHub. After an error of the network, the result has the last good answer.
    pub fn read_github(&self) -> Result<GitHub, String> {
        let result = self.github_place().and_then(|place| {
            let client = Client::new(&self.environment, &self.project)?;
            let read = self.common.runtime.block_on(client.read(&place));
            let mut last = lock(&self.github);
            match read {
                Ok(new) => {
                    *last = Some((place.argument(), new.clone()));
                    Ok(new)
                }
                Err(Problem::Failed(error)) => match &*last {
                    Some((known, old)) if *known == place.argument() => Ok(GitHubOverview {
                        error: Some(error),
                        ..old.clone()
                    }),
                    _ => Err(Problem::Failed(error)),
                },
                Err(problem) => Err(problem),
            }
        });
        match result {
            Ok(overview) => Ok(GitHub::Connected(overview)),
            Err(Problem::Known(problem)) => Ok(GitHub::Disconnected(problem)),
            Err(Problem::Failed(error)) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_has_a_place_on_a_server() {
        let place = |url| Place::read(url).map(|place| place.argument());
        for url in [
            "git@github.com:someone/office.git",
            "ssh://git@github.com/someone/office.git",
            "ssh://git@ssh.github.com:443/someone/office.git",
            "https://github.com/someone/office",
            "https://me:secret@GitHub.com/someone/office.git/",
        ] {
            assert_eq!(
                place(url).as_deref(),
                Some("github.com/someone/office"),
                "{url}"
            );
        }
        let other = place("git@git.example.com:team/app.git");
        assert_eq!(other.as_deref(), Some("git.example.com/team/app"));
        for url in [
            "/srv/office.git",
            "../office",
            "C:\\a\\b.git",
            "C:/a/b",
            "file:///a/b",
            "",
            "git@host:office",
        ] {
            assert_eq!(place(url), None, "{url}");
        }
        let place = Place::read("git@github.com:someone/office.git").unwrap();
        let url = place.release_url("app/v1 #2").unwrap();
        assert_eq!(
            url,
            "https://github.com/someone/office/releases/tag/app/v1%20%232"
        );
    }

    #[test]
    fn the_checks_of_a_pull_request_have_one_state() {
        let checks = |text: &str| {
            let checks: Vec<Check> = serde_json::from_str(text).unwrap();
            all_checks(&checks)
        };
        let passed = r#"{"status":"COMPLETED","conclusion":"SUCCESS"}"#;
        let skipped = r#"{"status":"COMPLETED","conclusion":"SKIPPED"}"#;
        let running = r#"{"status":"IN_PROGRESS","conclusion":""}"#;
        let failed = r#"{"status":"COMPLETED","conclusion":"TIMED_OUT"}"#;
        assert_eq!(checks("[]"), None);
        assert_eq!(checks(&format!("[{skipped}]")), Some(CheckState::Neutral));
        assert_eq!(
            checks(&format!("[{skipped},{passed}]")),
            Some(CheckState::Passed)
        );
        assert_eq!(
            checks(&format!("[{passed},{running}]")),
            Some(CheckState::Running)
        );
        assert_eq!(
            checks(&format!("[{running},{failed}]")),
            Some(CheckState::Failed)
        );
        assert_eq!(
            checks(r#"[{"state":"PENDING"}]"#),
            Some(CheckState::Running)
        );
        assert_eq!(checks(r#"[{"state":"ERROR"}]"#), Some(CheckState::Failed));
    }
}
