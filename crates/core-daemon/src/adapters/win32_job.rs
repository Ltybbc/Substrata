//! Windows Job Object wrapper ensuring managed child processes terminate automatically
//! when the daemon exits or crashes (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).

use anyhow::Context;
use std::mem::size_of;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

pub struct WindowsJobObject {
    handle: HANDLE,
}

unsafe impl Send for WindowsJobObject {}
unsafe impl Sync for WindowsJobObject {}

impl WindowsJobObject {
    /// Creates an anonymous Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    pub fn new() -> anyhow::Result<Self> {
        // SAFETY: `CreateJobObjectW(None, None)` creates a new unnamed job object.
        let handle = unsafe { CreateJobObjectW(None, None) }.context("CreateJobObjectW failed")?;

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        // SAFETY: `info` is properly initialized and sized for `JobObjectExtendedLimitInformation`.
        unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .context("SetInformationJobObject failed")?;

        Ok(Self { handle })
    }

    /// Assigns a child process by PID to this Job Object.
    pub fn assign_pid(&self, pid: u32) -> anyhow::Result<()> {
        // SAFETY: Opens child process handle with minimal rights required by `AssignProcessToJobObject`.
        let proc_handle =
            unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }
                .context("OpenProcess failed")?;
        let res = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
        res.context("AssignProcessToJobObject failed")?;
        Ok(())
    }
}

impl Drop for WindowsJobObject {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}
