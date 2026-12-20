//! Disposable SQLite FTS5 retrieval. Markdown remains authoritative.

use hex::encode;
use memhive_core::{MemHiveError, Result};
use memhive_parser::parse_markdown;
use memhive_storage::list_markdown;
use rusqlite::{params, Connection, TransactionBehavior};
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
    pub related: Vec<String>,
}

pub fn index_path(knowledge_root: &Path) -> PathBuf {
    knowledge_root.join(".memhive").join("index.db")
}

pub fn manifest_path(knowledge_root: &Path) -> PathBuf {
    knowledge_root.join(".memhive").join("index-manifest.json")
}

pub fn rebuild(knowledge_root: &Path) -> Result<IndexManifest> {
    let path = memhive_storage::authorised_join(knowledge_root, Path::new(".memhive/index.db"))?;
    if path.exists() {
        let inspection =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|conn| {
                    conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
                });
        let corrupt = match inspection {
            Ok(report) => report != "ok",
            Err(rusqlite::Error::SqliteFailure(error, _)) => matches!(
                error.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            ),
            Err(_) => false,
        };
        if corrupt {
            let temp =
                tempfile::NamedTempFile::new_in(knowledge_root.join(".memhive"))?.into_temp_path();
            let mut conn = Connection::open(&temp).map_err(sql_err)?;
            ensure_schema(&mut conn)?;
            let manifest = refresh_all_records(&mut conn, knowledge_root, false)?;
            drop(conn);
            temp.persist(path).map_err(|err| err.error)?;
            write_manifest(knowledge_root, &manifest)?;
            return Ok(manifest);
        }
    }
    refresh_all(knowledge_root, true)
}

pub fn sync(knowledge_root: &Path) -> Result<IndexManifest> {
    refresh_all(knowledge_root, false)
}

fn refresh_all(root: &Path, rebuild: bool) -> Result<IndexManifest> {
    let mut conn = open_index(root)?;
    let manifest = refresh_all_records(&mut conn, root, rebuild)?;
    write_manifest(root, &manifest)?;
    Ok(manifest)
}

fn refresh_all_records(conn: &mut Connection, root: &Path, rebuild: bool) -> Result<IndexManifest> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    if rebuild {
        tx.execute_batch("DELETE FROM records_fts; DELETE FROM edges; DELETE FROM records;")
            .map_err(sql_err)?;
    }
    refresh(&tx, root, None)?;
    let manifest = IndexManifest {
        generated_at: now_secs(),
        files: indexed_hashes(&tx, None)?,
    };
    tx.commit().map_err(sql_err)?;
    Ok(manifest)
}

fn write_manifest(root: &Path, manifest: &IndexManifest) -> Result<()> {
    memhive_storage::write_atomic(
        &manifest_path(root),
        &serde_json::to_string_pretty(manifest)?,
    )
}

pub fn is_stale(root: &Path) -> Result<bool> {
    if !index_path(root).exists() {
        return Ok(true);
    }
    let conn = open_index(root)?;
    let mut indexed = indexed_hashes(&conn, None)?;
    for (_, path) in input_paths(root, None)? {
        let hash = hash_text(&fs::read_to_string(root.join(&path))?);
        if indexed.remove(&path).as_ref() != Some(&hash) {
            return Ok(true);
        }
    }
    Ok(!indexed.is_empty())
}

fn open_index(root: &Path) -> Result<Connection> {
    let path = memhive_storage::authorised_join(root, Path::new(".memhive/index.db"))?;
    fs::create_dir_all(root.join(".memhive"))?;
    let mut conn = Connection::open(path).map_err(sql_err)?;
    ensure_schema(&mut conn)?;
    Ok(conn)
}

fn ensure_schema(conn: &mut Connection) -> Result<()> {
    let version =
        |conn: &Connection| conn.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0));
    if version(conn).map_err(sql_err)? == 0 {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;
        if version(&tx).map_err(sql_err)? == 0 {
            tx.execute_batch(
                "DROP TABLE IF EXISTS records_fts;
                 DROP TABLE IF EXISTS edges;
                 DROP TABLE IF EXISTS records;
                 CREATE TABLE records (
                    project_id TEXT NOT NULL,
                    path TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL,
                    status TEXT NOT NULL,
                    hash TEXT NOT NULL,
                    PRIMARY KEY (project_id, path)
                 );
                 CREATE VIRTUAL TABLE records_fts USING fts5(project_id UNINDEXED, path UNINDEXED, title, body);
                 CREATE TABLE edges (
                    project_id TEXT NOT NULL,
                    source TEXT NOT NULL,
                    target TEXT NOT NULL,
                    relation TEXT NOT NULL
                 );
                 CREATE INDEX edges_by_source ON edges(source, project_id);
                PRAGMA user_version = 1;",
            ).map_err(sql_err)?;
        }
        tx.commit().map_err(sql_err)?;
    }
    Ok(())
}

fn indexed_hashes(conn: &Connection, project_id: Option<&str>) -> Result<HashMap<String, String>> {
    let sql = if project_id.is_some() {
        "SELECT path, hash FROM records WHERE project_id = ?1"
    } else {
        "SELECT path, hash FROM records WHERE ?1 IS NULL"
    };
    let mut stmt = conn.prepare(sql).map_err(sql_err)?;
    let rows = stmt
        .query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sql_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
}

fn input_paths(root: &Path, project_id: Option<&str>) -> Result<Vec<(String, String)>> {
    let projects = root.join("projects");
    let mut scopes = Vec::new();
    if let Some(id) = project_id {
        scopes.push((id.to_string(), projects.join(id)));
    } else {
        scopes.push(("shared".to_string(), root.join("shared")));
        if projects.exists() {
            for entry in fs::read_dir(projects)? {
                let entry = entry?;
                let id = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type()?.is_dir() && safe_project_id(&id) && id != "shared" {
                    scopes.push((id, entry.path()));
                }
            }
        }
    }
    let mut files = Vec::new();
    for (id, dir) in scopes {
        let mut add = |path: PathBuf| -> Result<()> {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| MemHiveError::PathEscape(path.clone()))?;
            files.push((id.clone(), relative.to_string_lossy().replace('\\', "/")));
            Ok(())
        };
        for relative in list_markdown(&dir)? {
            add(dir.join(relative))?;
        }
        if id != "shared" && fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            let cache =
                memhive_storage::authorised_join(root, &Path::new(".memhive/documents").join(&id))?;
            if fs::symlink_metadata(&cache).is_ok_and(|meta| meta.is_dir()) {
                for entry in fs::read_dir(cache)? {
                    let entry = entry?;
                    if entry.file_type()?.is_file()
                        && entry.path().extension().is_some_and(|ext| ext == "json")
                    {
                        add(entry.path())?;
                    }
                }
            }
        }
    }
    Ok(files)
}

fn refresh(conn: &Connection, root: &Path, project_id: Option<&str>) -> Result<()> {
    let mut previous = indexed_hashes(conn, project_id)?;
    for (id, path) in input_paths(root, project_id)? {
        let text = fs::read_to_string(root.join(&path))?;
        let hash = hash_text(&text);
        let old_hash = previous.remove(&path);
        if old_hash.as_ref() == Some(&hash) {
            continue;
        }
        if old_hash.is_some() {
            delete_indexed(conn, &path)?;
        }
        if path.starts_with(".memhive/documents/") {
            let value: serde_json::Value = serde_json::from_str(&text)?;
            let body = value["sections"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|section| section["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let title = value["title"]
                .as_str()
                .or(value["source_path"].as_str())
                .unwrap_or(&path);
            index_record(
                conn,
                &id,
                &path,
                title,
                "UnverifiedExtraction",
                &body,
                &hash,
            )?;
        } else {
            let parsed = parse_markdown(&text);
            let status = parsed
                .decision_status
                .map(|status| status.as_str().to_string())
                .or_else(|| parsed.task_status.map(|status| status.as_str().to_string()))
                .or_else(|| parsed.status.map(|status| format!("{status:?}")))
                .unwrap_or_else(|| "Recorded".to_string());
            index_record(
                conn,
                &id,
                &path,
                parsed.title.as_deref().unwrap_or(&path),
                &status,
                &text,
                &hash,
            )?;
            for edge in memhive_graph::edges_from_record(&root.join(&path), parsed) {
                conn.execute(
                    "INSERT INTO edges(project_id, source, target, relation) VALUES (?1, ?2, ?3, ?4)",
                    params![id, path, edge.to, edge.relation],
                ).map_err(sql_err)?;
            }
        }
    }
    for path in previous.into_keys() {
        delete_indexed(conn, &path)?;
    }
    Ok(())
}

fn index_record(
    conn: &Connection,
    id: &str,
    path: &str,
    title: &str,
    status: &str,
    text: &str,
    hash: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO records(project_id, path, title, status, hash) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, path, title, status, hash],
    )
    .map_err(sql_err)?;
    conn.execute(
        "INSERT INTO records_fts(rowid, project_id, path, title, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![conn.last_insert_rowid(), id, path, title, text],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn delete_indexed(conn: &Connection, path: &str) -> Result<()> {
    for statement in [
        "DELETE FROM records_fts WHERE rowid = (SELECT rowid FROM records WHERE path = ?1)",
        "DELETE FROM records WHERE path = ?1",
        "DELETE FROM edges WHERE source = ?1",
    ] {
        conn.execute(statement, [path]).map_err(sql_err)?;
    }
    Ok(())
}

pub fn search(root: &Path, project_id: &str, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let fts_query = fts_query(query);
    if fts_query.is_empty() {
        return Ok(Vec::new());
    }
    let governing = governing_paths(root, project_id)?;
    let mut conn = open_index(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    refresh(&tx, root, Some(project_id))?;
    tx.commit().map_err(sql_err)?;
    query_index(&conn, project_id, query, &fts_query, &governing, limit)
}

pub fn preview(root: &Path, project_id: &str, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    let fts_query = fts_query(query);
    if fts_query.is_empty() {
        return Ok(Vec::new());
    }
    let governing = governing_paths(root, project_id)?;
    let mut conn = Connection::open_in_memory().map_err(sql_err)?;
    ensure_schema(&mut conn)?;
    let tx = conn.transaction().map_err(sql_err)?;
    refresh(&tx, root, Some(project_id))?;
    query_index(&tx, project_id, query, &fts_query, &governing, limit)
}

fn query_index(
    conn: &Connection,
    project_id: &str,
    query: &str,
    fts_query: &str,
    governing: &[String],
    limit: usize,
) -> Result<Vec<SearchHit>> {
    let mut stmt = conn
        .prepare(
            "SELECT r.path, r.title, r.status, records_fts.body,
                (r.status IN ('Accepted', 'Recorded', 'PartiallyAccepted')
                 AND r.path IN (SELECT value FROM json_each(?3))) AS governing
         FROM records_fts JOIN records r ON r.rowid = records_fts.rowid
         WHERE records_fts MATCH ?1 AND r.project_id = ?2
         ORDER BY governing DESC,
           CASE r.status
             WHEN 'Accepted' THEN 0
             WHEN 'Proposed' THEN 1 WHEN 'UnderReview' THEN 1 WHEN 'Draft' THEN 1
             WHEN 'Rejected' THEN 3 WHEN 'Deprecated' THEN 3
             WHEN 'Superseded' THEN 4 WHEN 'UnverifiedExtraction' THEN 5
             ELSE 2
           END,
           bm25(records_fts), r.path
         LIMIT ?4",
        )
        .map_err(sql_err)?;
    let hits = stmt
        .query_map(
            params![
                fts_query,
                project_id,
                serde_json::to_string(governing)?,
                i64::try_from(limit.max(1)).unwrap_or(i64::MAX)
            ],
            |row| {
                let path: String = row.get(0)?;
                let status: String = row.get(2)?;
                Ok(SearchHit {
                    project_id: project_id.to_string(),
                    label: label_for_status(&path, &status),
                    path,
                    title: row.get(1)?,
                    status,
                    excerpt: excerpt(&row.get::<_, String>(3)?, query),
                    governing: row.get(4)?,
                    related: Vec::new(),
                })
            },
        )
        .map_err(sql_err)?;
    let mut hits = hits
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_err)?;
    for hit in &mut hits {
        hit.related = indexed_edges(conn, project_id, &hit.path)?;
    }
    Ok(hits)
}

pub fn related_paths(root: &Path, project_id: &str, path: &str) -> Result<Vec<String>> {
    if !safe_project_id(project_id) {
        return Err(MemHiveError::PathEscape(PathBuf::from(project_id)));
    }
    let mut conn = open_index(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    refresh(&tx, root, Some(project_id))?;
    let related = indexed_edges(&tx, project_id, path)?;
    tx.commit().map_err(sql_err)?;
    Ok(related)
}

fn indexed_edges(conn: &Connection, project_id: &str, path: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT target, relation FROM edges WHERE project_id = ?1 AND source = ?2 ORDER BY target, relation",
    ).map_err(sql_err)?;
    let rows = stmt
        .query_map(params![project_id, path], |row| {
            Ok(format!(
                "{} ({})",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .map_err(sql_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
}

fn label_for_status(path: &str, status: &str) -> String {
    if path.starts_with(".memhive/documents/") {
        "UnverifiedExtraction".to_string()
    } else if matches!(status, "Proposed" | "UnderReview" | "Draft") {
        "ProposedKnowledge".to_string()
    } else {
        "AuthoritativeKnowledge".to_string()
    }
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
    let Some(text) = current_markdown(knowledge_root, project_id)? else {
        return Ok(Vec::new());
    };
    Ok(parse_markdown(&text)
        .links
        .into_iter()
        .map(|link| {
            format!(
                "projects/{project_id}/{}",
                link.split('#')
                    .next()
                    .unwrap_or(&link)
                    .trim_start_matches("./")
                    .replace('\\', "/")
            )
        })
        .collect())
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
    let start = lowered[..start].chars().count();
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

    #[test]
    fn governing_rank_applies_before_limit_and_refresh_stays_in_project() {
        let root = tempfile::tempdir().unwrap();
        initialise_root(root.path()).unwrap();
        let project = initialise_project(root.path(), Path::new("projects/mh-one"), "One").unwrap();
        let other = initialise_project(root.path(), Path::new("projects/mh-two"), "Two").unwrap();
        for index in 0..12 {
            fs::write(
                project.join("decisions").join(format!("a{index}.md")),
                "# Earlier\n\nStatus: Proposed\n\nTelemetry.",
            )
            .unwrap();
        }
        let governor = project.join("decisions/z.md");
        fs::write(
            &governor,
            "---\nstatus: Accepted\n---\n# Governor\n\nTelemetry.",
        )
        .unwrap();
        fs::write(
            project.join("CURRENT.md"),
            "# Current\n\n- Telemetry: [Decision](./decisions/z.md)",
        )
        .unwrap();
        fs::write(other.join("decisions/bad.md"), [0xff]).unwrap();
        let hits = search(root.path(), "mh-one", "telemetry", 1).unwrap();
        assert_eq!(hits[0].title, "Governor");
        assert!(hits[0].governing);
        fs::remove_file(governor).unwrap();
        let hits = search(root.path(), "mh-one", "telemetry", 20).unwrap();
        assert!(hits.iter().all(|hit| hit.title != "Governor"));
    }

    #[test]
    fn failed_refresh_keeps_previous_index_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let project = initialise_project(root.path(), Path::new("projects/mh-one"), "One").unwrap();
        let record = project.join("decisions/source.md");
        fs::write(&record, "# Original\n\nTelemetry.").unwrap();
        sync(root.path()).unwrap();
        fs::write(&record, "# Updated\n\nTelemetry.").unwrap();
        fs::write(project.join("z.md"), [0xff]).unwrap();
        assert!(sync(root.path()).is_err());
        let conn = open_index(root.path()).unwrap();
        let title: String = conn
            .query_row(
                "SELECT title FROM records WHERE path = 'projects/mh-one/decisions/source.md'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(title, "Original");
    }

    #[test]
    fn rebuild_recovers_a_corrupt_disposable_index() {
        let root = tempfile::tempdir().unwrap();
        initialise_root(root.path()).unwrap();
        let project = initialise_project(root.path(), Path::new("projects/mh-one"), "One").unwrap();
        fs::write(project.join("note.md"), "# Notes\n\nTelemetry.").unwrap();
        fs::write(index_path(root.path()), b"invalid SQLite file").unwrap();
        rebuild(root.path()).unwrap();
        assert_eq!(
            search(root.path(), "mh-one", "telemetry", 5).unwrap().len(),
            1
        );
    }
}
