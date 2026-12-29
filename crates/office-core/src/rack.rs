//! Settings and views for the Server Rack.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, CommandId, JobId};
use crate::job::{
    ARGUMENT_LIMIT, DEFAULT_TIMEOUT_SECONDS, JobOutput, JobView, MAX_TIMEOUT_SECONDS,
};
use crate::todo::TodoPriority;

pub const COMMANDS_FILE: &str = "commands.json";
pub const JOBS_FILE: &str = "jobs.json";
pub const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobLoad {
    Light,
    #[default]
    Medium,
    Heavy,
    Exclusive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobProfile {
    #[serde(default)]
    pub load: JobLoad,
    #[serde(default)]
    pub gpu: bool,
    #[serde(default)]
    pub priority: TodoPriority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentJobRequest {
    pub description: String,
    pub argv: Vec<String>,
    pub profile: JobProfile,
    pub timeout_seconds: u32,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct JobKey {
    pub agent: Option<AgentId>,
    pub id: JobId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RackJob {
    pub key: JobKey,
    pub job: JobView,
    pub description: String,
    pub profile: JobProfile,
    pub queued_at: Option<i64>,
    pub waits_for: Option<String>,
    pub command_id: Option<CommandId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandResult {
    pub job: JobView,
    pub output: JobOutput,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRow {
    pub command: SavedCommand,
    pub active: Vec<JobId>,
    pub result: Option<CommandResult>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandForm {
    pub name: String,
    pub description: String,
    pub line: String,
    pub cwd: String,
    pub profile: JobProfile,
    pub timeout_seconds: Option<u32>,
    pub singleton: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCommand {
    pub id: CommandId,
    pub name: String,
    pub description: String,
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub load: JobLoad,
    #[serde(default)]
    pub gpu: bool,
    pub priority: TodoPriority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_timeout: Option<bool>,
    #[serde(default)]
    pub singleton: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency_limit: Option<u32>,
}

impl SavedCommand {
    pub fn from_form(id: CommandId, form: CommandForm) -> Result<Self, String> {
        let cwd = form.cwd.trim();
        let command = Self {
            id,
            name: form.name.trim().to_owned(),
            description: form.description.trim().to_owned(),
            command: command_arguments(&form.line)?,
            cwd: (!cwd.is_empty() && cwd != ".").then(|| cwd.to_owned()),
            load: form.profile.load,
            gpu: form.profile.gpu,
            priority: form.profile.priority,
            timeout_secs: form.timeout_seconds,
            no_timeout: form.timeout_seconds.is_none().then_some(true),
            singleton: form.singleton,
            concurrency_limit: None,
        };
        command.check()?;
        Ok(command)
    }

    pub fn profile(&self) -> JobProfile {
        JobProfile {
            load: self.load,
            gpu: self.gpu,
            priority: self.priority,
        }
    }

    pub fn timeout(&self) -> Option<u32> {
        self.no_timeout
            .is_none()
            .then(|| self.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECONDS))
    }

    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Enter a command name.".into());
        }
        check_description(&self.description)?;
        check_argv(&self.command)?;
        if let Some(cwd) = &self.cwd
            && (cwd.trim().is_empty()
                || cwd.contains(['\n', '\r', '\0', ':'])
                || cwd.split(['/', '\\']).any(|part| part == "..")
                || cwd.starts_with(['/', '\\'])
                || Path::new(cwd)
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir)))
        {
            return Err("Folder must be a relative path inside the project.".into());
        }
        if self.no_timeout == Some(false)
            || (self.no_timeout.is_some() && self.timeout_secs.is_some())
            || self
                .timeout_secs
                .is_some_and(|time| !(1..=MAX_TIMEOUT_SECONDS).contains(&time))
        {
            return Err("Choose one timeout from 1 second to 6 hours, or No timeout.".into());
        }
        if self.load == JobLoad::Exclusive && self.no_timeout.is_some() {
            return Err("An exclusive command needs a timeout.".into());
        }
        if self.concurrency_limit == Some(0) || (self.singleton && self.concurrency_limit.is_some())
        {
            return Err("Use a positive concurrency limit only for non-singleton commands.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandsFile {
    pub version: u32,
    pub commands: Vec<SavedCommand>,
    pub last_id: Option<CommandId>,
}

impl Default for CommandsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            commands: Vec::new(),
            last_id: None,
        }
    }
}

impl CommandsFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        crate::json::check_version(bytes, VERSION)?;
        let file: Self = crate::json::parse(bytes)?;
        let mut ids = BTreeSet::new();
        for command in &file.commands {
            if !ids.insert(command.id) || Some(command.id) > file.last_id {
                return Err("Invalid or repeated command ID.".into());
            }
            command
                .check()
                .map_err(|error| format!("Command {}: {error}", command.id))?;
        }
        Ok(file)
    }
}

pub fn check_description(description: &str) -> Result<(), String> {
    if description.trim().is_empty() || description.contains('\0') {
        return Err("Enter a non-empty job description.".into());
    }
    Ok(())
}

fn check_argv(argv: &[String]) -> Result<(), String> {
    let Some(program) = argv.first().filter(|program| !program.trim().is_empty()) else {
        return Err("Enter an executable.".into());
    };
    if let Some((name, _)) = program.split_once('=')
        && !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(
            "To set an environment variable, use an explicit shell or executable such as env."
                .into(),
        );
    }
    if argv.len() > ARGUMENT_LIMIT || argv.iter().any(|arg| arg.contains(['\n', '\r', '\0'])) {
        return Err("A command must have at most 64 arguments on one line.".into());
    }
    Ok(())
}

pub fn command_arguments(line: &str) -> Result<Vec<String>, String> {
    if line.contains(['\n', '\r', '\0']) {
        return Err("Enter the command on one line.".into());
    }
    let mut chars = line.chars().peekable();
    let mut args = Vec::new();
    while let Some(first) = chars.next() {
        if matches!(first, ' ' | '\t') {
            continue;
        }
        let mut arg = String::new();
        if matches!(first, '\'' | '"') {
            loop {
                let ch = chars.next().ok_or("Close the quoted argument.")?;
                if ch == first && chars.next_if_eq(&first).is_none() {
                    break;
                }
                arg.push(ch);
            }
            if chars.peek().is_some_and(|ch| !matches!(ch, ' ' | '\t')) {
                return Err("Quote the entire argument, including any option name.".into());
            }
        } else {
            arg.push(first);
            while let Some(ch) = chars.next_if(|ch| !matches!(ch, ' ' | '\t')) {
                arg.push(ch);
            }
            if arg.contains(['\'', '"']) {
                return Err("Quote the entire argument, including any option name.".into());
            }
            if arg.contains(['|', ';', '>', '<']) || arg.contains("&&") {
                return Err("Shell operators need an explicit shell and a quoted script.".into());
            }
        }
        args.push(arg);
    }
    check_argv(&args)?;
    Ok(args)
}

pub fn command_line(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if arg.is_empty()
                || arg.contains([' ', '\t', '\'', '"', '|', ';', '>', '<'])
                || arg.contains("&&")
            {
                format!("\"{}\"", arg.replace('"', "\"\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_commands_preserve_windows_paths_and_quoted_arguments() {
        let original = r#""C:\Program Files\tool.exe" "--name=a b" "" "say ""yes""" "a && b""#;
        let argv = command_arguments(original).unwrap();
        assert_eq!(
            argv,
            [
                r"C:\Program Files\tool.exe",
                "--name=a b",
                "",
                "say \"yes\"",
                "a && b"
            ]
        );
        assert_eq!(command_arguments(&command_line(&argv)).unwrap(), argv);
        for bad in [
            "RUST_LOG=debug cargo run",
            "cargo --name=\"a b\"",
            "a && b",
            "a|b",
            "a\nb",
        ] {
            assert!(command_arguments(bad).is_err(), "{bad}");
        }
    }
}
