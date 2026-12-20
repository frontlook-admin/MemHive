use memhive_core::{MemHiveError, ProjectId, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: ProjectId,
    pub name: String,
    pub workspace: PathBuf,
    #[serde(default)]
    pub workspaces: Vec<PathBuf>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub git_identity: Option<String>,
    pub knowledge_path: PathBuf,
    pub registered_at: u64,
    pub updated_at: u64,
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRegistry {
    pub projects: Vec<ProjectRecord>,
}

#[derive(Debug, Clone, Default)]
pub struct ResolveQuery {
    pub project_id: Option<String>,
    pub workspace: Option<PathBuf>,
    pub git_identity: Option<String>,
    pub alias: Option<String>,
}

impl ProjectRegistry {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        memhive_storage::write_atomic(path, &text)?;
        Ok(())
    }

    pub fn register(
        &mut self,
        name: String,
        workspace: PathBuf,
        git_identity: Option<String>,
    ) -> Result<ProjectRecord> {
        if let Some(index) = self.find_workspace_index(&workspace) {
            return Ok(self.projects[index].clone());
        }

        if let Some(identity) = git_identity.as_deref() {
            let matches: Vec<usize> = self
                .projects
                .iter()
                .enumerate()
                .filter(|(_, project)| project.git_identity.as_deref() == Some(identity))
                .map(|(index, _)| index)
                .collect();
            match matches.as_slice() {
                [index] => {
                    let project = &mut self.projects[*index];
                    if !project
                        .workspaces
                        .iter()
                        .any(|path| paths_equal(path, &workspace))
                    {
                        project.workspaces.push(workspace.clone());
                    }
                    project.updated_at = now_secs();
                    return Ok(project.clone());
                }
                [] => {}
                _ => return Err(MemHiveError::AmbiguousProject(identity.to_string())),
            }
        }

        let now = now_secs();
        let id = ProjectId::new(format!("mh-{}", &Uuid::new_v4().simple().to_string()[..12]));
        let record = ProjectRecord {
            knowledge_path: PathBuf::from("projects").join(id.as_str()),
            id,
            name,
            workspaces: vec![workspace.clone()],
            aliases: Vec::new(),
            workspace,
            git_identity,
            registered_at: now,
            updated_at: now,
            status: "active".to_string(),
        };
        self.projects.push(record.clone());
        Ok(record)
    }

    pub fn resolve(&self, query: &ResolveQuery) -> Result<&ProjectRecord> {
        if let Some(id) = query.project_id.as_deref() {
            return self
                .projects
                .iter()
                .find(|project| project.id.as_str() == id)
                .ok_or_else(|| MemHiveError::UnknownProject(id.to_string()));
        }

        if let Some(alias) = query.alias.as_deref() {
            let matches: Vec<_> = self
                .projects
                .iter()
                .filter(|project| {
                    project
                        .aliases
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case(alias))
                })
                .collect();
            match matches.as_slice() {
                [one] => return Ok(*one),
                [] => {}
                many => {
                    return Err(MemHiveError::AmbiguousProject(
                        many.iter()
                            .map(|project| project.id.to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ))
                }
            }
        }

        if let Some(workspace) = query.workspace.as_ref() {
            if let Some(project) = self.find_workspace(workspace) {
                return Ok(project);
            }
            if let Some(project) = self.find_containing_workspace(workspace) {
                return Ok(project);
            }
        }

        if query.workspace.is_none() {
            if let Some(identity) = query.git_identity.as_deref() {
                let matches: Vec<_> = self
                    .projects
                    .iter()
                    .filter(|project| project.git_identity.as_deref() == Some(identity))
                    .collect();
                match matches.as_slice() {
                    [one] => return Ok(*one),
                    [] => {}
                    many => {
                        return Err(MemHiveError::AmbiguousProject(
                            many.iter()
                                .map(|project| project.id.to_string())
                                .collect::<Vec<_>>()
                                .join(", "),
                        ))
                    }
                }
            }
        }

        Err(MemHiveError::UnknownProject(
            query
                .project_id
                .clone()
                .or_else(|| {
                    query
                        .workspace
                        .as_ref()
                        .map(|path| path.display().to_string())
                })
                .or_else(|| query.git_identity.clone())
                .or_else(|| query.alias.clone())
                .unwrap_or_else(|| "no project selector".to_string()),
        ))
    }

    fn find_workspace_index(&self, workspace: &Path) -> Option<usize> {
        self.projects
            .iter()
            .position(|project| project_has_workspace(project, workspace))
    }

    fn find_workspace(&self, workspace: &Path) -> Option<&ProjectRecord> {
        self.projects
            .iter()
            .find(|project| project_has_workspace(project, workspace))
    }

    fn find_containing_workspace(&self, cwd: &Path) -> Option<&ProjectRecord> {
        let cwd_norm = normalize(cwd);
        let mut best: Option<(&ProjectRecord, usize)> = None;
        let mut tie = false;
        for project in &self.projects {
            for workspace in project_workspaces(project) {
                let root = normalize(workspace);
                if cwd_norm == root || cwd_norm.starts_with(&(root.clone() + "\\")) {
                    match best {
                        Some((_, len)) if root.len() > len => {
                            best = Some((project, root.len()));
                            tie = false;
                        }
                        Some((_, len)) if root.len() == len => tie = true,
                        None => best = Some((project, root.len())),
                        _ => {}
                    }
                }
            }
        }
        if tie {
            None
        } else {
            best.map(|(project, _)| project)
        }
    }
}

fn project_workspaces(project: &ProjectRecord) -> Vec<&PathBuf> {
    let mut paths = vec![&project.workspace];
    for path in &project.workspaces {
        if !paths.iter().any(|existing| paths_equal(existing, path)) {
            paths.push(path);
        }
    }
    paths
}

fn project_has_workspace(project: &ProjectRecord, workspace: &Path) -> bool {
    project_workspaces(project)
        .into_iter()
        .any(|path| paths_equal(path, workspace))
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    normalize(left) == normalize(right)
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_display_names_get_distinct_ids() {
        let mut registry = ProjectRegistry::default();
        let first = registry
            .register("Example".into(), PathBuf::from(r"D:\Projects\One"), None)
            .unwrap();
        let second = registry
            .register("Example".into(), PathBuf::from(r"D:\Projects\Two"), None)
            .unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(registry.projects.len(), 2);
    }

    #[test]
    fn unknown_workspace_is_not_silently_matched() {
        let mut registry = ProjectRegistry::default();
        registry
            .register("Example".into(), PathBuf::from(r"D:\Projects\One"), None)
            .unwrap();
        let err = registry
            .resolve(&ResolveQuery {
                workspace: Some(PathBuf::from(r"D:\Projects\Other")),
                ..ResolveQuery::default()
            })
            .unwrap_err();
        assert!(matches!(err, MemHiveError::UnknownProject(_)));
    }

    #[test]
    fn unknown_workspace_is_not_matched_by_git_identity() {
        let mut registry = ProjectRegistry::default();
        registry
            .register(
                "Example".into(),
                PathBuf::from(r"D:\Projects\One"),
                Some("git:abc".into()),
            )
            .unwrap();
        let err = registry
            .resolve(&ResolveQuery {
                workspace: Some(PathBuf::from(r"D:\Projects\Sibling")),
                git_identity: Some("git:abc".into()),
                ..ResolveQuery::default()
            })
            .unwrap_err();
        assert!(matches!(err, MemHiveError::UnknownProject(_)));
    }

    #[test]
    fn same_git_identity_maps_worktree_to_existing_project() {
        let mut registry = ProjectRegistry::default();
        let first = registry
            .register(
                "Example".into(),
                PathBuf::from(r"D:\Projects\One"),
                Some("git:abc".into()),
            )
            .unwrap();
        let second = registry
            .register(
                "Example worktree".into(),
                PathBuf::from(r"D:\Projects\One-wt"),
                Some("git:abc".into()),
            )
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(registry.projects.len(), 1);
    }
}
