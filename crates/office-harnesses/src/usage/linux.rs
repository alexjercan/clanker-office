//! The numbers of `/proc`. On another Unix there is no such folder, so everything is unknown.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::{CpuTime, FamilyUse, Memory};

const KIB: u64 = 1024;
/// The state of the process is the third field, and the text after the name starts with it.
const FIRST_FIELD: usize = 3;

/// The first process of a group. The start time tells it from a later process with the same ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    first: u32,
    start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Process {
    parent: u32,
    group: u32,
    start: u64,
    time: u64,
    memory: u64,
}

/// The numbers of one moment.
#[derive(Debug, Default)]
pub struct Reading {
    pub cpu: Option<CpuTime>,
    pub memory: Option<Memory>,
    processes: BTreeMap<u32, Process>,
}

/// `/proc/<id>/stat`. The name can have spaces and brackets.
fn parse_process(text: &str, page: u64) -> Option<Process> {
    let (_, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    let field = |number: usize| fields.get(number - FIRST_FIELD)?.parse::<u64>().ok();
    let id = |number| u32::try_from(field(number)?).ok();
    Some(Process {
        parent: id(4)?,
        group: id(5)?,
        // Its own time, and the time of the children that it waited for.
        time: (14..=17).map(field).sum::<Option<u64>>()?,
        start: field(22)?,
        memory: field(24)? * page,
    })
}

/// The first line of `/proc/stat`.
fn parse_cpu(text: &str) -> Option<CpuTime> {
    let line = text.lines().next()?.strip_prefix("cpu ")?;
    // The time of guests is in the first fields already.
    let fields: Option<Vec<u64>> = line
        .split_ascii_whitespace()
        .take(8)
        .map(|field| field.parse().ok())
        .collect();
    let fields = fields.filter(|fields| fields.len() >= 5)?;
    let total: u64 = fields.iter().sum();
    let idle = fields[3] + fields[4];
    Some(CpuTime {
        busy: total - idle,
        total,
    })
}

fn parse_memory(text: &str) -> Option<Memory> {
    let field = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        let number = line.split_ascii_whitespace().next()?;
        Some(number.parse::<u64>().ok()? * KIB)
    };
    let total = field("MemTotal:")?;
    Some(Memory {
        used: total.saturating_sub(field("MemAvailable:")?),
        total,
    })
}

fn process(id: u32, page: u64) -> Option<Process> {
    parse_process(&fs::read_to_string(format!("/proc/{id}/stat")).ok()?, page)
}

fn page_size() -> u64 {
    rustix::param::page_size() as u64
}

impl Family {
    /// Call it while the process runs.
    pub(crate) fn new(first: u32) -> Option<Self> {
        let start = process(first, page_size())?.start;
        Some(Self { first, start })
    }
}

impl Reading {
    /// It waits for the system, so call it on a thread that may wait.
    pub fn take() -> Self {
        let page = page_size();
        let ids = fs::read_dir("/proc").into_iter().flatten().flatten();
        let ids = ids.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        Self {
            cpu: fs::read_to_string("/proc/stat")
                .ok()
                .and_then(|text| parse_cpu(&text)),
            memory: fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|text| parse_memory(&text)),
            // A process can end at any time.
            processes: ids
                .filter_map(|id| Some((id, process(id, page)?)))
                .collect(),
        }
    }

    /// `None` if all processes of the family ended, or if the system does not show them.
    pub fn family(&self, family: &Family) -> Option<FamilyUse> {
        let first = self.processes.get(&family.first);
        if first.is_some_and(|first| first.start != family.start) {
            return None;
        }
        // A child can have an own group, and a member of the group can lose its parent.
        let group = self.processes.iter();
        let group = group.filter(|(_, process)| process.group == family.first);
        let mut members: BTreeSet<u32> = group.map(|(id, _)| *id).collect();
        members.extend(first.map(|_| family.first));
        let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (id, process) in &self.processes {
            children.entry(process.parent).or_default().push(*id);
        }
        let mut open: Vec<u32> = members.iter().copied().collect();
        while let Some(id) = open.pop() {
            for child in children.get(&id).into_iter().flatten() {
                if members.insert(*child) {
                    open.push(*child);
                }
            }
        }
        if members.is_empty() {
            return None;
        }
        let known = || members.iter().filter_map(|id| self.processes.get(id));
        Some(FamilyUse {
            time: known().map(|process| process.time).sum(),
            memory: known().map(|process| process.memory).sum(),
            processes: members.iter().copied().collect(),
            partial: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(parent: u32, group: u32, time: u64) -> Process {
        Process {
            parent,
            group,
            start: 7,
            time,
            memory: 10,
        }
    }

    #[test]
    fn a_name_can_have_brackets_and_spaces() {
        let text = "42 (a) b (c)) S 1 42 42 0 -1 4194304 9 9 9 9 5 6 7 8 20 0 3 0 777 1000 25 1 1";
        let process = parse_process(text, 4096).unwrap();
        assert_eq!((process.parent, process.group), (1, 42));
        assert_eq!((process.time, process.start), (26, 777));
        assert_eq!(process.memory, 25 * 4096);
        assert_eq!(parse_process("42 (a) S 1", 4096), None);
    }

    #[test]
    fn the_computer_has_processor_and_memory() {
        let cpu = parse_cpu("cpu  10 1 5 100 4 1 1 2 9 9\ncpu0 1 1").unwrap();
        assert_eq!(
            cpu,
            CpuTime {
                busy: 20,
                total: 124
            }
        );
        assert_eq!(parse_cpu("intr 1"), None);
        let memory = parse_memory("MemTotal: 100 kB\nMemFree: 1 kB\nMemAvailable:  40 kB\n");
        let (used, total) = (60 * KIB, 100 * KIB);
        assert_eq!(memory, Some(Memory { used, total }));
        assert_eq!(parse_memory("MemTotal: 100 kB"), None);
    }

    #[test]
    fn a_family_has_other_groups_and_lost_children() {
        let mut reading = Reading::default();
        reading.processes.extend([
            (1, process(0, 1, 1000)),
            (50, process(1, 50, 1)),
            (51, process(50, 50, 2)),
            // An own group.
            (60, process(51, 60, 4)),
            (61, process(60, 60, 8)),
            // Its parent ended.
            (52, process(1, 50, 16)),
            (70, process(1, 70, 32)),
        ]);
        let family = Family {
            first: 50,
            start: 7,
        };
        let usage = reading.family(&family).unwrap();
        assert_eq!((usage.time, usage.memory), (31, 50));
        assert_eq!(usage.processes, [50, 51, 52, 60, 61]);

        // The first process ended.
        reading.processes.remove(&50);
        assert_eq!(reading.family(&family).unwrap().processes, [51, 52, 60, 61]);
        // Another process got its ID.
        let other = Family {
            first: 70,
            start: 8,
        };
        assert_eq!(reading.family(&other), None);
        let gone = Family {
            first: 99,
            start: 7,
        };
        assert_eq!(reading.family(&gone), None);
    }
}
