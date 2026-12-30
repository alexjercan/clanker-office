//! The commands that start each harness.

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};

use office_core::harness::{AgentConfig, Harness, PI_MODEL_SEPARATOR, Thinking};
use office_core::resources::Resources;
use office_core::session::{SessionId, SessionIdError};
use serde_json::json;
use thiserror::Error;

use crate::environment::{Environment, is_executable};
use crate::protocol::{MCP_AUTHORIZATION, MCP_NAME, McpAccess, OpenSession};

pub const CODEX_ENTRY_VARIABLE: &str = "CLANKER_CODEX_ENTRY";
pub const PI_ENTRY_VARIABLE: &str = "CLANKER_PI_ENTRY";
const PI_URL_VARIABLE: &str = "CLANKER_MCP_URL";
const PI_AUTHORIZATION_VARIABLE: &str = "CLANKER_MCP_AUTHORIZATION";
const CODEX_LOG_VARIABLE: &str = "RUST_LOG";
/// Hide internal tool errors of Codex. Its tool calls still come with the protocol.
const CODEX_LOG_FILTER: &str =
    "error,codex_app_server::legacy_cli=warn,codex_core::tools::router=off";
const CLAUDE_VARIABLES: [&str; 2] = [
    "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS",
    "CLAUDE_CODE_DISABLE_AGENT_VIEW",
];
/// Clanker has its own tools for these jobs.
const CLAUDE_DISALLOWED_TOOLS: &str =
    "AskUserQuestion,Agent,TeamCreate,SendMessage,Workflow,Skill,Monitor";
const NODE: &str = "node";
const PI_EXTENSION: &str = "assets/agent/agent-mcp.ts";
#[cfg(not(windows))]
const AGY_POLICY: &str = "assets/agent/agy-policy/linux";
#[cfg(windows)]
const AGY_POLICY: &str = "assets/agent/agy-policy/windows";
#[cfg(not(windows))]
const AGY_POLICY_FILES: [&str; 1] = [".agents/hooks.json"];
#[cfg(windows)]
const AGY_POLICY_FILES: [&str; 5] = [
    ".agents/hooks.json",
    ".agents/deny-delegation.json",
    ".agents/deny-jobs.json",
    ".agents/deny-questions.json",
    ".agents/deny-todos.json",
];

/// Why a harness cannot start on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum Unavailable {
    #[error("Install Claude Code and put claude on PATH.")]
    Claude,
    #[error("Install Antigravity CLI and put agy on PATH.")]
    Agy,
    #[error("The Clanker AGY hook is missing or unreadable.")]
    AgyPolicy,
    #[error("Install GitHub Copilot CLI and put copilot on PATH.")]
    Copilot,
    #[error("Install Codex and put codex on PATH.")]
    Codex,
    #[error("{CODEX_ENTRY_VARIABLE} must point to an executable Codex CLI.")]
    CodexEntry,
    #[cfg_attr(not(windows), error("Install Pi and put pi on PATH."))]
    #[cfg_attr(
        windows,
        error("Install Pi and set {PI_ENTRY_VARIABLE} to its CLI script.")
    )]
    Pi,
    #[error("{PI_ENTRY_VARIABLE} must point to the Pi CLI script.")]
    PiEntry,
    #[error("Put Node.js on PATH to use {PI_ENTRY_VARIABLE}.")]
    PiNode,
    #[error("The Clanker Pi MCP extension is missing or unreadable.")]
    PiExtension,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LaunchError {
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error(transparent)]
    Session(#[from] SessionIdError),
    #[error("Could not prepare CLI launch and MCP registration")]
    NoMcp,
}

/// A command. Never write its arguments or its environment to a log: they have the credential.
#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    pub environment: Environment,
}

impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// The program of a harness, and the arguments that must come first.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Program {
    path: PathBuf,
    script: Option<PathBuf>,
}

fn is_readable(path: &Path) -> bool {
    path.is_file() && File::open(path).is_ok()
}

fn program(harness: Harness, environment: &Environment) -> Result<Program, Unavailable> {
    let on_path = |missing| {
        let path = environment.find_program(harness.id()).ok_or(missing)?;
        Ok(Program { path, script: None })
    };
    match harness {
        Harness::Claude => on_path(Unavailable::Claude),
        Harness::Agy => on_path(Unavailable::Agy),
        Harness::Copilot => on_path(Unavailable::Copilot),
        Harness::Codex => match environment.get(CODEX_ENTRY_VARIABLE).map(PathBuf::from) {
            Some(path) if path.is_absolute() && is_executable(&path) => {
                Ok(Program { path, script: None })
            }
            Some(_) => Err(Unavailable::CodexEntry),
            None => on_path(Unavailable::Codex),
        },
        Harness::Pi => match environment.get(PI_ENTRY_VARIABLE).map(PathBuf::from) {
            Some(script) if script.is_absolute() && is_readable(&script) => {
                let path = environment.find_program(NODE).ok_or(Unavailable::PiNode)?;
                Ok(Program {
                    path,
                    script: Some(script),
                })
            }
            Some(_) => Err(Unavailable::PiEntry),
            None => on_path(Unavailable::Pi),
        },
    }
}

/// Is the harness installed, with the files that Clanker needs for it?
pub fn check(
    harness: Harness,
    resources: &Resources,
    environment: &Environment,
) -> Result<(), Unavailable> {
    program(harness, environment)?;
    match harness {
        Harness::Agy => agy_policy(resources).map(drop),
        Harness::Pi => pi_extension(resources).map(drop),
        Harness::Claude | Harness::Codex | Harness::Copilot => Ok(()),
    }
}

fn agy_policy(resources: &Resources) -> Result<PathBuf, Unavailable> {
    let folder = resources.path(AGY_POLICY);
    let complete = AGY_POLICY_FILES
        .iter()
        .all(|file| is_readable(&folder.join(file)));
    complete.then_some(folder).ok_or(Unavailable::AgyPolicy)
}

fn pi_extension(resources: &Resources) -> Result<PathBuf, Unavailable> {
    let file = resources.path(PI_EXTENSION);
    is_readable(&file)
        .then_some(file)
        .ok_or(Unavailable::PiExtension)
}

fn valid(harness: Harness, id: Option<&SessionId>) -> Result<&SessionId, SessionIdError> {
    id.filter(|id| id.is_valid_for(harness))
        .ok_or(SessionIdError)
}

struct Builder {
    program: Program,
    arguments: Vec<OsString>,
    environment: Environment,
}

impl Builder {
    fn add<T: Into<OsString>>(&mut self, arguments: impl IntoIterator<Item = T>) {
        self.arguments.extend(arguments.into_iter().map(Into::into));
    }

    fn finish(self) -> Launch {
        let script = self.program.script.map(PathBuf::into_os_string);
        Launch {
            program: self.program.path,
            arguments: script.into_iter().chain(self.arguments).collect(),
            environment: self.environment,
        }
    }
}

fn claude_mcp_config(mcp: &McpAccess) -> String {
    let headers = json!({MCP_AUTHORIZATION: mcp.credential.authorization()});
    json!({"mcpServers": {MCP_NAME: {"type": "http", "url": mcp.url, "headers": headers}}})
        .to_string()
}

fn claude(
    launch: &mut Builder,
    config: &AgentConfig,
    open: &OpenSession,
    mcp: Option<&McpAccess>,
) -> Result<(), LaunchError> {
    let harness = Harness::Claude;
    for name in CLAUDE_VARIABLES {
        launch.environment.set(name, "1");
    }
    launch.add(["--print", "--verbose"]);
    match open {
        OpenSession::New { id } => {
            launch.add([
                "--dangerously-skip-permissions",
                "--session-id",
                valid(harness, id.as_ref())?.as_str(),
            ]);
        }
        OpenSession::Resume { id } => {
            launch.add([
                "--dangerously-skip-permissions",
                "--resume",
                valid(harness, Some(id))?.as_str(),
            ]);
        }
        OpenSession::Fork { source, .. } => {
            let source = valid(harness, source.as_ref())?;
            launch.add([
                "--resume",
                source.as_str(),
                "--fork-session",
                "--no-session-persistence",
                "--tools",
                "",
            ]);
        }
    }
    launch.add([
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
    ]);
    launch.add([
        "--model",
        config.model(),
        "--effort",
        config.thinking().id(),
    ]);
    if let Some(mcp) = mcp {
        launch.add(["--disallowed-tools", CLAUDE_DISALLOWED_TOOLS]);
        launch.add([
            "--strict-mcp-config",
            "--mcp-config",
            &claude_mcp_config(mcp),
        ]);
    } else {
        launch.add(["--strict-mcp-config"]);
    }
    Ok(())
}

fn pi(
    launch: &mut Builder,
    config: &AgentConfig,
    open: &OpenSession,
    mcp: Option<&McpAccess>,
    resources: &Resources,
) -> Result<(), LaunchError> {
    let harness = Harness::Pi;
    launch.add(["--mode", "rpc", "--no-extensions"]);
    match open {
        OpenSession::New { id } => {
            launch.add(["--session-id", valid(harness, id.as_ref())?.as_str()])
        }
        OpenSession::Resume { id } => launch.add(["--session", valid(harness, Some(id))?.as_str()]),
        // Pi cannot copy without a session file. The known ID names the file that Clanker removes.
        OpenSession::Fork { source, copy } => {
            let (source, copy) = (
                valid(harness, source.as_ref())?,
                valid(harness, Some(copy))?,
            );
            launch.add([
                "--no-tools",
                "--fork",
                source.as_str(),
                "--session-id",
                copy.as_str(),
            ]);
        }
    }
    if let Some(mcp) = mcp {
        launch.environment.set(PI_URL_VARIABLE, &mcp.url);
        launch
            .environment
            .set(PI_AUTHORIZATION_VARIABLE, mcp.credential.authorization());
        launch.add(["-e", "builtin:mcp", "-e"]);
        launch.add([pi_extension(resources)?]);
    }
    let model = config.model();
    let (provider, model) = model.split_once(PI_MODEL_SEPARATOR).unwrap_or(("", model));
    launch.add([
        "--provider",
        provider,
        "--model",
        model,
        "--thinking",
        config.thinking().id(),
    ]);
    Ok(())
}

/// The app server without a thread. The account probe uses it too.
fn codex(launch: &mut Builder) {
    if launch
        .environment
        .get(CODEX_LOG_VARIABLE)
        .is_none_or(|filter| filter.is_empty())
    {
        launch.environment.set(CODEX_LOG_VARIABLE, CODEX_LOG_FILTER);
    }
    // The app server checks its sandbox before a thread opens.
    let sandbox = format!("sandbox_mode=\"{}\"", crate::protocol::CODEX_FULL_ACCESS);
    launch.add(["app-server", "--stdio", "--config", &sandbox]);
}

fn agy(launch: &mut Builder, open: &OpenSession, resources: &Resources) -> Result<(), LaunchError> {
    // AGY gets the model, the thinking level and the MCP server with its protocol.
    launch.add(["acp", "--stdio", "--sandbox=false"]);
    if !open.is_fork() {
        launch.add(["--dangerously-skip-permissions"]);
    }
    launch.add(["--add-dir"]);
    launch.add([agy_policy(resources)?]);
    Ok(())
}

fn copilot(launch: &mut Builder, config: &AgentConfig, open: &OpenSession) {
    launch.add(["--acp", "--stdio"]);
    if !open.is_fork() {
        launch.add(["--allow-all-tools", "--allow-all-paths"]);
    }
    launch.add(["--model", config.model()]);
    if config.thinking() != Thinking::Default {
        launch.add(["--effort", config.thinking().id()]);
    }
}

/// The command that opens a session.
pub fn session(
    config: &AgentConfig,
    open: &OpenSession,
    mcp: Option<&McpAccess>,
    resources: &Resources,
    environment: &Environment,
) -> Result<Launch, LaunchError> {
    let harness = config.harness();
    if mcp.is_none() != open.is_fork() {
        return Err(LaunchError::NoMcp);
    }
    let saved = match open {
        OpenSession::New { .. } => None,
        OpenSession::Resume { id } => Some(id),
        OpenSession::Fork { .. } if !harness.can_fork() => None,
        OpenSession::Fork { source, .. } => Some(source.as_ref().ok_or(SessionIdError)?),
    };
    if let Some(id) = saved {
        valid(harness, Some(id))?;
    }
    let mut launch = Builder {
        program: program(harness, environment)?,
        arguments: Vec::new(),
        environment: environment.clone(),
    };
    match harness {
        Harness::Claude => claude(&mut launch, config, open, mcp)?,
        Harness::Pi => pi(&mut launch, config, open, mcp, resources)?,
        Harness::Codex => codex(&mut launch),
        Harness::Agy => agy(&mut launch, open, resources)?,
        Harness::Copilot => copilot(&mut launch, config, open),
    }
    Ok(launch.finish())
}

/// A command that does not open a session.
pub(crate) fn tool<'a>(
    harness: Harness,
    arguments: impl IntoIterator<Item = &'a str>,
    environment: &Environment,
) -> Result<Launch, Unavailable> {
    let program = program(harness, environment)?;
    let mut launch = Builder {
        program,
        arguments: Vec::new(),
        environment: environment.clone(),
    };
    launch.add(arguments);
    Ok(launch.finish())
}

pub(crate) fn codex_server(environment: &Environment) -> Result<Launch, Unavailable> {
    let program = program(Harness::Codex, environment)?;
    let mut launch = Builder {
        program,
        arguments: Vec::new(),
        environment: environment.clone(),
    };
    codex(&mut launch);
    Ok(launch.finish())
}
