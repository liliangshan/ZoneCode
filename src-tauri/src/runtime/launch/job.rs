//! A private, unnamed Job for each CLI. No breakaway, PID lookup or thread scan.
use std::{
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, NTSTATUS},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED},
    },
};

// Child owns the process handle, not a primary thread handle. This export is
// not guaranteed by the SDK. Never search the filesystem or fall back to an
// unsuspended spawn if it is unavailable.
type ResumeProcess = unsafe extern "system" fn(HANDLE) -> NTSTATUS;

fn resolve_resume() -> io::Result<impl FnOnce(&Child) -> NTSTATUS> {
    // SAFETY: ntdll is mapped for the lifetime of the process. This is a
    // borrowed module handle, not an owned reference to release.
    let module = unsafe { GetModuleHandleW(windows_sys::w!("ntdll.dll")) };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both the module and the fixed, NUL-terminated export name are live.
    let address = unsafe { GetProcAddress(module, windows_sys::s!("NtResumeProcess")) }
        .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: only the exact export above has this system ABI. FARPROC has
    // already been checked for null; never cast or invoke an arbitrary symbol.
    let resume = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, ResumeProcess>(address)
    };
    // SAFETY: start calls this only after assigning this suspended child
    // to the private job. The borrow keeps the original handle alive.
    Ok(move |child: &Child| unsafe { resume(child.as_raw_handle()) })
}

pub(super) struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: null attributes create a non-inheritable handle; null name
        // creates a fresh job. No process outside the owner receives its handle.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: take sole ownership of the successful create result.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the class, pointer and byte size refer to the same live structure.
        if unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        // SAFETY: private job, assigned only the original CLI at creation.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn create_suspended(mut cmd: Command) -> io::Result<(Child, Job)> {
    let job = Job::new()?;
    let child = cmd
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .spawn()?;
    Ok((child, job))
}

fn assign(job: &Job, child: &Child) -> io::Result<()> {
    // SAFETY: both handles are live and owned here. Incompatible enclosing
    // jobs must fail closed, not run the child outside this private job.
    if unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn spawn(cmd: Command) -> io::Result<(Child, Job)> {
    super::suspended::start(resolve_resume, || create_suspended(cmd), assign)
}

#[cfg(test)]
mod tests;
