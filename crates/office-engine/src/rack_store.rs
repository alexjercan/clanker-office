//! Floor-local command and job state. Agent lifecycle stays in floor.json.

use std::collections::{BTreeMap, BTreeSet};

use office_core::floor::{FloorFile, SavedJob};
use office_core::ids::{AgentId, CommandId, JobId};
use office_core::job::{JobOutput, JobState};
use office_core::rack::{COMMANDS_FILE, CommandsFile, JOBS_FILE, JobProfile, VERSION};
use office_core::state::StateFolder;
use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::jobs::{Job, Tail};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Metadata {
    pub description: String,
    pub profile: JobProfile,
    pub timeout_seconds: Option<u32>,
    pub queued_at: i64,
    pub command_id: Option<CommandId>,
    pub revision: Option<String>,
    pub dirty: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentJob {
    agent: AgentId,
    id: JobId,
    metadata: Metadata,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserJob {
    job: SavedJob,
    metadata: Metadata,
    #[serde(default)]
    log_expired: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<JobOutput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobsFile {
    version: u32,
    pub last_user_job: Option<JobId>,
    agent_jobs: Vec<AgentJob>,
    user_jobs: Vec<UserJob>,
    pub command_results: BTreeMap<CommandId, JobId>,
}

impl Default for JobsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            last_user_job: None,
            agent_jobs: Vec::new(),
            user_jobs: Vec::new(),
            command_results: BTreeMap::new(),
        }
    }
}

impl JobsFile {
    fn parse(data: &[u8]) -> Result<Self, String> {
        office_core::json::check_version(data, VERSION)?;
        let file: Self = office_core::json::parse(data)?;
        let mut keys = BTreeSet::new();
        if file
            .agent_jobs
            .iter()
            .any(|entry| !keys.insert((entry.agent, entry.id)))
        {
            return Err("Repeated agent job ID.".into());
        }
        let mut ids = BTreeSet::new();
        if file
            .user_jobs
            .iter()
            .any(|entry| !ids.insert(entry.job.id) || Some(entry.job.id) > file.last_user_job)
        {
            return Err("Invalid or repeated user job ID.".into());
        }
        if file.command_results.iter().any(|(command, job)| {
            !file
                .user_jobs
                .iter()
                .any(|entry| entry.job.id == *job && entry.metadata.command_id == Some(*command))
        }) {
            return Err("A command result names a missing job.".into());
        }
        for metadata in file
            .agent_jobs
            .iter()
            .map(|j| &j.metadata)
            .chain(file.user_jobs.iter().map(|j| &j.metadata))
        {
            office_core::rack::check_description(&metadata.description)?;
        }
        Ok(file)
    }

    /// Keep rows for agent jobs that the current floor file still references.
    pub fn before_floor(&self, loaded: &Self, floor: &FloorFile) -> Self {
        let keys: BTreeSet<_> = floor
            .agents
            .iter()
            .flat_map(|agent| agent.jobs.iter().map(move |job| (agent.id, job.id)))
            .collect();
        let mut data = self.clone();
        let mut kept: BTreeSet<_> = data
            .agent_jobs
            .iter()
            .map(|job| (job.agent, job.id))
            .collect();
        data.agent_jobs.extend(
            loaded
                .agent_jobs
                .iter()
                .filter(|job| {
                    keys.contains(&(job.agent, job.id)) && kept.insert((job.agent, job.id))
                })
                .cloned(),
        );
        data.agent_jobs.sort_by_key(|job| (job.agent, job.id));
        data
    }
}

#[derive(Default)]
pub(crate) struct Rack {
    pub commands: CommandsFile,
    pub commands_error: Option<String>,
    pub jobs_error: Option<String>,
    pub user_jobs: Vec<Job>,
    pub last_user_job: Option<JobId>,
    pub command_results: BTreeMap<CommandId, JobId>,
}

pub(crate) fn user_log(id: JobId) -> String {
    format!("user-job-{id}.log")
}

fn load<T: Default>(
    folder: &StateFolder,
    name: &str,
    parse: impl FnOnce(&[u8]) -> Result<T, String>,
) -> (T, Option<String>) {
    let path = folder.file(name);
    match folder
        .read(name)
        .map_err(|error| error.to_string())
        .and_then(|bytes| bytes.as_deref().map_or_else(|| Ok(T::default()), parse))
    {
        Ok(value) => (value, None),
        Err(error) => (T::default(), Some(format!("{}: {error}", path.display()))),
    }
}

impl Rack {
    pub fn open(folder: &StateFolder, agents: &mut [Agent]) -> (Self, JobsFile) {
        let (commands, commands_error) = load(folder, COMMANDS_FILE, CommandsFile::parse);
        let (mut jobs, jobs_error) = load(folder, JOBS_FILE, JobsFile::parse);
        jobs.agent_jobs.retain(|entry| {
            let Some(job) = agents
                .iter_mut()
                .find(|agent| agent.id == entry.agent)
                .and_then(|agent| agent.jobs.iter_mut().find(|job| job.id == entry.id))
            else {
                return false;
            };
            let mut metadata = entry.metadata.clone();
            if job.started_at.is_none() {
                metadata.revision = None;
                metadata.dirty = None;
            }
            job.metadata = Some(metadata);
            // The old record still supplies its original notification flag.
            job.lost = false;
            true
        });
        if commands_error.is_none() {
            jobs.command_results
                .retain(|id, _| commands.commands.iter().any(|command| command.id == *id));
        }
        let user_jobs = jobs
            .user_jobs
            .iter()
            .map(|saved| {
                let mut job = Job::load(saved.job.clone());
                job.metadata = Some(saved.metadata.clone());
                job.notified = true;
                job.log_expired = saved.log_expired;
                job.hidden = saved.hidden;
                if let Some(output) = &saved.output {
                    job.tail = Tail::from_output(output.clone());
                } else if let Ok(tail) = Tail::read(&folder.file(&user_log(job.id))) {
                    job.tail = tail;
                }
                job
            })
            .collect();
        let rack = Self {
            commands,
            commands_error,
            jobs_error,
            user_jobs,
            last_user_job: jobs.last_user_job,
            command_results: jobs.command_results.clone(),
        };
        (rack, jobs)
    }

    pub fn snapshot<'a>(&self, agents: impl Iterator<Item = &'a Agent>) -> Option<JobsFile> {
        if self.jobs_error.is_some() {
            return None;
        }
        let mut agent_jobs: Vec<_> = agents
            .flat_map(|agent| {
                agent.jobs.iter().filter_map(|job| {
                    Some(AgentJob {
                        agent: agent.id,
                        id: job.id,
                        metadata: job.metadata.clone()?,
                    })
                })
            })
            .collect();
        agent_jobs.sort_by_key(|job| (job.agent, job.id));
        let user_jobs = self
            .user_jobs
            .iter()
            .filter_map(|job| {
                Some(UserJob {
                    job: job.save_user(),
                    metadata: job.metadata.clone()?,
                    log_expired: job.log_expired,
                    hidden: job.hidden,
                    output: (!job.state.is_active()
                        && self.command_results.values().any(|id| *id == job.id))
                    .then(|| job.tail.output()),
                })
            })
            .collect();
        Some(JobsFile {
            version: VERSION,
            last_user_job: self.last_user_job,
            agent_jobs,
            user_jobs,
            command_results: self.command_results.clone(),
        })
    }

    pub fn active(&self) -> impl Iterator<Item = &Job> {
        self.user_jobs.iter().filter(|job| job.state.is_active())
    }

    pub fn expire(&mut self, now: i64) -> (Vec<String>, bool) {
        let pinned = &self.command_results;
        let mut logs = Vec::new();
        let mut removed = false;
        self.user_jobs.retain_mut(|job| {
            let expired = !job.state.is_active()
                && job.ended_at.is_some_and(|at| {
                    now.saturating_sub(at) >= office_core::job::RETENTION_SECONDS
                });
            if expired && !job.log_expired {
                logs.push(user_log(job.id));
                job.log_expired = true;
            }
            let keep = !expired || pinned.values().any(|id| *id == job.id);
            removed |= !keep;
            keep
        });
        (logs, removed)
    }
}

/// The v3 reader understands a never-started job as an unfinished running job.
pub(crate) fn legacy_state(state: JobState) -> JobState {
    match state {
        JobState::Queued | JobState::Starting => JobState::Running,
        state => state,
    }
}
