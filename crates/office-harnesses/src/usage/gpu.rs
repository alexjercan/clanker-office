//! The graphics cards: NVIDIA with its own library, others with the files of their Linux driver.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use nvml_wrapper::Nvml;
use nvml_wrapper::enums::device::UsedGpuMemory;
use nvml_wrapper::error::NvmlError;

use super::Memory;

/// The normal place for the library of the driver is not in the search path of NixOS.
const NIXOS_LIBRARY: &str = "/run/opengl-driver/lib/libnvidia-ml.so.1";
const CARDS: &str = "/sys/class/drm";
const CARD: &str = "card";
const BUSY: &str = "device/gpu_busy_percent";
const MEMORY_USED: &str = "device/mem_info_vram_used";
const MEMORY_TOTAL: &str = "device/mem_info_vram_total";

/// All cards together. `None`: the driver does not tell it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuReading {
    /// The mean of the cards in percent.
    pub busy: Option<f32>,
    pub memory: Option<Memory>,
    /// The percent of each process that uses a card.
    pub process_busy: Option<BTreeMap<u32, f32>>,
    /// The bytes of each process on a card. `None` also if one process is unknown: a sum without it is wrong.
    pub process_memory: Option<BTreeMap<u32, u64>>,
}

/// Open it on an own thread: a driver can wait for a long time.
pub struct Gpu {
    nvidia: Option<Nvml>,
    /// The time of the newest known sample for each card. The unit is the one of the driver.
    seen: Vec<u64>,
    cards: PathBuf,
}

fn mean(values: &[f32]) -> Option<f32> {
    (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
}

fn sum(values: &[Memory]) -> Option<Memory> {
    (!values.is_empty()).then(|| Memory {
        used: values.iter().map(|memory| memory.used).sum(),
        total: values.iter().map(|memory| memory.total).sum(),
    })
}

/// Add the processes of one card. `None`: the driver does not tell the memory of each process.
fn add_memory(
    mut all: BTreeMap<u32, u64>,
    processes: impl IntoIterator<Item = (u32, UsedGpuMemory)>,
) -> Option<BTreeMap<u32, u64>> {
    let mut card = BTreeMap::new();
    for (process, memory) in processes {
        let UsedGpuMemory::Used(bytes) = memory else {
            return None;
        };
        // A process can be in both lists of a card with the same memory.
        let known = card.entry(process).or_insert(0);
        *known = bytes.max(*known);
    }
    for (process, bytes) in card {
        *all.entry(process).or_insert(0) += bytes;
    }
    Some(all)
}

/// The files of the driver. Only some drivers have them.
fn read_cards(folder: &Path) -> GpuReading {
    let number = |path: PathBuf| fs::read_to_string(path).ok()?.trim().parse::<u64>().ok();
    let (mut busy, mut memory) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        // The connectors have names such as "card1-DP-1".
        let card = name.to_str().and_then(|name| name.strip_prefix(CARD));
        if card.is_none_or(|number| number.parse::<u32>().is_err()) {
            continue;
        }
        busy.extend(number(entry.path().join(BUSY)).map(|percent| percent as f32));
        let used = number(entry.path().join(MEMORY_USED));
        let total = number(entry.path().join(MEMORY_TOTAL));
        memory.extend(used.zip(total).map(|(used, total)| Memory { used, total }));
    }
    GpuReading {
        busy: mean(&busy),
        memory: sum(&memory),
        process_busy: None,
        process_memory: None,
    }
}

impl Gpu {
    pub fn open() -> Self {
        let nvidia =
            Nvml::init().or_else(|_| Nvml::builder().lib_path(NIXOS_LIBRARY.as_ref()).init());
        Self {
            // Without a driver, there is no NVIDIA card.
            nvidia: nvidia.ok(),
            seen: Vec::new(),
            cards: CARDS.into(),
        }
    }

    pub fn read(&mut self) -> GpuReading {
        self.read_nvidia()
            .unwrap_or_else(|| read_cards(&self.cards))
    }

    /// `None` without an NVIDIA card.
    fn read_nvidia(&mut self) -> Option<GpuReading> {
        let nvidia = self.nvidia.as_ref()?;
        let count = nvidia.device_count().ok().filter(|count| *count > 0)?;
        self.seen.resize(count as usize, 0);
        let (mut busy, mut memory) = (Vec::new(), Vec::new());
        let mut process_busy = Some(BTreeMap::new());
        let mut process_memory = Some(BTreeMap::new());
        for (index, seen) in self.seen.iter_mut().enumerate() {
            let Ok(device) = nvidia.device_by_index(index as u32) else {
                (process_busy, process_memory) = (None, None);
                continue;
            };
            busy.extend(device.utilization_rates().map(|rates| rates.gpu as f32));
            memory.extend(device.memory_info().map(|memory| Memory {
                used: memory.used,
                total: memory.total,
            }));
            let lists = [
                device.running_graphics_processes(),
                device.running_compute_processes(),
            ];
            let lists: Result<Vec<_>, _> = lists.into_iter().collect();
            process_memory = process_memory.zip(lists.ok()).and_then(|(all, lists)| {
                let processes = lists.into_iter().flatten();
                add_memory(
                    all,
                    processes.map(|process| (process.pid, process.used_gpu_memory)),
                )
            });
            let samples = match device.process_utilization_stats(*seen) {
                Ok(samples) => samples,
                // No process used the card since the last time.
                Err(NvmlError::NotFound) => Vec::new(),
                Err(_) => {
                    process_busy = None;
                    continue;
                }
            };
            let Some(all) = &mut process_busy else {
                continue;
            };
            let mut newest = BTreeMap::new();
            for sample in samples {
                *seen = sample.timestamp.max(*seen);
                let last = newest.entry(sample.pid).or_insert((0, 0));
                if sample.timestamp >= last.0 {
                    *last = (sample.timestamp, sample.sm_util);
                }
            }
            for (process, (_, percent)) in newest {
                *all.entry(process).or_insert(0.0) += percent as f32 / count as f32;
            }
        }
        Some(GpuReading {
            busy: mean(&busy),
            memory: sum(&memory),
            process_busy,
            process_memory,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(cards: &Path) -> Gpu {
        Gpu {
            nvidia: None,
            seen: Vec::new(),
            cards: cards.to_owned(),
        }
    }

    #[test]
    fn a_computer_without_a_card_has_no_numbers() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(gpu(folder.path()).read(), GpuReading::default());
        let missing = folder.path().join("missing");
        assert_eq!(gpu(&missing).read(), GpuReading::default());
    }

    #[test]
    fn a_driver_gives_the_numbers_in_files() {
        let folder = tempfile::tempdir().unwrap();
        for (card, busy, used) in [("card0", "20\n", "100\n"), ("card1", "40\n", "300\n")] {
            let device = folder.path().join(card).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(folder.path().join(card).join(BUSY), busy).unwrap();
            fs::write(folder.path().join(card).join(MEMORY_USED), used).unwrap();
            fs::write(folder.path().join(card).join(MEMORY_TOTAL), "1000\n").unwrap();
        }
        // A connector, and a card whose driver has no numbers.
        fs::create_dir_all(folder.path().join("card1-DP-1/device")).unwrap();
        fs::write(folder.path().join("card1-DP-1").join(BUSY), "99").unwrap();
        fs::create_dir_all(folder.path().join("card2/device")).unwrap();
        let reading = gpu(folder.path()).read();
        assert_eq!(reading.busy, Some(30.0));
        let (used, total) = (400, 2000);
        assert_eq!(reading.memory, Some(Memory { used, total }));
        assert_eq!((reading.process_busy, reading.process_memory), (None, None));
    }

    #[test]
    fn the_memory_of_the_processes_is_complete_or_unknown() {
        let used = UsedGpuMemory::Used;
        let first = add_memory(
            BTreeMap::new(),
            [(1, used(10)), (2, used(5)), (1, used(10))],
        );
        let first = first.unwrap();
        assert_eq!(first, BTreeMap::from([(1, 10), (2, 5)]));
        let second = add_memory(first.clone(), [(1, used(3))]);
        assert_eq!(second, Some(BTreeMap::from([(1, 13), (2, 5)])));
        assert_eq!(add_memory(first.clone(), []), Some(first.clone()));
        // The normal driver of Windows does not tell it.
        let unknown = [(1, used(3)), (4, UsedGpuMemory::Unavailable)];
        assert_eq!(add_memory(first, unknown), None);
    }
}
