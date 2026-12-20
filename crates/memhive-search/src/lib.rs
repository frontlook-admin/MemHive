//! Disposable SQLite FTS5 retrieval. Markdown remains authoritative.

use hex::encode;
use memhive_core::{MemHiveError, Result};
use memhive_parser::parse_markdown;
use memhive_storage::list_markdown;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexManifest {
    pub generated_at: u64,
    pub files: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub project_id: String,
    pub path: String,
    pub title: String,
    pub status: String,
    pub excerpt: String,
    pub governing: bool,
    pub label: String,
}

pub fn index_path(knowledge_root: &Path) -> PathBuf {
    knowledge_root.join(".memhive").join("index.db")
}

pub fn manifest_path(knowledge_root: &Path) -> PathBuf {
    knowledge_root.join(".memhive").join("index-manifest.json")
}

pub fn rebuild(knowledge_root: &Path) -> Result<IndexManifest> {
    let db_path = index_path(knowledge_root);
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_db = knowledge_root.join(".memhive").join("index.rebuild.db");
    if tmp_db.exists() {
        fs::remove_file(&tmp_db)?;
    }
    let conn = Connection::open(&tmp_db).map_err(sql_err)?;
    conn.execute_batch(
        "
        CREATE TABLE records (
            project_id TEXT NOT NULL,
            path TEXT NOT NULL,
            title TEXT NOT NULL,
            status TEXT NOT NULL,
            body TEXT NOT NULL,
            hash TEXT NOT NULL,
            PRIMARY KEY (project_id, path)
        );
        CREATE VIRTUAL TABLE records_fts USING fts5(project_id, path, title, body);
        CREATE TABLE edges (
            project_id TEXT NOT NULL,
            source TEXT NOT NULL,
            target TEXT NOT NULL,
            relation TEXT NOT NULL
        );
        ",
    )
    .map_err(sql_err)?;

    let mut files = HashMap::new();
    index_tree(
        &conn,
        knowledge_root,
        "shared",
        &knowledge_root.join("shared"),
        &mut files,
    )?;
    let projects = knowledge_root.join("projects");
    if projects.exists() {
        for entry in fs::read_dir(&projects)? {
            let entry = entry?;
            if entry.path().is_dir() {
                let project_id = entry.file_name().to_string_lossy().to_string();
                index_tree(
                    &conn,
                    knowledge_root,
                    &project_id,
                    &entry.path(),
                    &mut files,
                )?;
            }
        }
    }

    let manifest = IndexManifest {
        generated_at: now_secs(),
        files,
    };
    drop(conn);
    if db_path.exists() {
        fs::remove_file(&db_path)?;
    }
    fs::rename(&tmp_db, &db_path)?;
    fs::write(
        manifest_path(knowledge_root),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

pub fn is_stale(knowledge_root: &Path) -> Result<bool> {
    let manifest_file = manifest_path(knowledge_root);
    if !index_path(knowledge_root).exists() || !manifest_file.exists() {
        return Ok(true);
    }
    let manifest: IndexManifest = serde_json::from_str(&fs::read_to_string(manifest_file)?)?;
    let mut current = HashMap::new();
    collect_hashes(
        knowledge_root,
        &knowledge_root.join("shared"),
        "shared",
        &mut current,
    )?;
    let projects = knowledge_root.join("projects");
    if projects.exists() {
        for entry in fs::read_dir(projects)? {
            let entry = entry?;
            if entry.path().is_dir() {
                let id = entry.file_name().to_string_lossy().to_string();
                collect_hashes(knowledge_root, &entry.path(), &id, &mut current)?;
                collect_document_hashes(knowledge_root, &id, &mut current)?;
            }
        }
    }
    Ok(current != manifest.files)
}

fn collect_document_hashes(
    knowledge_root: &Path,
    project_id: &str,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    let dir = knowledge_root
        .join(".memhive")
        .join("documents")
        .join(project_id);
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        files.insert(rel, hash_text(&text));
    }
    Ok(())
}

pub fn search(
    knowledge_root: &Path,
    project_id: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    if is_stale(knowledge_root)? {
        sync(knowledge_root)?;
    }
    let conn = Connection::open(index_path(knowledge_root)).map_err(sql_err)?;
    let governing = governing_paths(knowledge_root, project_id)?;
    let mut hits = Vec::new();
    let fts_query = fts_query(query);
    if !fts_query.is_empty() {
        let mut stmt = conn
            .prepare(
                "SELECT path, title, body FROM records_fts
                 WHERE records_fts MATCH ?1 AND project_id = ?2
                 LIMIT ?3",
            )
            .map_err(sql_err)?;
        let fetch = (limit.max(1) * 4) as i64;
        let rows = stmt
            .query_map(params![fts_query, project_id, fetch], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_err)?;
        for row in rows {
            let (path, title, body) = row.map_err(sql_err)?;
            let governing_hit = governing.iter().any(|item| item == &path);
            let status = status_for(&conn, project_id, &path)?;
            hits.push(SearchHit {
                label: label_for_status(&path, &status),
                governing: governing_hit,
                excerpt: excerpt(&body, query),
                status,
                project_id: project_id.to_string(),
                path,
                title,
            });
        }
    }

    hits.sort_by_key(|hit| {
        (
            !hit.governing,
            hit.label != "AuthoritativeKnowledge",
            hit.label == "UnverifiedExtraction",
        )
    });
    hits.truncate(limit.max(1));
    Ok(hits)
}

pub fn related_paths(knowledge_root: &Path, project_id: &str, path: &str) -> Result<Vec<String>> {
    if is_stale(knowledge_root)? {
        sync(knowledge_root)?;
    }
    let conn = Connection::open(index_path(knowledge_root)).map_err(sql_err)?;
    let mut stmt = conn
        .prepare("SELECT target, relation FROM edges WHERE project_id = ?1 AND source = ?2")
        .map_err(sql_err)?;
    let rows = stmt
        .query_map(params![project_id, path], |row| {
            Ok(format!(
                "{} ({})",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .map_err(sql_err)?;
    let mut related = Vec::new();
    for row in rows {
        related.push(row.map_err(sql_err)?);
    }
    Ok(related)
}

pub fn sync(knowledge_root: &Path) -> Result<IndexManifest> {
    if !index_path(knowledge_root).exists() || !manifest_path(knowledge_root).exists() {
        return rebuild(knowledge_root);
    }
    let previous: IndexManifest =
        serde_json::from_str(&fs::read_to_string(manifest_path(knowledge_root))?)?;
    let mut current = HashMap::new();
    collect_hashes(
        knowledge_root,
        &knowledge_root.join("shared"),
        "shared",
        &mut current,
    )?;
    let projects = knowledge_root.join("projects");
    if projects.exists() {
        for entry in fs::read_dir(&projects)? {
            let entry = entry?;
            if entry.path().is_dir() {
                let id = entry.file_name().to_string_lossy().to_string();
                collect_hashes(knowledge_root, &entry.path(), &id, &mut current)?;
                collect_document_hashes(knowledge_root, &id, &mut current)?;
            }
        }
    }
    if current == previous.files {
        return Ok(previous);
    }
    let conn = Connection::open(index_path(knowledge_root)).map_err(sql_err)?;
    for path in previous.files.keys() {
        if !current.contains_key(path) {
            delete_indexed(&conn, path)?;
        }
    }
    let mut changed_projects = HashMap::<String, PathBuf>::new();
    for (path, hash) in &current {
        if previous.files.get(path) != Some(hash) {
            delete_indexed(&conn, path)?;
            if let Some(project_id) = project_id_for_indexed_path(path) {
                let dir = if project_id == "shared" {
                    knowledge_root.join("shared")
                } else {
                    knowledge_root.join("projects").join(&project_id)
                };
                changed_projects.insert(project_id, dir);
            }
        }
    }
    let mut files = previous.files.clone();
    files.retain(|path, _| current.contains_key(path));
    for (project_id, dir) in changed_projects {
        if project_id == "shared" || dir.exists() {
            reindex_changed(
                &conn,
                knowledge_root,
                &project_id,
                &dir,
                &current,
                &mut files,
            )?;
        }
        if project_id != "shared" {
            reindex_changed_documents(&conn, knowledge_root, &project_id, &current, &mut files)?;
        }
    }
    let manifest = IndexManifest {
        generated_at: now_secs(),
        files: current,
    };
    fs::write(
        manifest_path(knowledge_root),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

fn delete_indexed(conn: &Connection, path: &str) -> Result<()> {
    conn.execute("DELETE FROM records WHERE path = ?1", params![path])
        .map_err(sql_err)?;
    conn.execute("DELETE FROM records_fts WHERE path = ?1", params![path])
        .map_err(sql_err)?;
    conn.execute("DELETE FROM edges WHERE source = ?1", params![path])
        .map_err(sql_err)?;
    Ok(())
}

fn project_id_for_indexed_path(path: &str) -> Option<String> {
    if path.starts_with("shared/") {
        return Some("shared".to_string());
    }
    if let Some(rest) = path.strip_prefix("projects/") {
        return rest.split('/').next().map(str::to_string);
    }
    if let Some(rest) = path.strip_prefix(".memhive/documents/") {
        return rest.split('/').next().map(str::to_string);
    }
    None
}

fn reindex_changed(
    conn: &Connection,
    knowledge_root: &Path,
    project_id: &str,
    dir: &Path,
    current: &HashMap<String, String>,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for relative in list_markdown(dir)? {
        let path = dir.join(&relative);
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if files.get(&rel) == current.get(&rel) {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let parsed = parse_markdown(&text);
        let hash = hash_text(&text);
        files.insert(rel.clone(), hash.clone());
        let title = parsed.title.unwrap_or_else(|| rel.clone());
        let status = parsed
            .status
            .map(|value| format!("{value:?}"))
            .unwrap_or_else(|| "Recorded".to_string());
        conn.execute(
            "INSERT INTO records(project_id, path, title, status, body, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id, rel, title, status, text, hash],
        )
        .map_err(sql_err)?;
        conn.execute(
            "INSERT INTO records_fts(project_id, path, title, body) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, rel, title, text],
        )
        .map_err(sql_err)?;
        for edge in memhive_graph::edges_from_markdown(&path, &text) {
            conn.execute(
                "INSERT INTO edges(project_id, source, target, relation) VALUES (?1, ?2, ?3, ?4)",
                params![project_id, rel, edge.to, edge.relation],
            )
            .map_err(sql_err)?;
        }
    }
    Ok(())
}

fn reindex_changed_documents(
    conn: &Connection,
    knowledge_root: &Path,
    project_id: &str,
    current: &HashMap<String, String>,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    let dir = knowledge_root
        .join(".memhive")
        .join("documents")
        .join(project_id);
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if files.get(&rel) == current.get(&rel) {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let value: serde_json::Value = serde_json::from_str(&text)?;
        let body = value
            .get("sections")
            .and_then(|sections| sections.as_array())
            .map(|sections| {
                sections
                    .iter()
                    .filter_map(|section| section.get("content").and_then(|item| item.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let hash = hash_text(&text);
        let title = value
            .get("title")
            .and_then(|item| item.as_str())
            .unwrap_or(&rel)
            .to_string();
        conn.execute(
            "INSERT INTO records(project_id, path, title, status, body, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id, rel, title, "UnverifiedExtraction", body, hash],
        )
        .map_err(sql_err)?;
        conn.execute(
            "INSERT INTO records_fts(project_id, path, title, body) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, rel, title, body],
        )
        .map_err(sql_err)?;
        files.insert(rel, hash);
    }
    Ok(())
}

fn index_tree(
    conn: &Connection,
    knowledge_root: &Path,
    project_id: &str,
    dir: &Path,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for relative in list_markdown(dir)? {
        let path = dir.join(&relative);
        let text = fs::read_to_string(&path)?;
        let parsed = parse_markdown(&text);
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let hash = hash_text(&text);
        files.insert(rel.clone(), hash.clone());
        let title = parsed.title.unwrap_or_else(|| rel.clone());
        let status = parsed
            .status
            .map(|value| format!("{value:?}"))
            .unwrap_or_else(|| "Recorded".to_string());
        conn.execute(
            "INSERT INTO records(project_id, path, title, status, body, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id, rel, title, status, text, hash],
        )
        .map_err(sql_err)?;
        conn.execute(
            "INSERT INTO records_fts(project_id, path, title, body) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, rel, title, text],
        )
        .map_err(sql_err)?;
        for edge in memhive_graph::edges_from_markdown(&path, &text) {
            conn.execute(
                "INSERT INTO edges(project_id, source, target, relation) VALUES (?1, ?2, ?3, ?4)",
                params![project_id, rel, edge.to, edge.relation],
            )
            .map_err(sql_err)?;
        }
    }
    index_document_cache(conn, knowledge_root, project_id, files)?;
    Ok(())
}

fn index_document_cache(
    conn: &Connection,
    knowledge_root: &Path,
    project_id: &str,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    let dir = knowledge_root
        .join(".memhive")
        .join("documents")
        .join(project_id);
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let value: serde_json::Value = serde_json::from_str(&text)?;
        let body = value
            .get("sections")
            .and_then(|sections| sections.as_array())
            .map(|sections| {
                sections
                    .iter()
                    .filter_map(|section| section.get("content").and_then(|item| item.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let hash = hash_text(&text);
        files.insert(rel.clone(), hash.clone());
        let title = value
            .get("title")
            .and_then(|item| item.as_str())
            .unwrap_or(&rel)
            .to_string();
        conn.execute(
            "INSERT INTO records(project_id, path, title, status, body, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id, rel, title, "UnverifiedExtraction", body, hash],
        )
        .map_err(sql_err)?;
        conn.execute(
            "INSERT INTO records_fts(project_id, path, title, body) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, rel, title, body],
        )
        .map_err(sql_err)?;
    }
    Ok(())
}

fn label_for_status(path: &str, status: &str) -> String {
    if path.contains(".memhive/documents/") {
        "UnverifiedExtraction".to_string()
    } else if status.eq_ignore_ascii_case("Proposed") || status.eq_ignore_ascii_case("Draft") {
        "ProposedKnowledge".to_string()
    } else {
        "AuthoritativeKnowledge".to_string()
    }
}

fn collect_hashes(
    knowledge_root: &Path,
    dir: &Path,
    project_id: &str,
    files: &mut HashMap<String, String>,
) -> Result<()> {
    let _ = project_id;
    if !dir.exists() {
        return Ok(());
    }
    for relative in list_markdown(dir)? {
        let path = dir.join(relative);
        let text = fs::read_to_string(&path)?;
        let rel = path
            .strip_prefix(knowledge_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        files.insert(rel, hash_text(&text));
    }
    Ok(())
}

pub fn current_markdown(knowledge_root: &Path, project_id: &str) -> Result<Option<String>> {
    if !safe_project_id(project_id) {
        return Err(MemHiveError::PathEscape(PathBuf::from(project_id)));
    }
    let path = memhive_storage::authorised_join(
        knowledge_root,
        Path::new("projects")
            .join(project_id)
            .join("CURRENT.md")
            .as_path(),
    )?;
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(fs::read_to_string(path)?))
}

fn safe_project_id(project_id: &str) -> bool {
    !project_id.is_empty()
        && project_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn governing_paths(knowledge_root: &Path, project_id: &str) -> Result<Vec<String>> {
    if !safe_project_id(project_id) {
        return Err(MemHiveError::PathEscape(PathBuf::from(project_id)));
    }
    let current = knowledge_root
        .join("projects")
        .join(project_id)
        .join("CURRENT.md");
    if !current.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(current)?;
    Ok(parse_markdown(&text)
        .links
        .into_iter()
        .map(|link| {
            format!(
                "projects/{project_id}/{}",
                link.split('#').next().unwrap_or(&link).replace('\\', "/")
            )
        })
        .collect())
}

fn status_for(conn: &Connection, project_id: &str, path: &str) -> Result<String> {
    conn.query_row(
        "SELECT status FROM records WHERE project_id = ?1 AND path = ?2",
        params![project_id, path],
        |row| row.get(0),
    )
    .map_err(sql_err)
}

fn fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|term| {
            term.chars()
                .filter(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '-')
                .collect::<String>()
        })
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

fn excerpt(body: &str, query: &str) -> String {
    let lowered = body.to_lowercase();
    let needle = query.split_whitespace().next().unwrap_or("").to_lowercase();
    let start = if needle.is_empty() {
        0
    } else {
        lowered.find(&needle).unwrap_or(0)
    };
    body.chars().skip(start).take(280).collect()
}

fn hash_text(text: &str) -> String {
    encode(Sha256::digest(text.as_bytes()))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn sql_err(err: rusqlite::Error) -> MemHiveError {
    MemHiveError::msg(format!("sqlite error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use memhive_storage::{initialise_project, initialise_root};
    use std::fs;

    #[test]
    fn search_does_not_return_other_project_records() {
        let dir = tempfile::tempdir().unwrap();
        initialise_root(dir.path()).unwrap();
        let first = initialise_project(dir.path(), Path::new("projects/mh-one"), "One").unwrap();
        let second = initialise_project(dir.path(), Path::new("projects/mh-two"), "Two").unwrap();
        fs::write(
            first.join("decisions").join("auth.md"),
            "# Auth\n\nProject one authentication.\n",
        )
        .unwrap();
        fs::write(
            second.join("decisions").join("auth.md"),
            "# Auth\n\nProject two authentication.\n",
        )
        .unwrap();
        rebuild(dir.path()).unwrap();
        let hits = search(dir.path(), "mh-one", "authentication", 5).unwrap();
        assert!(hits.iter().all(|hit| hit.project_id == "mh-one"));
        assert!(hits.iter().any(|hit| hit.path.contains("mh-one")));
        assert!(!hits.iter().any(|hit| hit.path.contains("mh-two")));
    }
}
