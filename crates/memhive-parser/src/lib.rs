//! Markdown structure, metadata, headings, links, and optional YAML front matter.

use memhive_core::{DecisionStatus, RecordStatus, TaskStatus};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FrontMatter {
    pub fields: BTreeMap<String, String>,
    pub lists: BTreeMap<String, Vec<String>>,
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        self.lists.get(key).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRecord {
    pub title: Option<String>,
    pub status: Option<RecordStatus>,
    pub decision_status: Option<DecisionStatus>,
    pub task_status: Option<TaskStatus>,
    pub id: Option<String>,
    pub headings: Vec<String>,
    pub links: Vec<String>,
    pub front_matter: Option<FrontMatter>,
    pub body: String,
}

pub fn parse_markdown(text: &str) -> ParsedRecord {
    let (front_matter, body) = split_front_matter(text);
    let mut title = front_matter
        .as_ref()
        .and_then(|matter| matter.get("title").map(str::to_string));
    let mut status = None;
    let mut decision_status = front_matter
        .as_ref()
        .and_then(|matter| matter.get("status").and_then(DecisionStatus::parse));
    let mut task_status = front_matter
        .as_ref()
        .and_then(|matter| matter.get("status").and_then(TaskStatus::parse));
    let id = front_matter
        .as_ref()
        .and_then(|matter| matter.get("id").map(str::to_string));
    let mut headings = Vec::new();
    let mut links = Vec::new();
    for line in body.lines() {
        if title.is_none() {
            if let Some(value) = line.strip_prefix("# ") {
                title = Some(value.trim().to_string());
            }
        }
        if let Some(value) = line.strip_prefix("## ") {
            headings.push(value.trim().to_string());
        }
        if status.is_none() {
            status = parse_status(line);
        }
        if decision_status.is_none() {
            decision_status = parse_decision_status_line(line);
        }
        if task_status.is_none() {
            task_status = parse_task_status_line(line);
        }
        links.extend(extract_links(line));
    }
    if status.is_none() {
        if let Some(value) = front_matter
            .as_ref()
            .and_then(|matter| matter.get("status"))
        {
            status = parse_status(&format!("Status: {value}"));
        }
    }
    ParsedRecord {
        title,
        status,
        decision_status,
        task_status,
        id,
        headings,
        links,
        front_matter,
        body: body.to_string(),
    }
}

fn split_front_matter(text: &str) -> (Option<FrontMatter>, &str) {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !trimmed.starts_with("---\n") && !trimmed.starts_with("---\r\n") {
        return (None, text);
    }
    let rest = if let Some(value) = trimmed.strip_prefix("---\r\n") {
        value
    } else {
        &trimmed[4..]
    };
    let Some(end) = rest.find("\n---") else {
        return (None, text);
    };
    let yaml = &rest[..end];
    let after = &rest[end + 4..];
    let body = after
        .strip_prefix("\r\n")
        .or_else(|| after.strip_prefix('\n'))
        .unwrap_or(after);
    (Some(parse_front_matter(yaml)), body)
}

fn parse_front_matter(yaml: &str) -> FrontMatter {
    let mut fields = BTreeMap::new();
    let mut lists: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current_list: Option<String> = None;
    for raw in yaml.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if let Some(item) = line.trim().strip_prefix("- ") {
            if let Some(key) = current_list.as_ref() {
                lists
                    .entry(key.clone())
                    .or_default()
                    .push(unquote(item.trim()));
            }
            continue;
        }
        current_list = None;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_string();
        let value = value.trim();
        if value.is_empty() {
            current_list = Some(key.clone());
            lists.entry(key).or_default();
            continue;
        }
        if value == "[]" || value == "null" || value == "~" {
            if value == "[]" {
                lists.insert(key, Vec::new());
            }
            continue;
        }
        if value.starts_with('[') && value.ends_with(']') {
            let inner = &value[1..value.len() - 1];
            let items = inner
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(unquote)
                .collect();
            lists.insert(key, items);
            continue;
        }
        fields.insert(key, unquote(value));
    }
    FrontMatter { fields, lists }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if (value.starts_with('"') && value.ends_with('"'))
        || (value.starts_with('\'') && value.ends_with('\''))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn extract_links(line: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        if let Some(end) = after.find(')') {
            let target = after[..end].trim();
            if !target.is_empty() {
                links.push(target.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    links
}

fn parse_status(line: &str) -> Option<RecordStatus> {
    let value = status_value(line)?;
    match value {
        "Draft" | "draft" => Some(RecordStatus::Draft),
        "Proposed" | "proposed" => Some(RecordStatus::Proposed),
        "Accepted" | "accepted" => Some(RecordStatus::Accepted),
        "Partially accepted" | "partially accepted" => Some(RecordStatus::PartiallyAccepted),
        "Rejected" | "rejected" => Some(RecordStatus::Rejected),
        "Superseded" | "superseded" => Some(RecordStatus::Superseded),
        "Recorded" | "recorded" => Some(RecordStatus::Recorded),
        _ => None,
    }
}

fn parse_decision_status_line(line: &str) -> Option<DecisionStatus> {
    DecisionStatus::parse(status_value(line)?)
}

fn parse_task_status_line(line: &str) -> Option<TaskStatus> {
    TaskStatus::parse(status_value(line)?)
}

fn status_value(line: &str) -> Option<&str> {
    line.strip_prefix("**Status:**")
        .or_else(|| line.strip_prefix("Status:"))
        .map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_status_and_headings() {
        let parsed = parse_markdown(
            "# Tenant Isolation\n\n**Status:** Accepted\n\n## Decision\n\nSee [source](requirements.md).\n",
        );
        assert_eq!(parsed.title.as_deref(), Some("Tenant Isolation"));
        assert_eq!(parsed.status, Some(RecordStatus::Accepted));
        assert_eq!(parsed.headings, vec!["Decision"]);
        assert_eq!(parsed.links, vec!["requirements.md"]);
        assert!(parsed.front_matter.is_none());
    }

    #[test]
    fn reads_yaml_front_matter_without_rewriting_heading_records() {
        let parsed = parse_markdown(
            "---\nid: DEC-0001\ntitle: Database Selection\nstatus: accepted\nsupersedes: []\nrelated_tasks:\n  - TASK-0001\n---\n\n# Database Selection\n\n## Decision\n\nUse SQLite.\n",
        );
        assert_eq!(parsed.id.as_deref(), Some("DEC-0001"));
        assert_eq!(parsed.title.as_deref(), Some("Database Selection"));
        assert_eq!(parsed.decision_status, Some(DecisionStatus::Accepted));
        assert_eq!(
            parsed.front_matter.as_ref().unwrap().list("related_tasks"),
            vec!["TASK-0001"]
        );
        assert!(parsed
            .front_matter
            .as_ref()
            .unwrap()
            .get("accepted_at")
            .is_none());
    }
}
