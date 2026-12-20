use crate::CommandRequest;
use memhive_core::{MemHiveError, Result};
use std::path::{Path, PathBuf};

pub const ALLOWED_EXECUTABLES: &[&str] = &["git", "git.exe"];

pub fn is_allowed_executable(executable: &str) -> bool {
    let name = Path::new(executable)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(executable);
    ALLOWED_EXECUTABLES
        .iter()
        .any(|allowed| name.eq_ignore_ascii_case(allowed))
}

pub fn authorize(request: &CommandRequest, authorised_roots: &[PathBuf]) -> Result<()> {
    if !is_allowed_executable(&request.executable) {
        return Err(MemHiveError::DisallowedCommand(request.executable.clone()));
    }
    if request.args.iter().any(|arg| arg.contains('\0')) {
        return Err(MemHiveError::DisallowedCommand(
            "argument contains a NUL byte".to_string(),
        ));
    }
    if request.cwd.as_os_str().is_empty() {
        return Err(MemHiveError::msg("working directory is required"));
    }
    if !authorised_roots.is_empty() && !cwd_is_authorised(&request.cwd, authorised_roots) {
        return Err(MemHiveError::PathEscape(request.cwd.clone()));
    }
    if request
        .args
        .iter()
        .any(|arg| arg == "-A" || arg == "--all" || arg == ".")
        && request.args.iter().any(|arg| arg == "add")
    {
        return Err(MemHiveError::DisallowedCommand(
            "unrestricted git add is not allowed".to_string(),
        ));
    }
    if request.args.iter().any(|arg| arg == "push") {
        return Err(MemHiveError::DisallowedCommand(
            "git push is not allowed from automated execution".to_string(),
        ));
    }
    if request.args.iter().any(|arg| arg == "reset")
        && request
            .args
            .iter()
            .any(|arg| arg == "--hard" || arg == "--merge")
    {
        return Err(MemHiveError::DisallowedCommand(
            "destructive git reset is not allowed".to_string(),
        ));
    }
    Ok(())
}

fn cwd_is_authorised(cwd: &Path, roots: &[PathBuf]) -> bool {
    let cwd_norm = normalize(cwd);
    roots.iter().any(|root| {
        let root_norm = normalize(root);
        cwd_norm == root_norm || cwd_norm.starts_with(&(root_norm + "\\"))
    })
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
