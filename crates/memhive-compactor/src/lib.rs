//! Knowledge auditing and reviewed compaction. Audits never rewrite files.

use memhive_core::Result;
use memhive_storage::list_markdown;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    pub files: usize,
    pub bytes: u64,
    pub estimated_tokens: u64,
    pub duplicate_paragraphs: usize,
    pub large_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactPlan {
    pub path: PathBuf,
    pub original_tokens: u64,
    pub proposed_tokens: u64,
    pub proposed: String,
}

pub fn audit(root: &Path) -> Result<AuditReport> {
    let files = list_markdown(root)?;
    let mut bytes = 0;
    let mut tokens = 0;
    let mut paragraphs: HashMap<String, usize> = HashMap::new();
    let mut large_files = Vec::new();
    for relative in &files {
        let path = root.join(relative);
        let text = fs::read_to_string(&path)?;
        bytes += text.len() as u64;
        let file_tokens = estimate_tokens(&text);
        tokens += file_tokens;
        if file_tokens > 2000 {
            large_files.push(relative.clone());
        }
        for paragraph in text.split("\n\n") {
            let key = paragraph.trim().to_string();
            if !key.is_empty() {
                *paragraphs.entry(key).or_insert(0) += 1;
            }
        }
    }
    let duplicate_paragraphs = paragraphs.values().filter(|count| **count > 1).count();
    Ok(AuditReport {
        files: files.len(),
        bytes,
        estimated_tokens: tokens,
        duplicate_paragraphs,
        large_files,
    })
}

/// Apply a reviewed deterministic compaction. Callers must pass explicit review.
pub fn apply_reviewed(root: &Path) -> Result<Vec<CompactPlan>> {
    let plans = plan_compact(root)?;
    let mut applied = Vec::new();
    for plan in plans {
        if plan.path.file_name().and_then(|name| name.to_str()) == Some("CURRENT.md") {
            continue;
        }
        let original = fs::read_to_string(root.join(&plan.path))?;
        if protected_record(&plan.path, &original)
            || deterministic_compact(&original) != plan.proposed
        {
            continue;
        }
        memhive_storage::write_markdown(&root.join(&plan.path), &plan.proposed)?;
        applied.push(plan);
    }
    Ok(applied)
}

/// Deterministic dry-run plan. Does not write files.
pub fn plan_compact(root: &Path) -> Result<Vec<CompactPlan>> {
    let mut plans = Vec::new();
    for relative in list_markdown(root)? {
        let path = root.join(&relative);
        let original = fs::read_to_string(&path)?;
        if protected_record(&relative, &original) {
            continue;
        }
        let proposed = deterministic_compact(&original);
        if proposed != original {
            plans.push(CompactPlan {
                path: relative,
                original_tokens: estimate_tokens(&original),
                proposed_tokens: estimate_tokens(&proposed),
                proposed,
            });
        }
    }
    Ok(plans)
}

fn protected_record(path: &Path, text: &str) -> bool {
    use memhive_core::{DecisionStatus, RecordStatus};
    let parsed = memhive_parser::parse_markdown(text);
    path.file_name().is_some_and(|name| name == "CURRENT.md")
        || parsed.status == Some(RecordStatus::Accepted)
        || (path
            .components()
            .any(|part| part.as_os_str() == "decisions")
            && matches!(
                parsed.decision_status,
                Some(
                    DecisionStatus::Rejected
                        | DecisionStatus::Deprecated
                        | DecisionStatus::Superseded
                )
            ))
}

pub fn deterministic_compact(text: &str) -> String {
    let mut seen = HashMap::new();
    let mut out = Vec::new();
    for paragraph in text.split("\n\n") {
        let trimmed = paragraph.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.trim().to_string();
        if !key.is_empty() && seen.contains_key(&key) {
            continue;
        }
        seen.insert(key, ());
        out.push(trimmed.to_string());
    }
    let mut compacted = out.join("\n\n");
    if !compacted.ends_with('\n') {
        compacted.push('\n');
    }
    compacted
}

pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dry_run_compact_preserves_unique_facts() {
        let original = "# Title\n\nKeep this unique decision.\n\nKeep this unique decision.\n";
        let compacted = deterministic_compact(original);
        assert!(compacted.contains("Keep this unique decision."));
        assert_eq!(compacted.matches("Keep this unique decision.").count(), 1);
    }
}
