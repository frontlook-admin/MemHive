//! Knowledge integrity, governance, and relationship validation.

use memhive_core::Result;
use memhive_parser::parse_markdown;
use memhive_storage::{authorised_join, list_markdown};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub path: PathBuf,
    pub message: String,
}

pub fn validate_project(knowledge_root: &Path, project_dir: &Path) -> Result<Vec<ValidationIssue>> {
    let mut issues = Vec::new();
    if !project_dir.join("CURRENT.md").exists() {
        issues.push(ValidationIssue {
            path: project_dir.join("CURRENT.md"),
            message: "missing CURRENT.md governing index".to_string(),
        });
    }

    let files = list_markdown(project_dir)?;
    let mut titles = HashSet::new();
    for relative in files {
        let path = project_dir.join(&relative);
        let text = fs::read_to_string(&path)?;
        if memhive_storage::contains_secret(&text) {
            issues.push(ValidationIssue {
                path: path.clone(),
                message: "record appears to contain a secret".to_string(),
            });
        }
        let parsed = parse_markdown(&text);
        if parsed.title.is_none() {
            issues.push(ValidationIssue {
                path: path.clone(),
                message: "record is missing a title heading".to_string(),
            });
        }
        if let Some(title) = parsed.title.as_ref() {
            if !titles.insert(title.clone())
                && relative.file_name().and_then(|n| n.to_str()) != Some("CURRENT.md")
            {
                issues.push(ValidationIssue {
                    path: path.clone(),
                    message: format!("duplicate record title: {title}"),
                });
            }
        }
        for link in parsed.links {
            if link.starts_with("http://") || link.starts_with("https://") || link.starts_with('#')
            {
                continue;
            }
            let target = link.split('#').next().unwrap_or(&link);
            if target.is_empty() {
                continue;
            }
            let joined = path.parent().unwrap_or(project_dir).join(target);
            if !joined.exists() {
                issues.push(ValidationIssue {
                    path: path.clone(),
                    message: format!("broken link: {link}"),
                });
            }
            if let Ok(projects_root) = authorised_join(knowledge_root, Path::new("projects")) {
                if leaves_project(&joined, project_dir, &projects_root) {
                    issues.push(ValidationIssue {
                        path: path.clone(),
                        message: format!("link leaves the project boundary: {link}"),
                    });
                }
            }
        }
    }
    Ok(issues)
}

pub fn validate_root(knowledge_root: &Path) -> Result<Vec<ValidationIssue>> {
    let mut issues = Vec::new();
    let projects = knowledge_root.join("projects");
    if !projects.exists() {
        return Ok(issues);
    }
    for entry in fs::read_dir(projects)? {
        let entry = entry?;
        if entry.path().is_dir() {
            issues.extend(validate_project(knowledge_root, &entry.path())?);
        }
    }
    let shared = knowledge_root.join("shared");
    if shared.exists() {
        issues.extend(validate_shared(&shared)?);
    }
    Ok(issues)
}

fn validate_shared(shared: &Path) -> Result<Vec<ValidationIssue>> {
    let mut issues = Vec::new();
    for relative in list_markdown(shared)? {
        let path = shared.join(relative);
        let text = fs::read_to_string(&path)?;
        if memhive_storage::contains_secret(&text) {
            issues.push(ValidationIssue {
                path,
                message: "record appears to contain a secret".to_string(),
            });
        }
    }
    Ok(issues)
}

fn leaves_project(joined: &Path, project_dir: &Path, projects_root: &Path) -> bool {
    let resolved = normalize_lexically(joined);
    let project = normalize_lexically(project_dir);
    let projects = normalize_lexically(projects_root);
    resolved.starts_with(&projects) && !resolved.starts_with(&project)
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memhive_storage::{initialise_project, initialise_root};

    #[test]
    fn reports_broken_links() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("decisions").join("one.md"),
            "# One\n\nSee [missing](nope.md).\n",
        )
        .unwrap();
        let issues = validate_project(dir.path(), &project).unwrap();
        assert!(issues
            .iter()
            .any(|issue| issue.message.contains("broken link")));
    }
}
