use crate::policy::authorize;
use crate::{CommandExecutor, CommandRequest, CommandResult};
use memhive_core::{MemHiveError, Result};
use std::env;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone, Copy)]
pub struct NativeExecutor;

impl CommandExecutor for NativeExecutor {
    fn execute(&self, request: &CommandRequest) -> Result<CommandResult> {
        authorize(request, &[])?;
        run_process(&request.executable, &request.args, request)
    }
}

#[derive(Debug, Clone)]
pub struct FastshExecutor {
    binary: PathBuf,
}

impl FastshExecutor {
    pub fn new(binary: PathBuf) -> Self {
        Self { binary }
    }
}

impl CommandExecutor for FastshExecutor {
    fn execute(&self, request: &CommandRequest) -> Result<CommandResult> {
        authorize(request, &[])?;
        if !self.binary.exists() {
            return NativeExecutor.execute(request);
        }
        let command = posix_command(&request.executable, &request.args);
        let timeout_ms = request.timeout.as_millis().to_string();
        let cwd = request.cwd.to_string_lossy().to_string();
        let args = vec![
            "run".to_string(),
            command,
            "--cwd".to_string(),
            cwd,
            "--timeout-ms".to_string(),
            timeout_ms,
            "-q".to_string(),
        ];
        match run_process(&self.binary.to_string_lossy(), &args, request) {
            Ok(result) => Ok(result),
            Err(MemHiveError::Execution(_)) => NativeExecutor.execute(request),
            Err(err) => Err(err),
        }
    }
}

pub fn find_fastsh() -> Option<PathBuf> {
    if let Ok(path) = env::var("MEMHIVE_FASTSH") {
        let candidate = PathBuf::from(path);
        if is_fastsh_binary(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(local) = dirs_local_fastsh() {
        if is_fastsh_binary(&local) {
            return Some(local);
        }
    }
    env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths).find_map(|dir| {
            let candidate = dir.join(if cfg!(windows) {
                "fastsh.exe"
            } else {
                "fastsh"
            });
            is_fastsh_binary(&candidate).then_some(candidate)
        })
    })
}

fn is_fastsh_binary(path: &Path) -> bool {
    path.is_file()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| {
                name.eq_ignore_ascii_case("fastsh") || name.eq_ignore_ascii_case("fastsh.exe")
            })
            .unwrap_or(false)
}

fn dirs_local_fastsh() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("fastsh").join("fastsh.exe"))
}

fn posix_command(executable: &str, args: &[String]) -> String {
    let mut parts = vec![quote_posix(executable)];
    parts.extend(args.iter().map(|arg| quote_posix(arg)));
    parts.join(" ")
}

fn quote_posix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn run_process(
    executable: &str,
    args: &[String],
    request: &CommandRequest,
) -> Result<CommandResult> {
    let started = Instant::now();
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear();
    for key in &request.env_allowlist {
        if let Ok(value) = env::var(key) {
            command.env(key, value);
        }
    }

    let mut child = command
        .spawn()
        .map_err(|err| MemHiveError::Execution(format!("failed to start {executable}: {err}")))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| MemHiveError::Execution("stdout pipe missing".to_string()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| MemHiveError::Execution("stderr pipe missing".to_string()))?;
    let max_output = request.max_output;
    let stdout_handle = thread::spawn(move || read_limited(&mut stdout, max_output));
    let stderr_handle = thread::spawn(move || read_limited(&mut stderr, max_output));

    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| MemHiveError::Execution(err.to_string()))?
        {
            break status;
        }
        if started.elapsed() > request.timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MemHiveError::Timeout(executable.to_string()));
        }
        thread::sleep(Duration::from_millis(15));
    };

    let (stdout, stdout_truncated) = stdout_handle
        .join()
        .map_err(|_| MemHiveError::Execution("stdout reader panicked".to_string()))??;
    let (stderr, stderr_truncated) = stderr_handle
        .join()
        .map_err(|_| MemHiveError::Execution("stderr reader panicked".to_string()))??;

    Ok(CommandResult {
        exit_code: status.code().unwrap_or(1),
        stdout,
        stderr,
        duration_ms: started.elapsed().as_millis(),
        truncated: stdout_truncated || stderr_truncated,
    })
}

fn read_limited(reader: &mut impl Read, max_output: usize) -> Result<(String, bool)> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 8192];
    let mut truncated = false;
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        if buf.len() < max_output {
            let remaining = max_output - buf.len();
            buf.extend_from_slice(&chunk[..read.min(remaining)]);
            if read > remaining {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{default_env_allowlist, CommandRequest};
    use std::time::Duration;

    #[test]
    fn rejects_disallowed_executable() {
        let request = CommandRequest {
            executable: "powershell".to_string(),
            args: vec!["-Command".to_string(), "Get-Date".to_string()],
            cwd: env::temp_dir(),
            timeout: Duration::from_secs(2),
            max_output: 1024,
            env_allowlist: default_env_allowlist(),
        };
        let err = NativeExecutor.execute(&request).unwrap_err();
        assert!(matches!(err, MemHiveError::DisallowedCommand(_)));
    }

    #[test]
    fn native_git_version_runs_when_git_exists() {
        let request = CommandRequest {
            executable: "git".to_string(),
            args: vec!["--version".to_string()],
            cwd: env::temp_dir(),
            timeout: Duration::from_secs(10),
            max_output: 4096,
            env_allowlist: default_env_allowlist(),
        };
        let result = NativeExecutor.execute(&request).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.to_lowercase().contains("git"));
    }
}
