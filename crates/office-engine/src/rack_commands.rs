//! Commands owned by the user and submission of jobs to the shared Rack.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use office_core::ids::{AgentId, CommandId, JobId, TodoId};
use office_core::job::JobView;
use office_core::rack::{
    AgentJobRequest, COMMANDS_FILE, CommandForm, CommandResult, CommandRow, CommandsFile, JobKey,
    SavedCommand,
};
use office_core::state::resolve;
use office_core::time;
use tokio::sync::watch;

use crate::floor::{Shared, lock};
use crate::jobs::{PendingJob, launch_job};
use crate::rack_queue::{Identity, Request};
use crate::rack_store::Metadata;
use crate::state::State;
use crate::text;

struct Submission {
    agent: Option<AgentId>,
    argv: Vec<String>,
    folder: PathBuf,
    metadata: Metadata,
    request: Request,
}

impl Shared {
    pub fn start_agent_job(
        &self,
        agent: AgentId,
        request: AgentJobRequest,
        todo: Option<TodoId>,
    ) -> Result<JobView, String> {
        let _turn = todo.map(|_| lock(&self.work_turn));
        let folder = match todo {
            Some(todo) => self.job_folder(todo)?,
            None => self.project.clone(),
        };
        let folder = resolve(&folder).map_err(|error| error.to_string())?;
        let metadata = Metadata {
            description: request.description,
            profile: request.profile,
            timeout_seconds: Some(request.timeout_seconds),
            queued_at: time::now(),
            command_id: None,
            revision: None,
            dirty: None,
        };
        let executable = crate::jobs::launch(&request.argv, &folder, &self.environment).program;
        let identity = Identity::AdHoc {
            folder: folder.clone(),
            executable: resolve(&executable).unwrap_or(executable),
            arguments: request.argv.iter().skip(1).cloned().collect(),
        };
        self.submit_rack_job(Submission {
            agent: Some(agent),
            argv: request.argv,
            folder,
            request: Request {
                profile: metadata.profile,
                service: None,
                identity: Some((identity, u32::MAX)),
            },
            metadata,
        })
    }

    fn submit_rack_job(&self, submission: Submission) -> Result<JobView, String> {
        let Submission {
            agent,
            argv,
            folder,
            metadata,
            request,
        } = submission;
        let floor = self.me.upgrade().ok_or(text::NOT_OPEN)?;
        let reservation = Arc::new(self.common.scheduler.enqueue(request)?);
        let (cancel, stop) = watch::channel(false);
        let timeout = metadata
            .timeout_seconds
            .map(|seconds| Duration::from_secs(seconds.into()));
        let (view, credential, mark) = self.change_open(|state| {
            state.enqueue_job(agent, &argv, metadata, &reservation, cancel, folder.clone())
        })?;
        let key = JobKey { agent, id: view.id };
        let project = folder.clone();
        let launch = PendingJob {
            key,
            reservation,
            mark,
            argv,
            folder,
            project,
            timeout,
            credential,
            stop,
        };
        self.spawn(launch_job(floor, launch));
        Ok(view)
    }

    pub fn start_rack_command(&self, id: CommandId) -> Result<JobId, String> {
        let _turn = lock(&self.command_turn);
        let command = {
            let state = self.lock();
            let command = state
                .commands()?
                .commands
                .iter()
                .find(|command| command.id == id)
                .ok_or("Unknown saved command.")?;
            if command.singleton
                && let Some(job) = state
                    .rack
                    .active()
                    .find(|job| job.metadata.as_ref().and_then(|meta| meta.command_id) == Some(id))
            {
                return Ok(job.id);
            }
            command.clone()
        };
        let folder = command_folder(&self.project, &command)?;
        let timeout_seconds = command.timeout();
        let metadata = Metadata {
            description: command.description.clone(),
            profile: command.profile(),
            timeout_seconds,
            queued_at: time::now(),
            command_id: Some(id),
            revision: None,
            dirty: None,
        };
        let limit = if command.singleton {
            1
        } else {
            command.concurrency_limit.unwrap_or(u32::MAX)
        };
        let request = Request {
            profile: metadata.profile,
            service: timeout_seconds.is_none().then_some(command.name),
            identity: Some((Identity::Command(self.id, id), limit)),
        };
        self.submit_rack_job(Submission {
            agent: None,
            argv: command.command,
            folder,
            metadata,
            request,
        })
        .map(|job| job.id)
    }

    pub fn save_rack_command(
        &self,
        id: Option<CommandId>,
        form: CommandForm,
    ) -> Result<CommandId, String> {
        let _turn = lock(&self.command_turn);
        let mut commands = self.lock().commands()?.clone();
        let mut command = SavedCommand::from_form(
            id.or_else(|| CommandId::after(commands.last_id))
                .ok_or("The floor used all command IDs.")?,
            form,
        )?;
        command_folder(&self.project, &command)?;
        if let Some(id) = id {
            let old = commands
                .commands
                .iter_mut()
                .find(|command| command.id == id)
                .ok_or("Unknown saved command.")?;
            if !command.singleton {
                command.concurrency_limit = old.concurrency_limit;
            }
            *old = command.clone();
        } else {
            commands.last_id = Some(command.id);
            commands.commands.push(command.clone());
        }
        self.write_commands(commands)?;
        Ok(command.id)
    }

    /// Stop every queued or running instance of the saved command.
    pub fn stop_rack_command(&self, id: CommandId) -> Result<Vec<JobId>, String> {
        let _turn = lock(&self.command_turn);
        self.with(|state| {
            if !state
                .commands()?
                .commands
                .iter()
                .any(|command| command.id == id)
            {
                return Err("Unknown saved command.".into());
            }
            let jobs: Vec<_> = state
                .rack
                .active()
                .filter(|job| job.metadata.as_ref().and_then(|meta| meta.command_id) == Some(id))
                .map(|job| job.id)
                .collect();
            for id in &jobs {
                state.stop_rack_job(JobKey {
                    agent: None,
                    id: *id,
                })?;
            }
            Ok(jobs)
        })
    }

    pub fn delete_rack_command(&self, id: CommandId) -> Result<(), String> {
        let _turn = lock(&self.command_turn);
        let mut commands = {
            let state = self.lock();
            if state
                .rack
                .active()
                .any(|job| job.metadata.as_ref().and_then(|meta| meta.command_id) == Some(id))
            {
                return Err("Stop the command before deleting it.".into());
            }
            state.commands()?.clone()
        };
        let pos = commands
            .commands
            .iter()
            .position(|command| command.id == id)
            .ok_or("Unknown saved command.")?;
        commands.commands.remove(pos);
        self.write_commands(commands)?;
        self.with(|state| {
            if state.rack.command_results.remove(&id).is_some() {
                state.touch();
            }
        });
        Ok(())
    }

    fn write_commands(&self, commands: CommandsFile) -> Result<(), String> {
        if self.lock().closing {
            return Err(text::NOT_OPEN.into());
        }
        let bytes = serde_json::to_vec(&commands).map_err(|error| error.to_string())?;
        self.folder
            .replace(COMMANDS_FILE, &bytes)
            .map_err(|error| error.to_string())?;
        self.with(|state| {
            state.rack.commands = commands;
            state.touch();
        });
        Ok(())
    }
}

impl State {
    fn commands(&self) -> Result<&CommandsFile, String> {
        match &self.rack.commands_error {
            Some(error) => Err(error.clone()),
            None => Ok(&self.rack.commands),
        }
    }

    pub fn command_rows(&self) -> Result<Vec<CommandRow>, String> {
        Ok(self
            .commands()?
            .commands
            .iter()
            .map(|command| {
                let active = self
                    .rack
                    .active()
                    .filter(|job| {
                        job.metadata.as_ref().and_then(|meta| meta.command_id) == Some(command.id)
                    })
                    .map(|job| job.id)
                    .collect();
                let result = self
                    .rack
                    .command_results
                    .get(&command.id)
                    .and_then(|id| {
                        self.rack
                            .user_jobs
                            .iter()
                            .find(|job| job.id == *id && !job.state.is_active())
                    })
                    .map(|job| CommandResult {
                        job: job.view(),
                        output: job.tail.output(),
                    });
                CommandRow {
                    command: command.clone(),
                    active,
                    result,
                }
            })
            .collect())
    }
}

fn command_folder(project: &Path, command: &SavedCommand) -> Result<PathBuf, String> {
    let candidate = project.join(command.cwd.as_deref().unwrap_or("."));
    let folder =
        resolve(&candidate).map_err(|error| format!("{}: {error}", candidate.display()))?;
    if !folder.starts_with(project) || !folder.is_dir() {
        return Err("Folder must be a directory inside the project.".into());
    }
    Ok(folder)
}
