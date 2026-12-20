//! Decision schema, lifecycle, supersession, and challenge.

use memhive_core::{ChallengeMode, DecisionStatus, MemHiveError, Result};
use memhive_parser::{parse_markdown, ParsedRecord};
use memhive_storage::{list_markdown, write_markdown};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub path: PathBuf,
    pub id: Option<String>,
    pub title: Option<String>,
    pub status: Option<DecisionStatus>,
    pub accepted_at: Option<String>,
    pub accepted_by: Option<String>,
    pub supersedes: Vec<String>,
    pub superseded_by: Option<String>,
    pub related_requirements: Vec<String>,
    pub related_tasks: Vec<String>,
    pub related_decisions: Vec<String>,
    pub rejected_alternatives: Vec<String>,
    pub assumptions: Vec<String>,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictClass {
    Compatible,
    PotentialConflict,
    HardConflict,
    IntentionalRevision,
    InsufficientEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChallengeResult {
    pub class: ConflictClass,
    pub mode: ChallengeMode,
    pub records: Vec<PathBuf>,
    pub summary: String,
    pub questions: Vec<String>,
}

pub fn parse_decision(path: &Path, text: &str) -> DecisionRecord {
    let parsed = parse_markdown(text);
    decision_from_parsed(path, &parsed, text)
}

pub fn load_decisions(project_dir: &Path) -> Result<Vec<DecisionRecord>> {
    let dir = project_dir.join("decisions");
    let mut records = Vec::new();
    if !dir.exists() {
        return Ok(records);
    }
    for relative in list_markdown(&dir)? {
        let path = dir.join(&relative);
        let text = fs::read_to_string(&path)?;
        records.push(parse_decision(&path, &text));
    }
    Ok(records)
}

pub fn validate_transition(from: DecisionStatus, to: DecisionStatus) -> Result<()> {
    if from.can_transition(to) {
        Ok(())
    } else {
        Err(MemHiveError::Validation(format!(
            "illegal decision transition: {} -> {}",
            from.as_str(),
            to.as_str()
        )))
    }
}

pub fn refuse_silent_rewrite(existing: &str, proposed: &str) -> Result<()> {
    let current = parse_markdown(existing);
    if current.decision_status != Some(DecisionStatus::Accepted)
        && current.status != Some(memhive_core::RecordStatus::Accepted)
    {
        return Ok(());
    }
    if material_change(existing, proposed) {
        return Err(MemHiveError::Validation(
            "accepted decisions cannot be silently rewritten; create a successor".to_string(),
        ));
    }
    Ok(())
}

pub fn write_decision(path: &Path, proposed: &str) -> Result<()> {
    if path.exists() {
        let existing = fs::read_to_string(path)?;
        refuse_silent_rewrite(&existing, proposed)?;
    }
    write_markdown(path, proposed)
}

pub fn create_successor(
    project_dir: &Path,
    previous_path: &Path,
    successor_id: &str,
    successor_body: &str,
) -> Result<PathBuf> {
    let previous_text = fs::read_to_string(previous_path)?;
    let previous = parse_decision(previous_path, &previous_text);
    let previous_id = previous
        .id
        .clone()
        .ok_or_else(|| MemHiveError::msg("predecessor decision is missing an id"))?;
    if previous.status != Some(DecisionStatus::Accepted) {
        return Err(MemHiveError::Validation(
            "only an accepted decision can be superseded".to_string(),
        ));
    }
    validate_transition(DecisionStatus::Accepted, DecisionStatus::Superseded)?;
    if successor_id.is_empty()
        || successor_id.contains("..")
        || successor_id.contains('/')
        || successor_id.contains('\\')
    {
        return Err(MemHiveError::PathEscape(PathBuf::from(successor_id)));
    }
    let successor_path = memhive_storage::authorised_join(
        project_dir,
        Path::new("decisions")
            .join(format!("{successor_id}.md"))
            .as_path(),
    )?;
    if successor_path.exists() {
        return Err(MemHiveError::msg(format!(
            "successor already exists: {}",
            successor_path.display()
        )));
    }
    let successor = force_proposed_successor(
        successor_body,
        successor_id,
        std::slice::from_ref(&previous_id),
    );
    write_markdown(&successor_path, &successor)?;
    let updated_previous = mark_superseded(&previous_text, successor_id);
    write_markdown(previous_path, &updated_previous)?;
    let topic = previous
        .title
        .clone()
        .unwrap_or_else(|| previous_id.clone());
    update_current_after_governance(project_dir, &topic, &successor_path)?;
    Ok(successor_path)
}

pub fn apply_transition(path: &Path, to: DecisionStatus) -> Result<()> {
    let text = fs::read_to_string(path)?;
    let parsed = parse_markdown(&text);
    let from = parsed.decision_status.ok_or_else(|| {
        MemHiveError::Validation("decision status is missing; transition refused".to_string())
    })?;
    validate_transition(from, to)?;
    if to == DecisionStatus::Accepted {
        let accepted_by = parsed
            .front_matter
            .as_ref()
            .and_then(|matter| matter.get("accepted_by"));
        let accepted_at = parsed
            .front_matter
            .as_ref()
            .and_then(|matter| matter.get("accepted_at"));
        let accepted_by_ok = accepted_by.is_some_and(|value| !value.trim().is_empty());
        let accepted_at_ok = accepted_at.is_some_and(is_iso_date);
        if !accepted_by_ok || !accepted_at_ok {
            return Err(MemHiveError::Validation(
                "acceptance requires accepted_by and accepted_at evidence".to_string(),
            ));
        }
    }
    let updated = replace_status(&text, to);
    write_markdown(path, &updated)?;
    if matches!(to, DecisionStatus::Accepted | DecisionStatus::Superseded) {
        if let Some(project_dir) = path.parent().and_then(Path::parent) {
            let topic = parsed
                .title
                .clone()
                .or(parsed.id.clone())
                .unwrap_or_else(|| "decision".to_string());
            update_current_after_governance(project_dir, &topic, path)?;
        }
    }
    Ok(())
}

pub fn find_decision(project_dir: &Path, id: &str) -> Result<PathBuf> {
    if id.contains("..") || id.contains('/') || id.contains('\\') {
        return Err(MemHiveError::PathEscape(PathBuf::from(id)));
    }
    let direct = memhive_storage::authorised_join(
        project_dir,
        Path::new("decisions").join(format!("{id}.md")).as_path(),
    )?;
    if direct.exists() {
        return Ok(direct);
    }
    for record in load_decisions(project_dir)? {
        if record.id.as_deref() == Some(id) {
            return Ok(record.path);
        }
    }
    Err(MemHiveError::msg(format!("unknown decision: {id}")))
}

pub fn update_current_after_governance(
    project_dir: &Path,
    topic: &str,
    record: &Path,
) -> Result<()> {
    let current_path = project_dir.join("CURRENT.md");
    let current = if current_path.exists() {
        fs::read_to_string(&current_path)?
    } else {
        "# Current\n".to_string()
    };
    let relative = record
        .strip_prefix(project_dir)
        .unwrap_or(record)
        .to_string_lossy()
        .replace('\\', "/");
    let line = format!("- {topic}: [{relative}]({relative})");
    let topic_prefix = format!("- {topic}:");
    let mut replaced = false;
    let mut lines: Vec<String> = current
        .lines()
        .map(|existing| {
            if existing.trim_start().starts_with(&topic_prefix) {
                replaced = true;
                line.clone()
            } else {
                existing.to_string()
            }
        })
        .collect();
    if !replaced {
        lines.push(line);
    }
    let mut updated = lines.join("\n");
    updated.push('\n');
    write_markdown(&current_path, &updated)?;
    Ok(())
}

pub fn challenge(
    project_dir: &Path,
    proposal: &str,
    mode: ChallengeMode,
    authorised_revision: bool,
) -> Result<ChallengeResult> {
    let decisions = load_decisions(project_dir)?;
    if decisions.is_empty() {
        return Ok(ChallengeResult {
            class: ConflictClass::InsufficientEvidence,
            mode,
            records: Vec::new(),
            summary: "insufficient evidence: no decision records".to_string(),
            questions: Vec::new(),
        });
    }
    if authorised_revision {
        let records = decisions
            .iter()
            .filter(|item| item.status == Some(DecisionStatus::Accepted))
            .map(|item| item.path.clone())
            .collect();
        return Ok(ChallengeResult {
            class: ConflictClass::IntentionalRevision,
            mode,
            records,
            summary: "authorised revision is not blocked by a historical decision".to_string(),
            questions: Vec::new(),
        });
    }

    let proposal_lower = proposal.to_ascii_lowercase();
    let mut records = Vec::new();
    let mut questions = Vec::new();
    let mut class = ConflictClass::Compatible;
    let mut notes = Vec::new();

    for decision in &decisions {
        if decision.status != Some(DecisionStatus::Accepted) {
            continue;
        }
        let title = decision.title.clone().unwrap_or_default();
        let title_hit = !title.is_empty() && proposal_lower.contains(&title.to_ascii_lowercase());
        let rejected_hit = decision.rejected_alternatives.iter().any(|alt| {
            let needle = alt.to_ascii_lowercase();
            !needle.is_empty() && proposal_lower.contains(&needle)
        });
        let reversal = proposal_lower.contains("instead")
            || proposal_lower.contains("replace")
            || proposal_lower.contains("switch")
            || proposal_lower.contains("reverse");
        if rejected_hit {
            class = ConflictClass::HardConflict;
            records.push(decision.path.clone());
            notes.push(format!(
                "proposal reuses a rejected alternative from {}",
                decision.path.display()
            ));
            if mode != ChallengeMode::Passive && !already_answered(proposal, "constraint") {
                questions.push(
                    "Have the constraints that rejected this alternative changed?".to_string(),
                );
            }
        } else if title_hit && reversal {
            class = ConflictClass::PotentialConflict;
            records.push(decision.path.clone());
            notes.push(format!(
                "proposal may reverse accepted decision {}",
                decision.path.display()
            ));
            if mode != ChallengeMode::Passive && !already_answered(proposal, "why") {
                questions
                    .push("What measurable problem requires revisiting this decision?".to_string());
            }
        }
        if mode == ChallengeMode::Architect {
            records.push(decision.path.clone());
        }
    }

    if let Some(conflict) = conflicting_current_governors(project_dir)? {
        class = ConflictClass::HardConflict;
        notes.push(conflict);
        records.push(project_dir.join("CURRENT.md"));
    }

    if class == ConflictClass::Compatible {
        notes.push("no accepted decision conflict detected".to_string());
    }
    if mode == ChallengeMode::Passive {
        questions.clear();
    }
    records.sort();
    records.dedup();
    Ok(ChallengeResult {
        class,
        mode,
        records,
        summary: notes.join("; "),
        questions,
    })
}

pub fn why(project_dir: &Path, query: &str) -> Result<String> {
    let decisions = load_decisions(project_dir)?;
    let needle = query.to_ascii_lowercase();
    let mut lines = Vec::new();
    for decision in decisions {
        let hay = format!(
            "{} {} {}",
            decision.id.clone().unwrap_or_default(),
            decision.title.clone().unwrap_or_default(),
            decision.body
        )
        .to_ascii_lowercase();
        if needle.is_empty() || hay.contains(&needle) {
            lines.push(format!(
                "{} {} {:?}\n{}",
                decision.path.display(),
                decision.id.unwrap_or_else(|| "-".to_string()),
                decision.status,
                first_paragraph(&decision.body)
            ));
            if !decision.rejected_alternatives.is_empty() {
                lines.push(format!(
                    "rejected: {}",
                    decision.rejected_alternatives.join("; ")
                ));
            }
        }
    }
    if lines.is_empty() {
        Ok("insufficient evidence: no matching decision".to_string())
    } else {
        Ok(lines.join("\n\n"))
    }
}

fn decision_from_parsed(path: &Path, parsed: &ParsedRecord, text: &str) -> DecisionRecord {
    let matter = parsed.front_matter.as_ref();
    DecisionRecord {
        path: path.to_path_buf(),
        id: parsed.id.clone(),
        title: parsed.title.clone(),
        status: parsed.decision_status.or_else(|| {
            parsed.status.and_then(|status| match status {
                memhive_core::RecordStatus::Proposed => Some(DecisionStatus::Proposed),
                memhive_core::RecordStatus::Accepted => Some(DecisionStatus::Accepted),
                memhive_core::RecordStatus::Rejected => Some(DecisionStatus::Rejected),
                memhive_core::RecordStatus::Superseded => Some(DecisionStatus::Superseded),
                _ => None,
            })
        }),
        accepted_at: matter.and_then(|item| item.get("accepted_at").map(str::to_string)),
        accepted_by: matter.and_then(|item| item.get("accepted_by").map(str::to_string)),
        supersedes: matter
            .map(|item| item.list("supersedes"))
            .unwrap_or_default(),
        superseded_by: matter.and_then(|item| item.get("superseded_by").map(str::to_string)),
        related_requirements: matter
            .map(|item| item.list("related_requirements"))
            .unwrap_or_default(),
        related_tasks: matter
            .map(|item| item.list("related_tasks"))
            .unwrap_or_default(),
        related_decisions: matter
            .map(|item| item.list("related_decisions"))
            .unwrap_or_default(),
        rejected_alternatives: rejected_alternatives(text),
        assumptions: section_bullets(text, "Assumptions"),
        body: parsed.body.clone(),
    }
}

fn rejected_alternatives(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current_name = None;
    let mut rejected = false;
    let mut saw_outcome = false;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("### ") {
            if rejected {
                if let Some(value) = current_name.take() {
                    found.push(value);
                }
            }
            current_name = Some(name.trim().to_string());
            rejected = false;
            saw_outcome = false;
        }
        let lowered = line.to_ascii_lowercase();
        if lowered.contains("outcome:") {
            saw_outcome = true;
            if lowered.contains("reject") {
                rejected = true;
            }
        } else if saw_outcome && lowered.contains("reject") {
            rejected = true;
        }
        if let Some(value) = line.strip_prefix("Rejected alternative:") {
            found.push(value.trim().to_string());
        }
    }
    if rejected {
        if let Some(value) = current_name {
            found.push(value);
        }
    }
    found
}

fn section_bullets(text: &str, heading: &str) -> Vec<String> {
    let mut capture = false;
    let mut items = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            capture = line.trim() == format!("## {heading}");
            continue;
        }
        if capture {
            if let Some(item) = line.trim().strip_prefix("- ") {
                items.push(item.to_string());
            }
        }
    }
    items
}

fn material_change(existing: &str, proposed: &str) -> bool {
    normalize_record(existing) != normalize_record(proposed)
}

fn normalize_record(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn force_proposed_successor(body: &str, id: &str, supersedes: &[String]) -> String {
    let parsed = parse_markdown(body);
    let title = parsed.title.unwrap_or_else(|| id.to_string());
    let supersede_list = if supersedes.is_empty() {
        "[]".to_string()
    } else {
        format!("[{}]", supersedes.join(", "))
    };
    format!(
        "---\nid: {id}\ntitle: {title}\nstatus: proposed\nsupersedes: {supersede_list}\nsuperseded_by: null\n---\n\n{}",
        parsed.body.trim_start()
    )
}

fn is_iso_date(value: &str) -> bool {
    let value = value.trim();
    value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value.chars().enumerate().all(|(index, ch)| {
            if index == 4 || index == 7 {
                ch == '-'
            } else {
                ch.is_ascii_digit()
            }
        })
}

fn mark_superseded(text: &str, successor_id: &str) -> String {
    let mut updated = replace_status(text, DecisionStatus::Superseded);
    if updated.contains("superseded_by:") {
        updated = updated
            .lines()
            .map(|line| {
                if line.trim_start().starts_with("superseded_by:") {
                    format!("superseded_by: {successor_id}")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.ends_with('\n') {
            updated.push('\n');
        }
        updated
    } else if updated.trim_start().starts_with("---") {
        updated.replacen("---\n", &format!("---\nsuperseded_by: {successor_id}\n"), 1)
    } else {
        format!("Status: Superseded\nsuperseded_by: {successor_id}\n\n{updated}")
    }
}

fn replace_status(text: &str, status: DecisionStatus) -> String {
    let mut replaced = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            if !replaced && line.trim_start().starts_with("status:") {
                replaced = true;
                format!("status: {}", status.as_str().to_ascii_lowercase())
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

fn conflicting_current_governors(project_dir: &Path) -> Result<Option<String>> {
    let current = project_dir.join("CURRENT.md");
    if !current.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(current)?;
    let parsed = parse_markdown(&text);
    let mut topics = std::collections::BTreeMap::<String, usize>::new();
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("- ") {
            if let Some((topic, _)) = rest.split_once(':') {
                *topics.entry(topic.trim().to_ascii_lowercase()).or_default() += 1;
            }
        }
    }
    if topics.values().any(|count| *count > 1) {
        return Ok(Some(
            "CURRENT.md lists conflicting governors for the same topic".to_string(),
        ));
    }
    let _ = parsed;
    Ok(None)
}

fn already_answered(proposal: &str, marker: &str) -> bool {
    proposal.to_ascii_lowercase().contains(marker)
}

fn first_paragraph(body: &str) -> String {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memhive_storage::{initialise_project, initialise_root};

    fn accepted_decision() -> &'static str {
        "---\nid: DEC-0001\ntitle: Database Selection\nstatus: accepted\naccepted_at: 2026-01-01\naccepted_by: user\nsupersedes: []\nsuperseded_by: null\n---\n\n# Database Selection\n\n## Decision\n\nUse SQLite.\n\n## Considered Alternatives\n\n### Postgres cluster\n\nOutcome:\nRejected.\n\nReason:\nOperational cost.\n"
    }

    #[test]
    fn parses_decision_schema_without_inventing_fields() {
        let record = parse_decision(Path::new("decisions/DEC-0001.md"), accepted_decision());
        assert_eq!(record.id.as_deref(), Some("DEC-0001"));
        assert_eq!(record.status, Some(DecisionStatus::Accepted));
        assert_eq!(record.accepted_by.as_deref(), Some("user"));
        assert!(record.related_tasks.is_empty());
        assert!(record
            .rejected_alternatives
            .iter()
            .any(|item| item.contains("Postgres")));
    }

    #[test]
    fn illegal_transition_is_rejected() {
        let err =
            validate_transition(DecisionStatus::Proposed, DecisionStatus::Accepted).unwrap_err();
        assert!(err.to_string().contains("illegal decision transition"));
    }

    #[test]
    fn accepted_rewrite_is_refused() {
        let err = refuse_silent_rewrite(
            accepted_decision(),
            "---\nid: DEC-0001\nstatus: accepted\n---\n\n# Database Selection\n\nUse Postgres.\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("silently rewritten"));
    }

    #[test]
    fn successor_supersedes_predecessor() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let previous = project.join("decisions").join("DEC-0001.md");
        fs::write(&previous, accepted_decision()).unwrap();
        let successor = create_successor(
            &project,
            &previous,
            "DEC-0002",
            "# Database Selection\n\nUse SQLite with WAL.\n",
        )
        .unwrap();
        let old = fs::read_to_string(&previous).unwrap();
        let new = fs::read_to_string(&successor).unwrap();
        assert!(old.to_ascii_lowercase().contains("superseded"));
        assert!(old.contains("DEC-0002"));
        assert!(new.contains("DEC-0001"));
    }

    #[test]
    fn rejected_alternative_is_recalled_by_challenge() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("decisions").join("DEC-0001.md"),
            accepted_decision(),
        )
        .unwrap();
        let result = challenge(
            &project,
            "Switch to Postgres cluster instead of SQLite",
            ChallengeMode::Balanced,
            false,
        )
        .unwrap();
        assert_eq!(result.class, ConflictClass::HardConflict);
        assert!(!result.records.is_empty());
    }

    #[test]
    fn passive_challenge_surfaces_the_decision_without_questions() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("decisions").join("DEC-0001.md"),
            accepted_decision(),
        )
        .unwrap();
        let result = challenge(
            &project,
            "Switch to Postgres cluster instead of SQLite",
            ChallengeMode::Passive,
            false,
        )
        .unwrap();
        assert_eq!(result.class, ConflictClass::HardConflict);
        assert!(!result.records.is_empty());
        assert!(result.questions.is_empty());
    }

    #[test]
    fn balanced_challenge_skips_already_answered_questions() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("decisions").join("DEC-0001.md"),
            accepted_decision(),
        )
        .unwrap();
        let result = challenge(
            &project,
            "Switch to Postgres cluster because the operational constraint changed",
            ChallengeMode::Balanced,
            false,
        )
        .unwrap();
        assert_eq!(result.class, ConflictClass::HardConflict);
        assert!(result.questions.is_empty());
    }

    #[test]
    fn authorised_revision_is_not_blocked() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        fs::write(
            project.join("decisions").join("DEC-0001.md"),
            accepted_decision(),
        )
        .unwrap();
        let result = challenge(
            &project,
            "Switch to Postgres cluster",
            ChallengeMode::Balanced,
            true,
        )
        .unwrap();
        assert_eq!(result.class, ConflictClass::IntentionalRevision);
    }
}
