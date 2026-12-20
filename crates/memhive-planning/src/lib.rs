//! Planning records, task states, evidence, progress, gaps, and derived handover.

use memhive_core::{MemHiveError, Result, TaskStatus};
use memhive_decisions::load_decisions;
use memhive_parser::parse_markdown;
use memhive_storage::{list_markdown, write_markdown};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningRecord {
    pub path: PathBuf,
    pub id: Option<String>,
    pub kind: String,
    pub title: Option<String>,
    pub status: Option<TaskStatus>,
    pub related_requirements: Vec<String>,
    pub related_tasks: Vec<String>,
    pub related_decisions: Vec<String>,
    pub implementation_evidence: Vec<String>,
    pub verification_evidence: Vec<String>,
    pub estimate: Option<u32>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressReport {
    pub completed: Vec<String>,
    pub verified: Vec<String>,
    pub in_progress: Vec<String>,
    pub remaining: Vec<String>,
    pub blocked: Vec<String>,
    pub needs_verification: Vec<String>,
    pub next_action: Option<String>,
    pub weighted_percent: Option<u32>,
    pub limitation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequirementGap {
    pub requirement_id: String,
    pub path: PathBuf,
    pub missing_task: bool,
    pub missing_implementation: bool,
    pub missing_verification: bool,
}

pub fn parse_planning(path: &Path, text: &str) -> PlanningRecord {
    let parsed = parse_markdown(text);
    let matter = parsed.front_matter.as_ref();
    let kind = matter
        .and_then(|item| item.get("kind").map(str::to_string))
        .or_else(|| infer_kind(parsed.id.as_deref(), path))
        .unwrap_or_else(|| "task".to_string());
    PlanningRecord {
        path: path.to_path_buf(),
        id: parsed.id.clone(),
        kind,
        title: parsed.title.clone(),
        status: parsed.task_status,
        related_requirements: matter
            .map(|item| item.list("related_requirements"))
            .unwrap_or_default(),
        related_tasks: matter
            .map(|item| item.list("related_tasks"))
            .unwrap_or_default(),
        related_decisions: matter
            .map(|item| item.list("related_decisions"))
            .unwrap_or_default(),
        implementation_evidence: matter
            .map(|item| item.list("implementation_evidence"))
            .unwrap_or_default(),
        verification_evidence: matter
            .map(|item| item.list("verification_evidence"))
            .unwrap_or_default(),
        estimate: matter.and_then(|item| item.get("estimate").and_then(|value| value.parse().ok())),
        body: parsed.body,
    }
}

pub fn load_planning(project_dir: &Path) -> Result<Vec<PlanningRecord>> {
    let mut records = Vec::new();
    for folder in ["planning", "requirements"] {
        let dir = project_dir.join(folder);
        if !dir.exists() {
            continue;
        }
        for relative in list_markdown(&dir)? {
            let path = dir.join(relative);
            let text = fs::read_to_string(&path)?;
            records.push(parse_planning(&path, &text));
        }
    }
    Ok(records)
}

pub fn validate_task_transition(from: TaskStatus, to: TaskStatus) -> Result<()> {
    if from.can_transition(to) {
        Ok(())
    } else {
        Err(MemHiveError::Validation(format!(
            "illegal task transition: {} -> {}",
            from.as_str(),
            to.as_str()
        )))
    }
}

pub fn apply_task_transition(path: &Path, to: TaskStatus) -> Result<()> {
    let text = fs::read_to_string(path)?;
    let record = parse_planning(path, &text);
    let from = record.status.ok_or_else(|| {
        MemHiveError::Validation("task status is missing; transition refused".to_string())
    })?;
    validate_task_transition(from, to)?;
    if to == TaskStatus::Verified && record.verification_evidence.is_empty() {
        return Err(MemHiveError::Validation(
            "verified requires verification evidence; a commit is not proof of correctness"
                .to_string(),
        ));
    }
    write_markdown(path, &replace_status(&text, to))?;
    Ok(())
}

pub fn progress(project_dir: &Path) -> Result<ProgressReport> {
    let records = load_planning(project_dir)?;
    let tasks: Vec<_> = records
        .iter()
        .filter(|item| {
            item.kind == "task" || item.id.as_deref().is_some_and(|id| id.starts_with("TASK-"))
        })
        .collect();
    if tasks.is_empty() {
        return Ok(ProgressReport {
            completed: Vec::new(),
            verified: Vec::new(),
            in_progress: Vec::new(),
            remaining: Vec::new(),
            blocked: Vec::new(),
            needs_verification: Vec::new(),
            next_action: None,
            weighted_percent: None,
            limitation: Some("no task records with explicit status".to_string()),
        });
    }
    let mut completed = Vec::new();
    let mut verified = Vec::new();
    let mut in_progress = Vec::new();
    let mut remaining = Vec::new();
    let mut blocked = Vec::new();
    let mut needs_verification = Vec::new();
    let mut weighted_done = 0_u32;
    let mut weighted_total = 0_u32;
    let mut missing_status = false;
    let mut missing_estimate = false;
    for task in &tasks {
        let label = task
            .id
            .clone()
            .or_else(|| task.title.clone())
            .unwrap_or_else(|| task.path.display().to_string());
        match task.status {
            Some(TaskStatus::Completed) => completed.push(label.clone()),
            Some(TaskStatus::Verified) => verified.push(label.clone()),
            Some(TaskStatus::Implemented) => needs_verification.push(label.clone()),
            Some(TaskStatus::InProgress) | Some(TaskStatus::Ready) => {
                in_progress.push(label.clone())
            }
            Some(TaskStatus::Blocked) => blocked.push(label.clone()),
            Some(TaskStatus::Cancelled) => {}
            Some(_) => remaining.push(label.clone()),
            None => {
                missing_status = true;
                remaining.push(label.clone());
            }
        }
        if let Some(estimate) = task.estimate {
            weighted_total += estimate;
            if matches!(
                task.status,
                Some(TaskStatus::Completed) | Some(TaskStatus::Verified)
            ) {
                weighted_done += estimate;
            }
        } else {
            missing_estimate = true;
        }
    }
    let next_action = in_progress
        .first()
        .cloned()
        .or_else(|| remaining.first().cloned())
        .or_else(|| needs_verification.first().cloned());
    let weighted_percent = if !missing_estimate && weighted_total > 0 {
        Some((weighted_done * 100) / weighted_total)
    } else {
        None
    };
    let limitation = if missing_status {
        Some("some tasks have no explicit status".to_string())
    } else if missing_estimate {
        Some("progress percentages omitted because estimates are incomplete".to_string())
    } else {
        None
    };
    Ok(ProgressReport {
        completed,
        verified,
        in_progress,
        remaining,
        blocked,
        needs_verification,
        next_action,
        weighted_percent,
        limitation,
    })
}

pub fn requirement_gaps(project_dir: &Path) -> Result<Vec<RequirementGap>> {
    let records = load_planning(project_dir)?;
    let tasks: Vec<_> = records
        .iter()
        .filter(|item| {
            item.kind == "task" || item.id.as_deref().is_some_and(|id| id.starts_with("TASK-"))
        })
        .cloned()
        .collect();
    let mut gaps = Vec::new();
    for requirement in records.iter().filter(|item| {
        item.kind == "requirement" || item.id.as_deref().is_some_and(|id| id.starts_with("REQ-"))
    }) {
        let Some(req_id) = requirement.id.clone() else {
            continue;
        };
        if matches!(requirement.status, Some(TaskStatus::Cancelled))
            || requirement
                .body
                .to_ascii_lowercase()
                .contains("status: superseded")
        {
            continue;
        }
        let linked: Vec<_> = tasks
            .iter()
            .filter(|task| {
                task.related_requirements.iter().any(|item| item == &req_id)
                    || requirement
                        .related_tasks
                        .iter()
                        .any(|id| task.id.as_ref() == Some(id))
            })
            .collect();
        let missing_task = linked.is_empty();
        let missing_implementation = linked.iter().all(|task| {
            task.implementation_evidence.is_empty()
                && !matches!(
                    task.status,
                    Some(TaskStatus::Implemented | TaskStatus::Verified | TaskStatus::Completed)
                )
        });
        let missing_verification = linked
            .iter()
            .all(|task| task.verification_evidence.is_empty());
        if missing_task || missing_implementation || missing_verification {
            gaps.push(RequirementGap {
                requirement_id: req_id,
                path: requirement.path.clone(),
                missing_task,
                missing_implementation,
                missing_verification,
            });
        }
    }
    Ok(gaps)
}

pub fn handover(project_dir: &Path) -> Result<String> {
    let records = load_planning(project_dir)?;
    let decisions = load_decisions(project_dir)?;
    let progress = progress(project_dir)?;
    let gaps = requirement_gaps(project_dir)?;
    let goal = first_kind(&records, "goal");
    let milestone = first_kind(&records, "milestone");
    let mut lines = vec!["# Session handover".to_string(), String::new()];
    lines.push(format!(
        "Goal: {}",
        goal.unwrap_or_else(|| "insufficient evidence".to_string())
    ));
    lines.push(format!(
        "Milestone: {}",
        milestone.unwrap_or_else(|| "insufficient evidence".to_string())
    ));
    lines.push(format!("Completed: {}", join_or_none(&progress.completed)));
    lines.push(format!("Verified: {}", join_or_none(&progress.verified)));
    lines.push(format!(
        "In progress: {}",
        join_or_none(&progress.in_progress)
    ));
    lines.push(format!("Remaining: {}", join_or_none(&progress.remaining)));
    lines.push(format!("Blocked: {}", join_or_none(&progress.blocked)));
    lines.push(format!(
        "Needs verification: {}",
        join_or_none(&progress.needs_verification)
    ));
    lines.push(format!(
        "Next action: {}",
        progress
            .next_action
            .clone()
            .unwrap_or_else(|| "insufficient evidence".to_string())
    ));
    lines.push("Decisions:".to_string());
    if decisions.is_empty() {
        lines.push("- insufficient evidence".to_string());
    } else {
        for decision in decisions.iter().take(8) {
            lines.push(format!(
                "- {} {:?} {}",
                decision.id.clone().unwrap_or_else(|| "-".to_string()),
                decision.status,
                decision.title.clone().unwrap_or_default()
            ));
        }
    }
    if !gaps.is_empty() {
        lines.push("Requirement gaps:".to_string());
        for gap in gaps {
            lines.push(format!(
                "- {} task={} implementation={} verification={}",
                gap.requirement_id,
                gap.missing_task,
                gap.missing_implementation,
                gap.missing_verification
            ));
        }
    }
    if let Some(limitation) = progress.limitation {
        lines.push(format!("Limitation: {limitation}"));
    }
    lines.push("This handover is derived. It is not an authoritative record.".to_string());
    Ok(lines.join("\n"))
}

pub fn resume(knowledge_root: &Path, project_id: &str, project_dir: &Path) -> Result<String> {
    let current = memhive_search::current_markdown(knowledge_root, project_id)?
        .unwrap_or_else(|| "CURRENT.md is missing".to_string());
    let handover = handover(project_dir)?;
    Ok(format!("{current}\n\n{handover}"))
}

pub fn find_task(project_dir: &Path, id: &str) -> Result<PathBuf> {
    if id.contains("..") || id.contains('/') || id.contains('\\') {
        return Err(MemHiveError::PathEscape(PathBuf::from(id)));
    }
    let direct = memhive_storage::authorised_join(
        project_dir,
        Path::new("planning").join(format!("{id}.md")).as_path(),
    )?;
    if direct.exists() {
        return Ok(direct);
    }
    for record in load_planning(project_dir)? {
        if record.id.as_deref() == Some(id) {
            return Ok(record.path);
        }
    }
    Err(MemHiveError::msg(format!("unknown task: {id}")))
}

pub fn lessons(project_dir: &Path, query: &str) -> Result<String> {
    let dir = project_dir.join("lessons");
    if !dir.exists() {
        return Ok("insufficient evidence: no lesson records".to_string());
    }
    let needle = query.to_ascii_lowercase();
    let mut lines = Vec::new();
    for relative in list_markdown(&dir)? {
        let path = dir.join(relative);
        let text = fs::read_to_string(&path)?;
        if needle.is_empty() || text.to_ascii_lowercase().contains(&needle) {
            lines.push(format!("{}\n{}", path.display(), text.trim()));
        }
    }
    if lines.is_empty() {
        Ok("insufficient evidence: no matching lessons".to_string())
    } else {
        Ok(lines.join("\n\n"))
    }
}

pub fn preferences(knowledge_root: &Path) -> Result<String> {
    let path = memhive_storage::authorised_join(
        knowledge_root,
        Path::new("personal").join("preferences.md").as_path(),
    )?;
    if !path.exists() {
        return Ok(
            "no personal preferences recorded. Preferences never override project requirements."
                .to_string(),
        );
    }
    let text = fs::read_to_string(path)?;
    Ok(format!(
        "Personal preferences never override project requirements or current instructions.\n\n{text}"
    ))
}

pub fn retrieve_intent(
    knowledge_root: &Path,
    project_id: &str,
    project_dir: &Path,
    query: &str,
) -> Result<String> {
    let lowered = query.to_ascii_lowercase();
    let current = memhive_search::current_markdown(knowledge_root, project_id)?
        .unwrap_or_else(|| "CURRENT.md is missing".to_string());
    if lowered.contains("handover") || lowered.contains("resume") {
        return resume(knowledge_root, project_id, project_dir);
    }
    if lowered.contains("progress") || lowered.contains("blocked") || lowered.contains("next") {
        let report = progress(project_dir)?;
        return Ok(format!("CURRENT\n{current}\n\n{report:?}"));
    }
    if lowered.contains("why") || lowered.contains("decision") {
        return Ok(format!(
            "CURRENT\n{current}\n\n{}",
            memhive_decisions::why(project_dir, query)?
        ));
    }
    if lowered.contains("gap") || lowered.contains("requirement") {
        let gaps = requirement_gaps(project_dir)?;
        return Ok(format!("CURRENT\n{current}\n\n{gaps:?}"));
    }
    if lowered.contains("lesson") || lowered.contains("failure") || lowered.contains("debug") {
        return Ok(format!(
            "CURRENT\n{current}\n\n{}",
            lessons(project_dir, query)?
        ));
    }
    let hits = memhive_search::search(knowledge_root, project_id, query, 5)?;
    if hits.is_empty() {
        return Ok(format!(
            "CURRENT\n{current}\n\ninsufficient evidence: no matching records"
        ));
    }
    let mut lines = vec![format!("CURRENT\n{current}")];
    for hit in hits {
        let opened = open_hit(knowledge_root, &hit.path).unwrap_or(hit.excerpt.clone());
        lines.push(format!(
            "{} {} {} {}\n{}",
            hit.label, hit.path, hit.status, hit.title, opened
        ));
        for related in memhive_search::related_paths(knowledge_root, project_id, &hit.path)? {
            lines.push(format!("graph: {related}"));
        }
    }
    Ok(lines.join("\n\n"))
}

fn open_hit(knowledge_root: &Path, relative: &str) -> Result<String> {
    let path = memhive_storage::authorised_join(knowledge_root, Path::new(relative))?;
    if !path.exists() {
        return Ok(String::new());
    }
    let text = fs::read_to_string(path)?;
    Ok(text.chars().take(600).collect())
}

fn infer_kind(id: Option<&str>, path: &Path) -> Option<String> {
    if let Some(id) = id {
        if id.starts_with("TASK-") {
            return Some("task".to_string());
        }
        if id.starts_with("REQ-") {
            return Some("requirement".to_string());
        }
        if id.starts_with("GOAL-") {
            return Some("goal".to_string());
        }
        if id.starts_with("MS-") {
            return Some("milestone".to_string());
        }
    }
    let text = path.to_string_lossy().to_ascii_lowercase();
    if text.contains("requirement") {
        Some("requirement".to_string())
    } else {
        None
    }
}

fn first_kind(records: &[PlanningRecord], kind: &str) -> Option<String> {
    records.iter().find(|item| item.kind == kind).map(|item| {
        item.title
            .clone()
            .or_else(|| item.id.clone())
            .unwrap_or_else(|| item.path.display().to_string())
    })
}

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

fn replace_status(text: &str, status: TaskStatus) -> String {
    let mut replaced = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            if !replaced && line.trim_start().starts_with("status:") {
                replaced = true;
                format!("status: {}", status.as_str())
            } else if !replaced && (line.starts_with("Status:") || line.starts_with("**Status:**"))
            {
                replaced = true;
                format!("Status: {}", status.as_str())
            } else {
                line.to_string()
            }
        })
        .collect();
    if !replaced {
        lines.insert(0, format!("Status: {}", status.as_str()));
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memhive_storage::{initialise_project, initialise_root};

    #[test]
    fn illegal_task_transition_is_rejected() {
        let err = validate_task_transition(TaskStatus::Ready, TaskStatus::Verified).unwrap_err();
        assert!(err.to_string().contains("illegal task transition"));
    }

    #[test]
    fn implemented_is_not_verified() {
        assert!(validate_task_transition(TaskStatus::Implemented, TaskStatus::Verified).is_ok());
        assert!(validate_task_transition(TaskStatus::Implemented, TaskStatus::Completed).is_err());
    }

    #[test]
    fn missing_requirement_link_is_a_gap() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("requirements").join("REQ-0001.md"),
            "---\nid: REQ-0001\nkind: requirement\ntitle: Isolate tenants\nstatus: Planned\nrelated_tasks: []\n---\n\n# Isolate tenants\n",
        )
        .unwrap();
        fs::write(
            project.join("planning").join("TASK-0001.md"),
            "---\nid: TASK-0001\nkind: task\ntitle: Unrelated work\nstatus: Ready\nrelated_requirements: []\n---\n\n# Unrelated work\n",
        )
        .unwrap();
        let gaps = requirement_gaps(&project).unwrap();
        assert!(gaps
            .iter()
            .any(|gap| gap.requirement_id == "REQ-0001" && gap.missing_task));
    }

    #[test]
    fn planning_does_not_read_another_project() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let first = initialise_project(dir.path(), Path::new("projects/mh-one"), "One").unwrap();
        let second = initialise_project(dir.path(), Path::new("projects/mh-two"), "Two").unwrap();
        fs::write(
            second.join("planning").join("TASK-0009.md"),
            "---\nid: TASK-0009\nkind: task\ntitle: Secret task\nstatus: Ready\n---\n\n# Secret task\n",
        )
        .unwrap();
        let records = load_planning(&first).unwrap();
        assert!(!records
            .iter()
            .any(|item| item.id.as_deref() == Some("TASK-0009")));
    }

    #[test]
    fn progress_omits_invented_percentages() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("planning").join("TASK-0001.md"),
            "---\nid: TASK-0001\nkind: task\ntitle: Implement search\nstatus: Implemented\nimplementation_evidence: [commit abc]\n---\n\n# Implement search\n",
        )
        .unwrap();
        let report = progress(&project).unwrap();
        assert_eq!(report.needs_verification, vec!["TASK-0001"]);
        assert!(report.weighted_percent.is_none());
        assert!(report.completed.is_empty());
    }
}
