//! Background jobs: their state, and the task that runs one.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{PipeReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use office_core::credential::Credential;
use office_core::floor::{SavedJob, job_log_file};
use office_core::ids::{AgentId, JobId};
use office_core::job::{
    HISTORY_LIMIT, JobOutput, JobState, JobView, RETENTION_SECONDS, RUNNING_LIMIT,
};
use office_core::rack::{JobKey, RackJob};
use office_core::time;
use office_core::transcript::{RecordBody, ToolState};
use office_core::utilization::ProcessOwner;
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::Process;
use tokio::sync::{mpsc, watch};

use crate::floor::Shared;
use crate::rack_queue::Reservation;
use crate::rack_store::{Metadata, legacy_state, user_log};
use crate::state::State;
use crate::text;

const TITLE: &str = "Background job";
const COMPLETED: &str = "Completed";
/// The part of the output that the agent and the monitor see.
const TAIL_SIZE: usize = 16 * 1024;
/// A program that never stops to write must not fill the disk.
const LOG_LIMIT: u64 = 256 << 20;
const LOG_FULL: &str = "\n[Clanker: the log file is full. The rest of the output is not saved.]\n";
const READ_SIZE: usize = 16 * 1024;
const OUTPUT_QUEUE: usize = 16;
const EXIT_CHECK: Duration = Duration::from_millis(20);
/// A program that left the process group can hold the output open for longer.
const DRAIN_TIME: Duration = Duration::from_millis(500);

/// The end of an output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tail {
    bytes: VecDeque<u8>,
    /// All bytes since the start.
    total: u64,
    /// The output did not end, but nobody reads it any more.
    cut: bool,
}

impl Tail {
    fn push(&mut self, data: &[u8]) {
        self.total += data.len() as u64;
        self.bytes.extend(data);
        self.bytes
            .drain(..self.bytes.len().saturating_sub(TAIL_SIZE));
    }

    pub(crate) fn output(&self) -> JobOutput {
        let bytes: Vec<u8> = self.bytes.iter().copied().collect();
        let truncated = self.total > bytes.len() as u64;
        // Do not start in the middle of a character.
        let start = if truncated {
            bytes
                .iter()
                .take(3)
                .take_while(|byte| (**byte & 0xc0) == 0x80)
                .count()
        } else {
            0
        };
        JobOutput {
            text: String::from_utf8_lossy(&bytes[start..]).into_owned(),
            truncated: truncated || self.cut,
            revision: self.revision(),
        }
    }

    pub fn from_output(output: JobOutput) -> Self {
        let bytes = output.text.into_bytes();
        Self {
            total: (output.revision / 2).max(bytes.len() as u64),
            bytes: bytes.into(),
            cut: output.truncated,
        }
    }

    fn revision(&self) -> u64 {
        self.total * 2 + u64::from(self.cut)
    }

    /// Read the end of a log file of an earlier run.
    pub fn read(path: &Path) -> std::io::Result<Self> {
        use std::io::{Seek, SeekFrom};
        let mut file = File::open(path)?;
        let total = file.metadata()?.len();
        file.seek(SeekFrom::Start(total.saturating_sub(TAIL_SIZE as u64)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Self {
            bytes: bytes.into(),
            total,
            cut: false,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Job {
    pub id: JobId,
    pub state: JobState,
    /// The credential is hidden.
    pub argv: Vec<String>,
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub notified: bool,
    /// The agent removed it, but its notice did not go yet.
    pub hidden: bool,
    /// The app closed during the job. Its notice does not wake the agent.
    pub lost: bool,
    pub tail: Tail,
    pub metadata: Option<Metadata>,
    pub log_expired: bool,
    pub folder: Option<PathBuf>,
    reservation: std::sync::Weak<Reservation>,
    started: Option<Instant>,
    duration_ms: Option<u64>,
    stop: Option<watch::Sender<bool>>,
}

impl Job {
    pub fn new(id: JobId, argv: Vec<String>) -> Self {
        Self {
            id,
            state: JobState::Running,
            argv,
            error: None,
            exit_code: None,
            started_at: None,
            ended_at: None,
            notified: false,
            hidden: false,
            lost: false,
            tail: Tail::default(),
            metadata: None,
            log_expired: false,
            folder: None,
            reservation: std::sync::Weak::new(),
            started: None,
            duration_ms: None,
            stop: None,
        }
    }

    /// A job of an earlier run. If it did not end then, the app closed before its end.
    pub fn load(saved: SavedJob) -> Self {
        let lost = saved.state.is_active();
        let seconds = saved.started_at.zip(saved.ended_at);
        Self {
            state: if lost { JobState::Failed } else { saved.state },
            error: if lost {
                Some(text::JOB_LOST.to_owned())
            } else {
                saved.error
            },
            exit_code: saved.exit_code,
            started_at: saved.started_at,
            ended_at: saved.ended_at.or(lost.then(time::now)),
            notified: saved.notified && !lost,
            lost,
            duration_ms: seconds
                .map(|(start, end)| end.saturating_sub(start).max(0).unsigned_abs() * 1000),
            ..Self::new(saved.id, saved.argv)
        }
    }

    pub fn save(&self) -> SavedJob {
        SavedJob {
            state: legacy_state(self.state),
            ..self.save_user()
        }
    }

    pub fn save_user(&self) -> SavedJob {
        SavedJob {
            id: self.id,
            state: self.state,
            argv: self.argv.clone(),
            error: self.error.clone(),
            exit_code: self.exit_code,
            started_at: self.started_at,
            ended_at: self.ended_at,
            notified: self.notified,
        }
    }

    pub fn view(&self) -> JobView {
        let running = self
            .started
            .map(|start| start.elapsed().as_millis().try_into().unwrap_or(u64::MAX));
        JobView {
            id: self.id,
            state: self.state,
            argv: self.argv.clone(),
            error: self.error.clone(),
            exit_code: self.exit_code,
            started_at: self.started_at,
            ended_at: self.ended_at,
            // The view of a running job must not change all the time, so its time stays open.
            duration_ms: self
                .duration_ms
                .or(running.filter(|_| !self.state.is_active())),
            output_revision: self.tail.revision(),
        }
    }

    pub fn needs_notice(&self) -> bool {
        !self.state.is_active() && !self.notified
    }

    pub fn rack_view(&self, agent: Option<AgentId>) -> RackJob {
        let profile = self.metadata.as_ref();
        RackJob {
            key: JobKey { agent, id: self.id },
            job: self.view(),
            description: profile.map_or_else(
                || self.program_name().to_owned(),
                |meta| meta.description.clone(),
            ),
            profile: profile.map_or(Default::default(), |meta| meta.profile),
            queued_at: profile.map(|meta| meta.queued_at),
            waits_for: self.reservation.upgrade().and_then(|res| res.waits_for()),
            command_id: profile.and_then(|meta| meta.command_id),
        }
    }

    fn program_name(&self) -> &str {
        let program = self.argv.first().map_or("", String::as_str);
        Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(program)
    }

    pub fn interrupt(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
    }

    pub(crate) fn end(&mut self, state: JobState, exit_code: Option<i32>) {
        self.state = state;
        self.exit_code = exit_code;
        self.ended_at = Some(time::now());
        self.duration_ms = self
            .started
            .map(|start| start.elapsed().as_millis().try_into().unwrap_or(u64::MAX));
        self.stop = None;
    }
}

/// The end of a job, as the agent and the transcript see it.
pub(crate) struct JobNotice {
    pub record: RecordBody,
    pub prompt: String,
}

impl State {
    fn job(&self, agent: AgentId, job: JobId) -> Result<&Job, String> {
        let owner = self.agent(agent).ok_or(text::UNKNOWN_AGENT)?;
        let found = owner.jobs.iter().find(|known| known.id == job);
        found.filter(|job| !job.hidden).ok_or_else(|| {
            let old = owner.last_job.is_some_and(|last| job <= last);
            if old {
                text::JOB_REMOVED.to_owned()
            } else {
                text::JOB_UNKNOWN.to_owned()
            }
        })
    }

    pub fn rack_job(&self, key: JobKey) -> Option<&Job> {
        match key.agent {
            Some(agent) => self.job(agent, key.id).ok(),
            None => self
                .rack
                .user_jobs
                .iter()
                .find(|job| job.id == key.id && !job.hidden),
        }
    }

    /// After close, keep the interrupted record for the next open.
    fn job_mut(&mut self, key: JobKey) -> Option<&mut Job> {
        if self.closing {
            return None;
        }
        self.touch();
        let jobs = match key.agent {
            Some(agent) => &mut self.agent_mut(agent)?.jobs,
            None => &mut self.rack.user_jobs,
        };
        jobs.iter_mut().find(|job| job.id == key.id)
    }

    pub fn rack_jobs(&self) -> Vec<RackJob> {
        self.agents()
            .flat_map(|agent| {
                agent
                    .jobs
                    .iter()
                    .filter(|job| !job.hidden)
                    .map(|job| job.rack_view(Some(agent.id)))
            })
            .chain(
                self.rack
                    .user_jobs
                    .iter()
                    .filter(|job| !job.hidden)
                    .map(|job| job.rack_view(None)),
            )
            .collect()
    }

    pub fn jobs(&self, agent: AgentId) -> Vec<JobView> {
        self.agent(agent).map_or_else(Vec::new, |agent| {
            agent
                .jobs
                .iter()
                .filter(|job| !job.hidden)
                .map(Job::view)
                .collect()
        })
    }

    pub fn job_output(&self, agent: AgentId, job: JobId) -> Result<(JobView, JobOutput), String> {
        let job = self.job(agent, job)?;
        Ok((job.view(), job.tail.output()))
    }

    /// `None` if the output did not change since the known revision.
    pub fn job_output_since(
        &self,
        agent: AgentId,
        job: JobId,
        known: Option<u64>,
    ) -> Option<JobOutput> {
        let job = self.job(agent, job).ok()?;
        (known != Some(job.tail.revision())).then(|| job.tail.output())
    }

    pub fn enqueue_job(
        &mut self,
        agent: Option<AgentId>,
        argv: &[String],
        mut metadata: Metadata,
        reservation: &Arc<Reservation>,
        stop: watch::Sender<bool>,
        folder: PathBuf,
    ) -> Result<(JobView, Option<Credential>, u64), String> {
        if let Some(error) = &self.rack.jobs_error {
            return Err(error.clone());
        }
        let (jobs, last, credential, argv) = if let Some(agent) = agent {
            self.prune_jobs(agent);
            let owner = self.agent_mut(agent).ok_or(text::UNKNOWN_AGENT)?;
            let argv = argv.iter().map(|word| owner.hide(word)).collect();
            metadata.description = owner.hide(&metadata.description);
            (
                &mut owner.jobs,
                &mut owner.last_job,
                owner.credential.clone(),
                argv,
            )
        } else {
            (
                &mut self.rack.user_jobs,
                &mut self.rack.last_user_job,
                None,
                argv.to_vec(),
            )
        };
        if jobs.iter().filter(|job| job.state.is_active()).count() >= RUNNING_LIMIT
            && agent.is_some()
        {
            return Err(text::JOBS_RUNNING.to_owned());
        }
        if jobs.len() >= HISTORY_LIMIT && agent.is_some() {
            return Err(text::JOBS_FULL.to_owned());
        }
        let id = JobId::after(*last).ok_or(text::JOB_IDS)?;
        *last = Some(id);
        let command = metadata.command_id;
        let mut job = Job::new(id, argv);
        job.state = JobState::Queued;
        job.metadata = Some(metadata);
        job.reservation = Arc::downgrade(reservation);
        job.stop = Some(stop);
        job.folder = Some(folder);
        job.notified = agent.is_none();
        let view = job.view();
        jobs.push(job);
        if let Some(command) = command {
            self.rack.command_results.insert(command, id);
        }
        self.touch();
        Ok((view, credential, self.new_mark()))
    }

    pub fn stop_job(&mut self, agent: AgentId, job: JobId) -> Result<JobView, String> {
        self.stop_rack_job(JobKey {
            agent: Some(agent),
            id: job,
        })
    }

    pub fn stop_rack_job(&mut self, key: JobKey) -> Result<JobView, String> {
        self.rack_job(key).ok_or(text::JOB_UNKNOWN)?;
        let job = self.job_mut(key).ok_or(text::JOB_UNKNOWN)?;
        if let Some(stop) = &job.stop {
            let _ = stop.send(true);
            match job.state {
                JobState::Queued => job.end(JobState::Cancelled, None),
                JobState::Starting | JobState::Running => job.state = JobState::Cancelling,
                _ => {}
            }
        }
        Ok(job.view())
    }

    pub fn remove_job(&mut self, agent: AgentId, id: JobId) -> Result<(), String> {
        self.job(agent, id)?;
        self.remove_rack_job(JobKey {
            agent: Some(agent),
            id,
        })
    }

    pub fn remove_rack_job(&mut self, key: JobKey) -> Result<(), String> {
        let job = self.rack_job(key).ok_or(text::JOB_UNKNOWN)?;
        if job.state.is_active() {
            return Err(text::JOB_ACTIVE.into());
        }
        if let Some(agent) = key.agent {
            let job = self.job_mut(key).ok_or(text::JOB_UNKNOWN)?;
            job.hidden = true;
            if job.notified {
                self.drop_jobs(agent, |job| job.id == key.id);
            }
        } else {
            if self.rack.command_results.values().any(|id| *id == key.id) {
                let job = self.job_mut(key).ok_or(text::JOB_UNKNOWN)?;
                job.hidden = true;
                job.log_expired = true;
            } else {
                self.rack.user_jobs.retain(|job| job.id != key.id);
            }
            self.old_files.push(user_log(key.id));
            self.touch();
        }
        Ok(())
    }

    fn drop_jobs(&mut self, agent: AgentId, gone: impl Fn(&Job) -> bool) {
        let Some(owner) = self.agent_mut(agent) else {
            return;
        };
        let (old, kept) = owner.jobs.drain(..).partition(|job| gone(job));
        owner.jobs = kept;
        let old: Vec<Job> = old;
        self.old_files
            .extend(old.iter().map(|job| job_log_file(agent, job.id)));
    }

    /// Forget finished jobs one hour after their end.
    pub fn prune_jobs(&mut self, agent: AgentId) {
        let now = time::now();
        let old = |job: &Job| {
            let ended = job.ended_at.is_some_and(|at| now - at >= RETENTION_SECONDS);
            !job.state.is_active() && job.notified && ended
        };
        if self
            .agent(agent)
            .is_some_and(|owner| owner.jobs.iter().any(old))
        {
            self.drop_jobs(agent, old);
        }
    }

    /// The next job that ended without a report to its agent.
    pub fn take_job_notice(&mut self, agent: AgentId) -> Option<JobNotice> {
        let owner = self.agent_mut(agent)?;
        let job = owner.jobs.iter_mut().find(|job| job.needs_notice())?;
        job.notified = true;
        let success = job.state == JobState::Exited && job.exit_code == Some(0);
        let detail = match (job.state, job.exit_code, &job.error) {
            _ if success => COMPLETED.to_owned(),
            (JobState::Exited, Some(code), _) => format!("Exit code {code}"),
            (_, _, Some(error)) => error.clone(),
            (JobState::Terminated, ..) => "Terminated".to_owned(),
            (JobState::Cancelled, ..) => "Cancelled".to_owned(),
            (JobState::TimedOut, ..) => "Timed out".to_owned(),
            (JobState::Exited, ..) => "Exited".to_owned(),
            _ => "Failed".to_owned(),
        };
        let exit_code = job.exit_code.filter(|_| job.state == JobState::Exited);
        let notice = JobNotice {
            prompt: text::job_prompt(job.id, job.state.id(), exit_code),
            record: RecordBody::Background {
                job: Some(job.id),
                title: format!("{TITLE} #{}: {}", job.id, job.program_name()),
                detail,
                state: if success {
                    ToolState::Done
                } else if job.state == JobState::Cancelled {
                    ToolState::Unfinished
                } else {
                    ToolState::Failed
                },
            },
        };
        self.drop_jobs(agent, |job| job.hidden && job.notified);
        Some(notice)
    }

    /// Ask all jobs of an agent to end, without a report.
    pub fn abandon_jobs(&mut self, agent: AgentId) {
        if let Some(owner) = self.quiet_mut(agent) {
            for job in &mut owner.jobs {
                job.interrupt();
            }
        }
    }
}

/// Launch inputs that are private to the pending job.
pub(crate) struct PendingJob {
    pub key: JobKey,
    pub reservation: Arc<Reservation>,
    pub mark: u64,
    pub argv: Vec<String>,
    pub folder: PathBuf,
    pub project: PathBuf,
    pub timeout: Option<Duration>,
    pub credential: Option<Credential>,
    pub stop: watch::Receiver<bool>,
}

pub(crate) async fn launch_job(shared: Arc<Shared>, pending: PendingJob) {
    let PendingJob {
        key,
        reservation,
        mark,
        argv,
        folder,
        project,
        timeout,
        credential,
        mut stop,
    } = pending;
    let floor = Arc::clone(&shared);
    let saved = tokio::task::spawn_blocking(move || {
        floor.wait_saved(
            mark,
            "Could not save the background job before starting it.",
        )
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()));
    if let Err(error) = saved {
        shared.with(|state| {
            if let Some(job) = state.job_mut(key)
                && job.state == JobState::Queued
            {
                job.error = Some(error);
                job.end(JobState::Failed, None);
            }
        });
        return;
    }
    reservation.ready();
    tokio::select! {
        biased;
        _ = shared.closed() => return,
        _ = stop.wait_for(|stop| *stop) => return,
        () = reservation.wait() => {}
    }
    let start = shared.with(|state| {
        let Some(job) = state
            .job_mut(key)
            .filter(|job| job.state == JobState::Queued)
        else {
            return false;
        };
        job.state = JobState::Starting;
        true
    });
    if !start {
        return;
    }
    let floor = Arc::clone(&shared);
    let stopped = stop.clone();
    let started = tokio::task::spawn_blocking(move || {
        let path = office_core::state::resolve(&folder).map_err(|error| error.to_string())?;
        if path != folder || !path.is_dir() {
            return Err("The job folder changed before launch.".to_owned());
        }
        let git = crate::git::Git::new(&floor.environment, floor.common.runtime.clone()).ok();
        let revision = git
            .as_ref()
            .and_then(|git| git.call(&project, ["rev-parse", "HEAD"]).text().ok());
        let dirty = git
            .as_ref()
            .and_then(|git| {
                git.call(
                    &project,
                    ["status", "--porcelain", "--untracked-files=normal"],
                )
                .bytes()
                .ok()
            })
            .map(|bytes| !bytes.is_empty());
        if *stopped.borrow() {
            return Err("The job was stopped before launch.".into());
        }
        {
            let state = floor.lock();
            if state.closing || state.rack_job(key).is_none() {
                return Err(text::JOB_OWNER.into());
            }
        }
        spawn(&floor, key, &argv, &path).map(|process| (process, revision, dirty))
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()));
    match started {
        Ok(((process, output, log), revision, dirty)) => {
            shared.with(|state| {
                if let Some(job) = state.job_mut(key) {
                    if job.state == JobState::Starting {
                        job.state = JobState::Running;
                    }
                    job.started = Some(Instant::now());
                    job.started_at = Some(time::now());
                    if let Some(meta) = &mut job.metadata {
                        meta.revision = revision;
                        meta.dirty = dirty;
                    }
                }
            });
            run(
                shared,
                key,
                timeout,
                credential,
                (process, output, log),
                stop,
            )
            .await;
        }
        Err(error) => shared.with(|state| {
            if let Some(job) = state.job_mut(key) {
                if *stop.borrow() {
                    job.end(JobState::Cancelled, None);
                } else {
                    job.error = Some(format!("Could not start process: {error}"));
                    job.end(JobState::Failed, None);
                }
            }
        }),
    }
}

fn spawn(
    shared: &Shared,
    key: JobKey,
    argv: &[String],
    folder: &Path,
) -> Result<(Process, PipeReader, File), String> {
    let log = shared
        .folder
        .create_file(
            &key.agent
                .map_or_else(|| user_log(key.id), |agent| job_log_file(agent, key.id)),
        )
        .map_err(|error| error.to_string())?;
    let launch = launch(argv, folder, &shared.environment);
    let (output, input) = std::io::pipe().map_err(|error| error.to_string())?;
    let process =
        Process::start_merged(&launch, folder, input).map_err(|error| error.to_string())?;
    Ok((process, output, log))
}

pub(crate) fn launch(argv: &[String], folder: &Path, environment: &Environment) -> Launch {
    let name = argv.first().map_or("", String::as_str);
    let program = if name.contains(std::path::is_separator) {
        // A relative program is one of the project or of its copy.
        folder.join(name)
    } else {
        environment
            .find_program(name)
            .unwrap_or_else(|| PathBuf::from(name))
    };
    Launch {
        program,
        arguments: argv.iter().skip(1).map(Into::into).collect(),
        environment: environment.clone(),
    }
}

/// A thread for the reads, because a pipe has no portable async read. It ends with the last writer of the pipe.
fn read_output(mut output: PipeReader) -> mpsc::Receiver<Result<Vec<u8>, String>> {
    let (sender, receiver) = mpsc::channel(OUTPUT_QUEUE);
    std::thread::spawn(move || {
        let mut buffer = vec![0; READ_SIZE];
        loop {
            let part = match output.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => Ok(buffer[..count].to_vec()),
                Err(error) => Err(error.to_string()),
            };
            let failed = part.is_err();
            if sender.blocking_send(part).is_err() || failed {
                return;
            }
        }
    });
    receiver
}

/// It hides the credential, writes the log and keeps the tail.
struct Sink<'a> {
    shared: &'a Arc<Shared>,
    key: JobKey,
    credential: Option<Credential>,
    /// The end of the output that can be the start of the credential.
    held: Vec<u8>,
    log: Option<File>,
    written: u64,
}

impl Sink<'_> {
    fn push(&mut self, data: &[u8], last: bool) {
        self.held.extend(data);
        let mut keep = 0;
        if let Some(credential) = &self.credential {
            credential.redact_bytes(&mut self.held);
            if !last {
                keep = credential.open_end(&self.held);
            }
        }
        let rest = self.held.split_off(self.held.len() - keep);
        let ready = std::mem::replace(&mut self.held, rest);
        if ready.is_empty() {
            return;
        }
        self.write_log(&ready);
        self.shared.with(|state| {
            if let Some(job) = state.job_mut(self.key) {
                job.tail.push(&ready);
            }
        });
    }

    fn write_log(&mut self, data: &[u8]) {
        let Some(log) = &mut self.log else { return };
        self.written += data.len() as u64;
        let full = self.written > LOG_LIMIT;
        let result = if full {
            log.write_all(LOG_FULL.as_bytes())
        } else {
            log.write_all(data)
        };
        if let Err(error) = &result {
            let text = format!(
                "Could not write the log of background job #{}: {error}",
                self.key.id
            );
            self.shared.with(|state| state.notice(text));
        }
        if full || result.is_err() {
            self.log = None;
        }
    }
}

/// Run the job to its end. At the end of the floor, the caller drops the receiver of the stop channel.
async fn run(
    shared: Arc<Shared>,
    key: JobKey,
    timeout: Option<Duration>,
    credential: Option<Credential>,
    (mut process, output, log): (Process, PipeReader, File),
    mut stop: watch::Receiver<bool>,
) {
    let _tracked = shared.track(ProcessOwner::Job(key), process.family());
    let mut parts = read_output(output);
    let mut sink = Sink {
        shared: &shared,
        key,
        credential,
        held: Vec::new(),
        log: Some(log),
        written: 0,
    };
    let deadline = async {
        if let Some(timeout) = timeout {
            tokio::time::sleep(timeout).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(deadline);
    let mut end = JobState::Exited;
    let mut error = None;
    let mut open = true;
    let mut listening = true;
    while !process.has_exited() {
        tokio::select! {
            part = parts.recv(), if open => match part {
                Some(Ok(data)) => sink.push(&data, false),
                Some(Err(reason)) => {
                    error = Some(format!("Could not read output: {reason}"));
                    process.request_kill();
                }
                None => open = false,
            },
            changed = stop.changed(), if listening => {
                listening = false;
                if changed.is_ok() || end == JobState::Exited {
                    end = JobState::Cancelled;
                }
                process.request_kill();
            }
            () = &mut deadline, if end == JobState::Exited => {
                end = JobState::TimedOut;
                shared.with(|state| state.set_job_state(key, JobState::TimingOut));
                process.request_kill();
            }
            () = tokio::time::sleep(EXIT_CHECK) => {}
        }
    }
    shared.with(|state| state.set_job_state(key, JobState::Finishing));
    // This also ends the rest of the process group.
    let code = process.finish().await;
    let drained = tokio::time::timeout(DRAIN_TIME, async {
        while let Some(part) = parts.recv().await {
            match part {
                Ok(data) => sink.push(&data, false),
                Err(reason) => {
                    error.get_or_insert_with(|| format!("Could not read output: {reason}"));
                }
            }
        }
    })
    .await;
    sink.push(&[], true);
    drop(sink);
    let state = match (end, code) {
        _ if error.is_some() => JobState::Failed,
        (JobState::Exited, None) => JobState::Terminated,
        (end, _) => end,
    };
    shared.with(|floor| {
        if let Some(job) = floor.job_mut(key) {
            job.tail.cut = drained.is_err();
            job.error = error;
            job.end(state, code.filter(|_| state == JobState::Exited));
        }
    });
}

impl State {
    fn set_job_state(&mut self, key: JobKey, state: JobState) {
        if let Some(job) = self.job_mut(key) {
            job.state = state;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_keeps_the_end_of_the_output() {
        let mut tail = Tail::default();
        tail.push("\u{e9}".repeat(TAIL_SIZE / 2).as_bytes());
        assert!(!tail.output().truncated);
        tail.push(b"x");
        let output = tail.output();
        assert!(output.truncated && output.text.starts_with('\u{e9}'));
        assert!(output.text.ends_with('x') && output.text.len() < TAIL_SIZE);
        assert_ne!(output.revision, 0);
    }

    #[test]
    fn a_job_that_did_not_end_is_lost() {
        let saved = SavedJob {
            id: JobId::FIRST,
            state: JobState::Running,
            argv: vec!["/bin/make".to_owned()],
            error: None,
            exit_code: None,
            started_at: Some(1),
            ended_at: None,
            notified: false,
        };
        let job = Job::load(saved);
        assert!(job.lost && job.needs_notice());
        assert_eq!(job.view().error.as_deref(), Some(text::JOB_LOST));
        assert_eq!(job.program_name(), "make");
    }
}
