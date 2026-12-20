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
