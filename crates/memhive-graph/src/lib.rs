//! Explicit knowledge relationships derived from Markdown links.

use memhive_parser::parse_markdown;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: PathBuf,
    pub to: String,
    pub relation: &'static str,
}

pub fn edges_from_markdown(path: &Path, text: &str) -> Vec<GraphEdge> {
    parse_markdown(text)
        .links
        .into_iter()
        .map(|to| GraphEdge {
            from: path.to_path_buf(),
            to,
            relation: "RELATES_TO",
        })
        .collect()
}
