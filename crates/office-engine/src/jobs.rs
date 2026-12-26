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
use office_core::time;
use office_core::transcript::{RecordBody, ToolState};
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::Process;
use tokio::sync::{mpsc, watch};

use crate::floor::Shared;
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

    fn output(&self) -> JobOutput {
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

    fn program_name(&self) -> &str {
        let program = self.argv.first().map_or("", String::as_str);
        Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(program)
    }

    fn end(&mut self, state: JobState, exit_code: Option<i32>) {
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

    /// After the close, a job stays as it was, so the next open reports it as lost.
    fn job_mut(&mut self, agent: AgentId, job: JobId) -> Option<&mut Job> {
        if self.closing {
            return None;
        }
        self.touch();
        self.quiet_mut(agent)?
            .jobs
            .iter_mut()
            .find(|known| known.id == job)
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

    /// Reserve the job. The process starts without the lock.
    pub fn new_job(
        &mut self,
        agent: AgentId,
        argv: &[String],
    ) -> Result<(JobId, Option<Credential>), String> {
        self.prune_jobs(agent);
        let owner = self.agent_mut(agent).ok_or(text::UNKNOWN_AGENT)?;
        let running = owner.jobs.iter().filter(|job| job.state.is_active());
        if running.count() >= RUNNING_LIMIT {
            return Err(text::JOBS_RUNNING.to_owned());
        }
        if owner.jobs.len() >= HISTORY_LIMIT {
            return Err(text::JOBS_FULL.to_owned());
        }
        let id = JobId::after(owner.last_job).ok_or(text::JOB_IDS)?;
        let argv = argv.iter().map(|word| owner.hide(word)).collect();
        owner.last_job = Some(id);
        owner.jobs.push(Job::new(id, argv));
        Ok((id, owner.credential.clone()))
    }

    /// The process started, or not.
    pub fn job_started(
        &mut self,
        agent: AgentId,
        job: JobId,
        result: Result<watch::Sender<bool>, String>,
    ) -> Option<JobView> {
        let job = self.job_mut(agent, job)?;
        match result {
            Ok(stop) => {
                job.stop = Some(stop);
                job.started = Some(Instant::now());
                job.started_at = Some(time::now());
            }
            Err(error) => {
                job.error = Some(format!("Could not start process: {error}"));
                job.end(JobState::Failed, None);
                // The agent sees the error in the result of its call.
                job.notified = true;
            }
        }
        Some(job.view())
    }

    pub fn stop_job(&mut self, agent: AgentId, job: JobId) -> Result<JobView, String> {
        self.job(agent, job)?;
        let job = self.job_mut(agent, job).ok_or(text::JOB_UNKNOWN)?;
        if job.state == JobState::Running
            && let Some(stop) = &job.stop
        {
            job.state = JobState::Cancelling;
            // The task of the job can be at its end already.
            let _ = stop.send(true);
        }
        Ok(job.view())
    }

    pub fn remove_job(&mut self, agent: AgentId, id: JobId) -> Result<(), String> {
        if self.job(agent, id)?.state.is_active() {
            return Err(text::JOB_ACTIVE.to_owned());
        }
        let job = self.job_mut(agent, id).ok_or(text::JOB_UNKNOWN)?;
        job.hidden = true;
        if job.notified {
            self.drop_jobs(agent, |job| job.id == id);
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
                if let Some(stop) = job.stop.take() {
                    let _ = stop.send(true);
                }
            }
        }
    }
}

/// All that the task of a job needs.
pub(crate) struct JobRun {
    pub agent: AgentId,
    pub job: JobId,
    pub timeout: Duration,
    pub credential: Option<Credential>,
    process: Process,
    output: PipeReader,
    log: File,
    stop: watch::Receiver<bool>,
}

/// Start the process. It must run in a tokio runtime and without the lock of the floor.
pub(crate) fn start(
    shared: &Shared,
    agent: AgentId,
    argv: &[String],
    timeout: Duration,
    folder: &Path,
) -> Result<(JobRun, JobView), Result<JobView, String>> {
    let (job, credential) = shared
        .with(|state| state.new_job(agent, argv))
        .map_err(Err)?;
    let started = spawn(shared, agent, job, argv, folder);
    let (result, parts) = match started {
        Ok((process, output, log)) => {
            let (sender, stop) = watch::channel(false);
            (Ok(sender), Some((process, output, log, stop)))
        }
        Err(error) => (Err(error), None),
    };
    let view = shared
        .with(|state| state.job_started(agent, job, result))
        .ok_or_else(|| Err(text::JOB_OWNER.to_owned()))?;
    let Some((process, output, log, stop)) = parts else {
        return Err(Ok(view));
    };
    let run = JobRun {
        agent,
        job,
        timeout,
        credential,
        process,
        output,
        log,
        stop,
    };
    Ok((run, view))
}

fn spawn(
    shared: &Shared,
    agent: AgentId,
    job: JobId,
    argv: &[String],
    folder: &Path,
) -> Result<(Process, PipeReader, File), String> {
    let log = shared
        .folder
        .create_file(&job_log_file(agent, job))
        .map_err(|error| error.to_string())?;
    let launch = launch(argv, folder, &shared.environment);
    let (output, input) = std::io::pipe().map_err(|error| error.to_string())?;
    let process =
        Process::start_merged(&launch, folder, input).map_err(|error| error.to_string())?;
    Ok((process, output, log))
}

fn launch(argv: &[String], folder: &Path, environment: &Environment) -> Launch {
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
    agent: AgentId,
    job: JobId,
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
            if let Some(job) = state.job_mut(self.agent, self.job) {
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
                self.job
            );
            self.shared.with(|state| state.notice(text));
        }
        if full || result.is_err() {
            self.log = None;
        }
    }
}

/// Run the job to its end. At the end of the floor, the caller drops the receiver of the stop channel.
pub(crate) async fn run(shared: Arc<Shared>, run: JobRun) {
    let JobRun {
        agent,
        job,
        timeout,
        credential,
        mut process,
        output,
        log,
        mut stop,
    } = run;
    let mut parts = read_output(output);
    let mut sink = Sink {
        shared: &shared,
        agent,
        job,
        credential,
        held: Vec::new(),
        log: Some(log),
        written: 0,
    };
    let deadline = tokio::time::sleep(timeout);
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
                shared.with(|state| state.set_job_state(agent, job, JobState::TimingOut));
                process.request_kill();
            }
            () = tokio::time::sleep(EXIT_CHECK) => {}
        }
    }
    shared.with(|state| state.set_job_state(agent, job, JobState::Finishing));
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
        if let Some(job) = floor.job_mut(agent, job) {
            job.tail.cut = drained.is_err();
            job.error = error;
            job.end(state, code.filter(|_| state == JobState::Exited));
        }
    });
}

impl State {
    fn set_job_state(&mut self, agent: AgentId, job: JobId, state: JobState) {
        if let Some(job) = self.job_mut(agent, job) {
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
