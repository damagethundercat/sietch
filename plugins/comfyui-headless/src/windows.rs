//! Keep a handle to each inference tree in case taskkill cannot enumerate processes.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr::null,
};

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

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
