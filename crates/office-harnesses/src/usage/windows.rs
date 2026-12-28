//! The numbers of Windows. A family is a job object, so it also counts the children that ended.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::{Arc, Weak};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, FILETIME, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECTINFOCLASS,
    JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList, QueryInformationJobObject,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::{CpuTime, FamilyUse, Memory};

/// A list of process IDs starts with two numbers of 32 bits.
const LIST_HEAD: usize = 8 / size_of::<usize>();
const LIST_START: usize = 64;
const LIST_LIMIT: usize = 64 * 1024;

/// The job stays open only as long as its process, because its last handle ends all processes.
#[derive(Clone, Debug)]
pub struct Family(Weak<OwnedHandle>);

#[derive(Debug, Default)]
pub struct Reading {
    pub cpu: Option<CpuTime>,
    pub memory: Option<Memory>,
}

fn number(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn cpu() -> Option<CpuTime> {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    // SAFETY: the three times are valid during the call.
    if unsafe { GetSystemTimes(&raw mut idle, &raw mut kernel, &raw mut user) } == 0 {
        return None;
    }
    // The time of the kernel has the idle time.
    let total = number(kernel) + number(user);
    Some(CpuTime {
        busy: total.saturating_sub(number(idle)),
        total,
    })
}

fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: the status is valid during the call, and it has its size.
    if unsafe { GlobalMemoryStatusEx(&raw mut status) } == 0 {
        return None;
    }
    Some(Memory {
        used: status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
        total: status.ullTotalPhys,
    })
}

/// # Safety
/// The pointer must be valid for writes of `size` bytes, and `class` must fit the data.
unsafe fn query(
    job: &OwnedHandle,
    class: JOBOBJECTINFOCLASS,
    data: *mut c_void,
    size: usize,
) -> io::Result<()> {
    let handle = job.as_raw_handle();
    // SAFETY: the caller gives a valid pointer, and the job stays open during the call.
    let result = unsafe { QueryInformationJobObject(handle, class, data, size as u32, null_mut()) };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn time(job: &OwnedHandle) -> Option<u64> {
    let mut times = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    let size = size_of_val(&times);
    let data = (&raw mut times).cast();
    // SAFETY: the data has the type of the class.
    unsafe { query(job, JobObjectBasicAccountingInformation, data, size) }.ok()?;
    Some(
        (times.TotalUserTime + times.TotalKernelTime)
            .max(0)
            .unsigned_abs(),
    )
}

fn processes(job: &OwnedHandle) -> Option<Vec<u32>> {
    let mut length = LIST_START;
    loop {
        // JOBOBJECT_BASIC_PROCESS_ID_LIST: two numbers of 32 bits, then the IDs with the size of a pointer.
        let mut list = vec![0_usize; length];
        let size = size_of_val(list.as_slice());
        let data = list.as_mut_ptr().cast();
        // SAFETY: the list is valid for its size, and it has the alignment of the class.
        match unsafe { query(job, JobObjectBasicProcessIdList, data, size) } {
            Ok(()) => {
                let ids = list[LIST_HEAD..].iter().take_while(|id| **id != 0);
                return Some(ids.filter_map(|id| u32::try_from(*id).ok()).collect());
            }
            Err(error)
                if error.raw_os_error() == Some(ERROR_MORE_DATA as i32) && length < LIST_LIMIT =>
            {
                length *= 2;
            }
            Err(_) => return None,
        }
    }
}

fn memory_of(process: u32) -> Option<u64> {
    // SAFETY: the call has no pointers.
    let handle: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: the handle is valid, and nothing else closes it.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of_val(&counters) as u32;
    // SAFETY: the counters are valid for their size, and the process stays open during the call.
    let result =
        unsafe { K32GetProcessMemoryInfo(handle.as_raw_handle(), &raw mut counters, size) };
    (result != 0).then_some(counters.WorkingSetSize as u64)
}

impl Family {
    pub(crate) fn new(job: &Arc<OwnedHandle>) -> Self {
        Self(Arc::downgrade(job))
    }
}

impl Reading {
    pub fn take() -> Self {
        Self {
            cpu: cpu(),
            memory: memory(),
        }
    }

    /// The numbers of now, not of the time of the reading. `None` if the process ended.
    pub fn family(&self, family: &Family) -> Option<FamilyUse> {
        let job = family.0.upgrade()?;
        let time = time(&job)?;
        let list = processes(&job);
        let mut partial = list.is_none();
        let processes = list.unwrap_or_default();
        let memory = processes.iter().map(|id| {
            memory_of(*id).unwrap_or_else(|| {
                partial = true;
                0
            })
        });
        let memory = memory.sum();
        Some(FamilyUse {
            time,
            memory,
            processes,
            partial,
        })
    }
}
