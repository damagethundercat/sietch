//! Keep a handle to each inference tree in case taskkill cannot enumerate processes.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr::null,
    sync::{Mutex, MutexGuard},
};

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

use windows_sys::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
};

// The child inherits this process-wide setting at creation.
pub struct ErrorModeGuard {
    previous: u32,
    _lock: MutexGuard<'static, ()>,
}

impl ErrorModeGuard {
    pub fn suppress_dialogs() -> Self {
        static LOCK: Mutex<()> = Mutex::new(());
        let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialize changes through restoration in Drop.
        let previous = unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        Self {
            previous,
            _lock: lock,
        }
    }
}

impl Drop for ErrorModeGuard {
    fn drop(&mut self) {
        // SAFETY: the guard still holds the process-wide lock.
        unsafe { SetErrorMode(self.previous) };
    }
}

#[test]
fn restores_error_mode() {
    use windows_sys::Win32::System::Diagnostics::Debug::GetErrorMode;
    let guard = ErrorModeGuard::suppress_dialogs();
    let previous = guard.previous;
    let flags = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX;
    assert_eq!(unsafe { GetErrorMode() } & flags, flags);
    drop(guard);
    assert_eq!(unsafe { GetErrorMode() }, previous);
}

pub struct Job(OwnedHandle);

impl Job {
    pub fn attach(child: &Child) -> Option<Self> {
        // SAFETY: anonymous job with default security. A non-null return transfers
        // one owned handle. Both handles stay live throughout assignment.
        unsafe {
            let raw = CreateJobObjectW(null(), null());
            if raw.is_null() {
                return None;
            }
            let job = OwnedHandle::from_raw_handle(raw);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == 0
            {
                return None;
            }
            (AssignProcessToJobObject(raw, child.as_raw_handle()) != 0).then_some(Self(job))
        }
    }

    pub fn terminate(&self) {
        // SAFETY: self owns the live handle to this child's private job.
        unsafe {
            TerminateJobObject(self.0.as_raw_handle(), 1);
        }
    }
}
