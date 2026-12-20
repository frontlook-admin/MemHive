use clap::{Parser, Subcommand};
use memhive_config::{default_registry_path, ProjectRegistry, ResolveQuery, Settings};
use memhive_core::{MemHiveError, Result, CLI_NAME, PRODUCT_NAME};
use memhive_executor::{find_fastsh, preferred_executor, CommandRequest};
use memhive_git::{knowledge_commit_candidates, GitRepo, GitWorkflow};
use memhive_storage::{authorised_join, initialise_project, initialise_root};
use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod install;
mod mcp_config;

#[derive(Parser)]
#[command(name = CLI_NAME, version, about = "MemHive knowledge engine")]
struct Cli {
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[arg(long, global = true)]
    project: Option<String>,
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    #[command(name = "__pdf-worker", hide = true)]
    PdfWorker {
        input: PathBuf,
    },
    Setup {
        #[arg(long)]
        root: Option<PathBuf>,
        #[arg(long)]
        non_interactive: bool,
    },
    Install {
        #[arg(long, value_enum)]
        only: Vec<mcp_config::Client>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        mcp: bool,
        #[arg(long)]
        skill: bool,
        #[arg(long)]
        hooks: bool,
    },
    Register {
        workspace: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    Projects,
    Current,
    Search {
        query: String,
    },
    Capture {
        text: String,
    },
    Audit,
    Compact {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        review: bool,
    },
    Validate {
        #[arg(long)]
        all: bool,
    },
    Index {
        #[command(subcommand)]
        command: IndexCommand,
    },
    Git {
        #[command(subcommand)]
        command: GitCommand,
    },
    Doctor,
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    Hooks {
        #[command(subcommand)]
        command: HooksCommand,
    },
    Uninstall,
    Resume,
    Why {
        query: String,
    },
    Challenge {
        proposal: String,
        #[arg(long)]
        authorised_revision: bool,
    },
    Progress,
    Handover,
    Document {
        #[command(subcommand)]
        command: DocumentCommand,
    },
    Decision {
        #[command(subcommand)]
        command: DecisionCommand,
    },
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    Lessons {
        query: Option<String>,
    },
    Preferences,
}

#[derive(Subcommand)]
enum DecisionCommand {
    Transition {
        id: String,
        status: String,
    },
    Successor {
        previous: String,
        successor: String,
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Subcommand)]
enum TaskCommand {
    Transition { id: String, status: String },
}

#[derive(Subcommand)]
enum DocumentCommand {
    Ingest {
        path: PathBuf,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        recursive: bool,
    },
    Inspect {
        path: PathBuf,
    },
    Analyse {
        path: PathBuf,
    },
    Compare {
        left: PathBuf,
        right: Option<PathBuf>,
    },
    Status {
        id: Option<String>,
    },
}

#[derive(Subcommand)]
enum IndexCommand {
    Rebuild,
}

#[derive(Subcommand)]
enum GitCommand {
    Status,
    Commit {
        #[arg(long)]
        message: Option<String>,
    },
}

#[derive(Subcommand)]
enum McpCommand {
    Serve {
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
    Config {
        #[arg(value_enum)]
        client: mcp_config::Client,
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HooksCommand {
    Handle {
        #[arg(long)]
        event: String,
        #[arg(long)]
        text: Option<String>,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::PdfWorker { input } => memhive_document::pdf_worker(&input),
        Commands::Setup {
            root,
            non_interactive,
        } => setup(root.or(cli.root), non_interactive),
        Commands::Install {
            only,
            dry_run,
            mcp,
            skill,
            hooks,
        } => install::run(&install::request_from_flags(
            mcp, skill, hooks, dry_run, only,
        )?),
        Commands::Register { workspace, name } => register(cli.root, workspace, name, cli.json),
        Commands::Projects => projects(cli.root, cli.json),
        Commands::Current => current(cli.root, cli.project, cli.json),
        Commands::Search { query } => search(cli.root, cli.project, &query, cli.json),
        Commands::Capture { text } => capture(&text, cli.json),
        Commands::Audit => audit(cli.root, cli.json),
        Commands::Compact {
            dry_run,
            apply,
            review,
        } => compact(cli.root, dry_run, apply, review, cli.json),
        Commands::Validate { all } => validate(cli.root, cli.project, all, cli.json),
        Commands::Index {
            command: IndexCommand::Rebuild,
        } => index_rebuild(cli.root, cli.json),
        Commands::Git {
            command: GitCommand::Status,
        } => git_status(cli.root, cli.json),
        Commands::Git {
            command: GitCommand::Commit { message },
        } => git_commit(cli.root, cli.project, message, cli.json),
        Commands::Doctor => doctor(cli.root, cli.json),
        Commands::Mcp { command } => match command {
            McpCommand::Serve {
                workspace: Some(workspace),
            } => memhive_mcp::serve_stdio_for_workspace(&workspace),
            McpCommand::Serve { workspace: None } => memhive_mcp::serve_stdio(),
            McpCommand::Config { client, workspace } => {
                mcp_config::print(client, workspace.as_deref())
            }
        },
        Commands::Hooks {
            command: HooksCommand::Handle { event, text },
        } => hooks_handle(&event, text, cli.json),
        Commands::Uninstall => uninstall(),
        Commands::Resume => resume(cli.root, cli.project, cli.json),
        Commands::Why { query } => why(cli.root, cli.project, &query, cli.json),
        Commands::Challenge {
            proposal,
            authorised_revision,
        } => challenge(
            cli.root,
            cli.project,
            &proposal,
            authorised_revision,
            cli.json,
        ),
        Commands::Progress => progress(cli.root, cli.project, cli.json),
        Commands::Handover => handover(cli.root, cli.project, cli.json),
        Commands::Document { command } => document(cli.root, cli.project, command, cli.json),
        Commands::Decision { command } => decision(cli.root, cli.project, command, cli.json),
        Commands::Task { command } => task(cli.root, cli.project, command, cli.json),
        Commands::Lessons { query } => lessons(cli.root, cli.project, query, cli.json),
        Commands::Preferences => preferences(cli.root, cli.json),
    }
}

fn setup(root: Option<PathBuf>, non_interactive: bool) -> Result<()> {
    let existing = Settings::load().ok();
    let settings = if non_interactive {
        match (root, existing.clone()) {
            (Some(root), Some(mut current)) => {
                current.knowledge_root = root;
                current
            }
            (Some(root), None) => Settings::new(root),
            (None, Some(current)) => current,
            (None, None) => {
                return Err(MemHiveError::msg(
                    "non-interactive setup requires --root on first run",
                ))
            }
        }
    } else {
        interactive_settings(root, existing.clone())?
    };
    initialise_root(&settings.knowledge_root)?;
    if settings.git_versioning {
        GitRepo::native().init_if_needed(&settings.knowledge_root)?;
    }
    if settings.index_sync {
        memhive_search::rebuild(&settings.knowledge_root)?;
    }
    settings.save()?;
    install::run_from_settings(&settings, false)?;
    println!(
        "{PRODUCT_NAME} configured at {}",
        settings.knowledge_root.display()
    );
    Ok(())
}

fn interactive_settings(root: Option<PathBuf>, existing: Option<Settings>) -> Result<Settings> {
    let default_root = root
        .or_else(|| {
            existing
                .as_ref()
                .map(|settings| settings.knowledge_root.clone())
        })
        .unwrap_or_else(|| PathBuf::from("Knowledge"));
    let knowledge_root = PathBuf::from(prompt(
        "Knowledge root directory",
        Some(&default_root.display().to_string()),
    )?);
    let mut settings = existing.unwrap_or_else(|| Settings::new(knowledge_root.clone()));
    settings.knowledge_root = knowledge_root;
    settings.git_versioning = prompt_bool("Enable Git versioning?", settings.git_versioning)?;
    settings.automatic_capture = prompt_bool(
        "Enable automatic knowledge capture?",
        settings.automatic_capture,
    )?;
    settings.index_sync = prompt_bool(
        "Enable automatic index synchronisation?",
        settings.index_sync,
    )?;
    settings.compaction = prompt_bool("Enable knowledge compaction?", settings.compaction)?;
    settings.semantic_search =
        prompt_bool("Enable local semantic search?", settings.semantic_search)?;
    settings.fastsh = prompt_bool(
        "Configure fastsh?",
        settings.fastsh && find_fastsh().is_some(),
    )?;
    settings.mcp = prompt_bool("Configure supported MCP clients?", settings.mcp)?;
    settings.skill = prompt_bool("Install the miv skill?", settings.skill)?;
    settings.hooks = prompt_bool("Install supported lifecycle hooks?", settings.hooks)?;
    Ok(settings)
}

fn register(
    root: Option<PathBuf>,
    workspace: PathBuf,
    name: Option<String>,
    json: bool,
) -> Result<()> {
    let settings = load_settings(root)?;
    let workspace = dunce_canonicalize(&workspace)?;
    if !workspace.exists() {
        return Err(MemHiveError::msg(format!(
            "workspace does not exist: {}",
            workspace.display()
        )));
    }
    let display = name.unwrap_or_else(|| {
        workspace
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_string())
    });
    let git = GitRepo::native();
    let identity = git.identity(&workspace)?;
    let registry_path = default_registry_path(&settings.knowledge_root);
    let mut registry = ProjectRegistry::load(&registry_path)?;
    let record = registry.register(display.clone(), workspace, identity)?;
    registry.save(&registry_path)?;
    initialise_project(&settings.knowledge_root, &record.knowledge_path, &display)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&record)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        println!("{} {}", record.id, record.name);
    }
    Ok(())
}

fn projects(root: Option<PathBuf>, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    let registry = ProjectRegistry::load(&default_registry_path(&settings.knowledge_root))?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&registry)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else if registry.projects.is_empty() {
        println!("no registered projects");
    } else {
        for project in registry.projects {
            println!(
                "{}  {}  {}",
                project.id,
                project.name,
                project.workspace.display()
            );
        }
    }
    Ok(())
}

fn current(root: Option<PathBuf>, project: Option<String>, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let path = authorised_join(
        &settings.knowledge_root,
        &record.knowledge_path.join("CURRENT.md"),
    )?;
    let text = std::fs::read_to_string(&path)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "project_id": record.id.as_str(), "path": path, "text": text })
        );
    } else {
        print!("{text}");
    }
    Ok(())
}

fn search(root: Option<PathBuf>, project: Option<String>, query: &str, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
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
        let text = memhive_planning::retrieve_intent(
            &settings.knowledge_root,
            record.id.as_str(),
            &authorised_join(&settings.knowledge_root, &record.knowledge_path)?,
            &record.workspace,
            query,
        )?;
        if json {
            println!("{}", serde_json::json!({ "intent": text }));
        } else {
            println!("{text}");
        }
        return Ok(());
    }
    let hits = memhive_search::search(&settings.knowledge_root, record.id.as_str(), query, 5)?;
    if hits.is_empty() {
        if let Some(current) =
            memhive_search::current_markdown(&settings.knowledge_root, record.id.as_str())?
        {
            eprintln!("insufficient evidence: no matching records");
            eprintln!("CURRENT.md:");
            eprint!("{current}");
        }
        return Err(MemHiveError::msg(
            "insufficient evidence: no matching records",
        ));
    }
    if json {
        let payload: Vec<_> = hits
            .iter()
            .map(|hit| {
                serde_json::json!({
                    "project_id": hit.project_id,
                    "path": hit.path,
                    "title": hit.title,
                    "status": hit.status,
                    "governing": hit.governing,
                    "label": hit.label,
                    "excerpt": hit.excerpt
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        for hit in hits {
            println!("{}  {}  {}  {}", hit.label, hit.path, hit.status, hit.title);
            println!("{}", hit.excerpt);
        }
    }
    Ok(())
}

fn capture(text: &str, json: bool) -> Result<()> {
    let candidate = memhive_capture::classify(text);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "kind": format!("{:?}", candidate.kind),
                "status": format!("{:?}", candidate.status),
                "text": candidate.text
            })
        );
    } else {
        println!("{:?} {:?}", candidate.kind, candidate.status);
        println!("{}", candidate.text);
        println!("proposal only; not accepted");
    }
    Ok(())
}

fn audit(root: Option<PathBuf>, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    let report = memhive_compactor::audit(&settings.knowledge_root)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "files": report.files,
                "bytes": report.bytes,
                "estimated_tokens": report.estimated_tokens,
                "duplicate_paragraphs": report.duplicate_paragraphs,
                "large_files": report.large_files
            })
        );
    } else {
        println!("files: {}", report.files);
        println!("bytes: {}", report.bytes);
        println!("estimated tokens: {}", report.estimated_tokens);
        println!("duplicate paragraphs: {}", report.duplicate_paragraphs);
    }
    Ok(())
}

fn compact(
    root: Option<PathBuf>,
    dry_run: bool,
    apply: bool,
    review: bool,
    json: bool,
) -> Result<()> {
    if apply && dry_run {
        return Err(MemHiveError::msg(
            "compact cannot use --dry-run and --apply together",
        ));
    }
    if apply && !review {
        return Err(MemHiveError::Unsupported("compact apply requires --review"));
    }
    if !dry_run && !apply {
        return Err(MemHiveError::Unsupported(
            "compact apply requires review; rerun with --dry-run",
        ));
    }
    let settings = load_settings(root)?;
    let plans = if apply {
        memhive_compactor::apply_reviewed(&settings.knowledge_root)?
    } else {
        memhive_compactor::plan_compact(&settings.knowledge_root)?
    };
    if json {
        let payload: Vec<_> = plans
            .iter()
            .map(|plan| {
                serde_json::json!({
                    "path": plan.path,
                    "original_tokens": plan.original_tokens,
                    "proposed_tokens": plan.proposed_tokens
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else if plans.is_empty() {
        println!("no deterministic compaction proposals");
    } else {
        for plan in plans {
            println!(
                "{}  {} -> {}",
                plan.path.display(),
                plan.original_tokens,
                plan.proposed_tokens
            );
        }
    }
    Ok(())
}

fn validate(root: Option<PathBuf>, project: Option<String>, all: bool, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    let issues = if all {
        memhive_validator::validate_root(&settings.knowledge_root)?
    } else {
        let (_, record) = resolve_project(Some(settings.knowledge_root.clone()), project)?;
        memhive_validator::validate_project(
            &settings.knowledge_root,
            &authorised_join(&settings.knowledge_root, &record.knowledge_path)?,
        )?
    };
    if json {
        let payload: Vec<_> = issues
            .iter()
            .map(|issue| serde_json::json!({ "path": issue.path, "message": issue.message }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else if issues.is_empty() {
        println!("validation passed");
    } else {
        for issue in &issues {
            println!("{}: {}", issue.path.display(), issue.message);
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(MemHiveError::Validation(format!(
            "{} issue(s)",
            issues.len()
        )))
    }
}

fn index_rebuild(root: Option<PathBuf>, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    let manifest = memhive_search::rebuild(&settings.knowledge_root)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&manifest)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        println!("indexed {} file(s)", manifest.files.len());
    }
    Ok(())
}

fn git_status(root: Option<PathBuf>, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    let status = GitRepo::native().status(&settings.knowledge_root)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "porcelain": status.porcelain,
                "staged": status.staged,
                "unstaged": status.unstaged
            })
        );
    } else if status.porcelain.trim().is_empty() {
        println!("clean");
    } else {
        print!("{}", status.porcelain);
    }
    Ok(())
}

fn git_commit(
    root: Option<PathBuf>,
    project: Option<String>,
    message: Option<String>,
    json: bool,
) -> Result<()> {
    let settings = load_settings(root)?;
    let repo = GitRepo::native();
    let status = repo.status(&settings.knowledge_root)?;
    let mut paths = knowledge_commit_candidates(&settings.knowledge_root, &status.porcelain);
    if let Some(project_id) = project.as_deref() {
        let (_, record) = resolve_project(
            Some(settings.knowledge_root.clone()),
            Some(project_id.to_string()),
        )?;
        let prefix = record.knowledge_path.to_string_lossy().replace('\\', "/");
        paths.retain(|path| {
            let relative = path
                .strip_prefix(&settings.knowledge_root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            relative == prefix
                || relative.starts_with(&(prefix.clone() + "/"))
                || relative.starts_with("shared/")
                || relative == ".gitignore"
        });
    }
    if paths.is_empty() {
        return Err(MemHiveError::Git("nothing to commit".to_string()));
    }
    let scope = project.unwrap_or_else(|| "root".to_string());
    let message = message.unwrap_or_else(|| format!("knowledge({scope}): update records"));
    let commit = repo.commit_paths(&settings.knowledge_root, &paths, &message)?;
    if json {
        println!("{}", serde_json::json!({ "commit": commit }));
    } else {
        println!("{commit}");
    }
    Ok(())
}

fn doctor(root: Option<PathBuf>, json: bool) -> Result<()> {
    let mut checks: Vec<(String, bool, String)> = Vec::new();
    match load_settings(root.clone()) {
        Ok(settings) => {
            checks.push((
                "config".to_string(),
                true,
                settings.knowledge_root.display().to_string(),
            ));
            checks.push((
                "knowledge_root".to_string(),
                settings.knowledge_root.exists(),
                settings.knowledge_root.display().to_string(),
            ));
            let index_ok = memhive_search::index_path(&settings.knowledge_root).exists()
                && !memhive_search::is_stale(&settings.knowledge_root).unwrap_or(true);
            checks.push((
                "index".to_string(),
                index_ok,
                if index_ok {
                    "disposable SQLite index".to_string()
                } else {
                    "index missing or stale".to_string()
                },
            ));
            let git =
                CommandRequest::git(settings.knowledge_root.clone(), vec!["--version".into()]);
            let git_ok = preferred_executor(settings.fastsh)
                .execute(&git)
                .map(|result| result.exit_code == 0)
                .unwrap_or(false);
            checks.push(("git".to_string(), git_ok, "git executable".to_string()));
            checks.push((
                "fastsh".to_string(),
                find_fastsh().is_some(),
                find_fastsh()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "native fallback".to_string()),
            ));
        }
        Err(err) => checks.push(("config".to_string(), false, err.to_string())),
    }
    let settings = load_settings(root).ok();
    checks.extend(install::doctor_checks(settings.as_ref()));
    let failed = checks.iter().any(|(_, ok, _)| !ok);
    if json {
        let payload: Vec<_> = checks
            .iter()
            .map(|(name, ok, detail)| serde_json::json!({ "name": name, "ok": ok, "detail": detail }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&payload)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        for (name, ok, detail) in &checks {
            println!("{}  {}  {}", if *ok { "ok" } else { "fail" }, name, detail);
        }
    }
    if failed {
        Err(MemHiveError::msg("doctor found problems"))
    } else {
        Ok(())
    }
}

fn hooks_handle(event: &str, text: Option<String>, json: bool) -> Result<()> {
    let event = match event {
        "SessionStart" => memhive_hooks::LifecycleEvent::SessionStart,
        "TaskStart" => memhive_hooks::LifecycleEvent::TaskStart,
        "TaskCompleted" => memhive_hooks::LifecycleEvent::TaskCompleted,
        "SessionEnd" => memhive_hooks::LifecycleEvent::SessionEnd,
        "FilesChanged" => memhive_hooks::LifecycleEvent::FilesChanged,
        "KnowledgeUpdated" => memhive_hooks::LifecycleEvent::KnowledgeUpdated,
        other => return Err(MemHiveError::msg(format!("unknown hook event: {other}"))),
    };
    let response = memhive_hooks::handle(memhive_hooks::HookRequest { event, text })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&response)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        println!("{}", response.action);
        if let Some(candidate) = response.candidate {
            println!("{candidate}");
        }
    }
    Ok(())
}

fn project_dir(settings: &Settings, record: &memhive_config::ProjectRecord) -> Result<PathBuf> {
    authorised_join(&settings.knowledge_root, &record.knowledge_path)
}

fn resume(root: Option<PathBuf>, project: Option<String>, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let text = memhive_planning::resume(
        &settings.knowledge_root,
        record.id.as_str(),
        &project_dir(&settings, &record)?,
        &record.workspace,
    )?;
    print_text(&text, json, "resume")
}

fn why(root: Option<PathBuf>, project: Option<String>, query: &str, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let text = memhive_decisions::why(&project_dir(&settings, &record)?, query)?;
    print_text(&text, json, "why")
}

fn challenge(
    root: Option<PathBuf>,
    project: Option<String>,
    proposal: &str,
    authorised_revision: bool,
    json: bool,
) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let result = memhive_decisions::challenge(
        &project_dir(&settings, &record)?,
        proposal,
        settings.challenge_mode,
        authorised_revision,
    )?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "class": format!("{:?}", result.class),
                "mode": format!("{:?}", result.mode),
                "records": result.records,
                "summary": result.summary,
                "questions": result.questions
            })
        );
    } else {
        println!("{:?} {:?}", result.mode, result.class);
        println!("{}", result.summary);
        for path in result.records {
            println!("{}", path.display());
        }
        for question in result.questions {
            println!("question: {question}");
        }
    }
    Ok(())
}

fn progress(root: Option<PathBuf>, project: Option<String>, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let report = memhive_planning::progress(&project_dir(&settings, &record)?, &record.workspace)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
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
            })
        );
    } else {
        if let Some(milestone) = report.milestone {
            println!("milestone: {milestone}");
        }
        println!("completed: {}", report.completed.join(", "));
        println!("verified: {}", report.verified.join(", "));
        println!("in progress: {}", report.in_progress.join(", "));
        println!("remaining: {}", report.remaining.join(", "));
        println!("blocked: {}", report.blocked.join(", "));
        println!(
            "needs verification: {}",
            report.needs_verification.join(", ")
        );
        for issue in report.verification_issues {
            println!("verification: {issue}");
        }
        for review in report.pending_decision_reviews {
            println!("decision review: {review}");
        }
        if let Some(next) = report.next_action {
            println!("next action: {next}");
        }
        if let Some(percent) = report.weighted_percent {
            println!("weighted progress: {percent}%");
        }
        if let Some(limitation) = report.limitation {
            println!("limitation: {limitation}");
        }
    }
    Ok(())
}

fn handover(root: Option<PathBuf>, project: Option<String>, json: bool) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let text = memhive_planning::handover(&project_dir(&settings, &record)?, &record.workspace)?;
    print_text(&text, json, "handover")
}

fn document(
    root: Option<PathBuf>,
    project: Option<String>,
    command: DocumentCommand,
    json: bool,
) -> Result<()> {
    match command {
        DocumentCommand::Inspect { path } => {
            let (settings, record) = resolve_project(root, project)?;
            let extracted = memhive_document::inspect_for_project(
                &settings.knowledge_root,
                &project_dir(&settings, &record)?,
                Some(&record.workspace),
                &path,
            )?;
            print_json_or_debug(&extracted, json)
        }
        DocumentCommand::Analyse { path } => {
            let (settings, record) = resolve_project(root, project)?;
            let extracted = memhive_document::inspect_for_project(
                &settings.knowledge_root,
                &project_dir(&settings, &record)?,
                Some(&record.workspace),
                &path,
            )?;
            print_text(
                &memhive_document::analyse_extracted(&extracted)?,
                json,
                "analyse",
            )
        }
        DocumentCommand::Compare { left, right } => {
            let (settings, record) = resolve_project(root, project)?;
            let dir = project_dir(&settings, &record)?;
            if let Some(right) = right {
                let result = memhive_document::compare_for_project(
                    &settings.knowledge_root,
                    &dir,
                    Some(&record.workspace),
                    &left,
                    &right,
                )?;
                print_text(&result, json, "compare")
            } else {
                let proposal = memhive_document::ingest_with_options(
                    &settings.knowledge_root,
                    record.id.as_str(),
                    &dir,
                    Some(&record.workspace),
                    &left,
                    settings.challenge_mode,
                    true,
                )?;
                print_json_or_debug(&proposal, json)
            }
        }
        DocumentCommand::Status { id } => {
            let (settings, record) = resolve_project(root, project)?;
            let status = if let Some(id) = id {
                memhive_document::source_status(
                    &settings.knowledge_root,
                    record.id.as_str(),
                    &project_dir(&settings, &record)?,
                    Some(&record.workspace),
                    &id,
                )?
            } else {
                memhive_document::status(&settings.knowledge_root, record.id.as_str())?
            };
            print_text(&status, json, "status")
        }
        DocumentCommand::Ingest {
            path,
            dry_run,
            recursive,
        } => {
            let (settings, record) = resolve_project(root, project)?;
            let dir = project_dir(&settings, &record)?;
            let ingest = |path: &Path| {
                memhive_document::ingest_with_options(
                    &settings.knowledge_root,
                    record.id.as_str(),
                    &dir,
                    Some(&record.workspace),
                    path,
                    settings.challenge_mode,
                    dry_run,
                )
            };
            if recursive {
                let paths = memhive_document::document_paths(
                    &settings.knowledge_root,
                    &dir,
                    Some(&record.workspace),
                    &path,
                )?;
                let proposals = paths
                    .iter()
                    .map(|path| ingest(path))
                    .collect::<Result<Vec<_>>>()?;
                print_json_or_debug(&proposals, json)
            } else {
                print_json_or_debug(&ingest(&path)?, json)
            }
        }
    }
}

fn decision(
    root: Option<PathBuf>,
    project: Option<String>,
    command: DecisionCommand,
    json: bool,
) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let dir = project_dir(&settings, &record)?;
    match command {
        DecisionCommand::Transition { id, status } => {
            let path = memhive_decisions::find_decision(&dir, &id)?;
            let to = memhive_core::DecisionStatus::parse(&status)
                .ok_or_else(|| MemHiveError::msg(format!("unknown decision status: {status}")))?;
            memhive_decisions::apply_transition(&path, to)?;
            print_text(&format!("{id} -> {}", to.as_str()), json, "decision")
        }
        DecisionCommand::Successor {
            previous,
            successor,
            file,
        } => {
            let previous_path = memhive_decisions::find_decision(&dir, &previous)?;
            let authorised = memhive_document::inspect_for_project(
                &settings.knowledge_root,
                &dir,
                Some(&record.workspace),
                &file,
            )?;
            let body = std::fs::read_to_string(&authorised.source_path)?;
            let path =
                memhive_decisions::create_successor(&dir, &previous_path, &successor, &body)?;
            print_text(&path.display().to_string(), json, "successor")
        }
    }
}

fn task(
    root: Option<PathBuf>,
    project: Option<String>,
    command: TaskCommand,
    json: bool,
) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let dir = project_dir(&settings, &record)?;
    match command {
        TaskCommand::Transition { id, status } => {
            let path = memhive_planning::find_task(&dir, &id)?;
            let to = memhive_core::TaskStatus::parse(&status)
                .ok_or_else(|| MemHiveError::msg(format!("unknown task status: {status}")))?;
            memhive_planning::apply_task_transition(&path, to, &record.workspace)?;
            print_text(&format!("{id} -> {}", to.as_str()), json, "task")
        }
    }
}

fn lessons(
    root: Option<PathBuf>,
    project: Option<String>,
    query: Option<String>,
    json: bool,
) -> Result<()> {
    let (settings, record) = resolve_project(root, project)?;
    let text = memhive_planning::lessons(
        &project_dir(&settings, &record)?,
        query.as_deref().unwrap_or(""),
    )?;
    print_text(&text, json, "lessons")
}

fn preferences(root: Option<PathBuf>, json: bool) -> Result<()> {
    let settings = load_settings(root)?;
    print_text(
        &memhive_planning::preferences(&settings.knowledge_root)?,
        json,
        "preferences",
    )
}

fn print_text(text: &str, json: bool, key: &str) -> Result<()> {
    if json {
        println!("{}", serde_json::json!({ key: text }));
    } else {
        println!("{text}");
    }
    Ok(())
}

fn print_json_or_debug<T: serde::Serialize + std::fmt::Debug>(value: &T, json: bool) -> Result<()> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(value)
                .map_err(|err| MemHiveError::msg(err.to_string()))?
        );
    } else {
        println!("{value:?}");
    }
    Ok(())
}

fn uninstall() -> Result<()> {
    install::uninstall_integrations()?;
    let config = memhive_config::config_file()?;
    if config.exists() {
        std::fs::remove_file(&config)?;
    }
    println!("removed machine configuration; knowledge root was not deleted");
    Ok(())
}

fn load_settings(root: Option<PathBuf>) -> Result<Settings> {
    let mut settings = Settings::load()?;
    if let Some(root) = root {
        settings.knowledge_root = root;
    }
    Ok(settings)
}

fn resolve_project(
    root: Option<PathBuf>,
    project: Option<String>,
) -> Result<(Settings, memhive_config::ProjectRecord)> {
    let settings = load_settings(root)?;
    let registry = ProjectRegistry::load(&default_registry_path(&settings.knowledge_root))?;
    let cwd = env::current_dir()?;
    let identity = GitRepo::native().identity(&cwd).ok().flatten();
    let record = registry
        .resolve(&ResolveQuery {
            project_id: project,
            workspace: Some(cwd),
            git_identity: identity,
            alias: None,
        })?
        .clone();
    Ok((settings, record))
}

fn prompt(label: &str, default: Option<&str>) -> Result<String> {
    match default {
        Some(value) => print!("{label} [{value}]: "),
        None => print!("{label}: "),
    }
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let value = line.trim();
    if value.is_empty() {
        default
            .map(str::to_string)
            .ok_or_else(|| MemHiveError::msg(format!("{label} is required")))
    } else {
        Ok(value.to_string())
    }
}

fn prompt_bool(label: &str, default: bool) -> Result<bool> {
    let hint = if default { "Y/n" } else { "y/N" };
    let value = prompt(
        &format!("{label} ({hint})"),
        Some(if default { "y" } else { "n" }),
    )?;
    Ok(matches!(
        value.to_ascii_lowercase().as_str(),
        "y" | "yes" | "true" | "1"
    ))
}

fn dunce_canonicalize(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        return Ok(path.to_path_buf());
    }
    let canonical = std::fs::canonicalize(path)?;
    let text = canonical.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        Ok(PathBuf::from(stripped))
    } else {
        Ok(canonical)
    }
}
