//! Planning records, task states, evidence, progress, gaps, and derived handover.

use memhive_core::{DecisionStatus, MemHiveError, RecordStatus, Result, TaskStatus};
use memhive_decisions::load_decisions;
use memhive_parser::{parse_markdown, set_front_matter_fields, set_status};
use memhive_storage::{list_markdown, write_markdown};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

mod verification;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningRecord {
    pub path: PathBuf,
    pub id: Option<String>,
    pub kind: String,
    pub title: Option<String>,
    pub status: Option<TaskStatus>,
    pub approval_status: Option<RecordStatus>,
    pub dependencies: Vec<String>,
    pub blockers: Vec<String>,
    pub next_action: Option<String>,
    pub related_requirements: Vec<String>,
    pub related_tasks: Vec<String>,
    pub related_decisions: Vec<String>,
    pub implementation_evidence: Vec<String>,
    pub verification_evidence: Vec<String>,
    pub verification_inputs: Vec<String>,
    pub verification_fingerprint: Option<String>,
    pub verification_invalidated_by: Option<String>,
    pub pending_decision_reviews: Vec<String>,
    pub estimate: Option<u32>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressReport {
    pub milestone: Option<String>,
    pub completed: Vec<String>,
    pub verified: Vec<String>,
    pub in_progress: Vec<String>,
    pub remaining: Vec<String>,
    pub blocked: Vec<String>,
    pub needs_verification: Vec<String>,
    pub verification_issues: Vec<String>,
    pub pending_decision_reviews: Vec<String>,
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
        approval_status: parsed.status,
        dependencies: matter
            .map(|item| item.list("dependencies"))
            .unwrap_or_default(),
        blockers: matter.map(|item| item.list("blockers")).unwrap_or_default(),
        next_action: matter
            .and_then(|item| item.get("next_action"))
            .map(str::to_string),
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
        verification_inputs: matter
            .map(|item| item.list("verification_inputs"))
            .unwrap_or_default(),
        verification_fingerprint: matter
            .and_then(|item| item.get("verification_fingerprint"))
            .map(str::to_string),
        verification_invalidated_by: matter
            .and_then(|item| item.get("verification_invalidated_by"))
            .map(str::to_string),
        pending_decision_reviews: matter
            .map(|item| item.list("pending_decision_reviews"))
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

pub fn apply_task_transition(path: &Path, to: TaskStatus, workspace: &Path) -> Result<()> {
    let project_dir = path
        .ancestors()
        .skip(1)
        .find(|part| part.file_name().is_some_and(|name| name == "planning"))
        .and_then(Path::parent)
        .ok_or_else(|| MemHiveError::PathEscape(path.to_path_buf()))?;
    let _lock = memhive_storage::lock_project(project_dir)?;
    let text = fs::read_to_string(path)?;
    let record = parse_planning(path, &text);
    if record.kind != "task" {
        return Err(MemHiveError::Validation("record is not a task".to_string()));
    }
    let from = record.status.ok_or_else(|| {
        MemHiveError::Validation("task status is missing; transition refused".to_string())
    })?;
    validate_task_transition(from, to)?;
    if matches!(
        to,
        TaskStatus::Implemented | TaskStatus::Verified | TaskStatus::Completed
    ) && !has_evidence(&record.implementation_evidence)
    {
        return Err(MemHiveError::Validation(
            "implementation evidence is required".to_string(),
        ));
    }
    if matches!(to, TaskStatus::Verified | TaskStatus::Completed)
        && !has_evidence(&record.verification_evidence)
    {
        return Err(MemHiveError::Validation(
            "verified requires verification evidence; a commit is not proof of correctness"
                .to_string(),
        ));
    }
    if matches!(to, TaskStatus::Verified | TaskStatus::Completed)
        && !record.pending_decision_reviews.is_empty()
    {
        return Err(MemHiveError::Validation(
            "review the pending decision changes in the task before verification".to_string(),
        ));
    }
    let updated = set_status(&text, to.as_str());
    if to == TaskStatus::Verified {
        let (digest, complete) = verification::workspace_fingerprint(
            workspace,
            project_dir,
            &record.verification_inputs,
        )?;
        if !complete {
            return Err(MemHiveError::Validation(
                "verification inputs are missing or empty".to_string(),
            ));
        }
        let fingerprint = verification::fingerprint(&record, &digest);
        write_markdown(
            path,
            &set_front_matter_fields(
                &updated,
                &[
                    ("verification_fingerprint", &fingerprint),
                    ("verification_invalidated_by", "null"),
                ],
            ),
        )?;
    } else {
        if to == TaskStatus::Completed {
            let issues = verification::verification_issues(
                std::slice::from_ref(&record),
                project_dir,
                workspace,
            );
            if let Some(issue) = issues.get(path) {
                return Err(MemHiveError::Validation(issue.clone()));
            }
        }
        write_markdown(path, &updated)?;
    }
    Ok(())
}

pub fn progress(project_dir: &Path, workspace: &Path) -> Result<ProgressReport> {
    let records = load_planning(project_dir)?;
    let issues = verification::verification_issues(&records, project_dir, workspace);
    Ok(progress_from(&records, &issues))
}

fn has_evidence(items: &[String]) -> bool {
    items.iter().any(|item| {
        let value = item.trim();
        !value.is_empty()
            && !matches!(
                value.to_ascii_lowercase().as_str(),
                "unknown" | "none" | "pending" | "n/a"
            )
    })
}

fn progress_from(records: &[PlanningRecord], issues: &HashMap<PathBuf, String>) -> ProgressReport {
    let tasks: Vec<_> = records
        .iter()
        .filter(|item| item.kind == "task" && item.status != Some(TaskStatus::Cancelled))
        .collect();
    let finished = |task: &PlanningRecord| {
        matches!(
            task.status,
            Some(TaskStatus::Verified | TaskStatus::Completed)
        ) && has_evidence(&task.implementation_evidence)
            && has_evidence(&task.verification_evidence)
            && !issues.contains_key(&task.path)
            && task.pending_decision_reviews.is_empty()
    };
    let by_id: HashMap<_, _> = tasks
        .iter()
        .filter_map(|task| task.id.as_deref().map(|id| (id, *task)))
        .collect();
    let mut report = ProgressReport {
        milestone: first_kind(records, "milestone"),
        completed: Vec::new(),
        verified: Vec::new(),
        in_progress: Vec::new(),
        remaining: Vec::new(),
        blocked: Vec::new(),
        needs_verification: Vec::new(),
        verification_issues: Vec::new(),
        pending_decision_reviews: records
            .iter()
            .flat_map(|record| {
                record.pending_decision_reviews.iter().map(|review| {
                    format!(
                        "{}: {review}",
                        record
                            .id
                            .as_deref()
                            .or(record.title.as_deref())
                            .unwrap_or("Planning record")
                    )
                })
            })
            .collect(),
        next_action: None,
        weighted_percent: None,
        limitation: None,
    };
    let mut actions = [None, None, None, None];
    let mut weighted_done = 0_u64;
    let mut weighted_total = 0_u64;
    let mut missing_status = false;
    let mut missing_estimate = false;
    let mut incomplete_evidence = false;
    for task in &tasks {
        missing_status |= task.status.is_none();
        let label = task
            .id
            .clone()
            .or_else(|| task.title.clone())
            .unwrap_or_else(|| task.path.display().to_string());
        if let Some(issue) = issues.get(&task.path) {
            report.verification_issues.push(format!("{label}: {issue}"));
        }
        let is_finished = finished(task);
        if let Some(estimate) = task.estimate {
            weighted_total += u64::from(estimate);
            if is_finished {
                weighted_done += u64::from(estimate);
            }
        } else {
            missing_estimate = true;
        }
        let needs_decision_review = !task.pending_decision_reviews.is_empty();
        let blocked = needs_decision_review
            || task.status == Some(TaskStatus::Blocked)
            || !task.blockers.is_empty()
            || task
                .dependencies
                .iter()
                .any(|id| !by_id.get(id.as_str()).is_some_and(|task| finished(task)));
        let action_priority = match task.status {
            Some(TaskStatus::Completed) if is_finished => {
                report.completed.push(label);
                continue;
            }
            Some(TaskStatus::Verified) if is_finished => {
                report.verified.push(label);
                continue;
            }
            Some(TaskStatus::Verified | TaskStatus::Completed) => {
                incomplete_evidence = true;
                report.needs_verification.push(label.clone());
                2
            }
            _ if blocked => {
                report.blocked.push(label.clone());
                if !needs_decision_review {
                    continue;
                }
                2
            }
            Some(TaskStatus::InProgress) => {
                report.in_progress.push(label.clone());
                0
            }
            Some(TaskStatus::Ready) => {
                report.remaining.push(label.clone());
                1
            }
            Some(TaskStatus::Implemented) => {
                report.needs_verification.push(label.clone());
                2
            }
            Some(_) => {
                report.remaining.push(label.clone());
                3
            }
            None => {
                report.remaining.push(label);
                continue;
            }
        };
        actions[action_priority].get_or_insert_with(|| {
            if needs_decision_review {
                format!("Review decision changes for {label}")
            } else if issues.contains_key(&task.path) {
                format!("Reverify {label}")
            } else {
                task.next_action.clone().unwrap_or(label)
            }
        });
    }
    report.next_action = actions.into_iter().flatten().next();
    if !missing_status && !missing_estimate && !incomplete_evidence && weighted_total > 0 {
        report.weighted_percent =
            Some(((u128::from(weighted_done) * 100) / u128::from(weighted_total)) as u32);
    }
    report.limitation = if tasks.is_empty() {
        Some("no active task records".to_string())
    } else if missing_status {
        Some("some tasks have no explicit status".to_string())
    } else if incomplete_evidence {
        Some(
            "some verified or completed tasks need current evidence or decision review".to_string(),
        )
    } else if missing_estimate {
        Some("progress percentages omitted because estimates are incomplete".to_string())
    } else {
        None
    };
    report
}

pub fn requirement_gaps(project_dir: &Path, workspace: &Path) -> Result<Vec<RequirementGap>> {
    let records = load_planning(project_dir)?;
    let issues = verification::verification_issues(&records, project_dir, workspace);
    Ok(gaps_from(&records, &issues))
}

fn gaps_from(records: &[PlanningRecord], issues: &HashMap<PathBuf, String>) -> Vec<RequirementGap> {
    let mut tasks_by_id = HashMap::new();
    let mut tasks_by_requirement = HashMap::<&str, Vec<&PlanningRecord>>::new();
    for task in records
        .iter()
        .filter(|item| item.kind == "task" && item.status != Some(TaskStatus::Cancelled))
    {
        if let Some(id) = &task.id {
            tasks_by_id.insert(id.as_str(), task);
        }
        for id in &task.related_requirements {
            tasks_by_requirement
                .entry(id.as_str())
                .or_default()
                .push(task);
        }
    }
    let mut gaps = Vec::new();
    for requirement in records.iter().filter(|item| {
        item.kind == "requirement" && item.approval_status == Some(RecordStatus::Accepted)
    }) {
        let Some(req_id) = &requirement.id else {
            continue;
        };
        let mut linked = tasks_by_requirement
            .get(req_id.as_str())
            .into_iter()
            .flatten()
            .copied()
            .chain(
                requirement
                    .related_tasks
                    .iter()
                    .filter_map(|id| tasks_by_id.get(id.as_str()).copied()),
            )
            .peekable();
        let missing_task = linked.peek().is_none();
        let (missing_implementation, missing_verification) = linked.fold(
            (missing_task, missing_task),
            |(implementation, verification), task| {
                (
                    implementation || !has_evidence(&task.implementation_evidence),
                    verification
                        || !has_evidence(&task.verification_evidence)
                        || !matches!(
                            task.status,
                            Some(TaskStatus::Verified | TaskStatus::Completed)
                        )
                        || issues.contains_key(&task.path)
                        || !task.pending_decision_reviews.is_empty(),
                )
            },
        );
        if missing_task || missing_implementation || missing_verification {
            gaps.push(RequirementGap {
                requirement_id: req_id.clone(),
                path: requirement.path.clone(),
                missing_task,
                missing_implementation,
                missing_verification,
            });
        }
    }
    gaps
}

pub fn handover(project_dir: &Path, workspace: &Path) -> Result<String> {
    let records = load_planning(project_dir)?;
    let decisions = load_decisions(project_dir)?;
    let issues = verification::verification_issues(&records, project_dir, workspace);
    let progress = progress_from(&records, &issues);
    let gaps = gaps_from(&records, &issues);
    let goal = first_kind(&records, "goal");
    let milestone = progress.milestone.as_deref();
    let mut lines = vec!["# Session handover".to_string(), String::new()];
    lines.push(format!(
        "Goal: {}",
        goal.unwrap_or_else(|| "insufficient evidence".to_string())
    ));
    lines.push(format!(
        "Milestone: {}",
        milestone.unwrap_or("insufficient evidence")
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
    lines.extend(
        progress
            .verification_issues
            .iter()
            .map(|issue| format!("Verification: {issue}")),
    );
    lines.extend(
        progress
            .pending_decision_reviews
            .iter()
            .map(|review| format!("Decision review: {review}")),
    );
    lines.push("Decisions:".to_string());
    let mut governing = decisions
        .iter()
        .filter(|decision| decision.status == Some(DecisionStatus::Accepted))
        .take(8)
        .peekable();
    if governing.peek().is_none() {
        lines.push("- insufficient evidence".to_string());
    } else {
        for decision in governing {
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

pub fn resume(
    knowledge_root: &Path,
    project_id: &str,
    project_dir: &Path,
    workspace: &Path,
) -> Result<String> {
    let current = memhive_search::current_markdown(knowledge_root, project_id)?
        .unwrap_or_else(|| "CURRENT.md is missing".to_string());
    let handover = handover(project_dir, workspace)?;
    Ok(format!("{current}\n\n{handover}"))
}

pub fn find_task(project_dir: &Path, id: &str) -> Result<PathBuf> {
    if id.contains("..") || id.contains('/') || id.contains('\\') {
        return Err(MemHiveError::PathEscape(PathBuf::from(id)));
    }
    let records = load_planning(project_dir)?;
    let mut matches = records.into_iter().filter(|record| {
        record.kind == "task"
            && (record.id.as_deref() == Some(id)
                || (record.id.is_none() && record.path.file_stem().is_some_and(|name| name == id)))
    });
    let record = matches
        .next()
        .ok_or_else(|| MemHiveError::msg(format!("unknown task: {id}")))?;
    if matches.next().is_some() {
        return Err(MemHiveError::Validation(format!("ambiguous task id: {id}")));
    }
    Ok(record.path)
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
    workspace: &Path,
    query: &str,
) -> Result<String> {
    let lowered = query.to_ascii_lowercase();
    let current = memhive_search::current_markdown(knowledge_root, project_id)?
        .unwrap_or_else(|| "CURRENT.md is missing".to_string());
    if lowered.contains("handover") || lowered.contains("resume") {
        return resume(knowledge_root, project_id, project_dir, workspace);
    }
    if lowered.contains("progress") || lowered.contains("blocked") || lowered.contains("next") {
        let report = progress(project_dir, workspace)?;
        return Ok(format!("CURRENT\n{current}\n\n{report:?}"));
    }
    if lowered.contains("why") || lowered.contains("decision") {
        return Ok(format!(
            "CURRENT\n{current}\n\n{}",
            memhive_decisions::why(project_dir, query)?
        ));
    }
    if lowered.contains("gap") || lowered.contains("requirement") {
        let gaps = requirement_gaps(project_dir, workspace)?;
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
        let opened = if hit.label == "UnverifiedExtraction" {
            hit.excerpt
        } else {
            open_hit(knowledge_root, &hit.path).unwrap_or(hit.excerpt)
        };
        lines.push(format!(
            "{} {} {} {}\n{}",
            hit.label, hit.path, hit.status, hit.title, opened
        ));
        for related in hit.related {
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
            "---\nid: REQ-0001\nkind: requirement\ntitle: Isolate tenants\nstatus: Accepted\nrelated_tasks: []\n---\n\n# Isolate tenants\n",
        )
        .unwrap();
        fs::write(
            project.join("planning").join("TASK-0001.md"),
            "---\nid: TASK-0001\nkind: task\ntitle: Unrelated work\nstatus: Ready\nrelated_requirements: []\n---\n\n# Unrelated work\n",
        )
        .unwrap();
        let gaps = requirement_gaps(&project, dir.path()).unwrap();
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
        let report = progress(&project, dir.path()).unwrap();
        assert_eq!(report.needs_verification, vec!["TASK-0001"]);
        assert!(report.weighted_percent.is_none());
        assert!(report.completed.is_empty());
    }

    #[test]
    fn progress_and_traceability_require_evidence() {
        let records = [
            parse_planning(Path::new("REQ-1.md"), "---\nid: REQ-1\nstatus: Accepted\n---\n# Approved"),
            parse_planning(Path::new("REQ-2.md"), "---\nid: REQ-2\nstatus: Proposed\n---\n# Proposed"),
            parse_planning(Path::new("TASK-1.md"), "---\nid: TASK-1\nstatus: Completed\nrelated_requirements: [REQ-1]\nestimate: 4294967295\n---\n# Task"),
            parse_planning(Path::new("TASK-2.md"), "---\nid: TASK-2\nstatus: Ready\ndependencies: [TASK-1]\nestimate: 4294967295\n---\n# Dependent task"),
            parse_planning(Path::new("TASK-3.md"), "---\nid: TASK-3\nstatus: Cancelled\n---\n# Cancelled"),
        ];
        let report = progress_from(&records, &HashMap::new());
        assert!(report.completed.is_empty());
        assert_eq!(report.needs_verification, ["TASK-1"]);
        assert_eq!(report.blocked, ["TASK-2"]);
        assert!(report.weighted_percent.is_none());
        let gaps = gaps_from(&records, &HashMap::new());
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].requirement_id, "REQ-1");
        assert!(!gaps[0].missing_task);
        assert!(gaps[0].missing_implementation && gaps[0].missing_verification);
    }

    #[test]
    fn verification_detects_changed_inputs_and_keeps_completed_history() {
        let temp = tempfile::tempdir().unwrap();
        let project =
            initialise_project(temp.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let workspace = temp.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        let input = workspace.join("source.txt");
        fs::write(&input, "original").unwrap();
        let task = project.join("planning/TASK-1.md");
        fs::write(&task, "---\nid: TASK-1\nstatus: Implemented\nverification_inputs: [source.txt]\nimplementation_evidence: [implementation recorded]\nverification_evidence: [test passed]\n---\n# Example\n").unwrap();
        apply_task_transition(&task, TaskStatus::Verified, &workspace).unwrap();
        assert_eq!(progress(&project, &workspace).unwrap().verified, ["TASK-1"]);
        fs::write(workspace.join("unrelated.txt"), "unrelated").unwrap();
        assert_eq!(progress(&project, &workspace).unwrap().verified, ["TASK-1"]);
        fs::write(&input, "modified").unwrap();
        let report = progress(&project, &workspace).unwrap();
        assert_eq!(report.needs_verification, ["TASK-1"]);
        assert!(report.verification_issues[0].contains("stale"));
        assert!(apply_task_transition(&task, TaskStatus::Completed, &workspace).is_err());
        apply_task_transition(&task, TaskStatus::Verified, &workspace).unwrap();
        apply_task_transition(&task, TaskStatus::Completed, &workspace).unwrap();
        fs::remove_file(input).unwrap();
        assert!(handover(&project, &workspace)
            .unwrap()
            .contains("TASK-1: stale"));
        let stored = parse_planning(&task, &fs::read_to_string(&task).unwrap());
        assert_eq!(stored.status, Some(TaskStatus::Completed));
        apply_task_transition(&task, TaskStatus::InProgress, &workspace).unwrap();
    }
}
