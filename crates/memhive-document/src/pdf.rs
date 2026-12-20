use memhive_core::{MemHiveError, Result};
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(any(windows, target_os = "linux"))]
const MEMORY_BYTES: usize = 512 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(15);
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESULT_BYTES: u64 = 26 * 1024 * 1024;
const START: u8 = 1;

pub(crate) fn extract_pages(bytes: &[u8]) -> Result<Vec<String>> {
    let mut input = tempfile::NamedTempFile::new()?;
    input.write_all(bytes)?;
    input.flush()?;
    let mut output = tempfile::tempfile()?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("__pdf-worker")
        .arg(input.path())
        .stdout(output.try_clone()?);
    run_worker(command, TIME_LIMIT)?;
    if output.metadata()?.len() > MAX_RESULT_BYTES {
        return Err(MemHiveError::msg(
            "PDF extraction output exceeds size limit",
        ));
    }
    output.rewind()?;
    let result: std::result::Result<Vec<String>, String> = serde_json::from_reader(output)?;
    result.map_err(MemHiveError::msg)
}

fn run_worker(mut command: Command, timeout: Duration) -> Result<()> {
    command.stdin(Stdio::piped()).stderr(Stdio::null());
    limits::before_spawn(&mut command)?;
    let started = Instant::now();
    let mut child = command.spawn()?;
    let result = wait_for_worker(&mut child, started, timeout);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn wait_for_worker(child: &mut Child, started: Instant, timeout: Duration) -> Result<()> {
    #[cfg(windows)]
    let _memory_limit = limits::attach(child)?;
    #[cfg(not(windows))]
    limits::attach(child)?;
    let mut start = child
        .stdin
        .take()
        .ok_or_else(|| MemHiveError::msg("PDF worker pipe unavailable"))?;
    start.write_all(&[START])?;
    drop(start);
    loop {
        if started.elapsed() >= timeout {
            return Err(MemHiveError::Timeout("PDF extraction".to_string()));
        }
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(MemHiveError::msg(
                    "PDF extraction worker failed or reached its memory limit",
                ))
            };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn worker(input: &Path) -> Result<()> {
    let mut start = [0];
    std::io::stdin().read_exact(&mut start)?;
    if start != [START] {
        return Err(MemHiveError::msg("invalid PDF worker request"));
    }
    limits::verify_worker()?;
    let result = super::read_source(input)
        .and_then(|bytes| read_pages(&bytes))
        .map_err(|err| err.to_string());
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, &result)?;
    output.flush()?;
    Ok(())
}

pub(crate) fn read_pages(bytes: &[u8]) -> Result<Vec<String>> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
        .map_err(|err| MemHiveError::msg(format!("malformed PDF: {err}")))?;
    if pages.len() > 10_000 || pages.iter().map(String::len).sum::<usize>() > MAX_TEXT_BYTES {
        return Err(MemHiveError::msg(
            "PDF extraction output exceeds page or text limit",
        ));
    }
    Ok(pages)
}

#[cfg(windows)]
mod limits {
    use super::MEMORY_BYTES;
    use memhive_core::Result;
    use std::io::Error;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    pub fn before_spawn(command: &mut Command) -> Result<()> {
        command.creation_flags(CREATE_NO_WINDOW);
        Ok(())
    }

    pub fn attach(child: &Child) -> Result<OwnedHandle> {
        // The worker waits for its start byte, so it cannot parse before assignment.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(Error::last_os_error().into());
        }
        // The newly created, unnamed job stays open until the worker exits.
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            ProcessMemoryLimit: MEMORY_BYTES,
            ..Default::default()
        };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 1;
        // Both handles remain valid throughout the calls. The OS copies the limits.
        let configured = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            return Err(Error::last_os_error().into());
        }
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(Error::last_os_error().into());
        }
        Ok(job)
    }

    pub fn verify_worker() -> Result<()> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // A null job handle queries the job of the calling process.
        let queried = unsafe {
            QueryInformationJobObject(
                std::ptr::null_mut(),
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        if queried == 0
            || info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_PROCESS_MEMORY == 0
            || !(1..=MEMORY_BYTES).contains(&info.ProcessMemoryLimit)
        {
            return Err(memhive_core::MemHiveError::msg(
                "PDF worker requires a Windows job memory limit",
            ));
        }
        Ok(())
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;

    fn test_worker(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "pdf::tests::worker_fixture"])
            .env("MEMHIVE_TEST_PDF_WORKER", mode)
            .stdout(Stdio::null());
        command
    }

    #[test]
    fn worker_fixture() {
        let Ok(mode) = std::env::var("MEMHIVE_TEST_PDF_WORKER") else {
            return;
        };
        let mut start = [0];
        std::io::stdin().read_exact(&mut start).unwrap();
        assert_eq!(start, [START]);
        limits::verify_worker().unwrap();
        if mode == "memory" {
            assert!(Vec::<u8>::new()
                .try_reserve_exact(MEMORY_BYTES + 1)
                .is_err());
        } else {
            std::thread::sleep(Duration::from_secs(10));
        }
    }

    #[test]
    fn worker_memory_limit_rejects_large_allocation() {
        run_worker(test_worker("memory"), Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn worker_is_killed_and_reaped_on_timeout() {
        let started = Instant::now();
        let result = run_worker(test_worker("timeout"), Duration::from_millis(300));
        assert!(matches!(result, Err(MemHiveError::Timeout(_))));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(target_os = "linux")]
mod limits {
    use super::MEMORY_BYTES;
    use memhive_core::{MemHiveError, Result};
    use std::io::Error;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub fn before_spawn(command: &mut Command) -> Result<()> {
        // This hook only issues an async-signal-safe system call before exec.
        unsafe {
            command.pre_exec(|| {
                let limit = libc::rlimit {
                    rlim_cur: MEMORY_BYTES as _,
                    rlim_max: MEMORY_BYTES as _,
                };
                if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                    return Err(Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(())
    }

    pub fn attach(_: &Child) -> Result<()> {
        Ok(())
    }

    pub fn verify_worker() -> Result<()> {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // The kernel fills the allocated rlimit and the limit is inherited across exec.
        if unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut limit) } != 0
            || limit.rlim_max > MEMORY_BYTES as libc::rlim_t
        {
            return Err(MemHiveError::msg(
                "PDF worker requires a Linux address-space limit",
            ));
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod limits {
    use memhive_core::{MemHiveError, Result};
    use std::process::{Child, Command};

    pub fn before_spawn(_: &mut Command) -> Result<()> {
        verify_worker()
    }
    pub fn attach(_: &Child) -> Result<()> {
        verify_worker()
    }
    pub fn verify_worker() -> Result<()> {
        Err(MemHiveError::msg(
            "PDF extraction requires OS-enforced worker memory limits",
        ))
    }
}
