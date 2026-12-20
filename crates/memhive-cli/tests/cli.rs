use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn memhive() -> Command {
    Command::new(env!("CARGO_BIN_EXE_memhive"))
}

#[test]
fn setup_register_search_and_validate() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("Knowledge Root");
    let workspace = temp.path().join("Example Project");
    fs::create_dir_all(&workspace).unwrap();

    let setup = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", temp.path())
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    assert!(root.join("projects").exists());
    assert!(root.join(".memhive").join("index.db").exists());

    let register = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["register", workspace.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        register.status.success(),
        "{}",
        String::from_utf8_lossy(&register.stderr)
    );

    let projects = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .arg("projects")
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&projects.stdout);
    assert!(listing.contains("Example Project"));

    let project_id = listing.split_whitespace().next().unwrap().to_string();
    let record = root
        .join("projects")
        .join(&project_id)
        .join("decisions")
        .join("auth.md");
    fs::write(
        &record,
        "# Auth\n\nStatus: Accepted\n\nUse isolated sessions.\n",
    )
    .unwrap();

    let rebuild = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["index", "rebuild"])
        .output()
        .unwrap();
    assert!(rebuild.status.success());

    let search = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .args(["search", "isolated"])
        .output()
        .unwrap();
    assert!(
        search.status.success(),
        "{}",
        String::from_utf8_lossy(&search.stderr)
    );
    let hits = String::from_utf8_lossy(&search.stdout);
    assert!(hits.contains("auth.md"));

    let validate = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["validate", "--all"])
        .output()
        .unwrap();
    assert!(
        validate.status.success(),
        "{}",
        String::from_utf8_lossy(&validate.stderr)
    );

    let generated = memhive()
        .args(["mcp", "config", "cursor", "--workspace"])
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let config_json: serde_json::Value = serde_json::from_slice(&generated.stdout).unwrap();
    let server = &config_json["mcpServers"]["miv"];
    let executable = PathBuf::from(server["command"].as_str().unwrap());
    assert!(executable.is_absolute());
    let mut child = Command::new(executable)
        .args(
            server["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap()),
        )
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-11-25"}}}}"#).unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"knowledge_search","arguments":{{"query":"isolated"}}}}}}"#).unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"knowledge.resolve_project"}}}}"#).unwrap();
    drop(input);
    let response = child.wait_with_output().unwrap();
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stderr)
    );
    let replies: Vec<serde_json::Value> = String::from_utf8(response.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
    assert!(replies[1]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("auth.md"));
    assert!(replies[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains(&project_id));
}

#[test]
fn mcp_config_uses_each_agent_clients_server_schema() {
    for (client, container, transport) in [
        ("gemini-cli", "mcpServers", None),
        ("claude-desktop", "mcpServers", None),
        ("claude-cli", "mcpServers", Some("stdio")),
        ("github-copilot", "servers", Some("stdio")),
        ("copilot-cli", "mcpServers", Some("local")),
    ] {
        let output = memhive().args(["mcp", "config", client]).output().unwrap();
        assert!(output.status.success(), "{client}");
        let config: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let server = &config[container]["miv"];
        assert!(PathBuf::from(server["command"].as_str().unwrap()).is_absolute());
        assert_eq!(server["args"], serde_json::json!(["mcp", "serve"]));
        assert_eq!(server["type"].as_str(), transport);
    }
    let output = memhive()
        .args(["mcp", "config", "codex-cli"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let config = String::from_utf8(output.stdout).unwrap();
    assert!(config.starts_with("[mcp_servers.miv]"));
    assert!(config.contains("args = [\"mcp\",\"serve\"]"));
}

#[test]
fn compact_without_dry_run_is_rejected() {
    let output = memhive().args(["compact"]).output().unwrap();
    assert!(!output.status.success());
}

#[test]
fn unknown_project_is_not_inferred_from_name() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", temp.path())
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    let search = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(temp.path())
        .args(["search", "anything"])
        .output()
        .unwrap();
    assert!(!search.status.success());
    let stderr = String::from_utf8_lossy(&search.stderr);
    assert!(stderr.contains("unknown project"));
}

#[test]
fn resume_challenge_and_handover_without_reading_every_record() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", temp.path())
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["register", workspace.to_str().unwrap()])
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(
        &memhive()
            .env("MEMHIVE_CONFIG", &config)
            .arg("projects")
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
    let project_id = listing.split_whitespace().next().unwrap().to_string();
    let project = root.join("projects").join(&project_id);
    fs::write(
        project.join("decisions").join("DEC-0001.md"),
        "---\nid: DEC-0001\ntitle: Database Selection\nstatus: accepted\naccepted_at: 2026-01-01\naccepted_by: user\n---\n\n# Database Selection\n\n## Decision\n\nUse SQLite.\n\n### Postgres cluster\n\nOutcome:\nRejected.\n",
    )
    .unwrap();
    fs::write(
        project.join("planning").join("TASK-0001.md"),
        "---\nid: TASK-0001\nkind: task\ntitle: Keep SQLite\nstatus: Implemented\nimplementation_evidence: [commit abc]\n---\n\n# Keep SQLite\n",
    )
    .unwrap();

    let resume = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .arg("resume")
        .output()
        .unwrap();
    assert!(
        resume.status.success(),
        "{}",
        String::from_utf8_lossy(&resume.stderr)
    );
    let resume_text = String::from_utf8_lossy(&resume.stdout);
    assert!(resume_text.contains("Session handover"));

    let challenge = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .args(["challenge", "Switch to Postgres cluster instead"])
        .output()
        .unwrap();
    assert!(challenge.status.success());
    let challenge_text = String::from_utf8_lossy(&challenge.stdout);
    assert!(
        challenge_text.contains("HardConflict") || challenge_text.contains("PotentialConflict")
    );

    let handover = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .arg("handover")
        .output()
        .unwrap();
    assert!(handover.status.success());
    assert!(String::from_utf8_lossy(&handover.stdout).contains("Needs verification"));
}

#[test]
fn document_ingest_stays_proposed() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", temp.path())
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["register", workspace.to_str().unwrap()])
        .output()
        .unwrap();
    let source = workspace.join("note.md");
    fs::write(&source, "# Spec\n\nKeep tenant isolation.\n").unwrap();
    let ingest = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .args(["document", "ingest", source.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        ingest.status.success(),
        "{}",
        String::from_utf8_lossy(&ingest.stderr)
    );
    let text = String::from_utf8_lossy(&ingest.stdout);
    assert!(text.contains("Proposed"));
    assert!(!text.contains("Accepted"));

    #[cfg(any(windows, target_os = "linux"))]
    {
        let pdf = workspace.join("source.pdf");
        fs::write(&pdf, include_bytes!("fixtures/text.pdf")).unwrap();
        let inspection = memhive()
            .env("MEMHIVE_CONFIG", &config)
            .current_dir(&workspace)
            .args(["--json", "document", "inspect", pdf.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            inspection.status.success(),
            "{}",
            String::from_utf8_lossy(&inspection.stderr)
        );
        let document: serde_json::Value = serde_json::from_slice(&inspection.stdout).unwrap();
        assert_eq!(document["sections"][0]["location"], "page 1");
        assert!(document["sections"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Bounded PDF worker"));
    }
}

#[test]
fn decision_transition_updates_current_and_compact_apply_needs_review() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    let workspace = temp.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", temp.path())
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["register", workspace.to_str().unwrap()])
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(
        &memhive()
            .env("MEMHIVE_CONFIG", &config)
            .arg("projects")
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
    let project_id = listing.split_whitespace().next().unwrap().to_string();
    let project = root.join("projects").join(&project_id);
    fs::write(
        project.join("decisions").join("DEC-0001.md"),
        "---\nid: DEC-0001\ntitle: Database Selection\nstatus: UnderReview\naccepted_at: 2026-01-01\naccepted_by: user\napproval_evidence: [User approved SQLite in review]\n---\n\n# Database Selection\n\nUse SQLite.\n",
    )
    .unwrap();
    let transition = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .args(["decision", "transition", "DEC-0001", "Accepted"])
        .output()
        .unwrap();
    assert!(
        transition.status.success(),
        "{}",
        String::from_utf8_lossy(&transition.stderr)
    );
    let current = fs::read_to_string(project.join("CURRENT.md")).unwrap();
    assert!(current.contains("DEC-0001.md"));

    let apply = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["compact", "--apply"])
        .output()
        .unwrap();
    assert!(!apply.status.success());
}

#[test]
fn install_copies_skill_and_merges_cursor_and_codex() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let home = temp.path().join("agent-home");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(
        home.join(".cursor").join("mcp.json"),
        r#"{
  "mcpServers": {
    "keep-me": { "command": "keep.exe", "args": [] }
  }
}
"#,
    )
    .unwrap();
    fs::write(
        home.join(".codex").join("config.toml"),
        "[mcp_servers.keep_me]\ncommand = \"keep.exe\"\nargs = []\n",
    )
    .unwrap();

    let install = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .args(["install", "--mcp", "--skill"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );

    let agents_skill = home
        .join(".agents")
        .join("skills")
        .join("miv")
        .join("SKILL.md");
    let claude_skill = home
        .join(".claude")
        .join("skills")
        .join("miv")
        .join("SKILL.md");
    assert!(agents_skill.is_file());
    assert!(claude_skill.is_file());
    assert!(home
        .join(".agents")
        .join("skills")
        .join("miv")
        .join(".memhive-skill")
        .is_file());

    let cursor: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.join(".cursor").join("mcp.json")).unwrap())
            .unwrap();
    assert_eq!(cursor["mcpServers"]["keep-me"]["command"], "keep.exe");
    assert!(cursor["mcpServers"]["miv"]["command"]
        .as_str()
        .unwrap()
        .contains("memhive"));

    let codex = fs::read_to_string(home.join(".codex").join("config.toml")).unwrap();
    assert!(codex.contains("[mcp_servers.keep_me]"));
    assert!(codex.contains("[mcp_servers.miv]"));
}

#[test]
fn install_dry_run_writes_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let home = temp.path().join("agent-home");
    fs::create_dir_all(home.join(".cursor")).unwrap();

    let install = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .args(["install", "--mcp", "--skill", "--dry-run"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(!home.join(".agents").join("skills").join("miv").exists());
    assert!(!home.join(".cursor").join("mcp.json").exists());
}

#[test]
fn uninstall_removes_owned_skill_and_miv_entries() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let home = temp.path().join("agent-home");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(
        home.join(".cursor").join("mcp.json"),
        r#"{
  "mcpServers": {
    "keep-me": { "command": "keep.exe", "args": [] }
  }
}
"#,
    )
    .unwrap();

    let install = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .args(["install", "--mcp", "--skill", "--only", "cursor"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );

    let uninstall = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .arg("uninstall")
        .output()
        .unwrap();
    assert!(
        uninstall.status.success(),
        "{}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!home.join(".agents").join("skills").join("miv").exists());
    let cursor: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(home.join(".cursor").join("mcp.json")).unwrap())
            .unwrap();
    assert_eq!(cursor["mcpServers"]["keep-me"]["command"], "keep.exe");
    assert!(cursor["mcpServers"].get("miv").is_none());
}

#[test]
fn setup_with_agent_home_does_not_require_real_profile() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    let home = temp.path().join("agent-home");
    fs::create_dir_all(&home).unwrap();
    let setup = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    assert!(home
        .join(".agents")
        .join("skills")
        .join("miv")
        .join("SKILL.md")
        .is_file());
}

#[test]
fn skill_install_does_not_create_claude_code_mcp() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let home = temp.path().join("agent-home");
    fs::create_dir_all(&home).unwrap();
    let install = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .env("MEMHIVE_AGENT_HOME", &home)
        .args(["install", "--mcp", "--skill"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(home
        .join(".claude")
        .join("skills")
        .join("miv")
        .join("SKILL.md")
        .is_file());
    assert!(!home.join(".claude.json").exists());
}
