//! Keep a handle to each inference tree in case taskkill cannot enumerate processes.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    process::Child,
    ptr::null,
};

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *const (), name: *const u16) -> RawHandle;
    fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
    fn TerminateJobObject(job: RawHandle, code: u32) -> i32;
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
