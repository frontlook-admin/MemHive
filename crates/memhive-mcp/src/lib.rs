//! MCP server named miv. Stdio JSON-RPC with Content-Length framing.

use memhive_config::{default_registry_path, ProjectRegistry, ResolveQuery, Settings};
use memhive_core::{MemHiveError, Result, MCP_SERVER_NAME, PRODUCT_NAME};
use memhive_search::search;
use memhive_storage::authorised_join;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const MAX_FRAME_BYTES: usize = 1_048_576;

pub fn serve_stdio() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut reader = stdin.lock();
    while let Some(message) = read_message(&mut reader)? {
        match handle_message(&message) {
            Ok(Some(response)) => write_message(&mut stdout, &response)?,
            Ok(None) => {}
            Err(err) => {
                let id = message.get("id").cloned().unwrap_or(Value::Null);
                write_message(
                    &mut stdout,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32000, "message": err.to_string() }
                    }),
                )?;
            }
        }
    }
    Ok(())
}

fn handle_message(message: &Value) -> Result<Option<Value>> {
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let id = message.get("id").cloned();
    if id.is_none() {
        return Ok(None);
    }
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": MCP_SERVER_NAME, "version": "0.1.0" }
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_schemas() }),
        "tools/call" => match call_tool(message.get("params").cloned().unwrap_or(json!({}))) {
            Ok(value) => value,
            Err(err) => json!({
                "isError": true,
                "content": [{ "type": "text", "text": err.to_string() }]
            }),
        },
        _ => {
            return Ok(Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {method}") }
            })));
        }
    };
    Ok(Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })))
}

fn tool_schemas() -> Vec<Value> {
    vec![
        tool(
            "knowledge.search",
            "Search the active project's Markdown knowledge",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["query"]
            }),
        ),
        tool(
            "knowledge.get_current",
            "Read CURRENT.md for the active project",
            json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } }
            }),
        ),
        tool(
            "knowledge.validate",
            "Validate knowledge records",
            json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } }
            }),
        ),
        tool(
            "knowledge.resolve_project",
            "Resolve the active project",
            json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "workspace": { "type": "string" }
                }
            }),
        ),
        tool(
            "knowledge.resume",
            "Resume the active project from CURRENT.md and a derived handover",
            json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } }
            }),
        ),
        tool(
            "knowledge.why",
            "Explain a decision from authoritative Markdown",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["query"]
            }),
        ),
        tool(
            "knowledge.challenge",
            "Challenge a proposal against accepted decisions",
            json!({
                "type": "object",
                "properties": {
                    "proposal": { "type": "string" },
                    "authorised_revision": { "type": "boolean" },
                    "project_id": { "type": "string" }
                },
                "required": ["proposal"]
            }),
        ),
        tool(
            "knowledge.progress",
            "Report progress from authoritative task states",
            json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } }
            }),
        ),
        tool(
            "knowledge.handover",
            "Derive a compact session handover from existing records",
            json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } }
            }),
        ),
        tool(
            "knowledge.document_ingest",
            "Extract a document and return a proposal. Never accepts knowledge.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "project_id": { "type": "string" }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "knowledge.document_analyse",
            "Analyse a document and return Proposed candidates with provenance",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "knowledge.lessons",
            "Retrieve project lessons",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "project_id": { "type": "string" }
                }
            }),
        ),
        tool(
            "knowledge.decision_transition",
            "Apply a validated decision lifecycle transition",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "status": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["id", "status"]
            }),
        ),
        tool(
            "knowledge.task_transition",
            "Apply a validated task lifecycle transition",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "status": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["id", "status"]
            }),
        ),
    ]
}

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema
    })
}

fn call_tool(params: Value) -> Result<Value> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    match name {
        "knowledge.search" => tool_search(&args),
        "knowledge.get_current" => tool_current(&args),
        "knowledge.validate" => tool_validate(&args),
        "knowledge.resolve_project" => tool_resolve(&args),
        "knowledge.resume" => tool_resume(&args),
        "knowledge.why" => tool_why(&args),
        "knowledge.challenge" => tool_challenge(&args),
        "knowledge.progress" => tool_progress(&args),
        "knowledge.handover" => tool_handover(&args),
        "knowledge.document_ingest" => tool_document_ingest(&args),
        "knowledge.document_analyse" => tool_document_analyse(&args),
        "knowledge.lessons" => tool_lessons(&args),
        "knowledge.decision_transition" => tool_decision_transition(&args),
        "knowledge.task_transition" => tool_task_transition(&args),
        other => Ok(json!({
            "isError": true,
            "content": [{ "type": "text", "text": format!("unknown tool: {other}") }]
        })),
    }
}

fn ok_text(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }]
    })
}

fn err_text(text: String) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": text }]
    })
}

fn tool_search(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("query is required"))?;
    let project = resolve_from_args(&settings, args)?;
    let lowered = query.to_ascii_lowercase();
    if lowered.contains("why")
        || lowered.contains("decision")
        || lowered.contains("progress")
        || lowered.contains("handover")
        || lowered.contains("resume")
        || lowered.contains("gap")
        || lowered.contains("requirement")
        || lowered.contains("challenge")
    {
        return Ok(ok_text(memhive_planning::retrieve_intent(
            &settings.knowledge_root,
            project.id.as_str(),
            &project_dir(&settings, &project)?,
            &project.workspace,
            query,
        )?));
    }
    let hits = search(&settings.knowledge_root, project.id.as_str(), query, 5)?;
    if hits.is_empty() {
        return Ok(err_text(
            "insufficient evidence: no matching records".to_string(),
        ));
    }
    Ok(ok_text(serde_json::to_string_pretty(
        &hits
            .iter()
            .map(|hit| {
                json!({
                    "project_id": hit.project_id,
                    "path": hit.path,
                    "title": hit.title,
                    "status": hit.status,
                    "governing": hit.governing,
                    "label": hit.label,
                    "related": hit.related,
                    "excerpt": hit.excerpt
                })
            })
            .collect::<Vec<_>>(),
    )?))
}

fn tool_current(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let path = authorised_join(
        &settings.knowledge_root,
        &project.knowledge_path.join("CURRENT.md"),
    )?;
    Ok(ok_text(std::fs::read_to_string(path)?))
}

fn tool_validate(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let issues = memhive_validator::validate_project(
        &settings.knowledge_root,
        &authorised_join(&settings.knowledge_root, &project.knowledge_path)?,
    )?;
    if issues.is_empty() {
        Ok(ok_text("validation passed".to_string()))
    } else {
        let text = issues
            .iter()
            .map(|issue| format!("{}: {}", issue.path.display(), issue.message))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(err_text(text))
    }
}

fn tool_resolve(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    Ok(ok_text(format!("{} {}", project.id, project.name)))
}

fn project_dir(
    settings: &Settings,
    project: &memhive_config::ProjectRecord,
) -> Result<std::path::PathBuf> {
    authorised_join(&settings.knowledge_root, &project.knowledge_path)
}

fn tool_resume(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    Ok(ok_text(memhive_planning::resume(
        &settings.knowledge_root,
        project.id.as_str(),
        &project_dir(&settings, &project)?,
        &project.workspace,
    )?))
}

fn tool_why(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("query is required"))?;
    let project = resolve_from_args(&settings, args)?;
    Ok(ok_text(memhive_decisions::why(
        &project_dir(&settings, &project)?,
        query,
    )?))
}

fn tool_challenge(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let proposal = args
        .get("proposal")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("proposal is required"))?;
    let authorised = args
        .get("authorised_revision")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let project = resolve_from_args(&settings, args)?;
    let result = memhive_decisions::challenge(
        &project_dir(&settings, &project)?,
        proposal,
        settings.challenge_mode,
        authorised,
    )?;
    Ok(ok_text(serde_json::to_string_pretty(&json!({
        "class": format!("{:?}", result.class),
        "mode": format!("{:?}", result.mode),
        "records": result.records,
        "summary": result.summary,
        "questions": result.questions
    }))?))
}

fn tool_progress(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let report =
        memhive_planning::progress(&project_dir(&settings, &project)?, &project.workspace)?;
    Ok(ok_text(serde_json::to_string_pretty(&json!({
        "milestone": report.milestone,
        "completed": report.completed,
        "verified": report.verified,
        "in_progress": report.in_progress,
        "remaining": report.remaining,
        "blocked": report.blocked,
        "needs_verification": report.needs_verification,
        "verification_issues": report.verification_issues,
        "pending_decision_reviews": report.pending_decision_reviews,
        "next_action": report.next_action,
        "weighted_percent": report.weighted_percent,
        "limitation": report.limitation
    }))?))
}

fn tool_handover(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    Ok(ok_text(memhive_planning::handover(
        &project_dir(&settings, &project)?,
        &project.workspace,
    )?))
}

fn tool_document_ingest(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("path is required"))?;
    let project = resolve_from_args(&settings, args)?;
    let proposal = memhive_document::ingest_with_options(
        &settings.knowledge_root,
        project.id.as_str(),
        &project_dir(&settings, &project)?,
        Some(&project.workspace),
        std::path::Path::new(path),
        settings.challenge_mode,
        args.get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    )?;
    Ok(ok_text(serde_json::to_string_pretty(&proposal)?))
}

fn tool_document_analyse(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("path is required"))?;
    let project = resolve_from_args(&settings, args)?;
    let proposal = memhive_document::ingest_with_options(
        &settings.knowledge_root,
        project.id.as_str(),
        &project_dir(&settings, &project)?,
        Some(&project.workspace),
        std::path::Path::new(path),
        settings.challenge_mode,
        true,
    )?;
    Ok(ok_text(serde_json::to_string_pretty(&proposal)?))
}

fn tool_lessons(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let query = args.get("query").and_then(Value::as_str).unwrap_or("");
    Ok(ok_text(memhive_planning::lessons(
        &project_dir(&settings, &project)?,
        query,
    )?))
}

fn tool_decision_transition(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("id is required"))?;
    let status = args
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("status is required"))?;
    let to = memhive_core::DecisionStatus::parse(status)
        .ok_or_else(|| MemHiveError::msg(format!("unknown decision status: {status}")))?;
    let dir = project_dir(&settings, &project)?;
    let path = memhive_decisions::find_decision(&dir, id)?;
    memhive_decisions::apply_transition(&path, to)?;
    Ok(ok_text(format!("{id} -> {}", to.as_str())))
}

fn tool_task_transition(args: &Value) -> Result<Value> {
    let settings = Settings::load()?;
    let project = resolve_from_args(&settings, args)?;
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("id is required"))?;
    let status = args
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| MemHiveError::msg("status is required"))?;
    let to = memhive_core::TaskStatus::parse(status)
        .ok_or_else(|| MemHiveError::msg(format!("unknown task status: {status}")))?;
    let dir = project_dir(&settings, &project)?;
    let path = memhive_planning::find_task(&dir, id)?;
    memhive_planning::apply_task_transition(&path, to, &project.workspace)?;
    Ok(ok_text(format!("{id} -> {}", to.as_str())))
}

fn resolve_from_args(settings: &Settings, args: &Value) -> Result<memhive_config::ProjectRecord> {
    let registry = ProjectRegistry::load(&default_registry_path(&settings.knowledge_root))?;
    let workspace = args
        .get("workspace")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .map(|path| {
            if path.exists() {
                strip_verbatim(std::fs::canonicalize(&path).unwrap_or(path))
            } else {
                path
            }
        });
    let query = ResolveQuery {
        project_id: args
            .get("project_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        workspace,
        git_identity: None,
        alias: None,
    };
    Ok(registry.resolve(&query)?.clone())
}

fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>> {
    let mut content_length = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some(value) = trimmed.strip_prefix("Content-Length:") {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let len = content_length.ok_or_else(|| MemHiveError::msg("missing Content-Length"))?;
    if len > MAX_FRAME_BYTES {
        let mut skipped = 0;
        let mut buf = [0_u8; 8192];
        while skipped < len {
            let want = (len - skipped).min(buf.len());
            let read = std::io::Read::read(reader, &mut buf[..want])?;
            if read == 0 {
                break;
            }
            skipped += read;
        }
        return Err(MemHiveError::msg("MCP frame exceeds size limit"));
    }
    let mut buf = vec![0_u8; len];
    std::io::Read::read_exact(reader, &mut buf)?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

fn write_message(writer: &mut impl Write, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}

fn strip_verbatim(path: std::path::PathBuf) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        std::path::PathBuf::from(stripped)
    } else {
        path
    }
}

pub fn server_name() -> &'static str {
    MCP_SERVER_NAME
}

pub fn product_name() -> &'static str {
    PRODUCT_NAME
}
