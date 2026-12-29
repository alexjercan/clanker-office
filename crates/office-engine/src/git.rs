//! Runs `git`. All calls wait for the program, so they must run on a thread that may wait.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::{ErrorOutput, Process};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;

const PROGRAM: &str = "git";
/// The first version with a merge that touches no folder.
const OLDEST: (u32, u32) = (2, 38);

/// A call that only reads.
const READ_TIME: Duration = Duration::from_secs(60);
/// A call that writes many files, or that asks for the key of a signature.
const CHANGE_TIME: Duration = Duration::from_secs(300);
const OUTPUT_MIB: usize = 16;
const OUTPUT_LIMIT: usize = OUTPUT_MIB * 1024 * 1024;
/// The exit code of `git` for a problem that is not the normal "no".
const FATAL: i32 = 128;
const NO_REPOSITORY: &str = "not a git repository";

/// For each call. Office gives exact paths, and a call must leave no process behind.
const OPTIONS: [&str; 12] = [
    "--no-pager",
    "--literal-pathspecs",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.longpaths=true",
    "-c",
    "core.quotePath=false",
];
const VARIABLES: [(&str, &str); 6] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_EDITOR", "true"),
    ("GIT_PAGER", "cat"),
    ("GIT_MERGE_AUTOEDIT", "no"),
    ("LC_ALL", "C"),
];
/// They would send the calls to another repository.
const OTHER_REPOSITORY: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];
/// Lines for a person at a terminal.
const HINT: &str = "hint:";
const PREFIXES: [&str; 2] = ["fatal: ", "error: "];

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub(crate) enum GitError {
    #[error("Git is not installed.")]
    Missing,
    #[error("Git {0} is too old. Install version {major}.{minor} or a newer one.", major = OLDEST.0, minor = OLDEST.1)]
    Old(String),
    #[error("Could not start Git: {0}")]
    Start(String),
    #[error("Git did not end after {} seconds.", .0.as_secs())]
    Time(Duration),
    #[error("The Git command was cancelled.")]
    Cancelled,
    #[error("The output of Git is larger than {OUTPUT_MIB} MiB.")]
    Size,
    #[error("The project is not a Git repository.")]
    NoRepository,
    /// The text of Git.
    #[error("Git: {0}")]
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct Git {
    program: PathBuf,
    environment: Environment,
    runtime: Handle,
}

/// One call of `git`.
pub(crate) struct Call<'a> {
    git: &'a Git,
    folder: &'a Path,
    arguments: Vec<OsString>,
    environment: Vec<(&'static str, OsString)>,
    input: Vec<u8>,
    time: Duration,
}

pub(crate) struct Output {
    /// `None`: a signal ended it.
    pub code: Option<i32>,
    pub text: Vec<u8>,
    pub errors: Vec<u8>,
}

/// The part of the messages that tells the problem.
fn problem(output: &Output) -> String {
    let all = [output.errors.as_slice(), &output.text].map(String::from_utf8_lossy);
    let lines = all
        .iter()
        .flat_map(|text| text.lines())
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with(HINT));
    let lines: Vec<&str> = lines
        .map(|line| {
            let prefix = PREFIXES.iter().find_map(|prefix| line.strip_prefix(prefix));
            prefix.unwrap_or(line)
        })
        .collect();
    if lines.is_empty() {
        return match output.code {
            Some(code) => format!("it ended with code {code}."),
            None => "a signal ended it.".to_owned(),
        };
    }
    lines.join("\n")
}

async fn read_all(stream: Option<impl AsyncRead + Unpin>) -> Result<Vec<u8>, GitError> {
    let mut data = Vec::new();
    if let Some(stream) = stream {
        let limit = OUTPUT_LIMIT as u64 + 1;
        let read = stream.take(limit).read_to_end(&mut data).await;
        read.map_err(|error| GitError::Start(error.to_string()))?;
    }
    if data.len() > OUTPUT_LIMIT {
        return Err(GitError::Size);
    }
    Ok(data)
}

/// Run a program to its end and take its output.
pub(crate) async fn collect(
    launch: &Launch,
    folder: &Path,
    input: Vec<u8>,
) -> Result<Output, GitError> {
    let mut process = Process::start(launch, folder, ErrorOutput::Capture)
        .map_err(|error| GitError::Start(error.to_string()))?;
    let writer = process.take_input();
    let write = async move {
        if let Some(mut writer) = writer {
            // The program can end before it reads all. Its exit code tells the problem then.
            let _ = writer.write_all(&input).await;
        }
    };
    let texts = async {
        tokio::try_join!(
            read_all(process.take_output()),
            read_all(process.take_errors())
        )
    };
    let ((), texts) = tokio::join!(write, texts);
    let (text, errors) = texts?;
    Ok(Output {
        code: process.finish().await,
        text,
        errors,
    })
}

/// The numbers in `git version 2.45.1.windows.1`.
fn version(text: &str) -> Option<(u32, u32)> {
    let mut numbers = text.split_whitespace().nth(2)?.split('.');
    let mut number = || numbers.next()?.parse().ok();
    Some((number()?, number()?))
}

impl Git {
    pub fn new(environment: &Environment, runtime: Handle) -> Result<Self, GitError> {
        let program = environment.find_program(PROGRAM).ok_or(GitError::Missing)?;
        let mut environment = environment.clone();
        for name in OTHER_REPOSITORY {
            environment.remove(name);
        }
        for (name, value) in VARIABLES {
            environment.set(name, value);
        }
        Ok(Self {
            program,
            environment,
            runtime,
        })
    }

    /// An approval needs functions that an old version does not have.
    pub fn check_version(&self, folder: &Path) -> Result<(), GitError> {
        let text = self.call(folder, ["--version"]).text()?;
        match version(&text) {
            Some(version) if version >= OLDEST => Ok(()),
            _ => {
                let number = text.split_whitespace().nth(2).unwrap_or(&text);
                Err(GitError::Old(number.to_owned()))
            }
        }
    }

    pub fn call<'a, S: AsRef<OsStr>>(
        &'a self,
        folder: &'a Path,
        arguments: impl IntoIterator<Item = S>,
    ) -> Call<'a> {
        let call = Call {
            git: self,
            folder,
            arguments: OPTIONS.iter().map(OsString::from).collect(),
            environment: Vec::new(),
            input: Vec::new(),
            time: READ_TIME,
        };
        call.args(arguments)
    }
}

impl Call<'_> {
    pub fn args<S: AsRef<OsStr>>(mut self, arguments: impl IntoIterator<Item = S>) -> Self {
        let arguments = arguments.into_iter();
        self.arguments
            .extend(arguments.map(|argument| argument.as_ref().to_owned()));
        self
    }

    pub fn env(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.environment.push((name, value.into()));
        self
    }

    pub fn input(mut self, input: Vec<u8>) -> Self {
        self.input = input;
        self
    }

    /// The call can take longer than a read.
    pub fn slow(mut self) -> Self {
        self.time = CHANGE_TIME;
        self
    }

    pub fn within(mut self, time: Duration) -> Self {
        self.time = time;
        self
    }

    fn run(self, is_cancelled: Option<&dyn Fn() -> bool>) -> Result<Output, GitError> {
        let mut environment = self.git.environment.clone();
        for (name, value) in self.environment {
            environment.set(name, value);
        }
        let launch = Launch {
            program: self.git.program.clone(),
            arguments: self.arguments,
            environment,
        };
        let output = collect(&launch, self.folder, self.input);
        self.git.runtime.block_on(async {
            let cancelled = async {
                let Some(is_cancelled) = is_cancelled else {
                    return std::future::pending().await;
                };
                while !is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(GitError::Cancelled)
            };
            tokio::select! {
                biased;
                result = cancelled => result,
                result = tokio::time::timeout(self.time, output) =>
                    result.unwrap_or(Err(GitError::Time(self.time))),
            }
        })
    }

    /// The output. An exit code that is not zero is an error.
    pub fn bytes(self) -> Result<Vec<u8>, GitError> {
        match self.answer()? {
            Ok(text) => Ok(text),
            Err(problem) => Err(GitError::Failed(problem)),
        }
    }

    pub fn bytes_until(self, is_cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, GitError> {
        match self.split(Some(is_cancelled))? {
            Ok(text) => Ok(text),
            Err(output) => Err(GitError::Failed(problem(&output))),
        }
    }

    /// `Err(problem)` inside: Git ended with the code for "no", for example because of a conflict.
    fn split(
        self,
        is_cancelled: Option<&dyn Fn() -> bool>,
    ) -> Result<Result<Vec<u8>, Output>, GitError> {
        let output = self.run(is_cancelled)?;
        match output.code {
            Some(0) => Ok(Ok(output.text)),
            Some(code) if code < FATAL => Ok(Err(output)),
            _ => {
                let problem = problem(&output);
                if problem.contains(NO_REPOSITORY) {
                    return Err(GitError::NoRepository);
                }
                Err(GitError::Failed(problem))
            }
        }
    }

    pub fn answer(self) -> Result<Result<Vec<u8>, String>, GitError> {
        Ok(self.split(None)?.map_err(|output| problem(&output)))
    }

    /// The output for a normal end, and also for the code "no".
    pub fn either(self) -> Result<(bool, Vec<u8>), GitError> {
        Ok(match self.split(None)? {
            Ok(text) => (true, text),
            Err(output) => (false, output.text),
        })
    }

    /// The complete text of Git after each exit code that is not zero.
    pub fn problem(self) -> Result<Option<String>, GitError> {
        let output = self.run(None)?;
        Ok((output.code != Some(0)).then(|| problem(&output)))
    }

    pub fn done(self) -> Result<(), GitError> {
        self.bytes().map(|_| ())
    }

    /// The output without the end of its line.
    pub fn text(self) -> Result<String, GitError> {
        self.bytes().map(|text| one_line(&text))
    }

    /// The output, or `None` if Git says no.
    pub fn found(self) -> Result<Option<String>, GitError> {
        Ok(self.answer()?.ok().map(|text| one_line(&text)))
    }
}

fn one_line(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .trim_end_matches(['\r', '\n'])
        .to_owned()
}

/// A path in the output of Git.
pub(crate) fn path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// A path as an input for Git.
pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_encoded_bytes().to_vec()
}

/// The parts of an output with `-z`.
pub(crate) fn parts(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
}

pub(crate) fn paths(output: &[u8]) -> Vec<PathBuf> {
    parts(output).map(path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_has_two_numbers() {
        assert_eq!(version("git version 2.38.0"), Some((2, 38)));
        assert_eq!(version("git version 2.45.1.windows.1"), Some((2, 45)));
        assert_eq!(version("git version 2.39.5 (Apple Git-154)"), Some((2, 39)));
        assert_eq!(version("git"), None);
        let old = GitError::Old("2.30.1".into()).to_string();
        assert_eq!(
            old,
            "Git 2.30.1 is too old. Install version 2.38 or a newer one."
        );
    }

    #[test]
    fn a_problem_has_no_hints() {
        let output = |errors: &str, code| Output {
            code,
            text: Vec::new(),
            errors: errors.into(),
        };
        let text = "error: one\nhint: do this\n\nfatal: two\n";
        assert_eq!(problem(&output(text, Some(1))), "one\ntwo");
        assert_eq!(problem(&output("", Some(3))), "it ended with code 3.");
        assert_eq!(problem(&output("", None)), "a signal ended it.");
    }

    #[test]
    fn an_output_with_zeros_has_paths() {
        let paths = paths("a b\0\u{e9}\0".as_bytes());
        assert_eq!(paths, [PathBuf::from("a b"), PathBuf::from("\u{e9}")]);
        assert_eq!(path_bytes(&paths[1]), "\u{e9}".as_bytes());
    }
}
