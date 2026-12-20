//! Local MCP tools for MemHive project knowledge.

mod stdio;

use memhive_config::{default_registry_path, ProjectRegistry, ResolveQuery, Settings};
use memhive_core::{MemHiveError, Result, MCP_SERVER_NAME, PRODUCT_NAME};
use memhive_search::search;
use memhive_storage::authorised_join;
use serde_json::{json, Value};
use std::path::Path;

pub fn serve_stdio() -> Result<()> {
    stdio::serve(None)
}

pub fn serve_stdio_for_workspace(workspace: &Path) -> Result<()> {
    let workspace = std::fs::canonicalize(workspace)?;
    if !workspace.is_dir() {
        return Err(MemHiveError::msg("MCP workspace must be a directory"));
    }
    stdio::serve(Some(&strip_verbatim(workspace)))
}

fn tool_schemas(portable_names: bool) -> Vec<Value> {
    let mut tools = vec![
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
    ];
    if portable_names {
        for tool in &mut tools {
            if let Some(name) = tool["name"].as_str() {
                tool["name"] = json!(name.replace('.', "_"));
            }
        }
    }
    tools
}

fn tool(name: &str, description: &str, mut schema: Value) -> Value {
    schema["properties"]["workspace"] = json!({
        "type": "string",
        "description": "Absolute path to the registered project workspace"
    });
    let writes_knowledge = matches!(
        name,
        "knowledge.decision_transition" | "knowledge.task_transition"
    );
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": !writes_knowledge && name != "knowledge.document_ingest",
            "destructiveHint": writes_knowledge,
            "openWorldHint": false
        }
    })
}

fn call_tool(params: &Value, workspace: Option<&Path>) -> Result<Value> {
    let name = params["name"].as_str().unwrap_or_default();
    let mut args = params.get("arguments").cloned().unwrap_or(json!({}));
    if let Some(workspace) = workspace.filter(|_| args.get("workspace").is_none()) {
        args["workspace"] = json!(workspace);
    }
    let operation = name
        .strip_prefix("knowledge_")
        .or_else(|| name.strip_prefix("knowledge."));
    match operation {
        Some("search") => tool_search(&args),
        Some("get_current") => tool_current(&args),
        Some("validate") => tool_validate(&args),
        Some("resolve_project") => tool_resolve(&args),
        Some("resume") => tool_resume(&args),
        Some("why") => tool_why(&args),
        Some("challenge") => tool_challenge(&args),
        Some("progress") => tool_progress(&args),
        Some("handover") => tool_handover(&args),
        Some("document_ingest") => tool_document_ingest(&args),
        Some("document_analyse") => tool_document_analyse(&args),
        Some("lessons") => tool_lessons(&args),
        Some("decision_transition") => tool_decision_transition(&args),
        Some("task_transition") => tool_task_transition(&args),
        _ => Ok(err_text(format!("unknown tool: {name}"))),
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
        &project.workspace.join(path),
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
        &project.workspace.join(path),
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
    let project_id = args
        .get("project_id")
        .map(|value| {
            value
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| MemHiveError::msg("project_id must be a nonempty string"))
        })
        .transpose()?;
    let workspace = if let Some(value) = args.get("workspace") {
        let path = value
            .as_str()
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| MemHiveError::msg("workspace must be an absolute path"))?;
        Some(strip_verbatim(std::fs::canonicalize(path)?))
    } else {
        std::env::current_dir()
            .ok()
            .map(|path| strip_verbatim(std::fs::canonicalize(&path).unwrap_or(path)))
    };
    let query = ResolveQuery {
        project_id: project_id.map(str::to_string),
        workspace,
        git_identity: None,
        alias: None,
    };
    Ok(registry.resolve(&query)?.clone())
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
