//! Explicit knowledge relationships derived from Markdown links and front matter.

use memhive_parser::{parse_markdown, ParsedRecord};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: PathBuf,
    pub to: String,
    pub relation: &'static str,
}

pub fn edges_from_markdown(path: &Path, text: &str) -> Vec<GraphEdge> {
    edges_from_record(path, parse_markdown(text))
}

pub fn edges_from_record(path: &Path, parsed: ParsedRecord) -> Vec<GraphEdge> {
    let mut edges: Vec<GraphEdge> = parsed
        .links
        .into_iter()
        .map(|to| GraphEdge {
            from: path.to_path_buf(),
            to,
            relation: "RELATES_TO",
        })
        .collect();
    if let Some(matter) = parsed.front_matter.as_ref() {
        for target in matter.list("supersedes") {
            edges.push(GraphEdge {
                from: path.to_path_buf(),
                to: target,
                relation: "SUPERSEDES",
            });
        }
        if let Some(target) = matter.get("superseded_by") {
            edges.push(GraphEdge {
                from: path.to_path_buf(),
                to: target.to_string(),
                relation: "SUPERSEDED_BY",
            });
        }
        for target in matter.list("related_requirements") {
            edges.push(GraphEdge {
                from: path.to_path_buf(),
                to: target,
                relation: "GOVERNED_BY",
            });
        }
        for target in matter.list("related_decisions") {
            edges.push(GraphEdge {
                from: path.to_path_buf(),
                to: target,
                relation: "GOVERNED_BY",
            });
        }
        for target in matter.list("rejected_alternatives") {
            edges.push(GraphEdge {
                from: path.to_path_buf(),
                to: target,
                relation: "REJECTED_ALTERNATIVE",
            });
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_supersession_and_governing_edges() {
        let edges = edges_from_markdown(
            Path::new("decisions/DEC-0002.md"),
            "---\nid: DEC-0002\nsupersedes: [DEC-0001]\nrelated_requirements: [REQ-0001]\nrejected_alternatives: [Postgres cluster]\n---\n\n# Next\n\nSee [source](DEC-0001.md).\n",
        );
        assert!(edges.iter().any(|edge| edge.relation == "RELATES_TO"));
        assert!(edges
            .iter()
            .any(|edge| edge.relation == "SUPERSEDES" && edge.to == "DEC-0001"));
        assert!(edges
            .iter()
            .any(|edge| edge.relation == "GOVERNED_BY" && edge.to == "REQ-0001"));
        assert!(edges
            .iter()
            .any(|edge| edge.relation == "REJECTED_ALTERNATIVE"));
    }
}
