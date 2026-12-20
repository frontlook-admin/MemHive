use crate::mcp_config::{self, Client, ServerSpec};
use memhive_config::{config_dir, Settings};
use memhive_core::{MemHiveError, Result};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use toml_edit::{value, Array, DocumentMut, Item, Table};

const SKILL_MD: &str = include_str!("../../../integrations/skills/miv/SKILL.md");
const SKILL_MARKER: &str = ".memhive-skill";
const SERVER_NAME: &str = "miv";

#[derive(Clone, Debug)]
pub(crate) struct InstallRequest {
    pub mcp: bool,
    pub skill: bool,
    pub hooks: bool,
    pub dry_run: bool,
    pub only: Vec<Client>,
}

#[derive(Clone, Debug)]
struct Paths {
    home: PathBuf,
    roaming: PathBuf,
    local: PathBuf,
}

#[derive(Clone, Debug, Default)]
struct Receipt {
    client: String,
    mcp: Option<PathBuf>,
    hooks: Option<PathBuf>,
}

pub(crate) fn request_from_flags(
    mcp: bool,
    skill: bool,
    hooks: bool,
    dry_run: bool,
    only: Vec<Client>,
) -> Result<InstallRequest> {
    if mcp || skill || hooks {
        return Ok(InstallRequest {
            mcp,
            skill,
            hooks,
            dry_run,
            only,
        });
    }
    let settings = Settings::load().ok();
    Ok(InstallRequest {
        mcp: settings.as_ref().map(|item| item.mcp).unwrap_or(true),
        skill: settings.as_ref().map(|item| item.skill).unwrap_or(true),
        hooks: settings.as_ref().map(|item| item.hooks).unwrap_or(false),
        dry_run,
        only,
    })
}

pub(crate) fn run_from_settings(settings: &Settings, dry_run: bool) -> Result<()> {
    run(&InstallRequest {
        mcp: settings.mcp,
        skill: settings.skill,
        hooks: settings.hooks,
        dry_run,
        only: Vec::new(),
    })
}

pub(crate) fn run(request: &InstallRequest) -> Result<()> {
    if !request.mcp && !request.skill && !request.hooks {
        println!("agent install skipped; MCP, skill, and hooks are disabled");
        return Ok(());
    }
    let paths = resolve_paths()?;
    let spec = mcp_config::server_spec(None)?;
    let mut receipts = Vec::new();
    let mut backed_up = HashSet::new();
    let clients: Vec<Client> = selected_clients(request)
        .into_iter()
        .filter(|client| !request.only.is_empty() || client_detected(&paths, *client))
        .collect();
    if request.skill {
        install_skills(&paths, request.dry_run)?;
    }
    for client in clients {
        let receipt = install_client(&paths, client, &spec, request, &mut backed_up)?;
        receipts.push(receipt);
    }
    if !request.dry_run {
        write_receipts(&receipts, request.skill)?;
    }
    Ok(())
}

pub(crate) fn uninstall_integrations() -> Result<()> {
    let paths = resolve_paths()?;
    remove_owned_skill(&paths.home.join(".agents").join("skills").join("miv"))?;
    remove_owned_skill(&paths.home.join(".claude").join("skills").join("miv"))?;
    let spec = mcp_config::server_spec(None).ok();
    for client in Client::ALL {
        uninstall_client(&paths, client, spec.as_ref())?;
    }
    let receipts = integrations_dir()?.join("receipts.json");
    if receipts.exists() {
        fs::remove_file(receipts)?;
    }
    Ok(())
}

pub(crate) fn doctor_checks(settings: Option<&Settings>) -> Vec<(String, bool, String)> {
    let mut checks = Vec::new();
    let Ok(paths) = resolve_paths() else {
        checks.push((
            "agent-home".to_string(),
            false,
            "could not resolve the agent home directory".to_string(),
        ));
        return checks;
    };
    let want_skill = settings.map(|item| item.skill).unwrap_or(true);
    let want_mcp = settings.map(|item| item.mcp).unwrap_or(true);
    let want_hooks = settings.map(|item| item.hooks).unwrap_or(false);
    for (name, dir) in [
        (
            "skill-agents",
            paths.home.join(".agents").join("skills").join("miv"),
        ),
        (
            "skill-claude",
            paths.home.join(".claude").join("skills").join("miv"),
        ),
    ] {
        let installed = dir.join("SKILL.md").is_file() && dir.join(SKILL_MARKER).is_file();
        checks.push((
            name.to_string(),
            installed || !want_skill,
            if installed {
                dir.display().to_string()
            } else {
                "miv skill is not installed".to_string()
            },
        ));
    }
    for client in Client::ALL {
        if !client_detected(&paths, client) {
            continue;
        }
        if want_mcp {
            let present = mcp_installed(&paths, client).unwrap_or(false);
            checks.push((
                format!("mcp-{}", client.id()),
                present,
                if present {
                    format!("{} MCP entry is installed", client.id())
                } else {
                    format!("{} MCP entry is missing", client.id())
                },
            ));
        }
        if want_hooks && supports_hooks(client) {
            let present = hooks_installed(&paths, client).unwrap_or(false);
            checks.push((
                format!("hooks-{}", client.id()),
                present,
                if present {
                    format!("{} MemHive hooks are installed", client.id())
                } else {
                    format!("{} MemHive hooks are missing", client.id())
                },
            ));
        }
    }
    checks
}

fn resolve_paths() -> Result<Paths> {
    if let Ok(home) = std::env::var("MEMHIVE_AGENT_HOME") {
        let home = PathBuf::from(home);
        return Ok(Paths {
            roaming: isolated_roaming(&home),
            local: isolated_local(&home),
            home,
        });
    }
    let home = dirs::home_dir()
        .ok_or_else(|| MemHiveError::msg("could not resolve the user home directory"))?;
    let roaming = dirs::config_dir()
        .ok_or_else(|| MemHiveError::msg("could not resolve the user configuration directory"))?;
    let local = dirs::data_local_dir().unwrap_or_else(|| roaming.clone());
    Ok(Paths {
        home,
        roaming,
        local,
    })
}

fn isolated_roaming(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("AppData").join("Roaming")
    } else {
        home.join(".config")
    }
}

fn isolated_local(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("AppData").join("Local")
    } else {
        home.join(".local").join("share")
    }
}

fn selected_clients(request: &InstallRequest) -> Vec<Client> {
    if request.only.is_empty() {
        Client::ALL.to_vec()
    } else {
        request.only.clone()
    }
}

fn client_detected(paths: &Paths, client: Client) -> bool {
    match client {
        Client::Cursor => paths.home.join(".cursor").exists(),
        Client::Codex => paths.home.join(".codex").exists(),
        Client::Gemini => paths.home.join(".gemini").exists(),
        Client::ClaudeDesktop => !claude_desktop_configs(paths, false).is_empty(),
        Client::ClaudeCode => {
            paths.home.join(".claude").exists() || paths.home.join(".claude.json").exists()
        }
        Client::VsCode => vscode_mcp_path(paths).parent().is_some_and(Path::exists),
        Client::CopilotCli => paths.home.join(".copilot").exists(),
    }
}

fn supports_hooks(client: Client) -> bool {
    matches!(
        client,
        Client::Cursor | Client::Codex | Client::Gemini | Client::ClaudeCode
    )
}

fn install_skills(paths: &Paths, dry_run: bool) -> Result<()> {
    for dir in [
        paths.home.join(".agents").join("skills").join("miv"),
        paths.home.join(".claude").join("skills").join("miv"),
    ] {
        install_skill_dir(&dir, dry_run)?;
    }
    Ok(())
}

fn install_skill_dir(dir: &Path, dry_run: bool) -> Result<()> {
    if dir.exists() && !dir.join(SKILL_MARKER).is_file() {
        return Err(MemHiveError::msg(format!(
            "refusing to overwrite skill directory that MemHive did not install: {}",
            dir.display()
        )));
    }
    if dry_run {
        println!("skill {}", dir.display());
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    fs::write(dir.join("SKILL.md"), SKILL_MD)?;
    fs::write(dir.join(SKILL_MARKER), "memhive\n")?;
    println!("installed skill {}", dir.display());
    Ok(())
}

fn remove_owned_skill(dir: &Path) -> Result<()> {
    if dir.join(SKILL_MARKER).is_file() {
        fs::remove_dir_all(dir)?;
        println!("removed skill {}", dir.display());
    }
    Ok(())
}

fn install_client(
    paths: &Paths,
    client: Client,
    spec: &ServerSpec,
    request: &InstallRequest,
    backed_up: &mut HashSet<PathBuf>,
) -> Result<Receipt> {
    let mut receipt = Receipt {
        client: client.id().to_string(),
        mcp: None,
        hooks: None,
    };
    if request.mcp {
        for path in mcp_paths(paths, client, !request.only.is_empty()) {
            merge_mcp(client, &path, spec, request.dry_run, backed_up)?;
            receipt.mcp = Some(path);
        }
    }
    if request.hooks && supports_hooks(client) {
        if let Some(path) = hooks_path(paths, client) {
            merge_hooks(client, &path, spec, request.dry_run, backed_up)?;
            receipt.hooks = Some(path);
        }
    }
    Ok(receipt)
}

fn uninstall_client(paths: &Paths, client: Client, spec: Option<&ServerSpec>) -> Result<()> {
    for path in mcp_paths(paths, client, false) {
        if path.exists() {
            remove_mcp(client, &path)?;
        }
    }
    if let Some(path) = hooks_path(paths, client) {
        if path.exists() {
            remove_hooks(client, &path, spec)?;
        }
    }
    Ok(())
}

fn mcp_paths(paths: &Paths, client: Client, create_missing: bool) -> Vec<PathBuf> {
    match client {
        Client::Cursor => vec![paths.home.join(".cursor").join("mcp.json")],
        Client::Codex => vec![paths.home.join(".codex").join("config.toml")],
        Client::Gemini => vec![paths.home.join(".gemini").join("settings.json")],
        Client::ClaudeDesktop => claude_desktop_configs(paths, create_missing),
        Client::ClaudeCode => vec![paths.home.join(".claude.json")],
        Client::VsCode => vec![vscode_mcp_path(paths)],
        Client::CopilotCli => vec![paths.home.join(".copilot").join("mcp-config.json")],
    }
}

fn hooks_path(paths: &Paths, client: Client) -> Option<PathBuf> {
    match client {
        Client::Cursor => Some(paths.home.join(".cursor").join("hooks.json")),
        Client::Codex => Some(paths.home.join(".codex").join("hooks.json")),
        Client::Gemini => Some(paths.home.join(".gemini").join("settings.json")),
        Client::ClaudeCode => Some(paths.home.join(".claude").join("settings.json")),
        Client::ClaudeDesktop | Client::VsCode | Client::CopilotCli => None,
    }
}

fn vscode_mcp_path(paths: &Paths) -> PathBuf {
    paths.roaming.join("Code").join("User").join("mcp.json")
}

fn claude_desktop_configs(paths: &Paths, create_missing: bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let standard = paths
        .roaming
        .join("Claude")
        .join("claude_desktop_config.json");
    if standard.exists() || create_missing {
        found.push(standard);
    }
    let local_3p = paths
        .local
        .join("Claude-3p")
        .join("claude_desktop_config.json");
    if local_3p.exists() {
        found.push(local_3p);
    }
    let data_root = paths.local.join("Claude-Data");
    if let Ok(entries) = fs::read_dir(data_root) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("claude_desktop_config.json");
            if candidate.exists() {
                found.push(candidate);
            }
        }
    }
    found
}

fn merge_mcp(
    client: Client,
    path: &Path,
    spec: &ServerSpec,
    dry_run: bool,
    backed_up: &mut HashSet<PathBuf>,
) -> Result<()> {
    if dry_run {
        println!("mcp {} {}", client.id(), path.display());
        return Ok(());
    }
    backup_if_exists(path, backed_up)?;
    if matches!(client, Client::Codex) {
        merge_codex_mcp(path, spec)?;
    } else {
        merge_json_mcp(client, path, spec)?;
    }
    println!("installed mcp {} {}", client.id(), path.display());
    Ok(())
}

fn merge_json_mcp(client: Client, path: &Path, spec: &ServerSpec) -> Result<()> {
    let container = client
        .json_container()
        .ok_or_else(|| MemHiveError::msg("Codex uses TOML MCP configuration"))?;
    let mut root = read_json_object(path)?;
    let servers = object_entry(&mut root, container)?;
    servers.insert(
        SERVER_NAME.to_string(),
        mcp_config::json_server(client, spec),
    );
    write_json(path, &Value::Object(root))
}

fn merge_codex_mcp(path: &Path, spec: &ServerSpec) -> Result<()> {
    let mut doc = read_toml(path)?;
    if !doc.contains_key("mcp_servers") {
        doc["mcp_servers"] = Item::Table(Table::new());
    }
    let servers = doc["mcp_servers"]
        .as_table_mut()
        .ok_or_else(|| MemHiveError::msg("mcp_servers must be a TOML table"))?;
    let mut table = Table::new();
    table["command"] = value(spec.executable.to_string_lossy().as_ref());
    let mut args = Array::new();
    for arg in &spec.args {
        args.push(arg.as_str());
    }
    table["args"] = value(args);
    servers["miv"] = Item::Table(table);
    write_toml(path, &doc)
}

fn merge_hooks(
    client: Client,
    path: &Path,
    spec: &ServerSpec,
    dry_run: bool,
    backed_up: &mut HashSet<PathBuf>,
) -> Result<()> {
    if dry_run {
        println!("hooks {} {}", client.id(), path.display());
        return Ok(());
    }
    backup_if_exists(path, backed_up)?;
    let mut root = read_json_object(path)?;
    if matches!(client, Client::Cursor) && !root.contains_key("version") {
        root.insert("version".to_string(), json!(1));
    }
    let hooks = object_entry(&mut root, "hooks")?;
    if matches!(client, Client::Cursor) {
        append_cursor_hook(hooks, "sessionStart", &hook_command(spec, "SessionStart"))?;
        append_cursor_hook(hooks, "sessionEnd", &hook_command(spec, "SessionEnd"))?;
    } else {
        append_nested_hook(hooks, "SessionStart", &hook_command(spec, "SessionStart"))?;
        append_nested_hook(hooks, "SessionEnd", &hook_command(spec, "SessionEnd"))?;
    }
    write_json(path, &Value::Object(root))?;
    println!("installed hooks {} {}", client.id(), path.display());
    Ok(())
}

fn append_cursor_hook(hooks: &mut Map<String, Value>, event: &str, command: &str) -> Result<()> {
    let entries = array_entry(hooks, event)?;
    if entries.iter().any(|entry| {
        entry
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(is_memhive_hook)
    }) {
        for entry in entries.iter_mut() {
            if entry
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(is_memhive_hook)
            {
                entry["command"] = json!(command);
            }
        }
        return Ok(());
    }
    entries.push(json!({ "command": command, "timeout": 30 }));
    Ok(())
}

fn append_nested_hook(hooks: &mut Map<String, Value>, event: &str, command: &str) -> Result<()> {
    let entries = array_entry(hooks, event)?;
    let mut updated = false;
    for entry in entries.iter_mut() {
        if let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in inner.iter_mut() {
                if hook
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(is_memhive_hook)
                {
                    hook["command"] = json!(command);
                    updated = true;
                }
            }
        }
    }
    if !updated {
        entries.push(json!({
            "hooks": [{ "type": "command", "command": command }]
        }));
    }
    Ok(())
}

fn remove_mcp(client: Client, path: &Path) -> Result<()> {
    if matches!(client, Client::Codex) {
        let mut doc = read_toml(path)?;
        if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_mut) {
            servers.remove(SERVER_NAME);
            write_toml(path, &doc)?;
        }
        return Ok(());
    }
    let Some(container) = client.json_container() else {
        return Ok(());
    };
    let mut root = read_json_object(path)?;
    if let Some(servers) = root.get_mut(container).and_then(Value::as_object_mut) {
        servers.remove(SERVER_NAME);
        write_json(path, &Value::Object(root))?;
    }
    Ok(())
}

fn remove_hooks(client: Client, path: &Path, _spec: Option<&ServerSpec>) -> Result<()> {
    let mut root = read_json_object(path)?;
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    if matches!(client, Client::Cursor) {
        strip_cursor_hooks(hooks, "sessionStart");
        strip_cursor_hooks(hooks, "sessionEnd");
    } else {
        strip_nested_hooks(hooks, "SessionStart");
        strip_nested_hooks(hooks, "SessionEnd");
    }
    write_json(path, &Value::Object(root))
}

fn strip_cursor_hooks(hooks: &mut Map<String, Value>, event: &str) {
    if let Some(entries) = hooks.get_mut(event).and_then(Value::as_array_mut) {
        entries.retain(|entry| {
            !entry
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(is_memhive_hook)
        });
    }
}

fn strip_nested_hooks(hooks: &mut Map<String, Value>, event: &str) {
    if let Some(entries) = hooks.get_mut(event).and_then(Value::as_array_mut) {
        for entry in entries.iter_mut() {
            if let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
                inner.retain(|hook| {
                    !hook
                        .get("command")
                        .and_then(Value::as_str)
                        .is_some_and(is_memhive_hook)
                });
            }
        }
        entries.retain(|entry| {
            entry
                .get("hooks")
                .and_then(Value::as_array)
                .map(|inner| !inner.is_empty())
                .unwrap_or(true)
        });
    }
}

fn mcp_installed(paths: &Paths, client: Client) -> Result<bool> {
    for path in mcp_paths(paths, client, false) {
        if !path.exists() {
            continue;
        }
        if matches!(client, Client::Codex) {
            let doc = read_toml(&path)?;
            if doc
                .get("mcp_servers")
                .and_then(Item::as_table)
                .is_some_and(|table| table.contains_key(SERVER_NAME))
            {
                return Ok(true);
            }
        } else if let Some(container) = client.json_container() {
            let root = read_json_object(&path)?;
            if root
                .get(container)
                .and_then(Value::as_object)
                .is_some_and(|servers| servers.contains_key(SERVER_NAME))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn hooks_installed(paths: &Paths, client: Client) -> Result<bool> {
    let Some(path) = hooks_path(paths, client) else {
        return Ok(false);
    };
    if !path.exists() {
        return Ok(false);
    }
    let root = read_json_object(&path)?;
    let Some(hooks) = root.get("hooks").and_then(Value::as_object) else {
        return Ok(false);
    };
    if matches!(client, Client::Cursor) {
        Ok(cursor_has_hook(hooks, "sessionStart") && cursor_has_hook(hooks, "sessionEnd"))
    } else {
        Ok(nested_has_hook(hooks, "SessionStart") && nested_has_hook(hooks, "SessionEnd"))
    }
}

fn cursor_has_hook(hooks: &Map<String, Value>, event: &str) -> bool {
    hooks
        .get(event)
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(is_memhive_hook)
            })
        })
}

fn nested_has_hook(hooks: &Map<String, Value>, event: &str) -> bool {
    hooks
        .get(event)
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry
                    .get("hooks")
                    .and_then(Value::as_array)
                    .is_some_and(|inner| {
                        inner.iter().any(|hook| {
                            hook.get("command")
                                .and_then(Value::as_str)
                                .is_some_and(is_memhive_hook)
                        })
                    })
            })
        })
}

fn hook_command(spec: &ServerSpec, event: &str) -> String {
    format!(
        "\"{}\" hooks handle --event {event}",
        spec.executable.display()
    )
}

fn is_memhive_hook(command: &str) -> bool {
    command.contains("hooks handle --event SessionStart")
        || command.contains("hooks handle --event SessionEnd")
}

fn backup_if_exists(path: &Path, backed_up: &mut HashSet<PathBuf>) -> Result<()> {
    if !path.exists() || !backed_up.insert(path.to_path_buf()) {
        return Ok(());
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let backup_dir = integrations_dir()?.join("backups").join(stamp.to_string());
    fs::create_dir_all(&backup_dir)?;
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let parent = path
        .parent()
        .and_then(Path::file_name)
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "root".to_string());
    fs::copy(path, backup_dir.join(format!("{parent}-{name}")))?;
    Ok(())
}

fn write_receipts(receipts: &[Receipt], skill: bool) -> Result<()> {
    let dir = integrations_dir()?;
    fs::create_dir_all(&dir)?;
    let payload = json!({
        "skill": skill,
        "clients": receipts.iter().map(|receipt| {
            json!({
                "client": receipt.client,
                "mcp": receipt.mcp,
                "hooks": receipt.hooks,
            })
        }).collect::<Vec<_>>(),
    });
    fs::write(
        dir.join("receipts.json"),
        serde_json::to_string_pretty(&payload)?,
    )?;
    Ok(())
}

fn integrations_dir() -> Result<PathBuf> {
    Ok(config_dir()?.join("integrations"))
}

fn read_json_object(path: &Path) -> Result<Map<String, Value>> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let text = fs::read_to_string(path)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text)? {
        Value::Object(map) => Ok(map),
        _ => Err(MemHiveError::msg(format!(
            "expected a JSON object in {}",
            path.display()
        ))),
    }
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    fs::write(path, text)?;
    Ok(())
}

fn read_toml(path: &Path) -> Result<DocumentMut> {
    if !path.exists() {
        return Ok(DocumentMut::new());
    }
    let text = fs::read_to_string(path)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.parse::<DocumentMut>()
        .map_err(|err| MemHiveError::msg(format!("invalid TOML in {}: {err}", path.display())))
}

fn write_toml(path: &Path, doc: &DocumentMut) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, doc.to_string())?;
    Ok(())
}

fn object_entry<'a>(
    root: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>> {
    match root.get(key) {
        Some(Value::Object(_)) => {}
        Some(_) => return Err(MemHiveError::msg(format!("{key} must be a JSON object"))),
        None => {
            root.insert(key.to_string(), Value::Object(Map::new()));
        }
    }
    root.get_mut(key)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| MemHiveError::msg(format!("{key} must be a JSON object")))
}

fn array_entry<'a>(root: &'a mut Map<String, Value>, key: &str) -> Result<&'a mut Vec<Value>> {
    match root.get(key) {
        Some(Value::Array(_)) => {}
        Some(_) => return Err(MemHiveError::msg(format!("{key} must be a JSON array"))),
        None => {
            root.insert(key.to_string(), Value::Array(Vec::new()));
        }
    }
    root.get_mut(key)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| MemHiveError::msg(format!("{key} must be a JSON array")))
}
