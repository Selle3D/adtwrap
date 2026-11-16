//! A Windows job around a helper process: the process and everything it starts can be
//! stopped as one, and none of it outlives adtwrap.

use std::io;
use std::process::Child;

/// The job a helper process was put in. Windows ends every process in it when the job is
/// dropped, and when adtwrap itself ends, however that happens.
pub struct Job {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
}

impl Job {
    /// Puts `child` in a job of its own; what it starts from then on belongs to the job
    /// too, wherever in the process tree it ends up.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    pub fn around(child: &Child) -> io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        use windows::core::PCWSTR;

        // SAFETY: no security attributes and no name; the handle returned is owned by the
        // `Job`, which closes it when dropped.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io::Error::other)?;
        let job = Self { handle };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` is the structure this information class takes, it lives until
        // the call returns, and its size is passed with it.
        unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                    .expect("the structure is small"),
            )
        }
        .map_err(io::Error::other)?;
        // SAFETY: `child` keeps its process handle open for as long as it is borrowed.
        unsafe { AssignProcessToJobObject(job.handle, HANDLE(child.as_raw_handle())) }
            .map_err(io::Error::other)?;
        Ok(job)
    }

    /// There are no jobs to put `child` in on this platform.
    #[cfg(not(windows))]
    pub fn around(_child: &Child) -> io::Result<Self> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    /// Ends every process in the job now.
    #[allow(unsafe_code)]
    pub fn kill(&self) {
        // SAFETY: the handle is open for as long as the `Job` lives.
        #[cfg(windows)]
        let _ = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(self.handle, 1) };
    }
}

impl Drop for Job {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateJobObjectW` and is closed only here.
        #[cfg(windows)]
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.handle) };
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// Whether a process with this id is still running, as `tasklist` sees it.
    fn running(pid: &str) -> bool {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        let out = Command::new(std::path::Path::new(&root).join(r"System32\tasklist.exe"))
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist runs");
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    }

    #[test]
    fn killing_the_job_ends_what_the_process_started() {
        ends_what_the_process_started(|job| job.kill());
    }

    /// Dropping the job is what happens to it when adtwrap ends.
    #[test]
    fn dropping_the_job_ends_what_the_process_started() {
        ends_what_the_process_started(drop);
    }

    fn ends_what_the_process_started(stop: impl FnOnce(Job)) {
        // PowerShell starts a second PowerShell, says its id and waits; the second one is
        // what `Child::kill` alone would leave running.
        let mut child = crate::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$p = Start-Process -PassThru -WindowStyle Hidden \
                 -FilePath $PSHOME\\powershell.exe \
                 -ArgumentList '-NoProfile','-Command','Start-Sleep 120'; \
                 $p.Id; Start-Sleep 120",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("powershell starts");
        let job = Job::around(&child).expect("a job for the process");
        let mut line = String::new();
        io::BufRead::read_line(
            &mut io::BufReader::new(child.stdout.take().expect("piped")),
            &mut line,
        )
        .expect("the id of the second process");
        let grandchild = line.trim().to_string();
        assert!(running(&grandchild), "the second process runs: {line:?}");

        stop(job);
        let _ = child.wait();
        let until = Instant::now() + Duration::from_secs(10);
        while running(&grandchild) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!running(&grandchild), "the second process was ended");
    }
}
