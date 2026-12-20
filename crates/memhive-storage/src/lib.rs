//! Markdown persistence and safe filesystem operations.

use memhive_core::{MemHiveError, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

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
    ] {
        fs::create_dir_all(root.join(relative))?;
    }
    write_if_missing(&root.join(".gitignore"), ROOT_GITIGNORE)?;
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
    let root_norm = normalize(root);
    let joined_norm = normalize(&joined);
    if joined_norm != root_norm && !joined_norm.starts_with(&(root_norm.clone() + "\\")) {
        return Err(MemHiveError::PathEscape(joined));
    }
    Ok(joined)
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
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            name != ".git" && name != ".memhive"
        });
    for entry in walker {
        let entry = entry.map_err(|err| MemHiveError::msg(err.to_string()))?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| MemHiveError::PathEscape(path.to_path_buf()))?;
            files.push(relative.to_path_buf());
        }
    }
    files.sort();
    Ok(files)
}

pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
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
}
