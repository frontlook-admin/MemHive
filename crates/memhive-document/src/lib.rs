//! Digital document extraction. Extracted text is never accepted knowledge.

mod pdf;
pub use pdf::worker as pdf_worker;

use calamine::{DataRef, Reader, Xlsx};
use hex::encode;
use memhive_core::{ChallengeMode, MemHiveError, Result};
use memhive_storage::{authorised_join, contains_secret, write_atomic};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const MAX_DOCUMENT_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFormat {
    Markdown,
    Text,
    Json,
    Yaml,
    Xml,
    Csv,
    Html,
    Pdf,
    Docx,
    Xlsx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum ResultLabel {
    AuthoritativeKnowledge,
    SourceDocument,
    UnverifiedExtraction,
    ProposedKnowledge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSection {
    pub heading: Option<String>,
    pub content: String,
    pub location: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedDocument {
    pub source_path: String,
    pub source_hash: String,
    pub format: DocumentFormat,
    pub title: Option<String>,
    pub sections: Vec<ExtractedSection>,
    pub warnings: Vec<String>,
    pub unsupported: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentCandidate {
    pub kind: String,
    pub status: String,
    pub label: ResultLabel,
    pub source_path: String,
    pub source_hash: String,
    pub location: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentProposal {
    pub document_id: String,
    pub candidates: Vec<DocumentCandidate>,
    pub comparison: String,
    pub matching_records: Vec<String>,
    pub label: ResultLabel,
    pub status: String,
    pub source_hash: String,
    pub source_path: String,
    pub summary: String,
    pub challenge: Option<String>,
}

pub fn detect_format(path: &Path) -> Result<DocumentFormat> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "md" => Ok(DocumentFormat::Markdown),
        "txt" => Ok(DocumentFormat::Text),
        "json" => Ok(DocumentFormat::Json),
        "yaml" | "yml" => Ok(DocumentFormat::Yaml),
        "xml" => Ok(DocumentFormat::Xml),
        "csv" => Ok(DocumentFormat::Csv),
        "html" | "htm" => Ok(DocumentFormat::Html),
        "pdf" => Ok(DocumentFormat::Pdf),
        "docx" => Ok(DocumentFormat::Docx),
        "xlsx" => Ok(DocumentFormat::Xlsx),
        other => Err(MemHiveError::Unsupported(match other {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "tif" | "tiff" => {
                "image documents and OCR are outside the current scope"
            }
            _ => "unsupported document format",
        })),
    }
}

pub fn hash_file(path: &Path) -> Result<String> {
    Ok(encode(Sha256::digest(read_source(path)?)))
}

fn read_source(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_DOCUMENT_BYTES {
        return Err(MemHiveError::msg(
            "document is not a regular file or exceeds size limit",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_DOCUMENT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(MemHiveError::msg("document exceeds size limit"));
    }
    Ok(bytes)
}

pub fn extract(path: &Path) -> Result<ExtractedDocument> {
    let format = detect_format(path)?;
    let bytes = read_source(path)?;
    let source_hash = encode(Sha256::digest(&bytes));
    extract_bytes(path, format, &source_hash, bytes)
}

fn extract_bytes(
    path: &Path,
    format: DocumentFormat,
    source_hash: &str,
    bytes: Vec<u8>,
) -> Result<ExtractedDocument> {
    match format {
        DocumentFormat::Markdown
        | DocumentFormat::Text
        | DocumentFormat::Json
        | DocumentFormat::Yaml
        | DocumentFormat::Xml
        | DocumentFormat::Csv => extract_text_like(path, format, source_hash, bytes),
        DocumentFormat::Html => extract_html(path, source_hash, bytes),
        DocumentFormat::Pdf => extract_pdf(path, source_hash, &bytes),
        DocumentFormat::Docx => extract_docx(path, source_hash, &bytes),
        DocumentFormat::Xlsx => extract_xlsx(path, source_hash, &bytes),
    }
}

pub fn ingest(
    knowledge_root: &Path,
    project_id: &str,
    project_dir: &Path,
    workspace: Option<&Path>,
    source: &Path,
) -> Result<DocumentProposal> {
    ingest_with_options(
        knowledge_root,
        project_id,
        project_dir,
        workspace,
        source,
        ChallengeMode::Balanced,
        false,
    )
}

pub fn ingest_with_options(
    knowledge_root: &Path,
    project_id: &str,
    project_dir: &Path,
    workspace: Option<&Path>,
    source: &Path,
    mode: ChallengeMode,
    dry_run: bool,
) -> Result<DocumentProposal> {
    let path = authorise_source(knowledge_root, project_dir, workspace, source)?;
    let format = detect_format(&path)?;
    let _lock = (!dry_run)
        .then(|| memhive_storage::lock_project(project_dir))
        .transpose()?;
    let bytes = read_source(&path)?;
    let source_hash = encode(Sha256::digest(&bytes));
    let source_path = path.to_string_lossy();
    let document_id = encode(Sha256::digest(source_path.as_bytes()));
    let dir = authorised_cache_dir(knowledge_root, project_id)?;
    let cache = authorised_join(&dir, &PathBuf::from(format!("{document_id}.json")))?;
    let previous = read_cached(&cache)?;
    let duplicate = previous
        .as_ref()
        .is_some_and(|cached| cached.source_hash == source_hash);
    let changed = previous.is_some() && !duplicate;
    let extracted = if let Some(cached) = previous.filter(|_| duplicate) {
        cached
    } else {
        extract_bytes(&path, format, &source_hash, bytes)?
    };
    if let Some(reason) = extracted.unsupported {
        return Err(MemHiveError::msg(reason));
    }
    if extracted
        .sections
        .iter()
        .any(|section| contains_secret(&section.content))
    {
        return Err(MemHiveError::msg(
            "extracted document appears to contain a secret",
        ));
    }
    let candidates = propose_candidates(&extracted);
    let mut challenge = None;
    let mut summary = format!(
        "proposal only; extracted {} section(s) from {}",
        extracted.sections.len(),
        path.display()
    );
    if duplicate {
        summary.push_str("; duplicate hash already cached");
    } else if changed {
        summary.push_str("; source changed, review linked knowledge");
    }
    let mut matching_records = Vec::new();
    let mut comparison = "InsufficientEvidence";
    if let Some(first) = candidates.first() {
        let proposed = candidates
            .iter()
            .map(|candidate| candidate.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let result = memhive_decisions::challenge(project_dir, &proposed, mode, false)?;
        if matches!(
            result.class,
            memhive_decisions::ConflictClass::PotentialConflict
                | memhive_decisions::ConflictClass::HardConflict
        ) {
            challenge = Some(format!("{:?}: {}", result.class, result.summary));
        }
        let terms = first
            .text
            .split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ");
        let search = if dry_run {
            memhive_search::preview
        } else {
            memhive_search::search
        };
        let existing = search(knowledge_root, project_id, &terms, 8)?;
        let records: Vec<_> = existing
            .iter()
            .filter(|hit| hit.label != "UnverifiedExtraction")
            .collect();
        matching_records = records.iter().map(|hit| hit.path.clone()).collect();
        comparison = if challenge.is_some() {
            "PotentialConflict"
        } else if duplicate || records.iter().any(|hit| hit.excerpt.contains(&first.text)) {
            "Duplicate"
        } else if records.is_empty() {
            "NewKnowledge"
        } else {
            "UpdateCandidate"
        };
    }
    if !dry_run && !duplicate {
        write_atomic(&cache, &serde_json::to_string(&extracted)?)?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let former = entry.path();
            if former != cache
                && entry.file_type()?.is_file()
                && former.extension().is_some_and(|ext| ext == "json")
                && read_cached(&former)?.is_some_and(|cached| {
                    cached.source_path == source_path
                        && former
                            .file_stem()
                            .is_some_and(|stem| stem == cached.source_hash.as_str())
                })
            {
                fs::remove_file(former)?;
            }
        }
    }
    Ok(DocumentProposal {
        document_id,
        candidates,
        comparison: comparison.to_string(),
        matching_records,
        label: ResultLabel::ProposedKnowledge,
        status: "Proposed".to_string(),
        source_hash: extracted.source_hash,
        source_path: extracted.source_path,
        summary,
        challenge,
    })
}

fn read_cached(path: &Path) -> Result<Option<ExtractedDocument>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(serde_json::from_str(&text).ok()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub fn inspect(path: &Path) -> Result<ExtractedDocument> {
    reject_parent_escape(path)?;
    extract(path)
}

pub fn inspect_for_project(
    knowledge_root: &Path,
    project_dir: &Path,
    workspace: Option<&Path>,
    path: &Path,
) -> Result<ExtractedDocument> {
    let authorised = authorise_source(knowledge_root, project_dir, workspace, path)?;
    extract(&authorised)
}

pub fn analyse(path: &Path) -> Result<String> {
    reject_parent_escape(path)?;
    analyse_extracted(&extract(path)?)
}

pub fn analyse_extracted(extracted: &ExtractedDocument) -> Result<String> {
    if let Some(reason) = extracted.unsupported.clone() {
        return Ok(reason);
    }
    let candidates = propose_candidates(extracted);
    Ok(format!(
        "{:?} {} sections={} candidates={} warnings={}\n{}",
        ResultLabel::UnverifiedExtraction,
        extracted.source_hash,
        extracted.sections.len(),
        candidates.len(),
        extracted.warnings.join("; "),
        serde_json::to_string_pretty(&candidates)?
    ))
}

pub fn propose_candidates(extracted: &ExtractedDocument) -> Vec<DocumentCandidate> {
    let mut candidates = Vec::new();
    for section in &extracted.sections {
        for line in section.content.lines() {
            if candidates.len() == 100 {
                return candidates;
            }
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            let lowered = text.to_ascii_lowercase();
            let kind = if lowered.contains("constraint") {
                "Constraint"
            } else if lowered.contains("shall") || lowered.contains("must ") {
                "Requirement"
            } else if lowered.contains("decid") {
                "Decision"
            } else if lowered.contains("reject") {
                "RejectedAlternative"
            } else if lowered.contains('?') {
                "OpenQuestion"
            } else if lowered.contains("milestone") {
                "Milestone"
            } else if lowered.contains("depends on") || lowered.contains("dependency") {
                "Dependency"
            } else if lowered.starts_with("task:") || lowered.starts_with("todo:") {
                "Task"
            } else if lowered.contains("block") {
                "Blocker"
            } else if lowered.contains("risk") {
                "Risk"
            } else if lowered.contains("lesson") || lowered.contains("root cause") {
                "Lesson"
            } else {
                continue;
            };
            candidates.push(DocumentCandidate {
                kind: kind.to_string(),
                status: "Proposed".to_string(),
                label: ResultLabel::ProposedKnowledge,
                source_path: extracted.source_path.clone(),
                source_hash: extracted.source_hash.clone(),
                location: section.location.clone(),
                text: text.chars().take(800).collect(),
            });
        }
    }
    candidates
}

pub fn compare(left: &Path, right: &Path) -> Result<String> {
    reject_parent_escape(left)?;
    reject_parent_escape(right)?;
    detect_format(left)?;
    detect_format(right)?;
    let first = hash_file(left)?;
    let second = hash_file(right)?;
    Ok(compare_hashes(&first, &second))
}

fn compare_hashes(first: &str, second: &str) -> String {
    if first == second {
        "identical source hash".to_string()
    } else {
        format!("source changed: {first} -> {second}")
    }
}

pub fn compare_for_project(
    knowledge_root: &Path,
    project_dir: &Path,
    workspace: Option<&Path>,
    left: &Path,
    right: &Path,
) -> Result<String> {
    let first = authorise_source(knowledge_root, project_dir, workspace, left)?;
    let second = authorise_source(knowledge_root, project_dir, workspace, right)?;
    compare(&first, &second)
}

pub fn status(knowledge_root: &Path, project_id: &str) -> Result<String> {
    let dir = authorised_cache_dir(knowledge_root, project_id)?;
    if !dir.exists() {
        return Ok("no cached extractions".to_string());
    }
    let count = fs::read_dir(&dir)?
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .count();
    Ok(format!("{count} cached extraction(s) under .memhive"))
}

pub fn source_status(
    knowledge_root: &Path,
    project_id: &str,
    project_dir: &Path,
    workspace: Option<&Path>,
    id: &str,
) -> Result<String> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(MemHiveError::msg("invalid document id"));
    }
    let dir = authorised_cache_dir(knowledge_root, project_id)?;
    let cache = authorised_join(&dir, &PathBuf::from(format!("{id}.json")))?;
    let cached = read_cached(&cache)?.ok_or_else(|| MemHiveError::msg("unknown document id"))?;
    let source = PathBuf::from(&cached.source_path);
    let source = authorise_source(knowledge_root, project_dir, workspace, &source)?;
    let hash = hash_file(&source)?;
    Ok(compare_hashes(&cached.source_hash, &hash))
}

pub fn document_paths(
    knowledge_root: &Path,
    project_dir: &Path,
    workspace: Option<&Path>,
    path: &Path,
) -> Result<Vec<PathBuf>> {
    let dir = authorise_source(knowledge_root, project_dir, workspace, path)?;
    if !dir.is_dir() {
        return Err(MemHiveError::msg("recursive ingest requires a directory"));
    }
    let walker = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !matches!(entry.file_name().to_str(), Some(".git" | ".memhive"))
        });
    let mut paths = Vec::new();
    for (visited, entry) in walker.enumerate() {
        let entry = entry.map_err(|err| MemHiveError::msg(err.to_string()))?;
        if visited >= 4096 {
            return Err(MemHiveError::msg(
                "recursive ingest exceeds directory entry limit",
            ));
        }
        if entry.file_type().is_file() && detect_format(entry.path()).is_ok() {
            if paths.len() == 100 {
                return Err(MemHiveError::msg(
                    "recursive ingest exceeds 100 supported files",
                ));
            }
            paths.push(entry.into_path());
        }
    }
    Ok(paths)
}

fn extract_text_like(
    path: &Path,
    format: DocumentFormat,
    source_hash: &str,
    bytes: Vec<u8>,
) -> Result<ExtractedDocument> {
    let text = String::from_utf8(bytes).map_err(|err| MemHiveError::msg(err.to_string()))?;
    let title = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim_start_matches('#').trim().to_string());
    Ok(ExtractedDocument {
        source_path: path.display().to_string(),
        source_hash: source_hash.to_string(),
        format,
        title,
        sections: vec![ExtractedSection {
            heading: None,
            content: text,
            location: "file".to_string(),
        }],
        warnings: Vec::new(),
        unsupported: None,
    })
}

fn extract_html(path: &Path, source_hash: &str, bytes: Vec<u8>) -> Result<ExtractedDocument> {
    let html = String::from_utf8(bytes).map_err(|err| MemHiveError::msg(err.to_string()))?;
    let text = strip_tags(&html);
    Ok(ExtractedDocument {
        source_path: path.display().to_string(),
        source_hash: source_hash.to_string(),
        format: DocumentFormat::Html,
        title: heading_from_html(&html),
        sections: vec![ExtractedSection {
            heading: heading_from_html(&html),
            content: text,
            location: "html".to_string(),
        }],
        warnings: Vec::new(),
        unsupported: None,
    })
}

fn extract_pdf(path: &Path, source_hash: &str, bytes: &[u8]) -> Result<ExtractedDocument> {
    Ok(pdf_document(path, source_hash, &pdf::extract_pages(bytes)?))
}

fn pdf_document(path: &Path, source_hash: &str, pages: &[String]) -> ExtractedDocument {
    if pages.iter().all(|page| page.trim().is_empty()) {
        return ExtractedDocument {
            source_path: path.display().to_string(),
            source_hash: source_hash.to_string(),
            format: DocumentFormat::Pdf,
            title: None,
            sections: Vec::new(),
            warnings: vec![
                "PDF contains no extractable text. Image-based PDF processing is outside the current scope."
                    .to_string(),
            ],
            unsupported: Some(
                "scanned or image-only PDF is unsupported; OCR is excluded".to_string(),
            ),
        };
    }
    let mut sections = Vec::new();
    let mut warnings = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let content = page.trim();
        if content.is_empty() {
            warnings.push(format!(
                "Page {} contains no extractable text. Image-based PDF processing is outside the current scope.",
                index + 1
            ));
            continue;
        }
        sections.push(ExtractedSection {
            heading: None,
            content: content.to_string(),
            location: format!("page {}", index + 1),
        });
    }
    ExtractedDocument {
        source_path: path.display().to_string(),
        source_hash: source_hash.to_string(),
        format: DocumentFormat::Pdf,
        title: sections.first().map(|section| {
            section
                .content
                .lines()
                .next()
                .unwrap_or("PDF")
                .chars()
                .take(80)
                .collect()
        }),
        sections,
        warnings,
        unsupported: None,
    }
}

fn extract_docx(path: &Path, source_hash: &str, bytes: &[u8]) -> Result<ExtractedDocument> {
    let mut archive = office_archive(bytes)?;
    let mut xml = String::new();
    {
        let entry = archive.by_name("word/document.xml").map_err(|err| {
            MemHiveError::msg(format!("DOCX is missing word/document.xml: {err}"))
        })?;
        if entry.size() > MAX_DOCUMENT_BYTES {
            return Err(MemHiveError::msg("DOCX decompressed size exceeds limit"));
        }
        entry
            .take(MAX_DOCUMENT_BYTES + 1)
            .read_to_string(&mut xml)?;
        if xml.len() as u64 > MAX_DOCUMENT_BYTES {
            return Err(MemHiveError::msg("DOCX decompressed size exceeds limit"));
        }
    }
    let mut sections = Vec::new();
    let mut paragraph = String::new();
    let mut in_table = false;
    let mut table_index = 0;
    let mut paragraph_index = 0;
    let mut cell = Vec::new();
    let mut table_row = Vec::new();
    let mut table_rows = Vec::new();
    for token in xml_tokens(&xml) {
        match token.as_str() {
            "w:tbl" => {
                in_table = true;
                table_index += 1;
            }
            "/w:tbl" => {
                if !table_rows.is_empty() {
                    sections.push(ExtractedSection {
                        heading: Some("table".to_string()),
                        content: table_rows.join("\n"),
                        location: format!("docx-table {table_index}"),
                    });
                }
                table_rows.clear();
                in_table = false;
            }
            "w:tr" => table_row.clear(),
            "/w:tr" => {
                if in_table {
                    table_rows.push(table_row.join(" | "));
                }
            }
            "w:tc" => cell.clear(),
            "/w:tc" => {
                table_row.push(cell.join(" "));
                cell.clear();
            }
            "/w:p" => {
                paragraph_index += 1;
                let text = paragraph.trim().to_string();
                paragraph.clear();
                if text.is_empty() {
                    continue;
                }
                if in_table {
                    cell.push(text);
                } else {
                    sections.push(ExtractedSection {
                        heading: None,
                        content: text,
                        location: format!("docx-paragraph {paragraph_index}"),
                    });
                }
            }
            other if other.starts_with("TEXT:") => {
                paragraph.push_str(&other[5..]);
            }
            _ => {}
        }
    }
    Ok(ExtractedDocument {
        source_path: path.display().to_string(),
        source_hash: source_hash.to_string(),
        format: DocumentFormat::Docx,
        title: sections.first().map(|section| section.content.clone()),
        sections,
        warnings: Vec::new(),
        unsupported: None,
    })
}

fn extract_xlsx(path: &Path, source_hash: &str, bytes: &[u8]) -> Result<ExtractedDocument> {
    office_archive(bytes)?;
    let mut workbook = Xlsx::new(Cursor::new(bytes))
        .map_err(|err| MemHiveError::msg(format!("malformed XLSX: {err}")))?;
    let mut sections = Vec::new();
    let mut total = 0;
    for name in workbook.sheet_names() {
        let sheet_error = |err| MemHiveError::msg(format!("XLSX sheet {name}: {err}"));
        let mut cells = BTreeMap::new();
        {
            let mut reader = workbook
                .worksheet_cells_reader(&name)
                .map_err(sheet_error)?;
            while let Some(cell) = reader.next_cell().map_err(sheet_error)? {
                let value = cell_text(cell.get_value());
                if !value.is_empty() {
                    cells.insert(cell.get_position(), (value, String::new()));
                }
                total += 1;
                if total > 100_000 {
                    return Err(MemHiveError::msg("XLSX exceeds cell limit"));
                }
            }
        }
        let mut reader = workbook
            .worksheet_cells_reader(&name)
            .map_err(sheet_error)?;
        while let Some(cell) = reader.next_formula().map_err(sheet_error)? {
            if !cell.get_value().is_empty() {
                cells
                    .entry(cell.get_position())
                    .or_default()
                    .1
                    .clone_from(cell.get_value());
            }
        }
        let mut rows = BTreeMap::<u32, Vec<String>>::new();
        for ((row, col), (value, formula)) in cells {
            let location = format!("{name}!{}", cell_ref(row + 1, col + 1));
            let rendered = if formula.is_empty() {
                format!("{location}={value}")
            } else {
                let cached = if value.is_empty() {
                    "<unavailable>"
                } else {
                    &value
                };
                format!("{location} formula={formula} cached={cached}")
            };
            rows.entry(row).or_default().push(rendered);
        }
        sections.push(ExtractedSection {
            heading: Some(name.clone()),
            content: rows
                .into_values()
                .map(|cells| cells.join(" ; "))
                .collect::<Vec<_>>()
                .join("\n"),
            location: format!("sheet {name}"),
        });
    }
    Ok(ExtractedDocument {
        source_path: path.display().to_string(),
        source_hash: source_hash.to_string(),
        format: DocumentFormat::Xlsx,
        title: Some(
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
        ),
        sections,
        warnings: vec!["formulas were not executed".to_string()],
        unsupported: None,
    })
}

fn reject_parent_escape(path: &Path) -> Result<()> {
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(MemHiveError::PathEscape(path.to_path_buf()));
    }
    Ok(())
}

fn authorise_source(
    knowledge_root: &Path,
    project_dir: &Path,
    workspace: Option<&Path>,
    source: &Path,
) -> Result<PathBuf> {
    if source
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(MemHiveError::PathEscape(source.to_path_buf()));
    }
    let canonical = if source.exists() {
        fs::canonicalize(source)?
    } else {
        return Err(MemHiveError::msg(format!(
            "document does not exist: {}",
            source.display()
        )));
    };
    let canonical = strip_verbatim(canonical);
    let allowed = [Some(project_dir), workspace]
        .into_iter()
        .flatten()
        .filter_map(|root| fs::canonicalize(root).ok().map(strip_verbatim))
        .any(|root| canonical.starts_with(&root));
    if !allowed {
        return Err(MemHiveError::PathEscape(canonical));
    }
    if let Ok(relative) = canonical.strip_prefix(knowledge_root) {
        authorised_join(knowledge_root, relative)?;
    }
    Ok(canonical)
}

fn authorised_cache_dir(knowledge_root: &Path, project_id: &str) -> Result<PathBuf> {
    if project_id.is_empty()
        || !project_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        return Err(MemHiveError::PathEscape(PathBuf::from(project_id)));
    }
    authorised_join(
        knowledge_root,
        &PathBuf::from(".memhive/documents").join(project_id),
    )
}

fn office_archive(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| MemHiveError::msg(format!("malformed Office archive: {err}")))?;
    if archive.len() > 4096 {
        return Err(MemHiveError::msg("Office archive exceeds entry limit"));
    }
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .map_err(|err| MemHiveError::msg(err.to_string()))?;
        total = total.saturating_add(entry.size());
        if total > 64 * 1024 * 1024 {
            return Err(MemHiveError::msg(
                "Office archive exceeds decompressed size limit",
            ));
        }
    }
    Ok(archive)
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn heading_from_html(html: &str) -> Option<String> {
    let lowered = html.to_ascii_lowercase();
    let start = lowered.find("<h1")?;
    let after = &html[start..];
    let content_start = after.find('>')? + 1;
    let content = &after[content_start..];
    let end = content.to_ascii_lowercase().find("</h1>")?;
    Some(strip_tags(&content[..end]).trim().to_string())
}

fn xml_tokens(xml: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('>') {
            let tag = after[..end].trim();
            let name = tag
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            if tag.starts_with('/') {
                tokens.push(format!("/{name}"));
            } else if !tag.starts_with('?') && !tag.starts_with('!') {
                tokens.push(name.to_string());
            }
            rest = &after[end + 1..];
            if name == "w:t" && !tag.starts_with('/') {
                if let Some(close) = rest.find("</w:t>") {
                    tokens.push(format!("TEXT:{}", &rest[..close]));
                    rest = &rest[close..];
                }
            }
        } else {
            break;
        }
    }
    tokens
}

fn cell_text(cell: &DataRef<'_>) -> String {
    match cell {
        DataRef::Empty => String::new(),
        DataRef::String(value) => value.clone(),
        DataRef::SharedString(value) => (*value).to_string(),
        DataRef::Float(value) => value.to_string(),
        DataRef::Int(value) => value.to_string(),
        DataRef::Bool(value) => value.to_string(),
        DataRef::DateTime(value) => value.to_string(),
        DataRef::DateTimeIso(value) => value.clone(),
        DataRef::DurationIso(value) => value.clone(),
        DataRef::Error(value) => format!("error:{value:?}"),
    }
}

fn cell_ref(row: u32, col: u32) -> String {
    let mut col = col;
    let mut letters = String::new();
    while col > 0 {
        let rem = ((col - 1) % 26) as u8;
        letters.insert(0, (b'A' + rem) as char);
        col = (col - 1) / 26;
    }
    format!("{letters}{row}")
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memhive_storage::{initialise_project, initialise_root};
    use std::io::Write;

    #[test]
    fn extracts_text_formats() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("note.md"), "# Title\n\nBody\n").unwrap();
        fs::write(dir.path().join("note.txt"), "plain text").unwrap();
        fs::write(dir.path().join("note.json"), "{\"a\":1}").unwrap();
        fs::write(dir.path().join("note.yaml"), "a: 1\n").unwrap();
        fs::write(dir.path().join("note.xml"), "<root>ok</root>").unwrap();
        fs::write(dir.path().join("note.csv"), "h1,h2\n1,2\n").unwrap();
        fs::write(
            dir.path().join("note.html"),
            "<html><h1>Hello</h1><p>World</p></html>",
        )
        .unwrap();
        for name in [
            "note.md",
            "note.txt",
            "note.json",
            "note.yaml",
            "note.xml",
            "note.csv",
            "note.html",
        ] {
            let extracted = extract(&dir.path().join(name)).unwrap();
            assert!(extracted.unsupported.is_none(), "{name}");
            assert!(!extracted.sections.is_empty(), "{name}");
        }
    }

    #[test]
    fn scanned_pdf_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scan.pdf");
        fs::write(&path, minimal_pdf("")).unwrap();
        let pages = pdf::read_pages(&read_source(&path).unwrap()).unwrap();
        let extracted = pdf_document(&path, &hash_file(&path).unwrap(), &pages);
        assert!(extracted.unsupported.is_some());
    }

    #[test]
    fn digital_pdf_extracts_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("digital.pdf");
        fs::write(&path, minimal_pdf("Hello MemHive")).unwrap();
        let pages = pdf::read_pages(&read_source(&path).unwrap()).unwrap();
        let extracted = pdf_document(&path, &hash_file(&path).unwrap(), &pages);
        assert!(extracted.unsupported.is_none());
        assert!(extracted
            .sections
            .iter()
            .any(|section| section.content.contains("Hello MemHive")));
    }

    #[test]
    fn malformed_pdf_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.pdf");
        fs::write(&path, b"not a pdf").unwrap();
        assert!(pdf::read_pages(&read_source(&path).unwrap()).is_err());
    }

    #[test]
    fn docx_preserves_table_cells() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("table.docx");
        write_docx(&path, true);
        let extracted = extract(&path).unwrap();
        assert!(extracted
            .sections
            .iter()
            .any(|section| section.content.contains("Alpha") && section.content.contains("Beta")));
    }

    #[test]
    fn xlsx_preserves_headers_and_locations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.xlsx");
        write_xlsx(&path);
        let extracted = extract(&path).unwrap();
        assert!(extracted
            .sections
            .iter()
            .any(|section| section.heading.as_deref() == Some("Sheet1")
                && section.content.contains("Name")
                && section.content.contains("A1")));
    }

    #[test]
    fn ingest_is_proposal_only_and_rejects_path_escape() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let project =
            initialise_project(dir.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let source = project.join("note.md");
        fs::write(&source, "# Source\n\nExtract me.\n").unwrap();
        let proposal = ingest(dir.path(), "mh-test", &project, None, &source).unwrap();
        assert_eq!(proposal.status, "Proposed");
        assert_eq!(proposal.label, ResultLabel::ProposedKnowledge);
        let escaped = ingest(
            dir.path(),
            "mh-test",
            &project,
            None,
            Path::new("..\\Windows\\notepad.exe"),
        );
        assert!(escaped.is_err());
    }

    #[test]
    fn analyse_emits_proposed_candidates_with_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("spec.md");
        fs::write(
            &path,
            "# Spec\n\nThe application shall support offline operation.\n",
        )
        .unwrap();
        let extracted = extract(&path).unwrap();
        let candidates = propose_candidates(&extracted);
        assert!(candidates.iter().any(|item| {
            item.kind == "Requirement"
                && item.status == "Proposed"
                && item.location == "file"
                && item.source_hash == extracted.source_hash
        }));
        assert!(candidates.iter().all(|item| item.status != "Accepted"));
    }

    #[test]
    fn changed_source_hash_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("one.md");
        let second = dir.path().join("two.md");
        fs::write(&first, "# One\n").unwrap();
        fs::write(&second, "# Two\n").unwrap();
        let result = compare(&first, &second).unwrap();
        assert!(result.contains("source changed"));
    }

    #[test]
    fn duplicate_hash_and_project_isolation() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let first = initialise_project(dir.path(), Path::new("projects/mh-one"), "One").unwrap();
        let second = initialise_project(dir.path(), Path::new("projects/mh-two"), "Two").unwrap();
        let source = first.join("note.md");
        fs::write(&source, "# Source\n\nSame bytes.\n").unwrap();
        ingest(dir.path(), "mh-one", &first, None, &source).unwrap();
        let again = ingest(dir.path(), "mh-one", &first, None, &source).unwrap();
        assert!(again.summary.contains("duplicate hash"));
        let other = authorised_cache_dir(dir.path(), "mh-two").unwrap();
        assert!(!other.exists() || fs::read_dir(other).unwrap().next().is_none());
        let leaked = ingest(dir.path(), "mh-two", &second, None, &source);
        assert!(leaked.is_err());
    }

    #[test]
    fn reingest_replaces_the_old_search_entry_and_dry_run_preserves_it() {
        let root = tempfile::tempdir().unwrap();
        let project =
            initialise_project(root.path(), Path::new("projects/mh-test"), "Example").unwrap();
        let source = project.join("notes.txt");
        fs::write(&source, "oldtelemetry").unwrap();
        let first = ingest(root.path(), "mh-test", &project, None, &source).unwrap();
        assert_eq!(
            memhive_search::search(root.path(), "mh-test", "oldtelemetry", 5)
                .unwrap()
                .len(),
            1
        );
        fs::write(&source, "newtelemetry").unwrap();
        let preview = ingest_with_options(
            root.path(),
            "mh-test",
            &project,
            None,
            &source,
            ChallengeMode::Balanced,
            true,
        )
        .unwrap();
        assert_eq!(first.document_id, preview.document_id);
        assert!(
            source_status(root.path(), "mh-test", &project, None, &first.document_id)
                .unwrap()
                .contains("source changed")
        );
        assert!(
            memhive_search::search(root.path(), "mh-test", "newtelemetry", 5)
                .unwrap()
                .is_empty()
        );
        ingest(root.path(), "mh-test", &project, None, &source).unwrap();
        assert!(
            memhive_search::search(root.path(), "mh-test", "oldtelemetry", 5)
                .unwrap()
                .is_empty()
        );
        let hits = memhive_search::search(root.path(), "mh-test", "newtelemetry", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "UnverifiedExtraction");
    }

    fn minimal_pdf(text: &str) -> Vec<u8> {
        let content = if text.is_empty() {
            "BT ET".to_string()
        } else {
            format!("BT /F1 12 Tf 10 100 Td ({text}) Tj ET")
        };
        let objects = [
            "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_string(),
            "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n".to_string(),
            "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n".to_string(),
            format!(
                "4 0 obj << /Length {} >> stream\n{}\nendstream endobj\n",
                content.len() + 1,
                content
            ),
            "5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n".to_string(),
        ];
        let mut pdf = String::from("%PDF-1.1\n");
        let mut offsets = vec![0];
        for object in &objects {
            offsets.push(pdf.len());
            pdf.push_str(object);
        }
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        pdf.push_str("0000000000 65535 f \n");
        for offset in offsets.iter().skip(1) {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }

    fn write_docx(path: &Path, with_table: bool) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("[Content_Types].xml", options).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
        zip.start_file("word/document.xml", options).unwrap();
        let body = if with_table {
            r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Alpha</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Beta</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#
        } else {
            r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#
        };
        zip.write_all(body.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    fn write_xlsx(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("[Content_Types].xml", options).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#).unwrap();
        zip.start_file("_rels/.rels", options).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#).unwrap();
        zip.start_file("xl/workbook.xml", options).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#).unwrap();
        zip.start_file("xl/_rels/workbook.xml.rels", options)
            .unwrap();
        zip.write_all(br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).unwrap();
        zip.start_file("xl/worksheets/sheet1.xml", options).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Value</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Alpha</t></is></c><c r="B2"><f>1+1</f><v>2</v></c></row></sheetData></worksheet>"#).unwrap();
        zip.finish().unwrap();
    }
}
