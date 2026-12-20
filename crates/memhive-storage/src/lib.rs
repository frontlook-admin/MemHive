//! Markdown persistence and safe filesystem operations.

use memhive_core::{MemHiveError, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const ROOT_GITIGNORE: &str = "\
.memhive/\n\
*.db\n\
*.db-journal\n\
";

/// Create the knowledge-root layout without overwriting existing Markdown.
pub fn initialise_root(root: &Path) -> Result<()> {
    fs::create_dir_all(root)?;
    for relative in [
        ".memhive/locks",
        ".memhive/recovery",
        ".memhive/logs",
        ".memhive/cache",
        "projects",
        "shared/standards",
        "shared/patterns",
        "shared/lessons",
        "personal",
        ".memhive/documents",
    ] {
        fs::create_dir_all(root.join(relative))?;
    }
    write_if_missing(&root.join(".gitignore"), ROOT_GITIGNORE)?;
    write_if_missing(
        &root.join("personal").join("preferences.md"),
        "# Personal preferences\n\nThese preferences never override project requirements.\n",
    )?;
    Ok(())
}

pub fn initialise_project(
    root: &Path,
    knowledge_path: &Path,
    display_name: &str,
) -> Result<PathBuf> {
    let project_dir = authorised_join(root, knowledge_path)?;
    fs::create_dir_all(&project_dir)?;
    for folder in [
        "architecture",
        "decisions",
        "requirements",
        "planning",
        "issues",
        "lessons",
        "archive",
    ] {
        fs::create_dir_all(project_dir.join(folder))?;
    }
    write_if_missing(
        &project_dir.join("CURRENT.md"),
        "# Current\n\nNo governing topics yet.\n",
    )?;
    write_if_missing(
        &project_dir.join("HANDBOOK.md"),
        &format!(
            "# {display_name}\n\nMarkdown in this folder is the authoritative knowledge for this project.\n"
        ),
    )?;
    Ok(project_dir)
}

pub fn authorised_join(root: &Path, relative: &Path) -> Result<PathBuf> {
    if relative.is_absolute() {
        return Err(MemHiveError::PathEscape(relative.to_path_buf()));
    }
    if relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::Prefix(_)
                | std::path::Component::RootDir
        )
    }) {
        return Err(MemHiveError::PathEscape(relative.to_path_buf()));
    }
    let joined = root.join(relative);
    ensure_within_root(root, &joined)?;
    Ok(joined)
}

pub fn ensure_within_root(root: &Path, path: &Path) -> Result<()> {
    let root_norm = normalize(root);
    let path_norm = normalize(path);
    if path_norm != root_norm && !path_norm.starts_with(&(root_norm.clone() + "\\")) {
        return Err(MemHiveError::PathEscape(path.to_path_buf()));
    }
    if let (Ok(root_real), Ok(path_real)) = (canonicalize_existing(root), real_path(path)) {
        let root_real = normalize(&root_real);
        let path_real = normalize(&path_real);
        if path_real != root_real && !path_real.starts_with(&(root_real + "\\")) {
            return Err(MemHiveError::PathEscape(path.to_path_buf()));
        }
    }
    Ok(())
}

pub fn contains_secret(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    [
        "-----begin private key-----",
        "-----begin rsa private key-----",
        "aws_secret_access_key",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
}

pub fn list_markdown(root: &Path) -> Result<Vec<PathBuf>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let walker = walkdir::WalkDir::new(root)
        .follow_root_links(false)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            name != ".git" && name != ".memhive"
        });
    for entry in walker {
        let entry = entry.map_err(|err| MemHiveError::msg(err.to_string()))?;
        if entry.file_type().is_symlink() {
            continue;
        }
        let path = entry.path();
        if entry.file_type().is_file()
            && path.extension().and_then(|ext| ext.to_str()) == Some("md")
        {
            ensure_within_root(root, path)?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| MemHiveError::PathEscape(path.to_path_buf()))?;
            files.push(relative.to_path_buf());
        }
    }
    files.sort();
    Ok(files)
}

pub fn lock_project(project_dir: &Path) -> Result<fs::File> {
    let path = authorised_join(project_dir, Path::new(".memhive/write.lock"))?;
    fs::create_dir_all(project_dir.join(".memhive"))?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = unique_temp_path(path);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }
    replace_file(&tmp, path)?;
    Ok(())
}

pub fn write_markdown(path: &Path, contents: &str) -> Result<()> {
    if contains_secret(contents) {
        return Err(MemHiveError::msg(
            "refusing to persist Markdown that appears to contain a secret",
        ));
    }
    write_atomic(path, contents)
}

fn write_if_missing(path: &Path, contents: &str) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    write_atomic(path, contents)
}

fn unique_temp_path(path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "memhive".to_string());
    path.with_file_name(format!(
        ".{file_name}.{}.{}.{}.tmp",
        std::process::id(),
        nanos,
        count
    ))
}

fn replace_file(tmp: &Path, dest: &Path) -> Result<()> {
    if !dest.exists() {
        fs::rename(tmp, dest)?;
        return Ok(());
    }
    let backup = unique_temp_path(dest);
    fs::rename(dest, &backup)?;
    match fs::rename(tmp, dest) {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(err) => {
            let _ = fs::rename(&backup, dest);
            let _ = fs::remove_file(tmp);
            Err(err.into())
        }
    }
}

fn canonicalize_existing(path: &Path) -> Result<PathBuf> {
    Ok(strip_verbatim(fs::canonicalize(path)?))
}

fn real_path(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return canonicalize_existing(path);
    }
    let mut current = path.to_path_buf();
    while let Some(parent) = current.parent() {
        if parent.exists() {
            let parent_real = canonicalize_existing(parent)?;
            let suffix = path.strip_prefix(parent).unwrap_or(path);
            return Ok(parent_real.join(suffix));
        }
        current = parent.to_path_buf();
    }
    Ok(path.to_path_buf())
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_does_not_overwrite_existing_current() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(project.join("CURRENT.md"), "# Current\n\nKeep me.\n").unwrap();
        initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let text = fs::read_to_string(project.join("CURRENT.md")).unwrap();
        assert!(text.contains("Keep me."));
    }

    #[test]
    fn rejects_parent_escape() {
        let dir = tempfile::tempdir().unwrap();
        let err = authorised_join(dir.path(), Path::new("..\\Windows")).unwrap_err();
        assert!(matches!(err, MemHiveError::PathEscape(_)));
    }

    #[test]
    fn write_markdown_replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record.md");
        write_markdown(&path, "# One\n").unwrap();
        write_markdown(&path, "# Two\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Two\n");
    }
}
