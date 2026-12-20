//! Markdown structure, metadata, headings, and links.

use memhive_core::RecordStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRecord {
    pub title: Option<String>,
    pub status: Option<RecordStatus>,
    pub headings: Vec<String>,
    pub links: Vec<String>,
}

pub fn parse_markdown(text: &str) -> ParsedRecord {
    let mut title = None;
    let mut status = None;
    let mut headings = Vec::new();
    let mut links = Vec::new();
    for line in text.lines() {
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
        links.extend(extract_links(line));
    }
    ParsedRecord {
        title,
        status,
        headings,
        links,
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
    let value = line
        .strip_prefix("**Status:**")
        .or_else(|| line.strip_prefix("Status:"))?
        .trim();
    match value {
        "Draft" => Some(RecordStatus::Draft),
        "Proposed" => Some(RecordStatus::Proposed),
        "Accepted" => Some(RecordStatus::Accepted),
        "Partially accepted" => Some(RecordStatus::PartiallyAccepted),
        "Rejected" => Some(RecordStatus::Rejected),
        "Superseded" => Some(RecordStatus::Superseded),
        "Recorded" => Some(RecordStatus::Recorded),
        _ => None,
    }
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
    }
}
