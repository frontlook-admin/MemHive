//! Command execution abstraction with a native fallback and optional fastsh adapter.

mod native;
mod policy;

pub use native::{find_fastsh, FastshExecutor, NativeExecutor};
pub use policy::{authorize, is_allowed_executable, ALLOWED_EXECUTABLES};

use memhive_core::Result;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CommandRequest {
    pub executable: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub max_output: usize,
    pub env_allowlist: Vec<String>,
}

impl CommandRequest {
    pub fn git(cwd: PathBuf, args: Vec<String>) -> Self {
        Self {
            executable: "git".to_string(),
            args,
            cwd,
            timeout: Duration::from_secs(30),
            max_output: 1024 * 1024,
            env_allowlist: default_env_allowlist(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CommandResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u128,
    pub truncated: bool,
}

pub trait CommandExecutor {
    fn execute(&self, request: &CommandRequest) -> Result<CommandResult>;
}

pub fn default_env_allowlist() -> Vec<String> {
    [
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "SYSTEMDRIVE",
        "COMSPEC",
        "WINDIR",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "TEMP",
        "TMP",
        "HOME",
        "LANG",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Prefer fastsh when it is enabled and present. Otherwise use native execution.
pub fn preferred_executor(fastsh_enabled: bool) -> Box<dyn CommandExecutor> {
    if fastsh_enabled {
        if let Some(path) = find_fastsh() {
            return Box::new(FastshExecutor::new(path));
        }
    }
    Box::new(NativeExecutor)
}
