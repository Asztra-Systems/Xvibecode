//! Processes that are ended together.

use std::io;
use std::process::Child;

/// What becomes of the processes of a family that still run when it is dropped or when this program ends, however it
/// does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leftover {
    /// They end as well, like a compiler or a server that works for this program alone.
    End,
    /// They go on until they are done, like one that would leave the files of the user half changed.
    Finish,
}

/// A process and all that it starts, which can end together.
#[cfg(windows)]
pub struct Family(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
#[allow(unsafe_code)]
impl Family {
    pub fn new(leftover: Leftover) -> io::Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: Both arguments may be null. A handle that is not null is ours alone.
        let family = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            Self(OwnedHandle::from_raw_handle(job))
        };
        if leftover == Leftover::Finish {
            return Ok(family);
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let (size, limits) = (size_of_val(&limits) as u32, std::ptr::from_ref(&limits).cast());
        // SAFETY: The handle is open, and the size is that of the structure.
        let is_set = unsafe {
            SetInformationJobObject(family.0.as_raw_handle(), JobObjectExtendedLimitInformation, limits, size)
        };
        if is_set == 0 { Err(io::Error::last_os_error()) } else { Ok(family) }
    }

    /// Take a process in. What it starts from then on belongs to the family too.
    pub fn adopt(&self, child: &Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        // SAFETY: Both handles are open.
        let is_done = unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) };
        if is_done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// End all of them, without waiting until they have. This is for the thread of a window.
    pub fn stop(&self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: The handle is open. This is only about processes that were taken in.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    /// End all of them now, and wait until none runs any more, but no longer than about two seconds. Windows can take a
    /// moment more to close the files they had open, so whoever needs one goes about it [`patiently`](crate::patiently).
    pub fn end(&self) {
        self.stop();
        for _ in 0..400 {
            if self.count() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn count(&self) -> u32 {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, QueryInformationJobObject,
        };
        let mut count = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let (size, to) = (size_of_val(&count) as u32, std::ptr::from_mut(&mut count).cast());
        let (job, what) = (self.0.as_raw_handle(), JobObjectBasicAccountingInformation);
        // SAFETY: The handle is open, and the size is that of the structure. The last argument may be null.
        unsafe { QueryInformationJobObject(job, what, to, size, std::ptr::null_mut()) };
        count.ActiveProcesses
    }
}

/// Other systems end only the process itself, and only when asked to.
#[cfg(not(windows))]
#[derive(Default)]
pub struct Family(std::sync::atomic::AtomicU32);

#[cfg(not(windows))]
impl Family {
    pub fn new(_: Leftover) -> io::Result<Self> {
        Ok(Self::default())
    }

    pub fn adopt(&self, child: &Child) -> io::Result<()> {
        self.0.store(child.id(), std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    pub fn stop(&self) {
        let id = self.0.load(std::sync::atomic::Ordering::Relaxed);
        if id != 0 {
            let _ = std::process::Command::new("kill").arg(id.to_string()).status();
        }
    }

    pub fn end(&self) {
        self.stop();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::patiently;
    use std::fs::{self, File};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// One process that starts another, which has `said` open for about this many seconds. Nobody can rename it then.
    fn start(family: &Family, seconds: u32, said: &Path) -> Child {
        const READ_AND_WRITE: u32 = 3;
        let ping = format!("ping -n {} 127.0.0.1", seconds + 1);
        let mut command = Command::new("cmd");
        let to = File::options().write(true).create_new(true).share_mode(READ_AND_WRITE).open(said).unwrap();
        command.args(["/c", &ping]).stdin(Stdio::null()).stdout(to);
        let child = command.spawn().unwrap();
        family.adopt(&child).unwrap();
        // The second one runs once it has said something.
        let since = Instant::now();
        while fs::metadata(said).unwrap().len() == 0 && since.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
        child
    }

    #[test]
    fn a_family_ends_with_its_owner_only_if_that_was_chosen() {
        let folder = tempfile::tempdir().unwrap();
        let (ends, finishes) = (Family::new(Leftover::End).unwrap(), Family::new(Leftover::Finish).unwrap());
        let mut ending = start(&ends, 60, &folder.path().join("ends"));
        let mut finishing = start(&finishes, 2, &folder.path().join("finishes"));
        let since = Instant::now();
        drop((ends, finishes));
        ending.wait().unwrap();
        assert!(since.elapsed() < Duration::from_secs(30), "it did not wait for the end of its work");
        assert!(finishing.wait().unwrap().success(), "it came to the end of its work");
        patiently(|| fs::remove_file(folder.path().join("ends"))).unwrap();
    }

    #[test]
    fn ending_a_family_waits_for_all_that_was_started() {
        for leftover in [Leftover::End, Leftover::Finish] {
            let folder = tempfile::tempdir().unwrap();
            let said = folder.path().join("said");
            let family = Family::new(leftover).unwrap();
            let mut child = start(&family, 60, &said);
            assert!(fs::rename(&said, folder.path().join("free")).is_err());
            family.end();
            assert_eq!(family.count(), 0);
            patiently(|| fs::rename(&said, folder.path().join("free"))).unwrap();
            assert!(!child.wait().unwrap().success());
        }
    }
}
