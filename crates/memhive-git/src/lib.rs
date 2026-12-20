//! Git repository management with exact-file staging and no automatic push.

use memhive_core::{MemHiveError, Result};
use memhive_executor::{CommandExecutor, CommandRequest, NativeExecutor};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatus {
    pub porcelain: String,
    pub staged: Vec<String>,
    pub unstaged: Vec<String>,
}

pub trait GitWorkflow {
    fn init_if_needed(&self, root: &Path) -> Result<()>;
    fn status(&self, root: &Path) -> Result<GitStatus>;
    fn commit_paths(&self, root: &Path, paths: &[PathBuf], message: &str) -> Result<String>;
    fn identity(&self, workspace: &Path) -> Result<Option<String>>;
}

pub struct GitRepo<E: CommandExecutor> {
    executor: E,
}

impl GitRepo<NativeExecutor> {
    pub fn native() -> Self {
        Self {
            executor: NativeExecutor,
        }
    }
}

impl<E: CommandExecutor> GitRepo<E> {
    pub fn new(executor: E) -> Self {
        Self { executor }
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Result<memhive_executor::CommandResult> {
        let request = CommandRequest::git(
            cwd.to_path_buf(),
            args.iter().map(|value| (*value).to_string()).collect(),
        );
        self.executor.execute(&request)
    }

    fn git_ok(&self, cwd: &Path, args: &[&str]) -> Result<String> {
        let result = self.git(cwd, args)?;
        if result.truncated {
            return Err(MemHiveError::Git(
                "git output was truncated; refusing to continue".to_string(),
            ));
        }
        if result.exit_code != 0 {
            return Err(MemHiveError::Git(result.stderr.trim().to_string()));
        }
        Ok(result.stdout)
    }
}

impl<E: CommandExecutor> GitWorkflow for GitRepo<E> {
    fn init_if_needed(&self, root: &Path) -> Result<()> {
        if root.join(".git").exists() {
            return Ok(());
        }
        self.git_ok(root, &["init", "-b", "main"])?;
        Ok(())
    }

    fn status(&self, root: &Path) -> Result<GitStatus> {
        if !root.join(".git").exists() {
            return Err(MemHiveError::Git(
                "knowledge root is not a Git repository".to_string(),
            ));
        }
        let porcelain = self.git_ok(root, &["status", "--porcelain"])?;
        let staged = names(&self.git_ok(root, &["diff", "--cached", "--name-only"])?);
        let unstaged = names(&self.git_ok(root, &["diff", "--name-only"])?);
        Ok(GitStatus {
            porcelain,
            staged,
            unstaged,
        })
    }

    fn commit_paths(&self, root: &Path, paths: &[PathBuf], message: &str) -> Result<String> {
        if paths.is_empty() {
            return Err(MemHiveError::Git(
                "no authorised files to commit".to_string(),
            ));
        }
        let status = self.status(root)?;
        let allowed = expand_commit_paths(root, paths)?;
        for staged in &status.staged {
            if !path_is_allowed(staged, &allowed) {
                return Err(MemHiveError::Git(format!(
                    "unrelated staged file preserved and commit refused: {staged}"
                )));
            }
        }
        for relative in &allowed {
            self.git_ok(root, &["add", "--", relative])?;
        }
        let staged_after = names(&self.git_ok(root, &["diff", "--cached", "--name-only"])?);
        for staged in &staged_after {
            if !path_is_allowed(staged, &allowed) {
                for relative in &allowed {
                    let _ = self.git(root, &["restore", "--staged", "--", relative]);
                }
                return Err(MemHiveError::Git(format!(
                    "refusing to commit unexpected staged file: {staged}"
                )));
            }
        }
        if staged_after.is_empty() {
            return Err(MemHiveError::Git("nothing to commit".to_string()));
        }
        self.git_ok(root, &["commit", "-m", message])?;
        Ok(self
            .git_ok(root, &["rev-parse", "HEAD"])?
            .trim()
            .to_string())
    }

    fn identity(&self, workspace: &Path) -> Result<Option<String>> {
        let toplevel = self.git(
            workspace,
            &["rev-parse", "--path-format=absolute", "--show-toplevel"],
        )?;
        if toplevel.exit_code != 0 {
            return Ok(None);
        }
        if !same_path(workspace, Path::new(toplevel.stdout.trim())) {
            return Ok(None);
        }
        let result = self.git(
            workspace,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        if result.exit_code != 0 {
            return Ok(None);
        }
        let common = result.stdout.trim();
        if common.is_empty() {
            return Ok(None);
        }
        Ok(Some(format!("git:{common}")))
    }
}

fn names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(normalize_git_path)
        .collect()
}

fn normalize_git_path(path: impl AsRef<Path>) -> String {
    path.as_ref()
        .to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = strip_verbatim(fs_canonicalize(left).unwrap_or_else(|_| left.to_path_buf()));
    let right = strip_verbatim(fs_canonicalize(right).unwrap_or_else(|_| right.to_path_buf()));
    normalize_git_path(&left).eq_ignore_ascii_case(&normalize_git_path(&right))
}

fn fs_canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

fn unquote_git_path(path: &str) -> String {
    path.trim_matches('"').replace("\\\"", "\"").to_string()
}

fn expand_commit_paths(root: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let mut allowed = Vec::new();
    for path in paths {
        let relative = path_relative(root, path)?;
        let absolute = root.join(&relative);
        if absolute.is_dir() {
            collect_files(root, &absolute, &mut allowed)?;
        } else if !allowed.iter().any(|item| item == &relative) {
            allowed.push(relative);
        }
    }
    Ok(allowed)
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<String>) -> Result<()> {
    for entry in std::fs::read_dir(dir).map_err(MemHiveError::from)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".git" || name == ".memhive" {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, files)?;
        } else {
            let relative = path_relative(root, &path)?;
            if !files.iter().any(|item| item == &relative) {
                files.push(relative);
            }
        }
    }
    Ok(())
}

fn path_is_allowed(staged: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|path| path == staged)
}

fn path_relative(root: &Path, path: &Path) -> Result<String> {
    let relative = if path.is_absolute() {
        path.strip_prefix(root)
            .map_err(|_| MemHiveError::PathEscape(path.to_path_buf()))?
    } else {
        path
    };
    if relative
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(MemHiveError::PathEscape(path.to_path_buf()));
    }
    Ok(normalize_git_path(relative))
}

pub fn knowledge_commit_candidates(root: &Path, porcelain: &str) -> Vec<PathBuf> {
    porcelain
        .lines()
        .filter_map(|line| {
            if line.len() < 4 {
                return None;
            }
            let path = unquote_git_path(line[3..].trim());
            let path = path.split(" -> ").last().unwrap_or(&path);
            let path = unquote_git_path(path);
            if path.starts_with(".memhive/") || path.starts_with(".git/") || path.ends_with(".db") {
                return None;
            }
            Some(root.join(path))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn refuses_commit_when_unrelated_file_is_staged() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::native();
        repo.init_if_needed(dir.path()).unwrap();
        fs::write(dir.path().join("keep.md"), "keep\n").unwrap();
        fs::write(dir.path().join("other.md"), "other\n").unwrap();
        repo.git_ok(dir.path(), &["add", "--", "other.md"]).unwrap();
        let err = repo
            .commit_paths(dir.path(), &[dir.path().join("keep.md")], "knowledge: test")
            .unwrap_err();
        assert!(matches!(err, MemHiveError::Git(_)));
        let staged = repo.status(dir.path()).unwrap();
        assert!(staged.staged.iter().any(|path| path == "other.md"));
    }

    #[test]
    fn commits_only_authorised_relative_files() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::native();
        repo.init_if_needed(dir.path()).unwrap();
        std::env::set_var("GIT_AUTHOR_NAME", "MemHive Test");
        std::env::set_var("GIT_AUTHOR_EMAIL", "memhive-test@example.invalid");
        std::env::set_var("GIT_COMMITTER_NAME", "MemHive Test");
        std::env::set_var("GIT_COMMITTER_EMAIL", "memhive-test@example.invalid");
        fs::write(dir.path().join("keep.md"), "keep\n").unwrap();
        let commit = repo
            .commit_paths(dir.path(), &[dir.path().join("keep.md")], "knowledge: test")
            .unwrap();
        assert_eq!(commit.len(), 40);
        let status = repo.status(dir.path()).unwrap();
        assert!(status.porcelain.trim().is_empty());
    }

    #[test]
    fn subdirectory_does_not_receive_repository_identity() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::native();
        repo.init_if_needed(dir.path()).unwrap();
        let nested = dir.path().join("apps").join("one");
        fs::create_dir_all(&nested).unwrap();
        assert!(repo.identity(dir.path()).unwrap().is_some());
        assert!(repo.identity(&nested).unwrap().is_none());
    }
}
