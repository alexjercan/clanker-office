//! Admission for the jobs of all floors of one Office.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use office_core::ids::{CommandId, FloorId};
use office_core::rack::{JobLoad, JobProfile};
use office_core::todo::TodoPriority;
use tokio::sync::watch;

use crate::floor::lock;

const WAITING_LIMIT: usize = 128;
const AGING: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Resources {
    cpu: u64,
    ram: u64,
    gpu: u64,
}

impl Resources {
    fn add(self, other: Self) -> Self {
        Self {
            cpu: self.cpu + other.cpu,
            ram: self.ram + other.ram,
            gpu: self.gpu + other.gpu,
        }
    }

    fn fits(self, capacity: Self) -> bool {
        self.cpu <= capacity.cpu && self.ram <= capacity.ram && self.gpu <= capacity.gpu
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Identity {
    Command(FloorId, CommandId),
    AdHoc {
        folder: PathBuf,
        executable: PathBuf,
        arguments: Vec<String>,
    },
}

#[derive(Clone)]
pub(crate) struct Request {
    pub profile: JobProfile,
    pub service: Option<String>,
    pub identity: Option<(Identity, u32)>,
}

struct Entry {
    request: Request,
    since: Instant,
    ready: bool,
    running: bool,
}

impl Entry {
    fn rank(&self, now: Instant) -> u64 {
        let rank = match self.request.profile.priority {
            TodoPriority::Urgent => 3,
            TodoPriority::High => 2,
            TodoPriority::Normal => 1,
            TodoPriority::Low => 0,
        };
        (rank + now.saturating_duration_since(self.since).as_secs() / AGING.as_secs()).min(3)
    }
}

#[derive(Default)]
struct Queue {
    sequence: u64,
    entries: BTreeMap<u64, Entry>,
}

pub(crate) struct Scheduler {
    capacity: Mutex<Resources>,
    queue: Mutex<Queue>,
    updates: watch::Sender<()>,
}

impl Scheduler {
    pub fn new(cpu: usize, ram_mb: Option<u64>) -> Self {
        // With unknown RAM, serialize jobs with a one-unit budget.
        let (cpu, ram) = ram_mb.map_or((1, 1), |ram| (cpu.max(1) as u64, (ram * 3 / 4).max(1)));
        Self {
            capacity: Mutex::new(Resources { cpu, ram, gpu: 1 }),
            queue: Mutex::default(),
            updates: watch::Sender::new(()),
        }
    }

    pub fn detect(&self) {
        let cpu = std::thread::available_parallelism().map_or(1, |cpu| cpu.get());
        let ram = host_ram();
        let capacity = Self::new(cpu, ram)
            .capacity
            .into_inner()
            .expect("new capacity");
        let _queue = lock(&self.queue);
        *lock(&self.capacity) = capacity;
        self.updates.send_replace(());
    }

    pub fn enqueue(self: &Arc<Self>, request: Request) -> Result<Reservation, String> {
        let mut queue = lock(&self.queue);
        if queue
            .entries
            .values()
            .filter(|entry| !entry.running)
            .count()
            >= WAITING_LIMIT
        {
            return Err("The Server Rack queue is full.".into());
        }
        queue.sequence = queue
            .sequence
            .checked_add(1)
            .ok_or("The Server Rack used all its queue numbers.")?;
        let id = queue.sequence;
        queue.entries.insert(
            id,
            Entry {
                request,
                since: Instant::now(),
                ready: false,
                running: false,
            },
        );
        Ok(Reservation {
            scheduler: Arc::clone(self),
            id,
        })
    }

    fn resources(&self, profile: JobProfile) -> Resources {
        let percent = match profile.load {
            JobLoad::Light => 10,
            JobLoad::Medium => 25,
            JobLoad::Heavy => 75,
            JobLoad::Exclusive => 100,
        };
        let capacity = *lock(&self.capacity);
        Resources {
            cpu: (capacity.cpu * percent / 100).max(1),
            ram: (capacity.ram * percent / 100).max(1),
            gpu: u64::from(profile.gpu),
        }
    }

    fn at_limit(entry: &Entry, running: &[&Entry]) -> bool {
        entry
            .request
            .identity
            .as_ref()
            .is_some_and(|(identity, limit)| {
                running
                    .iter()
                    .filter(|other| {
                        other
                            .request
                            .identity
                            .as_ref()
                            .is_some_and(|(other_identity, _)| identity == other_identity)
                    })
                    .count()
                    >= *limit as usize
            })
    }

    fn can_run(&self, entry: &Entry, running: &[&Entry]) -> bool {
        if Self::at_limit(entry, running) {
            return false;
        }
        let used = running
            .iter()
            .fold(self.resources(entry.request.profile), |used, other| {
                used.add(self.resources(other.request.profile))
            });
        used.fits(*lock(&self.capacity))
    }

    fn next(&self, queue: &Queue, now: Instant) -> Option<u64> {
        let running: Vec<_> = queue
            .entries
            .values()
            .filter(|entry| entry.running)
            .collect();
        let services: Vec<_> = running
            .iter()
            .copied()
            .filter(|entry| entry.request.service.is_some())
            .collect();
        let mut waiting: Vec<_> = queue
            .entries
            .iter()
            .filter(|(_, entry)| !entry.running)
            .collect();
        waiting.sort_by_key(|(id, entry)| (std::cmp::Reverse(entry.rank(now)), **id));
        for (&id, entry) in waiting {
            if !self.can_run(entry, &services) {
                continue;
            }
            if self.can_run(entry, &running) {
                return entry.ready.then_some(id);
            }
            if !Self::at_limit(entry, &running) && entry.rank(now) == 3 {
                break;
            }
        }
        None
    }
}

pub(crate) struct Reservation {
    scheduler: Arc<Scheduler>,
    id: u64,
}

impl Reservation {
    pub fn ready(&self) {
        lock(&self.scheduler.queue)
            .entries
            .get_mut(&self.id)
            .expect("live reservation")
            .ready = true;
        self.scheduler.updates.send_replace(());
    }

    pub fn waits_for(&self) -> Option<String> {
        let queue = lock(&self.scheduler.queue);
        let entry = queue.entries.get(&self.id)?;
        if entry.running {
            return None;
        }
        let services: Vec<_> = queue
            .entries
            .values()
            .filter(|entry| entry.running && entry.request.service.is_some())
            .collect();
        if self.scheduler.can_run(entry, &services) {
            return None;
        }
        let names = services
            .iter()
            .filter_map(|entry| entry.request.service.as_deref())
            .collect::<Vec<_>>();
        Some(names.join(", "))
    }

    fn try_start(&self, now: Instant) -> bool {
        let mut queue = lock(&self.scheduler.queue);
        if self.scheduler.next(&queue, now) != Some(self.id) {
            return false;
        }
        queue
            .entries
            .get_mut(&self.id)
            .expect("selected reservation")
            .running = true;
        self.scheduler.updates.send_replace(());
        true
    }

    pub async fn wait(&self) {
        let mut updates = self.scheduler.updates.subscribe();
        while !self.try_start(Instant::now()) {
            let now = Instant::now();
            let next_aging = {
                let queue = lock(&self.scheduler.queue);
                queue
                    .entries
                    .values()
                    .filter(|entry| entry.ready && !entry.running && entry.rank(now) < 3)
                    .map(|entry| {
                        let age = now.saturating_duration_since(entry.since).as_secs();
                        entry.since
                            + Duration::from_secs((age / AGING.as_secs() + 1) * AGING.as_secs())
                    })
                    .min()
            };
            tokio::select! {
                _ = updates.changed() => {}
                _ = async { if let Some(when) = next_aging { tokio::time::sleep_until(when.into()).await; } }, if next_aging.is_some() => {}
            }
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        lock(&self.scheduler.queue).entries.remove(&self.id);
        self.scheduler.updates.send_replace(());
    }
}

#[cfg(target_os = "linux")]
fn host_ram() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = meminfo.lines().find_map(|line| {
        line.strip_prefix("MemTotal:")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    })?;
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").ok();
    let limit = cgroup.as_deref().and_then(|groups| {
        groups.lines().find_map(|line| {
            let relative = line.strip_prefix("0::")?.trim_start_matches('/');
            let path = std::path::Path::new("/sys/fs/cgroup")
                .join(relative)
                .join("memory.max");
            Some(
                std::fs::read_to_string(path)
                    .ok()?
                    .trim()
                    .parse::<u64>()
                    .ok()?
                    / (1024 * 1024),
            )
        })
    });
    Some(limit.map_or(kib / 1024, |limit| limit.min(kib / 1024)))
}

#[cfg(windows)]
fn host_ram() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // The structure stays live and writable for this synchronous query.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status.ullTotalPhys / (1024 * 1024))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn host_ram() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(load: JobLoad, priority: TodoPriority) -> Request {
        Request {
            profile: JobProfile {
                load,
                priority,
                gpu: false,
            },
            service: None,
            identity: None,
        }
    }

    #[test]
    fn exclusive_waiting_for_a_service_does_not_block_other_floors() {
        let scheduler = Arc::new(Scheduler::new(8, Some(31_900)));
        let mut service = request(JobLoad::Medium, TodoPriority::Normal);
        service.service = Some("Play Game".into());
        let service = scheduler.enqueue(service).unwrap();
        service.ready();
        let now = Instant::now();
        assert!(service.try_start(now));
        let exclusive = scheduler
            .enqueue(request(JobLoad::Exclusive, TodoPriority::Urgent))
            .unwrap();
        exclusive.ready();
        assert_eq!(exclusive.waits_for().as_deref(), Some("Play Game"));
        let heavy = scheduler
            .enqueue(request(JobLoad::Heavy, TodoPriority::Low))
            .unwrap();
        heavy.ready();
        assert!(heavy.try_start(Instant::now()));
        drop(service);
        assert!(!exclusive.try_start(Instant::now()));
        drop(heavy);
        assert!(exclusive.try_start(Instant::now()));
    }

    #[test]
    fn an_unlimited_gpu_job_does_not_reserve_cpu_for_a_second_gpu_job() {
        let scheduler = Arc::new(Scheduler::new(8, Some(31_900)));
        let mut service = request(JobLoad::Medium, TodoPriority::Normal);
        service.service = Some("Preview".into());
        service.profile.gpu = true;
        let service = scheduler.enqueue(service).unwrap();
        service.ready();
        assert!(service.try_start(Instant::now()));
        let mut gpu = request(JobLoad::Light, TodoPriority::Urgent);
        gpu.profile.gpu = true;
        let gpu = scheduler.enqueue(gpu).unwrap();
        gpu.ready();
        let other = scheduler
            .enqueue(request(JobLoad::Light, TodoPriority::Normal))
            .unwrap();
        other.ready();
        assert!(other.try_start(Instant::now()));
        assert_eq!(gpu.waits_for().as_deref(), Some("Preview"));
        drop(service);
        assert!(gpu.try_start(Instant::now()));
    }

    #[test]
    fn low_priority_ages_but_does_not_jump_past_a_new_urgent_job_early() {
        let scheduler = Arc::new(Scheduler::new(4, Some(1024)));
        let low = scheduler
            .enqueue(request(JobLoad::Exclusive, TodoPriority::Low))
            .unwrap();
        low.ready();
        let urgent = scheduler
            .enqueue(request(JobLoad::Exclusive, TodoPriority::Urgent))
            .unwrap();
        urgent.ready();
        let now = Instant::now();
        assert!(!low.try_start(now + AGING));
        assert!(low.try_start(now + AGING * 3));
    }
}
