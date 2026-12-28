//! A job object of Windows: all processes that the first one starts are in it too.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Arc;

use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

use crate::usage::Family;

/// The exit code of a process after the end of its job. It is the code of Ctrl+C.
const STOP_CODE: u32 = 0xc000_013a;
const RESUME_FAILED: u32 = u32::MAX;

/// The system ends all processes of the job when this handle closes, also after a crash of the office.
#[derive(Debug)]
pub struct Group(Arc<OwnedHandle>);

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Take a handle that a Windows function gave.
fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid, and nothing else closes it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Call it before the start. The process waits until it is in the job, so it cannot start another one outside.
pub fn prepare(command: &mut Command) {
    command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
}

/// Continue a process that waits since its start. It has one thread.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: the call has no pointers.
    let threads = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..THREADENTRY32::default()
    };
    // SAFETY: the entry is valid during each call, and it has its size.
    check(unsafe { Thread32First(threads.as_raw_handle(), &raw mut entry) })?;
    while entry.th32OwnerProcessID != process {
        // SAFETY: as above.
        check(unsafe { Thread32Next(threads.as_raw_handle(), &raw mut entry) })?;
    }
    // SAFETY: the calls have no pointers, and the thread stays open during the second one.
    let result = unsafe {
        let thread = own(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))?;
        ResumeThread(thread.as_raw_handle())
    };
    if result == RESUME_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Group {
    /// Call it directly after the start. After an error the caller drops the child, and that ends it.
    pub fn start(child: &Child) -> io::Result<Self> {
        // SAFETY: a job needs no name and no attributes.
        let job = own(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the limits have the type that the third argument names.
        check(unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        })?;
        let process = child.raw_handle().unwrap_or(null_mut());
        // SAFETY: the call has no pointers, and the child keeps its handle open.
        check(unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) })?;
        resume(child.id().unwrap_or_default())?;
        Ok(Self(Arc::new(job)))
    }

    /// The end of the input is the only request that a process without a console gets.
    pub fn ask_to_end(&self) {}

    pub fn kill(&self) {
        // The only possible error is a job without processes.
        // SAFETY: the job stays open during the call.
        let _ = unsafe { TerminateJobObject(self.0.as_raw_handle(), STOP_CODE) };
    }

    #[allow(clippy::unnecessary_wraps, reason = "Unix can fail here")]
    pub fn family(&self) -> Option<Family> {
        Some(Family::new(&self.0))
    }

    /// The handle of a job never means another job.
    pub fn release(&mut self) {}

    pub fn has_exited(&self, child: &mut Child) -> bool {
        // The child keeps its handle, so its ID stays in use.
        !matches!(child.try_wait(), Ok(None))
    }
}
