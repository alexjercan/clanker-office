//! What the computer and the processes of a floor use, and how large the files of a floor are.
//! It measures only while somebody looks at the numbers.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use office_core::printer::FILES_FOLDER;
use office_core::state::resolve;
use office_core::time;
use office_core::utilization::{DiskUsage, ProcessOwner, ProcessUsage, Usage, UtilizationView};
use office_harnesses::usage::{CpuTime, Family, Gpu, GpuReading, Reading};

use crate::copies;
use crate::floor::{Shared, lock};
use crate::git::{self, Git, GitError};

const PERIOD: Duration = Duration::from_secs(1);
/// The use of the processor needs two readings, so the second one comes early.
const FIRST_PERIOD: Duration = Duration::from_millis(250);
/// Floors at the same time share a reading.
const SHARE_TIME: Duration = Duration::from_millis(200);
/// Nobody looks at the numbers any more.
const UNUSED_TIME: Duration = Duration::from_secs(5);
/// A driver that does not answer gives no old numbers.
const GPU_AGE: Duration = Duration::from_secs(5);

/// Cargo and other tools mark a folder that a build can make again.
const CACHE_MARK: &str = "CACHEDIR.TAG";
const BUILD_FOLDERS: [&str; 3] = ["target", "node_modules", "__pycache__"];

/// The numbers of the computer at one moment.
struct Sample {
    at: Instant,
    reading: Reading,
    gpu: Option<GpuReading>,
}

#[derive(Default)]
struct GpuState {
    latest: Option<(Instant, GpuReading)>,
    wanted: Option<Instant>,
    running: bool,
}

/// All floors use the same one.
#[derive(Default)]
pub(crate) struct Sampler {
    last: Mutex<Option<Arc<Sample>>>,
    gpu: Arc<Mutex<GpuState>>,
}

fn is_recent(time: Option<Instant>, limit: Duration) -> bool {
    time.is_some_and(|time| time.elapsed() < limit)
}

/// An own thread, because a driver can wait for a long time. It ends when nobody needs it.
fn watch_gpu(state: &Mutex<GpuState>) {
    let mut gpu = Gpu::open();
    loop {
        let reading = gpu.read();
        {
            let mut state = lock(state);
            state.latest = Some((Instant::now(), reading));
            if !is_recent(state.wanted, UNUSED_TIME) {
                state.running = false;
                return;
            }
        }
        std::thread::sleep(PERIOD);
    }
}

impl Sampler {
    /// It never waits for the driver.
    fn gpu(&self) -> Option<GpuReading> {
        let mut state = lock(&self.gpu);
        state.wanted = Some(Instant::now());
        if !state.running {
            state.running = true;
            let shared = Arc::clone(&self.gpu);
            std::thread::spawn(move || watch_gpu(&shared));
        }
        let (at, reading) = state.latest.as_ref()?;
        is_recent(Some(*at), GPU_AGE).then(|| reading.clone())
    }

    /// It waits for the system.
    fn sample(&self) -> Arc<Sample> {
        let mut last = lock(&self.last);
        if let Some(last) = &*last
            && last.at.elapsed() < SHARE_TIME
        {
            return Arc::clone(last);
        }
        let sample = Arc::new(Sample {
            at: Instant::now(),
            reading: Reading::take(),
            gpu: self.gpu(),
        });
        *last = Some(Arc::clone(&sample));
        sample
    }
}

/// The processor times of the last sample.
#[derive(Default)]
struct Before {
    cpu: Option<CpuTime>,
    families: BTreeMap<u64, u64>,
}

fn percent(part: u64, all: u64) -> Option<f32> {
    (all > 0).then(|| (part as f64 / all as f64 * 100.0).min(100.0) as f32)
}

fn add<T: std::ops::Add<Output = T>>(one: Option<T>, other: Option<T>) -> Option<T> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one + other),
        (one, other) => one.or(other),
    }
}

fn sum(one: Usage, other: Usage) -> Usage {
    Usage {
        cpu: add(one.cpu, other.cpu),
        memory: add(one.memory, other.memory),
        gpu: add(one.gpu, other.gpu),
        gpu_memory: add(one.gpu_memory, other.gpu_memory),
    }
}

type Families = BTreeMap<u64, (ProcessOwner, Family)>;

/// The numbers of a sample, without the disk.
fn measure(
    reading: &Reading,
    gpu: Option<&GpuReading>,
    families: &Families,
    before: &mut Before,
) -> UtilizationView {
    let elapsed = reading.cpu.zip(before.cpu).map(|(now, before)| CpuTime {
        busy: now.busy.saturating_sub(before.busy),
        total: now.total.saturating_sub(before.total),
    });
    let gpu_busy = gpu.and_then(|gpu| gpu.process_busy.as_ref());
    let gpu_memory = gpu.and_then(|gpu| gpu.process_memory.as_ref());
    let mut times = BTreeMap::new();
    let mut owners: BTreeMap<ProcessOwner, ProcessUsage> = BTreeMap::new();
    for (id, (owner, family)) in families {
        let Some(found) = reading.family(family) else {
            continue;
        };
        times.insert(*id, found.time);
        // A new family has no time before it.
        let cpu = elapsed.zip(before.families.get(id));
        // A process that is not in a complete list does not use a card.
        let processes = &found.processes;
        let busy = gpu_busy.map(|known| processes.iter().filter_map(|id| known.get(id)).sum());
        let on_cards =
            gpu_memory.map(|known| processes.iter().filter_map(|id| known.get(id)).sum());
        let usage = Usage {
            cpu: cpu.and_then(|(elapsed, before)| {
                percent(found.time.saturating_sub(*before), elapsed.total)
            }),
            memory: Some(found.memory),
            gpu: busy.map(|busy: f32| busy.min(100.0)),
            gpu_memory: on_cards,
        };
        // An agent can have its old process for a short time after a restart.
        let entry = owners.entry(*owner).or_insert(ProcessUsage {
            owner: *owner,
            usage: Usage::default(),
            partial: false,
        });
        entry.usage = sum(entry.usage, usage);
        entry.partial |= found.partial;
    }
    *before = Before {
        cpu: reading.cpu,
        families: times,
    };
    let processes: Vec<_> = owners.into_values().collect();
    // Without a process, the project uses nothing. That is a known number.
    let nothing = Usage {
        cpu: elapsed.map(|_| 0.0),
        memory: reading.memory.map(|_| 0),
        gpu: gpu_busy.map(|_| 0.0),
        gpu_memory: gpu_memory.map(|_| 0),
    };
    let memory = gpu.and_then(|gpu| gpu.memory);
    UtilizationView {
        at: Some(time::now()),
        host: Usage {
            cpu: elapsed.and_then(|elapsed| percent(elapsed.busy, elapsed.total)),
            memory: reading.memory.map(|memory| memory.used),
            gpu: gpu.and_then(|gpu| gpu.busy),
            gpu_memory: memory.map(|memory| memory.used),
        },
        memory_total: reading.memory.map(|memory| memory.total),
        gpu_memory_total: memory.map(|memory| memory.total),
        project: processes
            .iter()
            .fold(nothing, |all, process| sum(all, process.usage)),
        processes,
        disk: None,
        scanning: false,
    }
}

#[derive(Default)]
struct Tracked {
    last: u64,
    families: Families,
}

#[derive(Default)]
struct Interest {
    at: Option<Instant>,
    running: bool,
}

/// The numbers of one floor.
#[derive(Default)]
pub(crate) struct Utilization {
    tracked: Arc<Mutex<Tracked>>,
    view: Mutex<Arc<UtilizationView>>,
    interest: Mutex<Interest>,
    scanning: AtomicBool,
}

/// The family counts for its owner as long as this value lives.
pub(crate) struct Tracking {
    tracked: Arc<Mutex<Tracked>>,
    id: u64,
}

impl Drop for Tracking {
    fn drop(&mut self) {
        lock(&self.tracked).families.remove(&self.id);
    }
}

impl Utilization {
    fn change(&self, change: impl FnOnce(&mut UtilizationView)) {
        change(Arc::make_mut(&mut lock(&self.view)));
    }
}

/// What a file counts for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Project,
    Build,
    Works,
    Printer,
    State,
}

struct Scan<'a> {
    usage: DiskUsage,
    /// Files with more than one name that it counted already.
    #[cfg(unix)]
    known: HashSet<(u64, u64)>,
    #[cfg(not(unix))]
    known: HashSet<()>,
    is_cancelled: &'a dyn Fn() -> bool,
}

impl Scan<'_> {
    fn is_new(&mut self, data: &fs::Metadata) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            data.nlink() < 2 || self.known.insert((data.dev(), data.ino()))
        }
        #[cfg(not(unix))]
        {
            // The standard library does not tell the number of names here.
            let _ = (data, &self.known);
            true
        }
    }

    fn add(&mut self, part: Part, data: &fs::Metadata) {
        if !self.is_new(data) {
            return;
        }
        let usage = &mut self.usage;
        let sum = match part {
            Part::Project => &mut usage.project,
            Part::Build => &mut usage.build,
            Part::Works => &mut usage.works,
            Part::Printer => &mut usage.printer,
            Part::State => &mut usage.state,
        };
        *sum += data.len();
    }

    /// A file can go away during the scan. Another error makes the result partial.
    fn check<T>(&mut self, result: io::Result<T>) -> Option<T> {
        if let Err(error) = &result
            && error.kind() != io::ErrorKind::NotFound
        {
            self.usage.partial = true;
        }
        result.ok()
    }

    /// Count a folder with all below it, but no link. False: the scan was cancelled.
    fn folder(
        &mut self,
        folder: &Path,
        part: Part,
        inner: impl Fn(&Path, Part, bool) -> Option<Part>,
    ) -> bool {
        let mut open = vec![(folder.to_owned(), part)];
        while let Some((folder, part)) = open.pop() {
            if (self.is_cancelled)() {
                return false;
            }
            let entries = fs::read_dir(&folder);
            for entry in self.check(entries).into_iter().flatten() {
                let Some(entry) = self.check(entry) else {
                    continue;
                };
                let Some(kind) = self.check(entry.file_type()) else {
                    continue;
                };
                let path = entry.path();
                let Some(part) = inner(&path, part, kind.is_dir()) else {
                    continue;
                };
                if kind.is_dir() {
                    open.push((path, part));
                } else if kind.is_file()
                    && let Some(data) = self.check(entry.metadata())
                {
                    self.add(part, &data);
                }
                if (self.is_cancelled)() {
                    return false;
                }
            }
        }
        true
    }
}

fn is_build(folder: &Path) -> bool {
    let name = folder.file_name().and_then(|name| name.to_str());
    name.is_some_and(|name| BUILD_FOLDERS.contains(&name)) || folder.join(CACHE_MARK).is_file()
}

/// Git emits an empty field between records and gives the main worktree first.
fn linked_paths(output: &[u8]) -> Vec<PathBuf> {
    let fields: Vec<_> = output.split(|byte| *byte == 0).collect();
    fields
        .split(|field| field.is_empty())
        .skip(1)
        .filter(|record| {
            !record.iter().any(|field| {
                *field == b"bare" || *field == b"prunable" || field.starts_with(b"prunable ")
            })
        })
        .filter_map(|record| record.first()?.strip_prefix(b"worktree ").map(git::path))
        .collect()
}

impl Scan<'_> {
    /// Missing Git metadata is normal for non-Git projects.
    fn git_paths(
        &mut self,
        git: Option<&Git>,
        project: &Path,
    ) -> (Option<HashSet<PathBuf>>, Vec<PathBuf>) {
        let Some(git) = git else {
            self.usage.partial = project.ancestors().any(|path| path.join(".git").exists());
            return (None, Vec::new());
        };
        let ignored = git
            .call(
                project,
                [
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ],
            )
            .bytes_until(self.is_cancelled);
        let ignored = match ignored {
            Err(GitError::NoRepository) => return (None, Vec::new()),
            Err(GitError::Cancelled) => return (None, Vec::new()),
            Err(_) => {
                self.usage.partial = true;
                HashSet::new()
            }
            Ok(bytes) => git::parts(&bytes)
                .map(|path| git::path(path.strip_suffix(b"/").unwrap_or(path)))
                .collect(),
        };
        let mut linked = Vec::new();
        match git
            .call(project, ["worktree", "list", "--porcelain", "-z"])
            .bytes_until(self.is_cancelled)
        {
            Ok(bytes) => {
                for path in linked_paths(&bytes) {
                    if (self.is_cancelled)() {
                        break;
                    }
                    if let Some(path) = self.check(resolve(&path))
                        && path.is_dir()
                    {
                        linked.push(path);
                    }
                }
            }
            Err(_) => self.usage.partial = true,
        }
        (Some(ignored), linked)
    }
}

/// `None`: the scan was cancelled.
fn scan(
    project: &Path,
    state: &Path,
    git: Option<&Git>,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<DiskUsage> {
    if is_cancelled() {
        return None;
    }
    let project = resolve(project).unwrap_or_else(|_| project.to_owned());
    let state = resolve(state).unwrap_or_else(|_| state.to_owned());
    let mut scan = Scan {
        usage: DiskUsage::default(),
        known: HashSet::new(),
        is_cancelled,
    };
    let [works, printer]: [PathBuf; 2] =
        [copies::FOLDER, FILES_FOLDER].map(|name| state.join(name));
    let (ignored, mut linked) = scan.git_paths(git, &project);
    if is_cancelled() {
        return None;
    }
    linked.retain(|path| !path.starts_with(&project) && !path.starts_with(&works));
    linked.sort();
    linked.dedup();

    let is_linked = |path: &Path| {
        linked
            .binary_search_by(|root| root.as_path().cmp(path))
            .is_ok()
    };
    let part_of = |path: &Path, part: Part, directory: bool| {
        if path == project {
            return None;
        }
        Some(match part {
            _ if path == state => Part::State,
            _ if path == works => Part::Works,
            _ if path == printer => Part::Printer,
            _ if is_linked(path) => Part::Works,
            // Git metadata is project data, including metadata inside ignored folders.
            Part::Build if path.file_name().is_some_and(|name| name == ".git") => Part::Project,
            Part::Project
                if path.file_name().is_none_or(|name| name != ".git")
                    && ignored.as_ref().map_or_else(
                        || directory && is_build(path),
                        |ignored| {
                            path.strip_prefix(&project)
                                .is_ok_and(|relative| ignored.contains(relative))
                        },
                    ) =>
            {
                Part::Build
            }
            part => part,
        })
    };
    let mut external = linked
        .iter()
        .filter(|root| !root.starts_with(&state) && !root.ancestors().skip(1).any(is_linked));
    let done = scan.folder(&project, Part::Project, part_of)
        && (state.starts_with(&project) || scan.folder(&state, Part::State, part_of))
        && external.all(|root| {
            scan.folder(root, Part::Works, |path, part, _| {
                (path != project && path != state).then_some(part)
            })
        });
    scan.usage.scanned_at = time::now();
    (done && !is_cancelled()).then_some(scan.usage)
}

impl Shared {
    /// Count the processes for this owner until the result goes away.
    pub fn track(&self, owner: ProcessOwner, family: Option<Family>) -> Option<Tracking> {
        let family = family?;
        let tracked = Arc::clone(&self.utilization.tracked);
        let id = {
            let mut tracked = lock(&tracked);
            tracked.last += 1;
            let id = tracked.last;
            tracked.families.insert(id, (owner, family));
            id
        };
        Some(Tracking { tracked, id })
    }

    pub fn utilization_view(&self) -> Arc<UtilizationView> {
        let start = {
            let mut interest = lock(&self.utilization.interest);
            interest.at = Some(Instant::now());
            !std::mem::replace(&mut interest.running, true)
        };
        if start && let Some(me) = self.arc() {
            self.spawn(me.measure());
        }
        Arc::clone(&lock(&self.utilization.view))
    }

    async fn measure(self: Arc<Self>) {
        let mut before = Before::default();
        let mut period = FIRST_PERIOD;
        loop {
            let sampler = Arc::clone(&self.common.sampler);
            // An error is a panic. The next sample can be good.
            if let Ok(sample) = tokio::task::spawn_blocking(move || sampler.sample()).await {
                let families = lock(&self.utilization.tracked).families.clone();
                let new = measure(&sample.reading, sample.gpu.as_ref(), &families, &mut before);
                self.utilization.change(|view| {
                    *view = UtilizationView {
                        disk: view.disk,
                        scanning: view.scanning,
                        ..new
                    };
                });
            }
            tokio::select! {
                () = tokio::time::sleep(period) => {}
                () = self.closed() => return,
            }
            period = PERIOD;
            let mut interest = lock(&self.utilization.interest);
            if !is_recent(interest.at, UNUSED_TIME) {
                interest.running = false;
                return;
            }
        }
    }

    /// Measure the disk on another thread. Only one scan runs at a time.
    pub fn start_scan(&self) {
        if self.utilization.scanning.swap(true, Ordering::AcqRel) {
            return;
        }
        self.utilization.change(|view| view.scanning = true);
        self.work_later(|floor| {
            let git = Git::new(&floor.environment, floor.common.runtime.clone()).ok();
            let usage = scan(&floor.project, floor.folder.path(), git.as_ref(), &|| {
                floor.is_closing()
            });
            floor.utilization.change(|view| {
                view.disk = usage.or(view.disk);
                view.scanning = false;
            });
            floor.utilization.scanning.store(false, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_harnesses::environment::Environment;
    use office_harnesses::usage::Memory;
    #[cfg(target_os = "linux")]
    use {
        office_core::ids::AgentId,
        office_harnesses::launch::Launch,
        office_harnesses::process::{ErrorOutput, Process},
    };

    fn write(folder: &Path, name: &str, size: usize) {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0; size]).unwrap();
    }

    fn test_git(runtime: &tokio::runtime::Runtime, folder: &Path) -> Option<Git> {
        let mut environment = Environment::inherit();
        environment.set("GIT_CONFIG_NOSYSTEM", "1");
        environment.set("GIT_CONFIG_GLOBAL", folder.join("unused-git-config"));
        environment.set("XDG_CONFIG_HOME", folder);
        match Git::new(&environment, runtime.handle().clone()) {
            Ok(git) => Some(git),
            #[cfg(windows)]
            Err(GitError::Missing) => {
                eprintln!("Skipping the Git fixture because git.exe is unavailable.");
                None
            }
            Err(error) => panic!("Could not set up the Git fixture: {error}"),
        }
    }

    fn reading(busy: u64, total: u64) -> Reading {
        let mut reading = Reading::default();
        reading.cpu = Some(CpuTime { busy, total });
        reading.memory = Some(Memory {
            used: 30,
            total: 100,
        });
        reading
    }

    #[test]
    fn the_processor_needs_two_readings_and_no_card_is_unknown() {
        let mut before = Before::default();
        let families = Families::new();
        let first = measure(&reading(100, 1000), None, &families, &mut before);
        assert!(first.at.is_some());
        assert_eq!((first.host.cpu, first.project.cpu), (None, None));
        assert_eq!(
            (first.host.memory, first.memory_total),
            (Some(30), Some(100))
        );
        let second = measure(&reading(150, 1200), None, &families, &mut before);
        assert_eq!(second.host.cpu, Some(25.0));
        assert_eq!(
            (second.project.cpu, second.project.memory),
            (Some(0.0), Some(0))
        );
        assert_eq!((second.host.gpu, second.host.gpu_memory), (None, None));
        assert_eq!((second.project.gpu, second.gpu_memory_total), (None, None));
        // The same reading again has no time.
        let same = measure(&reading(150, 1200), None, &families, &mut before);
        assert_eq!(same.host.cpu, None);
    }

    #[test]
    fn a_card_without_processes_tells_only_the_computer() {
        let memory = Memory { used: 5, total: 8 };
        let mut card = GpuReading {
            busy: Some(40.0),
            memory: Some(memory),
            process_busy: None,
            process_memory: None,
        };
        let families = Families::new();
        let now = reading(1, 2);
        let view = measure(&now, Some(&card), &families, &mut Before::default());
        assert_eq!((view.host.gpu, view.host.gpu_memory), (Some(40.0), Some(5)));
        assert_eq!((view.project.gpu, view.gpu_memory_total), (None, Some(8)));
        card.process_busy = Some(BTreeMap::new());
        card.process_memory = Some(BTreeMap::new());
        let view = measure(&now, Some(&card), &families, &mut Before::default());
        assert_eq!(
            (view.project.gpu, view.project.gpu_memory),
            (Some(0.0), Some(0))
        );
    }

    /// The driver can know the work of a process, but not its memory. That is normal on Windows.
    #[tokio::test]
    #[cfg(target_os = "linux")]
    async fn an_unknown_memory_on_the_card_is_not_zero() {
        let environment = Environment::inherit();
        let launch = Launch {
            program: environment.find_program("sleep").unwrap(),
            arguments: vec!["60".into()],
            environment,
        };
        let process = Process::start(&launch, Path::new("/"), ErrorOutput::Capture).unwrap();
        let family = process.family().unwrap();
        let now = Reading::take();
        let id = now.family(&family).unwrap().processes[0];
        let owner = ProcessOwner::Agent(AgentId::new(1).unwrap());
        let families = Families::from([(1, (owner, family))]);
        let mut card = GpuReading {
            busy: Some(40.0),
            memory: Some(Memory { used: 5, total: 8 }),
            process_busy: Some(BTreeMap::from([(id, 30.0)])),
            process_memory: None,
        };
        let numbers = |card: &GpuReading| {
            let view = measure(&now, Some(card), &families, &mut Before::default());
            assert_eq!(view.processes.len(), 1);
            [view.project, view.processes[0].usage].map(|usage| (usage.gpu, usage.gpu_memory))
        };
        assert_eq!(numbers(&card), [(Some(30.0), None); 2]);
        card.process_memory = Some(BTreeMap::from([(id, 3), (u32::MAX, 2)]));
        assert_eq!(numbers(&card), [(Some(30.0), Some(3)); 2]);
        card.process_busy = None;
        assert_eq!(numbers(&card), [(None, Some(3)); 2]);
    }

    #[test]
    fn each_file_counts_for_one_part() {
        let folder = tempfile::tempdir().unwrap();
        let (project, state) = (folder.path().join("project"), folder.path().join("state"));
        write(&project, "src/main.rs", 1);
        write(&project, "crate/target/debug/app", 10);
        write(&project, "out/CACHEDIR.TAG", 20);
        write(&project, "out/deep/file", 30);
        // Only the name of a folder counts.
        write(&project, "docs/target", 4);
        write(&state, "floor.json", 100);
        write(&state, "work/todo-1/target/app", 1000);
        write(&state, "work/todo-1/app.txt", 2000);
        write(&state, "files/1-a.png", 10_000);
        #[cfg(unix)]
        {
            fs::hard_link(project.join("out/deep/file"), project.join("out/same")).unwrap();
            // A link out of the project, and a circle.
            std::os::unix::fs::symlink(&state, project.join("link")).unwrap();
            std::os::unix::fs::symlink(&project, project.join("src/circle")).unwrap();
        }
        let usage = scan(&project, &state, None, &|| false).unwrap();
        assert_eq!((usage.project, usage.build), (5, 60));
        assert_eq!(
            (usage.works, usage.printer, usage.state),
            (3000, 10_000, 100)
        );
        assert_eq!(usage.total(), 13_165);
        assert!(!usage.partial && usage.scanned_at > 0);
        assert_eq!(scan(&project, &state, None, &|| true), None);
        // The project has the state in it: no file counts two times.
        let inside = scan(folder.path(), &state, None, &|| false).unwrap();
        assert_eq!(
            DiskUsage {
                scanned_at: 0,
                ..inside
            },
            DiskUsage {
                scanned_at: 0,
                ..usage
            }
        );
    }

    #[test]
    fn ignored_files_use_git_rules_instead_of_folder_names() {
        let folder = tempfile::tempdir().unwrap();
        let (project, state) = (folder.path().join("project"), folder.path().join("state"));
        fs::create_dir(&project).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let Some(git) = test_git(&runtime, folder.path()) else {
            return;
        };
        git.call(&project, ["init", "-q"]).done().unwrap();
        fs::write(project.join(".gitignore"), "/probe-runs/\n/dist/\n*.log\n").unwrap();
        write(&project, "dist/tracked", 11);
        git.call(&project, ["add", "-f", "dist/tracked"])
            .done()
            .unwrap();
        let before = scan(&project, &state, Some(&git), &|| false).unwrap();
        assert_eq!(before.build, 0);
        write(&project, "probe-runs/a/result.json", 10);
        write(&project, "dist/ignored", 20);
        write(&project, "results/run.log", 30);
        write(&project, "results/keep", 40);
        write(&project, "target/source", 50);
        write(&project, "cache/CACHEDIR.TAG", 60);
        let usage = scan(&project, &state, Some(&git), &|| false).unwrap();
        assert!(!usage.partial);
        assert_eq!(usage.build, 60);
        assert_eq!(usage.project - before.project, 150);
    }

    #[test]
    fn linked_worktrees_count_once_across_project_and_floor_state() {
        let folder = tempfile::tempdir().unwrap();
        let (project, state) = (folder.path().join("project"), folder.path().join("state"));
        fs::create_dir(&project).unwrap();
        fs::create_dir_all(state.join("work")).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let Some(git) = test_git(&runtime, folder.path()) else {
            return;
        };
        git.call(&project, ["init", "-q"]).done().unwrap();
        git.call(
            &project,
            [
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.test",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "Start",
                "--allow-empty",
            ],
        )
        .done()
        .unwrap();
        let external = folder.path().join("external copy");
        let office = state.join("work/copy");
        let inside = project.join("nested");
        let prunable = folder.path().join("prunable");
        for path in [&external, &office, &inside, &prunable] {
            git.call(&project, ["worktree", "add", "-q", "--detach"])
                .args([path])
                .done()
                .unwrap();
        }
        // The folder still exists, but Git marks this record as prunable.
        fs::rename(prunable.join(".git"), folder.path().join("old-link")).unwrap();
        write(&prunable, "data", 500);
        write(&inside, "data", 300);
        write(&external, "data", 100);
        write(&office, "data", 200);
        #[cfg(unix)]
        fs::hard_link(external.join("data"), office.join("shared")).unwrap();
        let expected = 300
            + fs::metadata(external.join(".git")).unwrap().len()
            + fs::metadata(office.join(".git")).unwrap().len();
        let usage = scan(&project, &state, Some(&git), &|| false).unwrap();
        assert_eq!(usage.works, expected);
        assert!(!usage.partial);
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_that_is_not_readable_makes_the_result_partial() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "project/closed/file", 5);
        write(folder.path(), "project/file", 7);
        let closed = folder.path().join("project/closed");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o0)).unwrap();
        let readable = fs::read_dir(&closed).is_ok();
        let state = folder.path().join("missing");
        let usage = scan(&folder.path().join("project"), &state, None, &|| false).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        // The user root can read everything.
        assert!(readable || (usage.partial && usage.project == 7));
    }
}
