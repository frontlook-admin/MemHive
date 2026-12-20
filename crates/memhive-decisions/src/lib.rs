//! Decision schema, lifecycle, supersession, and challenge.

use memhive_core::{ChallengeMode, DecisionStatus, MemHiveError, Result};
use memhive_parser::{parse_markdown, set_front_matter_fields, set_status, ParsedRecord};
use memhive_storage::{authorised_join, list_markdown, lock_project, write_markdown};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub path: PathBuf,
    pub id: Option<String>,
    pub title: Option<String>,
    pub topic: Option<String>,
    pub status: Option<DecisionStatus>,
    pub accepted_at: Option<String>,
    pub accepted_by: Option<String>,
    pub approval_evidence: Vec<String>,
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
    let dir = authorised_join(project_dir, Path::new("decisions"))?;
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
    let _lock = lock_project(project_dir)?;
    let previous_path = decision_path(project_dir, previous_path)?;
    let previous_text = fs::read_to_string(&previous_path)?;
    let previous = parse_decision(&previous_path, &previous_text);
    let previous_id = previous
        .id
        .as_deref()
        .filter(|id| valid_id(id))
        .ok_or_else(|| {
            MemHiveError::Validation("predecessor decision needs a stable id".to_string())
        })?;
    if previous.status != Some(DecisionStatus::Accepted) {
        return Err(MemHiveError::Validation(
            "only an accepted decision can have a proposed successor".to_string(),
        ));
    }
    if !valid_id(successor_id) {
        return Err(MemHiveError::PathEscape(PathBuf::from(successor_id)));
    }
    let successor_path = authorised_join(
        project_dir,
        &Path::new("decisions").join(format!("{successor_id}.md")),
    )?;
    if successor_path.exists()
        || load_decisions(project_dir)?
            .iter()
            .any(|record| record.id.as_deref() == Some(successor_id))
    {
        return Err(MemHiveError::Validation(format!(
            "successor already exists: {successor_id}"
        )));
    }
    let supersedes = format!("[{previous_id}]");
    let successor = set_front_matter_fields(
        successor_body,
        &[
            ("id", successor_id),
            ("status", "Proposed"),
            ("supersedes", &supersedes),
            ("superseded_by", "null"),
            ("accepted_at", "null"),
            ("accepted_by", "null"),
            ("approval_evidence", "null"),
        ],
    );
    write_markdown(&successor_path, &successor)?;
    Ok(successor_path)
}

pub fn apply_transition(path: &Path, to: DecisionStatus) -> Result<()> {
    let project_dir = path
        .ancestors()
        .skip(1)
        .find(|part| part.file_name().is_some_and(|name| name == "decisions"))
        .and_then(Path::parent)
        .ok_or_else(|| MemHiveError::PathEscape(path.to_path_buf()))?;
    let _lock = lock_project(project_dir)?;
    let path = decision_path(project_dir, path)?;
    let text = fs::read_to_string(&path)?;
    let record = parse_decision(&path, &text);
    let from = record.status.ok_or_else(|| {
        MemHiveError::Validation("decision status is missing; transition refused".to_string())
    })?;
    validate_transition(from, to)?;
    if to == DecisionStatus::Superseded {
        return Err(MemHiveError::Validation(
            "accept an approved successor to supersede this decision".to_string(),
        ));
    }
    if !matches!(to, DecisionStatus::Accepted | DecisionStatus::Deprecated) {
        return write_markdown(&path, &set_status(&text, to.as_str()));
    }

    let mut changes = vec![(
        path.clone(),
        Some(text.clone()),
        set_status(&text, to.as_str()),
    )];
    let mut removed = Vec::new();
    let mut predecessors = Vec::new();
    if to == DecisionStatus::Accepted {
        let id = record
            .id
            .as_deref()
            .filter(|id| valid_id(id))
            .ok_or_else(|| {
                MemHiveError::Validation("acceptance requires a stable decision id".to_string())
            })?;
        if !record.accepted_by.as_deref().is_some_and(known)
            || !record.accepted_at.as_deref().is_some_and(is_iso_date)
            || !record.approval_evidence.iter().any(|item| known(item))
        {
            return Err(MemHiveError::Validation(
                "acceptance requires accepted_by, a valid accepted_at date, and approval_evidence"
                    .to_string(),
            ));
        }
        let decisions = load_decisions(project_dir)?;
        unique_decision(&decisions, id)?;
        for predecessor in &record.supersedes {
            let previous = unique_decision(&decisions, predecessor)?;
            if previous.status != Some(DecisionStatus::Accepted) {
                return Err(MemHiveError::Validation(format!(
                    "predecessor is not accepted: {predecessor}"
                )));
            }
            if !removed.contains(&previous.path) {
                let old = fs::read_to_string(&previous.path)?;
                let updated = set_front_matter_fields(
                    &set_status(&old, DecisionStatus::Superseded.as_str()),
                    &[("superseded_by", id)],
                );
                changes.push((previous.path.clone(), Some(old), updated));
                removed.push(previous.path.clone());
                predecessors.push(previous.clone());
            }
        }
        if decisions.iter().any(|other| {
            other.status == Some(DecisionStatus::Accepted)
                && topic(other).eq_ignore_ascii_case(topic(&record))
                && !removed.contains(&other.path)
        }) {
            return Err(MemHiveError::Validation(
                "another accepted decision governs this topic; name it in supersedes".to_string(),
            ));
        }
        removed.push(path.clone());
    } else {
        removed.push(path.clone());
    }
    changes.extend(plan_updates(project_dir, &record, to, &predecessors)?);
    let current_path = authorised_join(project_dir, Path::new("CURRENT.md"))?;
    let current = match fs::read_to_string(&current_path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    let updated_current = update_current(
        current.as_deref().unwrap_or("# Current\n"),
        project_dir,
        &removed,
        (to == DecisionStatus::Accepted).then_some(&record),
    );
    if current.as_deref() != Some(&updated_current) {
        changes.push((current_path, current, updated_current));
    }
    for (index, (path, _, updated)) in changes.iter().enumerate() {
        if let Err(err) = write_markdown(path, updated) {
            for (path, old, _) in changes[..index].iter().rev() {
                let restored = if let Some(old) = old {
                    memhive_storage::write_atomic(path, old)
                } else {
                    fs::remove_file(path).map_err(Into::into)
                };
                if let Err(rollback) = restored {
                    return Err(MemHiveError::msg(format!(
                        "{err}; rollback failed for {}: {rollback}",
                        path.display()
                    )));
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

type RecordChange = (PathBuf, Option<String>, String);

fn plan_updates(
    project_dir: &Path,
    decision: &DecisionRecord,
    to: DecisionStatus,
    predecessors: &[DecisionRecord],
) -> Result<Vec<RecordChange>> {
    let id = decision
        .id
        .as_deref()
        .or_else(|| decision.path.file_stem()?.to_str());
    let Some(id) = id.filter(|id| valid_id(id)) else {
        return Ok(Vec::new());
    };
    let retired: BTreeSet<_> = if to == DecisionStatus::Deprecated {
        BTreeSet::from([id])
    } else {
        predecessors
            .iter()
            .filter_map(|record| record.id.as_deref())
            .collect()
    };
    let related: BTreeSet<_> = std::iter::once(decision)
        .chain(predecessors)
        .flat_map(|record| {
            record
                .related_tasks
                .iter()
                .chain(&record.related_requirements)
        })
        .map(String::as_str)
        .collect();
    let review = if to == DecisionStatus::Deprecated {
        format!("Review deprecated decision {id}")
    } else if retired.is_empty() {
        format!("Review accepted decision {id}")
    } else {
        format!(
            "Review decision {id} replacing {}",
            retired.iter().copied().collect::<Vec<_>>().join(" and ")
        )
    };

    let mut plans = Vec::new();
    for folder in ["planning", "requirements"] {
        let dir = authorised_join(project_dir, Path::new(folder))?;
        for relative in list_markdown(&dir)? {
            let path = dir.join(relative);
            let text = fs::read_to_string(&path)?;
            let parsed = parse_markdown(&text);
            let Some(matter) = parsed.front_matter else {
                continue;
            };
            let links = matter.list("related_decisions");
            let direct = parsed.id.as_deref().is_some_and(|id| related.contains(id))
                || links
                    .iter()
                    .any(|link| retired.contains(link.as_str()) || link == id);
            plans.push((path, text, parsed.id, matter, links, direct));
        }
    }
    let affected: BTreeSet<_> = plans
        .iter()
        .filter(|(_, _, _, _, _, direct)| *direct)
        .filter_map(|(_, _, record_id, _, _, _)| record_id.clone())
        .collect();
    let mut related_ids = affected.clone();
    for (_, _, _, matter, _, direct) in &plans {
        if *direct {
            related_ids.extend(matter.list("related_tasks"));
            related_ids.extend(matter.list("related_requirements"));
        }
    }
    let mut changes = Vec::new();
    for (path, text, record_id, matter, mut links, direct) in plans {
        let connected = record_id.is_some_and(|id| related_ids.contains(&id))
            || matter
                .list("related_tasks")
                .into_iter()
                .chain(matter.list("related_requirements"))
                .any(|id| affected.contains(&id));
        if !direct && !connected {
            continue;
        }
        let mut reviews = matter.list("pending_decision_reviews");
        if !reviews.contains(&review) {
            reviews.push(review.clone());
        }
        let reviews = serde_json::to_string(&reviews)?;
        let mut fields = vec![("pending_decision_reviews", reviews.as_str())];
        if matter.get("verification_fingerprint").is_some() {
            fields.push(("verification_invalidated_by", &review));
        }
        if direct {
            links.retain(|link| !retired.contains(link.as_str()));
            if to == DecisionStatus::Accepted && !links.iter().any(|link| link == id) {
                links.push(id.to_string());
            }
        }
        let links = serde_json::to_string(&links)?;
        if direct {
            fields.push(("related_decisions", &links));
        }
        let updated = set_front_matter_fields(&text, &fields);
        changes.push((path, Some(text), updated));
    }
    Ok(changes)
}

fn decision_path(project_dir: &Path, path: &Path) -> Result<PathBuf> {
    let dir = authorised_join(project_dir, Path::new("decisions"))?;
    let relative = path
        .strip_prefix(&dir)
        .map_err(|_| MemHiveError::PathEscape(path.to_path_buf()))?;
    authorised_join(&dir, relative)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

pub fn find_decision(project_dir: &Path, id: &str) -> Result<PathBuf> {
    Ok(unique_decision(&load_decisions(project_dir)?, id)?
        .path
        .clone())
}

fn unique_decision<'a>(records: &'a [DecisionRecord], id: &str) -> Result<&'a DecisionRecord> {
    if !valid_id(id) {
        return Err(MemHiveError::PathEscape(PathBuf::from(id)));
    }
    let mut matches = records.iter().filter(|record| {
        record.id.as_deref() == Some(id)
            || (record.id.is_none() && record.path.file_stem().is_some_and(|name| name == id))
    });
    let record = matches
        .next()
        .ok_or_else(|| MemHiveError::msg(format!("unknown decision: {id}")))?;
    if matches.next().is_some() {
        return Err(MemHiveError::Validation(format!(
            "ambiguous decision id: {id}"
        )));
    }
    Ok(record)
}

fn topic(record: &DecisionRecord) -> &str {
    record
        .topic
        .as_deref()
        .or(record.title.as_deref())
        .or(record.id.as_deref())
        .unwrap_or("decision")
}

fn update_current(
    current: &str,
    project_dir: &Path,
    removed: &[PathBuf],
    accepted: Option<&DecisionRecord>,
) -> String {
    let relative = |path: &Path| {
        path.strip_prefix(project_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let removed: Vec<_> = removed.iter().map(|path| relative(path)).collect();
    let mut updated = String::new();
    for line in current.split_inclusive('\n') {
        let parsed = parse_markdown(line);
        let remove = parsed.links.iter().any(|link| {
            let link = link
                .split('#')
                .next()
                .unwrap_or(link)
                .trim_start_matches("./")
                .replace('\\', "/");
            removed.contains(&link)
        });
        if !remove {
            updated.push_str(line);
        }
    }
    if let Some(record) = accepted {
        let path = relative(&record.path);
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&format!("- {}: [{path}]({path})\n", topic(record)));
    }
    updated
}

pub fn challenge(
    project_dir: &Path,
    proposal: &str,
    mode: ChallengeMode,
    authorised_revision: bool,
) -> Result<ChallengeResult> {
    let decisions: Vec<_> = load_decisions(project_dir)?
        .into_iter()
        .filter(|record| record.status == Some(DecisionStatus::Accepted))
        .collect();
    if decisions.is_empty() {
        return Ok(ChallengeResult {
            class: ConflictClass::InsufficientEvidence,
            mode,
            records: Vec::new(),
            summary: "insufficient evidence: no accepted decision records".to_string(),
            questions: Vec::new(),
        });
    }
    if authorised_revision {
        let records = decisions.iter().map(|item| item.path.clone()).collect();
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
        let title = decision.title.clone().unwrap_or_default();
        let title_hit = [title.as_str(), topic(decision)]
            .into_iter()
            .any(|term| !term.is_empty() && proposal_lower.contains(&term.to_ascii_lowercase()));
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
            if class != ConflictClass::HardConflict {
                class = ConflictClass::PotentialConflict;
            }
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
    questions.dedup();
    Ok(ChallengeResult {
        class,
        mode,
        records,
        summary: notes.join("; "),
        questions,
    })
}

pub fn why(project_dir: &Path, query: &str) -> Result<String> {
    let mut decisions = load_decisions(project_dir)?;
    let current = authorised_join(project_dir, Path::new("CURRENT.md"))?;
    let current_links = if current.exists() {
        parse_markdown(&fs::read_to_string(current)?).links
    } else {
        Vec::new()
    };
    decisions.sort_by_key(|decision| {
        let relative = decision
            .path
            .strip_prefix(project_dir)
            .unwrap_or(&decision.path);
        let relative = relative.to_string_lossy().replace('\\', "/");
        let is_current = decision.status == Some(DecisionStatus::Accepted)
            && current_links
                .iter()
                .any(|link| link.trim_start_matches("./") == relative);
        (
            !is_current,
            decision.status != Some(DecisionStatus::Accepted),
        )
    });
    let needle = query.trim().to_ascii_lowercase();
    let terms: Vec<_> = needle
        .split(|ch: char| !ch.is_alphanumeric() && ch != '-')
        .filter(|term| {
            !term.is_empty()
                && !matches!(
                    *term,
                    "why"
                        | "how"
                        | "did"
                        | "do"
                        | "we"
                        | "the"
                        | "is"
                        | "was"
                        | "choose"
                        | "chosen"
                        | "select"
                        | "decision"
                        | "decisions"
                        | "history"
                        | "timeline"
                        | "about"
                )
        })
        .collect();
    let mut lines = Vec::new();
    for decision in decisions
        .into_iter()
        .filter(|decision| {
            let hay = format!(
                "{} {} {} {}",
                decision.id.as_deref().unwrap_or_default(),
                decision.title.as_deref().unwrap_or_default(),
                decision.topic.as_deref().unwrap_or_default(),
                decision.body
            )
            .to_ascii_lowercase();
            hay.contains(&needle) || terms.iter().all(|term| hay.contains(term))
        })
        .take(8)
    {
        let rationale = ["Reasoning", "Rejection Reasons", "Decision", "Context"]
            .into_iter()
            .filter_map(|heading| {
                let text = section_lines(&decision.body, heading).join(" ");
                (!text.is_empty()).then_some(text)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let evidence = if rationale.is_empty() {
            first_paragraph(&decision.body)
        } else {
            rationale
        };
        lines.push(format!(
            "{} {} {:?}\n{}",
            decision.path.display(),
            decision.id.unwrap_or_else(|| "-".to_string()),
            decision.status,
            evidence.chars().take(800).collect::<String>()
        ));
        if !decision.rejected_alternatives.is_empty() {
            lines.push(format!(
                "rejected: {}",
                decision.rejected_alternatives.join("; ")
            ));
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
        topic: matter
            .and_then(|item| item.get("topic"))
            .map(str::to_string),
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
        approval_evidence: matter
            .map(|matter| {
                let mut evidence = matter.list("approval_evidence");
                evidence.extend(matter.get("approval_evidence").map(str::to_string));
                evidence
            })
            .unwrap_or_default(),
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
        assumptions: section_lines(text, "Assumptions"),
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

fn section_lines(text: &str, heading: &str) -> Vec<String> {
    let mut capture = false;
    let mut items = Vec::new();
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            capture = title.trim().eq_ignore_ascii_case(heading);
            continue;
        }
        let line = line.trim();
        if capture && !line.is_empty() {
            items.push(line.trim_start_matches("- ").to_string());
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

fn known(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "unknown" | "pending" | "none" | "n/a"
        )
}

fn is_iso_date(value: &str) -> bool {
    let parts: Vec<_> = value.split('-').collect();
    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    let year: u32 = parts[0].parse().unwrap_or(0);
    let month: u32 = parts[1].parse().unwrap_or(0);
    let day: u32 = parts[2].parse().unwrap_or(0);
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

fn conflicting_current_governors(project_dir: &Path) -> Result<Option<String>> {
    let current = authorised_join(project_dir, Path::new("CURRENT.md"))?;
    if !current.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(current)?;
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
    fn successor_supersedes_predecessor_only_after_approval() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let previous = project.join("decisions").join("DEC-0001.md");
        fs::write(&previous, accepted_decision()).unwrap();
        let requirement = project.join("requirements/REQ-1.md");
        let requirement_text =
            "---\nid: REQ-1\nstatus: Accepted\nrelated_decisions: [DEC-0001]\n---\n# Keep data\n";
        fs::write(&requirement, requirement_text).unwrap();
        let linked = project.join("planning/TASK-1.md");
        let linked_text = "---\nid: TASK-1\nstatus: Completed\nrelated_requirements: [REQ-1]\nverification_fingerprint: v1:original\n---\n# Store data\n";
        fs::write(&linked, linked_text).unwrap();
        let unrelated = project.join("planning/TASK-2.md");
        let unrelated_text = "---\nid: TASK-2\nstatus: Ready\n---\n# Update readme\n";
        fs::write(&unrelated, unrelated_text).unwrap();
        let current = project.join("CURRENT.md");
        fs::write(
            &current,
            "# Current\n\n- Database: [SQLite](./decisions/DEC-0001.md)\n",
        )
        .unwrap();
        let successor = create_successor(
            &project,
            &previous,
            "DEC-0002",
            "# Database Selection\n\nUse SQLite with WAL.\n",
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&previous).unwrap(), accepted_decision());
        assert_eq!(fs::read_to_string(&requirement).unwrap(), requirement_text);
        assert_eq!(fs::read_to_string(&linked).unwrap(), linked_text);
        assert!(fs::read_to_string(&current)
            .unwrap()
            .contains("DEC-0001.md"));
        assert_eq!(
            parse_decision(&successor, &fs::read_to_string(&successor).unwrap()).status,
            Some(DecisionStatus::Proposed)
        );
        apply_transition(&successor, DecisionStatus::UnderReview).unwrap();
        assert!(apply_transition(&successor, DecisionStatus::Accepted).is_err());
        let reviewed = fs::read_to_string(&successor).unwrap();
        fs::write(
            &successor,
            set_front_matter_fields(
                &reviewed,
                &[
                    ("accepted_by", "user"),
                    ("accepted_at", "2026-12-20"),
                    ("approval_evidence", "Review 42"),
                ],
            ),
        )
        .unwrap();
        apply_transition(&successor, DecisionStatus::Accepted).unwrap();
        let old = fs::read_to_string(&previous).unwrap();
        let new = fs::read_to_string(&successor).unwrap();
        assert_eq!(
            parse_decision(&previous, &old).status,
            Some(DecisionStatus::Superseded)
        );
        assert_eq!(
            parse_decision(&previous, &old).superseded_by.as_deref(),
            Some("DEC-0002")
        );
        assert_eq!(parse_decision(&successor, &new).supersedes, ["DEC-0001"]);
        let links = parse_markdown(&fs::read_to_string(current).unwrap()).links;
        assert_eq!(links, ["decisions/DEC-0002.md"]);
        let requirement = parse_markdown(&fs::read_to_string(requirement).unwrap());
        assert_eq!(
            requirement.front_matter.unwrap().list("related_decisions"),
            ["DEC-0002"]
        );
        let task = parse_markdown(&fs::read_to_string(linked).unwrap());
        assert_eq!(task.task_status, Some(memhive_core::TaskStatus::Completed));
        let task = task.front_matter.unwrap();
        assert_eq!(
            task.list("pending_decision_reviews"),
            ["Review decision DEC-0002 replacing DEC-0001"]
        );
        assert!(task.get("verification_invalidated_by").is_some());
        assert_eq!(fs::read_to_string(unrelated).unwrap(), unrelated_text);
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
