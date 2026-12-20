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
            }
        }
    }
    Ok(current != manifest.files)
}

pub fn search(
    knowledge_root: &Path,
    project_id: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    if is_stale(knowledge_root)? {
        rebuild(knowledge_root)?;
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
        let rows = stmt
            .query_map(params![fts_query, project_id, limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_err)?;
        for row in rows {
            let (path, title, body) = row.map_err(sql_err)?;
            hits.push(SearchHit {
                governing: governing.iter().any(|item| item == &path),
                excerpt: excerpt(&body, query),
                status: status_for(&conn, project_id, &path)?,
                project_id: project_id.to_string(),
                path,
                title,
            });
        }
    }

    hits.sort_by_key(|hit| !hit.governing);
    hits.truncate(limit.max(1));
    Ok(hits)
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
    Ok(())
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
