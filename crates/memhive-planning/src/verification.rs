use crate::PlanningRecord;
use memhive_core::{MemHiveError, Result, TaskStatus};
use memhive_executor::{CommandExecutor, CommandRequest, NativeExecutor};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use walkdir::WalkDir;

const MAX_FILES: usize = 50_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) fn workspace_fingerprint(
    workspace: &Path,
    project_dir: &Path,
    inputs: &[String],
) -> Result<([u8; 32], bool)> {
    let workspace = fs::canonicalize(workspace)?;
    let project = fs::canonicalize(project_dir)?;
    let knowledge = project.parent().and_then(Path::parent);
    let excluded = knowledge
        .filter(|root| **root != workspace && root.starts_with(&workspace))
        .unwrap_or(&project);
    let paths: BTreeSet<PathBuf> = if !inputs.is_empty() {
        inputs.iter().map(PathBuf::from).collect()
    } else if workspace.ancestors().any(|dir| dir.join(".git").exists()) {
        let mut request = CommandRequest::git(
            workspace.clone(),
            [
                "-c",
                "core.fsmonitor=false",
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        );
        request.timeout = Duration::from_secs(10);
        request.max_output = 4 * 1024 * 1024;
        let response = NativeExecutor.execute(&request)?;
        if response.exit_code != 0 || response.truncated || response.stdout.contains('\u{fffd}') {
            return Err(MemHiveError::msg(
                "Git workspace inventory unavailable; declare verification_inputs",
            ));
        }
        response
            .stdout
            .split_terminator('\0')
            .map(PathBuf::from)
            .collect()
    } else {
        let mut paths = BTreeSet::new();
        for entry in WalkDir::new(&workspace)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                !entry.path().starts_with(excluded)
                    && (entry.depth() == 0
                        || !matches!(entry.file_name().to_str(), Some(".git" | ".memhive")))
            })
        {
            let entry = entry.map_err(|err| MemHiveError::msg(err.to_string()))?;
            if entry.file_type().is_file() {
                let path = entry
                    .path()
                    .strip_prefix(&workspace)
                    .map_err(|_| MemHiveError::PathEscape(entry.path().to_path_buf()))?;
                paths.insert(path.to_path_buf());
                if paths.len() > MAX_FILES {
                    return Err(MemHiveError::msg(
                        "workspace verification file limit exceeded; declare verification_inputs",
                    ));
                }
            }
        }
        paths
    };

    if paths.len() > MAX_FILES {
        return Err(MemHiveError::msg(
            "workspace verification file limit exceeded; declare verification_inputs",
        ));
    }
    let mut hasher = Sha256::new();
    let mut remaining = MAX_BYTES;
    let mut buffer = [0_u8; 64 * 1024];
    let mut files = 0;
    let mut missing = false;
    for relative in paths {
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(MemHiveError::PathEscape(relative));
        }
        let path = workspace.join(&relative);
        if path.starts_with(excluded)
            || relative.components().any(|component| {
                matches!(component.as_os_str().to_str(), Some(".git" | ".memhive"))
            })
        {
            if inputs.is_empty() {
                continue;
            }
            return Err(MemHiveError::PathEscape(path));
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                hash_field(&mut hasher, relative.as_os_str().as_encoded_bytes());
                hash_field(&mut hasher, b"missing");
                missing = true;
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        let canonical = fs::canonicalize(&path)?;
        if !metadata.is_file()
            || !canonical.starts_with(&workspace)
            || canonical.starts_with(excluded)
        {
            return Err(MemHiveError::msg(format!(
                "verification input must be a regular file in the workspace: {}",
                relative.display()
            )));
        }
        files += 1;
        let mut file = File::open(canonical)?;
        let mut content = Sha256::new();
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            remaining = remaining.checked_sub(count as u64).ok_or_else(|| {
                MemHiveError::msg(
                    "workspace verification byte limit exceeded; narrow verification_inputs",
                )
            })?;
            content.update(&buffer[..count]);
        }
        hash_field(&mut hasher, relative.as_os_str().as_encoded_bytes());
        hash_field(&mut hasher, &content.finalize());
    }
    Ok((
        hasher.finalize().into(),
        files > 0 && (inputs.is_empty() || !missing),
    ))
}

fn hash_field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub(crate) fn fingerprint(record: &PlanningRecord, workspace_digest: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hash_field(&mut hasher, workspace_digest);
    for items in [
        &record.verification_inputs,
        &record.implementation_evidence,
        &record.verification_evidence,
        &record.related_decisions,
    ] {
        hasher.update((items.len() as u64).to_le_bytes());
        for item in items {
            hash_field(&mut hasher, item.as_bytes());
        }
    }
    format!("v1:{}", hex::encode(hasher.finalize()))
}

pub(crate) fn verification_issues(
    records: &[PlanningRecord],
    project_dir: &Path,
    workspace: &Path,
) -> HashMap<PathBuf, String> {
    let mut digests = HashMap::<&[String], std::result::Result<([u8; 32], bool), String>>::new();
    let mut issues = HashMap::new();
    for record in records.iter().filter(|record| {
        record.kind == "task"
            && matches!(
                record.status,
                Some(TaskStatus::Verified | TaskStatus::Completed)
            )
    }) {
        let reason = if let Some(reason) = &record.verification_invalidated_by {
            format!("stale after decision change ({reason})")
        } else if let Some(previous) = &record.verification_fingerprint {
            match digests
                .entry(&record.verification_inputs)
                .or_insert_with(|| {
                    workspace_fingerprint(workspace, project_dir, &record.verification_inputs)
                        .map_err(|err| err.to_string())
                }) {
                Ok((digest, true)) if fingerprint(record, digest) == *previous => continue,
                Ok(_) => "stale after workspace inputs or task evidence changed".to_string(),
                Err(err) => format!("verification freshness unavailable ({err})"),
            }
        } else {
            "verification has no workspace snapshot; verify again".to_string()
        };
        issues.insert(record.path.clone(), reason);
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_snapshot_tracks_working_files_and_skips_ignored_outputs() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("workspace");
        let project = temp.path().join("knowledge/projects/mh-test");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&project).unwrap();
        for args in [vec!["init", "--quiet"], vec!["add", "--", "tracked.txt"]] {
            if args[0] == "add" {
                fs::write(workspace.join("tracked.txt"), "original").unwrap();
            }
            let request = CommandRequest::git(
                workspace.clone(),
                args.into_iter().map(str::to_string).collect(),
            );
            let result = NativeExecutor.execute(&request).unwrap();
            assert_eq!(result.exit_code, 0, "{}", result.stderr);
        }
        fs::write(workspace.join(".gitignore"), "ignored.bin\n").unwrap();
        let original = workspace_fingerprint(&workspace, &project, &[]).unwrap();
        assert!(original.1);
        fs::write(workspace.join("ignored.bin"), "generated").unwrap();
        assert_eq!(
            workspace_fingerprint(&workspace, &project, &[]).unwrap(),
            original
        );
        fs::write(workspace.join("tracked.txt"), "modified").unwrap();
        assert_ne!(
            workspace_fingerprint(&workspace, &project, &[]).unwrap(),
            original
        );
        fs::remove_file(workspace.join("tracked.txt")).unwrap();
        assert_ne!(
            workspace_fingerprint(&workspace, &project, &[]).unwrap(),
            original
        );
    }
}
